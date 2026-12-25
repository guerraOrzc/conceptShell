// Una sesión = todo lo de UN terminal: grilla, parser, pty y su estado (selección, rueda, si el shell terminó).
use crate::grid::{Grid, GridEvent};
use crate::{input, pty};
use std::path::PathBuf;
use winit::event_loop::EventLoopProxy;

// Bytes que sacamos del buffer por vuelta dentro de `pump`.
const CHUNK: usize = 16 * 1024;

// Estado git de la carpeta del panel. Lo rellena un hilo de fondo (paso 0 / P1); la línea de estado solo lo lee.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct GitInfo {
    pub branch: String,
    pub ahead: u32,
    pub behind: u32,
    pub staged: u32,
    pub dirty: u32,
    pub untracked: u32,
    pub added: u32,   // líneas añadidas en el árbol de trabajo respecto a HEAD (índice + sin añadir)
    pub removed: u32, // líneas quitadas
}

pub struct Session {
    pub grid: Grid,
    parser: vte::Parser,
    pty: pty::Pty,
    pub exited: bool,      // el shell terminó: la próxima tecla cierra el panel
    pub mouse: input::Mouse, // selección / arrastre / rueda de ESTE terminal
    pub git: Option<GitInfo>, // None = no es repo o aún no se sabe
    pub events: Vec<GridEvent>, // eventos del grid ya sacados; App::pump los atiende y los vacía
    pub last_cmd: String, // último comando terminado (OSC 133 D) en este panel; "" si ninguno
    pub git_cwd: Option<String>, // carpeta (OSC 7) para la que se pidió el último git
}

impl Session {
    // Lanza el shell. Su hilo lector avisa por `proxy` (un solo aviso pendiente a la vez).
    pub fn new(cols: usize, rows: usize, shell: &str, colors: (u32, u32), cwd: Option<PathBuf>, proxy: EventLoopProxy<()>) -> Session {
        let mut grid = Grid::new(cols, rows);
        grid.set_default_colors(colors.0, colors.1);
        let pty = pty::Pty::spawn(cols as u16, rows as u16, shell, cwd, proxy);
        Session { grid, parser: vte::Parser::new(), pty, exited: false, mouse: Default::default(), git: None, events: Vec::new(), last_cmd: String::new(), git_cwd: None }
    }

    // Saca y parsea UN trozo (hasta 16 KB) de la salida. Devuelve (bytes parseados, queda más por leer).
    pub fn pump(&mut self) -> (usize, bool) {
        let (bytes, exited, queda) = self.pty.take_output(CHUNK);
        self.parser.advance(&mut self.grid, &bytes);
        self.grid.norm();
        // respuestas a DA/DSR/CPR: van de vuelta al shell
        if !self.grid.replies.is_empty() {
            self.pty.write(&self.grid.replies);
            self.grid.replies.clear();
        }
        for e in &self.grid.events {
            if let GridEvent::CommandDone { cmd, .. } = e {
                if !cmd.trim().is_empty() {
                    self.last_cmd = cmd.trim().replace('\n', " ");
                }
            }
        }
        self.events.append(&mut self.grid.events);
        if exited && !self.exited {
            self.exited = true;
            self.pty.reap();
            self.parser.advance(&mut self.grid, "\r\n[proceso terminado — pulsa cualquier tecla para cerrar]".as_bytes());
            self.grid.norm();
        }
        (bytes.len(), queda)
    }

    pub fn write(&mut self, bytes: &[u8]) {
        self.pty.write(bytes);
    }

    // Cambia columnas/filas (grilla y pty) solo si de verdad cambiaron.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        if (cols, rows) != (self.grid.cols, self.grid.rows) {
            self.grid.resize(cols, rows);
            self.pty.resize(cols as u16, rows as u16);
        }
    }

    // Título del panel: el que puso el shell, si no la carpeta actual, si no "conceptShell".
    pub fn titulo(&self) -> String {
        let g = &self.grid;
        let carpeta = g.cwd.as_deref().map(crate::aipanel::decodificar);
        g.title.as_deref().filter(|t| !t.is_empty())
            .or_else(|| carpeta.as_deref().and_then(|c| c.trim_end_matches('/').rsplit('/').next()).filter(|t| !t.is_empty()))
            .unwrap_or("conceptShell")
            .to_string()
    }

    // Carpeta actual del shell (la última que avisó por OSC 7), si existe.
    pub fn cwd(&self) -> Option<PathBuf> {
        self.grid.cwd.as_deref().and_then(cwd_de_osc7)
    }
}

// OSC 7 (`file://host/ruta%20x` o una ruta suelta) -> carpeta que existe; si no, None (y se usa $HOME).
// shortcut: se ignora el host, así que un ssh a otra máquina abre una carpeta local con ese nombre si existe.
pub fn cwd_de_osc7(raw: &str) -> Option<PathBuf> {
    let ruta = match raw.strip_prefix("file://") {
        Some(r) => &r[r.find('/')?..],
        None => raw,
    };
    let p = PathBuf::from(crate::aipanel::decodificar(ruta));
    (p.is_absolute() && p.is_dir()).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::cwd_de_osc7;

    #[test]
    fn cwd_osc7() {
        let d = std::env::temp_dir().join("term cwd é test");
        std::fs::create_dir_all(&d).unwrap();
        let ruta = d.to_str().unwrap().replace(' ', "%20").replace('é', "%C3%A9");
        for host in ["", "localhost", "mi-mac.local"] {
            assert_eq!(cwd_de_osc7(&format!("file://{host}{ruta}")), Some(d.clone()), "host {host:?}");
        }
        assert_eq!(cwd_de_osc7(d.to_str().unwrap()), Some(d.clone())); // ruta suelta
        assert_eq!(cwd_de_osc7("file://host/no/existe/xyz"), None);
        assert_eq!(cwd_de_osc7("relativa/dir"), None);
        assert_eq!(cwd_de_osc7("file://host"), None);
        std::fs::remove_dir(&d).unwrap();
    }
}

impl Drop for Session {
    // Al cerrar un panel con el shell vivo: lo matamos (si no, solo cerrar el pty lo dejaría colgado).
    fn drop(&mut self) {
        if !self.exited {
            self.pty.kill();
        }
    }
}
