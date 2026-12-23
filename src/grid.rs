use std::collections::VecDeque;
use vte::{Params, Perform};

// shortcut: historial de 10_000 filas, cada una una Vec<Cell> (~16 bytes/celda); subir si hace falta, o comprimir.
const HIST_MAX: usize = 10_000;
// Posición absoluta: (línea, columna). La línea 0 es la más vieja del historial.
pub type Pos = (usize, usize);

pub const FG: u32 = 0xdddddd;
pub const BG: u32 = 0x0b2a4a;
// 8 colores normales + 8 brillantes
pub const COLORS: [u32; 16] = [
    0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5,
    0x666666, 0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xffffff,
];

// atributos de texto: un bit cada uno
pub const BOLD: u8 = 1;
pub const DIM: u8 = 2;
pub const ITALIC: u8 = 4; // se guarda, no se dibuja
pub const UNDERLINE: u8 = 8;
pub const INVERSE: u8 = 16;

#[derive(Clone, Copy, PartialEq)]
pub struct Cell {
    pub ch: char,
    pub fg: u32,
    pub bg: u32,
    pub attrs: u8,
}
const BLANK: Cell = Cell { ch: ' ', fg: FG, bg: BG, attrs: 0 };

// Color de la paleta de 256: 16 base + cubo 6x6x6 + 24 grises.
fn palette256(n: usize) -> u32 {
    match n {
        0..=15 => COLORS[n],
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
    history: VecDeque<Vec<Cell>>, // filas que salieron por arriba (pantalla principal)
    pub view: usize,          // líneas que estamos scrolleadas hacia atrás (0 = en vivo)
    sel: Option<(Pos, Pos)>,  // selección, en coordenadas absolutas
    force: bool,              // redibujar todo en la próxima vez
    origin: usize,            // scroll barato: la fila lógica 0 está en la física `origin` (ver scroll_up); fuera del parser siempre 0
}

impl Grid {
    pub fn new(cols: usize, rows: usize) -> Grid {
        Grid {
            cols, rows, cells: vec![BLANK; cols * rows], alt: vec![BLANK; cols * rows], in_alt: false,
            cx: 0, cy: 0, fg: FG, bg: BG, attrs: 0, top: 0, bot: rows - 1,
            saved: (0, 0, FG, BG, 0), saved_alt: (0, 0, FG, BG, 0),
            prev: vec![BLANK; cols * rows], prev_cur: (0, 0, true),
            app_cursor: false, autowrap: true, cursor_visible: true, focused: true, blink_on: true, bracketed_paste: false, replies: Vec::new(),
            history: VecDeque::new(), view: 0, sel: None, force: false, origin: 0,
        }
    }

    // Una celda vacía con el fondo actual (como xterm: borrar usa el color de fondo).
    // Deja las filas en orden físico (origin = 0). Hay que llamarlo antes de tocar `cells` por índice lineal.
    pub fn norm(&mut self) {
        if self.origin != 0 {
            self.cells.rotate_left(self.origin * self.cols);
            self.origin = 0;
        }
    }

    fn blank(&self) -> Cell {
        Cell { ch: ' ', fg: self.fg, bg: self.bg, attrs: 0 }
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

    pub fn is_alt(&self) -> bool {
        self.in_alt
    }

    // Línea absoluta (historial primero, luego la pantalla).
    fn line(&self, abs: usize) -> Option<&[Cell]> {
        let h = self.history.len();
        if abs < h {
            Some(&self.history[abs])
        } else if abs - h < self.rows {
            Some(&self.cells[(abs - h) * self.cols..(abs - h + 1) * self.cols])
        } else {
            None
        }
    }

    // Línea absoluta de la fila `y` de la pantalla tal como se ve ahora (con el scroll).
    pub fn abs_line(&self, y: usize) -> usize {
        self.history.len().saturating_sub(self.view) + y
    }

    // La celda que se ve en (x, y), mirando el historial si view > 0.
    pub fn cell_at(&self, x: usize, y: usize) -> Cell {
        self.line(self.abs_line(y)).and_then(|r| r.get(x)).copied().unwrap_or(BLANK)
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

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.view = 0;
        self.sel = None;
        self.force = true;
    }

    // Cmd+K: borra pantalla e historial (el shell redibuja el prompt).
    pub fn clear_all(&mut self) {
        let b = self.blank();
        self.cells.fill(b);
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
        if lleno {
            // los índices absolutos se corren una línea
            if let Some((a, b)) = &mut self.sel {
                a.0 = a.0.saturating_sub(1);
                b.0 = b.0.saturating_sub(1);
            }
        }
    }

    // Texto entre dos posiciones (inclusive): sin espacios al final de cada línea, unido con '\n'.
    // shortcut: no sabemos qué líneas son wrap suave, así que siempre ponemos '\n'.
    pub fn text_between(&self, a: Pos, b: Pos) -> String {
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        let mut out = Vec::new();
        for l in lo.0..=hi.0 {
            let Some(row) = self.line(l) else { break };
            let from = if l == lo.0 { lo.1 } else { 0 };
            let to = if l == hi.0 { hi.1.saturating_add(1) } else { usize::MAX };
            let s: String = row.iter().skip(from).take(to.saturating_sub(from)).map(|c| c.ch).collect();
            out.push(s.trim_end().to_string());
        }
        out.join("\n")
    }

    pub fn selection_text(&self) -> Option<String> {
        self.sel_norm().map(|(a, b)| self.text_between(a, b))
    }

    // Rango de la palabra (letras no blancas contiguas) bajo la posición.
    pub fn word_range(&self, (abs, col): Pos) -> (Pos, Pos) {
        let Some(row) = self.line(abs) else { return ((abs, col), (abs, col)) };
        let es = |x: usize| row.get(x).is_some_and(|c| !c.ch.is_whitespace());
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

    // Cambia el tamaño. Si el cursor queda fuera, se pierden las filas de ARRIBA
    // (se conservan las de abajo, cerca del cursor) y el cursor las sigue.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        self.norm();
        let shift = (self.cy + 1).saturating_sub(rows);
        let copia = |old: &[Cell], (oc, or): (usize, usize)| {
            let mut new = vec![BLANK; cols * rows];
            for y in 0..rows.min(or.saturating_sub(shift)) {
                for x in 0..cols.min(oc) {
                    new[y * cols + x] = old[(y + shift) * oc + x];
                }
            }
            new
        };
        let old = (self.cols, self.rows);
        if !self.in_alt {
            // las filas de arriba que se pierden van al historial
            for y in 0..shift.min(self.rows) {
                self.push_hist(y);
            }
        }
        self.sel = None;
        self.view = self.view.min(self.history.len());
        self.force = true;
        self.cells = copia(&self.cells, old);
        self.alt = copia(&self.alt, old);
        self.prev = vec![Cell { ch: '\0', ..BLANK }; cols * rows]; // fuerza redibujar todo
        (self.cols, self.rows) = (cols, rows);
        self.cx = self.cx.min(cols - 1);
        self.cy = (self.cy - shift).min(rows - 1);
        (self.top, self.bot) = (0, rows - 1);
        self.saved.0 = self.saved.0.min(cols - 1);
        self.saved.1 = self.saved.1.min(rows - 1);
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
        let b = self.blank();
        self.cells[(bot + 1 - n) * c..(bot + 1) * c].fill(b);
    }

    // Baja n filas el bloque top..=bot, limpiando arriba.
    fn scroll_down(&mut self, top: usize, n: usize) {
        let (c, bot) = (self.cols, self.bot);
        let n = n.min(bot + 1 - top);
        self.cells.copy_within(top * c..(bot + 1 - n) * c, (top + n) * c);
        let b = self.blank();
        self.cells[top * c..(top + n) * c].fill(b);
    }

    // Borra celdas [from, to) de la fila actual.
    fn clear_row(&mut self, from: usize, to: usize) {
        let i = self.cy * self.cols;
        let b = self.blank();
        self.cells[i + from..i + to].fill(b);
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
        *self = Grid::new(c, r);
        self.replies = replies;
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
                self.in_alt = on;
                (self.top, self.bot) = (0, self.rows - 1);
                if on {
                    let b = self.blank();
                    self.cells.fill(b); // la alterna siempre empieza limpia
                } else if m == 1049 {
                    self.restore_cursor(self.saved_alt);
                }
            }
            _ => {} // ?12, mouse (?1000-?1006) y el resto: se ignoran
        }
    }
}

