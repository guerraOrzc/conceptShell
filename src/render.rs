use crate::grid::{Grid, BOLD, COLORS, DIM, INVERSE, SPACER, UNDERLINE, WIDE};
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
}

// Fuentes de respaldo del sistema (símbolos, luego CJK). Las que no existan se saltan.
// shortcut: Apple Color Emoji es bitmap (sbix) y fontdue no lo rasteriza; los emoji salen monocromos
// si algún respaldo los tiene, y si no, como una caja hueca. Para emoji a color haría falta otro rasterizador.
const RESPALDO: [(&str, u32); 4] = [
    ("/System/Library/Fonts/Apple Symbols.ttf", 0),
    ("/System/Library/Fonts/Supplemental/Arial Unicode.ttf", 0),
    ("/System/Library/Fonts/Hiragino Sans GB.ttc", 0),
    ("/System/Library/Fonts/CJKSymbolsFallback.ttc", 0),
];

pub struct Font {
    font: Fd,
    fallbacks: Option<Vec<Fd>>, // se cargan la primera vez que falta un glifo
    px: f32,
    pub cw: usize, // ancho de celda
    pub ch: usize, // alto de celda
    ascent: i32,
    pub pad: usize, // margen en píxeles alrededor de la grilla
    pub bg: u32,    // color de fondo del tema (también rellena el margen)
    cache: HashMap<char, Glyph>, // rasterizar es caro: lo hacemos una vez por letra (así también se recuerda qué fuente la sirvió)
}

impl Font {
    pub fn new(path: &str, index: u32, px: f32) -> Font {
        let load = |path: &str, index: u32| {
            let data = std::fs::read(path).map_err(|e| e.to_string())?;
            Fd::from_bytes(data, FontSettings { collection_index: index, scale: px, ..Default::default() }).map_err(|e| e.to_string())
        };
        let font = load(path, index).unwrap_or_else(|e| {
            eprintln!("config: no pude cargar la fuente `{path}` ({e}); uso Menlo");
            load("/System/Library/Fonts/Menlo.ttc", 0).expect("no encuentro Menlo")
        });
        let mut f = Font { font, fallbacks: None, px, cw: 0, ch: 0, ascent: 0, pad: 0, bg: crate::grid::BG, cache: HashMap::new() };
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
    }

    fn rasterizar(&mut self, c: char) -> Glyph {
        let px = self.px;
        let fallbacks = self.fallbacks.get_or_insert_with(|| {
            RESPALDO
                .iter()
                .filter_map(|&(p, i)| {
                    let data = std::fs::read(p).ok()?;
                    Fd::from_bytes(data, FontSettings { collection_index: i, scale: px, ..Default::default() }).ok()
                })
                .collect()
        });
        let found = std::iter::once(&self.font).chain(fallbacks.iter()).find(|f| f.lookup_glyph_index(c) != 0);
        if let Some(f) = found {
            let (m, bmp) = f.rasterize(c, px);
            return Glyph { xmin: m.xmin, ymin: m.ymin, w: m.width, h: m.height, adv: m.advance_width, bmp };
        }
        // nadie la tiene: caja hueca
        let (w, h) = (self.cw.saturating_sub(2).max(3), (self.ch * 2 / 3).max(3));
        let bmp = (0..w * h).map(|i| if i < w || i >= w * (h - 1) || i % w == 0 || i % w == w - 1 { 255 } else { 0 }).collect();
        Glyph { xmin: 1, ymin: 0, w, h, adv: self.cw as f32, bmp }
    }

