use crate::layout::Rect;
use crate::grid::{Grid, BOLD, CLUSTER, DIM, INVERSE, SPACER, UNDERLINE, WIDE};
use fontdue::{Font as Fd, FontSettings};
use std::collections::HashMap;

// Un glifo ya rasterizado (de la fuente principal o de una de respaldo).
struct Glyph {
    xmin: i32,
    ymin: i32,
    w: usize,
    h: usize,
    adv: f32,
    bmp: Vec<u8>,
    falta: bool, // ninguna fuente la tiene (es la caja hueca)
}

// Fuentes de respaldo del sistema (Menlo, símbolos, luego CJK). Las que no existan se saltan.
// Menlo va primero: con SF Mono de principal faltan ❯ ✻ ✔ (el prompt y los spinners de Claude Code); ⏵ ⏸ ⏺ solo están en STIX.
// Los emoji a color no pasan por aquí: los dibuja CoreText (emoji.rs) y quedan en `emojis`.
const RESPALDO: [(&str, u32); 6] = [
    ("/System/Library/Fonts/Menlo.ttc", 0),
    ("/System/Library/Fonts/Apple Symbols.ttf", 0),
    ("/System/Library/Fonts/Supplemental/Arial Unicode.ttf", 0),
    ("/System/Library/Fonts/Hiragino Sans GB.ttc", 0),
    ("/System/Library/Fonts/CJKSymbolsFallback.ttc", 0),
    ("/System/Library/Fonts/Supplemental/STIXTwoMath.otf", 0),
];

// fontdue + los bytes de la fuente, para consultar el cmap Unicode con ttf-parser.
// fontdue mezcla TODOS los subtables del cmap y el de Mac Roman (plataforma 1) pisa a Unicode en 0x80-0xFF:
// é (U+00E9) salía como È. shortcut: sólo corregimos Latin-1 (0x80-0xFF), que es donde Mac Roman choca; subir si aparece otro rango.
struct Fuente {
    fd: Fd,
    data: Vec<u8>,
    index: u32,
}

impl std::ops::Deref for Fuente {
    type Target = Fd;
    fn deref(&self) -> &Fd {
        &self.fd
    }
}

impl Fuente {
    fn glifo(&self, c: char) -> u16 {
        if !('\u{80}'..='\u{ff}').contains(&c) {
            return self.fd.lookup_glyph_index(c);
        }
        ttf_parser::Face::parse(&self.data, self.index).ok().and_then(|f| f.glyph_index(c)).map_or(0, |g| g.0)
    }
}

pub struct Font {
    font: Fuente,
    fallbacks: Option<Vec<Fuente>>, // se cargan la primera vez que falta un glifo
    px: f32,
    pub cw: usize, // ancho de celda
    pub ch: usize, // alto de celda (con el interlineado ya aplicado)
    ly: usize,     // desplazamiento vertical del glifo dentro de la celda: centra la línea natural en la celda alta
    ascent: i32,
    pub line_height: f32, // multiplicador del alto natural de la línea (config `line_height`)
    pub pad: usize, // margen en píxeles alrededor de la grilla
    pub gap: usize, // separación entre la barra de bloques y la primera columna de texto
    pub escala: f64, // factor de escala de la ventana (px físicos por px lógico)
    pub radio: usize, // radio de las esquinas de paleta / paneles flotantes, en píxeles físicos
    pub bg: u32,    // color de fondo del tema (también rellena el margen)
    pub accent: u32, // color de acento (pestaña activa, selección de paleta, divisor resaltado)
    pub busq: Vec<(usize, usize, usize, bool)>, // coincidencias de ⌘F visibles en el panel que se dibuja: (línea absoluta, c0, c1, ¿la actual?), por línea
    pub hover: Vec<(usize, usize, usize)>, // enlace bajo el puntero con Cmd en el panel que se dibuja: un tramo (línea absoluta, columnas [c0, c1)) por fila que ocupa
    clip: Option<Rect>, // mientras dibujamos un panel: nada se pinta fuera de este rectángulo
    emojis: HashMap<(char, usize), Option<Vec<u8>>>, // RGBA por (emoji, celdas de ancho); None = CoreText no lo tiene
    pub hl: crate::highlight::Highlighter, // resaltado de palabras clave (al dibujar)
    pub subrayador: crate::links::Subrayador, // enlaces subrayados siempre (caché por contenido de fila)
    pub link_underline: bool,
    pub cwd: Option<std::path::PathBuf>, // carpeta del panel que se dibuja: resuelve las rutas relativas
    cache: HashMap<char, Glyph>, // rasterizar es caro: lo hacemos una vez por letra (así también se recuerda qué fuente la sirvió)
}

impl Font {
    pub fn new(path: &str, index: u32, px: f32) -> Font {
        let load = |path: &str, index: u32| {
            let data = std::fs::read(path).map_err(|e| e.to_string())?;
            let fd = Fd::from_bytes(data.as_slice(), FontSettings { collection_index: index, scale: px, ..Default::default() }).map_err(|e| e.to_string())?;
            Ok::<_, String>(Fuente { fd, data, index })
        };
        let font = load(path, index).unwrap_or_else(|e| {
            eprintln!("config: no pude cargar la fuente `{path}` ({e}); uso Menlo");
            load("/System/Library/Fonts/Menlo.ttc", 0).expect("no encuentro Menlo")
        });
        let mut f = Font { font, fallbacks: None, px, cw: 0, ch: 0, ly: 0, ascent: 0, line_height: 1.0, pad: 0, gap: 0, escala: 1.0, radio: 0, bg: crate::grid::BG, accent: 0x8aa4ff, busq: Vec::new(), hover: Vec::new(), clip: None, emojis: HashMap::new(), hl: crate::highlight::Highlighter::new(), subrayador: Default::default(), link_underline: true, cwd: None, cache: HashMap::new() };
        f.set_px(px);
        f
    }

    // Cambia el tamaño (en píxeles físicos): recalcula la celda y vacía el caché de glifos.
    pub fn set_px(&mut self, px: f32) {
        let lm = self.font.horizontal_line_metrics(px).unwrap();
        self.px = px;
        self.cw = self.font.metrics('M', px).advance_width.round() as usize;
        let nat = lm.new_line_size.ceil() as usize;
        self.ch = (nat as f32 * self.line_height).round() as usize;
        self.ly = (self.ch - nat.min(self.ch)) / 2;
        self.ascent = lm.ascent.round() as i32;
        self.cache.clear();
        self.emojis.clear();
    }

    fn rasterizar(&mut self, c: char) -> Glyph {
        let px = self.px;
        let fallbacks = self.fallbacks.get_or_insert_with(|| {
            RESPALDO
                .iter()
                .filter_map(|&(p, i)| {
                    let data = std::fs::read(p).ok()?;
                    let fd = Fd::from_bytes(data.as_slice(), FontSettings { collection_index: i, scale: px, ..Default::default() }).ok()?;
                    Some(Fuente { fd, data, index: i })
                })
                .collect()
        });
        let found = std::iter::once(&self.font).chain(fallbacks.iter()).find_map(|f| Some((f, f.glifo(c))).filter(|g| g.1 != 0));
        if let Some((f, gi)) = found {
            let (m, bmp) = f.rasterize_indexed(gi, px);
            return Glyph { xmin: m.xmin, ymin: m.ymin, w: m.width, h: m.height, adv: m.advance_width, bmp, falta: false };
        }
        // nadie la tiene: caja hueca
        let (w, h) = (self.cw.saturating_sub(2).max(3), (self.ch * 2 / 3).max(3));
        let bmp = (0..w * h).map(|i| if i < w || i >= w * (h - 1) || i % w == 0 || i % w == w - 1 { 255 } else { 0 }).collect();
        Glyph { xmin: 1, ymin: 0, w, h, adv: self.cw as f32, bmp, falta: true }
    }

