// Config: ~/.config/terminal/config, líneas `clave = valor`, `#` comentarios.
pub struct Config {
    pub font_size: f32,
    pub font_path: String,
    pub font_index: u32,
    pub shell: String,
    pub cursor_blink: bool,
    pub padding: f32, // margen en px lógicos
    pub line_height: f32, // multiplicador del alto de línea (1.0–2.0)
    pub background: Option<u32>,
    pub foreground: Option<u32>,
    pub palette: [u32; 16], // colores ANSI 0-15 (color0 … color15)
    pub dim_inactive: f32,  // 0..=1: cuánto se apaga el texto de los paneles sin foco (0 = no)
    pub ai_model: String,
    pub ai_effort: String, // low|medium|high|xhigh|max
    pub ai_enabled: bool,
    pub highlights: Vec<(regex::Regex, u32)>, // `highlight = <regex> => #rrggbb`, clave repetible
    pub command_highlight: bool,              // colorea lo que escribes: comando conocido vs. typo
    pub command_ok: u32,
    pub command_typo: u32,
    pub highlight_defaults: bool,             // `highlight_defaults = false` apaga las reglas de fábrica
    pub projects_dir: String,                 // donde viven tus proyectos (lanzador)
    pub claude_command: String,               // lo que se escribe en el panel de Claude (⌘⇧L)
    pub editor: Option<String>,               // por defecto $EDITOR
    pub accent: u32,        // color de acento (subrayado de la pestaña activa, selección de la paleta)
    pub link_underline: bool, // subraya URLs y rutas existentes siempre, sin Cmd
    pub status_line: bool,  // línea de estado abajo (git, carpeta, código de salida, hora)
}

impl Config {
    // Colores (conocido, typo) del resaltado de la línea de comandos; None si está apagado.
    pub fn cmd_colors(&self) -> Option<(u32, u32)> {
        self.command_highlight.then_some((self.command_ok, self.command_typo))
    }
}

impl Default for Config {
    fn default() -> Config {
        Config {
            font_size: 12.5,
            font_path: "/System/Applications/Utilities/Terminal.app/Contents/Resources/Fonts/SF-Mono-Regular.otf".into(),
            font_index: 0,
            shell: std::env::var("SHELL").unwrap_or("/bin/zsh".into()),
            cursor_blink: true,
            padding: 14.0,
            line_height: 1.25,
            background: None,
            foreground: None,
            palette: crate::grid::COLORS,
            dim_inactive: 0.4,
            ai_model: "claude-opus-5-6".into(),
            ai_effort: "low".into(),
            ai_enabled: true,
            highlights: Vec::new(),
            command_highlight: true,
            command_ok: 0x98c379,
            command_typo: 0xe06c75,
            highlight_defaults: true,
            projects_dir: std::env::var("HOME").map_or("".into(), |h| format!("{h}/Desktop/dev")),
            claude_command: "claude".into(),
            editor: std::env::var("EDITOR").ok().filter(|e| !e.is_empty()),
            accent: 0x8aa4ff,
            link_underline: true,
            status_line: true,
        }
    }
}

// "#rrggbb" -> 0x00RRGGBB
fn color(v: &str) -> Option<u32> {
    let h = v.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    u32::from_str_radix(h, 16).ok()
}

// `~/x` -> `$HOME/x`
fn expandir(v: &str) -> String {
    match (v.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(r), Ok(h)) => format!("{h}/{r}"),
        _ => v.into(),
    }
}

// Solo los tests quieren la config sin los avisos.
#[cfg(test)]
pub fn parse(text: &str) -> Config {
    parse_avisos(text).0
}

