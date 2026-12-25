use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};
use unicode_width::UnicodeWidthChar;
use vte::{Params, Perform};

// shortcut: historial de 10_000 filas, cada una una Vec<Cell> (~16 bytes/celda); subir si hace falta, o comprimir.
const HIST_MAX: usize = 10_000;
// Posición absoluta: (línea, columna). La línea 0 es la más vieja del historial.
pub type Pos = (usize, usize);

pub const FG: u32 = 0xd7dae0;
pub const BG: u32 = 0x16171a;
// 8 colores normales + 8 brillantes
pub const COLORS: [u32; 16] = [
    0x1c1d21, 0xf26d78, 0x6fcf97, 0xe5c07b, 0x8aa4ff, 0xc678dd, 0x56b6c2, 0xd7dae0,
    0x4a4f58, 0xff8a94, 0x8be0ad, 0xf0d08f, 0xa9bcff, 0xd78ef0, 0x7cd0db, 0xffffff,
];

// atributos de texto: un bit cada uno
pub const BOLD: u8 = 1;
pub const DIM: u8 = 2;
pub const ITALIC: u8 = 4; // se guarda, no se dibuja
pub const UNDERLINE: u8 = 8;
pub const INVERSE: u8 = 16;
pub const WIDE: u8 = 32;   // carácter ancho (emoji, CJK): ocupa esta celda y la siguiente
pub const SPACER: u8 = 64; // la celda de la derecha de un carácter ancho (no se dibuja)
pub const CLUSTER: u8 = 128; // `ch` no es un carácter sino la clave (plano privado) de un grapheme cluster en `CLUSTERS`

// Grapheme clusters (bandera 🇨🇴, tono de piel 👍🏽, ZWJ 👨‍👩‍👧, keycap 1️⃣, é = e + U+0301): la celda sigue siendo Copy y
// guarda en `ch` un carácter del plano 15 que indexa esta tabla (global al proceso, así sobrevive a historial, reflow y pantalla alterna).
// shortcut: la tabla no se limpia (se deduplica); al llenarse (~65k secuencias distintas) los componentes nuevos se descartan. Mejor: contar referencias y reciclar.
struct Clusters {
    textos: Vec<Box<str>>,
    ids: HashMap<Box<str>, u32>,
}
static CLUSTERS: LazyLock<Mutex<Clusters>> = LazyLock::new(|| Mutex::new(Clusters { textos: Vec::new(), ids: HashMap::new() }));
const ZWJ: char = '\u{200D}';
const FE0F: char = '\u{FE0F}';
const KEYCAP: char = '\u{20E3}';
const CL_BASE: u32 = 0xF0000;
const CL_MAX: usize = 0xFFFD; // 0xF0000..=0xFFFFD

fn cluster_id(s: &str) -> Option<char> {
    let mut t = CLUSTERS.lock().unwrap();
    let id = match t.ids.get(s) {
        Some(&id) => id,
        None if t.textos.len() >= CL_MAX => return None,
        None => {
            let id = t.textos.len() as u32;
            t.textos.push(s.into());
            t.ids.insert(s.into(), id);
            id
        }
    };
    char::from_u32(CL_BASE + id)
}

// El texto completo de un cluster (la clave de una celda con CLUSTER).
pub fn cluster_text(c: char) -> String {
    CLUSTERS.lock().unwrap().textos.get((c as u32).wrapping_sub(CL_BASE) as usize).map(|s| s.to_string()).unwrap_or_default()
}

// Marcas por fila (OSC 133), un u16: bits bajos = qué marcas hay en la fila; byte alto = código de salida + 1 (0 = sin código).
const M_A: u16 = 1; // inicio del prompt
const M_B: u16 = 2; // fin del prompt (empieza lo que escribes)
const M_C: u16 = 4; // empieza la salida del comando
const M_D: u16 = 8; // terminó el comando
const M_D0: u16 = 16; // la D llegó con el cursor en la columna 0 (la fila misma no es salida)
const LINKS_MAX: usize = 4096; // URIs OSC 8 distintas que recordamos (lleno: los enlaces nuevos se ignoran)
const URI_MAX: usize = 2048;
const EVENTS_MAX: usize = 256; // eventos sin drenar (un `yes $'\a'` no crece sin fin)
const CMDS_MAX: usize = 40_000; // nombres de comandos que aceptamos del shell (PATH + alias + funciones suelen ser ~3000)
const OSC_MAX: usize = 1024; // título/cwd más largos que esto se ignoran

// Eventos que la app debe atender (Session::pump los drena): campana, notificación OSC 9/777, comando terminado.
#[derive(Clone, Debug, PartialEq)]
pub enum GridEvent {
    Bell,
    Notify { title: String, body: String },
    CommandDone { cmd: String, exit: Option<i32> },
}

// Enlace OSC 8 de una fila: id en `link_uris` (1-based, 0 = ninguno) y columnas [c0, c1).
// shortcut: un solo enlace por fila (el primero); varios enlaces en la misma línea (`ls --hyperlink`) solo dejan el primero. Mejor: Vec de spans por fila.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Span {
    id: u16,
    c0: u16,
    c1: u16,
}

// Un bloque = un comando: prompt, lo que se escribió, su salida. Líneas absolutas (las mismas de la selección).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    pub prompt: usize,
    pub input: Option<usize>,
    pub output: Option<usize>, // fila de la C (empieza la salida)
    pub end: Option<usize>,    // última línea del bloque (None = sigue en curso)
    pub exit: Option<i32>,
}

// Flechas para llevar el cursor de `cur` a `target` en la línea de comandos: (derecha?, cuántas).
// `b` = inicio de lo escrito (antes de él se recorta); `spacer` dice si una celda es la mitad de un ancho.
// shortcut: cuenta todas las celdas de las filas intermedias (asume wrap suave); un salto de línea real en el comando falla.
pub fn pasos(cur: Pos, mut target: Pos, b: Pos, cols: usize, spacer: impl Fn(Pos) -> bool) -> (bool, usize) {
    target = target.max(b);
    if target.1 > 0 && spacer(target) {
        target.1 -= 1;
    }
    let lin = |p: Pos| p.0 * cols + p.1;
    let (lo, hi) = (lin(cur).min(lin(target)), lin(cur).max(lin(target)));
    let n = (lo..hi).filter(|&i| !spacer((i / cols, i % cols))).count();
    (lin(target) > lin(cur), n)
}

// Prompt anterior (< from) / siguiente (> from) en una lista de líneas de prompt ordenada.
pub fn prompt_before(prompts: &[usize], from: usize) -> Option<usize> {
    prompts.iter().rev().find(|&&p| p < from).copied()
}
pub fn prompt_after(prompts: &[usize], from: usize) -> Option<usize> {
    prompts.iter().find(|&&p| p > from).copied()
}

#[derive(Clone, Copy, PartialEq)]
pub struct Cell {
    pub ch: char,
    pub fg: u32,
    pub bg: u32,
    pub attrs: u8,
}
impl Cell {
    // Agrega el texto de la celda (el cluster completo si lo es).
    pub fn push_text(&self, out: &mut String) {
        if self.attrs & CLUSTER != 0 {
            out.push_str(&cluster_text(self.ch));
        } else {
            out.push(self.ch);
        }
    }
}
const BLANK: Cell = Cell { ch: ' ', fg: FG, bg: BG, attrs: 0 };

// Color de la paleta de 256: 16 base + cubo 6x6x6 + 24 grises.
fn palette256(n: usize, pal: &[u32; 16]) -> u32 {
    match n {
        0..=15 => pal[n],
        16..=231 => {
            let lv = |i: usize| [0u32, 95, 135, 175, 215, 255][i];
            let c = n - 16;
            lv(c / 36) << 16 | lv(c / 6 % 6) << 8 | lv(c % 6)
        }
        _ => {
            let g = (8 + 10 * (n.min(255) - 232)) as u32;
            g << 16 | g << 8 | g
        }
    }
}

// Cursor guardado (ESC 7 / CSI s): posición y lápiz.
type Saved = (usize, usize, u32, u32, u8);

pub struct Grid {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>, // la pantalla que se ve (si estamos en la alterna, es la alterna)
    alt: Vec<Cell>,       // la otra pantalla
    in_alt: bool,
    pub cx: usize,
    pub cy: usize,
    fg: u32,
    bg: u32,
    attrs: u8,
    top: usize, // región de scroll (DECSTBM), filas 0-based inclusivas
    bot: usize,
    saved: Saved,
    saved_alt: Saved, // cursor guardado por ?1049
    prev: Vec<Cell>,          // las celdas de la última vez que dibujamos
    prev_cur: (usize, usize, bool), // y dónde estaba el cursor (y si se veía: visible && foco && parpadeo)
    pub app_cursor: bool,     // DECCKM (?1): flechas mandan ESC O x en vez de ESC [ x
    pub autowrap: bool,       // ?7
    pub cursor_visible: bool, // ?25
    pub focused: bool,        // la ventana tiene el foco (si no: cursor hueco)
    pub blink_on: bool,       // fase del parpadeo del cursor (main.rs lo alterna)
    pub bracketed_paste: bool, // ?2004
    pub replies: Vec<u8>,     // respuestas para el shell (DA, DSR...)
    pub events: Vec<GridEvent>, // campana / notificaciones / comando terminado; Session::pump los saca
    cmd_start: Option<Pos>,   // dónde empezó lo escrito (marca B), hasta que llega la C
    cmd_text: Option<String>, // el comando capturado en la C, hasta que llega la D
    cmds: std::collections::HashSet<String>, // nombres de comandos que manda el shell (OSC 6973;cmds): para colorear lo que escribes
    cur_link: u16,            // enlace OSC 8 activo (0 = ninguno)
    pub link_uris: Vec<String>, // tabla de URIs; el id de `Span` es índice + 1
    links: Vec<Span>,         // enlace por fila (física, rota con `origin`, como `marks`)
    alt_links: Vec<Span>,
    hlinks: VecDeque<Span>,   // lo mismo para cada fila del historial
    history: VecDeque<Vec<Cell>>, // filas que salieron por arriba (pantalla principal)
    pub view: usize,          // líneas que estamos scrolleadas hacia atrás (0 = en vivo)
    sel: Option<(Pos, Pos)>,  // selección, en coordenadas absolutas
    force: bool,              // redibujar todo en la próxima vez
    origin: usize,            // scroll barato: la fila lógica 0 está en la física `origin` (ver scroll_up); fuera del parser siempre 0
    wraps: Vec<bool>,         // por fila (física, rota con `origin`): terminó por autowrap (la siguiente es su continuación)
    alt_wraps: Vec<bool>,     // lo mismo para la otra pantalla
    hwrap: VecDeque<bool>,    // lo mismo para cada fila del historial
    marks: Vec<u16>,          // marcas OSC 133 por fila (física, rota con `origin`, como `wraps`)
    alt_marks: Vec<u16>,
    hmarks: VecDeque<u16>,    // lo mismo para cada fila del historial
    input_col: usize,         // columna de la última marca B (dónde empieza lo que escribes); tras un resize zsh repinta y la renueva
    pub title: Option<String>, // OSC 0/2
    pub cwd: Option<String>,   // OSC 7
    pub title_changed: bool,   // main.rs lo apaga al actualizar la ventana
    dfg: u32,                 // colores por defecto (el tema); set_default_colors los cambia
    dbg: u32,
    pub pal: [u32; 16],       // los 16 colores ANSI (el tema); main.rs los pone desde el config
    pub dim: u32,             // 0..=100: cuánto se acerca el texto al fondo (panel sin foco); lo fija main.rs en cada frame
}

