mod ai;
mod aipanel;
mod config;
mod emoji;
mod gpu;
mod grid;
mod input;
mod layout;
mod palette;
mod pty;
mod render;
mod session;
mod tabbar;

use layout::{Dir, PaneId, Rect, Side, Tab};
use session::Session;
use std::collections::HashMap;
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
}

struct App {
    proxy: winit::event_loop::EventLoopProxy<()>,
    cfg: config::Config,
    next_blink: Instant,
    tabs: Vec<Tab>,                       // cada pestaña es un árbol de paneles (layout.rs)
    active: usize,                        // pestaña visible
    sessions: HashMap<PaneId, Session>,   // un terminal por panel, de todas las pestañas
    tab_bar_height: usize,                // franja reservada arriba para la barra de pestañas (px; 0 = sin barra)
    win_focus: bool,                      // la ventana tiene el foco
    drag_pane: Option<PaneId>,            // panel donde empezó un arrastre de selección
    drag_div: Option<layout::Divisor>,    // divisor que se está arrastrando
    hot_div: Option<layout::Divisor>,     // divisor resaltado (bajo el mouse o arrastrándose)
    zoom: Option<PaneId>,                 // panel ampliado a toda el área (Cmd+Shift+Enter)
    barra_clic: Option<Instant>,          // último clic en hueco de la barra (doble clic = pestaña nueva)
    salir: bool,                          // se cerró el último panel: about_to_wait cierra la app
    titulo_win: String,                   // último título puesto en la ventana
    mods: ModifiersState,
    ready: Option<Ready>, // se crea en `resumed`, cuando ya se puede abrir la ventana
    tecla:Option<Instant>,
    mouse_pos: (f64, f64),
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
    // Foco actual: panel de la pestaña activa que recibe el teclado.
    fn foco(&self) -> PaneId {
        self.tabs[self.active].focus
    }

    // Sesión del panel con foco. Solo se llama con la ventana ya creada (siempre hay una pestaña).
    pub fn sess(&self) -> &Session {
        &self.sessions[&self.foco()]
    }

    pub fn sess_mut(&mut self) -> &mut Session {
        let f = self.foco();
        self.sessions.get_mut(&f).expect("el panel con foco siempre tiene sesión")
    }

    pub fn grid(&self) -> &grid::Grid {
        &self.sess().grid
    }

    // Zona de la ventana para los paneles: todo menos la franja de la barra de pestañas.
    fn area(&self) -> Option<Rect> {
        let s = self.ready.as_ref()?.window.inner_size();
        let top = self.tab_bar_height.min(s.height as usize);
        Some(Rect { x: 0, y: top, w: s.width as usize, h: s.height as usize - top })
    }

    // Rectángulos de los paneles de la pestaña activa.
    fn paneles(&self) -> Vec<(PaneId, Rect)> {
        self.area().map(|a| layout::visibles(&self.tabs[self.active], a, self.zoom)).unwrap_or_default()
    }

    // Recalcula columnas/filas de TODOS los paneles (de todas las pestañas) según su rectángulo y avisa a sus shells.
    // Se llama al cambiar el tamaño de la ventana, la fuente, la escala o la disposición.
    fn relayout(&mut self) {
        // la barra de pestañas solo existe con 2 o más
        if let Some(r) = &self.ready {
            self.tab_bar_height = if self.tabs.len() > 1 { r.font.ch * 3 / 2 } else { 0 };
        }
        let Some(area) = self.area() else { return };
        let Some(r) = &mut self.ready else { return };
        for tab in &self.tabs {
            for (id, rect) in layout::visibles(tab, area, self.zoom) {
                if let Some(s) = self.sessions.get_mut(&id) {
                    let (cols, rows) = celdas(rect.w, rect.h, r.font.pad, r.font.cw, r.font.ch);
                    s.resize(cols, rows);
                }
            }
        }
        r.gpu.invalidar(); // los paneles cambiaron de sitio: se sube el frame entero
    }

