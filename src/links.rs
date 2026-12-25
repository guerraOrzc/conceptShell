// Enlaces: lo que hay bajo el puntero y cómo se abre. Hoy solo OSC 8; los enlaces detectados en el texto se añaden en `enlace_en`.
use crate::App;
use crate::layout::PaneId;

// Solo http(s) y mailto: la salida de un programa no debe poder abrir un archivo o app local (`open file:///…app`).
pub fn abrir(url: &str) -> bool {
    let ok = ["http://", "https://", "mailto:"].iter().any(|p| url.len() > p.len() && url[..p.len()].eq_ignore_ascii_case(p));
    if ok {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    ok
}

impl App {
    // Cmd+clic: el enlace bajo el puntero en el panel `id`, o None (y entonces el clic sigue como selección de bloque).
    pub fn enlace_en(&self, id: PaneId) -> Option<String> {
        let (abs, col) = self.pos_abs(id)?;
        self.sessions.get(&id)?.grid.link_at(abs, col).map(str::to_string)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn solo_esquemas_seguros() {
        assert!(!super::abrir("file:///Applications/Calculator.app"));
        assert!(!super::abrir("-a Calculator"));
        assert!(!super::abrir("javascript:alert(1)"));
        assert!(!super::abrir("https://"));
    }
}
