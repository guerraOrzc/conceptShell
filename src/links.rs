// Enlaces: lo que hay bajo el puntero y cómo se abre. OSC 8 (la grilla los guarda) y los detectados en el texto (URLs y rutas archivo:línea:col).
use crate::App;
use crate::layout::{Dir, PaneId};
use crate::grid::{CLUSTER, SPACER};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const ESPERA_SHELL: Duration = Duration::from_millis(2500); // como claude.rs: si no hay marca de prompt, se escribe pasado esto
const HOLGURA: Duration = Duration::from_millis(150);

// Solo http(s) y mailto: la salida de un programa no debe poder abrir un archivo o app local (`open file:///…app`).
pub fn abrir(url: &str) -> bool {
    let ok = ["http://", "https://", "mailto:"].iter().any(|p| url.len() > p.len() && url[..p.len()].eq_ignore_ascii_case(p));
    if ok {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    ok
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Kind { Url, Path }

#[derive(Debug, PartialEq, Clone)]
pub struct Link {
    pub kind: Kind,
    pub start: usize, // índices [start, end) de la línea unida (con una sola fila: columnas)
    pub end: usize,
    pub target: String, // URL o ruta tal como se imprimió (sin :línea:col)
    pub line: Option<u32>,
    pub col: Option<u32>,
}

// Marcador de la celda SPACER (mitad de un carácter ancho): no es espacio, así no parte la palabra.
pub(crate) const RELLENO: char = '\u{200b}';

// Una `char` por celda (RELLENO en la mitad derecha de un ancho; de un cluster, su primer carácter).
pub(crate) fn chars_de(f: &[crate::grid::Cell]) -> Vec<char> {
    f.iter().map(|c| if c.attrs & SPACER != 0 { RELLENO } else if c.attrs & CLUSTER != 0 { crate::grid::cluster_text(c.ch).chars().next().unwrap_or(' ') } else { c.ch }).collect()
}

// Una `char` por columna de la fila en pantalla `y` (así el índice es la columna).
fn fila_chars(g: &crate::grid::Grid, y: usize) -> Vec<char> {
    (0..g.cols).map(|x| {
        let c = g.cell_at(x, y);
        if c.attrs & SPACER != 0 { RELLENO } else if c.attrs & CLUSTER != 0 { crate::grid::cluster_text(c.ch).chars().next().unwrap_or(' ') } else { c.ch }
    }).collect()
}

fn es_corte(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | '|' | '\0')
}

// Un espacio escapado (`My\ Folder`, como lo imprime ls/zsh) no corta.
fn corte(f: &[char], i: usize) -> bool {
    es_corte(f[i]) && !(f[i] == ' ' && i > 0 && f[i - 1] == '\\')
}

// Contenido (sin comillas) del tramo entre comillas que cubre `col` y lleva espacios: `"My Folder/a.txt:12"`.
// La comilla de apertura va tras separador y la de cierre antes de uno: así el apóstrofo de `don't` no abre nada.
fn entre_comillas(f: &[char], col: usize) -> Option<(usize, usize)> {
    for q in ['"', '\''] {
        let Some(i) = (0..col).rev().find(|&i| f[i] == q) else { continue };
        let Some(j) = (col + 1..f.len()).find(|&j| f[j] == q) else { continue };
        let abre = i == 0 || matches!(f[i - 1], ' ' | '(' | '[' | '=' | ',');
        let cierra = j + 1 == f.len() || matches!(f[j + 1], ' ' | ')' | ']' | ',' | ':' | '.' | ';');
        let dentro = &f[i + 1..j];
        if abre && cierra && dentro.contains(&' ') && !dentro.iter().any(|&c| matches!(c, '"' | '\'' | '`' | '<' | '>' | '|' | '\0') || (c.is_whitespace() && c != ' ')) {
            return Some((i + 1, j));
        }
    }
    None
}

// ¿`c` sobra al final de una URL/ruta? `)` solo si no cierra un `(` de dentro (wikipedia/Foo_(bar)).
fn recorta_fin(t: &[char]) -> usize {
    let mut n = t.len();
    while n > 0 {
        let c = t[n - 1];
        let sobra = match c {
            '.' | ',' | ';' | ':' | '!' | '?' | ']' | '}' => true,
            ')' => t[..n].iter().filter(|&&x| x == ')').count() > t[..n].iter().filter(|&&x| x == '(').count(),
            _ => false,
        };
        if !sobra { break }
        n -= 1;
    }
    n
}

// El enlace (URL o ruta) de la fila que cubre la columna `col`. Pura: no mira el disco (quien llama comprueba que la ruta exista).
pub fn detectar(fila: &[char], col: usize) -> Option<Link> {
    if col >= fila.len() {
        return None;
    }
    let q = entre_comillas(fila, col);
    if q.is_none() && corte(fila, col) {
        return None;
    }
    let (mut a, b) = q.unwrap_or_else(|| {
        let (mut a, mut b) = (col, col + 1);
        while a > 0 && !corte(fila, a - 1) { a -= 1 }
        while b < fila.len() && !corte(fila, b) { b += 1 }
        (a, b)
    });
    // abre-signos delante: `(src/a.rs:3)`, `[https://x]`
    while a < b && matches!(fila[a], '(' | '[' | '{') { a += 1 }
    let fin = a + recorta_fin(&fila[a..b]);
    if fin <= a || col >= fin {
        return None;
    }
    let tok: String = fila[a..fin].iter().filter(|&&c| c != RELLENO).collect::<String>().replace("\\ ", " ");
    let mut l = Link { kind: Kind::Url, start: a, end: fin, target: tok.clone(), line: None, col: None };
    let bajo = tok.to_ascii_lowercase();
    if bajo.starts_with("http://") || bajo.starts_with("https://") {
        return (tok.len() > if bajo.starts_with("https") { 8 } else { 7 }).then_some(l);
    }
    // ruta con :línea[:col]
    let mut partes: Vec<&str> = tok.split(':').collect();
    let (mut c, mut ln) = (None, None);
    for _ in 0..2 {
        if partes.len() > 1 && let Some(n) = partes.last().and_then(|p| p.parse::<u32>().ok()) {
            if c.is_none() && ln.is_none() { c = Some(n) } else { ln = Some(n) }
            partes.pop();
        } else { break }
    }
    // un solo número es la línea, dos son línea:col
    let (line, colu) = match (ln, c) { (Some(l), Some(c)) => (Some(l), Some(c)), (None, Some(x)) => (Some(x), None), _ => (None, None) };
    let ruta = partes.join(":");
    // python: `File "x.py", line 12`: el token acaba en `"` y lo que sigue dice la línea
    let line = line.or_else(|| {
        if fin < fila.len() && fila[fin] == '"' {
            let resto: String = fila[fin + 1..].iter().collect();
            let n = resto.strip_prefix(", line ")?;
            n.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()
        } else { None }
    });
    let ext_ok = ruta.rsplit_once('.').is_some_and(|(r, e)| !r.is_empty() && e.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && e.chars().all(|c| c.is_ascii_alphanumeric()));
    if ruta.is_empty() || !(ruta.contains('/') || ext_ok) || ruta.starts_with("//") {
        return None;
    }
    // el subrayado cubre `:línea:col` pero no los signos finales ya recortados
    l.kind = Kind::Path;
    l.target = ruta;
    l.line = line;
    l.col = colu;
    Some(l)
}

// shortcut: una ruta con espacios sin comillas ni `\ ` es ambigua y no se detecta; se corta en el primer espacio.
const TOPE_FILAS: usize = 8; // tope de la línea lógica unida: barato y suficiente para una ruta/URL larga

// Filas en pantalla [a, b] de la línea lógica de `y`: se unen mientras la fila anterior/la propia terminó por autowrap.
pub fn filas_logicas(y: usize, rows: usize, wrap: impl Fn(usize) -> bool) -> (usize, usize) {
    let (mut a, mut b) = (y, y);
    while a > 0 && wrap(a - 1) && b - a + 1 < TOPE_FILAS { a -= 1 }
    while b + 1 < rows && wrap(b) && b - a + 1 < TOPE_FILAS { b += 1 }
    (a, b)
}

// Índices [start, end) de la línea unida (`cols` por fila, la primera es la absoluta `abs0`) -> un tramo (abs, c0, c1) por fila.
pub fn tramos(start: usize, end: usize, cols: usize, abs0: usize) -> Vec<(usize, usize, usize)> {
    let (k0, k1) = (start / cols, (end - 1) / cols);
    (k0..=k1).map(|k| (abs0 + k, if k == k0 { start % cols } else { 0 }, if k == k1 { (end - 1) % cols + 1 } else { cols })).collect()
}

// Ruta impresa -> ruta real: `~/` al HOME, relativa a la carpeta del panel. None si no existe o no se debe abrir (.app).
pub fn resolver(ruta: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    let p = if let Some(r) = ruta.strip_prefix("~/") {
        PathBuf::from(std::env::var_os("HOME")?).join(r)
    } else if ruta.starts_with('/') {
        PathBuf::from(ruta)
    } else {
        cwd?.join(ruta)
    };
    let p = p.canonicalize().ok()?; // existe, y `..`/enlaces simbólicos ya resueltos para la comprobación de .app
    // un .app (o algo dentro de uno) no se abre nunca: la salida de un programa no lanza aplicaciones
    if p.components().any(|c| c.as_os_str().to_str().is_some_and(|s| s.to_ascii_lowercase().ends_with(".app"))) && p.is_dir() {
        return None;
    }
    Some(p)
}

#[derive(Debug, PartialEq)]
pub enum Accion {
    Lanzar(String, Vec<String>), // programa + argv (sin shell)
    Dividir(String),             // editor de terminal: línea para teclear en un panel nuevo (ya con comillas para zsh)
}

fn comillas(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

// Cómo abrir `ruta` con `editor` (None = el editor de texto por defecto). shortcut: un editor desconocido se lanza como GUI con la ruta sola; si es de terminal, añadirlo a la lista.
pub fn editor_accion(editor: Option<&str>, ruta: &str, line: Option<u32>, col: Option<u32>) -> Accion {
    let Some(ed) = editor.map(str::trim).filter(|e| !e.is_empty()) else {
        return Accion::Lanzar("open".into(), vec!["-t".into(), ruta.into()]);
    };
    let mut it = ed.split_whitespace();
    let prog = it.next().unwrap();
    let extra: Vec<String> = it.map(String::from).collect();
    let nombre = prog.rsplit('/').next().unwrap_or(prog);
    let lc = |sep: &str| match (line, col) {
        (Some(l), Some(c)) => format!("{ruta}{sep}{l}{sep}{c}"),
        (Some(l), None) => format!("{ruta}{sep}{l}"),
        _ => ruta.to_string(),
    };
    let con = |mut a: Vec<String>| { let mut v = extra.clone(); v.append(&mut a); Accion::Lanzar(prog.into(), v) };
    match nombre {
        "code" | "cursor" | "windsurf" | "codium" => con(vec!["-g".into(), lc(":")]),
        "zed" | "subl" | "mate" => con(vec![lc(":")]),
        "idea" | "webstorm" | "pycharm" | "clion" | "goland" | "rustrover" | "phpstorm" => {
            let mut a = Vec::new();
            if let Some(l) = line { a.extend(["--line".into(), l.to_string()]) }
            if let (Some(_), Some(c)) = (line, col) { a.extend(["--column".into(), c.to_string()]) }
            a.push(ruta.into());
            con(a)
        }
        "vim" | "nvim" | "vi" | "nano" | "hx" | "helix" | "micro" | "emacs" | "kak" => {
            let q = comillas(ruta);
            let base = if extra.is_empty() { prog.to_string() } else { format!("{prog} {}", extra.join(" ")) };
            Accion::Dividir(match (nombre, line) {
                ("hx" | "helix" | "micro", _) => format!("{base} {}", comillas(&lc(":"))),
                (_, None) => format!("{base} {q}"),
                ("nano", Some(l)) => format!("{base} +{l}{} {q}", col.map_or(String::new(), |c| format!(",{c}"))),
                ("emacs", Some(l)) => format!("{base} +{l}{} {q}", col.map_or(String::new(), |c| format!(":{c}"))),
                ("kak", Some(l)) => format!("{base} {q} +{l}{}", col.map_or(String::new(), |c| format!(":{c}"))),
                (_, Some(l)) => format!("{base} +{l} {q}"),
            })
        }
        _ => con(vec![ruta.into()]),
    }
}

// Todos los enlaces (URL o ruta) de una línea lógica, de izquierda a derecha. Pura: no mira el disco.
pub fn todos(fila: &[char]) -> Vec<Link> {
    let (mut v, mut i) = (Vec::new(), 0);
    while i < fila.len() {
        match detectar(fila, i) {
            Some(l) => { i = l.end.max(i + 1); v.push(l) }
            None => i += 1,
        }
    }
    v
}

const VIDA_EXISTE: Duration = Duration::from_secs(5); // un archivo que aparece después se subraya pasado esto

// Subrayado permanente de enlaces: el análisis de cada línea lógica se cachea por su contenido (como highlight.rs) y la
// existencia de cada ruta por (ruta, carpeta del panel), así que un fotograma sin texto nuevo no hace regex ni toca el disco salvo al caducar.
#[derive(Default)]
pub struct Subrayador {
    lineas: HashMap<u64, Vec<Link>>,
    existe: HashMap<(String, String), (bool, Instant)>,
}

impl Subrayador {
    // Tramos (línea absoluta, c0, c1) de los enlaces de las filas visibles. Vacío en pantalla alterna (vim, less… dibujan su propia UI).
    pub fn tramos(&mut self, g: &crate::grid::Grid, cwd: Option<&Path>) -> Vec<(usize, usize, usize)> {
        let mut out = Vec::new();
        if g.is_alt() { return out }
        let cwd_s = cwd.map(|c| c.to_string_lossy().into_owned()).unwrap_or_default();
        let ahora = Instant::now();
        let mut y = 0;
        while y < g.rows {
            let (a, b) = filas_logicas(y, g.rows, |y| g.line_wrap(g.abs_line(y)));
            y = b + 1;
            let junta: Vec<char> = (a..=b).flat_map(|y| fila_chars(g, y)).collect();
            let mut h = 0xcbf29ce484222325u64;
            for &c in &junta { h = (h ^ c as u64).wrapping_mul(0x100000001b3) }
            if !self.lineas.contains_key(&h) {
                if self.lineas.len() > 4096 { self.lineas.clear() }
                self.lineas.insert(h, todos(&junta));
            }
            for l in &self.lineas[&h] {
                if l.kind == Kind::Path {
                    if self.existe.len() > 4096 { self.existe.clear() }
                    let e = self.existe.entry((l.target.clone(), cwd_s.clone())).or_insert((false, ahora - VIDA_EXISTE * 2));
                    if ahora.duration_since(e.1) >= VIDA_EXISTE { *e = (resolver(&l.target, cwd).is_some(), ahora) }
                    if !e.0 { continue }
                }
                out.extend(tramos(l.start, l.end, g.cols, g.abs_line(a)));
            }
        }
        out
    }
}

// Estado de enlaces de la app: el que se subraya con Cmd y el comando de editor esperando al shell de su panel nuevo.
#[derive(Default)]
pub struct Estado {
    pub hover: Option<(PaneId, Vec<(usize, usize, usize)>)>, // panel y tramos (línea absoluta, columnas [c0, c1)), uno por fila
    pub pendiente: Option<(PaneId, Instant, String)>,
}

pub enum Destino { Url(String), Ruta(PathBuf, Option<u32>, Option<u32>) }

impl App {
    // Enlace bajo el puntero: OSC 8 primero, luego URL/ruta detectada en el texto. Devuelve también los tramos a subrayar (varios si el enlace salta de fila).
    pub fn destino_en(&self, id: PaneId) -> Option<(Destino, Vec<(usize, usize, usize)>)> {
        let (abs, col) = self.pos_abs(id)?;
        let s = self.sessions.get(&id)?;
        let g = &s.grid;
        let y = abs.checked_sub(g.abs_line(0)).filter(|&y| y < g.rows)?;
        if let Some(u) = g.link_at(abs, col) {
            // el rango OSC 8 ya lo pinta la grilla; aquí solo la celda para el cursor
            return Some((Destino::Url(u.to_string()), vec![(abs, col, col + 1)]));
        }
        let (a, b) = filas_logicas(y, g.rows, |y| g.line_wrap(g.abs_line(y)));
        let junta: Vec<char> = (a..=b).flat_map(|y| fila_chars(g, y)).collect();
        let l = detectar(&junta, (y - a) * g.cols + col)?;
        let d = match l.kind {
            Kind::Url => Destino::Url(l.target),
            Kind::Path => Destino::Ruta(resolver(&l.target, s.cwd().as_deref())?, l.line, l.col),
        };
        Some((d, tramos(l.start, l.end, g.cols, abs - (y - a))))
    }

    // Cmd+clic: abre lo que haya bajo el puntero. false = nada (el clic sigue como siempre).
    pub fn abrir_destino(&mut self, id: PaneId) -> bool {
        match self.destino_en(id) {
            Some((Destino::Url(u), ..)) => { abrir(&u); true }
            Some((Destino::Ruta(p, l, c), ..)) => { self.abrir_ruta(&p, l, c); true }
            None => false,
        }
    }

    fn abrir_ruta(&mut self, p: &Path, line: Option<u32>, col: Option<u32>) {
        let ruta = p.to_string_lossy().into_owned();
        if p.is_dir() {
            let _ = std::process::Command::new("open").arg(&ruta).spawn();
            return;
        }
        match editor_accion(self.cfg.editor.as_deref(), &ruta, line, col) {
            Accion::Lanzar(prog, args) => {
                // una app lanzada desde el Finder no hereda el PATH del shell (`code` vive en /usr/local/bin o /opt/homebrew/bin)
                let path = format!("{}:/opt/homebrew/bin:/usr/local/bin", std::env::var("PATH").unwrap_or_default());
                let _ = std::process::Command::new(prog).args(args).env("PATH", path).spawn();
            }
            Accion::Dividir(cmd) => {
                let antes = self.foco();
                self.split_cwd(Dir::Horizontal, p.parent().map(Path::to_path_buf));
                if self.foco() != antes {
                    self.links.pendiente = Some((self.foco(), Instant::now() + ESPERA_SHELL, cmd));
                } else {
                    self.avisar(vec!["No room to open the editor: close a pane or enlarge the window".into()], true);
                }
            }
        }
    }

    // Teclea el comando del editor cuando el shell del panel nuevo ya está listo (como `claude_listo`). Lo llama `pump`.
    pub fn editor_listo(&mut self) {
        let Some((id, hasta, _)) = &self.links.pendiente else { return };
        let (id, hasta) = (*id, *hasta);
        let Some(s) = self.sessions.get(&id) else { return self.links.pendiente = None };
        let ahora = Instant::now();
        let hasta = if s.grid.prompts().is_empty() { hasta } else { hasta.min(ahora + HOLGURA) };
        if let Some(p) = &mut self.links.pendiente { p.1 = hasta }
        if ahora >= hasta && let Some((_, _, cmd)) = self.links.pendiente.take() {
            self.escribir_en(id, format!("{cmd}\r").as_bytes());
        }
    }

    // Con Cmd pulsado y el puntero sobre un enlace: lo subraya y pone la mano. Solo mira la línea lógica bajo el puntero; se llama al mover el ratón y al cambiar modificadores.
    pub fn actualizar_hover(&mut self) {
        let nuevo = if self.mods.super_key() && self.mouse_pos.1 >= self.tab_bar_height as f64 {
            self.panel_bajo_mouse().and_then(|(id, _)| self.destino_en(id).map(|(_, t)| (id, t)))
        } else { None };
        if nuevo == self.links.hover { return }
        let (antes, ahora) = (self.links.hover.is_some(), nuevo.is_some());
        self.links.hover = nuevo;
        if ahora != antes {
            match (&self.ready, ahora) {
                (Some(r), true) => r.window.set_cursor(winit::window::CursorIcon::Pointer),
                _ => self.poner_cursor(),
            }
        }
        self.redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str, col: usize) -> Option<Link> {
        detectar(&s.chars().collect::<Vec<_>>(), col)
    }
    fn t(s: &str, col: usize) -> Option<(String, Option<u32>, Option<u32>, usize, usize)> {
        d(s, col).map(|l| (l.target, l.line, l.col, l.start, l.end))
    }

    #[test]
    fn solo_esquemas_seguros() {
        assert!(!super::abrir("file:///Applications/Calculator.app"));
        assert!(!super::abrir("-a Calculator"));
        assert!(!super::abrir("javascript:alert(1)"));
        assert!(!super::abrir("https://"));
    }

    #[test]
    fn urls_sin_puntuacion_final() {
        for (s, u) in [
            ("see https://a.dev/x).", "https://a.dev/x"),
            ("(https://a.dev/x),", "https://a.dev/x"),
            ("x https://a.dev/x;", "https://a.dev/x"),
            ("x https://a.dev/w/Foo_(bar) y", "https://a.dev/w/Foo_(bar)"),
            ("x https://a.dev/?q=1&b=2. ", "https://a.dev/?q=1&b=2"),
        ] {
            let l = d(s, 8).unwrap();
            assert_eq!((l.kind, l.target.as_str()), (Kind::Url, u), "{s}");
        }
        assert_eq!(d("x https://a.dev/x).", 4).unwrap().end, 2 + "https://a.dev/x".len());
        assert!(d("http://", 1).is_none());
        assert!(d("see https://a.dev/x", 1).is_none()); // fuera del enlace
    }

    #[test]
    fn rutas_con_linea_y_columna() {
        assert_eq!(t("src/main.rs:42:7", 3), Some(("src/main.rs".into(), Some(42), Some(7), 0, 16)));
        assert_eq!(t("at ./foo.rs:10 ok", 5), Some(("./foo.rs".into(), Some(10), None, 3, 14)));
        assert_eq!(t("/abs/path.txt", 0), Some(("/abs/path.txt".into(), None, None, 0, 13)));
        assert_eq!(t("~/x/y.md:3:", 2), Some(("~/x/y.md".into(), Some(3), None, 0, 10))); // el ':' final sobra
        assert_eq!(t("src/a.rs:12: error", 0).map(|x| (x.1, x.4)), Some((Some(12), 11)));
        assert_eq!(t("(src/a.rs:3)", 2).map(|x| (x.0, x.1)), Some(("src/a.rs".into(), Some(3))));
    }

    #[test]
    fn rust_flecha_y_python() {
        assert_eq!(t("  --> src/main.rs:42:7", 10), Some(("src/main.rs".into(), Some(42), Some(7), 6, 22)));
        assert_eq!(t("  File \"x.py\", line 12, in <module>", 9), Some(("x.py".into(), Some(12), None, 8, 12)));
    }

    #[test]
    fn rutas_con_espacios() {
        assert_eq!(d("/a/my file.txt", 2).unwrap().target, "/a/my"); // sin comillas se corta en el espacio
        assert_eq!(t("open \"My Folder/file.txt:12\" now", 12), Some(("My Folder/file.txt".into(), Some(12), None, 6, 27)));
        assert_eq!(d("open '/a b/c.rs' now", 3).map(|l| l.target), None); // fuera de las comillas
        assert_eq!(d("open '/a b/c.rs' now", 9).map(|l| l.target), Some("/a b/c.rs".into()));
        assert_eq!(d("open '/a b/c.rs' now", 9).map(|l| (l.start, l.end)), Some((6, 15)));
        assert_eq!(d("File \"/x y/z.py\", line 3", 10).map(|l| (l.target, l.line)), Some(("/x y/z.py".into(), Some(3))));
        assert_eq!(d("cd My\\ Folder/file.txt ok", 6).map(|l| (l.target, l.start, l.end)), Some(("My Folder/file.txt".into(), 3, 22)));
        assert_eq!(d("cd My\\ Folder/file.txt ok", 6).map(|l| l.target), d("cd My\\ Folder/file.txt ok", 3).map(|l| l.target)); // también sobre el espacio escapado
        assert_eq!(t("it's src/a.rs:3 don't", 8).map(|x| x.0), Some("src/a.rs".into())); // apóstrofos de texto no agrupan
    }

    // las filas con autowrap llenan todas las columnas; la última se rellena con espacios
    fn filas(v: &[&str], cols: usize) -> Vec<char> {
        v.iter().flat_map(|f| format!("{f:<cols$}").chars().collect::<Vec<_>>()).collect()
    }

    #[test]
    fn ruta_partida_en_dos_y_tres_filas() {
        let j = filas(&["see /usr/local/lib", "/rust/foo.rs:42 ok"], 18);
        let l = detectar(&j, 22).unwrap(); // clic en la segunda fila
        assert_eq!((l.target.as_str(), l.line), ("/usr/local/lib/rust/foo.rs", Some(42)));
        assert_eq!(tramos(l.start, l.end, 18, 100), vec![(100, 4, 18), (101, 0, 15)]);
        let j = filas(&["/aaaaaaaa/bbbb", "bbbbbbbbbbbbbb", "cc/d.rs"], 14);
        let l = detectar(&j, 3).unwrap();
        assert_eq!(l.target, format!("/aaaaaaaa/bbbb{}cc/d.rs", "b".repeat(14)));
        assert_eq!(tramos(l.start, l.end, 14, 7), vec![(7, 0, 14), (8, 0, 14), (9, 0, 7)]);
        assert_eq!(tramos(2, 5, 14, 7), vec![(7, 2, 5)]); // en una sola fila
    }

    #[test]
    fn url_partida_entre_filas() {
        let j = filas(&["go https://examp", "le.dev/a/b?q=1 ok"], 16);
        let l = detectar(&j, 20).unwrap();
        assert_eq!((l.kind, l.target.as_str()), (Kind::Url, "https://example.dev/a/b?q=1"));
        assert_eq!(tramos(l.start, l.end, 16, 0), vec![(0, 3, 16), (1, 0, 14)]);
    }

    #[test]
    fn filas_logicas_solo_con_autowrap() {
        let w = |v: &'static [bool]| move |y: usize| v[y];
        assert_eq!(filas_logicas(1, 4, w(&[true, true, false, false])), (0, 2)); // 0->1->2
        assert_eq!(filas_logicas(2, 4, w(&[true, true, false, false])), (0, 2));
        assert_eq!(filas_logicas(1, 4, w(&[false, false, true, false])), (1, 1)); // la siguiente no es continuación
        assert_eq!(filas_logicas(2, 4, w(&[false, false, true, false])), (2, 3));
        let (a, b) = filas_logicas(20, 40, |_| true);
        assert_eq!(b - a + 1, TOPE_FILAS); // tope de filas
    }

    #[test]
    fn sin_falsos_positivos() {
        for s in ["12:30", "a:b", "hello", "3.14", "v1.2", "x:1", "//foo", "...", "a b c"] {
            assert!(d(s, 0).is_none(), "{s}");
        }
        assert!(d("ratio 12:30 now", 8).is_none());
    }

    #[test]
    fn ancho_no_parte_la_ruta() {
        let fila: Vec<char> = "é/a\u{200b}.rs".chars().collect();
        assert_eq!(detectar(&fila, 0).map(|l| l.target), Some("é/a.rs".into()));
    }

    #[test]
    fn app_no_se_abre() {
        let dir = std::env::temp_dir().join("links_test_x.app");
        let _ = std::fs::create_dir_all(&dir);
        assert_eq!(resolver(dir.to_str().unwrap(), None), None);
        let _ = std::fs::remove_dir(&dir);
        assert!(resolver("Cargo.toml", Some(Path::new(env!("CARGO_MANIFEST_DIR")))).is_some());
        assert!(resolver("no/existe.rs", Some(Path::new("/tmp"))).is_none());
        assert!(resolver("x.rs", None).is_none());
    }

    #[test]
    fn editor_argv() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(editor_accion(None, "/a b", Some(1), None), Accion::Lanzar("open".into(), s(&["-t", "/a b"])));
        assert_eq!(editor_accion(Some("code"), "/a.rs", Some(4), Some(2)), Accion::Lanzar("code".into(), s(&["-g", "/a.rs:4:2"])));
        assert_eq!(editor_accion(Some("/usr/local/bin/cursor"), "/a.rs", None, None), Accion::Lanzar("/usr/local/bin/cursor".into(), s(&["-g", "/a.rs"])));
        assert_eq!(editor_accion(Some("zed"), "/a.rs", Some(4), None), Accion::Lanzar("zed".into(), s(&["/a.rs:4"])));
        assert_eq!(editor_accion(Some("subl"), "/a.rs", Some(4), Some(9)), Accion::Lanzar("subl".into(), s(&["/a.rs:4:9"])));
        assert_eq!(editor_accion(Some("idea"), "/a.rs", Some(4), Some(9)), Accion::Lanzar("idea".into(), s(&["--line", "4", "--column", "9", "/a.rs"])));
        assert_eq!(editor_accion(Some("nvim"), "/it's.rs", Some(4), Some(2)), Accion::Dividir("nvim +4 '/it'\\''s.rs'".into()));
        assert_eq!(editor_accion(Some("vim"), "/a.rs", None, None), Accion::Dividir("vim '/a.rs'".into()));
        assert_eq!(editor_accion(Some("nano"), "/a.rs", Some(4), Some(2)), Accion::Dividir("nano +4,2 '/a.rs'".into()));
        assert_eq!(editor_accion(Some("hx"), "/a.rs", Some(4), Some(2)), Accion::Dividir("hx '/a.rs:4:2'".into()));
        assert_eq!(editor_accion(Some("emacs -nw"), "/a.rs", Some(4), None), Accion::Dividir("emacs -nw +4 '/a.rs'".into()));
    }

    #[test]
    fn todos_los_enlaces_de_una_linea() {
        let f: Vec<char> = "see https://a.dev/x, and src/a.rs:3:1 or (./b.rs). plain words".chars().collect();
        let v: Vec<(Kind, String)> = todos(&f).into_iter().map(|l| (l.kind, l.target)).collect();
        assert_eq!(v, vec![(Kind::Url, "https://a.dev/x".into()), (Kind::Path, "src/a.rs".into()), (Kind::Path, "./b.rs".into())]);
        assert!(todos(&"nothing to see here".chars().collect::<Vec<_>>()).is_empty());
    }
}
