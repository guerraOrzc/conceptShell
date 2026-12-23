use vte::{Params, Perform};

pub const FG: u32 = 0xdddddd;
pub const BG: u32 = 0x0b2a4a;
// 8 colores normales + 8 brillantes
const COLORS: [u32; 16] = [
    0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5,
    0x666666, 0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xffffff,
];

#[derive(Clone, Copy, PartialEq)]
pub struct Cell {
    pub ch: char,
    pub fg: u32,
    pub bg: u32,
}
const BLANK: Cell = Cell { ch: ' ', fg: FG, bg: BG };

pub struct Grid {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
    pub cx: usize,
    pub cy: usize,
    fg: u32,
    bg: u32,
    prev: Vec<Cell>,          // las celdas de la última vez que dibujamos
    prev_cur: (usize, usize), // y dónde estaba el cursor
}

impl Grid {
    pub fn new(cols: usize, rows: usize) -> Grid {
        Grid { cols, rows, cells: vec![BLANK; cols * rows], cx: 0, cy: 0, fg: FG, bg: BG,  prev: vec![BLANK; cols * rows], prev_cur: (0, 0) }
    }
    
    // Filas (de texto) que cambiaron desde la última llamada. None = nada cambió.
    pub fn filas_sucias(&mut self) -> Option<std::ops::Range<usize>> {
        let cursor_movio = (self.cx, self.cy) != self.prev_cur;
        let mut sucias = (0..self.rows).filter(|&y| {
            let r = y * self.cols..(y + 1) * self.cols;
            self.cells[r.clone()] != self.prev[r] || (cursor_movio && (y == self.cy || y == self.prev_cur.1))
        });
        let primera = sucias.next()?;
        let ultima = sucias.last().unwrap_or(primera);
        self.prev.copy_from_slice(&self.cells);
        self.prev_cur = (self.cx, self.cy);
        Some(primera..ultima + 1)
    }

    // Cambia el tamaño conservando lo que quepa de arriba a la izquierda.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let mut new = Grid::new(cols, rows);
        for y in 0..rows.min(self.rows) {
            for x in 0..cols.min(self.cols) {
                new.cells[y * cols + x] = self.cells[y * self.cols + x];
            }
        }
        new.cx = self.cx.min(cols - 1);
        new.cy = self.cy.min(rows - 1);
        *self = new;
    }

    fn linefeed(&mut self) {
        if self.cy + 1 < self.rows {
            self.cy += 1;
        } else {
            // Última fila: subimos todo una fila y limpiamos la de abajo.
            self.cells.copy_within(self.cols.., 0);
            let start = self.cells.len() - self.cols;
            self.cells[start..].fill(BLANK);
        }
    }

    // Borra celdas [from, to) de la fila actual.
    fn clear_row(&mut self, from: usize, to: usize) {
        let i = self.cy * self.cols;
        self.cells[i + from..i + to].fill(BLANK);
    }
}

impl Perform for Grid {
    fn print(&mut self, c: char) {
        if self.cx >= self.cols {
            self.cx = 0;
            self.linefeed();
        }
        self.cells[self.cy * self.cols + self.cx] = Cell { ch: c, fg: self.fg, bg: self.bg };
        self.cx += 1;
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' => self.linefeed(),
            b'\r' => self.cx = 0,
            0x08 => self.cx = self.cx.saturating_sub(1),
            b'\t' => self.cx = ((self.cx / 8 + 1) * 8).min(self.cols - 1),
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, _: &[u8], _: bool, action: char) {
        let p: Vec<usize> = params.iter().map(|s| s[0] as usize).collect();
        // Primer número; 0 o ausente cuenta como `default`.
        let n = |default: usize| p.first().copied().filter(|&v| v != 0).unwrap_or(default);
        match action {
            'A' => self.cy = self.cy.saturating_sub(n(1)),
            'B' => self.cy = (self.cy + n(1)).min(self.rows - 1),
            'C' => self.cx = (self.cx + n(1)).min(self.cols - 1),
            'D' => self.cx = self.cx.saturating_sub(n(1)),
            'G' => self.cx = (n(1) - 1).min(self.cols - 1),
            'H' | 'f' => {
                self.cy = (n(1) - 1).min(self.rows - 1);
                self.cx = (p.get(1).copied().filter(|&v| v != 0).unwrap_or(1) - 1).min(self.cols - 1);
            }
            'J' => match p.first().copied().unwrap_or(0) {
                0 => {
                    self.clear_row(self.cx, self.cols);
                    let i = (self.cy + 1) * self.cols;
                    self.cells[i..].fill(BLANK);
                }
                _ => self.cells.fill(BLANK), // 2 (y 3): toda la pantalla
            },
            'K' => match p.first().copied().unwrap_or(0) {
                0 => self.clear_row(self.cx, self.cols),
                1 => self.clear_row(0, self.cx + 1),
                _ => self.clear_row(0, self.cols),
            },
            'P' => {
                // Borrar n caracteres y mover el resto a la izquierda (zsh lo usa al borrar)
                let n = n(1).min(self.cols - self.cx);
                let i = self.cy * self.cols;
                self.cells.copy_within(i + self.cx + n..i + self.cols, i + self.cx);
                self.clear_row(self.cols - n, self.cols);
            }
            'm' => self.sgr(&p),
            _ => {}
        }
    }
}

impl Grid {
    // Colores: 0 reinicia, 30-37/90-97 texto, 40-47/100-107 fondo.
    // shortcut: sin 256 colores ni truecolor (38;5;n), se ignoran.
    fn sgr(&mut self, p: &[usize]) {
        if p.is_empty() {
            (self.fg, self.bg) = (FG, BG);
        }
        for &v in p {
            match v {
                0 => (self.fg, self.bg) = (FG, BG),
                30..=37 => self.fg = COLORS[v - 30],
                90..=97 => self.fg = COLORS[v - 90 + 8],
                39 => self.fg = FG,
                40..=47 => self.bg = COLORS[v - 40],
                100..=107 => self.bg = COLORS[v - 100 + 8],
                49 => self.bg = BG,
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(g: &mut Grid, s: &str) {
        vte::Parser::new().advance(g, s.as_bytes());
    }
    fn row(g: &Grid, y: usize) -> String {
        let s: String = g.cells[y * g.cols..(y + 1) * g.cols].iter().map(|c| c.ch).collect();
        s.trim_end().to_string()
    }

    #[test]
    fn nueva_linea() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "hola\r\nmundo");
        assert_eq!((row(&g, 0).as_str(), row(&g, 1).as_str()), ("hola", "mundo"));
    }

    #[test]
    fn retroceso() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "abc\x08X");
        assert_eq!(row(&g, 0), "abX");
    }

    #[test]
    fn limpiar_pantalla() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "hola\r\nmundo\x1b[2J");
        assert!(g.cells.iter().all(|c| c.ch == ' '));
    }

    #[test]
    fn scroll() {
        let mut g = Grid::new(10, 2);
        feed(&mut g, "uno\r\ndos\r\ntres");
        assert_eq!((row(&g, 0).as_str(), row(&g, 1).as_str()), ("dos", "tres"));
    }

    #[test]
    fn color_y_cursor() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "\x1b[2;3H\x1b[31mX\x1b[0mY");
        assert_eq!(row(&g, 1), "  XY");
        assert_eq!(g.cells[12].fg, COLORS[1]);
        assert_eq!(g.cells[13].fg, FG);
    }
}