    // Dibuja la grilla dentro de `rect` (en píxeles de `buf`, un píxel = 0x00RRGGBB): el margen va dentro
    // del rect y nada se escribe fuera de él.
    pub fn draw(&mut self, buf: &mut [u32], width: usize, rect: Rect, grid: &Grid) {
        let (rx1, ry1) = (rect.x + rect.w, rect.y + rect.h);
        for row in buf.chunks_mut(width).skip(rect.y).take(rect.h) {
            if let Some(px) = row.get_mut(rect.x..rx1.min(width)) {
                px.fill(self.bg);
            }
        }
        self.clip = Some(rect);
        let dfg = grid.default_fg();
        let cmdline = if grid.view == 0 { self.hl.cmdline(grid) } else { Vec::new() }; // lo que escribes en el prompt vivo: comando conocido / typo
        let busq = std::mem::take(&mut self.busq); // ordenado por línea: por fila se parte con búsqueda binaria
        let enlaces = if self.link_underline { self.subrayador.tramos(grid, self.cwd.as_deref()) } else { Vec::new() };
        for y in 0..grid.rows {
            let spans = if self.hl.activo(grid) { self.hl.fila(grid, y) } else { Vec::new() };
            let abs = grid.abs_line(y);
            let i0 = busq.partition_point(|t| t.0 < abs);
            let coin_fila = busq[i0..].iter().take_while(|t| t.0 == abs);
            let coin_fila: Vec<_> = coin_fila.collect();
            for x in 0..grid.cols {
                let cell = grid.cell_at(x, y);
                let (mut fg, mut bg) = (cell.fg, cell.bg);
                let mut subrayado = cell.attrs & UNDERLINE != 0;
                let perm = !enlaces.is_empty() && enlaces.iter().any(|&(a, c0, c1)| a == grid.abs_line(y) && (c0..c1).contains(&x)) || self.link_underline && !grid.is_alt() && grid.link_at(grid.abs_line(y), x).is_some();
                let en_enlace = self.hover.iter().any(|&(a, c0, c1)| a == grid.abs_line(y) && (c0..c1).contains(&x));
                if fg == dfg && !cmdline.is_empty() && !(grid.cursor_visible && (x, y) == (grid.cx, grid.cy)) && !grid.is_selected(grid.abs_line(y), x) && let Some((c, u)) = crate::highlight::tramo_en(&cmdline, grid.abs_line(y), x) {
                    (fg, subrayado) = (c, subrayado || u);
                }
                // palabras clave: solo el color por defecto, y no bajo la selección ni el cursor (ganan ellos)
                if fg == dfg && !spans.is_empty() && !(grid.view == 0 && grid.cursor_visible && (x, y) == (grid.cx, grid.cy)) && !grid.is_selected(grid.abs_line(y), x) {
                    fg = crate::highlight::color_en(&spans, x).unwrap_or(fg);
                }
                // negrita = variante brillante de los colores 0-7
                if let (true, Some(i)) = (cell.attrs & BOLD != 0, grid.pal[..8].iter().position(|&c| c == fg)) {
                    fg = grid.pal[i + 8];
                }
                if cell.attrs & DIM != 0 {
                    fg = [16, 8, 0].iter().fold(0, |acc, &s| acc | ((((fg >> s) & 255) + ((bg >> s) & 255)) / 2) << s);
                }
                if cell.attrs & INVERSE != 0 {
                    (fg, bg) = (bg, fg);
                }
                let es_cursor = grid.view == 0 && grid.cursor_visible && (x, y) == (grid.cx, grid.cy);
                if grid.is_selected(grid.abs_line(y), x) {
                    (fg, bg) = (bg, fg); // selección: colores invertidos
                }
                if let Some(&&(.., actual)) = coin_fila.iter().find(|t| (t.1..t.2).contains(&x)) {
                    // coincidencia de búsqueda: amarillo suave; la actual, fuerte y con texto oscuro
                    bg = if actual { crate::overlay::AMARILLO } else { mezcla(bg, crate::overlay::AMARILLO, 40) };
                    if actual { fg = 0x16171a }
                }
                if es_cursor && grid.focused && grid.blink_on {
                    (fg, bg) = (bg, self.accent); // el cursor es un bloque de acento con el texto en el color del fondo
                }
                if grid.dim > 0 {
                    fg = mezcla(fg, bg, grid.dim); // panel sin foco: texto hacia el fondo
                }
                let (ox, oy) = (rect.x + self.pad + self.gap + x * self.cw, rect.y + self.pad + y * self.ch);
                let celdas = if cell.attrs & WIDE != 0 { 2 } else { 1 };
                if ox + celdas * self.cw > rx1 || oy + self.ch > ry1 {
                    continue; // la celda no cabe en el rect (la grilla aún no se ajustó): no se dibuja
                }
                // la celda ancha pinta el fondo de sus 2 celdas; la SPACER no pinta nada (taparía la mitad derecha)
                if cell.attrs & SPACER == 0 {
                    for row in buf.chunks_mut(width).skip(oy).take(self.ch) {
                        if let Some(px) = row.get_mut(ox..(ox + celdas * self.cw).min(width)) {
                            px.fill(bg);
                        }
                    }
                }
                if cell.ch != ' ' && cell.attrs & SPACER == 0 {
                    let cl = cell.attrs & CLUSTER != 0;
                    if !self.draw_emoji(buf, width, cell.ch, cl, (ox, oy, celdas), bg) {
                        if cl {
                            // cluster que no es emoji (é = e + U+0301): la base y encima cada marca combinante
                            // shortcut: las marcas se superponen sin posicionarlas (fontdue no hace GPOS); bien con acentos latinos, no con escrituras complejas
                            for c in crate::grid::cluster_text(cell.ch).chars().filter(|&c| !matches!(c, '\u{200D}' | '\u{FE0E}' | '\u{FE0F}' | '\u{20E3}')) {
                                self.draw_glyph(buf, width, c, (ox, oy, celdas), (fg, bg));
                            }
                        } else {
                            self.draw_glyph(buf, width, cell.ch, (ox, oy, celdas), (fg, bg));
                        }
                    }
                }
                if es_cursor && !grid.focused {
                    // sin foco: cursor hueco (solo el borde de la celda)
                    for (i, row) in buf.chunks_mut(width).skip(oy).take(self.ch).enumerate() {
                        let Some(px) = row.get_mut(ox..(ox + self.cw).min(width)) else { continue };
                        if i == 0 || i == self.ch - 1 { px.fill(self.accent) } else if let [a, .., b] = px { (*a, *b) = (self.accent, self.accent) }
                    }
                }
                if subrayado || en_enlace || perm {
                    // línea de 1px cerca del fondo de la celda
                    if let Some(px) = buf.get_mut((oy + self.ch - self.ly - 2) * width + ox..(oy + self.ch - self.ly - 2) * width + (ox + self.cw).min(width)) {
                        px.fill(if en_enlace { self.accent } else if subrayado { fg } else { mezcla(self.accent, bg, 50) });
                    }
                }
            }
        }
        self.draw_blocks(buf, width, rect, grid);
        self.clip = None;
        self.busq = busq;
    }