    // Reconstruye la fuente con `self.size` y la escala dada; reajusta las grillas y redibuja todo.
    fn aplicar_fuente(&mut self, scale: f64) {
        self.scale = scale;
        let Some(r) = &mut self.ready else { return };
        r.font.set_px(self.size * scale as f32);
        r.font.pad = (self.cfg.padding as f64 * scale).round() as usize;
        self.relayout();
        self.redraw();
    }

    // Crea la sesión de un panel que ocupará `rect`.
    fn crear_sesion(&self, rect: Rect, cwd: Option<std::path::PathBuf>) -> Option<Session> {
        let f = &self.ready.as_ref()?.font;
        let (c, r) = celdas(rect.w, rect.h, f.pad, f.cw, f.ch);
        let colors = (self.cfg.foreground.unwrap_or(grid::FG), self.cfg.background.unwrap_or(grid::BG));
        let mut s = Session::new(c, r, &self.cfg.shell, colors, cwd, self.proxy.clone());
        s.grid.pal = self.cfg.palette;
        Some(s)
    }

    // El foco cambió (o el panel activo): cursor sólido, título de la ventana y redibujo.
    fn foco_cambio(&mut self) {
        if self.zoom.is_some_and(|z| z != self.foco()) {
            self.zoom = None; // cambiar de panel o pestaña deshace el zoom
            self.relayout();
        }
        self.reset_blink();
        self.actualizar_titulo();
        self.redraw();
    }

    // Hook: pestaña nueva con un solo panel (y un shell nuevo), y pasa a ser la activa.
    #[allow(dead_code)]
    pub fn new_tab(&mut self) {
        let Some(area) = self.area() else { return };
        let tab = Tab::new();
        let cwd = self.sessions.get(&self.tabs.get(self.active).map_or(0, |t| t.focus)).and_then(|s| s.cwd());
        let Some(s) = self.crear_sesion(area, cwd) else { return };
        self.sessions.insert(tab.focus, s);
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.drag_pane = None;
        self.relayout();
        self.foco_cambio();
    }

    // Hook: cierra un panel (mata su shell si seguía vivo). Si era el último de la pestaña, cierra la pestaña;
    // si era el último de todas, `salir` queda en true y la app se cierra.
    pub fn close_pane(&mut self, id: PaneId) {
        let Some(t) = self.tabs.iter().position(|t| t.contiene(id)) else { return };
        self.zoom = None;
        self.drag_div = None;
        if layout::close(&mut self.tabs[t], id).is_none() {
            self.tabs.remove(t);
            if t < self.active || self.active >= self.tabs.len() {
                self.active = self.active.saturating_sub(1);
            }
        }
        self.sessions.remove(&id);
        if self.drag_pane == Some(id) {
            self.drag_pane = None;
        }
        if self.tabs.is_empty() {
            self.salir = true;
            return;
        }
        self.relayout();
        self.foco_cambio();
    }

    // Hook: parte el panel con foco en dos (el nuevo va a la derecha o abajo) y le da el foco.
    pub fn split_focused(&mut self, dir: Dir) {
        let Some(area) = self.area() else { return };
        if self.zoom.take().is_some() {
            self.relayout(); // los rectángulos de abajo se calculan con la disposición normal
        }
        let foco = self.foco();
        let Some(id) = layout::split(&mut self.tabs[self.active], foco, dir) else { return };
        // el shell nace ya con el tamaño que le toca (así no recibe un resize al arrancar)
        let rect = layout::rects(&self.tabs[self.active].root, area).into_iter().find(|p| p.0 == id).map_or(area, |p| p.1);
        let cwd = self.sessions.get(&foco).and_then(|s| s.cwd());
        let Some(s) = self.crear_sesion(rect, cwd) else { return };
        self.sessions.insert(id, s);
        self.relayout();
        self.foco_cambio();
    }

