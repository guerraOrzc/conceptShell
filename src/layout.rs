// Disposición de paneles: cada pestaña es un árbol binario de divisiones. Todo es puro (sin ventana) y con tests.

use std::sync::atomic::{AtomicU32, Ordering};

pub type PaneId = u32;

pub const GAP: usize = 4; // píxeles entre dos paneles (el divisor)
const AGARRE: f64 = 3.0; // píxeles extra a cada lado del divisor para poder agarrarlo con el mouse

// Rectángulo en píxeles de la ventana.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Rect {
    pub fn contiene(&self, x: f64, y: f64) -> bool {
        x >= self.x as f64 && y >= self.y as f64 && x < (self.x + self.w) as f64 && y < (self.y + self.h) as f64
    }
}

// Horizontal = lado a lado (a a la izquierda, b a la derecha); Vertical = apilados (a arriba, b abajo).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    Horizontal,
    Vertical,
}

// Hacia dónde moverse entre paneles.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Node {
    Leaf(PaneId),
    Split { dir: Dir, ratio: f32, a: Box<Node>, b: Box<Node> }, // ratio = parte del espacio para `a`
}

#[derive(Clone, PartialEq, Debug)]
pub struct Tab {
    pub root: Node,
    pub focus: PaneId,
}

// Los ids son únicos en toda la app (las sesiones se guardan por id, no por pestaña).
pub fn nuevo_id() -> PaneId {
    static SIG: AtomicU32 = AtomicU32::new(1);
    SIG.fetch_add(1, Ordering::Relaxed)
}

impl Tab {
    pub fn new() -> Tab {
        let id = nuevo_id();
        Tab { root: Node::Leaf(id), focus: id }
    }

    pub fn panes(&self) -> Vec<PaneId> {
        let mut v = Vec::new();
        hojas(&self.root, &mut v);
        v
    }

    pub fn contiene(&self, pane: PaneId) -> bool {
        self.panes().contains(&pane)
    }
}

fn hojas(n: &Node, out: &mut Vec<PaneId>) {
    match n {
        Node::Leaf(id) => out.push(*id),
        Node::Split { a, b, .. } => {
            hojas(a, out);
            hojas(b, out);
        }
    }
}

// Parte `r` en (a, b, hueco del divisor).
fn partir(r: Rect, dir: Dir, ratio: f32) -> (Rect, Rect, Rect) {
    match dir {
        Dir::Horizontal => {
            let libre = r.w.saturating_sub(GAP);
            let wa = ((libre as f32 * ratio).round() as usize).min(libre);
            (Rect { w: wa, ..r }, Rect { x: r.x + wa + GAP, w: libre - wa, ..r }, Rect { x: r.x + wa, w: GAP.min(r.w), ..r })
        }
        Dir::Vertical => {
            let libre = r.h.saturating_sub(GAP);
            let ha = ((libre as f32 * ratio).round() as usize).min(libre);
            (Rect { h: ha, ..r }, Rect { y: r.y + ha + GAP, h: libre - ha, ..r }, Rect { y: r.y + ha, h: GAP.min(r.h), ..r })
        }
    }
}

// Rectángulo de cada panel dentro de `area` (con GAP px de divisor entre hermanos).
pub fn rects(n: &Node, area: Rect) -> Vec<(PaneId, Rect)> {
    fn rec(n: &Node, area: Rect, out: &mut Vec<(PaneId, Rect)>) {
        match n {
            Node::Leaf(id) => out.push((*id, area)),
            Node::Split { dir, ratio, a, b } => {
                let (ra, rb, _) = partir(area, *dir, *ratio);
                rec(a, ra, out);
                rec(b, rb, out);
            }
        }
    }
    let mut v = Vec::new();
    rec(n, area, &mut v);
    v
}

// Paneles visibles: con zoom (y el panel en esta pestaña) solo ese, ocupando toda el área.
pub fn visibles(tab: &Tab, area: Rect, zoom: Option<PaneId>) -> Vec<(PaneId, Rect)> {
    match zoom {
        Some(z) if tab.contiene(z) => vec![(z, area)],
        _ => rects(&tab.root, area),
    }
}

