// Resaltado de palabras clave (ERROR, WARN, TODO, PASS…) al dibujar, sin tocar el parser.
use crate::grid::{cluster_text, Cell, Grid, CLUSTER, DIM, SPACER, WIDE};
use regex::Regex;
use std::collections::HashMap;

// (columna inicial, columna final exclusiva, color)
pub type Span = (usize, usize, u32);

const DEFECTO: [(&str, u32); 4] = [
    (r"\b(ERROR|error|Error|FAILED|FAIL|panicked|fatal)\b", 0xe06c75),
    (r"\b(WARN|WARNING|warning|Warning|deprecated)\b", 0xe5c07b),
    (r"\b(TODO|FIXME|XXX|HACK)\b", 0xc678dd),
    (r"\b(ok|OK|PASS|PASSED|passed|success|Success)\b", 0x98c379),
];

// Tramo de la línea de comandos: (línea absoluta, columna inicial, final exclusiva, color, subrayado)
pub type Tramo = (usize, usize, usize, u32, bool);

pub struct Highlighter {
    pub cmd: Option<(u32, u32)>, // (color de comando conocido, color de typo); None = apagado
    rules: Vec<(Regex, u32)>,
    generacion: u64, // sube al cambiar las reglas: forma parte de la clave del caché
    cache: HashMap<u64, Vec<Span>>, // por hash del contenido de la fila: filas idénticas (o de otros paneles) comparten spans
}

impl Highlighter {
    pub fn new() -> Highlighter {
        let mut h = Highlighter { cmd: None, rules: Vec::new(), generacion: 0, cache: HashMap::new() };
        h.configurar(&[], true);
        h
    }

    // Reglas del usuario (si hay alguna sustituyen a las de fábrica) o las de fábrica si `defaults`.
    pub fn configurar(&mut self, user: &[(Regex, u32)], defaults: bool) {
        self.rules = if !user.is_empty() {
            user.to_vec()
        } else if defaults {
            DEFECTO.iter().map(|&(r, c)| (Regex::new(r).unwrap(), c)).collect()
        } else {
            Vec::new()
        };
        self.generacion += 1;
        self.cache.clear();
    }

    pub fn activo(&self, grid: &Grid) -> bool {
        !self.rules.is_empty() && !grid.is_alt()
    }

    // Spans de la fila visible `y`. Los reutiliza del caché mientras la fila no cambie.
    pub fn fila(&mut self, grid: &Grid, y: usize) -> Vec<Span> {
        let cells: Vec<Cell> = (0..grid.cols).map(|x| grid.cell_at(x, y)).collect();
        let mut h = 0xcbf29ce484222325u64 ^ self.generacion;
        for c in &cells {
            h = (h ^ c.ch as u64 ^ (c.attrs as u64) << 32).wrapping_mul(0x100000001b3);
        }
        if let Some(s) = self.cache.get(&h) {
            return s.clone();
        }
        let s = spans(&self.rules, &cells);
        if self.cache.len() > 4096 {
            self.cache.clear();
        }
        self.cache.insert(h, s.clone());
        s
    }
}

// Palabras de `txt` en posición de comando: (byte inicial, byte final). Separadores `| & ; ( )`, prefijos `sudo`/`time`…
// y asignaciones `VAR=x` no consumen la posición. Las comillas protegen los separadores.
// shortcut: sin heredocs, `$(...)` ni backticks anidados (la palabra con `$`/`` ` ``/glob se ignora más abajo); subir si hay falsos typos.
fn comandos(txt: &str) -> Vec<(usize, usize)> {
    const PREFIJOS: [&str; 9] = ["sudo", "doas", "time", "nohup", "exec", "command", "builtin", "noglob", "nocorrect"];
    let (mut out, mut esperando, mut prefijo) = (Vec::new(), true, false);
    let (mut ini, mut q, mut prev) = (None::<usize>, None::<char>, ' ');
    let b: Vec<(usize, char)> = txt.char_indices().collect();
    let mut cerrar = |fin: usize, ini: &mut Option<usize>, esperando: &mut bool, prefijo: &mut bool| {
        let Some(i) = ini.take() else { return };
        let w = &txt[i..fin];
        // shortcut: `sudo -u root ls` no colorea `ls` (no sabemos qué opciones llevan argumento); subir con una tabla por prefijo.
        if *esperando && *prefijo && w.starts_with('-') {
            *esperando = false;
        } else if *esperando {
            let asign = w.split_once('=').is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
            *prefijo = PREFIJOS.contains(&w);
            if !asign {
                out.push((i, fin));
            }
            *esperando = asign || *prefijo;
        } else {
            *esperando = false;
        }
    };
    for (k, &(i, c)) in b.iter().enumerate() {
        if let Some(qc) = q {
            if c == qc { q = None; }
        } else if c == '\\' || c == '\'' || c == '"' {
            if c != '\\' { q = Some(c); }
            ini.get_or_insert(i);
        } else if c.is_whitespace() {
            cerrar(i, &mut ini, &mut esperando, &mut prefijo);
        } else {
            let sep = match c {
                '|' | ';' | '(' | ')' => true,
                '&' => prev != '>' && prev != '<' && b.get(k + 1).is_none_or(|n| n.1 != '>'), // `2>&1`, `&>f` no son separadores
                _ => false,
            };
            if sep {
                cerrar(i, &mut ini, &mut esperando, &mut prefijo);
                esperando = true;
                prefijo = false;
            } else {
                ini.get_or_insert(i);
            }
        }
        prev = c;
    }
    cerrar(txt.len(), &mut ini, &mut esperando, &mut prefijo);
    out
}

