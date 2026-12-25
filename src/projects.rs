// Lanzador de proyectos (Cmd+O) y disposiciones guardadas por proyecto.
// Solo lee/escribe ~/.config/terminal/projects/ (recientes + <proyecto>.layout); jamás un archivo de dentro de un repo.
use crate::layout::{self, Dir, Node, PaneId, Tab};
use crate::overlay::Fila;
use crate::palette::Act;
use crate::App;
use std::path::{Path, PathBuf};

const MAX_RECIENTES: usize = 50;

// ---- git sin subproceso ----

// Rama de un `.git/HEAD`: `ref: refs/heads/x` -> x, hash suelto -> 7 primeros caracteres, ilegible -> None.
fn rama_de_head(head: &str) -> Option<String> {
    let h = head.trim();
    match h.strip_prefix("ref: ") {
        Some(r) => Some(r.strip_prefix("refs/heads/").unwrap_or(r).to_string()),
        None if h.len() >= 7 && h.bytes().all(|b| b.is_ascii_hexdigit()) => Some(h[..7].to_string()),
        None => None,
    }
}

// shortcut: si `.git` es un archivo (worktree/submódulo) no se sigue el `gitdir:`; no hay rama. Subir si se usan worktrees.
fn rama(dir: &Path) -> Option<String> {
    rama_de_head(&std::fs::read_to_string(dir.join(".git/HEAD")).ok()?)
}

// Raíz git de `desde` (sube hasta encontrar `.git`).
fn raiz_git(desde: &Path) -> Option<PathBuf> {
    desde.ancestors().find(|d| d.join(".git").exists()).map(Path::to_path_buf)
}

// Carpetas con `.git` directamente dentro de `dir` (un nivel), ordenadas por nombre.
fn escanear(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.join(".git").exists()).collect())
        .unwrap_or_default();
    v.sort_by_key(|p| p.file_name().map(|n| n.to_ascii_lowercase()));
    v
}

// ---- recientes: líneas `ruta<TAB>unix_ts`, la más nueva primero ----

fn dir_config() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".config/terminal/projects"))
}

fn recientes_parse(txt: &str) -> Vec<(String, u64)> {
    txt.lines().filter_map(|l| { let (p, t) = l.split_once('\t')?; Some((p.to_string(), t.trim().parse().ok()?)) }).collect()
}

// Pone `ruta` al frente con `ts` (sin duplicados) y recorta a MAX_RECIENTES.
fn recientes_con(mut v: Vec<(String, u64)>, ruta: &str, ts: u64) -> Vec<(String, u64)> {
    v.retain(|(p, _)| p != ruta);
    v.insert(0, (ruta.to_string(), ts));
    v.truncate(MAX_RECIENTES);
    v
}

fn recientes_leer(dir: &Path) -> Vec<(String, u64)> {
    let mut v = recientes_parse(&std::fs::read_to_string(dir.join("recent")).unwrap_or_default());
    v.sort_by_key(|(_, t)| std::cmp::Reverse(*t));
    v
}

fn recientes_anotar(dir: &Path, ruta: &str, ts: u64) {
    let v = recientes_con(recientes_leer(dir), ruta, ts);
    let txt: String = v.iter().map(|(p, t)| format!("{p}\t{t}\n")).collect();
    if std::fs::create_dir_all(dir).is_ok() {
        let _ = std::fs::write(dir.join("recent"), txt);
    }
}

fn ahora() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

// "just now", "5m ago", "2h ago", "3d ago".
fn hace(ahora: u64, ts: u64) -> String {
    let s = ahora.saturating_sub(ts);
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{}m ago", s / 60),
        3600..=86399 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86400),
    }
}

// Filas del overlay: recientes primero (más nuevo arriba), luego el resto por nombre. Devuelve (rutas, filas) alineadas.
fn filas(proyectos: Vec<PathBuf>, rec: &[(String, u64)], ahora: u64) -> (Vec<PathBuf>, Vec<Fila>) {
    let ts = |p: &PathBuf| rec.iter().find(|(r, _)| Path::new(r) == p).map(|(_, t)| *t);
    let mut v: Vec<(PathBuf, Option<u64>)> = proyectos.into_iter().map(|p| { let t = ts(&p); (p, t) }).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1)); // estable: None al final y conserva el orden alfabético
    let filas = v.iter().map(|(p, t)| {
        let nombre = p.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let partes: Vec<String> = rama(p).into_iter().chain(t.map(|t| format!("opened {}", hace(ahora, t)))).collect();
        Fila { label: nombre, hint: partes.join(" · "), ..Default::default() }
    }).collect();
    (v.into_iter().map(|x| x.0).collect(), filas)
}