impl Grid {
    pub fn new(cols: usize, rows: usize) -> Grid {
        Grid {
            cols, rows, cells: vec![BLANK; cols * rows], alt: vec![BLANK; cols * rows], in_alt: false,
            cx: 0, cy: 0, fg: FG, bg: BG, attrs: 0, top: 0, bot: rows - 1,
            saved: (0, 0, FG, BG, 0), saved_alt: (0, 0, FG, BG, 0),
            prev: vec![BLANK; cols * rows], prev_cur: (0, 0, true),
            app_cursor: false, autowrap: true, cursor_visible: true, focused: true, blink_on: true, bracketed_paste: false, replies: Vec::new(), events: Vec::new(),
            cmd_start: None, cmd_text: None, cmds: Default::default(), cur_link: 0, link_uris: Vec::new(), links: vec![Span::default(); rows], alt_links: vec![Span::default(); rows], hlinks: VecDeque::new(),
            history: VecDeque::new(), view: 0, sel: None, force: false, origin: 0,
            wraps: vec![false; rows], alt_wraps: vec![false; rows], hwrap: VecDeque::new(), dfg: FG, dbg: BG, pal: COLORS, dim: 0,
            marks: vec![0; rows], alt_marks: vec![0; rows], hmarks: VecDeque::new(), input_col: 0, title: None, cwd: None, title_changed: false,
        }
    }

    // Una celda vacía con el fondo actual (como xterm: borrar usa el color de fondo).
    // Deja las filas en orden físico (origin = 0). Hay que llamarlo antes de tocar `cells` por índice lineal.
    pub fn norm(&mut self) {
        if self.origin != 0 {
            self.cells.rotate_left(self.origin * self.cols);
            self.wraps.rotate_left(self.origin);
            self.marks.rotate_left(self.origin);
            self.links.rotate_left(self.origin);
            self.origin = 0;
        }
    }

    fn blank(&self) -> Cell {
        Cell { ch: ' ', fg: self.fg, bg: self.bg, attrs: 0 }
    }

    // Celda vacía con los colores por defecto (relleno al cambiar de tamaño).
    fn dblank(&self) -> Cell {
        Cell { ch: ' ', fg: self.dfg, bg: self.dbg, attrs: 0 }
    }

    // Cambia los colores por defecto (tema). Las celdas que ya existen conservan su color;
    // las vacías o borradas desde ahora usan los nuevos. El lápiz sigue el cambio si estaba en el default.
    pub fn set_default_colors(&mut self, fg: u32, bg: u32) {
        let (ofg, obg) = (self.dfg, self.dbg);
        let sw = |t: &mut u32, o: u32, n: u32| if *t == o { *t = n };
        sw(&mut self.fg, ofg, fg);
        sw(&mut self.bg, obg, bg);
        for s in [&mut self.saved, &mut self.saved_alt] {
            sw(&mut s.2, ofg, fg);
            sw(&mut s.3, obg, bg);
        }
        (self.dfg, self.dbg) = (fg, bg);
        self.force = true;
    }

    // Filas (de texto) que cambiaron desde la última llamada. None = nada cambió.
    pub fn filas_sucias(&mut self) -> Option<std::ops::Range<usize>> {
        self.norm();
        let cur = (self.cx, self.cy, self.cursor_visible && self.focused && self.blink_on);
        let cursor_cambio = cur != self.prev_cur;
        // si cambia el texto bajo la selección (en vivo), la selección se borra
        if self.sel.is_some() && self.view == 0 {
            let base = self.history.len();
            if (0..self.rows).any(|y| self.fila_cambio(y) && self.sel_toca(base + y)) {
                self.sel = None;
                self.force = true;
            }
        }
        if self.force {
            self.force = false;
            self.prev.copy_from_slice(&self.cells);
            self.prev_cur = cur;
            return Some(0..self.rows);
        }
        let mut sucias = (0..self.rows).filter(|&y| {
            self.fila_cambio(y) || (cursor_cambio && (y == self.cy || y == self.prev_cur.1))
        });
        let primera = sucias.next()?;
        let ultima = sucias.last().unwrap_or(primera);
        self.prev.copy_from_slice(&self.cells);
        self.prev_cur = cur;
        Some(primera..ultima + 1)
    }

    fn fila_cambio(&self, y: usize) -> bool {
        let r = y * self.cols..(y + 1) * self.cols;
        self.cells[r.clone()] != self.prev[r]
    }

    fn sel_norm(&self) -> Option<(Pos, Pos)> {
        self.sel.map(|(a, b)| if a <= b { (a, b) } else { (b, a) })
    }

    fn sel_toca(&self, abs: usize) -> bool {
        self.sel_norm().is_some_and(|(a, b)| a.0 <= abs && abs <= b.0)
    }

    pub fn is_selected(&self, abs: usize, x: usize) -> bool {
        self.sel_norm().is_some_and(|(a, b)| a <= (abs, x) && (abs, x) <= b)
    }

    pub fn set_sel(&mut self, s: Option<(Pos, Pos)>) {
        if s != self.sel {
            self.sel = s;
            self.force = true;
        }
    }

    pub fn default_fg(&self) -> u32 {
        self.dfg
    }

    pub fn is_alt(&self) -> bool {
        self.in_alt
    }

    // ¿El shell nos dijo qué comandos existen?
    pub fn cmds_conocidos(&self) -> bool {
        !self.cmds.is_empty()
    }
    pub fn es_comando(&self, n: &str) -> bool {
        self.cmds.contains(n)
    }

    // Celdas de lo que se está escribiendo en el prompt vivo: (línea absoluta, columna, celda), desde la marca B
    // y siguiendo las filas con wrap suave. Vacío en pantalla alterna o si el comando ya se ejecutó (llegó la C).
    // shortcut: una línea con salto real (`\` + Enter) no se sigue; subir si molesta.
    pub fn input_cells(&self) -> Vec<(usize, usize, Cell)> {
        let (Some((l0, c0)), false) = (self.cmd_start, self.in_alt) else { return Vec::new() };
        let mut out = Vec::new();
        for l in l0..l0 + 16 {
            let Some(row) = self.line(l) else { break };
            out.extend(row.iter().enumerate().skip(if l == l0 { c0 } else { 0 }).map(|(x, c)| (l, x, *c)));
            if !self.line_wrap(l) {
                break;
            }
        }
        out
    }
    // Línea absoluta y columna del cursor.
    pub fn cursor_abs(&self) -> (usize, usize) {
        (self.history.len() + self.cy, self.cx)
    }

    // Línea absoluta (historial primero, luego la pantalla).
    pub fn line(&self, abs: usize) -> Option<&[Cell]> {
        let h = self.history.len();
        if abs < h {
            Some(&self.history[abs])
        } else if abs - h < self.rows {
            Some(&self.cells[(abs - h) * self.cols..(abs - h + 1) * self.cols])
        } else {
            None
        }
    }

    // Filas en el historial y filas absolutas en total (historial + pantalla).
    pub fn history_len(&self) -> usize {
        self.history.len()
    }
    pub fn total_lines(&self) -> usize {
        self.history.len() + self.rows
    }

    // Línea absoluta de la fila `y` de la pantalla tal como se ve ahora (con el scroll).
    pub fn abs_line(&self, y: usize) -> usize {
        self.history.len().saturating_sub(self.view) + y
    }

    // La celda que se ve en (x, y), mirando el historial si view > 0.
    pub fn cell_at(&self, x: usize, y: usize) -> Cell {
        self.line(self.abs_line(y)).and_then(|r| r.get(x)).copied().unwrap_or_else(|| self.dblank())
    }

    // Mueve la vista `delta` líneas (positivo = hacia atrás). true si cambió.
    pub fn scroll_view(&mut self, delta: isize) -> bool {
        let nuevo = (self.view as isize + delta).clamp(0, self.history.len() as isize) as usize;
        let cambio = nuevo != self.view;
        self.view = nuevo;
        self.force |= cambio;
        cambio
    }

    // Vuelve a la vista en vivo.
    pub fn snap(&mut self) {
        if self.view != 0 {
            self.view = 0;
            self.force = true;
        }
    }

    // ¿La línea absoluta terminó por autowrap?
    pub fn line_wrap(&self, abs: usize) -> bool {
        let h = self.history.len();
        if abs < h { self.hwrap[abs] } else { self.wraps.get(abs - h).copied().unwrap_or(false) }
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.hwrap.clear();
        self.hmarks.clear();
        self.hlinks.clear();
        self.view = 0;
        self.sel = None;
        self.force = true;
    }

    // Cmd+K: borra pantalla e historial (el shell redibuja el prompt).
    pub fn clear_all(&mut self) {
        let b = self.blank();
        self.cells.fill(b);
        self.wraps.fill(false);
        self.marks.fill(0);
        self.links.fill(Span::default());
        (self.cx, self.cy) = (0, 0);
        self.clear_history();
    }

    // Guarda la fila `y` de la pantalla en el historial. Con el tope lleno reusa el Vec más viejo (sin alocar).
    fn push_hist(&mut self, y: usize) {
        let c = self.cols;
        let fila = &self.cells[y * c..(y + 1) * c];
        let lleno = self.history.len() >= HIST_MAX;
        let mut v = if lleno { self.history.pop_front().unwrap() } else { Vec::with_capacity(c) };
        v.clear();
        v.extend_from_slice(fila);
        self.history.push_back(v);
        self.hwrap.push_back(self.wraps[y]);
        self.hmarks.push_back(self.marks[y]);
        self.hlinks.push_back(self.links[y]);
        if lleno {
            self.hwrap.pop_front();
            self.hlinks.pop_front();
            self.hmarks.pop_front(); // los bloques que se caen del tope desaparecen solos
            // los índices absolutos se corren una línea
            if let Some((a, b)) = &mut self.sel {
                a.0 = a.0.saturating_sub(1);
                b.0 = b.0.saturating_sub(1);
            }
        }
    }

    // Texto entre dos posiciones (inclusive): sin espacios al final de cada línea, unido con '\n'.
    // Entre una fila con wrap suave y su continuación no va '\n'. Las celdas SPACER no cuentan.
    pub fn text_between(&self, a: Pos, b: Pos) -> String {
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        let mut out = String::new();
        let mut nl = false;
        for l in lo.0..=hi.0 {
            let Some(row) = self.line(l) else { break };
            if nl {
                out.push('\n');
            }
            let from = if l == lo.0 { lo.1 } else { 0 };
            let to = if l == hi.0 { hi.1.saturating_add(1) } else { usize::MAX };
            let s: String = row.iter().skip(from).take(to.saturating_sub(from)).filter(|c| c.attrs & SPACER == 0).fold(String::new(), |mut s, c| { c.push_text(&mut s); s });
            if l < hi.0 && self.line_wrap(l) {
                out.push_str(&s);
                nl = false;
            } else {
                out.push_str(s.trim_end());
                nl = true;
            }
        }
        out
    }

    pub fn selection_text(&self) -> Option<String> {
        self.sel_norm().map(|(a, b)| self.text_between(a, b))
    }

    // Rango de la palabra (letras no blancas contiguas) bajo la posición.
    pub fn word_range(&self, (abs, col): Pos) -> (Pos, Pos) {
        let Some(row) = self.line(abs) else { return ((abs, col), (abs, col)) };
        let es = |x: usize| row.get(x).is_some_and(|c| !c.ch.is_whitespace() || c.attrs & SPACER != 0);
        if !es(col) {
            return ((abs, col), (abs, col));
        }
        let (mut a, mut b) = (col, col);
        while a > 0 && es(a - 1) {
            a -= 1;
        }
        while es(b + 1) {
            b += 1;
        }
        ((abs, a), (abs, b))
    }

    // Antes del reflow: si estamos en un prompt (hay una A y ninguna C después hasta el cursor), borra desde
    // la fila del prompt hasta el final, así el redibujo del shell (SIGWINCH) cae en limpio. El cursor no se mueve:
    // zsh sube por su cuenta hasta el inicio del prompt contando filas desde donde cree que está el cursor.
    fn clear_prompt(&mut self) {
        let Some(a) = (0..=self.cy).rev().find(|&y| self.marks[y] & M_A != 0) else { return };
        if self.marks[a..=self.cy].iter().any(|m| m & M_C != 0) {
            return; // hay un comando corriendo
        }
        let (c, d) = (self.cols, self.dblank());
        self.cells[a * c..].fill(d);
        self.wraps[a..].fill(false);
        self.marks[a + 1..].fill(0);
        self.links[a..].fill(Span::default());
        self.marks[a] &= M_A | M_B;
    }

