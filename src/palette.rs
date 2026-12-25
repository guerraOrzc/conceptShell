// Paleta de comandos (Cmd+P): acciones de la app + comandos recientes (esta sesión e historial de zsh).
use crate::App;
use std::collections::HashSet;
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act { Copy, Paste, Clear, FontUp, FontDown, FontReset, PrevPrompt, NextPrompt, CopyLast, Blink, Config, ReloadConfig, Ask, Explain, SplitRight, SplitDown, FocusNext, Zoom, ClosePane, Quit, NewTab, CloseTab, NextTab, PrevTab, Projects, Search, NextMatch, PrevMatch, PrView, ClaudePane, SendToClaude, History, GitDiff, SaveLayout }

#[derive(Clone, PartialEq, Debug)]
pub enum Kind { Action(Act), Cmd }

#[derive(Clone, Debug)]
pub struct Item {
    pub label: String,
    pub hint: &'static str, // atajo, a la derecha
    pub kind: Kind,
}

const ACCIONES: &[(&str, &str, Act)] = &[
    ("Copy", "⌘C", Act::Copy),
    ("Paste", "⌘V", Act::Paste),
    ("Clear", "⌘K", Act::Clear),
    ("Font bigger", "⌘+", Act::FontUp),
    ("Font smaller", "⌘-", Act::FontDown),
    ("Font reset", "⌘0", Act::FontReset),
    ("Previous prompt", "⌘↑", Act::PrevPrompt),
    ("Next prompt", "⌘↓", Act::NextPrompt),
    ("Copy last output", "⌘⇧C", Act::CopyLast),
    ("Toggle cursor blink", "", Act::Blink),
    ("Open config file", "", Act::Config),
    ("Reload config", "", Act::ReloadConfig),
    ("Ask AI…", "⌘I", Act::Ask),
    ("Explain last command", "⌘⇧E", Act::Explain),
    ("Split right", "⌘D", Act::SplitRight),
    ("Split down", "⌘⇧D", Act::SplitDown),
    ("Focus next pane", "⌘⌥←→↑↓", Act::FocusNext),
    ("Zoom pane", "⌘⇧↩", Act::Zoom),
    ("Close pane", "", Act::ClosePane),
    ("New tab", "⌘T", Act::NewTab),
    ("Close tab", "⌘W", Act::CloseTab),
    ("Next tab", "⌃⇥", Act::NextTab),
    ("Previous tab", "⌃⇧⇥", Act::PrevTab),
    ("Quit", "⌘Q", Act::Quit),
    ("Open project…", "⌘O", Act::Projects),
    ("Search in output", "⌘F", Act::Search),
    ("Next match", "⌘G", Act::NextMatch),
    ("Previous match", "⌘⇧G", Act::PrevMatch),
    ("Pull request / CI", "⌘⇧P", Act::PrView),
    ("Open Claude pane", "⌘⇧L", Act::ClaudePane),
    ("Send selection to Claude", "⌘⇧K", Act::SendToClaude),
    ("Project history", "⌘Y", Act::History),
    ("Git diff", "", Act::GitDiff),
    ("Save project layout", "", Act::SaveLayout),
];

// Nombre de una acción (el de la paleta).
pub fn etiqueta(a: Act) -> &'static str {
    ACCIONES.iter().find(|x| x.2 == a).map_or("", |x| x.0)
}

// Atajos Cmd+tecla de los paquetes nuevos (la tecla en minúscula, con o sin Shift).
pub fn atajo_nuevo(tecla: &str, shift: bool) -> Option<Act> {
    Some(match (tecla, shift) {
        ("o", false) => Act::Projects,
        ("f", false) => Act::Search,
        ("g", false) => Act::NextMatch,
        ("g", true) => Act::PrevMatch,
        ("p", true) => Act::PrView,
        ("l", true) => Act::ClaudePane,
        ("k", true) => Act::SendToClaude,
        ("y", false) => Act::History, // ⌘Y como el historial de Safari; ⌘⇧H lo tapa macOS
        _ => return None,
    })
}

pub const MAX_VIS: usize = 12;

