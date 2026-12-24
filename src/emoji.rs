// Emoji a color: Apple Color Emoji es una fuente de bitmaps (sbix) que fontdue no lee, así que
// pedimos a CoreText que dibuje el glifo en un bitmap RGBA (y lo cacheamos en render.rs).
use core_graphics::base::kCGImageAlphaPremultipliedLast;
use core_graphics::color_space::CGColorSpace;
use core_graphics::context::CGContext;
use core_graphics::geometry::CGPoint;
use core_text::font::new_from_name;

// ¿Se pinta como emoji a color? Tabla chica (no es toda la lista de Unicode).
pub fn es_emoji(c: char) -> bool {
    matches!(c as u32, 0x1F1E6..=0x1F1FF | 0x1F300..=0x1FAFF | 0x2600..=0x27BF | 0x2B50 | 0x2B55 | 0x231A..=0x231B | 0x23E9..=0x23F3)
}

pub fn es_indicador_regional(c: char) -> bool {
    matches!(c as u32, 0x1F1E6..=0x1F1FF)
}

// Dibuja `c` centrado y a escala (mantiene la proporción) dentro de w×h px.
// Devuelve RGBA con alfa premultiplicado (w*h*4 bytes), o None si Apple Color Emoji no lo tiene.
pub fn rasterizar(c: char, w: usize, h: usize) -> Option<Vec<u8>> {
    let (mut u, mut g) = ([0u16; 2], [0u16; 2]);
    let n = c.encode_utf16(&mut u).len();
    let probe = new_from_name("Apple Color Emoji", h as f64).ok()?;
    // SAFETY: u y g tienen espacio para n valores.
    if !unsafe { probe.get_glyphs_for_characters(u.as_ptr(), g.as_mut_ptr(), n as isize) } || g[0] == 0 {
        return None;
    }
    // medimos el glifo a tamaño h y escalamos para que quepa en w×h
    let r = probe.get_bounding_rects_for_glyphs(0, &g[..1]);
    if r.size.width <= 0.0 || r.size.height <= 0.0 {
        return None;
    }
    let k = (w as f64 / r.size.width).min(h as f64 / r.size.height);
    let font = new_from_name("Apple Color Emoji", h as f64 * k).ok()?;
    let (bw, bh) = (r.size.width * k, r.size.height * k);
    let pos = CGPoint::new((w as f64 - bw) / 2.0 - r.origin.x * k, (h as f64 - bh) / 2.0 - r.origin.y * k);
    let mut ctx = CGContext::create_bitmap_context(None, w, h, 8, w * 4, &CGColorSpace::create_device_rgb(), kCGImageAlphaPremultipliedLast);
    font.draw_glyphs(&g[..1], &[pos], ctx.clone());
    Some(ctx.data().to_vec()) // la fila 0 del bitmap es la de arriba
}

#[cfg(test)]
mod tests {
    use super::*;

    // píxeles con color (canales distintos entre sí) y alfa > 0
    fn con_color(b: &[u8]) -> usize {
        b.chunks(4).filter(|p| p[3] > 0 && (p[0].abs_diff(p[1]) > 30 || p[1].abs_diff(p[2]) > 30)).count()
    }

    #[test]
    fn emoji_salen_a_color() {
        for c in ['🙂', '🚀', '❤'] {
            let b = rasterizar(c, 40, 20).unwrap_or_else(|| panic!("{c} sin glifo"));
            assert_eq!(b.len(), 40 * 20 * 4);
            assert!(con_color(&b) > 50, "{c} no tiene píxeles de color");
        }
    }
}