    // Hook: mueve el foco al panel vecino en esa dirección (si hay).
    pub fn focus_dir(&mut self, side: Side) {
        let Some(area) = self.area() else { return };
        let tab = &mut self.tabs[self.active];
        if let Some(n) = layout::neighbor(tab, tab.focus, side, area) {
            tab.focus = n;
            self.foco_cambio();
        }
    }

    // Foco al siguiente panel de la pestaña (en orden de árbol, da la vuelta).
    pub fn focus_next(&mut self) {
        let tab = &mut self.tabs[self.active];
        let ps = tab.panes();
        let i = ps.iter().position(|&p| p == tab.focus).unwrap_or(0);
        tab.focus = ps[(i + 1) % ps.len()];
        self.foco_cambio();
    }

    // Zoom: el panel con foco ocupa toda el área; otra vez lo deshace. Con un solo panel no hace nada.
    pub fn toggle_zoom(&mut self) {
        self.zoom = match self.zoom {
            Some(_) => None,
            None if self.tabs[self.active].panes().len() > 1 => Some(self.foco()),
            None => return,
        };
        self.drag_div = None;
        self.hot_div = None;
        self.relayout();
        self.redraw();
    }

    // Divisor bajo el píxel (ninguno con zoom, porque no se ven).
    fn divisor_en(&self, x: f64, y: f64) -> Option<layout::Divisor> {
        if self.zoom.is_some() {
            return None;
        }
        layout::divider_at(&self.tabs[self.active], self.area()?, x, y)
    }

    // Divisores a dibujar en la pestaña activa.
    fn divisores(&self) -> Vec<(layout::Divisor, Dir, Rect)> {
        match (self.zoom, self.area()) {
            (None, Some(a)) => layout::divisores(&self.tabs[self.active].root, a),
            _ => Vec::new(),
        }
    }

    // El mouse se movió: arrastra el divisor agarrado o resalta (y cambia el cursor) el que esté debajo.
    fn mouse_divisor(&mut self) {
        let (x, y) = self.mouse_pos;
        if let Some(d) = self.drag_div.clone() {
            let (Some(area), Some(r)) = (self.area(), &self.ready) else { return };
            let min = (2 * r.font.cw + 2 * r.font.pad, r.font.ch + 2 * r.font.pad);
            let tab = &mut self.tabs[self.active];
            if let Some(ratio) = layout::ratio_en(tab, area, &d, x, y) {
                layout::set_ratio(tab, area, &d, ratio, min);
                self.relayout();
                self.redraw();
            }
            return;
        }
        let hot = self.divisor_en(x, y);
        if hot != self.hot_div {
            self.hot_div = hot;
            self.poner_cursor();
            self.redraw();
        }
    }

    fn poner_cursor(&self) {
        use winit::window::CursorIcon;
        let (Some(r), Some(area)) = (&self.ready, self.area()) else { return };
        let icono = self.hot_div.as_ref().and_then(|d| layout::divisores(&self.tabs[self.active].root, area).into_iter().find(|v| &v.0 == d)).map_or(CursorIcon::Default, |v| match v.1 {
            Dir::Horizontal => CursorIcon::ColResize,
            Dir::Vertical => CursorIcon::RowResize,
        });
        r.window.set_cursor(icono);
    }

    // Hook: muestra la pestaña `i` (si existe).
    #[allow(dead_code)]
    pub fn select_tab(&mut self, i: usize) {
        if i >= self.tabs.len() || i == self.active {
            return;
        }
        self.active = i;
        self.drag_pane = None;
        // los divisores son de la pestaña anterior: no dejar uno resaltado/arrastrándose
        self.drag_div = None;
        self.hot_div = None;
        if let Some(r) = &mut self.ready {
            r.gpu.invalidar();
        }
        self.foco_cambio();
    }

    // Da el foco a un panel de la pestaña activa (clic del mouse).
    fn enfocar(&mut self, id: PaneId) {
        if self.foco() != id {
            self.tabs[self.active].focus = id;
            self.foco_cambio();
        }
    }