    // Cambia el tamaño. Si el cursor queda fuera, se pierden las filas de ARRIBA
    // (se conservan las de abajo, cerca del cursor) y el cursor las sigue.
    // Si cambia el ancho O el alto en la pantalla principal, se pasa por reflow (así al agrandar el alto
    // vuelven las filas del historial y lo impreso sigue pegado al prompt); la alterna solo recorta.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        self.norm();
        self.sel = None;
        if !self.in_alt && (cols, rows) != (self.cols, self.rows) {
            self.clear_prompt();
            self.reflow(cols, rows);
            let d = self.dblank();
            self.alt = vec![d; cols * rows];
            self.alt_wraps = vec![false; rows];
            self.alt_marks = vec![0; rows];
            self.alt_links = vec![Span::default(); rows];
        } else {
            let shift = (self.cy + 1).saturating_sub(rows);
            let d = self.dblank();
            let copia = |old: &[Cell], (oc, or): (usize, usize)| {
                let mut new = vec![d; cols * rows];
                for y in 0..rows.min(or.saturating_sub(shift)) {
                    for x in 0..cols.min(oc) {
                        new[y * cols + x] = old[(y + shift) * oc + x];
                    }
                }
                new
            };
            let cw = |w: &[bool]| (0..rows).map(|y| w.get(y + shift).copied().unwrap_or(false)).collect::<Vec<bool>>();
            let old = (self.cols, self.rows);
            if !self.in_alt {
                // las filas de arriba que se pierden van al historial
                for y in 0..shift.min(self.rows) {
                    self.push_hist(y);
                }
            }
            self.cells = copia(&self.cells, old);
            self.alt = copia(&self.alt, old);
            self.wraps = cw(&self.wraps);
            self.alt_wraps = cw(&self.alt_wraps);
            let cm = |w: &[u16]| (0..rows).map(|y| w.get(y + shift).copied().unwrap_or(0)).collect::<Vec<u16>>();
            self.marks = cm(&self.marks);
            self.alt_marks = cm(&self.alt_marks);
            let cl = |w: &[Span]| (0..rows).map(|y| w.get(y + shift).copied().unwrap_or_default()).collect::<Vec<Span>>();
            self.links = cl(&self.links);
            self.alt_links = cl(&self.alt_links);
            self.cy -= shift;
        }
        self.view = self.view.min(self.history.len());
        self.force = true;
        self.prev = vec![Cell { ch: '\0', ..BLANK }; cols * rows]; // fuerza redibujar todo
        (self.cols, self.rows) = (cols, rows);
        self.cx = self.cx.min(cols - 1);
        self.cy = self.cy.min(rows - 1);
        (self.top, self.bot) = (0, rows - 1);
        self.saved.0 = self.saved.0.min(cols - 1);
        self.saved.1 = self.saved.1.min(rows - 1);
    }

    // Reflow de la pantalla principal (historial + pantalla): une las filas con wrap en líneas lógicas,
    // las parte al ancho nuevo (sin cortar un carácter ancho), y deja el cursor en el mismo carácter.
    // Lo de abajo del cursor que está vacío se descarta. Lo que sobra por arriba va al historial.
    fn reflow(&mut self, cols: usize, rows: usize) {
        let (oc, h) = (self.cols, self.history.len());
        let d = self.dblank();
        let mut last = self.cy;
        for y in (self.cy + 1..self.rows).rev() {
            if self.cells[y * oc..(y + 1) * oc].iter().any(|c| c.ch != ' ') {
                last = y;
                break;
            }
        }
        let mut out: Vec<(Vec<Cell>, bool)> = Vec::new();
        let (mut omarks, mut cmark) = (Vec::<u16>::new(), 0u16); // las marcas viajan con la línea lógica (a su primera fila)
        let (mut cur, mut off, mut cpos) = (Vec::<Cell>::new(), None::<usize>, None);
        for g in 0..=h + last {
            let (row, wrapped, mk) = if g < h {
                (&self.history[g][..], self.hwrap[g], self.hmarks[g])
            } else {
                let y = g - h;
                (&self.cells[y * oc..(y + 1) * oc], self.wraps[y], self.marks[y])
            };
            cmark = merge_marks(cmark, mk);
            let mut n = row.len();
            if !wrapped {
                while n > 0 && row[n - 1].ch == ' ' && row[n - 1].attrs & (WIDE | SPACER) == 0 {
                    n -= 1;
                }
            }
            let start = cur.len();
            for i in 0..n {
                // un SPACER suelto (relleno cuando un ancho no cabía al final) no se conserva
                if row[i].attrs & SPACER != 0 && !(i > 0 && row[i - 1].attrs & WIDE != 0) {
                    continue;
                }
                cur.push(row[i]);
            }
            if g == h + self.cy {
                off = Some(start + self.cx);
            }
            if !wrapped || g == h + last {
                if let Some(o) = off {
                    cur.resize(cur.len().max(o), d);
                }
                let n0 = out.len();
                if let Some(p) = split_line(&cur, off, cols, d, &mut out) {
                    cpos = Some(p);
                }
                omarks.resize(out.len(), 0);
                omarks[n0] = std::mem::take(&mut cmark);
                cur.clear();
                off = None;
            }
        }
        let (ci, cc) = cpos.unwrap_or((out.len().saturating_sub(1), 0));
        let shift = out.len().saturating_sub(rows).min(ci);
        let mut cells = vec![d; cols * rows];
        let mut wraps = vec![false; rows];
        let mut marks = vec![0u16; rows];
        let mut hist = VecDeque::new();
        let mut hwrap = VecDeque::new();
        let mut hmarks = VecDeque::new();
        for (k, (r, w)) in out.into_iter().enumerate() {
            if k < shift {
                hist.push_back(r);
                hwrap.push_back(w);
                hmarks.push_back(omarks[k]);
            } else if k - shift < rows {
                cells[(k - shift) * cols..(k - shift + 1) * cols].copy_from_slice(&r);
                wraps[k - shift] = w;
                marks[k - shift] = omarks[k];
            }
        }
        while hist.len() > HIST_MAX {
            hist.pop_front();
            hwrap.pop_front();
            hmarks.pop_front();
        }
        (self.history, self.hwrap, self.cells, self.wraps) = (hist, hwrap, cells, wraps);
        (self.hmarks, self.marks) = (hmarks, marks);
        // shortcut: el reflow descarta los enlaces OSC 8 (cambian las columnas); mejor: viajar con la línea lógica como las marcas
        self.hlinks = VecDeque::from(vec![Span::default(); self.history.len()]);
        self.links = vec![Span::default(); rows];
        (self.cols, self.rows) = (cols, rows);
        (self.cx, self.cy) = (cc, ci - shift);
    }

    fn linefeed(&mut self) {
        if self.cy == self.bot {
            self.scroll_up(self.top, 1);
        } else if self.cy + 1 < self.rows {
            self.cy += 1;
        }
    }

    // Reverse index: sube el cursor; si está arriba de la región, baja el contenido.
    fn reverse_index(&mut self) {
        if self.cy == self.top {
            self.scroll_down(self.top, 1);
        } else {
            self.cy = self.cy.saturating_sub(1);
        }
    }

    // Sube n filas el bloque top..=bot (región), limpiando abajo.
    fn scroll_up(&mut self, top: usize, n: usize) {
        let (c, bot) = (self.cols, self.bot);
        let n = n.min(bot + 1 - top);
        // camino rápido (flood tipo `yes`): pantalla completa, una línea → solo giramos `origin`, sin mover memoria
        if top == 0 && bot + 1 == self.rows && n == 1 && !self.in_alt {
            let o = self.origin;
            self.push_hist(o);
            let b = self.blank();
            self.cells[o * c..(o + 1) * c].fill(b);
            self.wraps[o] = false;
            self.marks[o] = 0;
            self.links[o] = Span::default();
            self.origin = (o + 1) % self.rows;
            return;
        }
        self.norm();
        if top == 0 && !self.in_alt {
            for y in 0..n {
                self.push_hist(y);
            }
        }
        self.cells.copy_within((top + n) * c..(bot + 1) * c, top * c);
        self.wraps.copy_within(top + n..bot + 1, top);
        self.wraps[bot + 1 - n..bot + 1].fill(false);
        self.marks.copy_within(top + n..bot + 1, top);
        self.marks[bot + 1 - n..bot + 1].fill(0);
        self.links.copy_within(top + n..bot + 1, top);
        self.links[bot + 1 - n..bot + 1].fill(Span::default());
        let b = self.blank();
        self.cells[(bot + 1 - n) * c..(bot + 1) * c].fill(b);
    }

    // Baja n filas el bloque top..=bot, limpiando arriba.
    fn scroll_down(&mut self, top: usize, n: usize) {
        let (c, bot) = (self.cols, self.bot);
        let n = n.min(bot + 1 - top);
        self.cells.copy_within(top * c..(bot + 1 - n) * c, (top + n) * c);
        self.wraps.copy_within(top..bot + 1 - n, top + n);
        self.wraps[top..top + n].fill(false);
        self.marks.copy_within(top..bot + 1 - n, top + n);
        self.marks[top..top + n].fill(0);
        self.links.copy_within(top..bot + 1 - n, top + n);
        self.links[top..top + n].fill(Span::default());
        let b = self.blank();
        self.cells[top * c..(top + n) * c].fill(b);
    }

    // Borra celdas [from, to) de la fila actual.
    fn clear_row(&mut self, from: usize, to: usize) {
        let i = self.cy * self.cols;
        let b = self.blank();
        self.split_at(i, from);
        self.split_at(i, to);
        self.cells[i + from..i + to].fill(b);
        if to == self.cols {
            self.wraps[self.cy] = false;
        }
        let l = self.links[self.cy];
        if from < l.c1 as usize && to > l.c0 as usize {
            self.links[self.cy] = Span::default(); // borrar el texto del enlace lo quita
        }
    }

    // Si la columna x es la mitad derecha de un carácter ancho, deja las dos mitades en blanco
    // (así un borrado o desplazamiento por el borde no deja mitades sueltas).
    fn split_at(&mut self, base: usize, x: usize) {
        if x > 0 && x < self.cols && self.cells[base + x].attrs & SPACER != 0 && self.cells[base + x - 1].attrs & WIDE != 0 {
            let b = self.blank();
            self.cells[base + x - 1] = b;
            self.cells[base + x] = b;
        }
    }

    // Antes de escribir en las `w` celdas desde el índice `i`: si pisamos una mitad de un par ancho,
    // la otra mitad queda en blanco (no puede quedar una mitad suelta).
    fn clear_halves(&mut self, i: usize, w: usize) {
        for k in i..i + w {
            let a = self.cells[k].attrs;
            if a & (WIDE | SPACER) == 0 {
                continue;
            }
            let b = self.blank();
            let x = k % self.cols;
            if a & WIDE != 0 && x + 1 < self.cols {
                self.cells[k + 1] = b;
            }
            if a & SPACER != 0 && x > 0 && self.cells[k - 1].attrs & WIDE != 0 {
                self.cells[k - 1] = b;
            }
        }
    }

    fn save_cursor(&self) -> Saved {
        (self.cx, self.cy, self.fg, self.bg, self.attrs)
    }

    fn restore_cursor(&mut self, s: Saved) {
        (self.cx, self.cy, self.fg, self.bg, self.attrs) = s;
        self.cx = self.cx.min(self.cols - 1);
        self.cy = self.cy.min(self.rows - 1);
    }

    fn reset(&mut self) {
        let (c, r) = (self.cols, self.rows);
        let replies = std::mem::take(&mut self.replies);
        let (dfg, dbg, pal, dim) = (self.dfg, self.dbg, self.pal, self.dim);
        *self = Grid::new(c, r);
        (self.replies, self.pal, self.dim) = (replies, pal, dim);
        self.set_default_colors(dfg, dbg);
        let d = self.dblank();
        self.cells.fill(d);
        self.alt.fill(d);
        self.prev = vec![Cell { ch: '\0', ..BLANK }; c * r];
    }

    fn set_mode(&mut self, m: usize, on: bool) {
        match m {
            1 => self.app_cursor = on,
            7 => self.autowrap = on,
            25 => self.cursor_visible = on,
            2004 => self.bracketed_paste = on,
            47 | 1047 | 1049 => {
                if on == self.in_alt {
                    return;
                }
                if on && m == 1049 {
                    self.saved_alt = self.save_cursor();
                }
                std::mem::swap(&mut self.cells, &mut self.alt);
                std::mem::swap(&mut self.wraps, &mut self.alt_wraps);
                std::mem::swap(&mut self.marks, &mut self.alt_marks);
                std::mem::swap(&mut self.links, &mut self.alt_links);
                self.in_alt = on;
                (self.top, self.bot) = (0, self.rows - 1);
                if on {
                    let b = self.blank();
                    self.cells.fill(b); // la alterna siempre empieza limpia
                    self.wraps.fill(false);
                    self.marks.fill(0);
                    self.links.fill(Span::default());
                } else if m == 1049 {
                    self.restore_cursor(self.saved_alt);
                }
            }
            _ => {} // ?12, mouse (?1000-?1006) y el resto: se ignoran
        }
    }
}