    // Bloques de comandos: línea de 1px sobre el prompt y barra de 3px en el margen izquierdo (verde = 0, rojo = error, gris = corriendo).
    fn draw_blocks(&self, buf: &mut [u32], width: usize, rect: Rect, grid: &Grid) {
        let (top, pad) = (grid.abs_line(0), self.pad);
        let (rx1, ry1) = (rect.x + rect.w, rect.y + rect.h);
        let (x0, last) = (rect.x + pad, grid.last_line());
        let x1 = x0 + ((3.0 * self.escala).round() as usize).max(1); // barra de 3 px lógicos, a la altura del margen
        let sep = self.tonos().borde; // hairline sutil
        let mut pintar = |y: usize, x: std::ops::Range<usize>, c: u32| {
            let (a, z) = (x.start.min(rx1).min(width), x.end.min(rx1).min(width));
            if y >= ry1 || y < rect.y {
                return;
            }
            if let Some(px) = buf.get_mut(y * width + a..y * width + z) {
                px.fill(c);
            }
        };
        for b in grid.blocks() {
            if b.prompt >= top && b.prompt < top + grid.rows && b.prompt > 0 {
                pintar(rect.y + pad + (b.prompt - top) * self.ch, rect.x + pad..(rx1.saturating_sub(pad)), sep);
            }
            if b.output.is_none() {
                continue;
            }
            let color = match b.end.map(|_| b.exit) {
                None | Some(None) => 0x4a4f58,
                Some(Some(0)) => 0x6fcf97,
                Some(Some(_)) => 0xf26d78,
            };
            let (a, z) = (b.prompt.max(top), b.end.unwrap_or(last).min(top + grid.rows - 1));
            for abs in a..=z {
                for py in 0..self.ch {
                    pintar(rect.y + pad + (abs - top) * self.ch + py, x0..x1, color);
                }
            }
        }
    }

    // Emoji a color en `celdas` de ancho. Devuelve false si `c` no es emoji o CoreText no lo tiene.
    // Solo se rasteriza al fallar el caché; lo no-ASCII que ninguna fuente tiene también se intenta aquí.
    // `cluster`: `c` es la clave de un grapheme cluster (la secuencia entera se compone en CoreText y se cachea por esa clave).
    fn draw_emoji(&mut self, buf: &mut [u32], width: usize, c: char, cluster: bool, pos: (usize, usize, usize), bg: u32) -> bool {
        let (ox, oy, celdas) = pos;
        let txt = if cluster { crate::grid::cluster_text(c) } else { c.to_string() };
        let f = txt.chars().next().unwrap_or(' ');
        let keycap = cluster && txt.ends_with('\u{20E3}');
        if !keycap && (f.is_ascii() || !(crate::emoji::es_emoji(f) && (f as u32 >= 0x1F000 || celdas == 2) || !cluster && self.falta(f))) {
            return false;
        }
        let (w, h) = (celdas * self.cw, self.ch);
        let bmp = self.emojis.entry((c, celdas)).or_insert_with(|| crate::emoji::rasterizar(&txt, w, h));
        let Some(bmp) = bmp else { return false };
        blit_rgba(buf, width, self.clip, (ox, oy), (w, h), bmp, bg);
        true
    }

    fn falta(&mut self, c: char) -> bool {
        if !self.cache.contains_key(&c) {
            let g = self.rasterizar(c);
            self.cache.insert(c, g);
        }
        self.cache[&c].falta
    }

    // `pos` = (x, y, celdas de ancho): un carácter ancho se centra en 2 celdas.
    pub(crate) fn draw_glyph(&mut self, buf: &mut [u32], width: usize, c: char, pos: (usize, usize, usize), colors: (u32, u32)) {
        let ((ox, oy, celdas), (fg, _)) = (pos, colors);
        if !self.cache.contains_key(&c) {
            let g = self.rasterizar(c);
            self.cache.insert(c, g);
        }
        let m = &self.cache[&c];
        let ox = if celdas > 1 { ox as i32 + ((celdas * self.cw) as f32 - m.adv).max(0.0) as i32 / 2 } else { ox as i32 };
        let top = oy as i32 + self.ly as i32 + self.ascent - m.ymin - m.h as i32;
        let clip = self.clip;
        for gy in 0..m.h {
            for gx in 0..m.w {
                let (x, y) = (ox + m.xmin + gx as i32, top + gy as i32);
                if x < 0 || y < 0 || x as usize >= width {
                    continue;
                }
                if clip.is_some_and(|c| (x as usize) < c.x || (y as usize) < c.y || x as usize >= c.x + c.w || y as usize >= c.y + c.h) {
                    continue;
                }
                let a = m.bmp[gy * m.w + gx] as u32;
                if a == 0 {
                    continue;
                }
                if let Some(p) = buf.get_mut(y as usize * width + x as usize) {
                    // mezcla por canal sobre lo que ya hay (el fondo, o la base si es una marca combinante): cobertura `a` de 0 a 255
                    let d = *p;
                    *p = [16, 8, 0].iter().fold(0, |acc, &s| {
                        let (f, b) = ((fg >> s) & 255, (d >> s) & 255);
                        acc | (((f * a + b * (255 - a)) / 255) << s)
                    });
                }
            }
        }
    }
}

// Pega un bitmap RGBA (alfa premultiplicado) de `size` en `at` sobre el fondo `bg`, sin salirse de `clip` ni del buffer.
fn blit_rgba(buf: &mut [u32], width: usize, clip: Option<Rect>, at: (usize, usize), size: (usize, usize), rgba: &[u8], bg: u32) {
    for gy in 0..size.1 {
        for gx in 0..size.0 {
            let (x, y) = (at.0 + gx, at.1 + gy);
            if x >= width || clip.is_some_and(|c| x < c.x || y < c.y || x >= c.x + c.w || y >= c.y + c.h) {
                continue;
            }
            let p = &rgba[(gy * size.0 + gx) * 4..][..4];
            if let Some(d) = buf.get_mut(y * width + x) {
                // premultiplicado: salida = color + fondo * (1 - alfa)
                *d = [(16, 0), (8, 1), (0, 2)].iter().fold(0, |acc, &(s, i)| acc | ((p[i] as u32 + ((bg >> s) & 255) * (255 - p[3] as u32) / 255).min(255) << s));
            }
        }
    }
}

// Rectángulo de la paleta (px) y de sus filas; lo usan el dibujo y el clic.
pub struct PalLayout {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    pub rh: usize,      // alto de cada fila
    pub items_y: usize, // donde empieza la primera fila de resultados
    pub vis: usize,     // filas visibles
}

pub(crate) fn mezcla(a: u32, b: u32, t: u32) -> u32 {
    [16, 8, 0].iter().fold(0, |acc, &s| acc | ((((a >> s) & 255) * (100 - t) + ((b >> s) & 255) * t) / 100) << s)
}

// Tonos del chrome derivados del fondo del tema (en el mockup "Ink": #16171a -> franja #0e0f11, línea #25272c, caja #1d1f24...).
pub(crate) struct Tonos {
    pub claro: bool,
    pub chrome: u32, // franja de estado y huecos entre paneles
    pub borde: u32,  // líneas finas (barra de pestañas, separadores de bloque)
    pub caja: u32,   // fondo de paleta / paneles flotantes
    pub anillo: u32, // borde de 1 px de la caja
    pub sep: u32,    // separadores dentro de la caja
    pub txt: u32,
    pub tenue: u32, // etiquetas, texto secundario
    pub pista: u32, // atajos y pistas a la derecha
    pub sel: u32,   // fila elegida
}

// Una fila ya lista para pintar en paleta / launcher.
pub(crate) struct FilaV<'a> {
    pub tag: &'a str,
    pub label: &'a str,
    pub hint: &'a str,
    pub color: Option<u32>, // tiñe el primer glifo de label y hint si es ✓ ✗ ● –
    pub marcas: &'a [usize], // posiciones (en caracteres) de la coincidencia, en acento
    pub sel: bool,
}

