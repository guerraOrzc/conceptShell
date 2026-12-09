use crate::grid::Grid;
use fontdue::{Font as Fd, FontSettings, Metrics};
use std::collections::HashMap;

pub struct Font {
    font: Fd,
    px: f32,
    pub cw: usize, // ancho de celda
    pub ch: usize, // alto de celda
    ascent: i32,
    cache: HashMap<char, (Metrics, Vec<u8>)>, // rasterizar es caro: lo hacemos una vez por letra
}

impl Font {
    pub fn new(px: f32) -> Font {
        let data = std::fs::read("/System/Library/Fonts/Menlo.ttc").expect("no encuentro Menlo");
        let font = Fd::from_bytes(data, FontSettings { collection_index: 0, scale: px, ..Default::default() }).unwrap();
        let lm = font.horizontal_line_metrics(px).unwrap();
        let cw = font.metrics('M', px).advance_width.round() as usize;
        Font { font, px, cw, ch: lm.new_line_size.ceil() as usize, ascent: lm.ascent.round() as i32, cache: HashMap::new() }
    }

    // Dibuja toda la grilla en `buf` (un píxel = 0x00RRGGBB).
    pub fn draw(&mut self, buf: &mut [u32], width: usize, grid: &Grid) {
        buf.fill(crate::grid::BG);
        for y in 0..grid.rows {
            for x in 0..grid.cols {
                let cell = grid.cells[y * grid.cols + x];
                let (mut fg, mut bg) = (cell.fg, cell.bg);
                if (x, y) == (grid.cx, grid.cy) {
                    (fg, bg) = (bg, fg); // el cursor es la celda con colores invertidos
                }
                let (ox, oy) = (x * self.cw, y * self.ch);
                for row in buf.chunks_mut(width).skip(oy).take(self.ch) {
                    if let Some(px) = row.get_mut(ox..(ox + self.cw).min(width)) {
                        px.fill(bg);
                    }
                }
                if cell.ch != ' ' {
                    self.draw_glyph(buf, width, cell.ch, ox, oy, fg, bg);
                }
            }
        }
    }

    fn draw_glyph(&mut self, buf: &mut [u32], width: usize, c: char, ox: usize, oy: usize, fg: u32, bg: u32) {
        let (font, px) = (&self.font, self.px);
        let (m, bitmap) = self.cache.entry(c).or_insert_with(|| font.rasterize(c, px));
        let top = oy as i32 + self.ascent - m.ymin - m.height as i32;
        for gy in 0..m.height {
            for gx in 0..m.width {
                let (x, y) = (ox as i32 + m.xmin + gx as i32, top + gy as i32);
                if x < 0 || y < 0 || x as usize >= width {
                    continue;
                }
                let a = bitmap[gy * m.width + gx] as u32;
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
