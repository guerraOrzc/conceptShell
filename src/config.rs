// Config: ~/.config/terminal/config, líneas `clave = valor`, `#` comentarios.
pub struct Config {
    pub font_size: f32,
    pub font_path: String,
    pub font_index: u32,
    pub shell: String,
    pub cursor_blink: bool,
    // shortcut: los temas aún no están conectados (grid/render usan colores fijos); se guardan para después
    pub background: Option<u32>,
    pub foreground: Option<u32>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            font_size: 16.0,
            font_path: "/System/Library/Fonts/Menlo.ttc".into(),
            font_index: 0,
            shell: std::env::var("SHELL").unwrap_or("/bin/zsh".into()),
            cursor_blink: true,
            background: None,
            foreground: None,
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
            "background" => color(v).map(|x| c.background = Some(x)).is_some(),
            "foreground" => color(v).map(|x| c.foreground = Some(x)).is_some(),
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
    fn colores() {
        let c = parse("background = #102030\nforeground = rojo");
        assert_eq!(c.background, Some(0x102030));
        assert_eq!(c.foreground, None);
        assert_eq!(color("#12345"), None);
    }
}
