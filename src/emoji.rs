// Emoji a color: Apple Color Emoji es una fuente de bitmaps (sbix) que fontdue no lee, así que
// pedimos a CoreText que dibuje el glifo en un bitmap RGBA (y lo cacheamos en render.rs).
use core_graphics::base::kCGImageAlphaPremultipliedLast;
use core_graphics::color_space::CGColorSpace;
use core_graphics::context::CGContext;
use core_foundation::attributed_string::CFMutableAttributedString;
use core_foundation::base::{CFRange, TCFType};
use core_foundation::string::CFString;
use core_text::font::new_from_name;
use core_text::line::CTLine;
use core_text::string_attributes::kCTFontAttributeName;

// ¿Se pinta como emoji a color? Tabla chica (no es toda la lista de Unicode).
pub fn es_emoji(c: char) -> bool {
    matches!(c as u32, 0x1F1E6..=0x1F1FF | 0x1F300..=0x1FAFF | 0x2600..=0x27BF | 0x2B50 | 0x2B55 | 0x231A..=0x231B | 0x23E9..=0x23F3)
}

pub fn es_indicador_regional(c: char) -> bool {
    matches!(c as u32, 0x1F1E6..=0x1F1FF)
}

// Una línea de CoreText con `s` entero en la fuente de emoji a tamaño `px`: CoreText compone solo
// las secuencias (ZWJ, banderas, tonos de piel, keycaps) en un único glifo.
fn linea(s: &str, px: f64) -> Option<CTLine> {
    let font = new_from_name("Apple Color Emoji", px).ok()?;
    let mut a = CFMutableAttributedString::new();
    a.replace_str(&CFString::new(s), CFRange::init(0, 0));
    // SAFETY: kCTFontAttributeName es una constante de CoreText.
    a.set_attribute(CFRange::init(0, a.char_len()), unsafe { kCTFontAttributeName }, &font);
    Some(CTLine::new_with_attributed_string(a.as_concrete_TypeRef()))
}

// Dibuja la secuencia `s` centrada y a escala (mantiene la proporción) dentro de w×h px.
// Devuelve RGBA con alfa premultiplicado (w*h*4 bytes), o None si Apple Color Emoji no tiene ni el primer carácter.
pub fn rasterizar(s: &str, w: usize, h: usize) -> Option<Vec<u8>> {
    let (mut u, mut g) = ([0u16; 2], [0u16; 2]);
    let n = s.chars().next()?.encode_utf16(&mut u).len();
    let probe = new_from_name("Apple Color Emoji", h as f64).ok()?;
    // SAFETY: u y g tienen espacio para n valores.
    if !unsafe { probe.get_glyphs_for_characters(u.as_ptr(), g.as_mut_ptr(), n as isize) } || g[0] == 0 {
        return None;
    }
    let rgb = CGColorSpace::create_device_rgb();
    // medimos la línea a tamaño h y escalamos para que quepa en w×h
    let medida = CGContext::create_bitmap_context(None, 1, 1, 8, 4, &rgb, kCGImageAlphaPremultipliedLast);
    let r = linea(s, h as f64)?.get_image_bounds(&medida);
    if r.size.width <= 0.0 || r.size.height <= 0.0 {
        return None;
    }
    let k = (w as f64 / r.size.width).min(h as f64 / r.size.height);
    let (bw, bh) = (r.size.width * k, r.size.height * k);
    let ctx = CGContext::create_bitmap_context(None, w, h, 8, w * 4, &rgb, kCGImageAlphaPremultipliedLast);
    ctx.set_text_position((w as f64 - bw) / 2.0 - r.origin.x * k, (h as f64 - bh) / 2.0 - r.origin.y * k);
    linea(s, h as f64 * k)?.draw(&ctx);
    let mut ctx = ctx;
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
    fn secuencias_salen_a_un_glifo_a_color() {
        // una sola imagen por secuencia: la bandera, el tono de piel y la familia no se parten en componentes
        for s in ["🇨🇴", "👍🏽", "👨\u{200D}👩\u{200D}👧", "🏳\u{FE0F}\u{200D}🌈", "1\u{FE0F}\u{20E3}"] {
            let b = rasterizar(s, 40, 20).unwrap_or_else(|| panic!("{s} sin glifo"));
            assert!(con_color(&b) > 50, "{s} no tiene píxeles de color");
        }
        let (fam, uno) = (rasterizar("👨\u{200D}👩\u{200D}👧", 40, 20).unwrap(), rasterizar("👨", 40, 20).unwrap());
        assert_ne!(fam, uno, "la familia debe ser otro glifo que el primer miembro");
    }

    #[test]
    fn emoji_salen_a_color() {
        for c in ['🙂', '🚀', '❤'] {
            let b = rasterizar(&c.to_string(), 40, 20).unwrap_or_else(|| panic!("{c} sin glifo"));
            assert_eq!(b.len(), 40 * 20 * 4);
            assert!(con_color(&b) > 50, "{c} no tiene píxeles de color");
        }
    }
}