// Medidas de paleta y launcher, en función del alto de celda (≈19 px lógicos): cabecera 2.5, fila 2, pie 1.5 celdas.
pub(crate) fn lista_layout(cw: usize, ch: usize, w: usize, h: usize, n: usize, max_vis: usize) -> PalLayout {
    let bw = (w * 483 / 1000).max(cw * 40).min(w);
    let (rh, qh, pie, y) = (ch * 2, ch * 5 / 2, ch * 3 / 2, h * 3 / 20);
    let vis = n.clamp(1, max_vis).min(h.saturating_sub(y + qh + pie) / rh).max(1);
    PalLayout { x: (w - bw) / 2, y, w: bw, h: qh + vis * rh + pie, rh, items_y: y + qh, vis }
}

impl Font {
    pub(crate) fn tonos(&self) -> Tonos {
        let claro = ((self.bg >> 16) & 255) * 3 + ((self.bg >> 8) & 255) * 6 + (self.bg & 255) > 1275;
        let polo = if claro { 0 } else { 0xffffff };
        let caja = mezcla(self.bg, polo, 4);
        Tonos {
            claro,
            chrome: mezcla(self.bg, 0, if claro { 6 } else { 38 }),
            borde: mezcla(self.bg, polo, 7),
            caja,
            anillo: mezcla(self.bg, polo, 13),
            sep: mezcla(caja, polo, 7),
            txt: mezcla(self.bg, polo, 83),
            tenue: mezcla(self.bg, polo, 40),
            pista: mezcla(self.bg, polo, 50),
            sel: mezcla(caja, self.accent, 12),
        }
    }

    pub fn pal_layout(&self, w: usize, h: usize, n: usize) -> PalLayout {
        lista_layout(self.cw, self.ch, w, h, n, crate::palette::MAX_VIS)
    }

    // Oscurece toda la ventana (el "scrim" del mockup: rgba(8,9,11,.55)) bajo un recuadro flotante.
    fn velo(&self, buf: &mut [u32], claro: bool) {
        let (c, t) = if claro { (0x20222a, 35) } else { (0x08090b, 55) };
        let k = |s: u32| ((c >> s) & 255) * t;
        let (r, g, b) = (k(16), k(8), k(0));
        for p in buf.iter_mut() {
            *p = ((((*p >> 16) & 255) * (100 - t) + r) / 100) << 16 | ((((*p >> 8) & 255) * (100 - t) + g) / 100) << 8 | (((*p & 255) * (100 - t) + b) / 100);
        }
    }

    // Caja de la barra de búsqueda (⌘F): arriba a la derecha del panel. 35 celdas: ⌕ consulta(18) cuenta(9) ↑↓ ×.
    pub fn busq_caja(&self, r: &Rect) -> (usize, usize, usize, usize) {
        let w = 35 * self.cw + self.ch;
        let m = (8.0 * self.escala).round() as usize;
        ((r.x + r.w).saturating_sub(w + m).max(r.x), r.y + m, w, self.ch * 7 / 4)
    }

    pub fn draw_busqueda(&mut self, buf: &mut [u32], width: usize, r: Rect, v: &crate::search::Vista) {
        let t = self.tonos();
        let (x, y, w, h) = self.busq_caja(&r);
        caja_redonda(buf, width, (x, y, w, h), self.radio, t.anillo, t.caja);
        let (cw, ch) = (self.cw, self.ch);
        let (tx, ty) = (x + ch / 2, y + (h - ch) / 2);
        let mut cel = vec![('⌕', 0, self.accent), ('↑', 31, t.tenue), ('↓', 32, t.tenue), ('×', 34, t.tenue)];
        let q: Vec<char> = v.consulta.chars().collect();
        let q = &q[q.len().saturating_sub(17)..];
        for (k, &c) in q.iter().enumerate() {
            cel.push((c, 2 + k, t.txt));
        }
        rect(buf, width, (tx + (2 + q.len()) * cw, ty, ((1.5 * self.escala).round() as usize).max(1), ch), self.accent);
        let cuenta: Vec<char> = v.cuenta.chars().collect();
        for (k, &c) in cuenta.iter().take(9).enumerate() {
            cel.push((c, 30 - cuenta.len().min(9) + k, if v.sin { crate::overlay::ROJO } else { t.tenue }));
        }
        for (c, col, fg) in cel {
            self.draw_glyph(buf, width, c, (tx + col * cw, ty, 1), (fg, t.caja));
        }
    }

    // Recuadro de lista del mockup (paleta ⌘P y launcher ⌘O): velo, caja redonda, cabecera "› consulta", filas con etiqueta,
    // coincidencias en acento (negrita falsa: el glifo dos veces con 1 px de desfase) y pie con atajos.
    // `cab` = (texto, es_marcador, con_cursor); `pie` = (atajos a la izquierda, texto a la derecha).
    // shortcut: sin sombra suave (la CPU no la hace barata) y sin fuente proporcional/negrita real; subir si se añade una segunda fuente.
    pub(crate) fn dibujar_lista(&mut self, buf: &mut [u32], width: usize, l: &PalLayout, cab: (&str, bool, bool), pie: (&str, &str), filas: &[FilaV]) {
        let t = self.tonos();
        self.velo(buf, t.claro);
        caja_redonda(buf, width, (l.x, l.y, l.w, l.h), self.radio, t.anillo, t.caja);
        let (cw, ch) = (self.cw, self.ch);
        let (pl, qh) = (ch * 4 / 5, l.items_y - l.y); // margen lateral ≈16 px lógicos
        let (tx, ty) = (l.x + pl, l.y + (qh - ch) / 2);
        self.draw_glyph(buf, width, '›', (tx, ty, 1), (self.accent, t.caja));
        let hx = tx + 2 * cw;
        let texto: Vec<char> = cab.0.chars().collect();
        let texto = &texto[texto.len().saturating_sub((l.w.saturating_sub(2 * pl) / cw).saturating_sub(3))..];
        for (k, &c) in texto.iter().enumerate() {
            use crate::overlay::{AMARILLO, ROJO, VERDE};
            let fg = match c { '✓' => VERDE, '✗' => ROJO, '●' => AMARILLO, _ if cab.1 => t.tenue, _ => t.txt };
            self.draw_glyph(buf, width, c, (hx + k * cw, ty, 1), (fg, t.caja));
        }
        if cab.2 {
            let cx = hx + if cab.1 { 0 } else { texto.len() * cw };
            rect(buf, width, (cx, ty, ((1.5 * self.escala).round() as usize).max(1), ch), self.accent);
        }
        rect(buf, width, (l.x + 1, l.items_y - 1, l.w - 2, 1), t.sep);
        let tagw = if filas.iter().any(|f| !f.tag.is_empty()) { 9 * cw } else { 0 };
        if filas.is_empty() {
            self.linea("No matches", buf, width, (tx, l.items_y + (l.rh - ch) / 2), (t.tenue, t.caja));
        }
        for (i, f) in filas.iter().enumerate() {
            let y = l.items_y + i * l.rh;
            let bg = if f.sel { t.sel } else { t.caja };
            if f.sel {
                rect(buf, width, (l.x + 1, y, l.w - 2, l.rh), bg);
            }
            let ry = y + (l.rh - ch) / 2;
            self.linea(&f.tag.to_uppercase(), buf, width, (tx, ry), (t.tenue, bg));
            let max = (l.w.saturating_sub(2 * pl + tagw) / cw).saturating_sub(f.hint.chars().count() + 1);
            for (k, c) in f.label.chars().take(max).enumerate() {
                let (x, marca) = (tx + tagw + k * cw, f.marcas.contains(&k));
                let fg = match f.color {
                    Some(col) if k == 0 && "✓✗●–".contains(c) => col,
                    _ if marca => self.accent,
                    _ => t.txt,
                };
                self.draw_glyph(buf, width, c, (x, ry, 1), (fg, bg));
                if marca {
                    self.draw_glyph(buf, width, c, (x + 1, ry, 1), (self.accent, bg));
                }
            }
            let hint_x = (l.x + l.w).saturating_sub(pl + f.hint.chars().count() * cw);
            match (f.color, f.hint.chars().next()) {
                (Some(col), Some(m)) if "✓✗●–".contains(m) => {
                    self.draw_glyph(buf, width, m, (hint_x, ry, 1), (col, bg));
                    let resto = &f.hint[m.len_utf8()..];
                    self.linea(resto, buf, width, (hint_x + cw, ry), (t.pista, bg));
                }
                _ => self.linea(f.hint, buf, width, (hint_x, ry), (t.pista, bg)),
            }
        }
        // pie: atajos
        let (py, pie_h) = (l.y + l.h - ch * 3 / 2, ch * 3 / 2);
        rect(buf, width, (l.x + 1, py, l.w - 2, 1), t.sep);
        let fy = py + (pie_h - ch) / 2;
        self.linea(pie.0, buf, width, (tx, fy), (t.tenue, t.caja));
        self.linea(pie.1, buf, width, ((l.x + l.w).saturating_sub(pl + pie.1.chars().count() * cw), fy), (t.tenue, t.caja));
    }

