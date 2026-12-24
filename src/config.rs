// Config: ~/.config/terminal/config, líneas `clave = valor`, `#` comentarios.
pub struct Config {
    pub font_size: f32,
    pub font_path: String,
    pub font_index: u32,
    pub shell: String,
    pub cursor_blink: bool,
    pub padding: f32, // margen en px lógicos
    pub background: Option<u32>,
    pub foreground: Option<u32>,
    pub palette: [u32; 16], // colores ANSI 0-15 (color0 … color15)
    pub dim_inactive: f32,  // 0..=1: cuánto se apaga el texto de los paneles sin foco (0 = no)
    pub ai_model: String,
    pub ai_effort: String, // low|medium|high|xhigh|max
    pub ai_enabled: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            font_size: 16.0,
            font_path: "/System/Library/Fonts/Menlo.ttc".into(),
            font_index: 0,
            shell: std::env::var("SHELL").unwrap_or("/bin/zsh".into()),
            cursor_blink: true,
            padding: 8.0,
            background: None,
            foreground: None,
            palette: crate::grid::COLORS,
            dim_inactive: 0.4,
            ai_model: "claude-opus-5-6".into(),
            ai_effort: "low".into(),
            ai_enabled: true,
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

pub fn parse(text: &str) -> Config {
    let mut c = Config::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        let ok = match k {
            "font_size" => v.parse().ok().filter(|s: &f32| *s > 0.0).map(|s| c.font_size = s).is_some(),
            "font_path" => !v.is_empty() && { c.font_path = v.into(); true },
            "font_index" => v.parse().ok().map(|i| c.font_index = i).is_some(),
            "shell" => !v.is_empty() && { c.shell = v.into(); true },
            "cursor_blink" => v.parse().ok().map(|b| c.cursor_blink = b).is_some(),
            "padding" => v.parse().ok().filter(|s: &f32| *s >= 0.0 && *s <= 200.0).map(|s| c.padding = s).is_some(),
            "background" => color(v).map(|x| c.background = Some(x)).is_some(),
            "foreground" => color(v).map(|x| c.foreground = Some(x)).is_some(),
            "dim_inactive" => v.parse().ok().filter(|d: &f32| (0.0..=1.0).contains(d)).map(|d| c.dim_inactive = d).is_some(),
            _ if k.strip_prefix("color").and_then(|n| n.parse::<usize>().ok()).is_some_and(|n| n < 16) => {
                let n: usize = k[5..].parse().unwrap();
                color(v).map(|x| c.palette[n] = x).is_some()
            }
            "ai_model" => !v.is_empty() && { c.ai_model = v.into(); true },
            "ai_effort" => ["low", "medium", "high", "xhigh", "max"].contains(&v) && { c.ai_effort = v.into(); true },
            "ai_enabled" => v.parse().ok().map(|b| c.ai_enabled = b).is_some(),
            _ => continue, // clave desconocida: se ignora
        };
        if !ok {
            eprintln!("config: valor inválido para `{k}`: `{v}` (uso el de por defecto)");
        }
    }
    c
}

pub fn load() -> Config {
    let Some(home) = std::env::var_os("HOME") else { return Config::default() };
    let path = std::path::Path::new(&home).join(".config/terminal/config");
    std::fs::read_to_string(path).map(|t| parse(&t)).unwrap_or_default()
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
        assert_eq!((c.font_size, c.font_index), (16.0, 0));
    }

    #[test]
    fn clave_desconocida_se_ignora() {
        let c = parse("nada = 1\nshell = /bin/bash");
        assert_eq!(c.shell, "/bin/bash");
    }

    #[test]
    fn padding() {
        assert_eq!(parse("").padding, 8.0);
        assert_eq!(parse("padding = 12").padding, 12.0);
        assert_eq!(parse("padding = 0").padding, 0.0);
        assert_eq!(parse("padding = -3").padding, 8.0);
        assert_eq!(parse("padding = mucho").padding, 8.0);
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
    fn ia() {
        let c = parse("");
        assert_eq!((c.ai_model.as_str(), c.ai_effort.as_str(), c.ai_enabled), ("claude-opus-5-6", "low", true));
        let c = parse("ai_model = claude-sonnet-5-6\nai_effort = high\nai_enabled = false");
        assert_eq!((c.ai_model.as_str(), c.ai_effort.as_str(), c.ai_enabled), ("claude-sonnet-5-6", "high", false));
        assert_eq!(parse("ai_effort = enorme").ai_effort, "low");
        assert!(parse("ai_enabled = quizas").ai_enabled);
    }
}