// ---- disposición guardada ----
// Formato (un panel por línea, comentarios con `#`):
//   pane: <comando>                          el panel 1 (raíz)
//   split <right|down> <ratio> of <N>: <cmd> parte el panel N; el panel nuevo (right/down) toma el siguiente número
// Los paneles se numeran 1, 2, 3… en el orden de las líneas. `of N` es opcional (por defecto, el último creado);
// el ratio (0.1–0.9) es la parte del espacio para el panel N. El comando puede ir vacío.
#[derive(Debug, PartialEq, Clone)]
struct Paso {
    parte: Option<(Dir, f32, usize)>, // None = el panel raíz; Some = (dirección, ratio, panel que se parte, base 1)
    cmd: String,
}

fn serializar(pasos: &[Paso]) -> String {
    let mut s = String::from("# conceptShell layout\n");
    for p in pasos {
        match p.parte {
            None => s += &format!("pane: {}\n", p.cmd),
            Some((d, r, de)) => s += &format!("split {} {r} of {de}: {}\n", if d == Dir::Horizontal { "right" } else { "down" }, p.cmd),
        }
    }
    s
}

fn parsear(txt: &str) -> Option<Vec<Paso>> {
    let mut v: Vec<Paso> = Vec::new();
    for l in txt.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (cab, cmd) = l.split_once(':')?;
        let cmd = cmd.trim().to_string();
        let mut w = cab.split_whitespace();
        match (w.next()?, v.is_empty()) {
            ("pane", true) => v.push(Paso { parte: None, cmd }),
            ("split", false) => {
                let d = match w.next()? { "right" => Dir::Horizontal, "down" => Dir::Vertical, _ => return None };
                let r: f32 = w.next()?.parse().ok().filter(|r: &f32| (0.1..=0.9).contains(r))?;
                let de = match w.next() { Some("of") => w.next()?.parse().ok()?, None => v.len(), _ => return None };
                if de == 0 || de > v.len() || w.next().is_some() {
                    return None;
                }
                v.push(Paso { parte: Some((d, r, de)), cmd });
            }
            _ => return None,
        }
    }
    (!v.is_empty()).then_some(v)
}

// Árbol -> pasos (paneles numerados por orden de creación). `cmd_de` da el comando de cada panel.
fn pasos_de(n: &Node, cmd_de: &dyn Fn(PaneId) -> String) -> Vec<Paso> {
    fn rec(n: &Node, id: usize, pasos: &mut Vec<Paso>, cmd_de: &dyn Fn(PaneId) -> String) {
        match n {
            Node::Leaf(p) => pasos[id - 1].cmd = cmd_de(*p),
            Node::Split { dir, ratio, a, b } => {
                pasos.push(Paso { parte: Some((*dir, *ratio, id)), cmd: String::new() });
                let nuevo = pasos.len();
                rec(a, id, pasos, cmd_de);
                rec(b, nuevo, pasos, cmd_de);
            }
        }
    }
    let mut pasos = vec![Paso { parte: None, cmd: String::new() }];
    rec(n, 1, &mut pasos, cmd_de);
    pasos
}

// Pasos -> pestaña con ids nuevos; devuelve también el id de cada panel (índice = número - 1).
fn pestana_de(pasos: &[Paso]) -> (Tab, Vec<PaneId>) {
    let mut tab = Tab::new();
    let mut ids = vec![tab.focus];
    for p in &pasos[1..] {
        let Some((dir, ratio, de)) = p.parte else { continue };
        let Some(nuevo) = layout::split(&mut tab, ids[de - 1], dir) else { continue };
        fijar_ratio(&mut tab.root, ids[de - 1], ratio);
        ids.push(nuevo);
    }
    tab.focus = ids[0];
    (tab, ids)
}

// Pone `ratio` al Split que acaba de crear `split` sobre `pane` (su hijo `a` es esa hoja).
fn fijar_ratio(n: &mut Node, pane: PaneId, r: f32) {
    if let Node::Split { ratio, a, b, .. } = n {
        if **a == Node::Leaf(pane) {
            *ratio = r;
        } else {
            fijar_ratio(a, pane, r);
            fijar_ratio(b, pane, r);
        }
    }
}

