// Historial de comandos por proyecto (⌘Y). Cada comando terminado (OSC 133, GridEvent::CommandDone) se anota en
// ~/.config/terminal/history/<nombre>-<hash>.tsv: `ts \t exit \t cwd \t comando` (tab/salto escapados).
// Proyecto = raíz git del cwd del panel, o la carpeta misma si no hay repo. Jamás toca ~/.zsh_history.
use crate::layout::PaneId;
use crate::overlay::Fila;
use crate::App;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const MAX_LINEAS: usize = 5000; // al pasarlo se reescribe dejando las últimas CONSERVA
const CONSERVA: usize = 4000;
const REVISAR_DESDE: u64 = 256 * 1024; // el conteo de líneas solo se hace si el archivo pesa más que esto

#[derive(Debug, PartialEq, Clone)]
struct Ent {
    ts: u64,
    exit: i32,
    cwd: String,
    cmd: String,
}

fn escapar(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r")
}

fn desescapar(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            o.push(c);
            continue;
        }
        match it.next() {
            Some('t') => o.push('\t'),
            Some('n') => o.push('\n'),
            Some('r') => o.push('\r'),
            Some(x) => o.push(x),
            None => o.push('\\'),
        }
    }
    o
}

fn codificar(e: &Ent) -> String {
    format!("{}\t{}\t{}\t{}", e.ts, e.exit, escapar(&e.cwd), escapar(&e.cmd))
}

fn decodificar(l: &str) -> Option<Ent> {
    let mut p = l.splitn(4, '\t');
    Some(Ent { ts: p.next()?.parse().ok()?, exit: p.next()?.parse().ok()?, cwd: desescapar(p.next()?), cmd: desescapar(p.next()?) })
}

// Raíz del proyecto: primer ancestro con `.git` (archivo o carpeta) sin llegar a `home`; si no hay, la carpeta misma.
fn raiz(cwd: &Path, home: Option<&Path>) -> PathBuf {
    for a in cwd.ancestors() {
        if a.parent().is_none() || Some(a) == home {
            break;
        }
        if a.join(".git").exists() {
            return a.to_path_buf();
        }
    }
    cwd.to_path_buf()
}

thread_local! { static RAICES: std::cell::RefCell<HashMap<PathBuf, PathBuf>> = Default::default(); }

// shortcut: la raíz queda en caché por cwd todo el proceso; si se hace `git init` en una carpeta ya vista no se entera hasta reiniciar.
fn raiz_cache(cwd: &Path) -> PathBuf {
    RAICES.with(|c| {
        c.borrow_mut().entry(cwd.to_path_buf()).or_insert_with(|| raiz(cwd, std::env::var_os("HOME").as_deref().map(Path::new))).clone()
    })
}

// FNV-1a: estable entre versiones de Rust (DefaultHasher no lo garantiza), y el nombre del archivo no puede cambiar.
fn archivo(dir: &Path, raiz: &Path) -> PathBuf {
    let h = raiz.to_string_lossy().bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    let n: String = raiz.file_name().map_or("root".into(), |n| n.to_string_lossy().into_owned())
        .chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    dir.join(format!("{n}-{:08x}.tsv", h as u32))
}

// Anotar solo lo que vale: no vacío, sin espacio inicial (convención HIST_IGNORE_SPACE), distinto del anterior.
fn debe_anotar(cmd: &str, anterior: Option<&str>) -> bool {
    !cmd.trim().is_empty() && !cmd.starts_with(' ') && anterior != Some(cmd)
}

fn ultimo_cmd(f: &Path) -> Option<String> {
    let mut fh = std::fs::File::open(f).ok()?;
    let n = fh.metadata().ok()?.len();
    fh.seek(SeekFrom::Start(n.saturating_sub(8192))).ok()?;
    let mut b = Vec::new();
    fh.read_to_end(&mut b).ok()?;
    let t = String::from_utf8_lossy(&b);
    decodificar(t.trim_end().rsplit('\n').next()?).map(|e| e.cmd)
}

#[cfg(unix)]
fn abrir_anexar(f: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(f)
}

#[cfg(unix)]
fn crear_dir(d: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(d)
}

