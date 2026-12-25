// Estado git de la carpeta de cada panel: `git status` en un hilo de fondo, como mucho uno en vuelo por panel.
use crate::App;
use crate::bg::{Bg, git_cmd, run_timeout};
use crate::layout::PaneId;
use crate::session::GitInfo;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;
use winit::event_loop::EventLoopProxy;

// None = no es un repo (o git falló / tardó más de 3 s).
pub fn status(cwd: &Path) -> Option<GitInfo> {
    let mut c = git_cmd(&["status", "--porcelain=v2", "--branch"]);
    c.current_dir(cwd);
    let mut g = run_timeout(c, Duration::from_secs(3)).map(|s| parse_porcelain_v2(&s))?;
    // sin commits no existe HEAD: se compara contra el árbol vacío
    // shortcut: el hash del árbol vacío es el de SHA-1; en repos SHA-256 sin commits queda +0 -0
    let diff = |rev: &'static str| {
        let mut c = git_cmd(&["diff", "--shortstat", rev]);
        c.current_dir(cwd);
        run_timeout(c, Duration::from_secs(3))
    };
    let corta = diff("HEAD").or_else(|| diff("4b825dc642cb6eb9a060e54bf8d69288fbd8904")).unwrap_or_default();
    (g.added, g.removed) = parse_shortstat(&corta);
    Some(g)
}

// " 3 files changed, 12 insertions(+), 4 deletions(-)" -> (12, 4). Vacío o sin una de las partes: 0.
pub fn parse_shortstat(s: &str) -> (u32, u32) {
    let (mut mas, mut menos) = (0, 0);
    for parte in s.split(',') {
        let n = parte.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
        if parte.contains("insertion") { mas = n } else if parte.contains("deletion") { menos = n }
    }
    (mas, menos)
}

// `git status --porcelain=v2 --branch`. Detached HEAD: `branch` es el hash corto. Sin upstream: ahead = behind = 0.
// staged = archivos con cambio en el índice (X != '.'), dirty = cambios sin añadir (Y != '.') o en conflicto; un archivo puede contar en ambos.
pub fn parse_porcelain_v2(s: &str) -> GitInfo {
    let mut g = GitInfo::default();
    let mut oid = "";
    for l in s.lines() {
        if let Some(r) = l.strip_prefix("# branch.oid ") {
            oid = r;
        } else if let Some(r) = l.strip_prefix("# branch.head ") {
            g.branch = r.to_string();
        } else if let Some(r) = l.strip_prefix("# branch.ab ") {
            let mut it = r.split(' ').filter_map(|x| x.get(1..)?.parse::<u32>().ok());
            (g.ahead, g.behind) = (it.next().unwrap_or(0), it.next().unwrap_or(0));
        } else if l.starts_with("1 ") || l.starts_with("2 ") {
            let mut xy = l[2..].chars();
            g.staged += u32::from(xy.next().is_some_and(|c| c != '.'));
            g.dirty += u32::from(xy.next().is_some_and(|c| c != '.'));
        } else if l.starts_with("u ") {
            g.dirty += 1;
        } else if l.starts_with("? ") {
            g.untracked += 1;
        }
    }
    if g.branch == "(detached)" {
        g.branch = oid.chars().take(7).collect();
    }
    g
}

// Coalesce: un `git status` en vuelo por panel; si llega otro pedido mientras tanto, se repite al terminar (con la carpeta más nueva).
pub struct Refresh {
    bg: Bg<(PaneId, Option<GitInfo>)>,
    busy: HashSet<PaneId>,
    again: HashMap<PaneId, PathBuf>,
}

impl Refresh {
    pub fn new(proxy: EventLoopProxy<()>) -> Refresh {
        Refresh { bg: Bg::new(proxy), busy: HashSet::new(), again: HashMap::new() }
    }

    pub fn pedir(&mut self, id: PaneId, cwd: PathBuf) {
        if !self.busy.insert(id) {
            self.again.insert(id, cwd);
            return;
        }
        self.bg.spawn(move || (id, status(&cwd)));
    }

    // Resultados listos (llamar desde pump). Relanza los pedidos que quedaron esperando.
    pub fn recoger(&mut self) -> Vec<(PaneId, Option<GitInfo>)> {
        let v = self.bg.drain();
        for (id, _) in &v {
            self.busy.remove(id);
            if let Some(c) = self.again.remove(id) {
                self.pedir(*id, c);
            }
        }
        v
    }
}