// ¿Esta palabra se puede juzgar? Con comillas, `$`, glob, `~`, `/` o `=` no sabemos qué resuelve el shell: sin color.
// shortcut: rutas (`./x`, `/bin/x`) sin color; subir comprobando que existan con el cwd del panel.
fn juzgable(w: &str) -> bool {
    !w.is_empty() && !w.contains(['/', '$', '`', '*', '?', '[', ']', '~', '"', '\'', '\\', '=', '{', '}', '<', '>'])
}

impl Highlighter {
    // Tramos coloreados de lo que se escribe en el prompt vivo de `grid` (conocido = verde, typo = rojo subrayado).
    // Solo mira celdas de color por defecto: lo que ya trae color (zsh-syntax-highlighting, sugerencias) manda.
    pub fn cmdline(&self, grid: &Grid) -> Vec<Tramo> {
        let Some((ok, typo)) = self.cmd else { return Vec::new() };
        if !grid.cmds_conocidos() {
            return Vec::new();
        }
        let (dfg, cur) = (grid.default_fg(), grid.cursor_abs());
        let (mut txt, mut celdas) = (String::new(), Vec::new()); // celdas: (byte inicial, línea, columna, ancho)
        for (l, x, c) in grid.input_cells() {
            if c.attrs & SPACER != 0 {
                continue;
            }
            // pasado el cursor solo cuenta texto de color por defecto (corta sugerencias y el prompt derecho)
            if (l, x) > cur && (c.fg != dfg || c.attrs & DIM != 0) {
                break;
            }
            celdas.push((txt.len(), l, x, if c.attrs & WIDE != 0 { 2 } else { 1 }));
            if c.attrs & CLUSTER != 0 {
                txt.push_str(&cluster_text(c.ch));
            } else {
                txt.push(c.ch);
            }
        }
        let mut out = Vec::new();
        for (a, b) in comandos(&txt) {
            let w = &txt[a..b];
            if !juzgable(w) {
                continue;
            }
            let i = celdas.partition_point(|s| s.0 <= a) - 1;
            let j = celdas.partition_point(|s| s.0 < b) - 1;
            let (conocido, (l, x0), (lj, x1)) = (grid.es_comando(w), (celdas[i].1, celdas[i].2), (celdas[j].1, celdas[j].2 + celdas[j].3));
            if l == lj {
                out.push((l, x0, x1, if conocido { ok } else { typo }, !conocido));
            } else {
                // la palabra cruza el wrap: un tramo por fila
                out.push((l, x0, usize::MAX, if conocido { ok } else { typo }, !conocido));
                out.push((lj, 0, x1, if conocido { ok } else { typo }, !conocido));
            }
        }
        out
    }
}

// Tramo que cubre la celda (línea absoluta, columna).
pub fn tramo_en(t: &[Tramo], abs: usize, x: usize) -> Option<(u32, bool)> {
    t.iter().find(|s| s.0 == abs && s.1 <= x && x < s.2).map(|s| (s.3, s.4))
}

// Corre las reglas sobre el texto de la fila y traduce los rangos de bytes a columnas.
// shortcut: una línea con wrap suave partida en dos filas puede perder una coincidencia justo en el corte; subir si molesta (unir filas encadenadas por `wraps`).
fn spans(rules: &[(Regex, u32)], cells: &[Cell]) -> Vec<Span> {
    let (mut txt, mut starts) = (String::new(), Vec::new()); // starts: (byte inicial, columna, ancho) por celda con texto
    for (x, c) in cells.iter().enumerate() {
        if c.attrs & SPACER != 0 {
            continue;
        }
        starts.push((txt.len(), x, if c.attrs & WIDE != 0 { 2 } else { 1 }));
        if c.attrs & CLUSTER != 0 {
            txt.push_str(&cluster_text(c.ch));
        } else {
            txt.push(c.ch);
        }
    }
    let mut out = Vec::new();
    for (re, col) in rules {
        for m in re.find_iter(&txt) {
            if m.is_empty() {
                continue;
            }
            let i = starts.partition_point(|s| s.0 <= m.start()) - 1;
            let j = starts.partition_point(|s| s.0 < m.end()) - 1;
            out.push((starts[i].1, starts[j].1 + starts[j].2, *col));
        }
    }
    out
}