// Devuelve la config y los avisos para mostrar al usuario: clave desconocida, valor inválido o valor recortado.
pub fn parse_avisos(text: &str) -> (Config, Vec<String>) {
    let mut c = Config::default();
    let mut avisos = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            avisos.push(format!("line without `=`: `{line}`"));
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        let ok = match k {
            "font_size" => v.parse().ok().filter(|s: &f32| *s > 0.0).map(|s| c.font_size = s).is_some(),
            "font_path" => !v.is_empty() && {
                if !std::path::Path::new(v).exists() {
                    avisos.push(format!("font_path `{v}` not found (falling back to Menlo)"));
                }
                c.font_path = v.into();
                true
            },
            "font_index" => v.parse().ok().map(|i| c.font_index = i).is_some(),
            "shell" => !v.is_empty() && { c.shell = v.into(); true },
            "cursor_blink" => v.parse().ok().map(|b| c.cursor_blink = b).is_some(),
            "padding" => v.parse().ok().filter(|s: &f32| *s >= 0.0 && *s <= 200.0).map(|s| c.padding = s).is_some(),
            "line_height" => v.parse().ok().filter(|l: &f32| l.is_finite()).map(|l: f32| {
                let m = l.clamp(1.0, 2.0);
                if m != l {
                    avisos.push(format!("line_height {v} → {m:.1} ({})", if l < m { "min" } else { "max" }));
                }
                c.line_height = m;
            }).is_some(),
            "background" => color(v).map(|x| c.background = Some(x)).is_some(),
            "foreground" => color(v).map(|x| c.foreground = Some(x)).is_some(),
            "dim_inactive" => v.parse().ok().filter(|d: &f32| (0.0..=1.0).contains(d)).map(|d| c.dim_inactive = d).is_some(),
            _ if k.strip_prefix("color").and_then(|n| n.parse::<usize>().ok()).is_some_and(|n| n < 16) => {
                let n: usize = k[5..].parse().unwrap();
                color(v).map(|x| c.palette[n] = x).is_some()
            }
            "ai_model" => !v.is_empty() && { c.ai_model = v.into(); true },
            "ai_effort" => ["low", "medium", "high", "xhigh", "max"].contains(&v) && { c.ai_effort = v.into(); true },
            "accent" => color(v).map(|x| c.accent = x).is_some(),
            "link_underline" => v.parse().ok().map(|b| c.link_underline = b).is_some(),
            "status_line" => v.parse().ok().map(|b| c.status_line = b).is_some(),
            "ai_enabled" => v.parse().ok().map(|b| c.ai_enabled = b).is_some(),
            "highlight" => v.rsplit_once(" => ").and_then(|(re, col)| {
                let col = color(col.trim())?;
                let re = regex::Regex::new(re).ok().filter(|_| !re.is_empty())?;
                c.highlights.push((re, col));
                Some(())
            }).is_some(),
            "command_highlight" => v.parse().ok().map(|b| c.command_highlight = b).is_some(),
            "command_ok" => color(v).map(|x| c.command_ok = x).is_some(),
            "command_typo" => color(v).map(|x| c.command_typo = x).is_some(),
            "highlight_defaults" => v.parse().ok().map(|b| c.highlight_defaults = b).is_some(),
            "projects_dir" => !v.is_empty() && { c.projects_dir = expandir(v); true },
            "claude_command" => !v.is_empty() && { c.claude_command = v.into(); true },
            "editor" => !v.is_empty() && { c.editor = Some(v.into()); true },
            _ => {
                avisos.push(format!("unknown key `{k}`"));
                continue;
            }
        };
        if !ok {
            avisos.push(format!("invalid value for `{k}`: `{v}` (using the default)"));
        }
    }
    (c, avisos)
}

pub fn ruta() -> Option<std::path::PathBuf> {
    Some(std::path::Path::new(&std::env::var_os("HOME")?).join(".config/terminal/config"))
}

