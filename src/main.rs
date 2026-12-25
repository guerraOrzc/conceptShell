mod ai;
mod claude;
mod highlight;
mod history;
mod pr;
mod projects;
mod aipanel;
mod bg;
mod config;
mod emoji;
mod git;
mod links;
mod gpu;
mod grid;
mod input;
mod layout;
mod notify;
mod overlay;
mod palette;
mod pty;
mod render;
mod search;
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
use winit::platform::macos::WindowAttributesExtMacOS;
use winit::window::{Window, WindowId};
use std::time::{Duration, Instant};
use winit::event_loop::ControlFlow;

const GAP_LOGICO: f64 = 13.0; // barra de bloques (3) + hueco (10) antes de la primera columna, px lógicos
const RADIO_LOGICO: f64 = 12.0; // esquinas de la paleta y los paneles flotantes, px lógicos
const BARRA_LOGICA: f64 = 38.0; // alto de la barra de pestañas en px lógicos
const ESTADO_LOGICO: f64 = 26.0; // alto de la línea de estado
const SEMAFOROS_LOGICOS: f64 = 68.0; // ancho que dejan los semáforos de macOS a la izquierda de la barra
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
    tab_bar_height: usize,                // franja reservada arriba para la barra de pestañas y los semáforos (px)
    status_height: usize,                 // franja reservada abajo para la línea de estado (px; 0 = desactivada)
    chrome_sig: u64,                      // huella de lo que pintan la barra y la línea de estado: si cambia, se sube el frame entero
    minuto: u64,                          // minuto (epoch) de la hora mostrada: al cambiar se redibuja la línea de estado
    win_focus: bool,                      // la ventana tiene el foco
    drag_pane: Option<PaneId>,            // panel donde empezó un arrastre de selección
    drag_div: Option<layout::Divisor>,    // divisor que se está arrastrando
    hot_div: Option<layout::Divisor>,     // divisor resaltado (bajo el mouse o arrastrándose)
    zoom: Option<PaneId>,                 // panel ampliado a toda el área (Cmd+Shift+Enter)
    barra_clic: Option<Instant>,          // último clic en hueco de la barra (doble clic = pestaña nueva)
    salir: bool,                          // se cerró el último panel: about_to_wait cierra la app
    titulo_win: String,                   // último título puesto en la ventana
    mods: ModifiersState,
    links: links::Estado,                     // enlace subrayado con Cmd y comando de editor pendiente
    ready: Option<Ready>, // se crea en `resumed`, cuando ya se puede abrir la ventana
    tecla:Option<Instant>,
    mouse_pos: (f64, f64),
    size: f32,  // tamaño de fuente actual en pt lógicos (Cmd +/-/0 lo cambian)
    scale: f64, // factor de escala de la pantalla actual
    palette: palette::Palette,
    busq: search::Estado, // ⌘F: búsqueda abierta y última consulta
    ai: ai::Ai,
    ai_panel: aipanel::Panel,
    ai_tick: Instant, // próximo redibujo para animar "Thinking…"
    pr: pr::Pr,              // `gh pr view` de fondo (⌘⇧P)
    git: git::Refresh,       // `git status` de fondo por panel
    hist_cmds: Vec<String>, // comandos del overlay "historial", alineados con sus filas
    proyectos: Vec<std::path::PathBuf>, // rutas del lanzador, alineadas con las filas del overlay "proyectos"
    overlay: overlay::Overlay, // popup genérico de lista (lanzador, historial…)
    cfg_mtime: Option<std::time::SystemTime>, // fecha del config cuando se cargó: al volver el foco, si cambió se recarga
    aviso: Option<(String, bool, Instant)>,   // mensaje temporal de la línea de estado: texto, ¿error?, hasta cuándo
    claude: claude::Claude,                   // panel de Claude Code, paneles que piden atención y notificador
    avisos_ini: Vec<String>,                  // avisos del config de arranque, se muestran cuando ya hay ventana
}

const AVISO_SEG: u64 = 8; // cuánto dura un aviso en la línea de estado

