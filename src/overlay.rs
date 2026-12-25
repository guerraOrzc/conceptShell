// Popup genérico de lista (título, filas con pista a la derecha, filtro opcional, scroll). Los paquetes lo abren con `abrir`
// y reciben la elección en `App::overlay_elegido`. Mismo look que la paleta. Cerrado NO toca ningún evento.
use crate::App;
use crate::palette::{Act, fuzzy};
use crate::render::{Font, FilaV};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{Key, NamedKey};

pub const MAX_VIS: usize = 12;

// Colores de marca (los mismos del resto de la UI: render.rs).
pub const VERDE: u32 = 0x6fcf97;
pub const ROJO: u32 = 0xf26d78;
pub const AMARILLO: u32 = 0xe5c07b;
pub const GRIS: u32 = 0x727985;

#[derive(Default)]
pub struct Fila {
    pub label: String,
    pub hint: String, // alineada a la derecha ("" = nada)
    // shortcut: pinta solo el primer glifo del label y del hint si es ✓ ✗ ● –; subir si hace falta color en otras partes.
    pub color: Option<u32>,
}

pub enum Out { None, Close, Refresh, Pick(usize, bool) } // índice en `items`; bool = acción alternativa (Cmd+Enter)

#[derive(Default)]
pub struct Overlay {
    pub open: bool,
    pub id: &'static str, // quién lo abrió ("projects", "history"…), para saber qué hacer con la elección
    pub title: String,
    pub items: Vec<Fila>,
    pub filtro: bool, // acepta texto para filtrar
    pub recargable: bool, // `r` (sin filtro) o Cmd+R piden recargar: Out::Refresh
    pub query: String,
    pub shown: Vec<usize>, // índices de `items` que pasan el filtro, en orden
    pub selected: usize,   // posición dentro de `shown`
    pub scroll: usize,
    pub vis: std::cell::Cell<usize>,
}

pub type Geom = crate::render::PalLayout;

impl Overlay {
    pub fn abrir(&mut self, id: &'static str, title: &str, items: Vec<Fila>, filtro: bool) {
        *self = Overlay { open: true, id, title: title.into(), items, filtro, ..Default::default() };
        self.filtrar();
    }

    // Cambia título y filas de un overlay ya abierto (resultado de un trabajo de fondo); conserva abierto y sin filtro.
    pub fn reemplazar(&mut self, title: &str, items: Vec<Fila>) {
        self.title = title.into();
        self.items = items;
        self.query.clear();
        self.filtrar();
    }

    fn filtrar(&mut self) {
        let mut v: Vec<(i32, usize)> = self.items.iter().enumerate().filter_map(|(i, it)| fuzzy(&self.query, &it.label).map(|(s, _)| (s, i))).collect();
        v.sort_by_key(|&(s, i)| (std::cmp::Reverse(s), i));
        self.shown = v.into_iter().map(|(_, i)| i).collect();
        (self.selected, self.scroll) = (0, 0);
    }

    // Filas que caben de verdad (las fija el dibujo; con line_height alto o ventana baja son menos que MAX_VIS).
    fn vis(&self) -> usize {
        match self.vis.get() { 0 => MAX_VIS, v => v }
    }