fn recortar(f: &Path) {
    if std::fs::metadata(f).map_or(true, |m| m.len() < REVISAR_DESDE) {
        return;
    }
    let Ok(t) = std::fs::read_to_string(f) else { return };
    let l: Vec<&str> = t.lines().collect();
    if l.len() > MAX_LINEAS {
        let nuevo: String = l[l.len() - CONSERVA..].iter().map(|x| format!("{x}\n")).collect();
        let tmp = f.with_extension("tmp");
        let _ = std::fs::remove_file(&tmp);
        if abrir_anexar(&tmp).and_then(|mut fh| fh.write_all(nuevo.as_bytes())).is_ok() {
            let _ = std::fs::rename(&tmp, f); // el tmp ya nace 0600 y el rename lo conserva
        }
    }
}

// Devuelve true si escribió. Funciones puras sobre `dir` para poder probarlas sin tocar ~/.config.
fn anotar(dir: &Path, raiz: &Path, e: &Ent) -> bool {
    let f = archivo(dir, raiz);
    if !debe_anotar(&e.cmd, ultimo_cmd(&f).as_deref()) || crear_dir(dir).is_err() {
        return false;
    }
    let ok = abrir_anexar(&f).and_then(|mut fh| writeln!(fh, "{}", codificar(e))).is_ok();
    recortar(&f);
    ok
}

// Comandos del proyecto, el más nuevo primero y sin repetidos (queda el más nuevo).
fn leer(dir: &Path, raiz: &Path) -> Vec<Ent> {
    let t = std::fs::read_to_string(archivo(dir, raiz)).unwrap_or_default();
    let mut visto = std::collections::HashSet::new();
    t.lines().rev().filter_map(decodificar).filter(|e| visto.insert(e.cmd.clone())).collect()
}

// "now", "2m", "3h", "5d".
fn edad(ahora: u64, ts: u64) -> String {
    match ahora.saturating_sub(ts) {
        0..=59 => "now".into(),
        s @ 60..=3599 => format!("{}m", s / 60),
        s @ 3600..=86399 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86400),
    }
}

fn ahora() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn dir_historial() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".config/terminal/history"))
}

impl App {
    // Una línea por comando terminado; una sola escritura pequeña, la raíz sale de caché.
    pub fn historial_registrar(&mut self, id: PaneId, cmd: &str, exit: Option<i32>) {
        let (Some(dir), Some(cwd)) = (dir_historial(), self.sessions.get(&id).and_then(|s| s.cwd())) else { return };
        let e = Ent { ts: ahora(), exit: exit.unwrap_or(0), cwd: cwd.to_string_lossy().into_owned(), cmd: cmd.trim_end().to_string() };
        anotar(&dir, &raiz_cache(&cwd), &e);
    }

    pub fn historial_proyecto(&mut self) {
        let (Some(dir), Some(cwd)) = (dir_historial(), self.sessions.get(&self.foco()).and_then(|s| s.cwd())) else {
            return self.avisar(vec!["history needs the shell folder (open a new prompt first)".into()], false); // sin OSC 7 aún: antes salía en silencio
        };
        let r = raiz_cache(&cwd);
        let v = leer(&dir, &r);
        if v.is_empty() {
            return self.avisar(vec!["no history for this project yet".into()], false);
        }
        let ya = ahora();
        let filas = v.iter().map(|e| Fila { label: e.cmd.clone(), hint: format!("{}{}", if e.exit != 0 { "✗ " } else { "" }, edad(ya, e.ts)), color: (e.exit != 0).then_some(crate::overlay::ROJO) }).collect();
        self.hist_cmds = v.into_iter().map(|e| e.cmd).collect();
        let nombre = r.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.overlay.abrir("historial", &format!("History · {nombre}"), filas, true);
        self.redraw();
    }