impl Grid {
    // Si `c` continúa el cluster de la celda recién impresa (ZWJ, lo que sigue a un ZWJ, tono de piel, FE0F, keycap,
    // segundo indicador regional, marca combinante), lo pega ahí y devuelve true. Un emoji angosto que se completa se ensancha a 2 celdas.
    fn attach(&mut self, c: char) -> bool {
        // shortcut: se pega a la celda de la izquierda del cursor aunque el cursor se haya movido ahí (CUP, etc.) sin imprimir; una marca suelta tras un salto es rara, si molesta guardar la posición del último print.
        if self.cx == 0 || self.cx > self.cols {
            return false;
        }
        let fila = (self.origin + self.cy) % self.rows;
        let i = fila * self.cols + self.cx;
        let spacer = self.cells[i - 1].attrs & SPACER != 0;
        if spacer && self.cx < 2 {
            return false;
        }
        let p = if spacer { i - 2 } else { i - 1 };
        let prev = self.cells[p];
        let clustered = prev.attrs & CLUSTER != 0;
        if prev.ch == ' ' && !clustered {
            return false;
        }
        let es_ri = crate::emoji::es_indicador_regional;
        // solo los candidatos piden el texto de la celda anterior (el CJK normal no asigna)
        let cand = matches!(c, ZWJ | FE0F | '\u{FE0E}' | KEYCAP | '\u{1F3FB}'..='\u{1F3FF}') || es_ri(c) || c.width() == Some(0);
        if !cand && !clustered {
            return false;
        }
        let mut txt = if clustered { cluster_text(prev.ch) } else { prev.ch.to_string() };
        let (first, after_zwj) = (txt.chars().next().unwrap_or(' '), txt.ends_with(ZWJ));
        let join = match c {
            ZWJ | FE0F | KEYCAP => true,
            '\u{FE0E}' => return true, // shortcut: presentación de texto, se ignora (queda como estaba)
            '\u{1F3FB}'..='\u{1F3FF}' => crate::emoji::es_emoji(first),
            _ if es_ri(c) => es_ri(prev.ch) && !clustered,
            _ => after_zwj || c.width() == Some(0),
        };
        if !join {
            return false;
        }
        txt.push(c);
        let Some(id) = cluster_id(&txt) else { return true };
        self.cells[p].ch = id;
        self.cells[p].attrs |= CLUSTER;
        // ¿hay que ensanchar? FE0F / tono / keycap / emoji tras ZWJ sobre un carácter angosto (❤️, ☝🏽, 1️⃣)
        let ensancha = match c {
            FE0F | '\u{1F3FB}'..='\u{1F3FF}' => crate::emoji::es_emoji(first),
            KEYCAP => true,
            _ => after_zwj && crate::emoji::es_emoji(first) && crate::emoji::es_emoji(c),
        };
        if ensancha && self.cells[p].attrs & WIDE == 0 && self.cx < self.cols {
            self.clear_halves(i, 1);
            self.cells[p].attrs |= WIDE;
            self.cells[i] = Cell { ch: ' ', fg: self.fg, bg: self.bg, attrs: SPACER };
            self.cx += 1;
            }
        true
    }
}

impl Perform for Grid {
    fn print(&mut self, c: char) {
        self.snap();
        let mut w = 1;
        if !c.is_ascii() {
            if self.attach(c) {
                return;
            }
            w = if crate::emoji::es_indicador_regional(c) { 2 } else { c.width().unwrap_or(1) };
        }
        if w == 0 {
            return; // una marca combinante sin carácter anterior al que pegarse (inicio de línea, tras un movimiento del cursor) se descarta
        }
        if w == 2 && self.cols < 2 {
            w = 1;
        }
        if self.cx + w > self.cols {
            if self.autowrap {
                let fila = (self.origin + self.cy) % self.rows;
                if self.cx < self.cols {
                    // el ancho no cabe en la última columna: relleno y se pasa a la línea siguiente
                    let i = fila * self.cols + self.cx;
                    self.clear_halves(i, 1);
                    self.cells[i] = Cell { ch: ' ', fg: self.fg, bg: self.bg, attrs: SPACER };
                }
                self.wraps[fila] = true;
                self.cx = 0;
                self.linefeed();
            } else if w == 2 {
                return; // shortcut: sin autowrap un ancho en la última columna se pierde
            } else {
                self.cx = self.cols - 1;
            }
        }
        let fila = (self.origin + self.cy) % self.rows;
        let i = fila * self.cols + self.cx;
        self.clear_halves(i, w);
        let (fg, bg) = (self.fg, self.bg);
        if w == 2 {
            self.cells[i] = Cell { ch: c, fg, bg, attrs: self.attrs | WIDE };
            self.cells[i + 1] = Cell { ch: ' ', fg, bg, attrs: SPACER };
        } else {
            self.cells[i] = Cell { ch: c, fg, bg, attrs: self.attrs };
        }
        if self.cur_link != 0 {
            self.marcar_link(fila, w);
        }
        self.cx += w;
    }

    fn execute(&mut self, byte: u8) {
        self.snap();
        match byte {
            b'\n' | 0x0b | 0x0c => self.linefeed(),
            b'\r' => self.cx = 0,
            0x08 => self.cx = self.cx.min(self.cols - 1).saturating_sub(1), // limpia el wrap pendiente
            b'\t' => self.cx = ((self.cx / 8 + 1) * 8).min(self.cols - 1),
            7 => self.evento(GridEvent::Bell),
            _ => {}
        }
    }

