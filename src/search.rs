// Búsqueda en la salida (⌘F, ⌘G, ⌘⇧G). El núcleo es puro: líneas lógicas (filas unidas por autowrap) -> coincidencias con su
// columna real (ancho de caracteres anchos incluido). La barra, las teclas y el pintado cuelgan de `App` al final.
use crate::App;
use crate::grid::Grid;
use crate::layout::PaneId;
use crate::links::{RELLENO, chars_de, tramos};
use crate::palette::Act;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

fn bajo(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

// Una línea lógica: sin los SPACER ni el relleno final, con la celda de cada carácter para mapear de vuelta a columnas.
pub struct Linea {
    abs0: usize, // primera fila (absoluta)
    cols: usize,
    filas: usize,
    txt: Vec<char>,
    bajo: Vec<char>,
    pos: Vec<(u32, u32)>, // celdas [ini, fin) de cada carácter dentro de la línea unida
}

impl Linea {
    // `celdas`: un char por celda (RELLENO en la mitad derecha de un ancho), todas las filas de la línea seguidas.
    pub fn nueva(abs0: usize, cols: usize, celdas: &[char]) -> Linea {
        let n = celdas.iter().rposition(|&c| c != ' ' && c != RELLENO).map_or(0, |i| i + 1);
        let (mut txt, mut pos) = (Vec::new(), Vec::new());
        for (i, &c) in celdas[..n].iter().enumerate() {
            if c != RELLENO {
                txt.push(c);
                pos.push((i as u32, i as u32 + 1 + (celdas.get(i + 1) == Some(&RELLENO)) as u32));
            }
        }
        Linea { abs0, cols, filas: celdas.len() / cols.max(1), bajo: txt.iter().map(|&c| bajo(c)).collect(), txt, pos }
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Coin {
    pub abs0: usize, // fila absoluta donde empieza la línea lógica
    pub cols: usize,
    pub ini: usize, // celdas [ini, fin) dentro de la línea unida
    pub fin: usize,
}

impl Coin {
    fn clave(&self) -> (usize, usize) {
        (self.abs0, self.ini)
    }
    // Fila absoluta donde empieza la coincidencia.
    pub fn fila(&self) -> usize {
        self.abs0 + self.ini / self.cols
    }
}

// Sin mayúsculas en la consulta no distingue mayúsculas (smart case). Subcadena simple, sin solaparse.
// shortcut: sin regex (⌥⌘R); `regex` ya es dependencia, subir si hace falta.
pub fn buscar(lineas: &[Linea], q: &str) -> Vec<Coin> {
    let qs: Vec<char> = q.chars().collect();
    let n = qs.len();
    let mut out = Vec::new();
    if n == 0 {
        return out;
    }
    let ins = !qs.iter().any(|c| c.is_uppercase());
    let qs: Vec<char> = if ins { qs.iter().map(|&c| bajo(c)).collect() } else { qs };
    for l in lineas {
        let h = if ins { &l.bajo } else { &l.txt };
        let mut i = 0;
        while i + n <= h.len() {
            if h[i] == qs[0] && h[i..i + n] == qs[..] {
                out.push(Coin { abs0: l.abs0, cols: l.cols, ini: l.pos[i].0 as usize, fin: l.pos[i + n - 1].1 as usize });
                i += n;
            } else {
                i += 1;
            }
        }
    }
    out
}

// Siguiente índice con vuelta. `atras` = hacia lo más viejo (índice menor). Sin actual: empieza por el extremo de abajo (lo más reciente).
pub fn paso(n: usize, actual: Option<usize>, atras: bool) -> Option<usize> {
    if n == 0 {
        return None;
    }
    Some(match (actual, atras) {
        (None, _) => n - 1,
        (Some(i), true) => (i + n - 1) % n,
        (Some(i), false) => (i + 1) % n,
    })
}

// El índice de la coincidencia actual tras recalcular: la misma clave, o la siguiente; sin clave, la más reciente.
pub fn conservar(coin: &[Coin], clave: Option<(usize, usize)>) -> Option<usize> {
    let ult = coin.len().checked_sub(1)?;
    Some(clave.map_or(ult, |k| coin.iter().position(|c| c.clave() >= k).unwrap_or(ult)))
}

pub struct Busqueda {
    pub pane: PaneId,
    pub consulta: String,
    al_fondo: bool, // la vista estaba en vivo al abrir: al cerrar vuelve
    lineas: Vec<Linea>,
    pub coin: Vec<Coin>,
    pub actual: Option<usize>,
    firma: (usize, bool, usize, u64, u64), // historial, alterna, columnas, 1ª fila del historial, pantalla
}

impl Busqueda {
    // Sustituye las líneas desde la fila `desde` (inicio de línea lógica) y busca solo en ellas; lo anterior se conserva.
    fn reemplazar_desde(&mut self, desde: usize, nuevas: Vec<Linea>) {
        self.lineas.retain(|l| l.abs0 < desde);
        self.coin.retain(|c| c.abs0 < desde);
        self.coin.extend(buscar(&nuevas, &self.consulta));
        self.lineas.extend(nuevas);
    }

    pub fn nueva(pane: PaneId, consulta: String, al_fondo: bool) -> Busqueda {
        Busqueda { pane, consulta, al_fondo, lineas: Vec::new(), coin: Vec::new(), actual: None, firma: (usize::MAX, false, 0, 0, 0) }
    }

    // La consulta cambió: se busca de nuevo en las líneas ya extraídas y salta a la más reciente.
    pub fn nueva_consulta(&mut self, g: &Grid) {
        self.refrescar(g);
        self.coin = buscar(&self.lineas, &self.consulta);
        self.actual = conservar(&self.coin, None);
    }

    // Recalcula si la grilla cambió (barato si no: solo la firma). true = hubo cambio.
    pub fn refrescar(&mut self, g: &Grid) -> bool {
        let f = firma(g);
        if f == self.firma {
            return false;
        }
        let clave = self.actual.and_then(|i| self.coin.get(i)).map(Coin::clave);
        let prev = self.firma;
        self.firma = f;
        let completo = (prev.1, prev.2, prev.3) != (f.1, f.2, f.3) || f.0 < prev.0;
        self.reconstruir_con(g, completo, prev.0);
        self.actual = conservar(&self.coin, clave);
        true
    }

    // Las líneas ya cerradas dentro del historial (terminan antes de `h_prev`) no cambian: se parte desde donde acaban.
    fn reconstruir_con(&mut self, g: &Grid, completo: bool, h_prev: usize) {
        let ini = if g.is_alt() { g.history_len() } else { 0 };
        let desde = if completo { ini } else { self.lineas.iter().rev().find(|l| l.abs0 + l.filas <= h_prev).map_or(ini, |l| l.abs0 + l.filas) };
        self.reemplazar_desde(desde, lineas_desde(g, desde));
    }
}

fn firma(g: &Grid) -> (usize, bool, usize, u64, u64) {
    let fnv = |h: u64, c: char| (h ^ c as u64).wrapping_mul(0x100000001b3);
    let h = g.history_len();
    let pri = if h > 0 { g.line(0).map_or(0, |r| r.iter().fold(0xcbf29ce484222325, |a, c| fnv(a, c.ch))) } else { 0 };
    let pant = g.cells.iter().fold(0xcbf29ce484222325, |a, c| fnv(a, c.ch));
    (h, g.is_alt(), g.cols, pri, pant)
}

// Líneas lógicas desde la fila `desde` hasta el final (en pantalla alterna `desde` ya empieza en la pantalla).
fn lineas_desde(g: &Grid, desde: usize) -> Vec<Linea> {
    let (fin, mut v, mut a) = (g.total_lines(), Vec::new(), desde);
    while a < fin {
        let mut b = a;
        while b + 1 < fin && g.line_wrap(b) {
            b += 1;
        }
        let celdas: Vec<char> = (a..=b).flat_map(|r| g.line(r).map(chars_de).unwrap_or_default()).collect();
        v.push(Linea::nueva(a, g.cols, &celdas));
        a = b + 1;
    }
    v
}

// ── la barra en la app ────────────────────────────────────────────────────────────────────────────────────────────────

// Búsqueda abierta (si la hay) y la última consulta, que ⌘G reutiliza con la barra cerrada.
#[derive(Default)]
pub struct Estado {
    pub b: Option<Busqueda>,
    pub ultima: String,
}

pub struct Vista<'a> {
    pub consulta: &'a str,
    pub cuenta: String,
    pub sin: bool, // consulta sin resultados (la cuenta va en rojo)
}

impl Estado {
    // Tramos (línea absoluta, c0, c1, ¿es la actual?) de las coincidencias visibles de `g`, ordenados por línea.
    // shortcut: asume líneas lógicas de ≤ 64 filas al buscar la primera visible; subir si hay líneas enormes con wrap.
    pub fn tramos(&self, id: PaneId, g: &Grid) -> Vec<(usize, usize, usize, bool)> {
        let Some(b) = self.b.as_ref().filter(|b| b.pane == id) else { return Vec::new() };
        let (top, fin) = (g.abs_line(0), g.abs_line(0) + g.rows);
        let i0 = b.coin.partition_point(|c| c.abs0 + 64 < top);
        let mut out = Vec::new();
        for (i, c) in b.coin.iter().enumerate().skip(i0) {
            if c.abs0 >= fin || out.len() > 5000 {
                break;
            }
            out.extend(tramos(c.ini, c.fin, c.cols, c.abs0).into_iter().filter(|t| t.0 >= top && t.0 < fin).map(|t| (t.0, t.1, t.2, Some(i) == b.actual)));
        }
        out
    }

    pub fn vista(&self) -> Option<(PaneId, Vista<'_>)> {
        let b = self.b.as_ref()?;
        let n = b.coin.len();
        let cuenta = match (b.consulta.is_empty(), b.actual) {
            (true, _) => String::new(),
            (_, Some(i)) => format!("{}/{}", n - i, n), // 1 = la más reciente
            _ => "no results".into(),
        };
        Some((b.pane, Vista { consulta: &b.consulta, cuenta, sin: !b.consulta.is_empty() && n == 0 }))
    }
}

impl App {
    pub fn buscar(&mut self, a: Act) {
        match (a, self.busq.b.is_some()) {
            (Act::Search, true) => self.redraw(),
            (Act::Search, false) | (_, false) => self.busq_abrir(), // ⌘G cerrado: abre con la última consulta
            (_, true) => self.busq_mover(a == Act::NextMatch),
        }
    }

    fn busq_abrir(&mut self) {
        if self.sess().exited {
            return;
        }
        let (id, g) = (self.foco(), self.grid());
        let sel = g.selection_text().filter(|t| !t.is_empty() && !t.contains('\n') && t.chars().count() <= 120);
        let mut b = Busqueda::nueva(id, sel.unwrap_or_else(|| self.busq.ultima.clone()), g.view == 0);
        b.nueva_consulta(g);
        self.busq.b = Some(b);
        self.busq_ir();
    }

    // Enter / ⌘G van hacia lo más viejo; Shift+Enter / ⌘⇧G hacia lo más nuevo.
    fn busq_mover(&mut self, atras: bool) {
        if let Some(b) = &mut self.busq.b {
            b.actual = paso(b.coin.len(), b.actual, atras);
        }
        self.busq_ir();
    }

    // Lleva la vista a la coincidencia actual (centrada si no se ve; en pantalla alterna no hay a dónde ir).
    fn busq_ir(&mut self) {
        self.redraw();
        let Some(b) = &self.busq.b else { return };
        let (Some(c), Some(s)) = (b.actual.and_then(|i| b.coin.get(i)), self.sessions.get_mut(&b.pane)) else { return };
        let (abs, g) = (c.fila(), &mut s.grid);
        let top = g.abs_line(0);
        if g.is_alt() || (abs >= top + 2 && abs + 1 < top + g.rows) {
            return; // visible (y fuera de la barra, que tapa las 2 primeras filas a la derecha)
        }
        let nuevo = g.history_len().saturating_sub(abs.saturating_sub(g.rows / 2));
        g.scroll_view(nuevo as isize - g.view as isize);
    }

    pub fn busq_cerrar(&mut self) {
        let Some(b) = self.busq.b.take() else { return };
        if !b.consulta.is_empty() {
            self.busq.ultima = b.consulta.clone();
        }
        if b.al_fondo && let Some(s) = self.sessions.get_mut(&b.pane) {
            s.grid.snap();
        }
        if let Some(r) = &mut self.ready {
            r.gpu.invalidar(); // sin esto quedaría el recuadro y el resaltado
        }
        self.redraw();
    }

    // Antes de pintar: la barra solo vive en el panel con foco; si la salida cambió, se recalcula (barato si no).
    pub fn busq_refrescar(&mut self) {
        let Some(b) = &mut self.busq.b else { return };
        match self.sessions.get(&b.pane) {
            Some(s) if b.pane == self.tabs[self.active].focus => {
                b.refrescar(&s.grid);
            }
            _ => self.busq_cerrar(),
        }
    }

    // true = el evento ya se atendió. Con la barra CERRADA siempre false: no toca teclas ni mouse.
    pub fn busq_evento(&mut self, ev: &WindowEvent) -> bool {
        let Some(b) = &self.busq.b else { return false };
        match ev {
            WindowEvent::KeyboardInput { event: k, .. } => {
                // ⌘V pega en la barra (si no, iría al shell de detrás); solo la primera línea, sin controles.
                let pega = self.mods.super_key() && matches!(&k.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("v"));
                if pega && k.state.is_pressed() {
                    let t: String = crate::input::pegado().lines().next().unwrap_or("").chars().filter(|c| !c.is_control()).collect();
                    let id = b.pane;
                    if let (Some(b), Some(s)) = (self.busq.b.as_mut(), self.sessions.get(&id)) {
                        b.consulta.push_str(&t);
                        b.nueva_consulta(&s.grid);
                    }
                    self.busq_ir();
                    return true;
                }
                // ⌘… (⌘G, ⌘W, ⌘C…) y Ctrl+… (Ctrl+C al shell) siguen su camino
                if pega || self.mods.super_key() || self.mods.control_key() {
                    return pega;
                }
                if !k.state.is_pressed() {
                    return true;
                }
                let shift = self.mods.shift_key();
                let mut cambio = false;
                match &k.logical_key {
                    Key::Named(NamedKey::Escape) => return { self.busq_cerrar(); true },
                    Key::Named(NamedKey::Enter) => self.busq_mover(!shift),
                    Key::Named(NamedKey::ArrowUp) => self.busq_mover(true),
                    Key::Named(NamedKey::ArrowDown) => self.busq_mover(false),
                    Key::Named(NamedKey::Backspace) => {
                        cambio = self.busq.b.as_mut().is_some_and(|b| b.consulta.pop().is_some());
                    }
                    _ => {
                        if let Some(t) = k.text.as_deref().filter(|t| !t.is_empty() && !t.chars().any(char::is_control)) {
                            self.busq.b.as_mut().unwrap().consulta.push_str(t);
                            cambio = true;
                        }
                    }
                }
                if cambio {
                    let id = self.busq.b.as_ref().unwrap().pane;
                    if let (Some(s), Some(b)) = (self.sessions.get(&id), &mut self.busq.b) {
                        b.nueva_consulta(&s.grid);
                    }
                    self.busq_ir();
                }
                true
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                let Some((_, rect)) = self.paneles().into_iter().find(|p| p.0 == b.pane) else { return false };
                let Some(r) = &self.ready else { return false };
                let (x, y, w, h) = r.font.busq_caja(&rect);
                let (mx, my) = (self.mouse_pos.0 as usize, self.mouse_pos.1 as usize);
                if mx < x || mx >= x + w || my < y || my >= y + h {
                    return false; // fuera de la barra el clic sigue como siempre
                }
                if mx >= x + w - r.font.ch / 2 - 2 * r.font.cw {
                    self.busq_cerrar();
                }
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(abs0: usize, cols: usize, s: &str) -> Linea {
        // una `char` por celda; 世 ocupa dos (la segunda es RELLENO)
        let c: Vec<char> = s.chars().flat_map(|c| if c == '世' { vec![c, RELLENO] } else { vec![c] }).collect();
        let mut c = c;
        c.resize(c.len().div_ceil(cols) * cols, ' ');
        Linea::nueva(abs0, cols, &c)
    }
    fn cs(v: &[Coin]) -> Vec<(usize, usize, usize)> {
        v.iter().map(|c| (c.abs0, c.ini, c.fin)).collect()
    }

    #[test]
    fn smart_case() {
        let v = [l(0, 20, "Foo foo FOO")];
        assert_eq!(cs(&buscar(&v, "foo")).len(), 3); // minúsculas: todo
        assert_eq!(cs(&buscar(&v, "Foo")), vec![(0, 0, 3)]); // con mayúscula: exacto
        assert!(buscar(&v, "").is_empty());
    }

    #[test]
    fn ancho_y_salto_de_fila() {
        // 世 ocupa 2 celdas: "b" está en la celda 3, y la coincidencia "世b" cubre [1, 4)
        let v = [l(5, 20, "a世b")];
        assert_eq!(cs(&buscar(&v, "世b")), vec![(5, 1, 4)]);
        assert_eq!(cs(&buscar(&v, "世")), vec![(5, 1, 3)]);
        // línea unida de 2 filas de 4: "abcdefgh", "cdef" cruza la fila
        let v = [l(7, 4, "abcdefgh")];
        let c = buscar(&v, "defg")[0];
        assert_eq!((c.fila(), c.ini, c.fin), (7, 3, 7));
        assert_eq!(tramos(c.ini, c.fin, c.cols, c.abs0), vec![(7, 3, 4), (8, 0, 3)]);
    }

    #[test]
    fn paso_con_vuelta_y_conservar() {
        assert_eq!(paso(0, None, true), None);
        assert_eq!(paso(3, None, true), Some(2)); // empieza por la más reciente
        assert_eq!(paso(3, Some(0), true), Some(2)); // vuelta hacia lo viejo
        assert_eq!(paso(3, Some(2), false), Some(0));
        let v = [l(0, 9, "x"), l(1, 9, "x"), l(2, 9, "x")];
        let c = buscar(&v, "x");
        assert_eq!(conservar(&c, Some((1, 0))), Some(1));
        let nuevas = [l(0, 9, "x"), l(1, 9, "x"), l(2, 9, "x"), l(3, 9, "x")];
        assert_eq!(conservar(&buscar(&nuevas, "x"), Some((1, 0))), Some(1)); // llegan líneas: la actual no se mueve
        assert_eq!(conservar(&c, None), Some(2));
    }

    #[test]
    fn incremental_igual_que_completo() {
        let mut b = Busqueda::nueva(PaneId::default(), "ab".into(), false);
        b.lineas = (0..4).map(|i| l(i, 9, "ab ab")).collect();
        b.coin = buscar(&b.lineas, "ab");
        b.reemplazar_desde(3, vec![l(3, 9, "zz"), l(4, 9, "ab")]);
        assert_eq!(cs(&b.coin), vec![(0, 0, 2), (0, 3, 5), (1, 0, 2), (1, 3, 5), (2, 0, 2), (2, 3, 5), (4, 0, 2)]);
    }

    // Mide la búsqueda sobre 20k líneas: cargo test --release bench_busqueda -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_busqueda() {
        let mut g = Grid::new(120, 40);
        let mut p = vte::Parser::new();
        let data: String = (1..=20_000).map(|i| format!("línea {i} con algo de texto para buscar dentro\r\n")).collect();
        p.advance(&mut g, data.as_bytes());
        g.norm();
        let mut b = Busqueda::nueva(PaneId::default(), "algo".into(), false);
        let t = std::time::Instant::now();
        b.nueva_consulta(&g);
        println!("completa: {:?}, {} coincidencias, {} líneas", t.elapsed(), b.coin.len(), b.lineas.len());
        let t = std::time::Instant::now();
        b.consulta = "texto 1999".into();
        b.nueva_consulta(&g);
        println!("nueva consulta: {:?}, {} coincidencias", t.elapsed(), b.coin.len());
        let t = std::time::Instant::now();
        for _ in 0..1000 {
            b.refrescar(&g);
        }
        println!("refrescar sin cambios: {:?} por llamada", t.elapsed() / 1000);
        p.advance(&mut g, b"nueva linea con algo\r\n");
        g.norm();
        let t = std::time::Instant::now();
        b.refrescar(&g);
        println!("refrescar con 1 línea nueva (historial lleno: reconstruye todo): {:?}", t.elapsed());
        // historial sin llenar: solo se rehace la cola
        let (mut g, mut p) = (Grid::new(120, 40), vte::Parser::new());
        p.advance(&mut g, data.as_bytes()[..data.len() / 3].as_ref());
        g.norm();
        let mut b = Busqueda::nueva(PaneId::default(), "algo".into(), false);
        b.nueva_consulta(&g);
        p.advance(&mut g, b"nueva linea con algo\r\n");
        g.norm();
        let t = std::time::Instant::now();
        b.refrescar(&g);
        println!("refrescar con 1 línea nueva (incremental, {} líneas): {:?}", b.lineas.len(), t.elapsed());
    }
}
