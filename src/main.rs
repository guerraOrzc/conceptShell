mod config;
mod gpu;
mod grid;
mod input;
mod pty;
mod render;

use grid::Grid;
use std::sync::Arc;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{Key, NamedKey};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::ModifiersState;
use winit::window::{Window, WindowId};
use std::time::{Duration, Instant};
use winit::event_loop::ControlFlow;

const BLINK: Duration = Duration::from_millis(530);
// Bytes que sacamos del buffer por vuelta dentro de `pump`.
const CHUNK: usize = 16 * 1024;
// Tiempo máximo parseando antes de dibujar un frame.
const BUDGET: Duration = Duration::from_millis(8);


// TERM_DEBUG=1: trazas a stderr con marca de tiempo (ms desde el arranque).
fn dbg(msg: std::fmt::Arguments) {
    static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("TERM_DEBUG").is_some()) {
        eprintln!("[{:>8.1}ms] {msg}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64() % 1000.0 * 1000.0 + 0.0 * T0.get_or_init(Instant::now).elapsed().as_secs_f64());
    }
}

struct Ready {
    window: Arc<Window>,
    gpu: gpu::Gpu,
    font: render::Font,
    pty: pty::Pty,
}

struct App {
    proxy: winit::event_loop::EventLoopProxy<()>,
    cfg: config::Config,
    exited: bool,         // el shell terminó: la próxima tecla cierra
    next_blink: Instant,
    grid: Grid,
    parser: vte::Parser,
    mods: ModifiersState,
    ready: Option<Ready>, // se crea en `resumed`, cuando ya se puede abrir la ventana
    tecla:Option<Instant>,
    mouse: input::Mouse,
}

impl App {
    // Recalcula columnas/filas según el tamaño de la ventana y avisa al shell.
    fn fit(&mut self) {
        let Some(r) = &self.ready else { return };
        let size = r.window.inner_size();
        let cols = (size.width as usize / r.font.cw).max(1);
        let rows = (size.height as usize / r.font.ch).max(1);
        self.grid.resize(cols, rows);
        r.pty.resize(cols as u16, rows as u16);
    }

    // Parsea salida del shell durante ~8 ms como máximo. Si queda más, pide otro redibujo (a ritmo de vsync,
    // con las teclas atendidas entre frame y frame).
    fn pump(&mut self) {
        let t_ev = Instant::now();
        let mut total = 0;
        loop {
            let Some(r) = &self.ready else { return };
            let (bytes, exited, queda) = r.pty.take_output(CHUNK);
            if !bytes.is_empty() {
                self.reset_blink();
            }
            total += bytes.len();
            self.parser.advance(&mut self.grid, &bytes);
            self.grid.norm();
            // respuestas a DA/DSR/CPR: van de vuelta al shell
            if !self.grid.replies.is_empty() {
                if let Some(r) = &mut self.ready {
                    r.pty.write(&self.grid.replies);
                }
                self.grid.replies.clear();
            }
            if exited && !self.exited {
                self.exited = true;
                if let Some(r) = &mut self.ready {
                    r.pty.reap();
                }
                self.parser.advance(&mut self.grid, "\r\n[proceso terminado — pulsa cualquier tecla para cerrar]".as_bytes());
                self.grid.norm();
            }
            if !queda {
                break;
            }
            if t_ev.elapsed() >= BUDGET {
                self.redraw(); // seguimos en el próximo frame
                break;
            }
        }
        dbg(format_args!("pump bytes={total} dur={:?}", t_ev.elapsed()));
    }

    // Cursor visible y el parpadeo vuelve a empezar (al teclear o llegar salida).
    fn reset_blink(&mut self) {
        self.grid.blink_on = true;
        self.next_blink = Instant::now() + BLINK;
    }
}