    pub fn draw_palette(&mut self, buf: &mut [u32], width: usize, height: usize, p: &crate::palette::Palette) {
        let l = self.pal_layout(width, height, p.filtered.len());
        p.vis.set(l.vis);
        let items: Vec<_> = (p.scroll..p.filtered.len()).take(l.vis).map(|i| (i, p.item(i))).collect();
        let filas: Vec<FilaV> = items
            .iter()
            .map(|(i, it)| FilaV { tag: match (&it.kind, it.hint) { (crate::palette::Kind::Cmd, "project") => "project", (crate::palette::Kind::Cmd, _) => "history", _ => "action" }, label: &it.label, hint: if it.hint == "project" { "" } else { it.hint }, color: None, marcas: &p.filtered[*i].1, sel: *i == p.selected })
            .collect();
        let cab = if p.query.is_empty() { ("Type to search commands…", true, true) } else { (p.query.as_str(), false, true) };
        self.dibujar_lista(buf, width, &l, cab, ("↑↓ move   enter insert   ⌘enter run   esc close", "⌘P"), &filas);
    }
}

const IA_FILAS: usize = 8; // líneas de respuesta visibles

impl Font {
    fn texto(&mut self, buf: &mut [u32], width: usize, t: &str, (x, y): (usize, usize), max: usize, colors: (u32, u32)) {
        for (k, c) in t.chars().take(max).enumerate() {
            self.draw_glyph(buf, width, c, (x + k * self.cw, y, 1), colors);
        }
    }

    fn linea(&mut self, t: &str, buf: &mut [u32], width: usize, pos: (usize, usize), colors: (u32, u32)) {
        self.texto(buf, width, t, pos, usize::MAX, colors);
    }

    // Panel de IA abajo (mismo estilo que la paleta): consulta, estado, respuesta con scroll y comando sugerido.
    pub fn draw_ai(&mut self, buf: &mut [u32], width: usize, height: usize, p: &mut crate::aipanel::Panel) {
        use crate::ai::{AiKind, AiStatus};
        let t = self.tonos();
        let (claro, caja, borde, txt, tenue, acento, sel) = (t.claro, t.caja, t.anillo, t.txt, t.tenue, self.accent, t.sel);
        let rojo = if claro { 0xcf222e } else { 0xf26d78 };
        let rect = |buf: &mut [u32], x: usize, y: usize, w: usize, h: usize, c: u32| {
            for row in buf.chunks_mut(width).skip(y).take(h) {
                if let Some(px) = row.get_mut(x.min(width)..(x + w).min(width)) {
                    px.fill(c);
                }
            }
        };
        let (bw, rh) = ((width * 6 / 10).max(self.cw * 30).min(width), self.ch + 6);
        let cols = bw.saturating_sub(24) / self.cw;
        let (status, error) = (p.snap.status.clone(), matches!(p.snap.status, AiStatus::Error(_)));
        let cuerpo = match &status {
            AiStatus::NoKey => crate::aipanel::AYUDA_SIN_CLAVE.to_string(),
            AiStatus::Error(e) => e.clone(),
            _ => p.snap.text.clone(),
        };
        let lineas = crate::aipanel::envolver(&cuerpo, cols);
        let vis = lineas.len().min(IA_FILAS.min(height.saturating_sub(self.ch * 6) / rh));
        p.scroll = p.scroll.min(lineas.len() - vis);
        let cmd = p.snap.command.clone().filter(|c| !c.is_empty());
        let (qh, extra) = (rh + 6, if cmd.is_some() { 2 * rh } else { 0 });
        let (bh, x) = (qh + rh + vis * rh + extra + 6, (width - bw) / 2);
        let y = height.saturating_sub(bh + self.ch);
        caja_redonda(buf, width, (x, y, bw, bh), self.radio, borde, caja);
        let tx = x + 12;
        // consulta (modo Command) o título (modo Explain)
        let ty = y + 6;
        if p.kind == AiKind::Explain {
            self.texto(buf, width, "Explain last command", (tx, ty), cols, (acento, caja));
        } else {
            let q: Vec<char> = p.query.chars().collect();
            let q: String = q[q.len().saturating_sub(cols.saturating_sub(3))..].iter().collect();
            if q.is_empty() {
                self.texto(buf, width, "Describe what you want to do…", (tx, ty), cols, (tenue, caja));
            }
            self.texto(buf, width, &q, (tx, ty), cols, (txt, caja));
            rect(buf, tx + q.chars().count() * self.cw, ty, 2, self.ch, txt); // cursor
        }
        rect(buf, x + 1, y + qh - 3, bw - 2, 1, borde);
        // estado
        let pts = ".".repeat((p.t0.elapsed().as_millis() / 300 % 4) as usize);
        let (st, col) = match &status {
            AiStatus::Thinking => (format!("Thinking{pts}"), tenue),
            AiStatus::Idle if p.asked => (format!("Thinking{pts}"), tenue),
            AiStatus::Streaming => (format!("Streaming{pts}"), tenue),
            AiStatus::NoKey => ("No API key".to_string(), rojo),
            AiStatus::Error(_) => ("Error".to_string(), rojo),
            AiStatus::Done if lineas.len() > vis => ("Done · ↑/↓ scroll".to_string(), tenue),
            _ => (String::new(), tenue),
        };
        self.texto(buf, width, &st, (tx, y + qh + 3), cols, (col, caja));
        // respuesta
        for (i, l) in lineas.iter().skip(p.scroll).take(vis).enumerate() {
            let c = if error || status == AiStatus::NoKey { rojo } else { txt };
            self.texto(buf, width, l, (tx, y + qh + rh + i * rh + 3), cols, (c, caja));
        }
        // comando sugerido
        if let Some(c) = cmd {
            let cy = y + qh + rh + vis * rh;
            rect(buf, x + 1, cy, bw - 2, rh, sel);
            let primera = c.lines().next().unwrap_or("");
            let corto = if primera.chars().count() > cols || c.lines().count() > 1 { format!("{}…", primera.chars().take(cols.saturating_sub(1)).collect::<String>()) } else { primera.to_string() };
            self.texto(buf, width, &corto, (tx, cy + 3), cols, (acento, sel));
            self.texto(buf, width, "Enter insert · Cmd+Enter run · Esc close", (tx, cy + rh + 3), cols, (tenue, caja));
        }
    }
}