    // Igual que la paleta (⌘P): se escribe sin salto de línea para editarlo; Cmd+Enter lo corre.
    pub fn historial_elegido(&mut self, i: usize, alt: bool) {
        let Some(c) = self.hist_cmds.get(i) else { return };
        let b = format!("{c}{}", if alt { "\r" } else { "" });
        self.escribir(b.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cs-hist-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn ent(cmd: &str, ts: u64, exit: i32) -> Ent {
        Ent { ts, exit, cwd: "/x".into(), cmd: cmd.into() }
    }

    #[test]
    fn raiz_git_dir_archivo_y_sin_repo() {
        let t = tmp("raiz");
        let (a, b, c) = (t.join("a"), t.join("b/sub/deep"), t.join("c/x"));
        std::fs::create_dir_all(a.join(".git")).unwrap();
        std::fs::create_dir_all(a.join("src/x")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(t.join("b/.git"), "gitdir: ../elsewhere").unwrap(); // worktree
        std::fs::create_dir_all(&c).unwrap();
        assert_eq!(raiz(&a.join("src/x"), None), a);
        assert_eq!(raiz(&b, None), t.join("b"));
        assert_eq!(raiz(&c, Some(&t)), c); // sin repo: la carpeta
        // el home no cuenta como raíz aunque tenga .git
        std::fs::create_dir_all(t.join(".git")).unwrap();
        assert_eq!(raiz(&c, Some(&t)), c);
    }

    #[test]
    fn linea_ida_y_vuelta() {
        let e = Ent { ts: 5, exit: 130, cwd: "/a b\tc".into(), cmd: "echo 'a\tb'\nx \\n \\ y\r".into() };
        let l = codificar(&e);
        assert!(!l.contains('\n') && l.matches('\t').count() == 3);
        assert_eq!(decodificar(&l), Some(e));
        assert_eq!(decodificar("basura"), None);
    }

    #[test]
    fn reglas_de_omision() {
        assert!(!debe_anotar("", None));
        assert!(!debe_anotar("   ", None));
        assert!(!debe_anotar(" secreto", None));
        assert!(!debe_anotar("ls", Some("ls")));
        assert!(debe_anotar("ls", Some("pwd")));
        let (d, r) = (tmp("omite"), PathBuf::from("/p/proj"));
        assert!(anotar(&d, &r, &ent("ls", 1, 0)));
        assert!(!anotar(&d, &r, &ent("ls", 2, 0)));
        assert!(!anotar(&d, &r, &ent(" x", 3, 0)));
        assert!(anotar(&d, &r, &ent("pwd", 4, 1)));
        assert!(anotar(&d, &r, &ent("ls", 5, 0))); // repetido pero no consecutivo
        assert_eq!(std::fs::read_to_string(archivo(&d, &r)).unwrap().lines().count(), 3);
    }

    #[test]
    fn orden_y_dedup() {
        let (d, r) = (tmp("orden"), PathBuf::from("/p/proj"));
        for (i, c) in ["a", "b", "a", "c"].iter().enumerate() {
            anotar(&d, &r, &ent(c, i as u64, i as i32));
        }
        let v = leer(&d, &r);
        assert_eq!(v.iter().map(|e| e.cmd.as_str()).collect::<Vec<_>>(), ["c", "a", "b"]);
        assert_eq!(v[1].ts, 2); // se queda la copia más nueva
    }

    #[test]
    fn archivo_distingue_rutas_y_permisos() {
        let d = tmp("perm");
        let (a, b) = (archivo(&d, Path::new("/x/app")), archivo(&d, Path::new("/y/app")));
        assert_ne!(a, b);
        assert!(a.file_name().unwrap().to_string_lossy().starts_with("app-"));
        anotar(&d, Path::new("/x/app"), &ent("ls", 1, 0));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&a).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn recorte() {
        let (d, r) = (tmp("cap"), PathBuf::from("/p/big"));
        let f = archivo(&d, &r);
        let relleno = "x".repeat(60);
        let txt: String = (0..5200).map(|i| format!("{}\n", codificar(&ent(&format!("c{i} {relleno}"), i, 0)))).collect();
        std::fs::write(&f, txt).unwrap();
        recortar(&f);
        let l: Vec<String> = std::fs::read_to_string(&f).unwrap().lines().map(String::from).collect();
        assert_eq!(l.len(), CONSERVA);
        assert!(l.last().unwrap().contains("c5199 "));
        assert!(l[0].contains("c1200 "));
    }

    #[test]
    fn edades() {
        assert_eq!(edad(100, 100), "now");
        assert_eq!(edad(220, 100), "2m");
        assert_eq!(edad(100 + 3 * 3600, 100), "3h");
        assert_eq!(edad(100 + 5 * 86400, 100), "5d");
        assert_eq!(edad(10, 100), "now");
    }
}

// Para la paleta (⌘P): comandos del proyecto del cwd, más nuevo primero, sin repetidos, máximo `max`.
pub fn comandos_proyecto(cwd: &Path, max: usize) -> Vec<String> {
    let Some(dir) = dir_historial() else { return vec![] };
    leer(&dir, &raiz_cache(cwd)).into_iter().take(max).map(|e| e.cmd).collect()
}
