// Integración con Claude Code: panel `claude`, avisos cuando termina o pregunta, enviar selección.
use crate::grid::GridEvent;
use crate::layout::{Dir, PaneId};
use crate::notify::Notifier;
use crate::palette::Act;
use crate::App;
use std::collections::HashSet;
use std::time::{Duration, Instant};

const TOPE: usize = 20_000; // bytes máximos que se mandan a Claude de una vez
const MARCA: &str = "[…truncated]\n";

#[derive(Default)]
pub struct Claude {
    pub pane: Option<PaneId>,        // panel donde corre `claude`
    pub atencion: HashSet<PaneId>,   // paneles que avisaron sin que los mirases (punto en su pestaña)
    notifier: Notifier,
    pub pendiente: Option<(PaneId, Instant)>, // `claude` por escribir en ese panel en cuanto su shell muestre el primer prompt
}

const HOLGURA: Duration = Duration::from_millis(150);
const ESPERA_SHELL: Duration = Duration::from_millis(2500); // si el shell no marca prompt (OSC 133), se escribe pasado esto

impl Claude {
    // Un panel cerrado deja de ser el de Claude y de pedir atención.
    pub fn cerrado(&mut self, id: PaneId) {
        if self.pane == Some(id) {
            self.pane = None;
        }
        self.atencion.remove(&id);
        if self.pendiente.is_some_and(|p| p.0 == id) {
            self.pendiente = None;
        }
    }
}

// Recorta a TOPE bytes conservando el FINAL (en una salida de comando lo útil, el error, suele estar al final) y lo marca.
// shortcut: siempre se queda con la cola, también en una selección larga; si molesta, elegir cabeza/cola según el origen.
pub fn recortar(t: &str) -> String {
    if t.len() <= TOPE {
        return t.to_string();
    }
    let mut i = t.len() - TOPE;
    while !t.is_char_boundary(i) {
        i += 1;
    }
    format!("{MARCA}{}", &t[i..])
}

// Avisar solo si NO lo estás mirando: panel sin foco, o ventana sin foco.
pub fn debe_avisar(panel_con_foco: bool, ventana_con_foco: bool) -> bool {
    !(panel_con_foco && ventana_con_foco)
}

// Texto de la línea de estado: "título: cuerpo", sin control y acotado.
pub fn aviso_texto(titulo: &str, cuerpo: &str) -> String {
    format!("{}: {}", crate::notify::limpiar(titulo), crate::notify::limpiar(cuerpo))
}

impl App {
    pub fn claude(&mut self, a: Act) {
        match a {
            Act::ClaudePane => drop(self.claude_abrir()),
            Act::SendToClaude => self.claude_enviar(),
            _ => {}
        }
    }
    pub fn claude_elegido(&mut self, _i: usize, _alt: bool) {}

    // Pasa el foco a un panel de cualquier pestaña.
    fn enfocar_en_cualquier_tab(&mut self, id: PaneId) {
        let Some(t) = self.tabs.iter().position(|t| t.contiene(id)) else { return };
        self.active = t;
        self.tabs[t].focus = id;
        self.drag_pane = None;
        self.relayout();
        self.foco_cambio();
    }

    // Escribe el comando de Claude cuando el shell del panel ya está listo (primer prompt) o vence la espera:
    // escribir antes se pierde. Lo llama `pump`.
    pub fn claude_listo(&mut self) {
        let Some((id, hasta)) = self.claude.pendiente else { return };
        let Some(s) = self.sessions.get(&id) else { return self.claude.pendiente = None };
        let ahora = Instant::now();
        // con el prompt a la vista basta una pausa corta: el shell aún tiene que entrar en modo de lectura (si no, el terminal hace eco doble)
        let hasta = if s.grid.prompts().is_empty() { hasta } else { hasta.min(ahora + HOLGURA) };
        self.claude.pendiente = Some((id, hasta));
        if ahora >= hasta {
            self.claude.pendiente = None;
            let cmd = format!("{}\r", self.cfg.claude_command);
            self.escribir_en(id, cmd.as_bytes());
        }
    }

