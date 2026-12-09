use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, ModifiersState, NamedKey};

// Convierte una tecla de winit en los bytes que espera el shell.
pub fn key_bytes(ev: &KeyEvent, mods: ModifiersState) -> Option<Vec<u8>> {
    if ev.state != ElementState::Pressed || mods.super_key() {
        return None;
    }
    let seq: &[u8] = match &ev.logical_key {
        Key::Named(NamedKey::Enter) => b"\r",
        Key::Named(NamedKey::Backspace) => &[0x7f],
        Key::Named(NamedKey::Tab) => b"\t",
        Key::Named(NamedKey::Escape) => &[0x1b],
        Key::Named(NamedKey::ArrowUp) => b"\x1b[A",
        Key::Named(NamedKey::ArrowDown) => b"\x1b[B",
        Key::Named(NamedKey::ArrowRight) => b"\x1b[C",
        Key::Named(NamedKey::ArrowLeft) => b"\x1b[D",
        // Ctrl+letra = código de control (Ctrl+C = 3)
        Key::Character(s) if mods.control_key() => {
            let c = s.chars().next()?.to_ascii_lowercase();
            return c.is_ascii_lowercase().then(|| vec![c as u8 - b'a' + 1]);
        }
        _ => return ev.text.as_ref().map(|t| t.as_bytes().to_vec()),
    };
    Some(seq.to_vec())
}
