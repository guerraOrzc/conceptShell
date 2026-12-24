mod ai;
mod aipanel;
mod config;
mod gpu;
mod grid;
mod input;
mod palette;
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
    size: f32,  // tamaño de fuente actual en pt lógicos (Cmd +/-/0 lo cambian)
    scale: f64, // factor de escala de la pantalla actual
    palette: palette::Palette,
    ai: ai::Ai,
    ai_panel: aipanel::Panel,
    ai_tick: Instant, // próximo redibujo para animar "Thinking…"
}

// Columnas y filas que caben en `w`x`h` píxeles dejando `pad` de margen por cada lado.
fn celdas(w: usize, h: usize, pad: usize, cw: usize, ch: usize) -> (usize, usize) {
    ((w.saturating_sub(2 * pad) / cw).max(1), (h.saturating_sub(2 * pad) / ch).max(1))
}

// Píxel -> (columna, fila), restando el margen y sin salirse de la grilla.
fn pixel_a_celda(pos: (f64, f64), pad: usize, cw: usize, ch: usize, cols: usize, rows: usize) -> (usize, usize) {
    let f = |v: f64, d: usize, n: usize| ((v - pad as f64).max(0.0) as usize / d).min(n - 1);
    (f(pos.0, cw, cols), f(pos.1, ch, rows))
}

impl App {
    // Recalcula columnas/filas según el tamaño de la ventana y avisa al shell.
    fn fit(&mut self) {
        let Some(r) = &self.ready else { return };
        let size = r.window.inner_size();
        let (cols, rows) = celdas(size.width as usize, size.height as usize, r.font.pad, r.font.cw, r.font.ch);
        self.grid.resize(cols, rows);
        r.pty.resize(cols as u16, rows as u16);
    }