impl App {
    pub fn proyectos(&mut self, a: Act) {
        if a == Act::SaveLayout {
            return self.guardar_layout();
        }
        let raiz = PathBuf::from(&self.cfg.projects_dir);
        let rec = dir_config().map(|d| recientes_leer(&d)).unwrap_or_default();
        // shortcut: escaneo síncrono (un read_dir + un stat por carpeta); si projects_dir es lento (red), pasarlo a bg.rs.
        let (rutas, filas) = filas(escanear(&raiz), &rec, ahora());
        if filas.is_empty() {
            return self.avisar(vec![format!("no git projects in {}", raiz.display())], true);
        }
        self.proyectos = rutas;
        self.overlay.abrir("proyectos", "Open project", filas, true);
        self.redraw();
    }

    pub fn proyecto_elegido(&mut self, i: usize, alt: bool) {
        let Some(ruta) = self.proyectos.get(i).cloned() else { return };
        if let Some(d) = dir_config() {
            recientes_anotar(&d, &ruta.to_string_lossy(), ahora());
        }
        if alt {
            return self.split_cwd(Dir::Horizontal, Some(ruta)); // Cmd+Enter: sin disposición, un panel al lado
        }
        let nombre = ruta.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let pasos = dir_config()
            .and_then(|d| std::fs::read_to_string(d.join(format!("{nombre}.layout"))).ok())
            .and_then(|t| parsear(&t))
            .unwrap_or_else(|| vec![Paso { parte: None, cmd: String::new() }]);
        self.abrir_proyecto(&ruta, &pasos);
    }

    fn abrir_proyecto(&mut self, ruta: &Path, pasos: &[Paso]) {
        let Some(area) = self.area() else { return };
        let (tab, ids) = pestana_de(pasos);
        for (id, r) in layout::rects(&tab.root, area) {
            let Some(s) = self.crear_sesion(r, Some(ruta.to_path_buf())) else { return };
            self.sessions.insert(id, s);
        }
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.zoom = None;
        self.drag_pane = None;
        self.relayout();
        self.foco_cambio();
        for (id, p) in ids.iter().zip(pasos) {
            if let (false, Some(s)) = (p.cmd.is_empty(), self.sessions.get_mut(id)) {
                s.write(format!("{}\n", p.cmd).as_bytes()); // el shell lo lee cuando arranca
            }
        }
    }

