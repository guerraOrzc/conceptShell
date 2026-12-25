// Barra de pestañas: cuentas puras (dónde cae un clic, recortar títulos, siguiente/anterior). El dibujo está en render.rs.
use unicode_width::UnicodeWidthChar;

const MAX_CELDAS: usize = 28; // ancho máximo de una pestaña, en celdas
pub const CERRAR: usize = 2; // celdas reservadas a la derecha para la "×"
pub const MAS: usize = 3; // celdas del botón "+" tras la última pestaña

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Tab(usize),
    Cerrar(usize),
    Nuevo,
    Vacio,
}

// Ancho en píxeles de cada pestaña (todas iguales, con tope).
pub fn ancho_tab(width: usize, n: usize, cw: usize) -> usize {
    (width / n.max(1)).min(cw * MAX_CELDAS).max(1)
}

// Qué hay en la posición x de la barra. `izq` px a la izquierda están reservados (semáforos de macOS).
pub fn hit(x: f64, width: usize, n: usize, cw: usize, izq: usize) -> Hit {
    let x = x - izq as f64;
    if x < 0.0 || n == 0 {
        return Hit::Vacio;
    }
    let w = ancho_tab(width.saturating_sub(izq + MAS * cw), n, cw);
    if x >= (w * n + MAS * cw) as f64 {
        return Hit::Vacio;
    }
    if x >= (w * n) as f64 {
        return Hit::Nuevo;
    }
    let i = x as usize / w;
    if x as usize % w >= w.saturating_sub(CERRAR * cw) { Hit::Cerrar(i) } else { Hit::Tab(i) }
}

// Recorta `s` a `max` columnas de pantalla (por ancho real) poniendo "…" si no cabe.
pub fn truncar(s: &str, max: usize) -> String {
    let ancho = |c: char| c.width().unwrap_or(0);
    if s.chars().map(ancho).sum::<usize>() <= max {
        return s.to_string();
    }
    let (mut out, mut usado) = (String::new(), 0);
    for c in s.chars() {
        if usado + ancho(c) + 1 > max {
            break;
        }
        usado += ancho(c);
        out.push(c);
    }
    if max > 0 {
        out.push('…');
    }
    out
}

// Pestaña siguiente (delta=1) o anterior (delta=-1), dando la vuelta.
pub fn vuelta(i: usize, n: usize, delta: isize) -> usize {
    (i as isize + delta).rem_euclid(n.max(1) as isize) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_tabs_cerrar_y_vacio() {
        // ventana de 1000 px, 3 pestañas, celda de 10, 100 px reservados a la izquierda: tope 280 px por pestaña
        assert_eq!(hit(50.0, 1000, 3, 10, 100), Hit::Vacio); // bajo los semáforos
        assert_eq!(hit(105.0, 1000, 3, 10, 100), Hit::Tab(0));
        assert_eq!(hit(370.0, 1000, 3, 10, 100), Hit::Cerrar(0));
        assert_eq!(hit(385.0, 1000, 3, 10, 100), Hit::Tab(1));
        assert_eq!(hit(939.0, 1000, 3, 10, 100), Hit::Cerrar(2));
        assert_eq!(hit(945.0, 1000, 3, 10, 100), Hit::Nuevo);
        assert_eq!(hit(980.0, 1000, 3, 10, 100), Hit::Vacio);
        // pocas celdas de ancho: sin tope, reparten todo
        assert_eq!(ancho_tab(300, 3, 10), 100);
    }

    #[test]
    fn truncar_por_ancho() {
        assert_eq!(truncar("hola", 10), "hola");
        assert_eq!(truncar("abcdefgh", 5), "abcd…");
        assert_eq!(truncar("日本語日本語", 5), "日本…"); // cada kanji ocupa 2
        assert_eq!(truncar("abc", 0), "");
    }

    #[test]
    fn vuelta_envuelve() {
        assert_eq!(vuelta(2, 3, 1), 0);
        assert_eq!(vuelta(0, 3, -1), 2);
        assert_eq!(vuelta(0, 1, 1), 0);
    }
}
