use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::path::PathBuf;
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
    child: Option<Box<dyn Child + Send + Sync>>, // handle del hijo: lo esperamos con `wait` para no dejar zombi (None = ya recogido)
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }
}

// Integración de zsh (marcas OSC 133 / OSC 7), embebida en el binario.
// shortcut: solo zsh; bash/fish no tienen integración, añadir su script aquí cuando haga falta.
const ZSHENV: &str = include_str!("../shell/zsh/.zshenv");

// Escribe el ZDOTDIR con nuestro .zshenv (solo si cambió) y devuelve su ruta.
// shortcut: usa temp_dir(); en macOS es por usuario, en Linux /tmp es compartido (usar XDG_RUNTIME_DIR).
fn zsh_integration_dir() -> Option<std::path::PathBuf> {
    let dir = std::env::temp_dir().join("terminal-shell-integration").join("zsh");
    let file = dir.join(".zshenv");
    if std::fs::read_to_string(&file).ok().as_deref() != Some(ZSHENV) {
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(&file, ZSHENV).ok()?;
    }
    Some(dir)
}

// Comando del shell con su entorno; aparte de `spawn` para poder probarlo sin ventana.
fn shell_command(shell: &str) -> CommandBuilder {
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
    // Integración: ZDOTDIR apunta a nuestro dir; el .zshenv de ahí lo devuelve al original.
    let es_zsh = std::path::Path::new(shell).file_name().is_some_and(|n| n == "zsh");
    if es_zsh
        && std::env::var_os("TERMINAL_NO_INTEGRATION").is_none_or(|v| v != "1")
        && let Some(dir) = zsh_integration_dir()
    {
        cmd.env("TERMINAL_ORIG_ZDOTDIR", std::env::var_os("ZDOTDIR").unwrap_or_default());
        cmd.env("ZDOTDIR", dir);
    }
    cmd
}

// Mata al hijo y lo espera en un hilo propio (así no queda zombi ni se bloquea la UI).
fn matar_y_recoger(mut c: Box<dyn Child + Send + Sync>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let _ = c.kill();
        let _ = c.wait();
    })
}

impl Pty {
    // Lanza el shell. Los bytes que salgan de él se mandan a la ventana por `proxy`.
    pub fn spawn(cols: u16, rows: u16, shell: &str, cwd: Option<PathBuf>, proxy: EventLoopProxy<()>) -> Pty {
        let pair = native_pty_system().openpty(size(cols, rows)).expect("no se pudo abrir el pty");
        let mut cmd = shell_command(shell);
        if let Some(d) = cwd {
            cmd.cwd(d); // si es None queda $HOME (lo puso shell_command)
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
        Pty { master: pair.master, writer, shared, child: Some(child) }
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
        if let Some(mut c) = self.child.take() {
            let _ = c.wait();
        }
    }

    // Mata al hijo (al cerrar un panel con el shell vivo) y lo recoge en un hilo aparte: la ventana no espera.
    pub fn kill(&mut self) {
        if let Some(c) = self.child.take() {
            matar_y_recoger(c);
        }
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
    fn matar_y_recoger_no_deja_zombi() {
        let pair = native_pty_system().openpty(size(80, 24)).unwrap();
        let mut cmd = CommandBuilder::new("sleep");
        cmd.arg("30");
        let child = pair.slave.spawn_command(cmd).unwrap();
        let pid = child.process_id().unwrap().to_string();
        let vivo = |p: &str| std::process::Command::new("kill").args(["-0", p]).stderr(std::process::Stdio::null()).status().unwrap().success();
        assert!(vivo(&pid));
        let t = std::time::Instant::now();
        matar_y_recoger(child).join().unwrap();
        // kill -0 también acierta con un zombi: si falla, el hijo ya se recogió
        assert!(!vivo(&pid));
        assert!(t.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn solo_el_primer_push_avisa() {
        let s = Shared::default();
        assert!(s.push(b"a"));
        assert!(!s.push(b"b"));
        assert_eq!(s.pending(), 2);
        assert_eq!(std::mem::take(&mut *s.buf.lock().unwrap()), b"ab");
        assert!(s.push(b"c")); // vacío otra vez: avisa de nuevo
    }

    // Corre zsh en un pty con HOME falso (o el real si `home` es None), escribe `entradas` y devuelve las marcas OSC 133 + salida cruda.
    fn correr(home: Option<&std::path::Path>, entradas: &[&str]) -> (Vec<String>, String) {
        let pair = native_pty_system().openpty(size(80, 24)).unwrap();
        let mut cmd = shell_command("/bin/zsh");
        if let Some(h) = home {
            cmd.env("HOME", h);
            cmd.cwd(h);
            cmd.env("TERMINAL_ORIG_ZDOTDIR", "");
        }
        let mut child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let mut w = pair.master.take_writer().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut b = [0u8; 4096];
            while let Ok(n) = reader.read(&mut b) {
                if n == 0 || tx.send(b[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let mut out = Vec::new();
        let leer = |out: &mut Vec<u8>, ms: u64| {
            while let Ok(c) = rx.recv_timeout(std::time::Duration::from_millis(ms)) {
                out.extend(c);
            }
        };
        leer(&mut out, 1500);
        for e in entradas {
            w.write_all(e.as_bytes()).unwrap();
            leer(&mut out, 700);
        }
        let _ = child.kill();
        let s = String::from_utf8_lossy(&out).into_owned();
        let mut marcas = Vec::new();
        for p in s.split("\x1b]133;").skip(1) {
            marcas.push(p.split('\x07').next().unwrap().to_string());
        }
        (marcas, s)
    }

    #[test]
    fn marcas_osc133_con_zshrc_ajeno() {
        let home = std::env::temp_dir().join(format!("terminal-test-home-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            home.join(".zshrc"),
            "PS1='%% '\n_mio() { PS1='mio> ' }\nprecmd_functions+=(_mio)\n",
        )
        .unwrap();
        let (m, raw) = correr(Some(&home), &["echo hi\r", "false\r", "\r", "exit\r"]);
        let _ = std::fs::remove_dir_all(&home);
        println!("{m:?}");
        assert_eq!(m, ["A", "B", "C", "D;0", "A", "B", "C", "D;1", "A", "B", "A", "B", "C"], "{raw:?}");
        assert!(raw.contains("\x1b]7;file://"));
        assert!(raw.contains("mio> "));
    }

    // Manual: cargo test dotfiles_reales -- --ignored --nocapture (solo lee, no toca nada)
    #[test]
    #[ignore]
    fn dotfiles_reales() {
        let (m, raw) = correr(None, &["echo hi\r", "false\r", "exit\r"]);
        println!("{m:?}\n{raw:?}");
    }
}