    fn guardar_layout(&mut self) {
        let cwd = self.sess().cwd();
        let (Some(raiz), Some(dir)) = (cwd.as_deref().and_then(raiz_git), dir_config()) else {
            return self.avisar(vec!["save layout: the focused pane is not inside a git project".into()], true);
        };
        let nombre = raiz.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let pasos = pasos_de(&self.tabs[self.active].root, &|p| self.sessions.get(&p).map(|s| s.last_cmd.clone()).unwrap_or_default());
        let r = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(format!("{nombre}.layout")), serializar(&pasos)));
        match r {
            Ok(()) => self.avisar(vec![format!("layout saved: {nombre} ({} panes)", pasos.len())], false),
            Err(e) => self.avisar(vec![format!("save layout: {e}")], true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cs_proj_{n}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn head_rama_detached_o_ausente() {
        assert_eq!(rama_de_head("ref: refs/heads/feat/x\n").as_deref(), Some("feat/x"));
        assert_eq!(rama_de_head("0123456789abcdef0123456789abcdef01234567\n").as_deref(), Some("0123456"));
        assert_eq!(rama_de_head("basura"), None);
        assert_eq!(rama_de_head(""), None);
        assert_eq!(rama(Path::new("/no/existe")), None);
    }

    #[test]
    fn recientes_orden_tope_y_archivo() {
        let v = recientes_con(vec![("a".into(), 1), ("b".into(), 2)], "a", 9);
        assert_eq!(v, vec![("a".to_string(), 9), ("b".to_string(), 2)]); // sin duplicados, al frente
        let mut v = Vec::new();
        for i in 0..60 {
            v = recientes_con(v, &format!("p{i}"), i);
        }
        assert_eq!((v.len(), v[0].0.as_str()), (50, "p59"));
        let d = tmp("rec");
        recientes_anotar(&d, "/x/uno", 10);
        recientes_anotar(&d, "/x/dos", 20);
        recientes_anotar(&d, "/x/uno", 30);
        assert_eq!(recientes_leer(&d), vec![("/x/uno".to_string(), 30), ("/x/dos".to_string(), 20)]);
        assert!(recientes_leer(&d.join("nada")).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn tiempo_relativo() {
        assert_eq!(hace(100, 100), "just now");
        assert_eq!(hace(1000, 700), "5m ago");
        assert_eq!(hace(10000, 2800), "2h ago");
        assert_eq!(hace(500000, 0), "5d ago");
        assert_eq!(hace(5, 10), "just now"); // reloj atrasado
    }

    #[test]
    fn escaneo_y_filas() {
        let d = tmp("scan");
        for (n, head) in [("zeta", Some("ref: refs/heads/main\n")), ("alfa", Some("ref: refs/heads/dev\n")), ("beta", None)] {
            std::fs::create_dir_all(d.join(n).join(".git")).unwrap();
            if let Some(h) = head {
                std::fs::write(d.join(n).join(".git/HEAD"), h).unwrap();
            }
        }
        std::fs::create_dir_all(d.join("sin_git")).unwrap();
        std::fs::write(d.join("archivo"), "x").unwrap();
        let ps = escanear(&d);
        assert_eq!(ps.iter().map(|p| p.file_name().unwrap().to_str().unwrap()).collect::<Vec<_>>(), ["alfa", "beta", "zeta"]);
        let rec = vec![(d.join("zeta").to_string_lossy().into_owned(), 940)];
        let (rutas, f) = filas(ps, &rec, 1000);
        assert_eq!(f.iter().map(|x| x.label.as_str()).collect::<Vec<_>>(), ["zeta", "alfa", "beta"]); // reciente primero
        assert_eq!(f[0].hint, "main · opened 1m ago");
        assert_eq!((f[1].hint.as_str(), f[2].hint.as_str()), ("dev", ""));
        assert_eq!(rutas[0], d.join("zeta"));
        assert_eq!(raiz_git(&d.join("alfa/src/x")), Some(d.join("alfa")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn layout_ida_y_vuelta() {
        // a | (b sobre (c | d)), con ratios distintos
        let mut t = Tab::new();
        let a = t.focus;
        let b = layout::split(&mut t, a, Dir::Horizontal).unwrap();
        fijar_ratio(&mut t.root, a, 0.3);
        let c = layout::split(&mut t, b, Dir::Vertical).unwrap();
        fijar_ratio(&mut t.root, b, 0.6);
        let d = layout::split(&mut t, c, Dir::Horizontal).unwrap();
        let cmd = |p: PaneId| if p == a { "npm run dev".to_string() } else if p == d { "tail -f log.txt".into() } else { String::new() };
        let pasos = pasos_de(&t.root, &cmd);
        let txt = serializar(&pasos);
        assert!(txt.starts_with("# conceptShell layout\npane: npm run dev\nsplit right 0.3 of 1: \n"));
        let leidos = parsear(&txt).unwrap();
        assert_eq!(leidos, pasos);
        let (t2, ids) = pestana_de(&leidos);
        let area = layout::Rect { x: 0, y: 0, w: 1000, h: 600 };
        let w = |t: &Tab| layout::rects(&t.root, area).into_iter().map(|(_, r)| r).collect::<Vec<_>>();
        assert_eq!(w(&t2), w(&t)); // misma geometría = mismo árbol
        assert_eq!((t2.focus, ids.len()), (ids[0], 4));
        assert_eq!(pasos_de(&t2.root, &|_| String::new()).len(), 4);
    }

    #[test]
    fn layout_parse_rechaza_basura() {
        let ej = "# x\npane: npm run dev\nsplit right 0.5: cargo test\nsplit down 0.5 of 2: tail -f log.txt\n";
        let p = parsear(ej).unwrap();
        assert_eq!(p[1].parte, Some((Dir::Horizontal, 0.5, 1)));
        assert_eq!(p[2].parte, Some((Dir::Vertical, 0.5, 2)));
        assert_eq!(p[2].cmd, "tail -f log.txt");
        assert_eq!(parsear("pane:\n").unwrap()[0].cmd, ""); // comando vacío
        for mal in ["", "# nada", "split right 0.5: x", "pane: a\nsplit up 0.5: b", "pane: a\nsplit right 2: b", "pane: a\nsplit right 0.5 of 3: b", "pane: a\npane: b", "pane a"] {
            assert_eq!(parsear(mal), None, "{mal}");
        }
    }
}
