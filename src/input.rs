use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

// Convierte una tecla de winit en los bytes que espera el shell.
pub fn key_bytes(ev: &KeyEvent, mods: ModifiersState, app_cursor: bool) -> Option<Vec<u8>> {
    if ev.state != ElementState::Pressed {
        return None;
    }
    // La tecla "base" (sin Option/Ctrl aplicados) sirve para Option-como-Meta.
    let base = match ev.key_without_modifiers() {
        Key::Character(s) => s.chars().next(),
        _ => None,
    };
    map_key(&ev.logical_key, ev.text.as_deref(), base, mods, app_cursor)
}

// Texto a pegar -> bytes para el pty. Siempre quita ESC (evita inyectar ESC[201~ o comandos).
// Con bracketed paste lo envuelve; si no, los saltos de línea pasan a '\r'.
pub fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let limpio = text.replace('\x1b', "");
    if bracketed {
        return [b"\x1b[200~", limpio.as_bytes(), b"\x1b[201~"].concat();
    }
    limpio.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
}

// Copia al portapapeles con pbcopy; pega con pbpaste.
pub fn copiar(text: &str) {
    use std::io::Write;
    use std::process::{Command, Stdio};
    if let Ok(mut h) = Command::new("pbcopy").stdin(Stdio::piped()).spawn() {
        if let Some(mut si) = h.stdin.take() {
            let _ = si.write_all(text.as_bytes());
        }
        let _ = h.wait();
    }
}

pub fn pegado() -> String {
    let out = std::process::Command::new("pbpaste").output().map(|o| o.stdout).unwrap_or_default();
    String::from_utf8_lossy(&out).into_owned()
}

// Estado del mouse de UN terminal (selección y rueda); la posición del puntero es global y vive en App.
#[derive(Default)]
pub struct Mouse {
    pub anchor: (usize, usize),
    pub acc: f64, // píxeles de trackpad acumulados
    pub last_click: Option<std::time::Instant>,
    pub clicks: u8,
}

// Parámetro de modificadores de xterm: 1 + (shift 1 | alt 2 | ctrl 4).
fn mod_param(mods: ModifiersState) -> u8 {
    1 + mods.shift_key() as u8 + 2 * mods.alt_key() as u8 + 4 * mods.control_key() as u8
}

// Núcleo puro (testeable): no necesita un KeyEvent real.
fn map_key(key: &Key, text: Option<&str>, base: Option<char>, mods: ModifiersState, app_cursor: bool) -> Option<Vec<u8>> {
    if mods.super_key() {
        // Cmd+flechas/borrar = edición de línea de zsh (Ctrl+A/E/U/K); el resto de Cmd lo ve `atajo`
        let solo = mods == ModifiersState::SUPER;
        return match key {
            Key::Named(NamedKey::ArrowLeft) if solo => Some(vec![0x01]),
            Key::Named(NamedKey::ArrowRight) if solo => Some(vec![0x05]),
            Key::Named(NamedKey::Backspace) if solo => Some(vec![0x15]),
            Key::Named(NamedKey::Delete) if solo => Some(vec![0x0b]),
            _ => None,
        };
    }
    let m = mod_param(mods);
    // Tecla con letra final: ESC [ 1 ; m X (o ESC O X sin modificadores si app_cursor)
    let cursor = |c: char| -> Vec<u8> {
        match (m, app_cursor) {
            (1, true) => format!("\x1bO{c}"),
            (1, false) => format!("\x1b[{c}"),
            _ => format!("\x1b[1;{m}{c}"),
        }
        .into_bytes()
    };
    // Tecla tipo ESC [ n ~ (con ; m si hay modificadores)
    let tilde = |n: u8| -> Vec<u8> {
        if m == 1 { format!("\x1b[{n}~") } else { format!("\x1b[{n};{m}~") }.into_bytes()
    };
    // F1-F4: ESC O P..S, con modificadores ESC [ 1 ; m P..S
    let fkey = |c: char| -> Vec<u8> {
        if m == 1 { format!("\x1bO{c}") } else { format!("\x1b[1;{m}{c}") }.into_bytes()
    };
    let seq = match key {
        Key::Named(n) => match n {
            NamedKey::Enter => b"\r".to_vec(),
            NamedKey::Backspace if mods.alt_key() => vec![0x1b, 0x7f],
            NamedKey::Backspace => vec![0x7f],
            NamedKey::Tab if mods.shift_key() => b"\x1b[Z".to_vec(),
            NamedKey::Tab => b"\t".to_vec(),
            NamedKey::Escape => vec![0x1b],
            NamedKey::ArrowUp => cursor('A'),
            NamedKey::ArrowDown => cursor('B'),
            NamedKey::ArrowLeft if mods == ModifiersState::ALT => b"\x1bb".to_vec(), // palabra a la izquierda
            NamedKey::ArrowRight if mods == ModifiersState::ALT => b"\x1bf".to_vec(),
            NamedKey::Delete if mods == ModifiersState::ALT => b"\x1bd".to_vec(),
            NamedKey::ArrowRight => cursor('C'),
            NamedKey::ArrowLeft => cursor('D'),
            NamedKey::Home => cursor('H'),
            NamedKey::End => cursor('F'),
            NamedKey::PageUp => tilde(5),
            NamedKey::PageDown => tilde(6),
            NamedKey::Delete => tilde(3),
            NamedKey::Insert => tilde(2),
            NamedKey::F1 => fkey('P'),
            NamedKey::F2 => fkey('Q'),
            NamedKey::F3 => fkey('R'),
            NamedKey::F4 => fkey('S'),
            NamedKey::F5 => tilde(15),
            NamedKey::F6 => tilde(17),
            NamedKey::F7 => tilde(18),
            NamedKey::F8 => tilde(19),
            NamedKey::F9 => tilde(20),
            NamedKey::F10 => tilde(21),
            NamedKey::F11 => tilde(23),
            NamedKey::F12 => tilde(24),
            NamedKey::Space if mods.control_key() => vec![0],
            NamedKey::Space if mods.alt_key() => vec![0x1b, b' '],
            _ => return text.map(|t| t.as_bytes().to_vec()),
        },
        Key::Character(s) if mods.control_key() || mods.alt_key() => {
            // Con Option el carácter ya viene transformado: usamos el base.
            let c = base.or_else(|| s.chars().next())?;
            let c = if mods.shift_key() { c.to_ascii_uppercase() } else { c };
            let mut out = Vec::new();
            if mods.alt_key() {
                out.push(0x1b);
            }
            if mods.control_key() {
                out.push(ctrl_code(c)?);
            } else {
                let mut b = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
            }
            out
        }
        _ => return text.map(|t| t.as_bytes().to_vec()),
    };
    Some(seq)
}