// Cada divisor con su ruta, su dirección y su hueco (para dibujarlo).
pub fn divisores(n: &Node, area: Rect) -> Vec<(Divisor, Dir, Rect)> {
    fn rec(n: &Node, area: Rect, ruta: &mut Divisor, out: &mut Vec<(Divisor, Dir, Rect)>) {
        let Node::Split { dir, ratio, a, b } = n else { return };
        let (ra, rb, g) = partir(area, *dir, *ratio);
        out.push((ruta.clone(), *dir, g));
        for (lado, hijo, r) in [(false, a, ra), (true, b, rb)] {
            ruta.push(lado);
            rec(hijo, r, ruta, out);
            ruta.pop();
        }
    }
    let mut v = Vec::new();
    rec(n, area, &mut Vec::new(), &mut v);
    v
}

// Divide `pane` en dos (el nuevo queda a la derecha / abajo) y le pasa el foco. None si `pane` no está en la pestaña.
pub fn split(tab: &mut Tab, pane: PaneId, dir: Dir) -> Option<PaneId> {
    fn rec(n: &mut Node, pane: PaneId, dir: Dir, nuevo: PaneId) -> bool {
        match n {
            Node::Leaf(id) if *id == pane => {
                *n = Node::Split { dir, ratio: 0.5, a: Box::new(Node::Leaf(pane)), b: Box::new(Node::Leaf(nuevo)) };
                true
            }
            Node::Leaf(_) => false,
            Node::Split { a, b, .. } => rec(a, pane, dir, nuevo) || rec(b, pane, dir, nuevo),
        }
    }
    let nuevo = nuevo_id();
    rec(&mut tab.root, pane, dir, nuevo).then(|| {
        tab.focus = nuevo;
        nuevo
    })
}

fn primera_hoja(n: &Node) -> PaneId {
    match n {
        Node::Leaf(id) => *id,
        Node::Split { a, .. } => primera_hoja(a),
    }
}

// Quita `pane`: su hermano ocupa el lugar del padre. Devuelve el foco resultante (si cerraste el que
// tenía el foco, pasa a su hermano). None = era el único panel: la pestaña queda vacía (y sin tocar; bórrala).
pub fn close(tab: &mut Tab, pane: PaneId) -> Option<PaneId> {
    fn rec(n: &mut Node, pane: PaneId, heredero: &mut Option<PaneId>) -> bool {
        let Node::Split { a, b, .. } = n else { return false };
        let (ia, ib) = (**a == Node::Leaf(pane), **b == Node::Leaf(pane));
        if ia || ib {
            let queda = if ia { b } else { a };
            *heredero = Some(primera_hoja(queda));
            let h = std::mem::replace(&mut **queda, Node::Leaf(0));
            *n = h;
            return true;
        }
        rec(a, pane, heredero) || rec(b, pane, heredero)
    }
    if tab.root == Node::Leaf(pane) {
        return None;
    }
    let mut heredero = None;
    if rec(&mut tab.root, pane, &mut heredero) && tab.focus == pane {
        tab.focus = heredero?;
    }
    Some(tab.focus)
}

fn solape(a0: usize, al: usize, b0: usize, bl: usize) -> usize {
    (a0 + al).min(b0 + bl).saturating_sub(a0.max(b0))
}

// Panel vecino de `pane` hacia `side`, por geometría: el más cercano que comparta borde; si hay varios, el que más se solape.
pub fn neighbor(tab: &Tab, pane: PaneId, side: Side, area: Rect) -> Option<PaneId> {
    let rs = rects(&tab.root, area);
    let r = rs.iter().find(|(i, _)| *i == pane)?.1;
    rs.iter()
        .filter(|(i, _)| *i != pane)
        .filter_map(|&(i, c)| {
            let (dist, sol) = match side {
                Side::Right => (c.x.checked_sub(r.x + r.w)?, solape(r.y, r.h, c.y, c.h)),
                Side::Left => (r.x.checked_sub(c.x + c.w)?, solape(r.y, r.h, c.y, c.h)),
                Side::Down => (c.y.checked_sub(r.y + r.h)?, solape(r.x, r.w, c.x, c.w)),
                Side::Up => (r.y.checked_sub(c.y + c.h)?, solape(r.x, r.w, c.x, c.w)),
            };
            (sol > 0).then_some((i, dist, sol))
        })
        .min_by_key(|&(_, d, s)| (d, std::cmp::Reverse(s)))
        .map(|t| t.0)
}