    // ⌘⇧L: foco al panel de Claude si ya existe; si no, lo abre a la derecha (misma carpeta) y escribe `claude`.
    // Devuelve true si ya estaba abierto.
    fn claude_abrir(&mut self) -> bool {
        if let Some(id) = self.claude.pane.filter(|id| self.sessions.contains_key(id)) {
            self.enfocar_en_cualquier_tab(id);
            self.avisar(vec!["Claude pane focused".into()], false);
            return true;
        }
        let antes = self.foco();
        self.split_focused(Dir::Horizontal);
        if self.foco() != antes {
            self.claude.pane = Some(self.foco());
            self.claude.pendiente = Some((self.foco(), Instant::now() + ESPERA_SHELL));
            self.avisar(vec!["Claude pane opened".into()], false);
        } else {
            self.avisar(vec!["No room to open a Claude pane: close a pane or enlarge the window".into()], true);
        }
        false
    }

    // ⌘⇧K: selección (o último comando + salida) al panel de Claude como pegado, SIN Enter.
    // Si Claude no estaba abierto solo lo abre y avisa: el arranque de `claude` no tiene señal de "listo" fiable,
    // y pegar antes iría al shell. shortcut: hay que repetir ⌘⇧K; si hiciera falta, esperar al primer evento del panel.
    fn claude_enviar(&mut self) {
        let g = self.grid();
        let texto = g.selection_text().filter(|t| !t.is_empty()).or_else(|| {
            let c = crate::aipanel::contexto(g, "");
            let cmd = c.last_command?;
            Some(format!("$ {cmd}\n{}", c.last_output.unwrap_or_default()))
        });
        let Some(texto) = texto else { return self.avisar(vec!["Nothing to send: ⌘⇧K sends the selection, or the last command and its output".into()], false) };
        if !self.claude_abrir() {
            return self.avisar(vec!["Claude is starting — press ⌘⇧K again to send".into()], false);
        }
        let Some(id) = self.claude.pane else { return };
        let bracketed = self.sessions.get(&id).is_some_and(|s| s.grid.bracketed_paste);
        let texto = recortar(&texto);
        self.escribir_en(id, &crate::input::paste_bytes(&texto, bracketed));
        self.avisar(vec![format!("Sent {} lines to Claude", texto.lines().count())], false);
    }

