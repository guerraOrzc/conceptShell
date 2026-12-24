// Panel de IA (Cmd+I / Cmd+Shift+E): estado, contexto que se manda y teclas. El dibujo está en render.rs.
use crate::ai::{AiContext, AiKind, AiRequest, AiState, AiStatus};
use crate::grid::{Block, Grid};
use crate::App;
use std::time::Instant;
use winit::event::{MouseScrollDelta, WindowEvent};
use winit::keyboard::{Key, NamedKey};

pub const AYUDA_SIN_CLAVE: &str = "No credentials. Use `ant auth login` (or set ANTHROPIC_API_KEY), or store a key in the Keychain: security add-generic-password -s terminal-claude -a api -w";
const COLA: usize = 4000; // máximo de caracteres de salida que se mandan (el final)

pub struct Panel {
    pub open: bool,
    pub kind: AiKind,
    pub query: String,
    pub snap: AiState,
    pub asked: bool,   // ya se mandó un pedido
    pub editado: bool, // se tocó la consulta después de pedir: Enter vuelve a preguntar
    pub scroll: usize,
    pub t0: Instant, // para animar los puntos de "Thinking"
}

impl Default for Panel {
    fn default() -> Self {
        Panel { open: false, kind: AiKind::Command, query: String::new(), snap: AiState::default(), asked: false, editado: false, scroll: 0, t0: Instant::now() }
    }
}

impl Panel {
    pub fn ocupado(&self) -> bool {
        matches!(self.snap.status, AiStatus::Thinking | AiStatus::Streaming) || (self.asked && self.snap.status == AiStatus::Idle)
    }
}

// Parte `text` en líneas de como mucho `cols` caracteres: respeta saltos de línea, corta por palabras
// y parte las palabras más largas que una línea. shortcut: cuenta chars, no ancho de columna (CJK se pasa).
pub fn envolver(text: &str, cols: usize) -> Vec<String> {
    let cols = cols.max(1);
    let mut out = Vec::new();
    for par in text.lines() {
        let mut cur = String::new();
        let mut n = 0;
        for w in par.split_whitespace() {
            let mut w: Vec<char> = w.chars().collect();
            if n > 0 && n + 1 + w.len() <= cols {
                cur.push(' ');
                n += 1;
            } else if n > 0 {
                out.push(std::mem::take(&mut cur));
                n = 0;
            }
            while w.len() > cols {
                out.push(w.drain(..cols).collect());
            }
            n += w.len();
            cur.extend(w);
        }
        out.push(cur);
    }
    out
}

// file://host/a%20b -> "/a b" ya viene cortado por grid; aquí solo se decodifican los %XX.
pub fn decodificar(s: &str) -> String {
    let b = s.as_bytes();
    let (mut v, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let h = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], h) {
            (b'%', Some(x)) => {
                v.push(x);
                i += 3;
            }
            (c, _) => {
                v.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&v).into_owned()
}

// Quita el prompt de un texto de línea de comandos buscando su terminador (❯ ➜ % $ # >).
// shortcut: no hay columna de la marca B; con otro prompt puede quedar texto de más.
pub fn quitar_prompt(t: &str) -> String {
    let ini = ["❯ ", "➜ ", "% ", "$ ", "# ", "> "].iter().filter_map(|m| t.find(m).map(|p| p + m.len())).min().unwrap_or(0);
    t[ini..].trim().to_string()
}

// Texto del comando de un bloque (sus líneas de entrada, sin prompt).
pub fn texto_comando(g: &Grid, b: &Block) -> Option<String> {
    let i = b.input?;
    let fin = b.output.map_or(i, |o| o.saturating_sub(1).max(i));
    Some(quitar_prompt(&g.text_between((i, 0), (fin, usize::MAX)).replace('\n', " ")))
}

// Lo único que se manda además de la pregunta. Solo se llama cuando el usuario invoca la IA.
pub fn contexto(g: &Grid, shell: &str) -> AiContext {
    let mut c = AiContext { cwd: g.cwd.as_deref().map(decodificar), shell: shell.to_string(), ..Default::default() };
    if let Some(b) = g.blocks().into_iter().rev().find(|b| b.end.is_some()) {
        c.last_command = texto_comando(g, &b).filter(|t| !t.is_empty());
        c.last_exit = b.exit;
        if let (Some(o), Some(e)) = (b.output, b.end)
            && o <= e
        {
            let t = g.text_between((o, 0), (e, usize::MAX));
            let skip = t.chars().count().saturating_sub(COLA);
            c.last_output = Some(t.chars().skip(skip).collect());
        }
    }
    c
}

impl App {
    fn cerrar_ia(&mut self) {
        self.ai.cancel();
        self.ai_panel.open = false;
        if let Some(r) = &mut self.ready {
            r.gpu.invalidar();
        }
        self.redraw();
    }

    pub fn abrir_ia(&mut self, kind: AiKind) {
        if self.sess().exited {
            return;
        }
        self.ai_panel = Panel { open: true, kind, ..Default::default() };
        if kind == AiKind::Explain {
            self.ia_preguntar();
        }
        if let Some(r) = &mut self.ready {
            r.gpu.invalidar();
        }
        self.redraw();
    }

    fn ia_preguntar(&mut self) {
        self.ai.cancel();
        let context = contexto(self.grid(), &self.cfg.shell);
        let p = &mut self.ai_panel;
        self.ai.ask(AiRequest { kind: p.kind, prompt: p.query.trim().to_string(), context });
        (p.asked, p.editado, p.scroll) = (true, false, 0);
        p.snap = AiState::default();
    }