#[derive(Default)]
pub struct Palette {
    pub open: bool,
    pub query: String,
    items: Vec<Item>,
    pub filtered: Vec<(usize, Vec<usize>)>, // índice en `items` + posiciones (en chars) que coinciden
    pub selected: usize,
    pub scroll: usize,
    pub vis: std::cell::Cell<usize>,
}

pub enum Out { None, Close, Run(Item, bool) } // bool = ejecutar (Cmd+Enter)

impl Palette {
    pub fn item(&self, i: usize) -> &Item {
        &self.items[self.filtered[i].0]
    }

    // recientes: (comando, es del proyecto). Los del proyecto llevan el hint "project".
    pub fn abrir(&mut self, recientes: Vec<(String, bool)>) {
        self.items = ACCIONES.iter().map(|&(l, h, a)| Item { label: l.into(), hint: h, kind: Kind::Action(a) }).collect();
        self.items.extend(recientes.into_iter().map(|(c, p)| Item { label: c, hint: if p { "project" } else { "" }, kind: Kind::Cmd }));
        self.open = true;
        self.query.clear();
        self.filtrar();
    }

    pub fn filtrar(&mut self) {
        let mut v: Vec<(i32, usize, Vec<usize>)> = self.items.iter().enumerate()
            .filter_map(|(i, it)| fuzzy(&self.query, &it.label).map(|(s, p)| (s, i, p))).collect();
        v.sort_by_key(|&(s, i, _)| (std::cmp::Reverse(s), i)); // empate: acciones primero, luego lo más nuevo
        self.filtered = v.into_iter().map(|(_, i, p)| (i, p)).collect();
        self.selected = 0;
        self.scroll = 0;
    }

    // Filas que caben de verdad (las fija el dibujo; con line_height alto o ventana baja son menos que MAX_VIS).
    fn vis(&self) -> usize {
        match self.vis.get() { 0 => MAX_VIS, v => v }
    }

    fn mover(&mut self, d: isize) {
        let n = self.filtered.len();
        if n == 0 {
            return;
        }
        self.selected = (self.selected as isize + d).rem_euclid(n as isize) as usize;
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + self.vis() {
            self.scroll = self.selected + 1 - self.vis();
        }
    }

    pub fn elegido(&self, i: usize, ejecutar: bool) -> Out {
        if i < self.filtered.len() { Out::Run(self.item(i).clone(), ejecutar) } else { Out::None }
    }

    pub fn tecla(&mut self, ev: &KeyEvent, super_k: bool, ctrl: bool) -> Out {
        match &ev.logical_key {
            Key::Named(NamedKey::Escape) => return Out::Close,
            Key::Named(NamedKey::Enter) => return self.elegido(self.selected, super_k),
            Key::Named(NamedKey::ArrowUp) => self.mover(-1),
            Key::Named(NamedKey::ArrowDown) => self.mover(1),
            Key::Named(NamedKey::Backspace) => {
                self.query.pop();
                self.filtrar();
            }
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("p") => self.mover(-1),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("n") => self.mover(1),
            Key::Character(c) if super_k && c.eq_ignore_ascii_case("p") => return Out::Close,
            _ => {
                if let (false, false, Some(t)) = (super_k, ctrl, &ev.text) {
                    let t: String = t.chars().filter(|c| !c.is_control()).collect();
                    if !t.is_empty() {
                        self.query.push_str(&t);
                        self.filtrar();
                    }
                }
            }
        }
        Out::None
    }
}

// Coincidencia por subsecuencia, sin mayúsculas. Devuelve (puntaje, posiciones en chars).
// Bonos: letras seguidas e inicio de palabra; pequeña penalización por empezar tarde.
pub fn fuzzy(q: &str, text: &str) -> Option<(i32, Vec<usize>)> {
    let t: Vec<char> = text.chars().collect();
    let mut pos = Vec::new();
    let (mut score, mut i) = (0i32, 0usize);
    for qc in q.chars().flat_map(|c| c.to_lowercase()).filter(|c| !c.is_whitespace()) {
        let j = (i..t.len()).find(|&j| t[j].to_lowercase().next() == Some(qc))?;
        score += 10;
        if pos.last() == Some(&(j.wrapping_sub(1))) {
            score += 15;
        }
        if j == 0 || !t[j - 1].is_alphanumeric() {
            score += 20;
        }
        if pos.is_empty() {
            score -= (j as i32).min(10);
        }
        pos.push(j);
        i = j + 1;
    }
    Some((score, pos))
}

