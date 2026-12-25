// Notificaciones del sistema vía osascript, sin dependencias. Título y cuerpo vienen de la salida de programas (frontera de confianza):
// nunca se pegan dentro del texto AppleScript, viajan como argumentos (`argv`), así no hay nada que escapar ni inyectar.
use crate::layout::PaneId;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MIN_ENTRE: Duration = Duration::from_secs(5); // como mucho una por panel cada 5 s
const MAX: usize = 200;

// Sin caracteres de control y con tope; un `-` inicial se evita para que osascript no lo tome por opción.
pub fn limpiar(s: &str) -> String {
    let t: String = s.chars().filter(|c| !c.is_control()).take(MAX).collect();
    if t.starts_with('-') { format!(" {t}") } else { t }
}

fn args(title: &str, body: &str) -> Command {
    let mut c = Command::new("osascript");
    c.args(["-e", "on run argv", "-e", "display notification (item 2 of argv) with title (item 1 of argv)", "-e", "end run", "--"]);
    c.arg(limpiar(title)).arg(limpiar(body));
    c
}

#[derive(Default)]
pub struct Notifier {
    ultima: HashMap<PaneId, Instant>,
}

impl Notifier {
    pub fn permitir(&mut self, id: PaneId, ahora: Instant) -> bool {
        let ok = self.ultima.get(&id).is_none_or(|t| ahora.duration_since(*t) >= MIN_ENTRE);
        if ok {
            self.ultima.insert(id, ahora);
        }
        ok
    }

    // Manda la notificación desde un hilo (osascript tarda); false si el límite de ritmo la descartó.
    #[allow(dead_code)] // todavía no se llama desde ningún sitio (paso 0)
    pub fn notify(&mut self, id: PaneId, title: &str, body: &str) -> bool {
        let ok = self.permitir(id, Instant::now());
        if ok {
            let mut c = args(title, body);
            std::thread::spawn(move || {
                let _ = c.stdout(Stdio::null()).stderr(Stdio::null()).status();
            });
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limpiar_quita_control_y_guion() {
        assert_eq!(limpiar("a\nb\x1b[31m\0c"), "ab[31mc");
        assert_eq!(limpiar("-e x"), " -e x");
        assert_eq!(limpiar(&"x".repeat(500)).len(), MAX);
    }

    // La inyección clásica llega intacta como dato: osascript devuelve el argumento tal cual y no ejecuta nada.
    #[test]
    fn comillas_no_inyectan_applescript() {
        let t = r#"x" & (do shell script "touch /tmp/cs_inyectado") & ""#;
        let mut c = Command::new("osascript");
        c.args(["-e", "on run argv", "-e", "return item 1 of argv", "-e", "end run", "--"]).arg(limpiar(t));
        let o = c.output().unwrap();
        if o.status.success() {
            assert_eq!(String::from_utf8_lossy(&o.stdout).trim_end_matches('\n'), t);
            assert!(!std::path::Path::new("/tmp/cs_inyectado").exists());
        }
        let _ = args("t", "b"); // arma el comando sin ejecutarlo
    }

    #[test]
    fn un_aviso_cada_5s_por_panel() {
        let (mut n, t0) = (Notifier::default(), Instant::now());
        assert!(n.permitir(1, t0));
        assert!(!n.permitir(1, t0 + Duration::from_secs(4)));
        assert!(n.permitir(2, t0 + Duration::from_secs(4))); // otro panel
        assert!(n.permitir(1, t0 + Duration::from_secs(5)));
    }
}