    // OSC 0/2 título, 7 cwd, 133 marcas de prompt/comando.
    fn osc_dispatch(&mut self, p: &[&[u8]], _: bool) {
        let rest = || p[1..].join(&b';');
        match p.first().copied() {
            Some(b"0" | b"2") => {
                if let Some(t) = limpiar(&rest()) {
                    self.title = Some(t);
                    self.title_changed = true;
                }
            }
            Some(b"7") => {
                // file://host/ruta -> /ruta
                // shortcut: no se decodifican los %XX de la ruta
                let r = rest();
                let path = r.strip_prefix(b"file://").map_or(&r[..], |x| x.iter().position(|&b| b == b'/').map_or(&x[..0], |i| &x[i..]));
                if let Some(t) = limpiar(path) {
                    self.cwd = Some(t);
                    self.title_changed = true;
                }
            }
            Some(b"8") => {
                // OSC 8 ; params ; URI  (el URI puede traer ';': vte lo partió, se vuelve a unir)
                let uri = p.get(2..).map(|u| u.join(&b';')).unwrap_or_default();
                self.cur_link = if uri.is_empty() { 0 } else { self.link_id(&uri) };
            }
            Some(b"9") => {
                let body = limpiar(&rest()).unwrap_or_default();
                self.evento(GridEvent::Notify { title: String::new(), body });
            }
            Some(b"777") if p.get(1) == Some(&&b"notify"[..]) => {
                let t = |i: usize| p.get(i).and_then(|s| limpiar(s)).unwrap_or_default();
                let body = p.get(3..).map(|b| limpiar(&b.join(&b';')).unwrap_or_default()).unwrap_or_default();
                self.evento(GridEvent::Notify { title: t(2), body });
            }
            Some(b"6973") if p.get(1) == Some(&&b"cmds"[..]) => {
                // nombres separados por espacio (zsh no deja espacios en un nombre de comando útil); reemplaza el conjunto anterior
                let r = p.get(2..).map(|u| u.join(&b';')).unwrap_or_default();
                self.cmds = String::from_utf8_lossy(&r).split(' ').filter(|n| !n.is_empty() && n.len() <= 128).take(CMDS_MAX).map(String::from).collect();
            }
            Some(b"133") if !self.in_alt => {
                let f = match p.get(1).and_then(|s| s.first()) {
                    Some(b'A') => M_A,
                    Some(b'B') => M_B,
                    Some(b'C') => M_C,
                    Some(b'D') => M_D | if self.cx == 0 { M_D0 } else { 0 },
                    _ => return,
                };
                let fila = (self.origin + self.cy) % self.rows;
                self.marks[fila] |= f;
                if f == M_B {
                    self.input_col = self.cx;
                    self.cmd_start = Some((self.history.len() + self.cy, self.cx));
                }
                if f == M_C {
                    self.capturar_comando();
                }
                if f & M_D != 0 {
                    let exit = p.get(2).and_then(|s| std::str::from_utf8(s).ok()?.parse::<i32>().ok());
                    let cmd = self.cmd_text.take().unwrap_or_default();
                    self.evento(GridEvent::CommandDone { cmd, exit });
                }
                if f & M_D != 0 && let Some(e) = p.get(2).and_then(|s| std::str::from_utf8(s).ok()?.parse::<i32>().ok()) && e >= 0 {
                    self.marks[fila] = self.marks[fila] & 0xff | (e.min(254) as u16 + 1) << 8;
                }
                self.force = true;
            }
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _: bool, byte: u8) {
        self.norm();
        if !intermediates.is_empty() {
            return;
        }
        match byte {
            b'7' => self.saved = self.save_cursor(),
            b'8' => self.restore_cursor(self.saved),
            b'D' => self.linefeed(),
            b'E' => {
                self.cx = 0;
                self.linefeed();
            }
            b'M' => self.reverse_index(),
            b'c' => self.reset(),
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, inter: &[u8], ignore: bool, action: char) {
        if ignore {
            return;
        }
        self.snap();
        self.norm();
        let p: Vec<usize> = params.iter().map(|s| s[0] as usize).collect();
        // Primer número; 0 o ausente cuenta como `default`.
        let n = |default: usize| p.first().copied().filter(|&v| v != 0).unwrap_or(default);
        let p0 = p.first().copied().unwrap_or(0);
        match (inter, action) {
            ([b'?'], 'h' | 'l') => {
                for &m in &p {
                    self.set_mode(m, action == 'h');
                }
                return;
            }
            ([b'>'], 'c') => {
                self.replies.extend_from_slice(b"\x1b[>0;10;1c");
                return;
            }
            ([], _) => {}
            _ => return, // otros marcadores (>, <, =, ' ', !...): se ignoran
        }
        let (cols, rows) = (self.cols, self.rows);
        match action {
            'A' => self.cy = self.cy.saturating_sub(n(1)),
            'B' => self.cy = (self.cy + n(1)).min(rows - 1),
            'C' => self.cx = (self.cx + n(1)).min(cols - 1),
            'D' => self.cx = self.cx.min(cols - 1).saturating_sub(n(1)), // limpia el wrap pendiente
            'E' => {
                self.cy = (self.cy + n(1)).min(rows - 1);
                self.cx = 0;
            }
            'F' => {
                self.cy = self.cy.saturating_sub(n(1));
                self.cx = 0;
            }
            'G' => self.cx = (n(1) - 1).min(cols - 1),
            'd' => self.cy = (n(1) - 1).min(rows - 1),
            'H' | 'f' => {
                self.cy = (n(1) - 1).min(rows - 1);
                self.cx = (p.get(1).copied().filter(|&v| v != 0).unwrap_or(1) - 1).min(cols - 1);
            }
            'J' => {
                let b = self.blank();
                match p0 {
                    0 => {
                        self.clear_row(self.cx.min(cols), cols);
                        let i = (self.cy + 1) * cols;
                        self.cells[i..].fill(b);
                        self.wraps[(self.cy + 1).min(rows)..].fill(false);
                        self.marks[(self.cy + 1).min(rows)..].fill(0);
                        self.links[(self.cy + 1).min(rows)..].fill(Span::default());
                    }
                    1 => {
                        self.cells[..self.cy * cols].fill(b);
                        self.wraps[..self.cy].fill(false);
                        self.marks[..self.cy].fill(0);
                        self.links[..self.cy].fill(Span::default());
                        self.clear_row(0, (self.cx + 1).min(cols));
                    }
                    3 => self.clear_history(),
                    _ => {
                        self.cells.fill(b); // 2: toda la pantalla
                        self.wraps.fill(false);
                        self.marks.fill(0);
                        self.links.fill(Span::default());
                    }
                }
            }
            'K' => match p0 {
                0 => self.clear_row(self.cx.min(cols), cols),
                1 => self.clear_row(0, (self.cx + 1).min(cols)),
                _ => self.clear_row(0, cols),
            },
            'L' | 'M' if (self.top..=self.bot).contains(&self.cy) => {
                // IL / DL: insertar o borrar líneas dentro de la región
                if action == 'L' {
                    self.scroll_down(self.cy, n(1));
                } else {
                    self.scroll_up(self.cy, n(1));
                }
                self.cx = 0;
            }
            '@' if self.cx < cols => {
                let n = n(1).min(cols - self.cx);
                let i = self.cy * cols;
                self.split_at(i, self.cx);
                self.cells.copy_within(i + self.cx..i + cols - n, i + self.cx + n);
                self.clear_row(self.cx, self.cx + n);
                if self.cells[i + cols - 1].attrs & WIDE != 0 {
                    self.cells[i + cols - 1] = self.blank(); // se cortó el par por la derecha
                }
            }
            'X' if self.cx < cols => self.clear_row(self.cx, (self.cx + n(1)).min(cols)),
            'P' => {
                // Borrar n caracteres y mover el resto a la izquierda (zsh lo usa al borrar)
                let n = n(1).min(cols - self.cx.min(cols));
                let i = self.cy * cols;
                let cx = self.cx.min(cols);
                self.split_at(i, cx);
                self.split_at(i, cx + n);
                self.cells.copy_within(i + cx + n..i + cols, i + cx);
                self.clear_row(cols - n, cols);
                if cx < cols && self.cells[i + cx].attrs & SPACER != 0 {
                    self.cells[i + cx] = self.blank(); // lo que entró a la izquierda era la mitad derecha de un par
                }
            }
            'S' => self.scroll_up(self.top, n(1)),
            'T' => self.scroll_down(self.top, n(1)),
            'r' => {
                let t = n(1) - 1;
                let b = p.get(1).copied().filter(|&v| v != 0).unwrap_or(rows).min(rows) - 1;
                if t < b {
                    (self.top, self.bot) = (t, b);
                    (self.cx, self.cy) = (0, 0);
                }
            }
            's' => self.saved = self.save_cursor(),
            'u' => self.restore_cursor(self.saved),
            'c' if p0 == 0 => self.replies.extend_from_slice(b"\x1b[?62;22c"),
            'n' => match p0 {
                5 => self.replies.extend_from_slice(b"\x1b[0n"),
                6 => {
                    let r = format!("\x1b[{};{}R", self.cy + 1, self.cx.min(cols - 1) + 1);
                    self.replies.extend_from_slice(r.as_bytes());
                }
                _ => {}
            },
            'm' => self.sgr(params),
            _ => {}
        }
    }
}

impl Grid {
    // SGR: atributos y colores (16, 256 y truecolor, con `;` o con `:`).
    fn sgr(&mut self, params: &Params) {
        let g: Vec<&[u16]> = params.iter().collect();
        if g.is_empty() {
            self.sgr_reset();
        }
        let mut i = 0;
        while i < g.len() {
            let v = g[i][0] as usize;
            match v {
                0 => self.sgr_reset(),
                1 => self.attrs |= BOLD,
                2 => self.attrs |= DIM,
                3 => self.attrs |= ITALIC,
                4 => self.attrs |= UNDERLINE,
                7 => self.attrs |= INVERSE,
                22 => self.attrs &= !(BOLD | DIM),
                23 => self.attrs &= !ITALIC,
                24 => self.attrs &= !UNDERLINE,
                27 => self.attrs &= !INVERSE,
                30..=37 => self.fg = self.pal[v - 30],
                90..=97 => self.fg = self.pal[v - 90 + 8],
                39 => self.fg = self.dfg,
                40..=47 => self.bg = self.pal[v - 40],
                100..=107 => self.bg = self.pal[v - 100 + 8],
                49 => self.bg = self.dbg,
                38 | 48 => {
                    // forma con `:` -> todo viene en el mismo grupo; con `;` -> en los siguientes
                    let sub: Vec<usize> = if g[i].len() > 1 {
                        g[i][1..].iter().map(|&x| x as usize).collect()
                    } else {
                        let mut s = Vec::new();
                        let need = match g.get(i + 1).map(|x| x[0]) { Some(5) => 2, Some(2) => 4, _ => 0 };
                        for k in 1..=need.min(g.len() - 1 - i) {
                            s.push(g[i + k][0] as usize);
                        }
                        i += s.len();
                        s
                    };
                    let color = match sub.as_slice() {
                        [5, n, ..] => Some(palette256(*n, &self.pal)),
                        [2, rest @ ..] if rest.len() >= 3 => {
                            let c = &rest[rest.len() - 3..]; // con `:` puede venir un id de espacio de color
                            Some((c[0].min(255) as u32) << 16 | (c[1].min(255) as u32) << 8 | c[2].min(255) as u32)
                        }
                        _ => None,
                    };
                    if let Some(c) = color {
                        if v == 38 { self.fg = c } else { self.bg = c }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn sgr_reset(&mut self) {
        (self.fg, self.bg, self.attrs) = (self.dfg, self.dbg, 0);
    }
}

// Texto de un OSC: sin caracteres de control, y se ignora si es demasiado largo.
fn limpiar(b: &[u8]) -> Option<String> {
    if b.len() > OSC_MAX {
        return None;
    }
    Some(String::from_utf8_lossy(b).chars().filter(|c| !c.is_control()).collect())
}

// Une las marcas de dos filas de la misma línea lógica (el código de salida es el del último que lo trae).
fn merge_marks(a: u16, b: u16) -> u16 {
    (a | b) & 0xff | if b >> 8 != 0 { b & 0xff00 } else { a & 0xff00 }
}

impl Grid {
    fn evento(&mut self, e: GridEvent) {
        if self.events.len() < EVENTS_MAX {
            self.events.push(e);
        }
    }

    // Texto escrito entre la B y la C (la C llega con el cursor ya en la línea siguiente). Se guarda hasta la D.
    // shortcut: toma el texto de la pantalla, así que un comando de más filas que la pantalla o ya salido al historial se recorta.
    fn capturar_comando(&mut self) {
        let Some(ini) = self.cmd_start.take() else { return };
        self.norm();
        let fin = self.history.len() + self.cy - usize::from(self.cx == 0 && self.cy > 0);
        let t = if fin >= ini.0 { self.text_between(ini, (fin, usize::MAX)).replace('\n', " ") } else { String::new() };
        self.cmd_text = Some(t.trim().chars().take(OSC_MAX).collect());
    }

    // Id (índice + 1) de la URI en la tabla; 0 si es inválida o la tabla está llena.
    fn link_id(&mut self, uri: &[u8]) -> u16 {
        let Ok(u) = std::str::from_utf8(uri) else { return 0 };
        if u.len() > URI_MAX || u.chars().any(|c| c.is_control()) {
            return 0;
        }
        if let Some(i) = self.link_uris.iter().rposition(|x| x == u) {
            return i as u16 + 1;
        }
        if self.link_uris.len() >= LINKS_MAX {
            return 0;
        }
        self.link_uris.push(u.to_string());
        self.link_uris.len() as u16
    }

    // Anota que las `w` celdas recién escritas en la fila física `fila` pertenecen al enlace activo.
    fn marcar_link(&mut self, fila: usize, w: usize) {
        let (c0, c1) = (self.cx as u16, (self.cx + w) as u16);
        let s = &mut self.links[fila];
        if s.id == 0 {
            *s = Span { id: self.cur_link, c0, c1 };
        } else if s.id == self.cur_link && s.c1 == c0 {
            s.c1 = c1;
        }
    }

    // URI del enlace OSC 8 bajo la celda (línea absoluta, columna), si hay.
    pub fn link_at(&self, abs: usize, col: usize) -> Option<&str> {
        let h = self.history.len();
        let s = if abs < h { *self.hlinks.get(abs)? } else { *self.links.get(abs - h)? };
        (s.id != 0 && (s.c0 as usize..s.c1 as usize).contains(&col)).then(|| self.link_uris[s.id as usize - 1].as_str())
    }

    // Bloques de comandos de la pantalla principal, de viejo a nuevo (se derivan de las marcas por fila).
    pub fn blocks(&self) -> Vec<Block> {
        let mut v: Vec<Block> = Vec::new();
        if self.in_alt {
            return v;
        }
        let h = self.history.len();
        for abs in 0..h + self.rows {
            let m = if abs < h { self.hmarks[abs] } else { self.marks[abs - h] };
            if m & 0xff == 0 {
                continue;
            }
            if m & M_C != 0 && let Some(b) = v.last_mut().filter(|b| b.output.is_none() && b.end.is_none()) {
                b.output = Some(abs);
            }
            if m & M_D != 0 && let Some(b) = v.last_mut().filter(|b| b.end.is_none()) {
                b.end = Some(if m & M_D0 != 0 { abs.saturating_sub(1) } else { abs }.max(b.prompt));
                b.exit = (m >> 8 != 0).then(|| (m >> 8) as i32 - 1);
            }
            if m & M_A != 0 {
                if let Some(b) = v.last_mut().filter(|b| b.end.is_none()) {
                    b.end = Some(abs.saturating_sub(1).max(b.prompt)); // el anterior nunca avisó su D
                }
                v.push(Block { prompt: abs, input: None, output: None, end: None, exit: None });
            }
            if m & M_B != 0 && let Some(b) = v.last_mut().filter(|b| b.input.is_none()) {
                b.input = Some(abs);
            }
        }
        v
    }

    // Bytes de flechas que mueven el cursor de zsh a `target`; None si no estamos escribiendo en un prompt.
    pub fn clic_en_linea(&self, target: Pos) -> Option<Vec<u8>> {
        let b = self.blocks().last().copied().filter(|b| b.output.is_none() && b.end.is_none())?;
        let b = (b.input?, self.input_col);
        let cur = (self.last_line(), self.cx);
        if self.in_alt || self.view != 0 || target.0 < b.0 || target.0 > cur.0 {
            return None;
        }
        let h = self.history.len();
        let spacer = |(a, x): Pos| a >= h && self.cells.get((a - h) * self.cols + x).is_some_and(|c| c.attrs & SPACER != 0);
        let (der, n) = pasos(cur, target, b, self.cols, spacer);
        let tecla = match (der, self.app_cursor) {
            (true, true) => "\x1bOC",
            (true, false) => "\x1b[C",
            (false, true) => "\x1bOD",
            (false, false) => "\x1b[D",
        };
        (n > 0).then(|| tecla.repeat(n).into_bytes())
    }

    // Última línea de la pantalla con contenido (para el alto de un bloque en curso).
    pub fn last_line(&self) -> usize {
        self.history.len() + self.cy
    }

    // Líneas absolutas de cada inicio de prompt.
    pub fn prompts(&self) -> Vec<usize> {
        self.blocks().iter().map(|b| b.prompt).collect()
    }

    // Sube/baja la vista al prompt anterior/siguiente al de la fila de arriba, dejándolo arriba del todo.
    // Pasar del último prompt vuelve a la vista en vivo. true si la vista cambió.
    pub fn goto_prompt(&mut self, up: bool) -> bool {
        let (ps, top, h) = (self.prompts(), self.abs_line(0), self.history.len());
        let to = if up { prompt_before(&ps, top) } else { prompt_after(&ps, top) };
        if up && to.is_none() {
            return false;
        }
        let nuevo = to.map_or(0, |p| h.saturating_sub(p)); // sin más prompts: en vivo
        let cambio = nuevo != self.view;
        self.view = nuevo;
        self.force |= cambio;
        cambio
    }

    // Rango de la salida del bloque que contiene la línea `abs` (None si no hay bloque o no tiene salida).
    pub fn block_output_at(&self, abs: usize) -> Option<(Pos, Pos)> {
        let b = self.blocks().into_iter().rev().find(|b| b.prompt <= abs)?;
        let (o, e) = (b.output?, b.end.unwrap_or(self.last_line()));
        (abs <= e && o <= e).then_some(((o, 0), (e, usize::MAX)))
    }

    // Texto de la salida del último bloque terminado.
    pub fn last_output(&self) -> Option<String> {
        let b = self.blocks().into_iter().rev().find(|b| b.end.is_some())?;
        let (o, e) = (b.output?, b.end?);
        (o <= e).then(|| self.text_between((o, 0), (e, usize::MAX)))
    }
}

// Parte una línea lógica en filas de `cols` celdas (un ancho que no cabe pasa entero a la fila siguiente).
// Devuelve dónde quedó el índice `off` (fila dentro de `out`, columna).
fn split_line(line: &[Cell], off: Option<usize>, cols: usize, blank: Cell, out: &mut Vec<(Vec<Cell>, bool)>) -> Option<(usize, usize)> {
    let flush = |row: &mut Vec<Cell>, wrap: bool, out: &mut Vec<(Vec<Cell>, bool)>| {
        row.resize(cols, blank);
        out.push((std::mem::replace(row, Vec::with_capacity(cols)), wrap));
    };
    let mut row: Vec<Cell> = Vec::with_capacity(cols);
    let mut pos = None;
    let mut i = 0;
    while i < line.len() {
        let wide = line[i].attrs & WIDE != 0 && cols >= 2 && i + 1 < line.len();
        let w = if wide { 2 } else { 1 };
        if row.len() + w > cols {
            if row.len() < cols {
                row.push(Cell { attrs: SPACER, ..blank }); // relleno: el ancho no cabía
            }
            flush(&mut row, true, out);
        }
        if off == Some(i) {
            pos = Some((out.len(), row.len()));
        }
        if wide {
            row.push(line[i]);
            row.push(line[i + 1]);
        } else {
            row.push(Cell { attrs: line[i].attrs & !(WIDE | SPACER), ..line[i] });
        }
        i += w;
    }
    if off.is_some() && pos.is_none() {
        if row.len() >= cols {
            flush(&mut row, true, out);
        }
        pos = Some((out.len(), row.len()));
    }
    flush(&mut row, false, out);
    pos
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(g: &mut Grid, s: &str) {
        vte::Parser::new().advance(g, s.as_bytes());
        g.norm();
    }
    fn row(g: &Grid, y: usize) -> String {
        let s: String = g.cells[y * g.cols..(y + 1) * g.cols].iter().map(|c| c.ch).collect();
        s.trim_end().to_string()
    }

    #[test]
    fn nueva_linea() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "hola\r\nmundo");
        assert_eq!((row(&g, 0).as_str(), row(&g, 1).as_str()), ("hola", "mundo"));
    }

    #[test]
    fn retroceso() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "abc\x08X");
        assert_eq!(row(&g, 0), "abX");
    }

    #[test]
    fn limpiar_pantalla() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "hola\r\nmundo\x1b[2J");
        assert!(g.cells.iter().all(|c| c.ch == ' '));
    }

    #[test]
    fn scroll() {
        let mut g = Grid::new(10, 2);
        feed(&mut g, "uno\r\ndos\r\ntres");
        assert_eq!((row(&g, 0).as_str(), row(&g, 1).as_str()), ("dos", "tres"));
    }

    #[test]
    fn historial_y_tope() {
        let mut g = Grid::new(10, 2);
        feed(&mut g, "uno\r\ndos\r\ntres");
        assert_eq!(g.history.len(), 1);
        assert_eq!(g.history[0][0].ch, 'u');
        for _ in 0..HIST_MAX + 5 {
            feed(&mut g, "\r\nx");
        }
        assert_eq!(g.history.len(), HIST_MAX);
    }

    #[test]
    fn alterna_y_region_no_guardan() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "\x1b[?1049hA\r\nB\r\nC\r\nD\r\nE\x1b[?1049l");
        assert_eq!(g.history.len(), 0);
        feed(&mut g, "\x1b[2;3r\x1b[3;1H\n\n");
        assert_eq!(g.history.len(), 0);
    }

    #[test]
    fn vista_lee_historial() {
        let mut g = Grid::new(10, 2);
        feed(&mut g, "uno\r\ndos\r\ntres");
        assert_eq!(g.cell_at(0, 0).ch, 'd');
        assert!(g.scroll_view(1));
        assert_eq!((g.cell_at(0, 0).ch, g.cell_at(0, 1).ch), ('u', 'd'));
        assert!(!g.scroll_view(5) || g.view == 1);
        feed(&mut g, "z");
        assert_eq!(g.view, 0);
    }

    #[test]
    fn texto_entre_dos_lineas() {
        let mut g = Grid::new(10, 2);
        feed(&mut g, "uno dos\r\ntres  \r\ncuatro");
        // abs 0 = "uno dos" (historial), 1 = "tres", 2 = "cuatro"
        assert_eq!(g.text_between((0, 4), (1, 2)), "dos\ntre");
        assert_eq!(g.text_between((1, 2), (0, 4)), "dos\ntre");
        assert_eq!(g.text_between((1, 0), (1, usize::MAX)), "tres");
        assert_eq!(g.word_range((0, 5)), ((0, 4), (0, 6)));
    }

    #[test]
    fn borrar_historial() {
        let mut g = Grid::new(10, 2);
        feed(&mut g, "a\r\nb\r\nc\x1b[3J");
        assert_eq!(g.history.len(), 0);
    }

    #[test]
    fn paleta_personalizada() {
        let mut g = Grid::new(10, 3);
        g.pal[1] = 0x123456;
        feed(&mut g, "\x1b[31mA\x1b[38;5;1mB\x1b[0m\x1b[2J\x1bc\x1b[31mC");
        assert_eq!(g.cells[0].fg, 0x123456); // tras el reset (ESC c) la paleta se conserva
        feed(&mut g, "\x1b[1;1H\x1b[31mA\x1b[38;5;1mB");
        assert_eq!((g.cells[0].fg, g.cells[1].fg), (0x123456, 0x123456));
    }

    #[test]
    fn color_y_cursor() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "\x1b[2;3H\x1b[31mX\x1b[0mY");
        assert_eq!(row(&g, 1), "  XY");
        assert_eq!(g.cells[12].fg, COLORS[1]);
        assert_eq!(g.cells[13].fg, FG);
    }

    #[test]
    fn color_256_y_truecolor() {
        let mut g = Grid::new(10, 2);
        feed(&mut g, "\x1b[38;5;196mA\x1b[48;2;1;2;3mB\x1b[38:2::9:8:7mC\x1b[38;5;244mD");
        assert_eq!(g.cells[0].fg, 0xff0000);
        assert_eq!(g.cells[1].bg, 0x010203);
        assert_eq!(g.cells[2].fg, 0x090807);
        assert_eq!(g.cells[3].fg, 0x808080);
        feed(&mut g, "\x1b[1;4;7mX\x1b[0mY");
        assert_eq!(g.cells[4].attrs, BOLD | UNDERLINE | INVERSE);
        assert_eq!(g.cells[5].attrs, 0);
    }

    #[test]
    fn pantalla_alterna() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "hola\x1b[?1049hvim\x1b[?1049l");
        assert_eq!(row(&g, 0), "hola");
        assert_eq!(g.cx, 4);
    }

    #[test]
    fn region_de_scroll() {
        let mut g = Grid::new(5, 4);
        feed(&mut g, "a\r\nb\r\nc\r\nd\x1b[2;3r\x1b[3;1H\nX");
        assert_eq!((row(&g, 0).as_str(), row(&g, 1).as_str(), row(&g, 2).as_str(), row(&g, 3).as_str()), ("a", "c", "X", "d"));
    }

    #[test]
    fn insertar_y_borrar_lineas() {
        let mut g = Grid::new(5, 4);
        feed(&mut g, "a\r\nb\r\nc\r\nd\x1b[2;1H\x1b[L");
        assert_eq!((row(&g, 1).as_str(), row(&g, 2).as_str(), row(&g, 3).as_str()), ("", "b", "c"));
        feed(&mut g, "\x1b[2M");
        assert_eq!((row(&g, 1).as_str(), row(&g, 2).as_str()), ("c", ""));
    }

    #[test]
    fn respuesta_cpr() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "ab\x1b[6n\x1b[c");
        assert_eq!(g.replies, b"\x1b[1;3R\x1b[?62;22c");
    }

    #[test]
    fn ancho_ocupa_dos_celdas() {
        let mut g = Grid::new(10, 2);
        feed(&mut g, "a世b");
        assert_eq!((g.cells[1].ch, g.cells[1].attrs), ('世', WIDE));
        assert_eq!((g.cells[2].ch, g.cells[2].attrs), (' ', SPACER));
        assert_eq!((g.cells[3].ch, g.cx), ('b', 4));
        feed(&mut g, "\u{301}"); // combinante: no ocupa celda
        assert_eq!(g.cx, 4);
    }

    #[test]
    fn fe0f_ensancha_la_celda_anterior() {
        let mut g = Grid::new(10, 2);
        feed(&mut g, "a❤\u{FE0F}b");
        assert_eq!((cluster_text(g.cells[1].ch), g.cells[1].attrs), ("❤\u{FE0F}".to_string(), WIDE | CLUSTER));
        assert_eq!((g.cells[2].ch, g.cells[2].attrs), (' ', SPACER));
        assert_eq!((g.cells[3].ch, g.cx), ('b', 4));
        feed(&mut g, "\r🚀\u{FE0F}"); // ya era ancho: no cambia
        assert_eq!(g.cx, 2);
    }

    #[test]
    fn secuencias_se_copian_enteras() {
        let mut g = Grid::new(20, 2);
        feed(&mut g, "🇨🇴👍\u{1F3FD}👨\u{200D}👩x");
        let s: String = g.cells.iter().take(8).filter(|c| c.attrs & SPACER == 0).fold(String::new(), |mut s, c| { c.push_text(&mut s); s });
        assert_eq!(s.trim_end(), "🇨🇴👍🏽👨\u{200D}👩x");
    }

    #[test]
    fn ancho_en_ultima_columna_salta() {
        let mut g = Grid::new(5, 2);
        feed(&mut g, "abcd世");
        assert_eq!(row(&g, 0), "abcd");
        assert_eq!((g.cells[5].ch, g.cells[5].attrs, g.cy, g.cx), ('世', WIDE, 1, 2));
        assert!(g.wraps[0]);
    }

    #[test]
    fn pisar_mitad_borra_la_otra() {
        let mut g = Grid::new(10, 2);
        feed(&mut g, "世\x1b[1;2Hx");
        assert_eq!((g.cells[0].ch, g.cells[0].attrs, g.cells[1].ch), (' ', 0, 'x'));
        let mut g = Grid::new(10, 2);
        feed(&mut g, "世\x1b[1;1Hx");
        assert_eq!((g.cells[0].ch, g.cells[1].ch, g.cells[1].attrs), ('x', ' ', 0));
        let mut g = Grid::new(10, 2);
        feed(&mut g, "世\x1b[1;2H\x1b[X"); // ECH sobre el spacer
        assert!(g.cells.iter().all(|c| c.attrs == 0));
    }

    #[test]
    fn texto_salta_spacer_y_une_wrap() {
        let mut g = Grid::new(5, 3);
        feed(&mut g, "ab世cdefgh\r\nij");
        assert_eq!(g.text_between((0, 0), (2, 4)), "ab世cdefgh\nij");
        assert_eq!(g.text_between((0, 0), (0, 4)), "ab世c");
    }

    #[test]
    fn reflow_angosto_a_ancho() {
        let mut g = Grid::new(5, 4);
        feed(&mut g, "abcdefgh");
        assert_eq!((g.cx, g.cy), (3, 1));
        g.resize(10, 4);
        assert_eq!((row(&g, 0).as_str(), row(&g, 1).as_str()), ("abcdefgh", ""));
        assert_eq!((g.cx, g.cy), (8, 0));
    }

    #[test]
    fn reflow_ancho_a_angosto_con_cursor() {
        let mut g = Grid::new(10, 4);
        feed(&mut g, "abcdefgh\x1b[1;7H"); // cursor sobre la 'g'
        g.resize(5, 4);
        assert_eq!((row(&g, 0).as_str(), row(&g, 1).as_str()), ("abcde", "fgh"));
        assert_eq!((g.cx, g.cy), (1, 1));
        assert_eq!(g.cells[g.cy * 5 + g.cx].ch, 'g');
        g.resize(10, 4);
        assert_eq!(row(&g, 0), "abcdefgh");
    }

    #[test]
    fn reflow_no_parte_anchos() {
        let mut g = Grid::new(10, 4);
        feed(&mut g, "abcd世e");
        g.resize(5, 4);
        assert_eq!((row(&g, 0).as_str(), g.cells[5].attrs), ("abcd", WIDE));
        g.resize(10, 4);
        assert_eq!((g.cells[4].ch, g.cells[5].attrs, g.cells[6].ch), ('世', SPACER, 'e'));
    }

    #[test]
    fn reflow_historial() {
        let mut g = Grid::new(5, 2);
        feed(&mut g, "abcdefgh\r\nklm\r\nxy");
        assert_eq!(g.history.len(), 2);
        g.resize(10, 2);
        assert_eq!(g.history.len(), 1);
        let h: String = g.history[0].iter().map(|c| c.ch).collect();
        assert_eq!(h.trim_end(), "abcdefgh");
        assert_eq!((row(&g, 0).as_str(), row(&g, 1).as_str(), g.cy), ("klm", "xy", 1));
    }

    // Texto visible (historial + pantalla) para buscar números sueltos.
    fn todo(g: &Grid) -> String {
        let h: Vec<String> = g.history.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>().trim_end().to_string()).collect();
        let v: Vec<String> = (0..g.rows).map(|y| row(g, y)).collect();
        format!("{}\n{}", h.join("\n"), v.join("\n"))
    }

    // Simula una pasada de arrastre: muchos resize + el redibujo del prompt que hace zsh tras cada SIGWINCH.
    #[test]
    fn arrastre_con_redibujo_de_zsh() {
        let mut g = Grid::new(40, 10);
        feed(&mut g, "$ seq 1 50\r\n");
        for i in 1..=50 {
            feed(&mut g, &format!("{i}\r\n"));
        }
        feed(&mut g, "$ ");
        for w in (20..=40).rev().chain(20..=60) {
            g.resize(w, 10);
            feed(&mut g, "\r\x1b[J$ ");
            let t = todo(&g);
            for n in 1..=50 {
                assert!(t.lines().any(|l| l.trim() == n.to_string()), "se perdió {n} con ancho {w}\n{t}");
            }
            assert_eq!(row(&g, g.cy), "$", "ancho {w}");
            assert_eq!(row(&g, g.cy - 1), "50", "ancho {w}: lo impreso debe quedar sobre el prompt");
        }
    }

    #[test]
    fn arrastre_linea_larga() {
        let mut g = Grid::new(40, 10);
        feed(&mut g, &format!("$ printf\r\n{}\r\n$ ", "x".repeat(300)));
        for w in (10..=40).rev().chain(10..=80) {
            g.resize(w, 10);
            feed(&mut g, "\r\x1b[J$ ");
            let xs = todo(&g).chars().filter(|&c| c == 'x').count();
            assert_eq!(xs, 300, "ancho {w}");
            assert_eq!(row(&g, g.cy), "$", "ancho {w}");
        }
    }

    // zsh de verdad: tras SIGWINCH sube (filas que ocupaba el prompt al ancho ANTERIOR - 1), borra hasta el final y redibuja.
    fn arrastre_zsh(plen: usize) {
        let prompt = "p".repeat(plen);
        let mut g = Grid::new(40, 10);
        for i in 1..=50 {
            feed(&mut g, &format!("{i}\r\n"));
        }
        feed(&mut g, &prompt);
        let mut filas = plen.div_ceil(40).max(1);
        for (w, h) in (20..=40).rev().chain(20..=70).zip((6..=10).rev().chain(6..=12).cycle()) {
            g.resize(w, h);
            feed(&mut g, &format!("\r{}\x1b[J{prompt}", "\x1b[A".repeat(filas - 1)));
            filas = plen.div_ceil(w).max(1);
            let t = todo(&g);
            for n in 1..=50 {
                assert!(t.lines().any(|l| l.trim() == n.to_string()), "plen {plen}: se perdió {n} con {w}x{h}\n{t}");
            }
        }
    }

    #[test]
    fn arrastre_zsh_prompt_corto() {
        arrastre_zsh(5);
    }

    #[test]
    fn arrastre_zsh_prompt_largo() {
        for p in [45, 60, 70, 90] {
            arrastre_zsh(p);
        }
    }

    // Achicar la altura manda filas al historial; al agrandar deben volver (el prompt sigue bajo lo impreso).
    #[test]
    fn altura_devuelve_historial() {
        let mut g = Grid::new(20, 10);
        for i in 1..=30 {
            feed(&mut g, &format!("{i}\r\n"));
        }
        feed(&mut g, "$ ");
        for h in (4..10).rev().chain(4..=14) {
            g.resize(20, h);
            feed(&mut g, "\r\x1b[J$ ");
            assert_eq!(row(&g, g.cy), "$", "alto {h}");
            assert_eq!(row(&g, g.cy - 1), "30", "alto {h}: lo impreso debe quedar sobre el prompt");
            for n in 1..=30 {
                assert!(todo(&g).lines().any(|l| l == n.to_string()), "se perdió {n} con alto {h}");
            }
        }
        // con 14 filas caben 14: debe verse del 18 al 30 + prompt (nada oculto en el historial teniendo sitio)
        assert_eq!(row(&g, 0), "18");
    }

    #[test]
    fn colores_por_defecto() {
        let mut g = Grid::new(5, 2);
        feed(&mut g, "a");
        g.set_default_colors(0x111111, 0x222222);
        feed(&mut g, "b\x1b[K");
        assert_eq!((g.cells[0].fg, g.cells[1].fg, g.cells[1].bg, g.cells[2].bg), (FG, 0x111111, 0x222222, 0x222222));
    }

    #[test]
    fn borrar_hasta_cursor_con_wrap_pendiente() {
        let mut g = Grid::new(5, 2);
        feed(&mut g, "abcde\x1b[1K");
        assert_eq!(row(&g, 0), "");
        let mut g = Grid::new(5, 2);
        feed(&mut g, "abcde\x08\x08X");
        assert_eq!(row(&g, 0), "abXde");
    }

    // Un comando completo: prompt, entrada, salida y fin con código.
    fn cmd(g: &mut Grid, out: &str, exit: i32) {
        feed(g, &format!("\x1b]133;A\x07$ \x1b]133;B\x07cmd\r\n\x1b]133;C\x07{out}\x1b]133;D;{exit}\x07"));
    }

    #[test]
    fn marcas_crean_bloques() {
        let mut g = Grid::new(20, 10);
        cmd(&mut g, "hola\r\n", 0);
        cmd(&mut g, "", 2); // `false`: sin salida
        feed(&mut g, "\x1b]133;A\x1b\\$ "); // prompt nuevo (terminado con ST)
        let b = g.blocks();
        assert_eq!(b.len(), 3);
        assert_eq!((b[0].prompt, b[0].input, b[0].output, b[0].end, b[0].exit), (0, Some(0), Some(1), Some(1), Some(0)));
        assert_eq!((b[1].prompt, b[1].output, b[1].end, b[1].exit), (2, Some(3), Some(2), Some(2)));
        assert_eq!((b[2].prompt, b[2].end, b[2].exit), (3, None, None));
        assert_eq!(g.block_output_at(1), Some(((1, 0), (1, usize::MAX))));
        assert_eq!(g.block_output_at(2), None); // sin salida
        assert_eq!(g.last_output().as_deref(), None); // el último terminado (`false`) no tiene salida
    }

    #[test]
    fn bloques_pasan_al_historial() {
        let mut g = Grid::new(20, 4);
        cmd(&mut g, "a\r\n", 0);
        feed(&mut g, "\r\n\r\n\r\n\r\n");
        cmd(&mut g, "b\r\n", 1);
        assert!(g.history.len() > 3);
        let b = g.blocks();
        assert_eq!((b.len(), b[0].prompt, b[0].exit, b[1].exit), (2, 0, Some(0), Some(1)));
        assert_eq!(g.last_output().as_deref(), Some("b"));
    }

    #[test]
    fn tope_de_historial_descarta_bloques() {
        let mut g = Grid::new(10, 3);
        cmd(&mut g, "x\r\n", 0);
        for _ in 0..HIST_MAX + 5 {
            feed(&mut g, "\n");
        }
        assert_eq!(g.history.len(), HIST_MAX);
        assert!(g.blocks().is_empty());
        cmd(&mut g, "y\r\n", 3);
        assert_eq!(g.blocks().iter().map(|b| b.exit).collect::<Vec<_>>(), vec![Some(3)]);
    }

    #[test]
    fn borrar_limpia_marcas() {
        let mut g = Grid::new(10, 3);
        cmd(&mut g, "x\r\n", 0);
        feed(&mut g, "\n\n\n\n");
        g.clear_all();
        assert!(g.blocks().is_empty());
        cmd(&mut g, "x\r\n", 0);
        feed(&mut g, "\x1b[3J");
        assert!(g.history.is_empty() && g.blocks().len() == 1);
    }

    #[test]
    fn reflow_mantiene_marcas() {
        let mut g = Grid::new(20, 8);
        feed(&mut g, "\x1b]133;A\x07$ \x1b]133;B\x07aaaaaaaaaabbbbbbbbbbcccc\r\n\x1b]133;C\x07out\r\n\x1b]133;D;7\x07");
        let antes = g.blocks();
        assert_eq!((antes[0].output, antes[0].end), (Some(2), Some(2)));
        g.resize(10, 8); // la línea de prompt ocupa ahora 3 filas
        let b = g.blocks();
        assert_eq!((b[0].prompt, b[0].input, b[0].output, b[0].end, b[0].exit), (0, Some(0), Some(3), Some(3), Some(7)));
        assert_eq!(g.text_between((3, 0), (3, 9)), "out");
        g.resize(40, 8);
        let b = g.blocks();
        assert_eq!((b[0].output, b[0].end), (Some(1), Some(1)));
    }

    #[test]
    fn titulo_y_cwd() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "\x1b]2;mi\x01 t\x07");
        assert_eq!(g.title.as_deref(), Some("mi t")); // sin controles
        assert!(std::mem::take(&mut g.title_changed));
        feed(&mut g, "\x1b]0;a;b\x07");
        assert_eq!(g.title.as_deref(), Some("a;b"));
        feed(&mut g, &format!("\x1b]2;{}\x07", "x".repeat(2000)));
        assert_eq!(g.title.as_deref(), Some("a;b")); // demasiado largo: se ignora
        feed(&mut g, "\x1b]7;file://host/Users/yo/dir\x07");
        assert_eq!(g.cwd.as_deref(), Some("/Users/yo/dir"));
    }

    #[test]
    fn resize_en_prompt_borra_desde_el_prompt() {
        let mut g = Grid::new(20, 8);
        feed(&mut g, "viejo\r\n\x1b]133;A\x07$ \x1b]133;B\x07un comando largo de verdad");
        g.resize(10, 8);
        assert_eq!(row(&g, 0), "viejo");
        assert!((1..8).all(|y| row(&g, y).is_empty()), "{:?}", todo(&g));
        assert_eq!(g.blocks()[0].prompt, 1);
        // corriendo un comando (hay C): no se toca
        let mut g = Grid::new(20, 8);
        feed(&mut g, "\x1b]133;A\x07$ x\r\n\x1b]133;C\x07salida");
        g.resize(10, 8);
        assert_eq!(row(&g, 1), "salida");
    }

    #[test]
    fn prompt_anterior_y_siguiente() {
        let p = [3, 10, 20];
        assert_eq!(prompt_before(&p, 10), Some(3));
        assert_eq!(prompt_before(&p, 3), None);
        assert_eq!(prompt_after(&p, 10), Some(20));
        assert_eq!(prompt_after(&p, 20), None);
        let mut g = Grid::new(10, 3);
        for _ in 0..4 {
            cmd(&mut g, "o\r\n", 0);
            feed(&mut g, "\r\n");
        }
        assert!(g.goto_prompt(true));
        assert!(g.prompts().contains(&g.abs_line(0)));
        while g.goto_prompt(false) && g.view > 0 {}
        assert_eq!(g.view, 0);
    }

    #[test]
    fn pasos_misma_fila_y_clamp() {
        let no = |_: Pos| false;
        assert_eq!(pasos((0, 10), (0, 7), (0, 2), 20, no), (false, 3));
        assert_eq!(pasos((0, 5), (0, 9), (0, 2), 20, no), (true, 4));
        assert_eq!(pasos((0, 5), (0, 0), (0, 2), 20, no), (false, 3)); // antes de B: se recorta a B
        assert_eq!(pasos((0, 5), (0, 5), (0, 2), 20, no).1, 0);
    }
    #[test]
    fn pasos_filas_con_wrap_y_anchos() {
        let no = |_: Pos| false;
        assert_eq!(pasos((2, 3), (1, 18), (1, 2), 20, no), (false, 5)); // 3 + 2
        assert_eq!(pasos((1, 18), (2, 3), (1, 2), 20, no), (true, 5));
        // ancho en (0,4)+(0,5)=spacer: ir de 3 a 7 cuenta 3 (no 4); apuntar al spacer cae en el ancho
        let sp = |p: Pos| p == (0, 5);
        assert_eq!(pasos((0, 3), (0, 7), (0, 0), 20, sp), (true, 3));
        assert_eq!(pasos((0, 3), (0, 5), (0, 0), 20, sp), (true, 1));
    }
    #[test]
    fn clic_en_linea_solo_en_prompt() {
        let mut g = Grid::new(20, 8);
        feed(&mut g, "\x1b]133;A\x07$ \x1b]133;B\x07hola");
        assert_eq!(g.clic_en_linea((0, 3)), Some(b"\x1b[D".repeat(3)));
        assert_eq!(g.clic_en_linea((0, 0)), Some(b"\x1b[D".repeat(4))); // recorta a B (col 2)
        assert_eq!(g.clic_en_linea((0, 6)), None); // ya está ahí
        feed(&mut g, "\r\n\x1b]133;C\x07");
        assert_eq!(g.clic_en_linea((0, 3)), None); // corre un comando
    }

    // Cada secuencia: ocupa 1 celda base + SPACER (2 celdas, como un emoji ancho) y al copiar sale idéntica.
    const CLUSTERS_T: [&str; 7] = ["🇨🇴", "👍🏽", "👨\u{200D}👩\u{200D}👧", "🏳\u{FE0F}\u{200D}🌈", "🧑\u{200D}💻", "1\u{FE0F}\u{20E3}", "❤\u{FE0F}"];

    #[test]
    fn cluster_ocupa_dos_celdas_y_se_copia_entero() {
        for s in CLUSTERS_T {
            let mut g = Grid::new(10, 3);
            feed(&mut g, &format!("a{s}b"));
            assert_eq!(g.cells[1].attrs & (WIDE | SPACER | CLUSTER), WIDE | CLUSTER, "{s:?}");
            assert_eq!(g.cells[2].attrs & SPACER, SPACER, "{s:?}");
            assert_eq!((g.cells[3].ch, g.cx), ('b', 4), "{s:?}: no debe quedar nada suelto");
            assert_eq!(g.text_between((0, 0), (0, 9)), format!("a{s}b"), "{s:?}");
            assert_eq!(cluster_text(g.cells[1].ch), s);
        }
    }

    #[test]
    fn dos_banderas_seguidas_son_dos_clusters() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "🇨🇴🇲🇽");
        assert_eq!(g.cx, 4);
        assert_eq!(g.text_between((0, 0), (0, 9)), "🇨🇴🇲🇽");
    }

    #[test]
    fn acento_combinante_se_pega_a_la_letra() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "ae\u{301}b");
        assert_eq!((g.cx, g.cells[1].attrs), (3, CLUSTER));
        assert_eq!(cluster_text(g.cells[1].ch), "e\u{301}");
        assert_eq!(g.cells[2].ch, 'b');
        assert_eq!(g.text_between((0, 0), (0, 9)), "ae\u{301}b");
        // sin base (inicio de línea) se descarta como antes
        feed(&mut g, "\r\n\u{301}x");
        assert_eq!((g.cells[10].ch, g.cells[11].ch), ('x', ' '));
    }

    #[test]
    fn cluster_no_se_pega_a_un_espacio() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "ab\x1b[1;1H\u{301}\x1b[1;5H\u{200D}");
        assert_eq!(g.text_between((0, 0), (0, 9)), "ab");
    }

    #[test]
    fn cluster_sobrevive_a_historial_y_reflow() {
        let mut g = Grid::new(6, 2);
        let all: String = CLUSTERS_T.concat();
        feed(&mut g, &format!("x{all}y\r\n1\r\n2\r\n3\r\n"));
        // todo salió por arriba al historial (la selección copia historial + pantalla)
        let h = g.history.len();
        assert!(h >= 3, "history = {h}");
        let todo = g.text_between((0, 0), (h + 1, 5)).trim_end().to_string();
        assert_eq!(todo, format!("x{all}y\n1\n2\n3"));
        for cols in [4, 9, 20, 6] {
            g.resize(cols, 2);
            g.norm();
            let todo = g.text_between((0, 0), (g.history.len() + 1, cols - 1)).trim_end().to_string();
            assert_eq!(todo, format!("x{all}y\n1\n2\n3"), "cols = {cols}");
        }
    }

    #[test]
    fn campana_y_notificaciones() {
        let mut g = Grid::new(20, 3);
        feed(&mut g, "a\x07\x1b]9;hola mundo\x07\x1b]777;notify;Titulo;cuerpo; con punto y coma\x07\x1b]777;otra;x;y\x07");
        assert_eq!(g.events, vec![
            GridEvent::Bell,
            GridEvent::Notify { title: String::new(), body: "hola mundo".into() },
            GridEvent::Notify { title: "Titulo".into(), body: "cuerpo; con punto y coma".into() },
        ]);
        assert_eq!(row(&g, 0), "a"); // el BEL del final de un OSC no es campana
        let mut g = Grid::new(20, 3);
        feed(&mut g, "\x1b]9;x\x1b\\"); // terminado con ST
        assert_eq!(g.events, vec![GridEvent::Notify { title: String::new(), body: "x".into() }]);
    }

    #[test]
    fn eventos_tienen_tope() {
        let mut g = Grid::new(20, 3);
        feed(&mut g, &"\x07".repeat(1000));
        assert_eq!(g.events.len(), EVENTS_MAX);
    }

    #[test]
    fn comando_terminado_con_texto_y_codigo() {
        let mut g = Grid::new(30, 5);
        feed(&mut g, "\x1b]133;A\x07$ \x1b]133;B\x07git status\r\n\x1b]133;C\x07salida\r\n\x1b]133;D;2\x07");
        assert_eq!(g.events, vec![GridEvent::CommandDone { cmd: "git status".into(), exit: Some(2) }]);
        g.events.clear();
        feed(&mut g, "\x1b]133;A\x07$ \x1b]133;B\x07\r\n\x1b]133;C\x07\x1b]133;D\x07"); // comando vacío, sin código
        assert_eq!(g.events, vec![GridEvent::CommandDone { cmd: String::new(), exit: None }]);
    }

    #[test]
    fn enlaces_osc8() {
        let mut g = Grid::new(20, 3);
        feed(&mut g, "ab\x1b]8;;https://x.dev/a;b\x1b\\link\x1b]8;;\x1b\\cd");
        assert_eq!(g.link_at(g.history.len(), 1), None);
        assert_eq!(g.link_at(0, 2), Some("https://x.dev/a;b")); // el ';' del URI se conserva
        assert_eq!(g.link_at(0, 5), Some("https://x.dev/a;b"));
        assert_eq!(g.link_at(0, 6), None);
        // el mismo URI (con otros parámetros) no crece la tabla
        feed(&mut g, "\r\n\x1b]8;id=1;https://x.dev/a;b\x07z\x1b]8;;\x07q");
        assert_eq!(g.link_uris, vec!["https://x.dev/a;b"]);
        assert_eq!(g.link_at(1, 0), Some("https://x.dev/a;b"));
        assert_eq!(g.link_at(1, 1), None);
    }

    #[test]
    fn enlaces_sobreviven_al_scroll_y_la_alterna() {
        let mut g = Grid::new(10, 2);
        feed(&mut g, "\x1b]8;;http://a\x07uno\x1b]8;;\x07\r\ndos\r\ntres\r\ncuatro"); // sube `uno` al historial
        assert_eq!(g.history.len(), 2);
        assert_eq!(g.link_at(0, 1), Some("http://a"));
        feed(&mut g, "\x1b[?1049h\x1b[H\x1b]8;;http://b\x07alt\x1b]8;;\x07");
        assert_eq!(g.link_at(g.history.len(), 1), Some("http://b"));
        feed(&mut g, "\x1b[?1049l");
        assert_eq!(g.link_at(g.history.len(), 1), None); // la principal no tiene el de la alterna
        assert_eq!(g.link_at(0, 1), Some("http://a"));
        feed(&mut g, "\x1b[2J\x1b[H");
        assert_eq!(g.link_at(g.history.len(), 0), None);
    }

    #[test]
    fn enlace_se_quita_al_borrar_y_reflow_lo_suelta() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "\x1b]8;;http://a\x07uno\x1b]8;;\x07\x1b[2K");
        assert_eq!(g.link_at(0, 0), None);
        feed(&mut g, "\x1b]8;;http://a\x07uno\x1b]8;;\x07");
        g.resize(6, 3);
        assert_eq!(g.link_at(0, 0), None); // shortcut documentado: el reflow descarta los enlaces
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    // Mide el parseo de `yes` (líneas "y\n"): cargo test --release -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_yes() {
        let data = "y\n".repeat(512 * 1024); // 1 MB
        let mut g = Grid::new(120, 40);
        let mut p = vte::Parser::new();
        let t = std::time::Instant::now();
        p.advance(&mut g, data.as_bytes());
        g.norm();
        let s = t.elapsed().as_secs_f64();
        println!("yes: {:.3}s, {:.1} MB/s", s, data.len() as f64 / 1e6 / s);
    }
}