// Historial de zsh (formato normal o extendido `: 1700000000:0;cmd`): más nuevo primero, sin repetidos.
// Las líneas que acaban en `\` siguen en la siguiente; se unen con un espacio para poder escribirlas en una sola línea.
pub fn parse_history(bytes: &[u8], max: usize) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut cmds: Vec<String> = Vec::new();
    let mut cur: Option<String> = None;
    for line in text.lines() {
        let line = match cur.take() {
            Some(prev) => format!("{prev} {}", line.trim_start()),
            None => line.to_string(),
        };
        if let Some(s) = line.strip_suffix('\\') {
            cur = Some(s.trim_end().to_string());
            continue;
        }
        cmds.push(quitar_fecha(&line).trim().to_string());
    }
    if let Some(c) = cur {
        cmds.push(quitar_fecha(&c).trim().to_string());
    }
    let skip = cmds.len().saturating_sub(max);
    dedup(cmds.into_iter().skip(skip).rev())
}

fn quitar_fecha(l: &str) -> &str {
    l.strip_prefix(": ").and_then(|r| r.split_once(';')).filter(|(m, _)| m.split(':').all(|p| p.trim().parse::<u64>().is_ok())).map_or(l, |(_, c)| c)
}

fn dedup(it: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    it.filter(|c| !c.is_empty() && seen.insert(c.clone())).collect()
}

// Orden final: esta sesión, luego el proyecto del panel, luego zsh; sin repetidos (gana la primera aparición).
// El bool marca los que vienen del proyecto.
fn unir(sesion: Vec<String>, proyecto: Vec<String>, zsh: Vec<String>) -> Vec<(String, bool)> {
    let mut visto = HashSet::new();
    let marcados = sesion.into_iter().map(|c| (c, false)).chain(proyecto.into_iter().map(|c| (c, true))).chain(zsh.into_iter().map(|c| (c, false)));
    marcados.filter(|(c, _)| !c.is_empty() && visto.insert(c.clone())).collect()
}

// Solo lectura: las últimas ~1 MB del archivo alcanzan para 2000 entradas.
fn leer_historial() -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let Some(home) = std::env::var_os("HOME") else { return vec![] };
    let Ok(mut f) = std::fs::File::open(std::path::Path::new(&home).join(".zsh_history")) else { return vec![] };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let cortado = len > 1 << 20;
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(len.saturating_sub(1 << 20))).is_err() || f.read_to_end(&mut buf).is_err() {
        return vec![];
    }
    if cortado && let Some(n) = buf.iter().position(|&b| b == b'\n') {
        buf.drain(..=n); // primera línea probablemente partida
    }
    parse_history(&buf, 2000)
}

// Comandos de esta sesión (de las líneas de entrada de los bloques), más nuevo primero.
fn comandos_sesion(g: &crate::grid::Grid) -> Vec<String> {
    let v = g.blocks().into_iter().rev().filter_map(|b| {
        crate::aipanel::texto_comando(g, &b)
    });
    dedup(v)
}

impl App {
    fn cerrar_paleta(&mut self) {
        self.palette.open = false;
        if let Some(r) = &mut self.ready {
            r.gpu.invalidar(); // sin esto las filas "limpias" conservarían el recuadro
        }
        self.redraw();
    }

