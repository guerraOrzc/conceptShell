// Trabajo en hilos de fondo: una closure corre en un hilo suelto y su resultado vuelve por un canal.
// App lo vacía con `drain` dentro de pump (RedrawRequested); cada resultado manda UN aviso al event loop (nunca en bucle).
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use winit::event_loop::EventLoopProxy;

pub struct Bg<T> {
    tx: Sender<T>,
    rx: Receiver<T>,
    proxy: EventLoopProxy<()>,
}

impl<T: Send + 'static> Bg<T> {
    pub fn new(proxy: EventLoopProxy<()>) -> Bg<T> {
        let (tx, rx) = channel();
        Bg { tx, rx, proxy }
    }

    // Corre `f` en un hilo nuevo; al terminar deja el resultado en el canal y avisa una vez.
    pub fn spawn(&self, f: impl FnOnce() -> T + Send + 'static) {
        let (tx, proxy) = (self.tx.clone(), self.proxy.clone());
        std::thread::spawn(move || {
            if tx.send(f()).is_ok() {
                let _ = proxy.send_event(());
            }
        });
    }

    // Los resultados que ya llegaron (sin bloquear).
    pub fn drain(&self) -> Vec<T> {
        self.rx.try_iter().collect()
    }
}

// Corre un comando y devuelve su stdout si terminó con éxito antes de `limite`; si no, lo mata y devuelve None.
// shortcut: si el comando deja un nieto con el pipe abierto, la lectura espera a que éste muera; para git no pasa.
pub fn run_timeout(mut cmd: Command, limite: Duration) -> Option<String> {
    let mut hijo = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut out = hijo.stdout.take()?;
    let lector = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = out.read_to_end(&mut v); // se lee aparte: si no, una salida grande llena el pipe y el hijo se bloquea
        v
    });
    let t0 = Instant::now();
    let estado = loop {
        match hijo.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if t0.elapsed() < limite => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = hijo.kill();
                let _ = hijo.wait();
                break None;
            }
        }
    };
    let v = lector.join().ok()?;
    estado.filter(|s| s.success()).map(|_| String::from_utf8_lossy(&v).into_owned())
}

// Comando git sin tomar el lock del índice (un `git status` de fondo no debe estorbar al git del usuario).
pub fn git_cmd(args: &[&str]) -> Command {
    let mut c = Command::new("git");
    c.args(args).env("GIT_OPTIONAL_LOCKS", "0");
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_devuelve_salida_o_mata() {
        let mut ok = Command::new("sh");
        ok.args(["-c", "echo hola"]);
        assert_eq!(run_timeout(ok, Duration::from_secs(5)).as_deref(), Some("hola\n"));
        let mut lento = Command::new("sleep");
        lento.arg("5");
        let t = Instant::now();
        assert_eq!(run_timeout(lento, Duration::from_millis(100)), None);
        assert!(t.elapsed() < Duration::from_secs(2));
        let mut mal = Command::new("sh");
        mal.args(["-c", "exit 3"]);
        assert_eq!(run_timeout(mal, Duration::from_secs(5)), None); // código != 0
        assert_eq!(run_timeout(Command::new("/no/existe/xyz"), Duration::from_secs(1)), None);
    }

    #[test]
    fn salida_grande_no_bloquea() {
        let mut c = Command::new("sh");
        c.args(["-c", "head -c 300000 /dev/zero | tr '\\0' a"]);
        assert_eq!(run_timeout(c, Duration::from_secs(5)).map(|s| s.len()), Some(300000));
    }
}