    fn mover(&mut self, d: isize) {
        let n = self.shown.len();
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

    fn elegir(&self, pos: usize, alt: bool) -> Out {
        self.shown.get(pos).map_or(Out::None, |&i| Out::Pick(i, alt))
    }

    pub fn tecla(&mut self, k: &Key, texto: Option<&str>, super_k: bool, ctrl: bool) -> Out {
        match k {
            Key::Named(NamedKey::Escape) => return Out::Close,
            Key::Named(NamedKey::Enter) => return self.elegir(self.selected, super_k),
            Key::Named(NamedKey::ArrowUp) => self.mover(-1),
            Key::Named(NamedKey::ArrowDown) => self.mover(1),
            Key::Named(NamedKey::Backspace) if self.filtro => {
                self.query.pop();
                self.filtrar();
            }
            Key::Character(c) if self.recargable && c.eq_ignore_ascii_case("r") && !ctrl && (super_k || !self.filtro) => return Out::Refresh,
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("p") => self.mover(-1),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("n") => self.mover(1),
            _ => {
                if let (true, false, false, Some(t)) = (self.filtro, super_k, ctrl, texto) {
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

    pub fn rueda(&mut self, lineas: isize) {
        let max = self.shown.len().saturating_sub(self.vis());
        self.scroll = (self.scroll as isize + lineas).clamp(0, max as isize) as usize;
    }

    pub fn geom(&self, cw: usize, ch: usize, w: usize, h: usize) -> Geom {
        crate::render::lista_layout(cw, ch, w, h, self.shown.len(), MAX_VIS)
    }

    // Clic en (x, y) px: fuera del recuadro cierra; sobre una fila la elige.
    pub fn clic(&self, g: &Geom, x: usize, y: usize) -> Out {
        if x < g.x || x >= g.x + g.w || y < g.y || y >= g.y + g.h {
            Out::Close
        } else if y >= g.items_y && y < g.items_y + g.vis * g.rh {
            self.elegir(self.scroll + (y - g.items_y) / g.rh, false)
        } else {
            Out::None
        }
    }
}

impl Font {
    pub fn draw_overlay(&mut self, buf: &mut [u32], width: usize, height: usize, o: &Overlay) {
        let g = o.geom(self.cw, self.ch, width, height);
        o.vis.set(g.vis);
        let filas: Vec<FilaV> = (o.scroll..o.shown.len())
            .take(g.vis)
            .map(|pos| {
                let it = &o.items[o.shown[pos]];
                FilaV { tag: "", label: &it.label, hint: &it.hint, color: it.color, marcas: &[], sel: pos == o.selected }
            })
            .collect();
        let cab = match (o.filtro, o.query.is_empty()) {
            (true, false) => (o.query.clone(), false, true),
            (true, true) => (format!("{}…", o.title), true, true),
            _ => (o.title.clone(), true, false),
        };
        let pie = if o.id == "proyectos" { "enter open in new tab   ⌘enter open in split   esc close" } else { "↑↓ move   enter select   esc close" };
        self.dibujar_lista(buf, width, &g, (&cab.0, cab.1, cab.2), (pie, ""), &filas);
    }
}

impl App {
    fn cerrar_overlay(&mut self) {
        self.overlay.open = false;
        if let Some(r) = &mut self.ready {
            r.gpu.invalidar(); // sin esto las filas "limpias" conservarían el recuadro
        }
        self.redraw();
    }

    // true = el evento ya se atendió. Con el overlay CERRADO siempre false: no toca teclas ni mouse.
    pub fn overlay_evento(&mut self, ev: &WindowEvent) -> bool {
        if !self.overlay.open {
            return false;
        }
        let out = match ev {
            WindowEvent::KeyboardInput { event: k, .. } => {
                if !k.state.is_pressed() {
                    return true;
                }
                self.overlay.tecla(&k.logical_key, k.text.as_deref(), self.mods.super_key(), self.mods.control_key())
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                let Some(r) = &self.ready else { return true };
                let s = r.window.inner_size();
                let g = self.overlay.geom(r.font.cw, r.font.ch, s.width as usize, s.height as usize);
                self.overlay.clic(&g, self.mouse_pos.0 as usize, self.mouse_pos.1 as usize)
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let ch = self.ready.as_ref().map_or(16.0, |r| r.font.ch as f64);
                let l = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -(*y as f64) * 3.0,
                    MouseScrollDelta::PixelDelta(p) => -p.y / ch,
                };
                self.overlay.rueda(l.round() as isize);
                Out::None
            }
            WindowEvent::MouseInput { .. } => return true,
            _ => return false, // movimiento del puntero, modificadores, redibujo… siguen su camino
        };
        match out {
            Out::None => self.redraw(),
            Out::Close => self.cerrar_overlay(),
            Out::Refresh => {
                if self.overlay.id == "pr" {
                    self.pr_view();
                }
            }
            Out::Pick(i, alt) => {
                let id = self.overlay.id;
                self.cerrar_overlay();
                self.overlay_elegido(id, i, alt);
            }
        }
        true
    }

    // Aquí cae la elección de cualquier overlay: cada paquete añade su brazo por `id`.
    fn overlay_elegido(&mut self, id: &str, i: usize, alt: bool) {
        match id {
            "proyectos" => self.proyecto_elegido(i, alt),
            "claude" => self.claude_elegido(i, alt),
            "pr" => self.pr_elegido(i, alt),
            "historial" => self.historial_elegido(i, alt),
            _ => {}
        }
    }

    // Marcador de las funciones que aún no existen: abre un overlay de un renglón.
    pub fn pronto(&mut self, nombre: &str) {
        let f = Fila { label: "Coming soon".into(), ..Default::default() };
        self.overlay.abrir("pronto", nombre, vec![f], false);
        self.redraw();
    }

    // Punto único donde las acciones nuevas (atajo o paleta) se conectan a su función; cada paquete cambia su brazo.
    pub fn lanzar(&mut self, a: Act) {
        match a {
            Act::Projects | Act::SaveLayout => self.proyectos(a), // projects.rs
            Act::ClaudePane | Act::SendToClaude => self.claude(a), // claude.rs
            Act::PrView => self.pr_view(), // pr.rs
            Act::History => self.historial_proyecto(), // history.rs
            Act::Search | Act::NextMatch | Act::PrevMatch => self.buscar(a), // search.rs
            _ => self.pronto(crate::palette::etiqueta(a)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lista(n: usize) -> Overlay {
        let mut o = Overlay::default();
        o.abrir("t", "Titulo", (0..n).map(|i| Fila { label: format!("item {i}"), ..Default::default() }).collect(), true);
        o
    }
    fn char_key(c: &str) -> Key {
        Key::Character(c.into())
    }

    #[test]
    fn flechas_envuelven_y_enter_elige() {
        let mut o = lista(3);
        o.tecla(&Key::Named(NamedKey::ArrowUp), None, false, false);
        assert_eq!(o.selected, 2); // da la vuelta
        assert!(matches!(o.tecla(&Key::Named(NamedKey::Enter), None, false, false), Out::Pick(2, false)));
        assert!(matches!(o.tecla(&Key::Named(NamedKey::Enter), None, true, false), Out::Pick(2, true))); // Cmd+Enter
        assert!(matches!(o.tecla(&Key::Named(NamedKey::Escape), None, false, false), Out::Close));
    }

    #[test]
    fn scroll_sigue_a_las_filas_que_caben() {
        let mut o = lista(20);
        o.vis.set(5); // ventana baja: caben 5, no MAX_VIS
        for _ in 0..6 {
            o.tecla(&Key::Named(NamedKey::ArrowDown), None, false, false);
        }
        assert_eq!((o.selected, o.scroll), (6, 2));
    }

    #[test]
    fn filtro_y_scroll() {
        let mut o = lista(30);
        for _ in 0..13 {
            o.tecla(&Key::Named(NamedKey::ArrowDown), None, false, false);
        }
        assert_eq!((o.selected, o.scroll), (13, 2));
        o.tecla(&char_key("2"), Some("2"), false, false);
        o.tecla(&char_key("5"), Some("5"), false, false);
        assert_eq!(o.shown, vec![25]); // "25"
        assert!(matches!(o.tecla(&Key::Named(NamedKey::Enter), None, false, false), Out::Pick(25, false)));
        o.rueda(100);
        assert_eq!(o.scroll, 0); // pocas filas: nada que scrollear
        let mut o = lista(30);
        o.rueda(100);
        assert_eq!(o.scroll, 18);
        let mut sin_filtro = Overlay::default();
        sin_filtro.abrir("t", "x", vec![Fila { label: "a".into(), hint: "h".into(), ..Default::default() }], false);
        sin_filtro.tecla(&char_key("z"), Some("z"), false, false);
        assert!(sin_filtro.query.is_empty() && sin_filtro.shown == vec![0]); // sin filtro el texto no hace nada
    }

    #[test]
    fn clic_dentro_fuera_y_sobre_fila() {
        let o = lista(5);
        let g = o.geom(8, 16, 800, 500);
        assert!(matches!(o.clic(&g, g.x - 1, g.y), Out::Close));
        assert!(matches!(o.clic(&g, g.x + 5, g.y + g.h + 1), Out::Close));
        assert!(matches!(o.clic(&g, g.x + 5, g.y + 2), Out::None)); // la cabecera
        assert!(matches!(o.clic(&g, g.x + 5, g.items_y + g.rh + 1), Out::Pick(1, false)));
    }
}