// Columnas y filas que caben en `w`x`h` píxeles dejando `pad` de margen por cada lado.
fn celdas(w: usize, h: usize, (pad, gap): (usize, usize), cw: usize, ch: usize) -> (usize, usize) {
    ((w.saturating_sub(2 * pad + gap) / cw).max(1), (h.saturating_sub(2 * pad) / ch).max(1))
}

// Píxel -> (columna, fila), restando el margen y sin salirse de la grilla.
fn pixel_a_celda(pos: (f64, f64), (pad, gap): (usize, usize), cw: usize, ch: usize, cols: usize, rows: usize) -> (usize, usize) {
    let f = |v: f64, o: usize, d: usize, n: usize| ((v - o as f64).max(0.0) as usize / d).min(n - 1);
    (f(pos.0, pad + gap, cw, cols), f(pos.1, pad, ch, rows))
}

// Minuto actual (epoch, para detectar el cambio), segundos que faltan para el siguiente y "HH:MM" en hora local.
fn hora_local() -> (u64, u64) {
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    (s / 60, 60 - s % 60)
}

fn hhmm() -> String {
    // shortcut: localtime_r por minuto basta; si hiciera falta soportar otro formato de hora, mover a config
    let t = unsafe {
        let s = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&s, &mut tm);
        tm
    };
    format!("{:02}:{:02}", t.tm_hour, t.tm_min)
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
        let bot = self.status_height.min(s.height as usize - top);
        Some(Rect { x: 0, y: top, w: s.width as usize, h: s.height as usize - top - bot })
    }

    // Rectángulos de los paneles de la pestaña activa.
    fn paneles(&self) -> Vec<(PaneId, Rect)> {
        self.area().map(|a| layout::visibles(&self.tabs[self.active], a, self.zoom)).unwrap_or_default()
    }

    // Recalcula columnas/filas de TODOS los paneles (de todas las pestañas) según su rectángulo y avisa a sus shells.
    // Se llama al cambiar el tamaño de la ventana, la fuente, la escala o la disposición.
    fn relayout(&mut self) {
        // la barra de pestañas (lleva los semáforos) siempre existe; la línea de estado según el config
        self.tab_bar_height = (BARRA_LOGICA * self.scale).round() as usize;
        self.status_height = if self.cfg.status_line { (ESTADO_LOGICO * self.scale).round() as usize } else { 0 };
        let Some(area) = self.area() else { return };
        let Some(r) = &mut self.ready else { return };
        for tab in &self.tabs {
            for (id, rect) in layout::visibles(tab, area, self.zoom) {
                if let Some(s) = self.sessions.get_mut(&id) {
                    let (cols, rows) = celdas(rect.w, rect.h, (r.font.pad, r.font.gap), r.font.cw, r.font.ch);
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
        r.font.line_height = self.cfg.line_height;
        r.font.bg = self.cfg.background.unwrap_or(grid::BG);
        r.font.accent = self.cfg.accent;
        r.font.hl.configurar(&self.cfg.highlights, self.cfg.highlight_defaults);
        r.font.hl.cmd = self.cfg.cmd_colors();
        r.font.link_underline = self.cfg.link_underline;
        r.font.set_px(self.size * scale as f32);
        r.font.pad = (self.cfg.padding as f64 * scale).round() as usize;
        r.font.gap = (GAP_LOGICO * scale).round() as usize;
        r.font.radio = (RADIO_LOGICO * scale).round() as usize;
        r.font.escala = scale;
        self.relayout();
        self.redraw();
    }

    // Vuelve a leer el config y aplica en vivo todo lo que se puede. `forzar` (paleta) recarga aunque el mtime no cambie.
    // `shell` solo afecta a los paneles nuevos. El tamaño de fuente (Cmd +/-) se conserva salvo que `font_size` haya cambiado en el archivo.
    fn recargar_config(&mut self, forzar: bool) {
        let ahora = config::mtime();
        if !forzar && !config::cambio(self.cfg_mtime, ahora) {
            return;
        }
        self.cfg_mtime = ahora;
        let (nueva, mut avisos) = config::load();
        let vieja = std::mem::replace(&mut self.cfg, nueva);
        let c = &self.cfg;
        if c.font_size != vieja.font_size {
            self.size = c.font_size;
        }
        self.ai.configurar(c);
        for s in self.sessions.values_mut() {
            s.grid.pal = c.palette; // paleta: solo para lo que se escriba de ahora en adelante
            s.grid.set_default_colors(c.foreground.unwrap_or(grid::FG), c.background.unwrap_or(grid::BG));
        }
        if (&c.font_path, c.font_index) != (&vieja.font_path, vieja.font_index)
            && let Some(r) = &mut self.ready
        {
            r.font = render::Font::new(&c.font_path, c.font_index, self.size * self.scale as f32);
        }
        self.aplicar_fuente(self.scale); // interlineado, margen, acento y fondo; relayout (línea de estado) y redibujo
        self.reset_blink();
        let ok = avisos.is_empty();
        if ok && forzar {
            avisos.push("config reloaded".into());
        }
        self.avisar(avisos, !ok);
    }

    // Muestra los avisos en la línea de estado unos segundos (y en un popup si la línea de estado está desactivada).
    fn avisar(&mut self, msgs: Vec<String>, error: bool) {
        if msgs.is_empty() {
            return;
        }
        for m in &msgs {
            eprintln!("config: {m}");
        }
        if self.status_height == 0 && self.ready.is_some() {
            let filas = msgs.iter().map(|m| overlay::Fila { label: m.clone(), ..Default::default() }).collect();
            self.overlay.abrir("config", "Config", filas, false);
        }
        self.aviso = Some((msgs.join(" · "), error, Instant::now() + Duration::from_secs(AVISO_SEG)));
        self.redraw();
    }

    // Crea la sesión de un panel que ocupará `rect`.
    fn crear_sesion(&self, rect: Rect, cwd: Option<std::path::PathBuf>) -> Option<Session> {
        let f = &self.ready.as_ref()?.font;
        let (c, r) = celdas(rect.w, rect.h, (f.pad, f.gap), f.cw, f.ch);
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
        self.claude.atencion.remove(&self.foco()); // ya lo miras
        self.actualizar_titulo();
        self.git_pedir(self.foco());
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
        self.claude.cerrado(id);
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
        self.split_cwd(dir, None);
    }

    // Como split_focused, pero el panel nuevo puede nacer en otra carpeta (lanzador de proyectos).
    pub fn split_cwd(&mut self, dir: Dir, cwd: Option<std::path::PathBuf>) {
        let Some(area) = self.area() else { return };
        if self.zoom.take().is_some() {
            self.relayout(); // los rectángulos de abajo se calculan con la disposición normal
        }
        let foco = self.foco();
        let Some(id) = layout::split(&mut self.tabs[self.active], foco, dir) else { return };
        // el shell nace ya con el tamaño que le toca (así no recibe un resize al arrancar)
        let rect = layout::rects(&self.tabs[self.active].root, area).into_iter().find(|p| p.0 == id).map_or(area, |p| p.1);
        let cwd = cwd.or_else(|| self.sessions.get(&foco).and_then(|s| s.cwd()));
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
            let min = (2 * r.font.cw + 2 * r.font.pad + r.font.gap, r.font.ch + 2 * r.font.pad);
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
                if n > 0 {
                    self.sesion_eventos(id);
                }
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
        self.git_recoger();
        self.pr_recoger();
        self.claude_listo();
        self.editor_listo();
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
        // barra de título transparente y contenido a pantalla completa: los semáforos quedan dentro de la barra de pestañas
        let attrs = Window::default_attributes().with_title("conceptShell").with_inner_size(LogicalSize::new(800, 500))
            .with_titlebar_transparent(true).with_title_hidden(true).with_fullsize_content_view(true);
        let window = Arc::new(el.create_window(attrs).unwrap());
        let gpu = gpu::Gpu::new(window.clone());
        self.scale = window.scale_factor();
        let mut font = render::Font::new(&self.cfg.font_path, self.cfg.font_index, self.size * self.scale as f32);
        font.line_height = self.cfg.line_height;
        font.set_px(self.size * self.scale as f32); // otra vez: ahora con el interlineado
        font.pad = (self.cfg.padding as f64 * self.scale).round() as usize;
        font.gap = (GAP_LOGICO * self.scale).round() as usize;
        font.radio = (RADIO_LOGICO * self.scale).round() as usize;
        font.escala = self.scale;
        font.bg = self.cfg.background.unwrap_or(grid::BG);
        font.accent = self.cfg.accent;
        font.hl.configurar(&self.cfg.highlights, self.cfg.highlight_defaults);
        font.hl.cmd = self.cfg.cmd_colors();
        font.link_underline = self.cfg.link_underline;
        self.ready = Some(Ready { window, gpu, font });
        if self.tabs.is_empty() {
            self.new_tab();
        }
        let ini = std::mem::take(&mut self.avisos_ini);
        self.avisar(ini, true);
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
        // `claude` esperando al shell: un despertar al vencer la espera (si antes llega el prompt, `pump` lo atiende)
        if let Some((_, hasta)) = self.claude.pendiente {
            if Instant::now() >= hasta {
                self.redraw();
            }
            next = Some(next.map_or(hasta, |n| n.min(hasta)));
        }
        // editor de terminal esperando al shell de su panel: igual que `claude`
        if let Some((_, hasta, _)) = &self.links.pendiente {
            if Instant::now() >= *hasta {
                self.redraw();
            }
            next = Some(next.map_or(*hasta, |n| n.min(*hasta)));
        }
        // el aviso caduca: un despertar justo al vencer
        if let Some((_, _, hasta)) = &self.aviso {
            if Instant::now() >= *hasta {
                self.aviso = None;
                self.redraw();
            } else {
                next = Some(next.map_or(*hasta, |n| n.min(*hasta)));
            }
        }
        // reloj de la línea de estado: un despertar por minuto (con temporizador, nunca re-avisando en bucle)
        if self.cfg.status_line && !self.tabs.is_empty() {
            let (min, falta) = hora_local();
            if min != self.minuto {
                self.minuto = min;
                self.redraw();
            }
            let prox = Instant::now() + Duration::from_secs(falta.max(1));
            next = Some(next.map_or(prox, |n| n.min(prox)));
        }
        el.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if self.tabs.is_empty() {
            return;
        }
        if self.overlay_evento(&event) {
            return; // overlay genérico abierto: se queda con teclas y mouse (cerrado no toca nada)
        }
        if self.paleta_evento(el, &event) {
            return; // Cmd+P, o la paleta abierta se queda con teclas y mouse
        }
        if self.ia_evento(&event) {
            return; // Cmd+I / Cmd+Shift+E, o el panel de IA abierto se queda con teclas y mouse
        }
        if self.busq_evento(&event) {
            return; // barra de búsqueda abierta: se queda con el teclado (cerrada no toca nada)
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
                if f {
                    self.recargar_config(false); // editaste el config en otro programa y volviste
                    self.git_pedir(self.foco());
                    self.claude.atencion.remove(&self.foco());
                }
                self.reset_blink();
                self.redraw();
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => self.aplicar_fuente(scale_factor),
            WindowEvent::ModifiersChanged(m) => {
                self.mods = m.state();
                self.actualizar_hover();
            }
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
                self.actualizar_hover();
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
                self.busq_refrescar();
                let paneles = self.paneles();
                let divs = self.divisores();
                let Some(r) = &mut self.ready else { return };
                let size = r.window.inner_size();
                if size.width == 0 || size.height == 0 { return }
                r.gpu.resize(size.width, size.height);
                let t = Instant::now();
                let (win_focus, foco, dim) = (self.win_focus, self.tabs[self.active].focus, self.cfg.dim_inactive);
                // varios paneles: los huecos entre ellos se pintan con el fondo (la barra y la línea de estado pintan su franja)
                if paneles.len() > 1 {
                    r.gpu.buf.fill(r.font.bg);
                }
                for &(id, rect) in &paneles {
                    let Some(s) = self.sessions.get_mut(&id) else { continue };
                    s.grid.focused = win_focus && id == foco; // sin foco: cursor hueco
                    // varios paneles y ventana activa: el texto de los que no tienen foco se apaga (se redibuja todo cada frame, no hay filas sucias que marcar)
                    s.grid.dim = if paneles.len() > 1 && win_focus && id != foco { (dim * 100.0).round() as u32 } else { 0 };
                    r.font.hover = self.links.hover.as_ref().filter(|h| h.0 == id).map_or_else(Vec::new, |h| h.1.clone());
                    r.font.busq = self.busq.tramos(id, &s.grid);
                    r.font.cwd = s.cwd();
                    r.font.draw(&mut r.gpu.buf, size.width as usize, rect, &s.grid);
                }
                let titulos: Vec<String> = self.tabs.iter().map(|t| if self.claude.pane == Some(t.focus) { "✦ Claude".into() } else { self.sessions.get(&t.focus).map_or("conceptShell".into(), |s| s.titulo()) }).collect();
                let izq = (SEMAFOROS_LOGICOS * self.scale).round() as usize;
                let hover = (self.mouse_pos.1 < self.tab_bar_height as f64)
                    .then(|| match tabbar::hit(self.mouse_pos.0, size.width as usize, titulos.len(), r.font.cw, izq) {
                        tabbar::Hit::Tab(i) | tabbar::Hit::Cerrar(i) => Some(i),
                        tabbar::Hit::Nuevo | tabbar::Hit::Vacio => None,
                    })
                    .flatten();
                let atencion: Vec<bool> = self.tabs.iter().map(|t| t.panes().iter().any(|p| self.claude.atencion.contains(p))).collect();
                r.font.draw_tabbar(&mut r.gpu.buf, size.width as usize, (self.tab_bar_height, izq), (&titulos, &atencion), self.active, hover);
                let mut sig = std::hash::DefaultHasher::new();
                std::hash::Hash::hash(&(&titulos, &atencion, self.active, hover, size.width, size.height, self.win_focus), &mut sig);
                if self.status_height > 0 {
                    let s = &self.sessions[&foco];
                    let git = s.git.as_ref().map(render::git_texto).unwrap_or_default();
                    let cwd = s.cwd().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                    // código del último comando terminado del panel con foco (marcas OSC 133 D)
                    let salida = s.grid.blocks().iter().rev().find_map(|b| b.end.and(b.exit));
                    let hora = hhmm();
                    let diff = s.git.as_ref().map_or((0, 0, 0), |g| (g.added, g.removed, g.untracked));
                    let aviso = self.aviso.as_ref().map(|(t, e, _)| (t.as_str(), *e));
                    std::hash::Hash::hash(&(&git, diff, &cwd, salida, &hora, aviso), &mut sig);
                    let e = render::Estado { git: &git, diff, cwd: &cwd, salida, hora: &hora, aviso };
                    r.font.draw_status(&mut r.gpu.buf, size.width as usize, (size.height as usize - self.status_height, self.status_height), &e);
                }
                let sig = std::hash::Hasher::finish(&sig);
                if sig != self.chrome_sig {
                    self.chrome_sig = sig;
                    r.gpu.invalidar(); // la barra o la línea de estado cambiaron: se sube el frame entero
                }
                if !divs.is_empty() {
                    r.font.draw_dividers(&mut r.gpu.buf, size.width as usize, &divs, self.hot_div.as_deref());
                }
                if let Some((id, v)) = self.busq.vista() && let Some(&(_, rect)) = paneles.iter().find(|p| p.0 == id) {
                    r.font.draw_busqueda(&mut r.gpu.buf, size.width as usize, rect, &v);
                    r.gpu.invalidar(); // el recuadro tapa filas que la grilla considera limpias
                }
                if self.palette.open {
                    r.font.draw_palette(&mut r.gpu.buf, size.width as usize, size.height as usize, &self.palette);
                    r.gpu.invalidar(); // el recuadro tapa filas que la grilla considera limpias
                }
                if self.overlay.open {
                    r.font.draw_overlay(&mut r.gpu.buf, size.width as usize, size.height as usize, &self.overlay);
                    r.gpu.invalidar();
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
    let (cfg, avisos_ini) = config::load();
    let mut app = App {
        proxy: event_loop.create_proxy(),
        ai: ai::Ai::new(&cfg, event_loop.create_proxy()),
        ai_panel: Default::default(),
        ai_tick: Instant::now(),
        pr: pr::Pr::new(event_loop.create_proxy()),
        git: git::Refresh::new(event_loop.create_proxy()),
        hist_cmds: Vec::new(),
        proyectos: Vec::new(),
        overlay: Default::default(),
        cfg_mtime: config::mtime(),
        aviso: None,
        avisos_ini,
        size: cfg.font_size,
        scale: 1.0,
        cfg,
        next_blink: Instant::now() + BLINK,
        tabs: Vec::new(),
        active: 0,
        sessions: HashMap::new(),
        tab_bar_height: 0,
        status_height: 0,
        chrome_sig: 0,
        minuto: 0,
        win_focus: true,
        claude: Default::default(),
        drag_pane: None,
        drag_div: None,
        hot_div: None,
        zoom: None,
        salir: false,
        barra_clic: None,
        titulo_win: "conceptShell".into(),
        mods: ModifiersState::empty(),
        links: Default::default(),
        ready: None,
        tecla:None,
        mouse_pos: (0.0, 0.0),
        palette: Default::default(),
        busq: Default::default(),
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
        let (x, y) = pixel_a_celda(pos, (r.font.pad, r.font.gap), r.font.cw, r.font.ch, g.cols, g.rows);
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
            if let Some(a) = palette::atajo_nuevo(&c.to_lowercase(), self.mods.shift_key()) {
                self.lanzar(a);
                return true;
            }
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
        let izq = (SEMAFOROS_LOGICOS * self.scale).round() as usize;
        match tabbar::hit(self.mouse_pos.0, w, self.tabs.len(), r.font.cw, izq) {
            tabbar::Hit::Nuevo if !medio => self.new_tab(),
            tabbar::Hit::Nuevo => {}
            tabbar::Hit::Tab(i) if medio => self.cerrar_tab(i),
            tabbar::Hit::Tab(i) => self.select_tab(i),
            tabbar::Hit::Cerrar(i) => self.cerrar_tab(i),
            tabbar::Hit::Vacio if !medio => {
                let ahora = Instant::now();
                if self.barra_clic.take().is_some_and(|t| ahora.duration_since(t) < Duration::from_millis(400)) {
                    self.new_tab();
                } else {
                    self.barra_clic = Some(ahora);
                    // el hueco de la barra arrastra la ventana
                    // shortcut: el doble clic crea pestaña (no hace zoom como el nativo); cambiar si se prefiere zoom
                    if let Some(r) = &self.ready {
                        let _ = r.window.drag_window();
                    }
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
        let Some(pad) = self.ready.as_ref().map(|r| r.font.pad + r.font.gap) else { return };
        let sup = self.mods.super_key();
        // Cmd+clic sobre un enlace (OSC 8) lo abre; si no hay enlace sigue la selección de bloque de siempre
        if sup && self.abrir_destino(id) {
            return;
        }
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
        assert_eq!(pixel_a_celda((10.0, 10.0), (10, 0), 8, 16, 80, 24), (0, 0));
        assert_eq!(pixel_a_celda((18.0, 26.0), (10, 0), 8, 16, 80, 24), (1, 1));
        assert_eq!(pixel_a_celda((3.0, 2.0), (10, 0), 8, 16, 80, 24), (0, 0)); // dentro del margen
        assert_eq!(pixel_a_celda((9999.0, 9999.0), (10, 0), 8, 16, 80, 24), (79, 23)); // fuera: se recorta
    }

    #[test]
    fn celdas_restan_margen() {
        assert_eq!(celdas(820, 532, (10, 0), 8, 16), (100, 32));
        assert_eq!(celdas(828, 532, (10, 8), 8, 16), (100, 32)); // el hueco de la barra también se resta
        assert_eq!(celdas(5, 5, (10, 0), 8, 16), (1, 1));
        assert_eq!(pixel_a_celda((18.0, 10.0), (10, 8), 8, 16, 80, 24), (0, 0)); // el hueco no es columna
    }
}
