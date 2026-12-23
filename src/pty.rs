use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::io::{Read, Write};
use winit::event_loop::EventLoopProxy;

pub struct Pty {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    _child: Box<dyn Child + Send + Sync>, // guardamos el handle: no se suelta ni queda zombi mientras vive el Pty
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }
}

impl Pty {
    // Lanza el shell. Los bytes que salgan de él se mandan a la ventana por `proxy`.
    pub fn spawn(cols: u16, rows: u16, proxy: EventLoopProxy<Vec<u8>>) -> Pty {
        let pair = native_pty_system().openpty(size(cols, rows)).expect("no se pudo abrir el pty");
        let mut cmd = CommandBuilder::new(std::env::var("SHELL").unwrap_or("/bin/zsh".into()));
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
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || proxy.send_event(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
            let _ = proxy.send_event(Vec::new()); // vacío = el shell terminó
        });
        Pty { master: pair.master, writer, _child: child }
    }

    pub fn write(&mut self, bytes: &[u8]) {
        let _ = self.writer.write_all(bytes);
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.master.resize(size(cols, rows));
    }
}