// Archivo ausente = config por defecto, sin avisos; cualquier otro error de lectura se avisa.
pub fn load() -> (Config, Vec<String>) {
    let Some(path) = ruta() else { return Default::default() };
    match std::fs::read_to_string(&path) {
        Ok(t) => parse_avisos(&t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
        Err(e) => (Config::default(), vec![format!("cannot read {}: {e}", path.display())]),
    }
}

pub fn mtime() -> Option<std::time::SystemTime> {
    std::fs::metadata(ruta()?).and_then(|m| m.modified()).ok()
}

// ¿Hay que recargar? Cualquier cambio de mtime (también crear o borrar el archivo) cuenta.
// shortcut: compara solo la fecha de modificación; dos guardados en el mismo tick del reloj del disco no se distinguen, si molesta añadir el tamaño
pub fn cambio(antes: Option<std::time::SystemTime>, ahora: Option<std::time::SystemTime>) -> bool {
    antes != ahora
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comentarios_y_espacios() {
        let c = parse("# hola\n\n  font_size   =  20  \nfont_index=2\ncursor_blink = false\n");
        assert_eq!((c.font_size, c.font_index, c.cursor_blink), (20.0, 2, false));
    }

    #[test]
    fn numero_malo_usa_defecto() {
        let c = parse("font_size = grande\nfont_index = -1");
        assert_eq!((c.font_size, c.font_index), (12.5, 0));
    }

    #[test]
    fn clave_desconocida_se_ignora() {
        let c = parse("nada = 1\nshell = /bin/bash");
        assert_eq!(c.shell, "/bin/bash");
    }

    #[test]
    fn ejemplo_sin_avisos() {
        // config.example (la que se copia a ~/.config/terminal/config) no debe dar ni un aviso
        let (_, a) = parse_avisos(include_str!("../config.example"));
        assert!(a.is_empty(), "{a:?}");
    }

    #[test]
    fn avisos() {
        assert!(parse_avisos("# nada\nfont_size = 20\nline_height = 1.5").1.is_empty());
        let (_, a) = parse_avisos("lin_height = 2\nfont_size = grande\nline_height = 10\nsuelta\ncolor16 = #000000");
        assert_eq!(a.len(), 5, "{a:?}");
        assert!(a[0].contains("unknown key `lin_height`"));
        assert!(a[1].contains("invalid value for `font_size`") && a[1].contains("grande"));
        assert_eq!(a[2], "line_height 10 → 2.0 (max)");
        assert!(a[3].contains("without `=`"));
        assert!(a[4].contains("unknown key `color16`"));
        assert_eq!(parse_avisos("line_height = 0.5").1, ["line_height 0.5 → 1.0 (min)"]);
        assert!(parse_avisos("font_path = /no/existe.ttf").1[0].contains("not found"));
    }

    #[test]
    fn cambio_de_mtime() {
        let t = std::time::SystemTime::UNIX_EPOCH;
        let u = t + std::time::Duration::from_secs(1);
        assert!(!cambio(Some(t), Some(t)) && !cambio(None, None));
        assert!(cambio(Some(t), Some(u)) && cambio(None, Some(t)) && cambio(Some(t), None));
    }

    #[test]
    fn padding() {
        assert_eq!(parse("").padding, 14.0);
        assert_eq!(parse("padding = 20").padding, 20.0);
        assert_eq!(parse("padding = 0").padding, 0.0);
        assert_eq!(parse("padding = -3").padding, 14.0);
        assert_eq!(parse("padding = mucho").padding, 14.0);
    }

    #[test]
    fn line_height() {
        assert_eq!(parse("").line_height, 1.25);
        assert_eq!(parse("line_height = 1.5").line_height, 1.5);
        assert_eq!(parse("line_height = 0.5").line_height, 1.0); // se recorta a 1.0–2.0
        assert_eq!(parse("line_height = 9").line_height, 2.0);
        assert_eq!(parse("line_height = alto").line_height, 1.25);
    }

    #[test]
    fn colores() {
        let c = parse("background = #102030\nforeground = rojo");
        assert_eq!(c.background, Some(0x102030));
        assert_eq!(c.foreground, None);
        assert_eq!(color("#12345"), None);
    }

    #[test]
    fn paleta_y_dim() {
        let c = parse("color1 = #ff0000\ncolor15 = #010203\ncolor16 = #ffffff\ncolor2 = verde\ndim_inactive = 0.7");
        assert_eq!((c.palette[1], c.palette[15]), (0xff0000, 0x010203));
        assert_eq!(c.palette[2], crate::grid::COLORS[2]); // inválido: queda el de por defecto
        assert_eq!(c.dim_inactive, 0.7);
        assert_eq!((parse("").dim_inactive, parse("dim_inactive = 2").dim_inactive, parse("dim_inactive = 0").dim_inactive), (0.4, 0.4, 0.0));
    }

    #[test]
    fn acento_y_linea_de_estado() {
        let c = parse("");
        assert_eq!((c.accent, c.status_line), (0x8aa4ff, true));
        let c = parse("accent = #112233\nstatus_line = false");
        assert_eq!((c.accent, c.status_line), (0x112233, false));
        assert_eq!(parse("accent = azul").accent, 0x8aa4ff);
    }

    #[test]
    fn ia() {
        let c = parse("");
        assert_eq!((c.ai_model.as_str(), c.ai_effort.as_str(), c.ai_enabled), ("claude-opus-5-6", "low", true));
        let c = parse("ai_model = claude-sonnet-5-6\nai_effort = high\nai_enabled = false");
        assert_eq!((c.ai_model.as_str(), c.ai_effort.as_str(), c.ai_enabled), ("claude-sonnet-5-6", "high", false));
        assert_eq!(parse("ai_effort = enorme").ai_effort, "low");
        assert!(parse("ai_enabled = quizas").ai_enabled);
    }

    #[test]
    fn highlight_repetido_y_proyectos() {
        let c = parse("highlight = \\bTODO\\b => #ff0000\nhighlight = error|fail => #00ff00\nhighlight = a => b => #0000ff\nhighlight = ( => #111111\nhighlight = x => rojo\nhighlight = sin flecha\nhighlight =  => #123456");
        assert_eq!(c.highlights.len(), 3); // las 4 últimas líneas son inválidas: regex mala, color malo, sin " => ", patrón vacío
        assert_eq!((c.highlights[0].1, c.highlights[1].1, c.highlights[2].1), (0xff0000, 0x00ff00, 0x0000ff));
        assert!(c.highlights[0].0.is_match("a TODO b") && !c.highlights[0].0.is_match("TODOS"));
        assert_eq!(c.highlights[2].0.as_str(), "a => b"); // se parte en el ÚLTIMO " => "
        assert!(parse("").highlights.is_empty());
        assert!(parse("").highlight_defaults && !parse("highlight_defaults = false").highlight_defaults);
        let c = parse("projects_dir = /tmp/p\neditor = code");
        assert_eq!((c.projects_dir.as_str(), c.editor.as_deref()), ("/tmp/p", Some("code")));
        let home = std::env::var("HOME").unwrap();
        assert_eq!(parse("projects_dir = ~/code").projects_dir, format!("{home}/code"));
        assert_eq!(parse("").projects_dir, format!("{home}/Desktop/dev"));
    }
}