impl App {
    // Pide el git del panel `id` (si la ventana no tiene foco no se hace nada: al volver se refresca el panel activo).
    pub fn git_pedir(&mut self, id: PaneId) {
        if !self.win_focus {
            return;
        }
        let Some(s) = self.sessions.get_mut(&id) else { return };
        match s.cwd() {
            Some(c) => self.git.pedir(id, c),
            None => s.git = None,
        }
    }

    // Tras parsear salida del panel: carpeta nueva (OSC 7) o comando terminado (OSC 133 D) -> refresca git; el resto de eventos se descarta
    // (campana y notificaciones se pasan a `claude_eventos`).
    pub fn sesion_eventos(&mut self, id: PaneId) {
        let Some(s) = self.sessions.get_mut(&id) else { return };
        let hecho = s.events.iter().any(|e| matches!(e, crate::grid::GridEvent::CommandDone { .. }));
        let evs = std::mem::take(&mut s.events);
        let nueva = s.git_cwd != s.grid.cwd;
        if nueva {
            s.git_cwd = s.grid.cwd.clone();
        }
        for e in &evs {
            if let crate::grid::GridEvent::CommandDone { cmd, exit } = e {
                self.historial_registrar(id, cmd, *exit);
            }
        }
        if hecho || nueva {
            self.git_pedir(id);
        }
        self.claude_eventos(id, evs); // campana / OSC 9 / 777 (claude.rs)
    }

    // Guarda en cada sesión lo que terminaron los hilos de fondo (se llama desde pump, justo antes de dibujar).
    pub fn git_recoger(&mut self) {
        for (id, g) in self.git.recoger() {
            if let Some(s) = self.sessions.get_mut(&id) {
                s.git = g;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rama_con_upstream_y_cambios() {
        let s = "# branch.oid 1234567890abcdef\n# branch.head main\n# branch.upstream origin/main\n# branch.ab +2 -1\n\
1 M. N... 100644 100644 100644 aaa bbb staged.rs\n1 .M N... 100644 100644 100644 aaa bbb dirty.rs\n1 MM N... 100644 100644 100644 aaa bbb both.rs\n\
2 R. N... 100644 100644 100644 aaa bbb R100 new.rs\told.rs\nu UU N... 1 2 3 4 aaa bbb ccc conflict.rs\n? a.txt\n? b.txt\n! ignored.o\n";
        let g = parse_porcelain_v2(s);
        assert_eq!(g, GitInfo { branch: "main".into(), ahead: 2, behind: 1, staged: 3, dirty: 3, untracked: 2, ..Default::default() });
    }

    #[test]
    fn shortstat() {
        assert_eq!(parse_shortstat(" 3 files changed, 12 insertions(+), 4 deletions(-)\n"), (12, 4));
        assert_eq!(parse_shortstat(" 1 file changed, 5 insertions(+)\n"), (5, 0));
        assert_eq!(parse_shortstat(" 2 files changed, 7 deletions(-)\n"), (0, 7));
        assert_eq!(parse_shortstat(" 1 file changed, 1 insertion(+), 1 deletion(-)\n"), (1, 1));
        assert_eq!(parse_shortstat(""), (0, 0));
    }

    #[test]
    fn detached_y_sin_upstream() {
        let g = parse_porcelain_v2("# branch.oid abcdef0123456789\n# branch.head (detached)\n");
        assert_eq!(g, GitInfo { branch: "abcdef0".into(), ..Default::default() });
        let g = parse_porcelain_v2("# branch.oid abc\n# branch.head feat/x\n? nuevo\n");
        assert_eq!((g.branch.as_str(), g.ahead, g.behind, g.untracked), ("feat/x", 0, 0, 1));
        assert_eq!(parse_porcelain_v2(""), GitInfo::default());
    }

    #[test]
    fn status_real_en_repo_temporal() {
        let d = std::env::temp_dir().join(format!("cs git test {}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(status(&d).is_none()); // fuera de un repo
        let ok = |a: &[&str]| std::process::Command::new("git").arg("-C").arg(&d).args(a).output().unwrap().status.success();
        if ok(&["init", "-q", "-b", "trunk"]) {
            std::fs::write(d.join("f"), "x").unwrap();
            let g = status(&d).unwrap();
            assert_eq!((g.branch.as_str(), g.untracked), ("trunk", 1));
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
}