    // Dibuja toda la grilla en `buf` (un píxel = 0x00RRGGBB).
    pub fn draw(&mut self, buf: &mut [u32], width: usize, grid: &Grid) {
        buf.fill(self.bg);
        for y in 0..grid.rows {
            for x in 0..grid.cols {
                let cell = grid.cell_at(x, y);
                let (mut fg, mut bg) = (cell.fg, cell.bg);
                // negrita = variante brillante de los colores 0-7
                if let (true, Some(i)) = (cell.attrs & BOLD != 0, COLORS[..8].iter().position(|&c| c == fg)) {
                    fg = COLORS[i + 8];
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
                let (ox, oy) = (self.pad + x * self.cw, self.pad + y * self.ch);
                let celdas = if cell.attrs & WIDE != 0 { 2 } else { 1 };
                // la celda ancha pinta el fondo de sus 2 celdas; la SPACER no pinta nada (taparía la mitad derecha)
                if cell.attrs & SPACER == 0 {
                    for row in buf.chunks_mut(width).skip(oy).take(self.ch) {
                        if let Some(px) = row.get_mut(ox..(ox + celdas * self.cw).min(width)) {
                            px.fill(bg);
                        }
                    }
                }
                if cell.ch != ' ' && cell.attrs & SPACER == 0 {
                    self.draw_glyph(buf, width, cell.ch, (ox, oy, celdas), (fg, bg));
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
        self.draw_blocks(buf, width, grid);
    }

    // Bloques de comandos: línea de 1px sobre el prompt y barra de 3px en el margen izquierdo (verde = 0, rojo = error, gris = corriendo).
    fn draw_blocks(&self, buf: &mut [u32], width: usize, grid: &Grid) {
        let (top, pad) = (grid.abs_line(0), self.pad);
        let (x1, last) = (pad.saturating_sub(1), grid.last_line());
        let x0 = x1.saturating_sub(3);
        let sep = [16, 8, 0].iter().fold(0, |acc, &s| acc | ((((self.bg >> s) & 255) * 7 + 255) / 8) << s);
        let mut pintar = |y: usize, x: std::ops::Range<usize>, c: u32| {
            if let Some(px) = buf.get_mut(y * width + x.start.min(width)..y * width + x.end.min(width)) {
                px.fill(c);
            }
        };
        for b in grid.blocks() {
            if b.prompt >= top && b.prompt < top + grid.rows && b.prompt > 0 {
                pintar(pad + (b.prompt - top) * self.ch, pad..width.saturating_sub(pad), sep);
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
                    pintar(pad + (abs - top) * self.ch + py, x0..x1, color);
                }
            }
        }
    }

    // `pos` = (x, y, celdas de ancho): un carácter ancho se centra en 2 celdas.
    fn draw_glyph(&mut self, buf: &mut [u32], width: usize, c: char, pos: (usize, usize, usize), colors: (u32, u32)) {
        let ((ox, oy, celdas), (fg, bg)) = (pos, colors);
        if !self.cache.contains_key(&c) {
            let g = self.rasterizar(c);
            self.cache.insert(c, g);
        }
        let m = &self.cache[&c];
        let ox = if celdas > 1 { ox as i32 + ((celdas * self.cw) as f32 - m.adv).max(0.0) as i32 / 2 } else { ox as i32 };
        let top = oy as i32 + self.ascent - m.ymin - m.h as i32;
        for gy in 0..m.h {
            for gx in 0..m.w {
                let (x, y) = (ox + m.xmin + gx as i32, top + gy as i32);
                if x < 0 || y < 0 || x as usize >= width {
                    continue;
                }
                let a = m.bmp[gy * m.w + gx] as u32;
                if let Some(p) = buf.get_mut(y as usize * width + x as usize) {
                    // mezcla por canal: cobertura `a` de 0 a 255
                    *p = [16, 8, 0].iter().fold(0, |acc, &s| {
                        let (f, b) = ((fg >> s) & 255, (bg >> s) & 255);
                        acc | (((f * a + b * (255 - a)) / 255) << s)
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Regresión: la celda SPACER no debe pintar su fondo encima de la mitad derecha del carácter ancho.
    #[test]
    fn ancho_se_dibuja_completo() {
        let mut f = Font::new("/System/Library/Fonts/Menlo.ttc", 0, 28.0);
        let mut g = Grid::new(4, 1);
        let mut p = vte::Parser::new();
        p.advance(&mut g, "日".as_bytes());
        g.norm();
        let w = (f.cw * 4 + 2 * f.pad).max(1);
        let mut buf = vec![0u32; w * (f.ch + 2 * f.pad)];
        f.draw(&mut buf, w, &g);
        let der = f.pad + f.cw + f.cw / 2; // columna dentro de la celda SPACER
        let hay = buf.chunks(w).any(|r| r[der..f.pad + 2 * f.cw].iter().any(|&px| px != f.bg));
        assert!(hay, "la mitad derecha del carácter ancho quedó tapada");
    }

    #[test]
    fn simbolos_tienen_glifo() {
        let mut f = Font::new("/System/Library/Fonts/Menlo.ttc", 0, 28.0);
        for c in "✓★→日本語한국어".chars() {
            let g = f.rasterizar(c);
            assert!(g.bmp.iter().any(|&b| b > 0), "{c} sin cobertura");
        }
    }
}