// Ctrl+letra = 1..26; símbolos = 0x00, 0x1b..0x1f.
fn ctrl_code(c: char) -> Option<u8> {
    Some(match c.to_ascii_lowercase() {
        l @ 'a'..='z' => l as u8 - b'a' + 1,
        '@' | '2' | ' ' => 0x00,
        '[' => 0x1b,
        '\\' => 0x1c,
        ']' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '-' | '/' => 0x1f,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(s: &str) -> Key {
        Key::Character(s.into())
    }
    fn k(key: Key, mods: ModifiersState, app: bool) -> Option<Vec<u8>> {
        map_key(&key, None, None, mods, app)
    }
    const N: ModifiersState = ModifiersState::empty();

    #[test]
    fn flechas_app_cursor() {
        assert_eq!(k(Key::Named(NamedKey::ArrowUp), N, true), Some(b"\x1bOA".to_vec()));
        assert_eq!(k(Key::Named(NamedKey::ArrowUp), N, false), Some(b"\x1b[A".to_vec()));
        assert_eq!(k(Key::Named(NamedKey::Home), N, true), Some(b"\x1bOH".to_vec()));
    }
    #[test]
    fn ctrl_derecha() {
        assert_eq!(k(Key::Named(NamedKey::ArrowRight), ModifiersState::CONTROL, true), Some(b"\x1b[1;5C".to_vec()));
    }
    #[test]
    fn shift_tab_f5_pgup() {
        assert_eq!(k(Key::Named(NamedKey::Tab), ModifiersState::SHIFT, false), Some(b"\x1b[Z".to_vec()));
        assert_eq!(k(Key::Named(NamedKey::F5), N, false), Some(b"\x1b[15~".to_vec()));
        assert_eq!(k(Key::Named(NamedKey::PageUp), N, false), Some(b"\x1b[5~".to_vec()));
        assert_eq!(k(Key::Named(NamedKey::Delete), ModifiersState::SHIFT, false), Some(b"\x1b[3;2~".to_vec()));
    }
    #[test]
    fn pegar_limpio() {
        assert_eq!(paste_bytes("a\x1b[201~b", true), b"\x1b[200~a[201~b\x1b[201~".to_vec());
        assert_eq!(paste_bytes("l1\nl2\r\nl3\x1bX", false), b"l1\rl2\rl3X".to_vec());
    }
    #[test]
    fn ctrl_corchete() {
        assert_eq!(k(ch("]"), ModifiersState::CONTROL, false), Some(vec![0x1d]));
    }
    #[test]
    fn alt_b_con_base() {
        // macOS manda "∫" en logical_key; la base es 'b'
        let r = map_key(&ch("∫"), Some("∫"), Some('b'), ModifiersState::ALT, false);
        assert_eq!(r, Some(vec![0x1b, b'b']));
    }
    #[test]
    fn cmd_edicion_de_linea() {
        let c = ModifiersState::SUPER;
        assert_eq!(k(Key::Named(NamedKey::ArrowLeft), c, false), Some(vec![0x01]));
        assert_eq!(k(Key::Named(NamedKey::ArrowRight), c, true), Some(vec![0x05]));
        assert_eq!(k(Key::Named(NamedKey::Backspace), c, false), Some(vec![0x15]));
        assert_eq!(k(Key::Named(NamedKey::Delete), c, false), Some(vec![0x0b]));
        assert_eq!(k(Key::Named(NamedKey::ArrowUp), c, false), None);
        assert_eq!(k(Key::Named(NamedKey::ArrowLeft), c | ModifiersState::SHIFT, false), None);
    }
    #[test]
    fn option_palabras() {
        let a = ModifiersState::ALT;
        assert_eq!(k(Key::Named(NamedKey::ArrowLeft), a, false), Some(b"\x1bb".to_vec()));
        assert_eq!(k(Key::Named(NamedKey::ArrowRight), a, true), Some(b"\x1bf".to_vec()));
        assert_eq!(k(Key::Named(NamedKey::Delete), a, false), Some(b"\x1bd".to_vec()));
        assert_eq!(k(Key::Named(NamedKey::Backspace), a, false), Some(vec![0x1b, 0x7f]));
        // con otro modificador sigue la secuencia xterm
        assert_eq!(k(Key::Named(NamedKey::ArrowLeft), a | ModifiersState::SHIFT, false), Some(b"\x1b[1;4D".to_vec()));
    }
}
