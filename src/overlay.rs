// Popup genérico de lista (título, filas con pista a la derecha, filtro opcional, scroll). Los paquetes lo abren con `abrir`
// y reciben la elección en `App::overlay_elegido`. Mismo look que la paleta. Cerrado NO toca ningún evento.
use crate::App;
use crate::palette::{Act, fuzzy};
use crate::render::{Font, caja_redonda, mezcla};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{Key, NamedKey};

pub const MAX_VIS: usize = 12;

pub struct Fila {
    pub label: String,
    pub hint: String, // alineada a la derecha ("" = nada)
}

pub enum Out { None, Close, Pick(usize, bool) } // índice en `items`; bool = acción alternativa (Cmd+Enter)

#[derive(Default)]
pub struct Overlay {
    pub open: bool,
    pub id: &'static str, // quién lo abrió ("projects", "history"…), para saber qué hacer con la elección
    pub title: String,
    pub items: Vec<Fila>,
    pub filtro: bool, // acepta texto para filtrar
    pub query: String,
    pub shown: Vec<usize>, // índices de `items` que pasan el filtro, en orden
    pub selected: usize,   // posición dentro de `shown`
    pub scroll: usize,
}

pub struct Geom {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    pub rh: usize,
    pub items_y: usize,
    pub vis: usize,
}

impl Overlay {
    pub fn abrir(&mut self, id: &'static str, title: &str, items: Vec<Fila>, filtro: bool) {
        *self = Overlay { open: true, id, title: title.into(), items, filtro, ..Default::default() };
        self.filtrar();
    }

    fn filtrar(&mut self) {
        let mut v: Vec<(i32, usize)> = self.items.iter().enumerate().filter_map(|(i, it)| fuzzy(&self.query, &it.label).map(|(s, _)| (s, i))).collect();
        v.sort_by_key(|&(s, i)| (std::cmp::Reverse(s), i));
        self.shown = v.into_iter().map(|(_, i)| i).collect();
        (self.selected, self.scroll) = (0, 0);
    }