    // Comando al prompt: sin salto de línea (se puede editar) o con él (Cmd+Enter). paste_bytes quita ESC.
    fn ia_insertar(&mut self, cmd: &str, correr: bool) {
        self.cerrar_ia();
        let mut b = crate::input::paste_bytes(cmd, self.grid().bracketed_paste);
        if correr {
            b.push(b'\r');
        }
        self.escribir(&b);
    }

    // true = el evento ya se atendió (teclas y mouse no llegan al shell con el panel abierto).
    pub fn ia_evento(&mut self, ev: &WindowEvent) -> bool {
        let sup = self.mods.super_key();
        match ev {
            WindowEvent::KeyboardInput { event: k, .. } if !self.ai_panel.open => {
                let kind = match &k.logical_key {
                    Key::Character(c) if sup && c.eq_ignore_ascii_case("i") && !self.mods.shift_key() => AiKind::Command,
                    Key::Character(c) if sup && c.eq_ignore_ascii_case("e") && self.mods.shift_key() => AiKind::Explain,
                    _ => return false,
                };
                if k.state.is_pressed() {
                    self.abrir_ia(kind);
                }
                true
            }
            WindowEvent::KeyboardInput { event: k, .. } => {
                if !k.state.is_pressed() {
                    return true;
                }
                let s = self.ai_panel.snap.clone();
                match &k.logical_key {
                    Key::Named(NamedKey::Escape) => return { self.cerrar_ia(); true },
                    Key::Named(NamedKey::Enter) => {
                        let p = &self.ai_panel;
                        if let (Some(c), false) = (s.command.clone(), p.editado) {
                            self.ia_insertar(&c, sup);
                            return true;
                        }
                        let listo = (!p.ocupado() || p.editado) && p.kind == AiKind::Command && !p.query.trim().is_empty();
                        if listo {
                            self.ia_preguntar();
                        }
                    }
                    Key::Named(NamedKey::ArrowUp) => self.ai_panel.scroll = self.ai_panel.scroll.saturating_sub(1),
                    Key::Named(NamedKey::ArrowDown) => self.ai_panel.scroll += 1, // render.rs lo recorta al máximo
                    Key::Named(NamedKey::Backspace) if self.ai_panel.kind == AiKind::Command => {
                        self.ai_panel.query.pop();
                        self.ai_panel.editado = true;
                    }
                    Key::Character(c) if sup && c.eq_ignore_ascii_case("c") => {
                        let t = if s.text.is_empty() { s.command.unwrap_or_default() } else { s.text };
                        if !t.is_empty() {
                            crate::input::copiar(&t);
                        }
                    }
                    _ => {
                        if let (AiKind::Command, false, false, Some(t)) = (self.ai_panel.kind, sup, self.mods.control_key(), &k.text) {
                            let t: String = t.chars().filter(|c| !c.is_control()).collect();
                            if !t.is_empty() {
                                self.ai_panel.query.push_str(&t);
                                self.ai_panel.editado = true;
                            }
                        }
                    }
                }
                self.redraw();
                true
            }
            WindowEvent::MouseWheel { delta, .. } if self.ai_panel.open => {
                let n = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y.signum() as isize,
                    MouseScrollDelta::PixelDelta(p) => -p.y.signum() as isize,
                };
                self.ai_panel.scroll = self.ai_panel.scroll.saturating_add_signed(n);
                self.redraw();
                true
            }
            WindowEvent::MouseInput { .. } => self.ai_panel.open, // cerrado: el mouse sigue su camino
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(g: &mut Grid, s: &str) {
        vte::Parser::new().advance(g, s.as_bytes());
        g.norm();
    }

    #[test]
    fn envuelve_por_palabras_y_parte_largas() {
        assert_eq!(envolver("hola mundo cruel", 10), vec!["hola mundo", "cruel"]);
        assert_eq!(envolver("abcdefghij", 4), vec!["abcd", "efgh", "ij"]);
        assert_eq!(envolver("a\n\nb", 10), vec!["a", "", "b"]); // respeta saltos
        assert!(envolver("", 5).is_empty());
        assert!(envolver("x y z w", 3).iter().all(|l| l.chars().count() <= 3));
    }

    #[test]
    fn cwd_con_porcentajes() {
        assert_eq!(decodificar("/Users/a%20b/caf%C3%A9"), "/Users/a b/café");
        assert_eq!(decodificar("/50%"), "/50%"); // % suelto queda igual
        assert_eq!(decodificar("/x%zz"), "/x%zz");
    }

    #[test]
    fn contexto_del_ultimo_bloque() {
        let mut g = Grid::new(40, 10);
        feed(&mut g, "\x1b]7;file://host/tmp/mi%20dir\x07");
        feed(&mut g, "\x1b]133;A\x07$ \x1b]133;B\x07ls -la\r\n\x1b]133;C\x07uno\r\ndos\r\n\x1b]133;D;2\x07");
        feed(&mut g, "\x1b]133;A\x07$ \x1b]133;B\x07nuevo sin terminar");
        let c = contexto(&g, "/bin/zsh");
        assert_eq!(c.cwd.as_deref(), Some("/tmp/mi dir"));
        assert_eq!(c.shell, "/bin/zsh");
        assert_eq!(c.last_command.as_deref(), Some("ls -la")); // el bloque en curso no cuenta
        assert_eq!(c.last_exit, Some(2));
        assert!(c.last_output.unwrap().starts_with("uno"));
    }

    #[test]
    fn contexto_sin_bloques() {
        let c = contexto(&Grid::new(10, 3), "sh");
        assert!(c.last_command.is_none() && c.last_output.is_none() && c.cwd.is_none());
    }
}