    // Parsea salida de los shells durante ~8 ms como máximo, repartido por turnos entre todas las sesiones
    // (un trozo de 16 KB a cada una por vuelta). Si queda más, pide otro redibujo (a ritmo de vsync,
    // con las teclas atendidas entre frame y frame).
    fn pump(&mut self) {
        let t_ev = Instant::now();
        let mut total = 0;
        let mut pendientes: Vec<PaneId> = self.sessions.keys().copied().collect();
        while !pendientes.is_empty() {
            let mut siguen = Vec::new();
            for id in pendientes {
                let Some(s) = self.sessions.get_mut(&id) else { continue };
                let (n, queda) = s.pump();
                total += n;
                if n > 0 && id == self.foco() {
                    self.reset_blink();
                }
                if queda {
                    siguen.push(id);
                }
            }
            pendientes = siguen;
            if !pendientes.is_empty() && t_ev.elapsed() >= BUDGET {
                self.redraw(); // seguimos en el próximo frame
                break;
            }
        }
        self.actualizar_titulo();
        dbg(format_args!("pump bytes={total} dur={:?}", t_ev.elapsed()));
    }

    // Título de la ventana = título del panel con foco.
    fn actualizar_titulo(&mut self) {
        if self.tabs.is_empty() {
            return;
        }
        let t = self.sess().titulo();
        if t != self.titulo_win {
            if let Some(r) = &self.ready {
                r.window.set_title(&t);
            }
            self.titulo_win = t;
        }
    }

    // Cursor visible y el parpadeo vuelve a empezar (al teclear o llegar salida).
    fn reset_blink(&mut self) {
        if !self.tabs.is_empty() {
            self.sess_mut().grid.blink_on = true;
        }
        self.next_blink = Instant::now() + BLINK;
    }
}