// Rectángulo relleno recortado al buffer.
fn rect(buf: &mut [u32], width: usize, (x, y, w, h): (usize, usize, usize, usize), c: u32) {
    for row in buf.chunks_mut(width).skip(y).take(h) {
        if let Some(px) = row.get_mut(x.min(width)..(x + w).min(width)) {
            px.fill(c);
        }
    }
}

// Caja con borde de 1 px y esquinas redondeadas de radio `radio`, suavizadas por cobertura (distancia con signo al rectángulo redondeado).
// Fuera de la caja no se toca nada: la esquina deja ver lo de debajo.
pub(crate) fn caja_redonda(buf: &mut [u32], width: usize, (x, y, w, h): (usize, usize, usize, usize), radio: usize, borde: u32, relleno: u32) {
    let r = (radio as f32).min(w.min(h) as f32 / 2.0);
    let (hx, hy) = (w as f32 / 2.0 - r, h as f32 / 2.0 - r);
    for (j, row) in buf.chunks_mut(width).skip(y).take(h).enumerate() {
        for i in 0..w {
            let Some(p) = row.get_mut(x + i) else { break };
            let (dx, dy) = ((i as f32 + 0.5 - w as f32 / 2.0).abs() - hx, (j as f32 + 0.5 - h as f32 / 2.0).abs() - hy);
            let d = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r; // <0 dentro
            let cob = |d: f32| ((0.5 - d).clamp(0.0, 1.0) * 100.0).round() as u32;
            let (fuera, dentro) = (cob(d), cob(d + 1.0));
            if fuera > 0 {
                *p = mezcla(*p, borde, fuera);
                *p = mezcla(*p, relleno, dentro);
            }
        }
    }
}

// Qué se pinta en la línea de estado (el texto ya viene armado desde App).
pub struct Estado<'a> {
    pub git: &'a str,
    pub diff: (u32, u32, u32), // líneas añadidas (+, amarillo), quitadas (-, rojo) y archivos sin seguimiento (?)
    pub cwd: &'a str,
    pub salida: Option<i32>, // código de salida del último comando del panel con foco
    pub hora: &'a str,
    pub aviso: Option<(&'a str, bool)>, // mensaje temporal y si es un error (rojo) o una confirmación (acento)
}

// Texto git de la línea de estado: "main ↑2 ↓1" (solo lo que no es cero); los conteos +/-/? van aparte, en color.
pub fn git_texto(g: &crate::session::GitInfo) -> String {
    let mut t = g.branch.clone();
    if g.ahead > 0 { t += &format!(" ↑{}", g.ahead) }
    if g.behind > 0 { t += &format!(" ↓{}", g.behind) }
    t
}

// Carpeta con ~ por $HOME, recortada por la izquierda ("…/a/b") si pasa de `max` caracteres.
pub fn cwd_corto(cwd: &str, home: &str, max: usize) -> String {
    let t = match cwd.strip_prefix(home) {
        Some(r) if !home.is_empty() && (r.is_empty() || r.starts_with('/')) => format!("~{r}"),
        _ => cwd.to_string(),
    };
    let n = t.chars().count();
    if n <= max { t } else { format!("…{}", t.chars().skip(n + 1 - max.max(1)).collect::<String>()) }
}

impl Font {
    fn texto_px(&mut self, buf: &mut [u32], width: usize, t: &str, (mut x, y): (usize, usize), colors: (u32, u32)) -> usize {
        use unicode_width::UnicodeWidthChar;
        for c in t.chars() {
            let w = c.width().unwrap_or(0);
            if w > 0 {
                self.draw_glyph(buf, width, c, (x, y, w), colors);
                x += w * self.cw;
            }
        }
        x
    }

    // Barra de pestañas (franja 0..alto): sin traffic lights a la izquierda (`izq` px), etiquetas planas,
    // la activa con texto claro y subrayado de acento a todo lo ancho de la pestaña, "×" en todas y "+" al final.
    // shortcut: pestañas de ancho igual (no al del texto) y fuente monoespaciada; subir si tabbar::hit pasa a recibir los anchos.
    pub fn draw_tabbar(&mut self, buf: &mut [u32], width: usize, (alto, izq): (usize, usize), (titulos, atencion): (&[String], &[bool]), activa: usize, hover: Option<usize>) {
        let t = self.tonos();
        let esc = self.escala;
        let px = |v: f64| (v * esc).round() as usize;
        rect(buf, width, (0, 0, width, alto), self.bg);
        let tw = crate::tabbar::ancho_tab(width.saturating_sub(izq + crate::tabbar::MAS * self.cw), titulos.len(), self.cw);
        let ty = alto.saturating_sub(self.ch) / 2;
        let (grosor, pad) = (px(2.0), px(14.0));
        for (i, titulo) in titulos.iter().enumerate() {
            let x = izq + i * tw;
            let fg = if i == activa { t.txt } else if hover == Some(i) { mezcla(self.bg, if t.claro { 0 } else { 0xffffff }, 65) } else { t.tenue };
            let punto = atencion.get(i).copied().unwrap_or(false); // la pestaña pidió atención (Claude terminó / pregunta)
            let max = (tw.saturating_sub(pad + crate::tabbar::CERRAR * self.cw + px(8.0)) / self.cw).saturating_sub(usize::from(punto));
            let etiqueta = crate::tabbar::truncar(titulo, max);
            self.texto_px(buf, width, &etiqueta, (x + pad, ty), (fg, self.bg));
            if i == activa {
                rect(buf, width, (x, alto.saturating_sub(grosor + 1), tw, grosor), self.accent);
            }
            if punto {
                self.draw_glyph(buf, width, '●', (x + tw - (crate::tabbar::CERRAR + 1) * self.cw, ty, 1), (0xe5c07b, self.bg));
            }
            self.draw_glyph(buf, width, '×', (x + tw - crate::tabbar::CERRAR * self.cw, ty, 1), (t.tenue, self.bg));
        }
        self.draw_glyph(buf, width, '+', (izq + titulos.len() * tw + self.cw, ty, 1), (t.tenue, self.bg));
        rect(buf, width, (0, alto.saturating_sub(1), width, 1), t.borde); // línea inferior de la barra
    }

