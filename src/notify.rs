// Notificaciones del sistema. Desde el .app: UNUserNotificationCenter, las publica conceptShell y al pulsarlas macOS activa la app.
// Sin bundle (cargo run) o si falla: osascript (las atribuye a Script Editor; pulsarlas no vuelve aquí).
// Título y cuerpo vienen de la salida de programas (frontera de confianza): nunca se pegan dentro del texto AppleScript,
// viajan como argumentos (`argv`), así no hay nada que escapar ni inyectar.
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

// Notificación nativa. false = no hay bundle (o no se pudo): el llamante usa osascript.
// shortcut: sin delegado, pulsar la notificación solo activa la app (no enfoca el panel); upgrade: UNUserNotificationCenterDelegate con userInfo.
fn nativa(title: &str, body: &str) -> bool {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSBundle, NSError, NSString};
    use objc2_user_notifications::*;
    unsafe {
        if NSBundle::mainBundle().bundleIdentifier().is_none() {
            return false;
        }
        let centro = UNUserNotificationCenter::currentNotificationCenter();
        // idempotente: macOS pregunta solo la primera vez
        let auth = RcBlock::new(|ok: Bool, e: *mut NSError| {
            if !ok.as_bool() {
                eprintln!("notify: permiso de notificaciones denegado o fallido ({})", if e.is_null() { "sin error".into() } else { (*e).localizedDescription().to_string() });
            }
        });
        centro.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::UNAuthorizationOptionAlert | UNAuthorizationOptions::UNAuthorizationOptionSound, &auth);
        let c = UNMutableNotificationContent::new();
        c.setTitle(&NSString::from_str(&limpiar(title)));
        c.setBody(&NSString::from_str(&limpiar(body)));
        c.setSound(Some(&UNNotificationSound::defaultSound()));
        let id = NSString::from_str(&format!("cs-{:?}", Instant::now()));
        let req = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &c, None);
        let hecho = RcBlock::new(|e: *mut NSError| {
            if !e.is_null() {
                eprintln!("notify: UNUserNotificationCenter: {}", (*e).localizedDescription());
            }
        });
        centro.addNotificationRequest_withCompletionHandler(&req, Some(&hecho));
    }
    true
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
    pub fn notify(&mut self, id: PaneId, title: &str, body: &str) -> bool {
        let ok = self.permitir(id, Instant::now());
        if ok && !nativa(title, body) {
            let mut c = args(title, body);
            std::thread::spawn(move || {
                // un fallo de osascript no debe perderse en silencio: queda en stderr (el aviso dentro de la app sigue saliendo)
                match c.stdout(Stdio::null()).stderr(Stdio::piped()).output() {
                    Ok(o) if !o.status.success() => eprintln!("notify: osascript {}: {}", o.status, String::from_utf8_lossy(&o.stderr).trim()),
                    Err(e) => eprintln!("notify: no se pudo lanzar osascript: {e}"),
                    _ => {}
                }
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