    // true = el evento ya se atendió (no sigue su camino normal).
    pub fn paleta_evento(&mut self, el: &ActiveEventLoop, ev: &WindowEvent) -> bool {
        match ev {
            WindowEvent::KeyboardInput { event: k, .. } if !self.palette.open => {
                let abre = k.state.is_pressed() && self.mods.super_key() && !self.mods.shift_key() && matches!(&k.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("p"));
                if abre && !self.sess().exited {
                    let proyecto = self.sess().cwd().map(|c| crate::history::comandos_proyecto(&c, 200)).unwrap_or_default();
                    self.palette.abrir(unir(comandos_sesion(self.grid()), proyecto, leer_historial()));
                    self.redraw();
                }
                abre
            }
            WindowEvent::KeyboardInput { event: k, .. } => {
                if k.state.is_pressed() {
                    match self.palette.tecla(k, self.mods.super_key(), self.mods.control_key()) {
                        Out::None => self.redraw(),
                        Out::Close => self.cerrar_paleta(),
                        Out::Run(it, ej) => self.paleta_ejecutar(el, it, ej),
                    }
                }
                true
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } if self.palette.open => {
                let Some(r) = &self.ready else { return true };
                let s = r.window.inner_size();
                let l = r.font.pal_layout(s.width as usize, s.height as usize, self.palette.filtered.len());
                let (x, y) = self.mouse_pos;
                let (x, y) = (x as usize, y as usize);
                if x < l.x || x >= l.x + l.w || y < l.y || y >= l.y + l.h {
                    self.cerrar_paleta(); // clic fuera
                } else if y >= l.items_y && y < l.items_y + l.vis * l.rh {
                    let i = self.palette.scroll + (y - l.items_y) / l.rh;
                    if let Out::Run(it, _) = self.palette.elegido(i, false) {
                        self.paleta_ejecutar(el, it, false);
                    }
                }
                true
            }
            WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. } => self.palette.open, // cerrada: el mouse sigue su camino
            _ => false,
        }
    }

    fn paleta_ejecutar(&mut self, el: &ActiveEventLoop, it: Item, ejecutar: bool) {
        self.cerrar_paleta();
        match it.kind {
            // se escribe sin salto de línea para poder editarlo; Cmd+Enter lo corre
            Kind::Cmd => self.escribir(format!("{}{}", it.label, if ejecutar { "\r" } else { "" }).as_bytes()),
            Kind::Action(a) => self.accion(el, a),
        }
    }

    fn accion(&mut self, el: &ActiveEventLoop, a: Act) {
        match a {
            Act::Copy => {
                if let Some(t) = self.grid().selection_text() {
                    crate::input::copiar(&t);
                }
            }
            Act::Paste => {
                let b = crate::input::paste_bytes(&crate::input::pegado(), self.grid().bracketed_paste);
                self.escribir(&b);
            }
            Act::Clear => {
                self.sess_mut().grid.clear_all();
                self.escribir(b"\x0c");
            }
            Act::FontUp | Act::FontDown | Act::FontReset => {
                self.size = match a {
                    Act::FontDown => self.size - 1.0,
                    Act::FontReset => self.cfg.font_size,
                    _ => self.size + 1.0,
                }
                .clamp(8.0, 48.0);
                self.aplicar_fuente(self.scale);
            }
            Act::PrevPrompt | Act::NextPrompt => {
                if !self.grid().is_alt() && self.sess_mut().grid.goto_prompt(a == Act::PrevPrompt) {
                    self.redraw();
                }
            }
            Act::CopyLast => {
                if let Some(t) = self.grid().last_output() {
                    crate::input::copiar(&t);
                }
            }
            Act::Blink => {
                self.cfg.cursor_blink = !self.cfg.cursor_blink;
                self.reset_blink();
                self.redraw();
            }
            Act::Config => abrir_config(),
            Act::ReloadConfig => self.recargar_config(true),
            Act::Ask => self.abrir_ia(crate::ai::AiKind::Command),
            Act::Explain => self.abrir_ia(crate::ai::AiKind::Explain),
            Act::SplitRight => self.split_focused(crate::layout::Dir::Horizontal),
            Act::SplitDown => self.split_focused(crate::layout::Dir::Vertical),
            Act::FocusNext => self.focus_next(),
            Act::Zoom => self.toggle_zoom(),
            Act::ClosePane => {
                self.close_pane(self.foco());
                if self.salir {
                    el.exit();
                }
            }
            Act::NewTab => self.new_tab(),
            Act::CloseTab => self.cerrar_tab(self.active),
            Act::NextTab => self.tab_rel(1),
            Act::PrevTab => self.tab_rel(-1),
            Act::Quit => el.exit(),
            Act::Projects | Act::Search | Act::NextMatch | Act::PrevMatch | Act::PrView | Act::ClaudePane | Act::SendToClaude | Act::History | Act::GitDiff | Act::SaveLayout => self.lanzar(a),
        }
    }
}

