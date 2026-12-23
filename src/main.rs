mod gpu;
mod grid;
mod input;
mod pty;
mod render;

use grid::Grid;
use std::sync::Arc;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::ModifiersState;
use winit::window::{Window, WindowId};
use std::time::Instant;


struct Ready {
    window: Arc<Window>,
    gpu: gpu::Gpu,
    font: render::Font,
    pty: pty::Pty,
}

struct App {
    proxy: winit::event_loop::EventLoopProxy<Vec<u8>>,
    grid: Grid,
    parser: vte::Parser,
    mods: ModifiersState,
    ready: Option<Ready>, // se crea en `resumed`, cuando ya se puede abrir la ventana
    tecla:Option<Instant>,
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
}

impl ApplicationHandler<Vec<u8>> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        let attrs = Window::default_attributes().with_title("terminal").with_inner_size(LogicalSize::new(800, 500));
        let window = Arc::new(el.create_window(attrs).unwrap());
        let gpu = gpu::Gpu::new(window.clone());
        let font = render::Font::new(16.0 * window.scale_factor() as f32);
        let sz = window.inner_size();
        let (c, f) = ((sz.width as usize / font.cw).max(1) as u16, (sz.height as usize / font.ch).max(1) as u16);
        let pty = pty::Pty::spawn(c, f, self.proxy.clone());
        self.ready = Some(Ready { window, gpu, font, pty });
        self.fit();
    }

    // Llegaron bytes del shell: los parseamos y pedimos redibujar.
    fn user_event(&mut self, el: &ActiveEventLoop, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return el.exit();
        }
        self.parser.advance(&mut self.grid, &bytes);
        // respuestas a DA/DSR/CPR: van de vuelta al shell
        if !self.grid.replies.is_empty() {
            if let Some(r) = &mut self.ready {
                r.pty.write(&self.grid.replies);
            }
            self.grid.replies.clear();
        }
        if let Some(r) = &self.ready {
            r.window.request_redraw();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::Resized(_) => {
                self.fit();
                if let Some(r) = &self.ready {
                    r.window.request_redraw();
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let (Some(bytes), Some(r)) = (input::key_bytes(&event, self.mods, self.grid.app_cursor), &mut self.ready) {
                    self.tecla = Some(Instant::now());
                    r.pty.write(&bytes);
                }
            }
            WindowEvent::RedrawRequested => {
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
    let event_loop = EventLoop::<Vec<u8>>::with_user_event().build().unwrap();
    let mut app = App {
        proxy: event_loop.create_proxy(),
        grid: Grid::new(80, 24),
        parser: vte::Parser::new(),
        mods: ModifiersState::empty(),
        ready: None,
        tecla:None,
    };
    event_loop.run_app(&mut app).unwrap();
}