impl Perform for Grid {
    fn print(&mut self, c: char) {
        self.snap();
        if self.cx >= self.cols {
            if self.autowrap {
                self.cx = 0;
                self.linefeed();
            } else {
                self.cx = self.cols - 1;
            }
        }
        let fila = (self.origin + self.cy) % self.rows;
        self.cells[fila * self.cols + self.cx] = Cell { ch: c, fg: self.fg, bg: self.bg, attrs: self.attrs };
        self.cx += 1;
    }

    fn execute(&mut self, byte: u8) {
        self.snap();
        match byte {
            b'\n' | 0x0b | 0x0c => self.linefeed(),
            b'\r' => self.cx = 0,
            0x08 => self.cx = self.cx.min(self.cols - 1).saturating_sub(1), // limpia el wrap pendiente
            b'\t' => self.cx = ((self.cx / 8 + 1) * 8).min(self.cols - 1),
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
                    }
                    1 => {
                        self.cells[..self.cy * cols].fill(b);
                        self.clear_row(0, (self.cx + 1).min(cols));
                    }
                    3 => self.clear_history(),
                    _ => self.cells.fill(b), // 2: toda la pantalla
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
                self.cells.copy_within(i + self.cx..i + cols - n, i + self.cx + n);
                self.clear_row(self.cx, self.cx + n);
            }
            'X' if self.cx < cols => self.clear_row(self.cx, (self.cx + n(1)).min(cols)),
            'P' => {
                // Borrar n caracteres y mover el resto a la izquierda (zsh lo usa al borrar)
                let n = n(1).min(cols - self.cx.min(cols));
                let i = self.cy * cols;
                let cx = self.cx.min(cols);
                self.cells.copy_within(i + cx + n..i + cols, i + cx);
                self.clear_row(cols - n, cols);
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
                30..=37 => self.fg = COLORS[v - 30],
                90..=97 => self.fg = COLORS[v - 90 + 8],
                39 => self.fg = FG,
                40..=47 => self.bg = COLORS[v - 40],
                100..=107 => self.bg = COLORS[v - 100 + 8],
                49 => self.bg = BG,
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
                        [5, n, ..] => Some(palette256(*n)),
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
        (self.fg, self.bg, self.attrs) = (FG, BG, 0);
    }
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
    fn borrar_hasta_cursor_con_wrap_pendiente() {
        let mut g = Grid::new(5, 2);
        feed(&mut g, "abcde\x1b[1K");
        assert_eq!(row(&g, 0), "");
        let mut g = Grid::new(5, 2);
        feed(&mut g, "abcde\x08\x08X");
        assert_eq!(row(&g, 0), "abXde");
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
