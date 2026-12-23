use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use winit::event_loop::EventLoopProxy;

// Si el buffer pendiente pasa de esto, el hilo lector espera: el pty del kernel se llena y el shell se bloquea
// (contrapresión real), así `yes` no llena la memoria y Ctrl+C solo tiene poco atrasado.
const MAX_PENDING: usize = 256 * 1024;

// Salida del shell compartida entre el hilo lector y la ventana.
#[derive(Default)]
pub struct Shared {
    buf: Mutex<Vec<u8>>,
    exited: AtomicBool,
}

impl Shared {
    // Añade bytes; devuelve true si el buffer estaba vacío (solo entonces hay que despertar a la ventana).
    fn push(&self, data: &[u8]) -> bool {
        let mut b = self.buf.lock().unwrap();
        let was_empty = b.is_empty();
        b.extend_from_slice(data);
        was_empty
    }

    fn pending(&self) -> usize {
        self.buf.lock().unwrap().len()
    }
}

pub struct Pty {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    shared: Arc<Shared>,
    child: Box<dyn Child + Send + Sync>, // handle del hijo: lo esperamos con `wait` para no dejar zombi
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }
}

impl Pty {
    // Lanza el shell. Los bytes que salgan de él se mandan a la ventana por `proxy`.
    pub fn spawn(cols: u16, rows: u16, shell: &str, proxy: EventLoopProxy<()>) -> Pty {
        let pair = native_pty_system().openpty(size(cols, rows)).expect("no se pudo abrir el pty");
        let mut cmd = CommandBuilder::new(shell);
        cmd.arg("-l"); // shell de login
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "terminal");
        cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
        if std::env::var_os("LANG").is_none() {
            cmd.env("LANG", "en_US.UTF-8");
        }
        // Desde Finder el cwd es "/": arrancamos en $HOME.
        if let Some(h) = std::env::var_os("HOME") {
            cmd.cwd(h);
        }
        let child = pair.slave.spawn_command(cmd).expect("no se pudo lanzar el shell");
        let mut reader = pair.master.try_clone_reader().unwrap();
        let writer = pair.master.take_writer().unwrap();

        // Hilo aparte: leer bloquea, y no queremos congelar la ventana.
        let shared = Arc::new(Shared::default());
        let sh = shared.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                while sh.pending() > MAX_PENDING {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                let Ok(n) = reader.read(&mut buf) else { break };
                // un solo aviso pendiente a la vez: la ventana vacía todo el buffer de golpe
                if n == 0 || (sh.push(&buf[..n]) && proxy.send_event(()).is_err()) {
                    break;
                }
            }
            sh.exited.store(true, Ordering::SeqCst);
            let _ = proxy.send_event(());
        });
        Pty { master: pair.master, writer, shared, child }
    }

    // Saca hasta `max` bytes y dice (shell terminó Y no queda nada), más si quedó algo pendiente.
    // `exited` se lee ANTES de vaciar: si es true, no llega nada nuevo después.
    pub fn take_output(&self, max: usize) -> (Vec<u8>, bool, bool) {
        let exited = self.shared.exited.load(Ordering::SeqCst);
        let mut b = self.shared.buf.lock().unwrap();
        let n = b.len().min(max);
        let out: Vec<u8> = b.drain(..n).collect();
        let queda = !b.is_empty();
        (out, exited && !queda, queda)
    }

    // Recoge al hijo para que no quede zombi.
    pub fn reap(&mut self) {
        let _ = self.child.wait();
    }

    pub fn write(&mut self, bytes: &[u8]) {
        let _ = self.writer.write_all(bytes);
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.master.resize(size(cols, rows));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_el_primer_push_avisa() {
        let s = Shared::default();
        assert!(s.push(b"a"));
        assert!(!s.push(b"b"));
        assert_eq!(s.pending(), 2);
        assert_eq!(std::mem::take(&mut *s.buf.lock().unwrap()), b"ab");
        assert!(s.push(b"c")); // vacío otra vez: avisa de nuevo
    }
}