    // Línea de estado (franja y..y+alto, color de chrome): "⎇ rama", cambios y carpeta a la izquierda; salida y hora a la derecha.
    pub fn draw_status(&mut self, buf: &mut [u32], width: usize, (y, alto): (usize, usize), e: &Estado) {
        let t = self.tonos();
        let esc = self.escala;
        let px = |v: f64| (v * esc).round() as usize;
        let (pad, sep) = (px(14.0), px(16.0)); // margen lateral y hueco entre segmentos, como en el mockup
        let (claro, tenue) = (t.claro, t.tenue);
        let rojo = if claro { 0xcf222e } else { 0xf26d78 };
        rect(buf, width, (0, y, width, alto), t.chrome);
        let ty = y + alto.saturating_sub(self.ch) / 2;
        // derecha: hora y, a su izquierda, el código de salida
        let hx = (width.saturating_sub(pad)).saturating_sub(e.hora.chars().count() * self.cw);
        self.texto_px(buf, width, e.hora, (hx, ty), (tenue, t.chrome));
        let mut limite = hx;
        if let Some(c) = e.salida {
            let s = if c == 0 { "ok".to_string() } else { format!("exit {c}") };
            let x = hx.saturating_sub(sep + s.chars().count() * self.cw);
            self.texto_px(buf, width, &s, (x, ty), (if c == 0 { tenue } else { rojo }, t.chrome));
            limite = x;
        }
        // izquierda: git (acento) y carpeta, recortada para no pisar lo de la derecha
        let mut x = pad;
        let cabe = |x: usize, cw: usize| limite.saturating_sub(x + sep) / cw;
        // un aviso (config recargada o con errores) ocupa el sitio de git y carpeta
        if let Some((m, error)) = e.aviso {
            let m: String = m.chars().take(cabe(x, self.cw)).collect();
            self.texto_px(buf, width, &m, (x, ty), (if error { rojo } else { self.accent }, t.chrome));
            return;
        }
        if !e.git.is_empty() {
            let g: String = format!("⎇ {}", e.git).chars().take(cabe(x, self.cw)).collect();
            x = self.texto_px(buf, width, &g, (x, ty), (self.accent, t.chrome));
            let (amarillo, rojo_diff) = if claro { (0x986801, 0xcf222e) } else { (0xe5c07b, 0xf26d78) };
            for (n, pref, c) in [(e.diff.0, '+', amarillo), (e.diff.1, '-', rojo_diff), (e.diff.2, '?', tenue)] {
                if n > 0 {
                    x = self.texto_px(buf, width, &format!(" {pref}{n}"), (x, ty), (c, t.chrome));
                }
            }
            x += sep;
        }
        let home = std::env::var("HOME").unwrap_or_default();
        let c = cwd_corto(e.cwd, &home, cabe(x, self.cw));
        self.texto_px(buf, width, &c, (x, ty), (tenue, t.chrome));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Regresión: la celda SPACER no debe pintar su fondo encima de la mitad derecha del carácter ancho.
    #[test]
    fn estado_textos() {
        use crate::session::GitInfo;
        let g = GitInfo { branch: "main".into(), ahead: 2, behind: 0, staged: 1, dirty: 1, untracked: 1, added: 3, removed: 1 };
        assert_eq!(git_texto(&g), "main ↑2");
        assert_eq!(git_texto(&GitInfo { branch: "dev".into(), ..Default::default() }), "dev");
        assert_eq!(cwd_corto("/Users/a/dev/x", "/Users/a", 40), "~/dev/x");
        assert_eq!(cwd_corto("/Users/ab/x", "/Users/a", 40), "/Users/ab/x"); // el prefijo debe terminar en `/`
        assert_eq!(cwd_corto("/Users/a", "/Users/a", 40), "~");
        assert_eq!(cwd_corto("/aaa/bbb/ccc", "/h", 6), "…b/ccc");
    }

    #[test]
    fn barra_y_estado_dibujan() {
        let mut f = Font::new("/System/Library/Fonts/Menlo.ttc", 0, 28.0);
        let (w, h) = (1200, 300);
        let mut buf = vec![0u32; w * h];
        f.draw_tabbar(&mut buf, w, (70, 156), (&["uno".into(), "dos".into()], &[false, true]), 0, None);
        assert!(buf[..156].iter().all(|&p| p == f.bg), "la zona de los semáforos queda vacía");
        assert!(buf[..70 * w].contains(&f.accent), "falta el subrayado de acento");
        assert!(buf[..70 * w].contains(&0xe5c07b), "falta el punto de atención");
        let e = Estado { git: "main ↑1", diff: (12, 4, 2), cwd: "/tmp", salida: Some(2), hora: "12:34", aviso: None };
        f.draw_status(&mut buf, w, (h - 48, 48), &e);
        assert!(buf[(h - 48) * w..].iter().any(|&p| p == f.accent), "falta el texto git");
        assert!(buf[(h - 48) * w..].iter().any(|&p| p == 0xf26d78), "falta el código de salida en rojo");
        assert!(buf[(h - 48) * w..].iter().any(|&p| p == 0xe5c07b), "falta el +N amarillo");
        assert!(buf[(h - 48) * w..].iter().any(|&p| p == 0xf26d78), "falta el -N rojo");
        // con aviso, el git desaparece y el texto sale en rojo
        let mut buf = vec![0u32; w * h];
        f.draw_status(&mut buf, w, (h - 48, 48), &Estado { aviso: Some(("unknown key `x`", true)), ..e });
        assert!(buf[(h - 48) * w..].iter().any(|&p| p == 0xf26d78) && !buf[(h - 48) * w..].iter().any(|&p| p == f.accent));
    }

    #[test]
    fn caja_redonda_suaviza_esquinas() {
        let (w, bg, borde, relleno) = (40, 0x101010, 0xffffff, 0x404040);
        let mut buf = vec![bg; w * 30];
        caja_redonda(&mut buf, w, (0, 0, 40, 30), 8, borde, relleno);
        assert_eq!(buf[0], bg, "la esquina no se pinta");
        assert_eq!(buf[15 * w + 20], relleno, "el centro es el relleno");
        assert_eq!(buf[15 * w], borde, "el borde recto es opaco");
        let arco = buf[2 * w + 2];
        assert!(arco != bg && arco != borde && arco != relleno, "el arco es una mezcla: {arco:06x}");
    }

    #[test]
    fn interlineado_centra_el_glifo() {
        let mut f = Font::new("/System/Library/Fonts/Menlo.ttc", 0, 28.0);
        let nat = f.ch;
        f.line_height = 1.5;
        f.set_px(28.0);
        assert_eq!(f.ch, (nat as f32 * 1.5).round() as usize);
        assert_eq!(f.ly, (f.ch - nat) / 2);
    }

    #[test]
    fn simbolos_de_claude_code_con_sf_mono() {
        let sf = "/System/Applications/Utilities/Terminal.app/Contents/Resources/Fonts/SF-Mono-Regular.otf";
        if !std::path::Path::new(sf).exists() {
            return;
        }
        let mut f = Font::new(sf, 0, 28.0);
        for c in "❯⏵⏸⏺✻✔⎿".chars() {
            assert!(!f.falta(c), "sin glifo para {c}");
        }
    }

    #[test]
    fn mezcla_porcentaje() {
        assert_eq!(mezcla(0xffffff, 0x000000, 0), 0xffffff);
        assert_eq!(mezcla(0xffffff, 0x000000, 40), 0x999999);
        assert_eq!(mezcla(0xff0000, 0x0000ff, 100), 0x0000ff);
    }

    // Regresión: fontdue dejaba que el cmap Mac Roman pisara a Unicode (é → È, ü → ¸, ñ → Ò, à → †).
    #[test]
    fn latin1_usa_cmap_unicode() {
        let mut p = vte::Parser::new();
        let mut g = Grid::new(8, 1);
        p.advance(&mut g, "éüñà".as_bytes());
        assert_eq!(g.cell_at(0, 0).ch, '\u{e9}'); // el parser entrega UTF-8 bien: la grilla guarda U+00E9
        let mut f = Font::new("/System/Library/Fonts/Menlo.ttc", 0, 28.0);
        for (c, mac) in [('é', 'È'), ('ü', '¸'), ('ñ', 'Ò'), ('à', '†')] {
            let (a, b) = (f.rasterizar(c), f.rasterizar(mac));
            assert!(!a.falta && (a.w, a.h, &a.bmp) != (b.w, b.h, &b.bmp), "{c} se dibujó como {mac}");
            let gi = f.font.glifo(c);
            let (_, bmp) = f.font.rasterize_indexed(gi, 28.0);
            assert_eq!(bmp, a.bmp);
        }
    }

    #[test]
    fn ancho_se_dibuja_completo() {
        let mut f = Font::new("/System/Library/Fonts/Menlo.ttc", 0, 28.0);
        let mut g = Grid::new(4, 1);
        let mut p = vte::Parser::new();
        p.advance(&mut g, "日".as_bytes());
        g.norm();
        let w = (f.cw * 4 + 2 * f.pad).max(1);
        let mut buf = vec![0u32; w * (f.ch + 2 * f.pad)];
        f.draw(&mut buf, w, Rect { x: 0, y: 0, w, h: f.ch + 2 * f.pad }, &g);
        let der = f.pad + f.cw + f.cw / 2; // columna dentro de la celda SPACER
        let hay = buf.chunks(w).any(|r| r[der..f.pad + 2 * f.cw].iter().any(|&px| px != f.bg));
        assert!(hay, "la mitad derecha del carácter ancho quedó tapada");
    }

    // Resaltado de búsqueda y barra: hay amarillo (coincidencias) y la barra dibuja su caja. DUMP_PPM=ruta vuelca el buffer para verlo.
    #[test]
    fn busqueda_resalta_y_dibuja_barra() {
        let mut f = Font::new("/System/Library/Fonts/Menlo.ttc", 0, 28.0);
        f.pad = 6;
        let r = Rect { x: 0, y: 0, w: f.cw * 60, h: f.ch * 8 };
        let mut buf = vec![0u32; r.w * r.h];
        let mut g = Grid::new(60, 8);
        let mut p = vte::Parser::new();
        p.advance(&mut g, "uno dos tres\r\nfoo bar foo\r\n世界 foo\r\n".as_bytes());
        g.norm();
        f.busq = vec![(0, 4, 7, false), (1, 0, 3, true)];
        f.draw(&mut buf, r.w, r, &g);
        assert!(buf.contains(&crate::overlay::AMARILLO), "falta la coincidencia actual");
        assert!(f.busq.len() == 2, "draw devuelve las coincidencias");
        f.draw_busqueda(&mut buf, r.w, r, &crate::search::Vista { consulta: "foo", cuenta: "2/3".into(), sin: false });
        let (x, y, w, h) = f.busq_caja(&r);
        assert!(x + w <= r.w && y + h <= r.h);
        assert!(buf.contains(&f.tonos().caja));
        if let Ok(ruta) = std::env::var("DUMP_PPM") {
            let mut o = format!("P6\n{} {}\n255\n", r.w, r.h).into_bytes();
            o.extend(buf.iter().flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8]));
            std::fs::write(ruta, o).unwrap();
        }
    }

    // Dos grillas en dos rects de un mismo buffer: nada se pinta fuera de su rect (aunque la grilla sea más grande que el rect).
    #[test]
    fn dibuja_solo_dentro_de_su_rect() {
        let mut f = Font::new("/System/Library/Fonts/Menlo.ttc", 0, 28.0);
        f.pad = 6;
        let (w, h) = (f.cw * 24, f.ch * 6);
        const NADA: u32 = 0x00ab_cdef;
        let (r1, r2) = (Rect { x: 10, y: 8, w: f.cw * 10, h: f.ch * 3 }, Rect { x: f.cw * 12, y: f.ch * 2, w: f.cw * 11, h: f.ch * 3 + 9 });
        let mut buf = vec![NADA; w * h];
        let mut p = vte::Parser::new();
        for (r, txt) in [(r1, "日本語 abcdefghijklmnop\r\nsegunda línea\r\n\x1b[7mXXXX\x1b[0m"), (r2, "#### ####\r\n######## ####")] {
            // la grilla tiene el doble de columnas que caben: lo que sobra debe recortarse
            let mut g = Grid::new(2 * r.w / f.cw, 6);
            p.advance(&mut g, txt.as_bytes());
            g.norm();
            f.draw(&mut buf, w, r, &g);
        }
        let dentro = |r: Rect, x: usize, y: usize| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
        for y in 0..h {
            for x in 0..w {
                if !dentro(r1, x, y) && !dentro(r2, x, y) {
                    assert_eq!(buf[y * w + x], NADA, "pixel fuera de los rects en ({x},{y})");
                }
            }
        }
        for r in [r1, r2] {
            let n = (r.y..r.y + r.h).flat_map(|y| (r.x..r.x + r.w).map(move |x| (x, y))).filter(|&(x, y)| buf[y * w + x] != f.bg).count();
            assert!(n > 20, "el rect {r:?} quedó vacío");
            assert_eq!(buf[r.y * w + r.x], f.bg, "el rect se rellena con el fondo");
        }
    }

    #[test]
    fn emoji_color_cache_y_clip() {
        let mut f = Font::new("/System/Library/Fonts/Menlo.ttc", 0, 28.0);
        let (w, h, rect) = (200, 100, Rect { x: 20, y: 10, w: 40, h: 30 });
        let mut buf = vec![0x112233u32; w * h];
        f.clip = Some(rect);
        // celda a medias dentro del rect: nada se pinta fuera
        assert!(f.draw_emoji(&mut buf, w, '🙂', false, (rect.x + 30, rect.y + 10, 2), 0x112233));
        assert!(buf.iter().enumerate().all(|(i, &p)| p == 0x112233 || (i % w >= 20 && i % w < 60 && i / w >= 10 && i / w < 40)));
        assert!(buf.iter().any(|&p| p != 0x112233), "no pintó nada");
        assert_eq!(f.emojis.len(), 1);
        assert!(f.draw_emoji(&mut buf, w, '🙂', false, (rect.x, rect.y, 2), 0x112233));
        assert_eq!(f.emojis.len(), 1, "segunda vez debe salir del caché");
        assert!(!f.draw_emoji(&mut buf, w, 'a', false, (0, 0, 1), 0)); // ASCII nunca entra
        f.set_px(20.0);
        assert!(f.emojis.is_empty());
    }

    #[test]
    fn simbolos_tienen_glifo() {
        let mut f = Font::new("/System/Library/Fonts/Menlo.ttc", 0, 28.0);
        for c in "✓★→日本語한국어".chars() {
            let g = f.rasterizar(c);
            assert!(g.bmp.iter().any(|&b| b > 0), "{c} sin cobertura");
        }
    }

    #[test]
    fn panel_ia_dibuja_sin_romper() {
        use crate::ai::{AiState, AiStatus};
        let mut f = Font::new("/System/Library/Fonts/Menlo.ttc", 0, 28.0);
        for (w, h) in [(1600, 1000), (200, 100)] {
            let mut buf = vec![f.bg; w * h];
            let mut p = crate::aipanel::Panel { open: true, scroll: 99, ..Default::default() };
            p.snap = AiState { status: AiStatus::NoKey, text: String::new(), command: Some("ls -la".into()) };
            f.draw_ai(&mut buf, w, h, &mut p);
            assert!(buf.iter().any(|&px| px != f.bg) || w < 300);
        }
    }
}

impl Font {
    // El hueco entre paneles se pinta entero del color de chrome (como el mockup); el divisor bajo el mouse (o arrastrándose) lleva una línea de acento de 2 px.
    pub fn draw_dividers(&self, buf: &mut [u32], width: usize, divs: &[(Vec<bool>, crate::layout::Dir, Rect)], hot: Option<&[bool]>) {
        let t = self.tonos();
        for (ruta, dir, g) in divs {
            let es_hot = hot == Some(ruta.as_slice());
            let (color, grosor) = if es_hot { (self.accent, 2) } else { (t.chrome, usize::MAX) };
            let l = match dir {
                crate::layout::Dir::Horizontal => Rect { x: g.x + g.w.saturating_sub(grosor) / 2, w: grosor.min(g.w), ..*g },
                crate::layout::Dir::Vertical => Rect { y: g.y + g.h.saturating_sub(grosor) / 2, h: grosor.min(g.h), ..*g },
            };
            for row in buf.chunks_mut(width).skip(l.y).take(l.h) {
                if let Some(px) = row.get_mut(l.x..(l.x + l.w).min(width)) {
                    px.fill(color);
                }
            }
        }
    }
}