    // Reconstruye la fuente con `self.size` y la escala dada; reajusta la grilla y redibuja todo.
    fn aplicar_fuente(&mut self, scale: f64) {
        self.scale = scale;
        let Some(r) = &mut self.ready else { return };
        r.font.set_px(self.size * scale as f32);
        r.font.pad = (self.cfg.padding as f64 * scale).round() as usize;
        r.gpu.invalidar();
        self.fit();
        self.redraw();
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
            self.titulo();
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

    // Si el shell cambió el título (o el directorio), lo ponemos en la ventana: título, si no carpeta actual, si no "terminal".
    fn titulo(&mut self) {
        if !std::mem::take(&mut self.grid.title_changed) {
            return;
        }
        let g = &self.grid;
        let t = g.title.as_deref().filter(|t| !t.is_empty())
            .or_else(|| g.cwd.as_deref().and_then(|c| c.trim_end_matches('/').rsplit('/').next()).filter(|t| !t.is_empty()))
            .unwrap_or("terminal");
        if let Some(r) = &self.ready {
            r.window.set_title(t);
        }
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
        self.scale = window.scale_factor();
        let mut font = render::Font::new(&self.cfg.font_path, self.cfg.font_index, self.size * self.scale as f32);
        font.pad = (self.cfg.padding as f64 * self.scale).round() as usize;
        font.bg = self.cfg.background.unwrap_or(grid::BG);
        let sz = window.inner_size();
        let (c, f) = celdas(sz.width as usize, sz.height as usize, font.pad, font.cw, font.ch);
        let pty = pty::Pty::spawn(c as u16, f as u16, &self.cfg.shell, self.proxy.clone());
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
        let mut next = None;
        if self.cfg.cursor_blink && self.grid.focused {
            if Instant::now() >= self.next_blink {
                self.grid.blink_on = !self.grid.blink_on;
                self.next_blink = Instant::now() + BLINK;
                self.redraw();
            }
            next = Some(self.next_blink);
        }
        // panel de IA esperando respuesta: un redibujo cada 300 ms para los puntos (con temporizador, no en bucle)
        if self.ai_panel.open && self.ai_panel.ocupado() {
            if Instant::now() >= self.ai_tick {
                self.ai_tick = Instant::now() + Duration::from_millis(300);
                self.redraw();
            }
            next = Some(next.map_or(self.ai_tick, |n| n.min(self.ai_tick)));
        }
        el.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if self.paleta_evento(el, &event) {
            return; // Cmd+P, o la paleta abierta se queda con teclas y mouse
        }
        if self.ia_evento(&event) {
            return; // Cmd+I / Cmd+Shift+E, o el panel de IA abierto se queda con teclas y mouse
        }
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
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => self.aplicar_fuente(scale_factor),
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
                // Cmd+flechas/borrar son atajos del prompt (Ctrl+A/E/U/K); en vim/less no van
                if self.mods.super_key() && self.grid.is_alt() {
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
                if self.palette.open {
                    r.font.draw_palette(&mut r.gpu.buf, size.width as usize, size.height as usize, &self.palette);
                    r.gpu.invalidar(); // el recuadro tapa filas que la grilla considera limpias
                }
                if self.ai_panel.open {
                    self.ai_panel.snap = self.ai.snapshot(); // se relee en cada frame mientras está abierto
                    r.font.draw_ai(&mut r.gpu.buf, size.width as usize, size.height as usize, &mut self.ai_panel);
                    r.gpu.invalidar();
                }
                let draw = t.elapsed();
                // filas de texto sucias -> filas de píxeles (cada fila de texto mide `ch` píxeles)
                let (ch, pad) = (r.font.ch, r.font.pad);
                let filas = self.grid.filas_sucias().map(|f| pad + f.start * ch..pad + f.end * ch).unwrap_or(0..0);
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
    let cfg = config::load();
    let mut grid = Grid::new(80, 24);
    grid.set_default_colors(cfg.foreground.unwrap_or(grid::FG), cfg.background.unwrap_or(grid::BG));
    let mut app = App {
        proxy: event_loop.create_proxy(),
        ai: ai::Ai::new(&cfg, event_loop.create_proxy()),
        ai_panel: Default::default(),
        ai_tick: Instant::now(),
        size: cfg.font_size,
        scale: 1.0,
        cfg,
        exited: false,
        next_blink: Instant::now() + BLINK,
        grid,
        parser: vte::Parser::new(),
        mods: ModifiersState::empty(),
        ready: None,
        tecla:None,
        mouse: input::Mouse::default(),
        palette: Default::default(),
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
        let (x, y) = pixel_a_celda(self.mouse.pos, r.font.pad, r.font.cw, r.font.ch, self.grid.cols, self.grid.rows);
        Some((self.grid.abs_line(y), x))
    }

    // true = la tecla ya se atendió aquí (no va al shell).
    fn atajo(&mut self, ev: &KeyEvent) -> bool {
        if !ev.state.is_pressed() {
            return false;
        }
        if self.mods.super_key() {
            // Cmd+↑/↓: al prompt anterior/siguiente
            if let Key::Named(k @ (NamedKey::ArrowUp | NamedKey::ArrowDown)) = ev.logical_key {
                if !self.grid.is_alt() && self.grid.goto_prompt(k == NamedKey::ArrowUp) {
                    self.redraw();
                }
                return !self.grid.is_alt();
            }
            let Key::Character(c) = &ev.logical_key else { return false };
            match c.to_lowercase().as_str() {
                "c" if self.mods.shift_key() => {
                    if let Some(t) = self.grid.last_output() {
                        input::copiar(&t);
                    }
                }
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
                "=" | "+" | "-" | "0" => {
                    let c = c.as_str();
                    self.size = match c {
                        "-" => self.size - 1.0,
                        "0" => self.cfg.font_size,
                        _ => self.size + 1.0,
                    }
                    .clamp(8.0, 48.0);
                    self.aplicar_fuente(self.scale);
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
            // clic simple sin arrastre en la línea de comandos: mueve el cursor de zsh ahí
            // shortcut: Shift+clic / Shift+←→ (seleccionar dentro de la línea) no existen todavía
            let simple = self.mouse.drag && self.mouse.clicks == 1 && !self.mods.shift_key() && !self.mods.super_key();
            self.mouse.drag = false;
            if simple && self.pos_abs() == Some(self.mouse.anchor) && !self.exited && let Some(b) = self.grid.clic_en_linea(self.mouse.anchor) {
                self.escribir(&b);
            }
            return;
        }
        let Some(p) = self.pos_abs() else { return };
        // clic en la barra del bloque (margen izquierdo) o Cmd+clic dentro de él: selecciona su salida
        let en_barra = self.ready.as_ref().is_some_and(|r| self.mouse.pos.0 < r.font.pad as f64);
        if (en_barra || self.mods.super_key()) && !self.grid.is_alt() && let Some(sel) = self.grid.block_output_at(p.0) {
            self.mouse.drag = false;
            self.grid.set_sel(Some(sel));
            self.redraw();
            return;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_con_margen() {
        // margen 10, celda 8x16: el píxel (10,10) es la celda (0,0); (18,26) la (1,1)
        assert_eq!(pixel_a_celda((10.0, 10.0), 10, 8, 16, 80, 24), (0, 0));
        assert_eq!(pixel_a_celda((18.0, 26.0), 10, 8, 16, 80, 24), (1, 1));
        assert_eq!(pixel_a_celda((3.0, 2.0), 10, 8, 16, 80, 24), (0, 0)); // dentro del margen
        assert_eq!(pixel_a_celda((9999.0, 9999.0), 10, 8, 16, 80, 24), (79, 23)); // fuera: se recorta
    }

    #[test]
    fn celdas_restan_margen() {
        assert_eq!(celdas(820, 532, 10, 8, 16), (100, 32));
        assert_eq!(celdas(5, 5, 10, 8, 16), (1, 1));
    }
}