    fn mover(&mut self, d: isize) {
        let n = self.shown.len();
        if n == 0 {
            return;
        }
        self.selected = (self.selected as isize + d).rem_euclid(n as isize) as usize;
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + MAX_VIS {
            self.scroll = self.selected + 1 - MAX_VIS;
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
        let max = self.shown.len().saturating_sub(MAX_VIS);
        self.scroll = (self.scroll as isize + lineas).clamp(0, max as isize) as usize;
    }

    pub fn geom(&self, cw: usize, ch: usize, w: usize, h: usize) -> Geom {
        let bw = (w * 6 / 10).max(cw * 30).min(w);
        let (rh, y) = (ch + 6, h / 10);
        let qh = rh + 6;
        let vis = self.shown.len().clamp(1, MAX_VIS).min(h.saturating_sub(y + qh) / rh).max(1);
        Geom { x: (w - bw) / 2, y, w: bw, h: qh + vis * rh + 8, rh, items_y: y + qh, vis }
    }

    // Clic en (x, y) px: fuera del recuadro cierra; sobre una fila la elige.
    pub fn clic(&self, g: &Geom, x: usize, y: usize) -> Out {
        if x < g.x || x >= g.x + g.w || y < g.y || y >= g.y + g.h {
            Out::Close
        } else if y >= g.items_y {
            self.elegir(self.scroll + (y - g.items_y) / g.rh, false)
        } else {
            Out::None
        }
    }
}

fn rect(buf: &mut [u32], width: usize, (x, y, w, h): (usize, usize, usize, usize), c: u32) {
    for row in buf.chunks_mut(width).skip(y).take(h) {
        if let Some(px) = row.get_mut(x.min(width)..(x + w).min(width)) {
            px.fill(c);
        }
    }
}

impl Font {
    pub fn draw_overlay(&mut self, buf: &mut [u32], width: usize, height: usize, o: &Overlay) {
        let g = o.geom(self.cw, self.ch, width, height);
        let claro = ((self.bg >> 16) & 255) * 3 + ((self.bg >> 8) & 255) * 6 + (self.bg & 255) > 1275;
        let polo = if claro { 0 } else { 0xffffff };
        let (caja, borde) = (mezcla(self.bg, polo, 8), mezcla(self.bg, polo, 35));
        let (txt, tenue, acento) = (mezcla(self.bg, polo, 90), mezcla(self.bg, polo, 50), self.accent);
        caja_redonda(buf, width, (g.x, g.y, g.w, g.h), self.radio, borde, caja);
        let (tx, ty) = (g.x + 12, g.y + 6);
        let cols = g.w.saturating_sub(24) / self.cw;
        let (cabecera, color) = match (o.filtro, o.query.is_empty()) {
            (true, false) => (o.query.clone(), txt),
            (true, true) => (format!("{}…", o.title), tenue),
            _ => (o.title.clone(), tenue),
        };
        let cab: Vec<char> = cabecera.chars().collect();
        let cab = &cab[cab.len().saturating_sub(cols.saturating_sub(1))..];
        for (k, &c) in cab.iter().enumerate() {
            self.draw_glyph(buf, width, c, (tx + k * self.cw, ty, 1), (color, caja));
        }
        if o.filtro && !o.query.is_empty() {
            rect(buf, width, (tx + cab.len() * self.cw, ty, 2, self.ch), txt); // cursor
        }
        rect(buf, width, (g.x + 1, g.items_y - 3, g.w - 2, 1), borde);
        if o.shown.is_empty() {
            for (k, c) in "No matches".chars().enumerate() {
                self.draw_glyph(buf, width, c, (tx + k * self.cw, g.items_y + 3, 1), (tenue, caja));
            }
        }
        for (fila, pos) in (o.scroll..o.shown.len()).take(g.vis).enumerate() {
            let y = g.items_y + fila * g.rh;
            let bg = if pos == o.selected { mezcla(caja, acento, 22) } else { caja };
            if pos == o.selected {
                rect(buf, width, (g.x + 1, y, g.w - 2, g.rh), bg);
                rect(buf, width, (g.x + 1, y, 2, g.rh), acento);
            }
            let it = &o.items[o.shown[pos]];
            let hint: Vec<char> = it.hint.chars().collect();
            let max = (g.w.saturating_sub(24) / self.cw).saturating_sub(hint.len() + 1);
            for (k, c) in it.label.chars().take(max).enumerate() {
                self.draw_glyph(buf, width, c, (tx + k * self.cw, y + 3, 1), (txt, bg));
            }
            let hx = g.x + g.w - 12 - hint.len() * self.cw;
            for (k, &c) in hint.iter().enumerate() {
                self.draw_glyph(buf, width, c, (hx + k * self.cw, y + 3, 1), (tenue, bg));
            }
        }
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
            Out::Pick(i, alt) => {
                let id = self.overlay.id;
                self.cerrar_overlay();
                self.overlay_elegido(id, i, alt);
            }
        }
        true
    }

    // Aquí cae la elección de cualquier overlay: cada paquete añade su brazo por `id`.
    fn overlay_elegido(&mut self, _id: &str, _i: usize, _alt: bool) {}

    // Marcador de las funciones que aún no existen: abre un overlay de un renglón.
    pub fn pronto(&mut self, nombre: &str) {
        let f = Fila { label: "Coming soon".into(), hint: String::new() };
        self.overlay.abrir("pronto", nombre, vec![f], false);
        self.redraw();
    }

    // Punto único donde las acciones nuevas (atajo o paleta) se conectan a su función; cada paquete cambia su brazo.
    pub fn lanzar(&mut self, a: Act) {
        self.pronto(crate::palette::etiqueta(a));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lista(n: usize) -> Overlay {
        let mut o = Overlay::default();
        o.abrir("t", "Titulo", (0..n).map(|i| Fila { label: format!("item {i}"), hint: String::new() }).collect(), true);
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
        sin_filtro.abrir("t", "x", vec![Fila { label: "a".into(), hint: "h".into() }], false);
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
