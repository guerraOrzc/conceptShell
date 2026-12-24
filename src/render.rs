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

// Fuentes de respaldo del sistema (símbolos, luego CJK). Las que no existan se saltan.
// Los emoji a color no pasan por aquí: los dibuja CoreText (emoji.rs) y quedan en `emojis`.
const RESPALDO: [(&str, u32); 4] = [
    ("/System/Library/Fonts/Apple Symbols.ttf", 0),
    ("/System/Library/Fonts/Supplemental/Arial Unicode.ttf", 0),
    ("/System/Library/Fonts/Hiragino Sans GB.ttc", 0),
    ("/System/Library/Fonts/CJKSymbolsFallback.ttc", 0),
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
    pub ch: usize, // alto de celda
    ascent: i32,
    pub pad: usize, // margen en píxeles alrededor de la grilla
    pub bg: u32,    // color de fondo del tema (también rellena el margen)
    clip: Option<Rect>, // mientras dibujamos un panel: nada se pinta fuera de este rectángulo
    emojis: HashMap<(char, usize), Option<Vec<u8>>>, // RGBA por (emoji, celdas de ancho); None = CoreText no lo tiene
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
        let mut f = Font { font, fallbacks: None, px, cw: 0, ch: 0, ascent: 0, pad: 0, bg: crate::grid::BG, clip: None, emojis: HashMap::new(), cache: HashMap::new() };
        f.set_px(px);
        f
    }

    // Cambia el tamaño (en píxeles físicos): recalcula la celda y vacía el caché de glifos.
    pub fn set_px(&mut self, px: f32) {
        let lm = self.font.horizontal_line_metrics(px).unwrap();
        self.px = px;
        self.cw = self.font.metrics('M', px).advance_width.round() as usize;
        self.ch = lm.new_line_size.ceil() as usize;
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
        for y in 0..grid.rows {
            for x in 0..grid.cols {
                let cell = grid.cell_at(x, y);
                let (mut fg, mut bg) = (cell.fg, cell.bg);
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
                if es_cursor && grid.focused && grid.blink_on {
                    (fg, bg) = (bg, fg); // el cursor es la celda con colores invertidos
                }
                if grid.dim > 0 {
                    fg = mezcla(fg, bg, grid.dim); // panel sin foco: texto hacia el fondo
                }
                let (ox, oy) = (rect.x + self.pad + x * self.cw, rect.y + self.pad + y * self.ch);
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
                        if i == 0 || i == self.ch - 1 { px.fill(fg) } else if let [a, .., b] = px { (*a, *b) = (fg, fg) }
                    }
                }
                if cell.attrs & UNDERLINE != 0 {
                    // línea de 1px cerca del fondo de la celda
                    if let Some(px) = buf.get_mut((oy + self.ch - 2) * width + ox..(oy + self.ch - 2) * width + (ox + self.cw).min(width)) {
                        px.fill(fg);
                    }
                }
            }
        }
        self.draw_blocks(buf, width, rect, grid);
        self.clip = None;
    }

    // Bloques de comandos: línea de 1px sobre el prompt y barra de 3px en el margen izquierdo (verde = 0, rojo = error, gris = corriendo).
    fn draw_blocks(&self, buf: &mut [u32], width: usize, rect: Rect, grid: &Grid) {
        let (top, pad) = (grid.abs_line(0), self.pad);
        let (rx1, ry1) = (rect.x + rect.w, rect.y + rect.h);
        let (x1, last) = (rect.x + pad.saturating_sub(1), grid.last_line());
        let x0 = x1.saturating_sub(3).max(rect.x);
        let sep = [16, 8, 0].iter().fold(0, |acc, &s| acc | ((((self.bg >> s) & 255) * 7 + 255) / 8) << s);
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
                None | Some(None) => 0x6e7681,
                Some(Some(0)) => 0x2ea043,
                Some(Some(_)) => 0xd13438,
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
    fn draw_glyph(&mut self, buf: &mut [u32], width: usize, c: char, pos: (usize, usize, usize), colors: (u32, u32)) {
        let ((ox, oy, celdas), (fg, _)) = (pos, colors);
        if !self.cache.contains_key(&c) {
            let g = self.rasterizar(c);
            self.cache.insert(c, g);
        }
        let m = &self.cache[&c];
        let ox = if celdas > 1 { ox as i32 + ((celdas * self.cw) as f32 - m.adv).max(0.0) as i32 / 2 } else { ox as i32 };
        let top = oy as i32 + self.ascent - m.ymin - m.h as i32;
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

fn mezcla(a: u32, b: u32, t: u32) -> u32 {
    [16, 8, 0].iter().fold(0, |acc, &s| acc | ((((a >> s) & 255) * (100 - t) + ((b >> s) & 255) * t) / 100) << s)
}

impl Font {
    pub fn pal_layout(&self, w: usize, h: usize, n: usize) -> PalLayout {
        let bw = (w * 6 / 10).max(self.cw * 30).min(w);
        let (rh, y) = (self.ch + 6, h / 10);
        let qh = rh + 6;
        let vis = n.clamp(1, crate::palette::MAX_VIS).min(h.saturating_sub(y + qh) / rh).max(1);
        PalLayout { x: (w - bw) / 2, y, w: bw, h: qh + vis * rh + 4, rh, items_y: y + qh, vis }
    }

    // Recuadro centrado arriba: consulta con cursor, resultados con coincidencias resaltadas y atajo a la derecha.
    pub fn draw_palette(&mut self, buf: &mut [u32], width: usize, height: usize, p: &crate::palette::Palette) {
        let l = self.pal_layout(width, height, p.filtered.len());
        let claro = ((self.bg >> 16) & 255) * 3 + ((self.bg >> 8) & 255) * 6 + (self.bg & 255) > 1275; // tema claro
        let polo = if claro { 0 } else { 0xffffff };
        let (caja, borde, sel) = (mezcla(self.bg, polo, 8), mezcla(self.bg, polo, 35), mezcla(self.bg, polo, 20));
        let (txt, tenue, acento) = (mezcla(self.bg, polo, 90), mezcla(self.bg, polo, 50), if claro { 0x0969da } else { 0x58a6ff });
        let mut rect = |x: usize, y: usize, w: usize, h: usize, c: u32| {
            for row in buf.chunks_mut(width).skip(y).take(h) {
                if let Some(px) = row.get_mut(x.min(width)..(x + w).min(width)) {
                    px.fill(c);
                }
            }
        };
        rect(l.x, l.y, l.w, l.h, borde);
        rect(l.x + 1, l.y + 1, l.w - 2, l.h - 2, caja);
        let cols = (l.w.saturating_sub(24)) / self.cw;
        // consulta
        let ty = l.y + 3 + 3;
        let q: Vec<char> = p.query.chars().collect();
        let q = &q[q.len().saturating_sub(cols.saturating_sub(3))..];
        let (mut x, tx) = (l.x + 12, l.x + 12);
        for &c in q {
            self.draw_glyph(buf, width, c, (x, ty, 1), (txt, caja));
            x += self.cw;
        }
        if q.is_empty() {
            for (i, c) in "Type to search commands…".chars().enumerate() {
                self.draw_glyph(buf, width, c, (tx + i * self.cw, ty, 1), (tenue, caja));
            }
        }
        for row in buf.chunks_mut(width).skip(ty).take(self.ch) {
            if let Some(px) = row.get_mut(x.min(width)..(x + 2).min(width)) {
                px.fill(txt); // cursor
            }
        }
        for row in buf.chunks_mut(width).skip(l.items_y - 3).take(1) {
            if let Some(px) = row.get_mut((l.x + 1).min(width)..(l.x + l.w - 1).min(width)) {
                px.fill(borde);
            }
        }
        // resultados
        if p.filtered.is_empty() {
            for (i, c) in "No matches".chars().enumerate() {
                self.draw_glyph(buf, width, c, (tx + i * self.cw, l.items_y + 3, 1), (tenue, caja));
            }
        }
        for (fila, i) in (p.scroll..p.filtered.len()).take(l.vis).enumerate() {
            let y = l.items_y + fila * l.rh;
            let bg = if i == p.selected { sel } else { caja };
            if i == p.selected {
                let mut r2 = |x: usize, w: usize| {
                    for row in buf.chunks_mut(width).skip(y).take(l.rh) {
                        if let Some(px) = row.get_mut(x.min(width)..(x + w).min(width)) {
                            px.fill(bg);
                        }
                    }
                };
                r2(l.x + 1, l.w - 2);
            }
            let it = p.item(i);
            let hint: Vec<char> = it.hint.chars().collect();
            let max = ((l.w.saturating_sub(24)) / self.cw).saturating_sub(hint.len() + 1);
            for (k, c) in it.label.chars().take(max).enumerate() {
                let fg = if p.filtered[i].1.contains(&k) { acento } else { txt };
                self.draw_glyph(buf, width, c, (tx + k * self.cw, y + 3, 1), (fg, bg));
            }
            let hx = l.x + l.w - 12 - hint.len() * self.cw;
            for (k, &c) in hint.iter().enumerate() {
                self.draw_glyph(buf, width, c, (hx + k * self.cw, y + 3, 1), (tenue, bg));
            }
        }
    }
}

const IA_FILAS: usize = 8; // líneas de respuesta visibles

impl Font {
    fn texto(&mut self, buf: &mut [u32], width: usize, t: &str, (x, y): (usize, usize), max: usize, colors: (u32, u32)) {
        for (k, c) in t.chars().take(max).enumerate() {
            self.draw_glyph(buf, width, c, (x + k * self.cw, y, 1), colors);
        }
    }

    // Panel de IA abajo (mismo estilo que la paleta): consulta, estado, respuesta con scroll y comando sugerido.
    pub fn draw_ai(&mut self, buf: &mut [u32], width: usize, height: usize, p: &mut crate::aipanel::Panel) {
        use crate::ai::{AiKind, AiStatus};
        let claro = ((self.bg >> 16) & 255) * 3 + ((self.bg >> 8) & 255) * 6 + (self.bg & 255) > 1275;
        let polo = if claro { 0 } else { 0xffffff };
        let (caja, borde, sel) = (mezcla(self.bg, polo, 8), mezcla(self.bg, polo, 35), mezcla(self.bg, polo, 20));
        let (txt, tenue, acento) = (mezcla(self.bg, polo, 90), mezcla(self.bg, polo, 50), if claro { 0x0969da } else { 0x58a6ff });
        let rojo = if claro { 0xcf222e } else { 0xff7b72 };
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
        rect(buf, x, y, bw, bh, borde);
        rect(buf, x + 1, y + 1, bw - 2, bh - 2, caja);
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
            AiStatus::NoKey => ("No credentials".to_string(), rojo),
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

// Barra de pestañas (franja 0..alto arriba): una pestaña por título, la activa resaltada, "×" en la activa o bajo el mouse.
impl Font {
    pub fn draw_tabbar(&mut self, buf: &mut [u32], width: usize, alto: usize, titulos: &[String], activa: usize, hover: Option<usize>) {
        use unicode_width::UnicodeWidthChar;
        let claro = ((self.bg >> 16) & 255) * 3 + ((self.bg >> 8) & 255) * 6 + (self.bg & 255) > 1275;
        let polo = if claro { 0 } else { 0xffffff };
        let (fondo_act, borde, txt, tenue) = (mezcla(self.bg, polo, 12), mezcla(self.bg, polo, 20), mezcla(self.bg, polo, 90), mezcla(self.bg, polo, 50));
        fn rect(buf: &mut [u32], width: usize, x: usize, y: usize, w: usize, h: usize, c: u32) {
            for row in buf.chunks_mut(width).skip(y).take(h) {
                if let Some(px) = row.get_mut(x.min(width)..(x + w).min(width)) {
                    px.fill(c);
                }
            }
        }
        let n = titulos.len();
        let tw = crate::tabbar::ancho_tab(width, n, self.cw);
        let ty = alto.saturating_sub(self.ch) / 2;
        for (i, t) in titulos.iter().enumerate() {
            let x = i * tw;
            let (fondo, fg) = if i == activa { (fondo_act, txt) } else { (self.bg, tenue) };
            rect(buf, width, x, 0, tw, alto, fondo);
            if i > 0 {
                rect(buf, width, x, 0, 1, alto, borde); // separador entre pestañas
            }
            let max = (tw / self.cw).saturating_sub(crate::tabbar::CERRAR + 1);
            let mut cx = x + self.cw;
            for c in crate::tabbar::truncar(t, max).chars() {
                let w = c.width().unwrap_or(0);
                if w > 0 {
                    self.draw_glyph(buf, width, c, (cx, ty, w), (fg, fondo));
                    cx += w * self.cw;
                }
            }
            if i == activa || hover == Some(i) {
                let ex = x + tw - crate::tabbar::CERRAR * self.cw;
                self.draw_glyph(buf, width, '×', (ex, ty, 1), (fg, fondo));
            }
        }
        let alto_borde = alto.saturating_sub(1);
        for row in buf.chunks_mut(width).skip(alto_borde).take(1) {
            row.fill(borde); // línea inferior de la barra
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Regresión: la celda SPACER no debe pintar su fondo encima de la mitad derecha del carácter ancho.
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
    // Línea de 1 px centrada en el hueco de cada divisor; el que está bajo el mouse (o arrastrándose) se resalta.
    pub fn draw_dividers(&self, buf: &mut [u32], width: usize, divs: &[(Vec<bool>, crate::layout::Dir, Rect)], hot: Option<&[bool]>) {
        let claro = ((self.bg >> 16) & 255) * 3 + ((self.bg >> 8) & 255) * 6 + (self.bg & 255) > 1275;
        let polo = if claro { 0 } else { 0xffffff };
        for (ruta, dir, g) in divs {
            let es_hot = hot == Some(ruta.as_slice());
            let (color, grosor) = if es_hot { (if claro { 0x0969da } else { 0x58a6ff }, 2) } else { (mezcla(self.bg, polo, 18), 1) };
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