    // Eventos del panel `id` ya sacados de su grilla (campana, OSC 9/777): aviso del sistema + punto en la pestaña.
    pub fn claude_eventos(&mut self, id: PaneId, evs: Vec<GridEvent>) {
        let Some(t) = self.tabs.get(self.active) else { return };
        if !evs.is_empty() {
            crate::dbg(format_args!("claude_eventos pane={id} evs={evs:?} foco={} win_focus={}", t.focus, self.win_focus));
        }
        if !debe_avisar(t.focus == id, self.win_focus) {
            return;
        }
        let Some((titulo, cuerpo)) = evs.into_iter().find_map(|e| match e {
            GridEvent::Notify { title, body } => Some((title, body)),
            GridEvent::Bell => Some((String::new(), "Needs your attention".into())),
            _ => None,
        }) else { return };
        let titulo = if titulo.is_empty() { self.sessions.get(&id).map_or("conceptShell".into(), |s| s.titulo()) } else { titulo };
        self.claude.atencion.insert(id);
        self.claude.notifier.notify(id, &titulo, &cuerpo);
        // Aviso dentro de la app (línea de estado): no depende de los permisos de notificaciones de macOS.
        self.aviso = Some((aviso_texto(&titulo, &cuerpo), false, std::time::Instant::now() + std::time::Duration::from_secs(crate::AVISO_SEG)));
        if let Some(r) = &self.ready {
            r.window.request_user_attention(Some(winit::window::UserAttentionType::Informational));
        }
        self.redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Grid;
    use std::io::Write;
    use std::process::{Command, Stdio};

    #[test]
    fn recorta_conservando_el_final() {
        assert_eq!(recortar("corto"), "corto");
        let largo = format!("{}FIN", "a".repeat(TOPE));
        let r = recortar(&largo);
        assert!(r.starts_with(MARCA) && r.ends_with("FIN") && r.len() <= TOPE + MARCA.len());
        let kanji = "日".repeat(TOPE); // 3 bytes por carácter: no parte uno por la mitad
        assert!(recortar(&kanji).len() <= TOPE + MARCA.len());
    }

    #[test]
    fn pegado_sin_enter() {
        let b = crate::input::paste_bytes(&recortar("a\nb"), true);
        assert_eq!(b, b"\x1b[200~a\nb\x1b[201~".to_vec());
        assert!(!b.ends_with(b"\r") && !b.ends_with(b"\n"));
    }

    #[test]
    fn texto_del_aviso_en_la_app() {
        assert_eq!(aviso_texto("zsh", "Needs your attention"), "zsh: Needs your attention");
        assert_eq!(aviso_texto("a\x1b", "b\n"), "a: b");
    }

    #[test]
    fn avisa_solo_si_no_lo_miras() {
        assert!(!debe_avisar(true, true));
        assert!(debe_avisar(false, true));
        assert!(debe_avisar(true, false));
        assert!(debe_avisar(false, false));
    }

    #[test]
    fn cerrar_olvida_el_panel() {
        let mut c = Claude { pane: Some(3), ..Default::default() };
        c.atencion.insert(3);
        c.cerrado(4);
        assert!(c.pane.is_some());
        c.cerrado(3);
        assert!(c.pane.is_none() && c.atencion.is_empty());
    }

    fn alimentar(g: &mut Grid, s: &str) {
        let mut p = vte::Parser::new();
        p.advance(g, s.as_bytes());
    }

    // Lo que esperamos de Claude Code: BEL (preferredNotifChannel terminal_bell), OSC 9 (iterm2) y OSC 777 (hook).
    #[test]
    fn la_grilla_entiende_lo_que_emite_claude() {
        let mut g = Grid::new(40, 5);
        alimentar(&mut g, "\x07\x1b]9;Claude needs your permission\x07\x1b]777;notify;Claude Code;Task done\x1b\\");
        assert_eq!(
            g.events,
            vec![
                GridEvent::Bell,
                GridEvent::Notify { title: String::new(), body: "Claude needs your permission".into() },
                GridEvent::Notify { title: "Claude Code".into(), body: "Task done".into() },
            ]
        );
    }

    // El script de shell/claude-notify.sh recibe JSON hostil y solo puede devolver un OSC 777 limpio dentro de un JSON.
    #[test]
    fn script_del_hook_sanea() {
        let json = r#"{"message":"hecho\u001b]0;pwn\u0007 \u001b[31mrojo; otro\u0000 fin"}"#;
        let mut h = Command::new("sh").arg(concat!(env!("CARGO_MANIFEST_DIR"), "/shell/claude-notify.sh"))
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        h.stdin.take().unwrap().write_all(json.as_bytes()).unwrap();
        let o = h.wait_with_output().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&o.stdout).expect("el script imprime JSON");
        let seq = v["terminalSequence"].as_str().unwrap();
        assert!(seq.starts_with("\x1b]777;notify;Claude Code;") && seq.ends_with('\x07'));
        let cuerpo = &seq["\x1b]777;notify;Claude Code;".len()..seq.len() - 1];
        assert!(!cuerpo.chars().any(|c| c.is_control() || c == ';'), "cuerpo con control o ';': {cuerpo:?}");
        assert!(cuerpo.contains("rojo"));
        // sin jq legible / JSON roto: mensaje genérico
        let mut h = Command::new("sh").arg(concat!(env!("CARGO_MANIFEST_DIR"), "/shell/claude-notify.sh"))
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        h.stdin.take().unwrap().write_all(b"no es json").unwrap();
        let v: serde_json::Value = serde_json::from_slice(&h.wait_with_output().unwrap().stdout).unwrap();
        assert!(v["terminalSequence"].as_str().unwrap().contains("Needs your attention"));
    }
}