// Color del span de la columna `x` (el primero que la cubre = la primera regla).
pub fn color_en(spans: &[Span], x: usize) -> Option<u32> {
    spans.iter().find(|s| s.0 <= x && x < s.1).map(|s| s.2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fila(txt: &str) -> Vec<Cell> {
        let mut g = Grid::new(40, 1);
        let mut p = vte::Parser::new();
        p.advance(&mut g, txt.as_bytes());
        g.norm();
        (0..40).map(|x| g.cell_at(x, 0)).collect()
    }
    fn defecto() -> Vec<(Regex, u32)> {
        let mut h = Highlighter::new();
        h.configurar(&[], true);
        h.rules
    }

    #[test]
    fn limites_de_palabra_y_mayusculas() {
        let r = defecto();
        assert_eq!(spans(&r, &fila("an error here")), vec![(3, 8, 0xe06c75)]);
        assert!(spans(&r, &fila("errors terrors")).is_empty()); // `error` dentro de otra palabra no cuenta
        assert!(spans(&r, &fila("Error: x")).len() == 1 && spans(&r, &fila("ERRoR")).is_empty()); // distingue mayúsculas
        assert_eq!(spans(&r, &fila("TODO PASS"))[..], [(0, 4, 0xc678dd), (5, 9, 0x98c379)]);
    }

    #[test]
    fn solo_celdas_con_fg_por_defecto() {
        // la regla se calcula por texto; el filtro de color por defecto lo aplica `draw`: aquí comprobamos que el fg de la celda se conserva
        let c = fila("\x1b[31merror\x1b[0m error");
        assert_ne!(c[0].fg, c[6].fg);
        assert_eq!(c[6].fg, Grid::new(1, 1).default_fg());
    }

    #[test]
    fn columnas_con_anchos() {
        let r = defecto();
        // "日本" ocupa 4 columnas (WIDE + SPACER cada una); "error" empieza en la columna 5
        assert_eq!(spans(&r, &fila("日本 error")), vec![(5, 10, 0xe06c75)]);
        // un cluster (e + marca combinante) ocupa 1 columna pero varios bytes
        assert_eq!(spans(&r, &fila("e\u{301}x error")), vec![(3, 8, 0xe06c75)]);
        // la coincidencia que termina en una celda ancha cubre sus 2 columnas
        let w = vec![(Regex::new("本").unwrap(), 1)];
        assert_eq!(spans(&w, &fila("日本")), vec![(2, 4, 1)]);
    }

    #[test]
    fn reglas_del_usuario_y_defaults_off() {
        let mut h = Highlighter::new();
        h.configurar(&[(Regex::new("foo").unwrap(), 7)], true); // las del usuario sustituyen a las de fábrica
        assert_eq!(spans(&h.rules, &fila("foo error")), vec![(0, 3, 7)]);
        h.configurar(&[], false);
        assert!(h.rules.is_empty());
        let g = Grid::new(4, 1);
        assert!(!h.activo(&g));
    }

    #[test]
    fn cache_por_contenido_y_generacion() {
        let mut g = Grid::new(20, 2);
        let mut p = vte::Parser::new();
        p.advance(&mut g, b"error\r\nerror");
        g.norm();
        let mut h = Highlighter::new();
        assert_eq!(h.fila(&g, 0), vec![(0, 5, 0xe06c75)]);
        assert_eq!(h.fila(&g, 1), h.fila(&g, 0));
        assert_eq!(h.cache.len(), 1); // filas idénticas comparten entrada
        h.configurar(&[], false);
        assert!(h.fila(&g, 0).is_empty()); // al cambiar las reglas el caché se invalida
    }

    fn pal(t: &str) -> Vec<&str> {
        comandos(t).into_iter().map(|(a, b)| &t[a..b]).collect()
    }

    #[test]
    fn tokenizador_posiciones_de_comando() {
        assert_eq!(pal("ls -la"), ["ls"]);
        assert_eq!(pal("pwd | gti status"), ["pwd", "gti"]);
        assert_eq!(pal("echo hi && claude"), ["echo", "claude"]);
        assert_eq!(pal("a; b || c"), ["a", "b", "c"]);
        assert_eq!(pal("sudo -u root ls"), ["sudo"]); // opción de prefijo: se deja de juzgar
        assert_eq!(pal("time sudo ls x"), ["time", "sudo", "ls"]);
        assert_eq!(pal("FOO=1 BAR=2 cmd arg"), ["cmd"]);
        assert_eq!(pal("echo 'a | b' | wc"), ["echo", "wc"]); // las comillas protegen el separador
        assert_eq!(pal("ls 2>&1 | wc &> /dev/null"), ["ls", "wc"]); // `2>&1` y `&>` no son separadores
        assert_eq!(pal("(cd x; ls)"), ["cd", "ls"]);
        assert!(pal("   ").is_empty() && pal("").is_empty());
    }

    fn grid_con(cmds: &str, txt: &str) -> Grid {
        let mut g = Grid::new(30, 4);
        let mut p = vte::Parser::new();
        let osc = format!("\x1b]6973;cmds;{cmds}\x07\x1b]133;A\x07$ \x1b]133;B\x07{txt}");
        p.advance(&mut g, osc.as_bytes());
        g.norm();
        g
    }
    fn cmd() -> Highlighter {
        let mut h = Highlighter::new();
        h.cmd = Some((1, 2));
        h
    }

    #[test]
    fn conocido_vs_typo() {
        let g = grid_con("ls pwd git", "ls -la | gti x");
        // `$ ` ocupa 2 columnas: ls = 2..4, gti = 11..14
        assert_eq!(cmd().cmdline(&g), vec![(0, 2, 4, 1, false), (0, 11, 14, 2, true)]);
        assert!(grid_con("ls", "./x \"a b\" $HOME").is_empty_tramos()); // rutas/comillas/vars: sin juicio
        assert!(Highlighter::new().cmdline(&g).is_empty()); // apagado
        assert!(cmd().cmdline(&grid_con("", "sl")).is_empty()); // el shell aún no mandó nombres
    }
    trait Vacio { fn is_empty_tramos(&self) -> bool; }
    impl Vacio for Grid { fn is_empty_tramos(&self) -> bool { cmd().cmdline(self).is_empty() } }

    #[test]
    fn osc_cmds_reemplaza_y_tiene_tope() {
        let mut g = grid_con("a b c", "");
        assert!(g.es_comando("b"));
        let mut p = vte::Parser::new();
        p.advance(&mut g, b"\x1b]6973;cmds;x y\x07");
        assert!(g.es_comando("x") && !g.es_comando("b"));
        let enorme: String = (0..60_000).map(|i| format!("c{i} ")).collect();
        p.advance(&mut g, format!("\x1b]6973;cmds;{enorme}\x07").as_bytes());
        assert!(g.es_comando("c0") && !g.es_comando("c59999")); // tope de nombres
    }

    #[test]
    fn anchos_wrap_alt_y_ejecutado() {
        // un carácter ancho antes: `echo 日 | sl`, sl en las columnas 12..14
        let g = grid_con("echo", "echo 日 | sl");
        assert_eq!(cmd().cmdline(&g), vec![(0, 2, 6, 1, false), (0, 12, 14, 2, true)]);
        // cruza el wrap suave (30 columnas): `$ ` + 27 espacios… la palabra parte en dos filas
        let g = grid_con("ls", &format!("{}ls{}", " ".repeat(27), "x"));
        let t = cmd().cmdline(&g);
        assert_eq!(t, vec![(0, 29, usize::MAX, 2, true), (1, 0, 2, 2, true)]); // `lsx` no es comando
        // comando ya ejecutado (C): ya no se recolorea
        let mut g = grid_con("ls", "sl");
        vte::Parser::new().advance(&mut g, b"\x1b]133;C\x07");
        assert!(cmd().cmdline(&g).is_empty());
        // pantalla alterna: nada
        let mut g = grid_con("ls", "sl");
        vte::Parser::new().advance(&mut g, b"\x1b[?1049h");
        assert!(cmd().cmdline(&g).is_empty());
        // texto de otro color después del cursor (sugerencia): no se cuenta
        let g = grid_con("ls", "l\x1b[90ms -la\x1b[6D");
        let mut g2 = g;
        assert_eq!(cmd().cmdline(&g2), vec![(0, 2, 3, 2, true)]);
        g2.norm();
    }

    // cargo test --release bench_filas -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_filas() {
        let mut g = Grid::new(200, 50);
        let mut p = vte::Parser::new();
        for i in 0..50 {
            p.advance(&mut g, format!("line {i}: error in module foo, warning: deprecated TODO fix; passed ok and plain text padding padding padding padding\r\n").as_bytes());
        }
        g.norm();
        let mut h = Highlighter::new();
        let t = std::time::Instant::now();
        for y in 0..50 { h.fila(&g, y); }
        let frio = t.elapsed();
        let t = std::time::Instant::now();
        for _ in 0..100 { for y in 0..50 { h.fila(&g, y); } }
        println!("pantalla 200x50: fria {frio:?}, tibia (cache) {:?}/frame", t.elapsed() / 100);
    }
}