// Panel bajo el píxel (x, y). None si cae en un divisor o fuera.
#[cfg(test)] // main usa panel_bajo_mouse; esta queda probada como referencia
pub fn pane_at(tab: &Tab, area: Rect, x: f64, y: f64) -> Option<PaneId> {
    rects(&tab.root, area).into_iter().find(|(_, r)| r.contiene(x, y)).map(|(i, _)| i)
}

// Ruta a un divisor: false = bajar por `a`, true = por `b`; vacía = el divisor de la raíz.
pub type Divisor = Vec<bool>;

// Divisor bajo el píxel (con un poco de margen para agarrarlo).
pub fn divider_at(tab: &Tab, area: Rect, x: f64, y: f64) -> Option<Divisor> {
    fn rec(n: &Node, area: Rect, x: f64, y: f64, ruta: &mut Divisor) -> bool {
        let Node::Split { dir, ratio, a, b } = n else { return false };
        let (ra, rb, g) = partir(area, *dir, *ratio);
        let (gx, gy, gw, gh) = (g.x as f64 - AGARRE, g.y as f64 - AGARRE, g.w as f64 + 2.0 * AGARRE, g.h as f64 + 2.0 * AGARRE);
        if x >= gx && y >= gy && x < gx + gw && y < gy + gh {
            return true;
        }
        for (lado, hijo, r) in [(false, a, ra), (true, b, rb)] {
            ruta.push(lado);
            if rec(hijo, r, x, y, ruta) {
                return true;
            }
            ruta.pop();
        }
        false
    }
    let mut ruta = Vec::new();
    rec(&tab.root, area, x, y, &mut ruta).then_some(ruta)
}

// Nodo (y su rectángulo) al que lleva la ruta.
fn nodo<'a>(tab: &'a Tab, area: Rect, ruta: &[bool]) -> Option<(&'a Node, Rect)> {
    let (mut n, mut r) = (&tab.root, area);
    for &lado in ruta {
        let Node::Split { dir, ratio, a, b } = n else { return None };
        let (ra, rb, _) = partir(r, *dir, *ratio);
        (n, r) = if lado { (&**b, rb) } else { (&**a, ra) };
    }
    Some((n, r))
}

// Ratio que deja el divisor `ruta` bajo el puntero (x, y), sin recortar (set_ratio lo recorta).
pub fn ratio_en(tab: &Tab, area: Rect, ruta: &[bool], x: f64, y: f64) -> Option<f32> {
    let (Node::Split { dir, .. }, r) = nodo(tab, area, ruta)? else { return None };
    let (pos, ini, libre) = match dir {
        Dir::Horizontal => (x, r.x, r.w.saturating_sub(GAP)),
        Dir::Vertical => (y, r.y, r.h.saturating_sub(GAP)),
    };
    (libre > 0).then(|| ((pos - ini as f64 - GAP as f64 / 2.0) / libre as f64) as f32)
}