impl ApplicationHandler<()> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        let attrs = Window::default_attributes().with_title("conceptShell").with_inner_size(LogicalSize::new(800, 500));
        let window = Arc::new(el.create_window(attrs).unwrap());
        let gpu = gpu::Gpu::new(window.clone());
        self.scale = window.scale_factor();
        let mut font = render::Font::new(&self.cfg.font_path, self.cfg.font_index, self.size * self.scale as f32);
        font.pad = (self.cfg.padding as f64 * self.scale).round() as usize;
        font.bg = self.cfg.background.unwrap_or(grid::BG);
        self.ready = Some(Ready { window, gpu, font });
        if self.tabs.is_empty() {
            self.new_tab();
        }
    }

    // Hay salida de algún shell (o terminó): solo pedimos un redibujo. El parseo se hace en `pump`, dentro del
    // redibujo; así nunca nos re-avisamos en bucle (eso dejaba sin turno a los redibujos y a las teclas).
    fn user_event(&mut self, _: &ActiveEventLoop, _: ()) {
        self.redraw();
    }

    // Parpadeo: despertamos cada 530 ms solo si la ventana tiene foco.
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.salir {
            return el.exit();
        }
        let mut next = None;
        if self.cfg.cursor_blink && self.win_focus && !self.tabs.is_empty() {
            if Instant::now() >= self.next_blink {
                let g = &mut self.sess_mut().grid;
                g.blink_on = !g.blink_on;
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
        if self.tabs.is_empty() {
            return;
        }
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
            if self.sess().exited {
                // el shell de este panel ya terminó: la tecla cierra el panel (y la app si era el último)
                self.close_pane(self.foco());
                if self.salir {
                    el.exit();
                }
                return;
            }
            self.reset_blink();
        }
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Focused(f) => {
                self.win_focus = f;
                self.reset_blink();
                self.redraw();
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => self.aplicar_fuente(scale_factor),
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::Resized(_) => {
                self.relayout();
                self.redraw();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if self.atajo(&event) {
                    return;
                }
                // Cmd+flechas/borrar son atajos del prompt (Ctrl+A/E/U/K); en vim/less no van
                if self.mods.super_key() && self.grid().is_alt() {
                    return;
                }
                if let Some(bytes) = input::key_bytes(&event, self.mods, self.grid().app_cursor) {
                    self.tecla = Some(Instant::now());
                    self.escribir(&bytes);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => self.rueda(delta),
            WindowEvent::CursorMoved { position, .. } => {
                let antes = self.mouse_pos.1;
                self.mouse_pos = (position.x, position.y);
                self.mouse_divisor();
                let bar = self.tab_bar_height as f64;
                if bar > 0.0 && (antes < bar || position.y < bar) {
                    self.redraw(); // resalta la pestaña bajo el mouse
                }
                if let Some(id) = self.drag_pane
                    && let Some(p) = self.pos_abs(id)
                {
                    let s = self.sessions.get_mut(&id).unwrap();
                    s.grid.set_sel(if p == s.mouse.anchor { None } else { Some((s.mouse.anchor, p)) });
                    self.redraw();
                }
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => self.clic(state.is_pressed()),
            WindowEvent::MouseInput { state, button: MouseButton::Middle, .. } if state.is_pressed() => self.clic_barra(true),
            WindowEvent::RedrawRequested => {
                self.pump();
                let paneles = self.paneles();
                let divs = self.divisores();
                let Some(r) = &mut self.ready else { return };
                let size = r.window.inner_size();
                if size.width == 0 || size.height == 0 { return }
                r.gpu.resize(size.width, size.height);
                let t = Instant::now();
                let (win_focus, foco, dim) = (self.win_focus, self.tabs[self.active].focus, self.cfg.dim_inactive);
                // varios paneles (o barra): los huecos entre ellos se pintan con el fondo
                if paneles.len() > 1 || self.tab_bar_height > 0 {
                    r.gpu.buf.fill(r.font.bg);
                }
                for &(id, rect) in &paneles {
                    let Some(s) = self.sessions.get_mut(&id) else { continue };
                    s.grid.focused = win_focus && id == foco; // sin foco: cursor hueco
                    // varios paneles y ventana activa: el texto de los que no tienen foco se apaga (se redibuja todo cada frame, no hay filas sucias que marcar)
                    s.grid.dim = if paneles.len() > 1 && win_focus && id != foco { (dim * 100.0).round() as u32 } else { 0 };
                    r.font.draw(&mut r.gpu.buf, size.width as usize, rect, &s.grid);
                }
                if self.tab_bar_height > 0 {
                    let titulos: Vec<String> = self.tabs.iter().map(|t| self.sessions.get(&t.focus).map_or("conceptShell".into(), |s| s.titulo())).collect();
                    let hover = (self.mouse_pos.1 < self.tab_bar_height as f64)
                        .then(|| match tabbar::hit(self.mouse_pos.0, size.width as usize, titulos.len(), r.font.cw) {
                            tabbar::Hit::Tab(i) | tabbar::Hit::Cerrar(i) => Some(i),
                            tabbar::Hit::Vacio => None,
                        })
                        .flatten();
                    r.font.draw_tabbar(&mut r.gpu.buf, size.width as usize, self.tab_bar_height, &titulos, self.active, hover);
                }
                if !divs.is_empty() {
                    r.font.draw_dividers(&mut r.gpu.buf, size.width as usize, &divs, self.hot_div.as_deref());
                }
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
                // Subida a la GPU: con un solo panel, solo las filas de texto sucias (cada fila mide `ch` píxeles).
                // Con varios paneles las filas no abarcan todo el ancho: se sube el frame entero.
                let (ch, pad) = (r.font.ch, r.font.pad);
                let mut filas = 0..0;
                for &(id, rect) in &paneles {
                    let Some(s) = self.sessions.get_mut(&id) else { continue };
                    let sucias = s.grid.filas_sucias(); // hay que llamarla en todos para que cada grilla anote lo dibujado
                    if paneles.len() == 1 {
                        filas = sucias.map(|f| rect.y + pad + f.start * ch..rect.y + pad + f.end * ch).unwrap_or(0..0);
                    }
                }
                if paneles.len() > 1 {
                    r.gpu.invalidar();
                } else if self.tab_bar_height > 0 {
                    filas = 0..filas.end.max(self.tab_bar_height); // la barra de pestañas vive en esa franja
                }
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
    let mut app = App {
        proxy: event_loop.create_proxy(),
        ai: ai::Ai::new(&cfg, event_loop.create_proxy()),
        ai_panel: Default::default(),
        ai_tick: Instant::now(),
        size: cfg.font_size,
        scale: 1.0,
        cfg,
        next_blink: Instant::now() + BLINK,
        tabs: Vec::new(),
        active: 0,
        sessions: HashMap::new(),
        tab_bar_height: 0,
        win_focus: true,
        drag_pane: None,
        drag_div: None,
        hot_div: None,
        zoom: None,
        salir: false,
        barra_clic: None,
        titulo_win: "conceptShell".into(),
        mods: ModifiersState::empty(),
        ready: None,
        tecla:None,
        mouse_pos: (0.0, 0.0),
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

    // Escribe en el shell del panel con foco (con la vista en vivo).
    fn escribir(&mut self, b: &[u8]) {
        let id = self.foco();
        self.escribir_en(id, b);
    }

    fn escribir_en(&mut self, id: PaneId, b: &[u8]) {
        if let Some(s) = self.sessions.get_mut(&id) {
            s.grid.snap();
            s.write(b);
        }
        self.redraw();
    }

    // Panel de la pestaña activa bajo el puntero (y su rectángulo).
    fn panel_bajo_mouse(&self) -> Option<(PaneId, Rect)> {
        let (x, y) = self.mouse_pos;
        self.paneles().into_iter().find(|(_, r)| r.contiene(x, y))
    }

    // Posición del puntero como (línea absoluta, columna) dentro del panel `id`.
    fn pos_abs(&self, id: PaneId) -> Option<(usize, usize)> {
        let r = self.ready.as_ref()?;
        let rect = self.paneles().into_iter().find(|p| p.0 == id)?.1;
        let g = &self.sessions.get(&id)?.grid;
        let pos = (self.mouse_pos.0 - rect.x as f64, self.mouse_pos.1 - rect.y as f64);
        let (x, y) = pixel_a_celda(pos, r.font.pad, r.font.cw, r.font.ch, g.cols, g.rows);
        Some((g.abs_line(y), x))
    }

    // true = la tecla ya se atendió aquí (no va al shell).
    fn atajo(&mut self, ev: &KeyEvent) -> bool {
        if !ev.state.is_pressed() {
            return false;
        }
        dbg(format_args!("atajo {:?} mods={:?} foco={}", ev.logical_key, self.mods, self.foco()));
        if self.mods.super_key() {
            // Cmd+Option+flechas: foco al panel vecino
            if self.mods.alt_key() && let Key::Named(k) = ev.logical_key {
                let side = match k {
                    NamedKey::ArrowLeft => Side::Left,
                    NamedKey::ArrowRight => Side::Right,
                    NamedKey::ArrowUp => Side::Up,
                    NamedKey::ArrowDown => Side::Down,
                    _ => return false,
                };
                self.focus_dir(side);
                return true;
            }
            if self.mods.shift_key() && ev.logical_key == Key::Named(NamedKey::Enter) {
                self.toggle_zoom();
                return true;
            }
            // Cmd+↑/↓: al prompt anterior/siguiente
            if let Key::Named(k @ (NamedKey::ArrowUp | NamedKey::ArrowDown)) = ev.logical_key {
                let alt = self.grid().is_alt();
                if !alt && self.sess_mut().grid.goto_prompt(k == NamedKey::ArrowUp) {
                    self.redraw();
                }
                return !alt;
            }
            // pestañas: Cmd+Shift+] / [ (con shift llegan como } y {)
            if let Key::Character(c) = &ev.logical_key
                && matches!(c.as_str(), "]" | "[" | "}" | "{")
                && self.mods.shift_key()
            {
                self.tab_rel(if matches!(c.as_str(), "]" | "}") { 1 } else { -1 });
                return true;
            }
            let Key::Character(c) = &ev.logical_key else { return false };
            match c.to_lowercase().as_str() {
                "t" => self.new_tab(),
                "w" => self.close_pane(self.foco()),
                d @ ("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") => {
                    let n: usize = d.parse().unwrap();
                    self.select_tab(if n == 9 { self.tabs.len() - 1 } else { n - 1 });
                }
                "c" if self.mods.shift_key() => {
                    if let Some(t) = self.grid().last_output() {
                        input::copiar(&t);
                    }
                }
                "c" => {
                    if let Some(t) = self.grid().selection_text() {
                        input::copiar(&t);
                    }
                }
                "v" => {
                    let b = input::paste_bytes(&input::pegado(), self.grid().bracketed_paste);
                    self.escribir(&b);
                }
                "d" => self.split_focused(if self.mods.shift_key() { Dir::Vertical } else { Dir::Horizontal }),
                "k" => {
                    self.sess_mut().grid.clear_all();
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
        // Ctrl+Tab / Ctrl+Shift+Tab
        if self.mods.control_key() && matches!(ev.logical_key, Key::Named(NamedKey::Tab)) {
            self.tab_rel(if self.mods.shift_key() { -1 } else { 1 });
            return true;
        }
        let page = self.grid().rows.saturating_sub(1).max(1) as isize;
        let dir = match (&ev.logical_key, self.mods.shift_key()) {
            (Key::Named(NamedKey::PageUp), true) => page,
            (Key::Named(NamedKey::PageDown), true) => -page,
            _ => return false,
        };
        if self.grid().is_alt() {
            return false;
        }
        self.sess_mut().grid.scroll_view(dir);
        self.redraw();
        true
    }

    // Clic en la barra de pestañas: izquierdo selecciona / cierra con la ×; central cierra; doble clic en el hueco abre una.
    fn clic_barra(&mut self, medio: bool) {
        let Some(r) = &self.ready else { return };
        let w = r.window.inner_size().width as usize;
        match tabbar::hit(self.mouse_pos.0, w, self.tabs.len(), r.font.cw) {
            tabbar::Hit::Tab(i) if medio => self.cerrar_tab(i),
            tabbar::Hit::Tab(i) => self.select_tab(i),
            tabbar::Hit::Cerrar(i) => self.cerrar_tab(i),
            tabbar::Hit::Vacio if !medio => {
                let ahora = Instant::now();
                if self.barra_clic.take().is_some_and(|t| ahora.duration_since(t) < Duration::from_millis(400)) {
                    self.new_tab();
                } else {
                    self.barra_clic = Some(ahora);
                }
            }
            tabbar::Hit::Vacio => {}
        }
    }

    // Pestaña siguiente / anterior (da la vuelta).
    pub fn tab_rel(&mut self, delta: isize) {
        self.select_tab(tabbar::vuelta(self.active, self.tabs.len(), delta));
    }

    // Cierra todos los paneles de la pestaña `i`.
    fn cerrar_tab(&mut self, i: usize) {
        for id in self.tabs.get(i).map(|t| t.panes()).unwrap_or_default() {
            self.close_pane(id);
        }
    }

    // La rueda actúa sobre el panel bajo el puntero (si no hay, el que tiene el foco).
    fn rueda(&mut self, delta: MouseScrollDelta) {
        let Some(ch) = self.ready.as_ref().map(|r| r.font.ch as f64) else { return };
        let id = self.panel_bajo_mouse().map_or(self.foco(), |p| p.0);
        let Some(s) = self.sessions.get_mut(&id) else { return };
        let lineas = match delta {
            MouseScrollDelta::LineDelta(_, y) => y.signum() as isize * y.abs().ceil() as isize,
            MouseScrollDelta::PixelDelta(p) => {
                s.mouse.acc += p.y;
                let n = (s.mouse.acc / ch).trunc();
                s.mouse.acc -= n * ch;
                n as isize
            }
        };
        if lineas == 0 {
            return;
        }
        if s.grid.is_alt() {
            // less/vim esperan flechas: 3 por línea
            let f = match (lineas > 0, s.grid.app_cursor) {
                (true, true) => "\x1bOA",
                (true, false) => "\x1b[A",
                (false, true) => "\x1bOB",
                (false, false) => "\x1b[B",
            };
            self.escribir_en(id, &f.repeat(3 * lineas.unsigned_abs()).into_bytes());
        } else if s.grid.scroll_view(lineas) {
            self.redraw();
        }
    }

    fn clic(&mut self, pressed: bool) {
        dbg(format_args!("clic pressed={pressed} pos={:?} div={:?} panel={:?} foco={}", self.mouse_pos, self.divisor_en(self.mouse_pos.0, self.mouse_pos.1), self.panel_bajo_mouse().map(|p| p.0), self.foco()));
        if !pressed {
            if self.drag_div.take().is_some() {
                self.mouse_divisor(); // fin del arrastre: el resaltado vuelve a seguir al mouse
                return;
            }
            // clic simple sin arrastre en la línea de comandos: mueve el cursor de zsh ahí
            // shortcut: Shift+clic / Shift+←→ (seleccionar dentro de la línea) no existen todavía
            let Some(id) = self.drag_pane.take() else { return };
            let (shift, sup) = (self.mods.shift_key(), self.mods.super_key());
            let Some(s) = self.sessions.get(&id) else { return };
            let simple = s.mouse.clicks == 1 && !shift && !sup;
            let anchor = s.mouse.anchor;
            if simple && self.pos_abs(id) == Some(anchor) && !s.exited && let Some(b) = s.grid.clic_en_linea(anchor) {
                self.escribir_en(id, &b);
            }
            return;
        }
        if self.mouse_pos.1 < self.tab_bar_height as f64 {
            return self.clic_barra(false);
        }
        if let Some(d) = self.divisor_en(self.mouse_pos.0, self.mouse_pos.1) {
            self.hot_div = Some(d.clone());
            self.drag_div = Some(d); // en un divisor nunca empieza una selección
            self.redraw();
            return;
        }
        // el clic cae en un panel: lo enfoca y sigue como siempre (en un divisor o en la barra no hace nada)
        let Some((id, rect)) = self.panel_bajo_mouse() else { return };
        self.enfocar(id);
        let Some(p) = self.pos_abs(id) else { return };
        let Some(pad) = self.ready.as_ref().map(|r| r.font.pad) else { return };
        let sup = self.mods.super_key();
        let s = self.sessions.get_mut(&id).unwrap();
        // clic en la barra del bloque (margen izquierdo) o Cmd+clic dentro de él: selecciona su salida
        let en_barra = self.mouse_pos.0 - (rect.x as f64) < pad as f64;
        if (en_barra || sup) && !s.grid.is_alt() && let Some(sel) = s.grid.block_output_at(p.0) {
            s.grid.set_sel(Some(sel));
            self.redraw();
            return;
        }
        let ahora = Instant::now();
        let seguido = s.mouse.last_click.is_some_and(|t| ahora.duration_since(t) < Duration::from_millis(400));
        s.mouse.clicks = if seguido { s.mouse.clicks % 3 + 1 } else { 1 };
        s.mouse.last_click = Some(ahora);
        s.mouse.anchor = p;
        s.grid.set_sel(match s.mouse.clicks {
            1 => None,
            2 => Some(s.grid.word_range(p)),
            _ => Some(((p.0, 0), (p.0, usize::MAX))),
        });
        self.drag_pane = (s.mouse.clicks == 1).then_some(id);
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