// Crea el archivo solo si falta (create_new: nunca pisa uno existente) y lo abre con el editor de texto.
fn abrir_config() {
    let Some(home) = std::env::var_os("HOME") else { return };
    let dir = std::path::Path::new(&home).join(".config/terminal");
    let path = dir.join("config");
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::OpenOptions::new().write(true).create_new(true).open(&path);
    let _ = std::process::Command::new("open").arg("-t").arg(&path).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_basico() {
        assert!(fuzzy("cpy", "Copy").is_some());
        assert!(fuzzy("CP", "copy").is_some()); // sin mayúsculas
        assert!(fuzzy("yc", "copy").is_none()); // el orden importa
        assert!(fuzzy("z", "copy").is_none());
        assert_eq!(fuzzy("", "x"), Some((0, vec![])));
        assert_eq!(fuzzy("co", "Copy").unwrap().1, vec![0, 1]);
    }

    #[test]
    fn fuzzy_puntaje() {
        let seguido = fuzzy("fo", "font bigger").unwrap().0;
        let suelto = fuzzy("fo", "fxxo").unwrap().0;
        assert!(seguido > suelto);
        let palabra = fuzzy("nb", "next blink").unwrap().0;
        let medio = fuzzy("nb", "xnxxbxx").unwrap().0;
        assert!(palabra > medio);
    }

    #[test]
    fn historial_extendido_continuacion_y_dedup() {
        let h = b": 1700000000:0;ls -la\n: 1700000001:0;echo a \\\n  b\n: 1700000002:0;ls -la\nplain cmd\n\xff\xfebad\n";
        let v = parse_history(h, 2000);
        assert_eq!(v[0], "\u{fffd}\u{fffd}bad"); // inválido -> lossy, el más nuevo primero
        assert_eq!(v[1], "plain cmd");
        assert_eq!(v[2], "ls -la"); // dedup: queda la ocurrencia más nueva
        assert_eq!(v[3], "echo a b"); // continuación unida
        assert_eq!(v.len(), 4);
        assert_eq!(parse_history(h, 2).len(), 2); // límite
    }

    #[test]
    fn unir_orden_y_dedup() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let r = unir(v(&["a", "b"]), v(&["c", "a", "d"]), v(&["d", "e", "c", "f"]));
        let cmds: Vec<&str> = r.iter().map(|(c, _)| c.as_str()).collect();
        assert_eq!(cmds, ["a", "b", "c", "d", "e", "f"]);
        let marcas: Vec<bool> = r.iter().map(|x| x.1).collect();
        assert_eq!(marcas, [false, false, true, true, false, false]); // "a" queda como sesión
        assert!(unir(vec![], vec![], vec![]).is_empty());
    }

    #[test]
    fn filtro_mantiene_acciones_y_comandos() {
        let mut p = Palette::default();
        p.abrir(vec![("cargo test".into(), false), ("ls".into(), true)]);
        assert_eq!(p.filtered.len(), ACCIONES.len() + 2);
        assert_eq!(p.item(0).label, "Copy"); // sin consulta: acciones primero
        p.query = "cop".into();
        p.filtrar();
        assert_eq!(p.item(0).kind, Kind::Action(Act::Copy));
        p.query = "cargo".into();
        p.filtrar();
        assert_eq!(p.filtered.len(), 1);
        assert_eq!(p.item(0).kind, Kind::Cmd);
    }

    #[test]
    fn mover_no_salta_filas_y_la_elegida_siempre_se_ve() {
        let mut p = Palette::default();
        p.abrir((0..40).map(|i| (format!("c{i}"), false)).collect());
        p.vis.set(6); // line_height alto: caben 6, no MAX_VIS
        let n = p.filtered.len();
        for paso in [1isize, -1] {
            for _ in 0..2 * n {
                let antes = p.selected;
                p.mover(paso);
                assert_eq!(p.selected, (antes as isize + paso).rem_euclid(n as isize) as usize); // exactamente una fila
                assert!(p.selected >= p.scroll && p.selected < p.scroll + 6, "oculta: sel {} scroll {}", p.selected, p.scroll);
            }
        }
    }
}