// Fija el ratio del divisor `ruta`, recortado para que ningún lado quede menor que `min` = (ancho, alto) en píxeles.
pub fn set_ratio(tab: &mut Tab, area: Rect, ruta: &[bool], ratio: f32, min: (usize, usize)) {
    let Some((Node::Split { dir, .. }, r)) = nodo(tab, area, ruta) else { return };
    let (libre, minimo) = match dir {
        Dir::Horizontal => (r.w.saturating_sub(GAP), min.0),
        Dir::Vertical => (r.h.saturating_sub(GAP), min.1),
    };
    let nuevo = if libre < 2 * minimo { 0.5 } else { ratio.clamp(minimo as f32 / libre as f32, 1.0 - minimo as f32 / libre as f32) };
    let mut n = &mut tab.root;
    for &lado in ruta {
        let Node::Split { a, b, .. } = n else { return };
        n = if lado { &mut **b } else { &mut **a };
    }
    if let Node::Split { ratio, .. } = n {
        *ratio = nuevo;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Rect = Rect { x: 0, y: 10, w: 104, h: 54 };

    fn r(x: usize, y: usize, w: usize, h: usize) -> Rect {
        Rect { x, y, w, h }
    }

    // Pestaña con un panel dividido a la derecha: (tab, izquierdo, derecho).
    fn dos() -> (Tab, PaneId, PaneId) {
        let mut t = Tab::new();
        let a = t.focus;
        let b = split(&mut t, a, Dir::Horizontal).unwrap();
        (t, a, b)
    }

    #[test]
    fn un_panel_ocupa_toda_el_area() {
        let t = Tab::new();
        assert_eq!(rects(&t.root, A), vec![(t.focus, A)]);
    }

    #[test]
    fn rects_con_hueco() {
        let (t, a, b) = dos();
        // 104 - 4 de hueco = 100 libres: 50 + 50
        assert_eq!(rects(&t.root, A), vec![(a, r(0, 10, 50, 54)), (b, r(54, 10, 50, 54))]);
        let mut t2 = t.clone();
        let c = split(&mut t2, b, Dir::Vertical).unwrap();
        // el derecho (x 54, w 50, h 54) se parte en vertical: 50 libres -> 25 + 25
        assert_eq!(rects(&t2.root, A), vec![(a, r(0, 10, 50, 54)), (b, r(54, 10, 50, 25)), (c, r(54, 39, 50, 25))]);
        assert_eq!(t2.focus, c); // el nuevo recibe el foco
    }

    #[test]
    fn split_de_panel_inexistente() {
        let mut t = Tab::new();
        assert_eq!(split(&mut t, 9999, Dir::Vertical), None);
        assert!(matches!(t.root, Node::Leaf(_)));
    }

    #[test]
    fn close_colapsa_al_hermano() {
        let (mut t, a, b) = dos();
        let c = split(&mut t, b, Dir::Vertical).unwrap();
        assert_eq!(close(&mut t, c), Some(b)); // el foco pasa al hermano
        assert_eq!(t.panes(), vec![a, b]);
        assert_eq!(close(&mut t, a), Some(b));
        assert_eq!(t.root, Node::Leaf(b)); // el padre desapareció: b ocupa todo
        assert_eq!(rects(&t.root, A), vec![(b, A)]);
        assert_eq!(close(&mut t, b), None); // pestaña vacía
    }

    #[test]
    fn close_de_otro_panel_conserva_el_foco() {
        let (mut t, a, b) = dos();
        t.focus = a;
        assert_eq!(close(&mut t, b), Some(a));
        assert_eq!(close(&mut t, 9999), Some(a)); // no existe: nada cambia
    }

    #[test]
    fn vecinos_por_geometria() {
        // a | (b sobre c)
        let (mut t, a, b) = dos();
        let c = split(&mut t, b, Dir::Vertical).unwrap();
        assert_eq!(neighbor(&t, a, Side::Right, A), Some(b)); // empate de solape: el primero
        assert_eq!(neighbor(&t, b, Side::Left, A), Some(a));
        assert_eq!(neighbor(&t, c, Side::Left, A), Some(a));
        assert_eq!(neighbor(&t, b, Side::Down, A), Some(c));
        assert_eq!(neighbor(&t, c, Side::Up, A), Some(b));
        assert_eq!(neighbor(&t, a, Side::Left, A), None);
        assert_eq!(neighbor(&t, a, Side::Up, A), None);
        assert_eq!(neighbor(&t, c, Side::Down, A), None);
        assert_eq!(neighbor(&t, c, Side::Right, A), None);
    }

    #[test]
    fn vecino_elige_el_que_mas_se_solapa() {
        // (a sobre b) | c, con a mucho más alto que b
        let mut t = Tab::new();
        let c0 = t.focus;
        let d = split(&mut t, c0, Dir::Horizontal).unwrap(); // c0 | d
        let b = split(&mut t, c0, Dir::Vertical).unwrap(); // (c0 sobre b) | d
        set_ratio(&mut t, A, &[false], 0.8, (4, 4));
        assert_eq!(neighbor(&t, d, Side::Left, A), Some(c0)); // c0 es más alto: solapa más con d
        assert_eq!(neighbor(&t, c0, Side::Down, A), Some(b));
    }

    #[test]
    fn panel_bajo_el_puntero() {
        let (t, a, b) = dos();
        assert_eq!(pane_at(&t, A, 10.0, 20.0), Some(a));
        assert_eq!(pane_at(&t, A, 60.0, 20.0), Some(b));
        assert_eq!(pane_at(&t, A, 51.0, 20.0), None); // en el divisor
        assert_eq!(pane_at(&t, A, 10.0, 5.0), None); // sobre el área (barra de pestañas)
        assert_eq!(pane_at(&t, A, 200.0, 20.0), None);
    }

    #[test]
    fn divisor_y_arrastre_con_limites() {
        let (mut t, a, b) = dos();
        assert_eq!(divider_at(&t, A, 51.0, 20.0), Some(vec![])); // el hueco es x 50..54
        assert_eq!(divider_at(&t, A, 48.0, 20.0), Some(vec![])); // con margen de agarre
        assert_eq!(divider_at(&t, A, 20.0, 20.0), None);
        // arrastrar a x=30: libre 100, (30 - 0 - 2) / 100
        let rt = ratio_en(&t, A, &[], 30.0, 20.0).unwrap();
        assert!((rt - 0.28).abs() < 1e-3);
        set_ratio(&mut t, A, &[], rt, (10, 3));
        assert_eq!(rects(&t.root, A)[0], (a, r(0, 10, 28, 54)));
        // mínimo 10 px: no se puede aplastar ningún lado
        set_ratio(&mut t, A, &[], -5.0, (10, 3));
        assert_eq!(rects(&t.root, A)[0].1.w, 10);
        set_ratio(&mut t, A, &[], 7.0, (10, 3));
        assert_eq!(rects(&t.root, A)[1], (b, r(94, 10, 10, 54)));
        // área demasiado chica para respetar el mínimo: vuelve al 50 %
        set_ratio(&mut t, r(0, 0, 20, 20), &[], 0.9, (10, 3));
        assert_eq!(rects(&t.root, r(0, 0, 20, 20))[0].1.w, 8);
    }

    #[test]
    fn zoom_y_huecos_de_divisores() {
        let (mut t, a, b) = dos();
        assert_eq!(visibles(&t, A, Some(b)), vec![(b, A)]); // zoom: ocupa toda el área
        assert_eq!(visibles(&t, A, Some(9999)).len(), 2); // zoom de otra pestaña: se ignora
        assert_eq!(visibles(&t, A, None), rects(&t.root, A));
        let c = split(&mut t, b, Dir::Vertical).unwrap();
        let ds = divisores(&t.root, A);
        assert_eq!(ds, vec![(vec![], Dir::Horizontal, r(50, 10, 4, 54)), (vec![true], Dir::Vertical, r(54, 35, 50, 4))]);
        // el divisor bajo el puntero (el que se resalta) es el de la lista con su ruta
        assert_eq!(divider_at(&t, A, 70.0, 36.0), Some(ds[1].0.clone()));
        let _ = (a, c);
    }

    #[test]
    fn divisor_anidado_por_ruta() {
        let (mut t, _, b) = dos();
        let _c = split(&mut t, b, Dir::Vertical).unwrap();
        // el divisor horizontal del hijo derecho: x 54..104, hueco en y 10+25 .. +4
        assert_eq!(divider_at(&t, A, 70.0, 36.0), Some(vec![true]));
        set_ratio(&mut t, A, &[true], 0.99, (4, 4)); // alto libre 50: máximo 46/50
        let rs = rects(&t.root, A);
        assert_eq!(rs[1].1.h, 46);
        assert_eq!(rs[2].1.h, 4);
    }

    #[test]
    fn foco_y_divisor_con_ventana_real() {
        // ventana 1600x1000 con barra de 36: el área empieza en y=36
        let area = r(0, 36, 1600, 964);
        let (t, a, b) = dos();
        assert_eq!(neighbor(&t, b, Side::Left, area), Some(a));
        assert_eq!(neighbor(&t, a, Side::Right, area), Some(b));
        assert_eq!(divider_at(&t, area, 798.0, 500.0), Some(vec![])); // el hueco es x 798..802
        assert_eq!(divider_at(&t, area, 400.0, 500.0), None);
        assert_eq!(pane_at(&t, area, 400.0, 500.0), Some(a));
        assert_eq!(pane_at(&t, area, 1200.0, 500.0), Some(b));
    }
}