impl ApplicationHandler<()> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        let attrs = Window::default_attributes().with_title("terminal").with_inner_size(LogicalSize::new(800, 500));
        let window = Arc::new(el.create_window(attrs).unwrap());
        let gpu = gpu::Gpu::new(window.clone());
        let font = render::Font::new(&self.cfg.font_path, self.cfg.font_index, self.cfg.font_size * window.scale_factor() as f32);
        let sz = window.inner_size();
        let (c, f) = ((sz.width as usize / font.cw).max(1) as u16, (sz.height as usize / font.ch).max(1) as u16);
        let pty = pty::Pty::spawn(c, f, &self.cfg.shell, self.proxy.clone());
        self.ready = Some(Ready { window, gpu, font, pty });
        self.fit();
    }

    // Hay salida del shell (o terminó): solo pedimos un redibujo. El parseo se hace en `pump`, dentro del
    // redibujo; así nunca nos re-avisamos en bucle (eso dejaba sin turno a los redibujos y a las teclas).
    fn user_event(&mut self, _: &ActiveEventLoop, _: ()) {
        self.redraw();
    }

    // Parpadeo: despertamos cada 530 ms solo si la ventana tiene foco.
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if !(self.cfg.cursor_blink && self.grid.focused) {
            return el.set_control_flow(ControlFlow::Wait);
        }
        if Instant::now() >= self.next_blink {
            self.grid.blink_on = !self.grid.blink_on;
            self.next_blink = Instant::now() + BLINK;
            if let Some(r) = &self.ready {
                r.window.request_redraw();
            }
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next_blink));
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let WindowEvent::KeyboardInput { event: k, .. } = &event
            && k.state.is_pressed()
        {
            dbg(format_args!("KeyboardInput {:?}", k.logical_key));
            if self.exited {
                return el.exit();
            }
            self.reset_blink();
        }
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Focused(f) => {
                self.grid.focused = f;
                self.reset_blink();
                if let Some(r) = &self.ready {
                    r.window.request_redraw();
                }
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::Resized(_) => {
                self.fit();
                if let Some(r) = &self.ready {
                    r.window.request_redraw();
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if self.atajo(&event) {
                    return;
                }
                if let (Some(bytes), Some(r)) = (input::key_bytes(&event, self.mods, self.grid.app_cursor), &mut self.ready) {
                    self.tecla = Some(Instant::now());
                    self.grid.snap();
                    r.pty.write(&bytes);
                    r.window.request_redraw();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => self.rueda(delta),
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse.pos = (position.x, position.y);
                if self.mouse.drag && let Some(p) = self.pos_abs() {
                    self.grid.set_sel(if p == self.mouse.anchor { None } else { Some((self.mouse.anchor, p)) });
                    self.redraw();
                }
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => self.clic(state.is_pressed()),
            WindowEvent::RedrawRequested => {
                self.pump();
                let Some(r) = &mut self.ready else { return };
                let size = r.window.inner_size();
                if size.width == 0 || size.height == 0 { return }
                r.gpu.resize(size.width, size.height);
                let t = Instant::now();
                r.font.draw(&mut r.gpu.buf, size.width as usize, &self.grid);
                let draw = t.elapsed();
                // filas de texto sucias -> filas de píxeles (cada fila de texto mide `ch` píxeles)
                let filas = self.grid.filas_sucias().map(|f| f.start * r.font.ch..f.end * r.font.ch).unwrap_or(0..0);
                let n = filas.len();
                let Some((acquire, gpu)) = r.gpu.present(filas) else { return };
                dbg(format_args!("redraw draw={draw:?} acquire={acquire:?} gpu={gpu:?}"));
                let timing = std::env::var_os("TERM_TIMING").is_some();
                if timing { eprintln!("draw {:?} | acquire {:?} | gpu {:?} | filas px {}", draw, acquire, gpu, n) };

                if let (Some(t0), true) = (self.tecla.take(), timing) {
                    eprintln!("latencia tecla {:?}", t0.elapsed());
                }
            }
            _ => {}
        }
    }
}

fn main() {
    let event_loop = EventLoop::<()>::with_user_event().build().unwrap();
    let mut app = App {
        proxy: event_loop.create_proxy(),
        cfg: config::load(),
        exited: false,
        next_blink: Instant::now() + BLINK,
        grid: Grid::new(80, 24),
        parser: vte::Parser::new(),
        mods: ModifiersState::empty(),
        ready: None,
        tecla:None,
        mouse: input::Mouse::default(),
    };
    event_loop.run_app(&mut app).unwrap();
}

// Teclado de la app (Cmd, scroll), rueda y selección con el mouse.
impl App {
    fn redraw(&self) {
        if let Some(r) = &self.ready {
            r.window.request_redraw();
        }
    }

    fn escribir(&mut self, b: &[u8]) {
        self.grid.snap();
        if let Some(r) = &mut self.ready {
            r.pty.write(b);
        }
        self.redraw();
    }

    // Posición del cursor del mouse como (línea absoluta, columna).
    fn pos_abs(&self) -> Option<(usize, usize)> {
        let r = self.ready.as_ref()?;
        let x = (self.mouse.pos.0.max(0.0) as usize / r.font.cw).min(self.grid.cols - 1);
        let y = (self.mouse.pos.1.max(0.0) as usize / r.font.ch).min(self.grid.rows - 1);
        Some((self.grid.abs_line(y), x))
    }

    // true = la tecla ya se atendió aquí (no va al shell).
    fn atajo(&mut self, ev: &KeyEvent) -> bool {
        if !ev.state.is_pressed() {
            return false;
        }
        if self.mods.super_key() {
            let Key::Character(c) = &ev.logical_key else { return false };
            match c.to_lowercase().as_str() {
                "c" => {
                    if let Some(t) = self.grid.selection_text() {
                        input::copiar(&t);
                    }
                }
                "v" => {
                    let b = input::paste_bytes(&input::pegado(), self.grid.bracketed_paste);
                    self.escribir(&b);
                }
                "k" => {
                    self.grid.clear_all();
                    self.escribir(b"\x0c");
                }
                _ => return false, // Cmd+Q etc: el menú por defecto
            }
            return true;
        }
        let page = self.grid.rows.saturating_sub(1).max(1) as isize;
        let dir = match (&ev.logical_key, self.mods.shift_key()) {
            (Key::Named(NamedKey::PageUp), true) => page,
            (Key::Named(NamedKey::PageDown), true) => -page,
            _ => return false,
        };
        if self.grid.is_alt() {
            return false;
        }
        self.grid.scroll_view(dir);
        self.redraw();
        true
    }

    fn rueda(&mut self, delta: MouseScrollDelta) {
        let Some(r) = &self.ready else { return };
        let lineas = match delta {
            MouseScrollDelta::LineDelta(_, y) => y.signum() as isize * y.abs().ceil() as isize,
            MouseScrollDelta::PixelDelta(p) => {
                self.mouse.acc += p.y;
                let n = (self.mouse.acc / r.font.ch as f64).trunc();
                self.mouse.acc -= n * r.font.ch as f64;
                n as isize
            }
        };
        if lineas == 0 {
            return;
        }
        if self.grid.is_alt() {
            // less/vim esperan flechas: 3 por línea
            let f = match (lineas > 0, self.grid.app_cursor) {
                (true, true) => "\x1bOA",
                (true, false) => "\x1b[A",
                (false, true) => "\x1bOB",
                (false, false) => "\x1b[B",
            };
            self.escribir(&f.repeat(3 * lineas.unsigned_abs()).into_bytes());
        } else if self.grid.scroll_view(lineas) {
            self.redraw();
        }
    }

    fn clic(&mut self, pressed: bool) {
        if !pressed {
            self.mouse.drag = false;
            return;
        }
        let Some(p) = self.pos_abs() else { return };
        let ahora = Instant::now();
        let seguido = self.mouse.last_click.is_some_and(|t| ahora.duration_since(t) < Duration::from_millis(400));
        self.mouse.clicks = if seguido { self.mouse.clicks % 3 + 1 } else { 1 };
        self.mouse.last_click = Some(ahora);
        self.mouse.anchor = p;
        self.mouse.drag = self.mouse.clicks == 1;
        self.grid.set_sel(match self.mouse.clicks {
            1 => None,
            2 => Some(self.grid.word_range(p)),
            _ => Some(((p.0, 0), (p.0, usize::MAX))),
        });
        self.redraw();
    }
}
