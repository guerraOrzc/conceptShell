// PR/CI de la rama actual (⌘⇧P) con `gh`: abre el overlay "pr" con "Loading…" y reemplaza las filas cuando el hilo de fondo termina.
use crate::App;
use crate::bg::{Bg, git_cmd, run_timeout};
use crate::overlay::{AMARILLO, Fila, GRIS, ROJO, VERDE};
use serde_json::Value;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use winit::event_loop::EventLoopProxy;

const LIMITE: Duration = Duration::from_secs(10);

// Fila lista para mostrar; `url` vacío = Enter no hace nada.
#[derive(Debug, PartialEq, Default, Clone)]
pub struct FilaPr {
    pub label: String,
    pub hint: String,
    pub url: String,
    pub color: Option<u32>, // de la marca ✓ ✗ ● – (solo las filas de check/run)
}

fn color_marca(m: char) -> Option<u32> {
    match m { '✓' => Some(VERDE), '✗' => Some(ROJO), '●' => Some(AMARILLO), '–' => Some(GRIS), _ => None }
}

#[derive(Debug, PartialEq, Default)]
pub struct Vista {
    pub titulo: String,
    pub filas: Vec<FilaPr>,
}

pub struct Pr {
    bg: Bg<(u64, Vista)>,
    turno: u64,         // solo el último pedido pinta; los viejos se descartan
    urls: Vec<String>, // alineadas con las filas del overlay "pr"
}

impl Pr {
    pub fn new(proxy: EventLoopProxy<()>) -> Pr {
        Pr { bg: Bg::new(proxy), turno: 0, urls: Vec::new() }
    }
}

#[derive(Debug, PartialEq)]
enum Fallo {
    SinPr,
    Texto(String),
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Est { Falla, Pend, Ok, Salta } // en orden de aparición

fn limpio(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

fn texto<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

// "gh" no existe / no hay sesión / no es repo: frases legibles; "no pull requests found" es el caso que activa el plan B.
fn clasificar(stderr: &str) -> Fallo {
    let s = stderr.to_lowercase();
    if s.contains("no pull requests found") {
        Fallo::SinPr
    } else if s.contains("gh auth login") || s.contains("not logged in") || s.contains("authentication") {
        Fallo::Texto("Run: gh auth login".into())
    } else if s.contains("not a git repository") {
        Fallo::Texto("Not a git repository".into())
    } else if s.contains("no git remotes") || s.contains("none of the git remotes") || s.contains("could not resolve to a repository") {
        Fallo::Texto("No GitHub remote for this folder".into())
    } else {
        Fallo::Texto(limpio(stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("gh failed").trim()))
    }
}

// Corre `gh` con stderr capturado (run_timeout lo descarta y aquí hace falta para clasificar). Ok(stdout) | Err(Fallo).
fn gh(cwd: &PathBuf, args: &[&str]) -> Result<String, Fallo> {
    let mut c = Command::new("gh");
    c.args(args).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    c.env("GH_PROMPT_DISABLED", "1").env("NO_COLOR", "1").env("GH_NO_UPDATE_NOTIFIER", "1");
    let mut hijo = c.spawn().map_err(|e| {
        Fallo::Texto(if e.kind() == std::io::ErrorKind::NotFound { "Install GitHub CLI: brew install gh".into() } else { format!("gh: {e}") })
    })?;
    let leer = |mut r: Box<dyn Read + Send>| std::thread::spawn(move || { let mut v = Vec::new(); let _ = r.read_to_end(&mut v); v });
    let (o, e) = (leer(Box::new(hijo.stdout.take().unwrap())), leer(Box::new(hijo.stderr.take().unwrap())));
    let t0 = Instant::now();
    let estado = loop {
        match hijo.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if t0.elapsed() < LIMITE => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = hijo.kill();
                let _ = hijo.wait();
                break None;
            }
        }
    };
    let (o, e) = (o.join().unwrap_or_default(), e.join().unwrap_or_default());
    match estado {
        None => Err(Fallo::Texto("gh timed out (10 s)".into())),
        Some(st) if st.success() => Ok(String::from_utf8_lossy(&o).into_owned()),
        Some(_) => Err(clasificar(&String::from_utf8_lossy(&e))),
    }
}

// ---- tiempo (sin dependencias) ----

// "2024-05-01T12:34:56Z" -> segundos Unix (algoritmo days-from-civil).
fn iso_a_unix(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, m, d, h, mi, se) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146097 + doe - 719468) * 86400 + h * 3600 + mi * 60 + se)
}

fn duracion(seg: i64) -> String {
    match seg {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m {:02}s", s / 60, s % 60),
        s => format!("{}h {:02}m", s / 3600, s % 3600 / 60),
    }
}

fn hace(seg: i64) -> String {
    match seg.max(0) {
        s if s < 60 => "just now".into(),
        s if s < 3600 => format!("{}m ago", s / 60),
        s if s < 86400 => format!("{}h ago", s / 3600),
        s => format!("{}d ago", s / 86400),
    }
}

fn ahora() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

// ---- PR ----

// CheckRun (name/status/conclusion/detailsUrl) o StatusContext (context/state/targetUrl) -> (estado, fila).
fn check(c: &Value) -> (Est, FilaPr) {
    let (nombre, url) = if c.get("context").is_some() { (texto(c, "context"), texto(c, "targetUrl")) } else { (texto(c, "name"), texto(c, "detailsUrl")) };
    let concl = if c.get("state").is_some() { texto(c, "state") } else { texto(c, "conclusion") }.to_uppercase();
    let curso = texto(c, "status").to_uppercase();
    let (est, marca) = match concl.as_str() {
        "SUCCESS" => (Est::Ok, '✓'),
        "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "STARTUP_FAILURE" | "ACTION_REQUIRED" | "STALE" => (Est::Falla, '✗'),
        "NEUTRAL" | "SKIPPED" => (Est::Salta, '–'),
        _ => (Est::Pend, '●'), // PENDING/EXPECTED, o CheckRun sin conclusión
    };
    let hint = match est {
        Est::Pend if curso == "QUEUED" || concl == "EXPECTED" => "queued".to_string(),
        Est::Pend => "running".to_string(),
        _ => match (iso_a_unix(texto(c, "startedAt")), iso_a_unix(texto(c, "completedAt"))) {
            (Some(a), Some(b)) if b >= a && est != Est::Salta => duracion(b - a),
            _ => concl.to_lowercase().replace('_', " "),
        },
    };
    (est, FilaPr { label: format!("{marca} {}", limpio(nombre)), hint: limpio(&hint), url: url.to_string(), color: color_marca(marca) })
}

pub fn parsear_pr(json: &str) -> Option<Vista> {
    let v: Value = serde_json::from_str(json).ok()?;
    let estado = if v["isDraft"].as_bool() == Some(true) { "DRAFT" } else { texto(&v, "state") };
    let url = texto(&v, "url");
    let mut filas = vec![
        FilaPr { label: format!("#{} {}", v["number"].as_i64().unwrap_or(0), limpio(texto(&v, "title"))), hint: estado.to_string(), url: url.to_string(), ..Default::default() },
    ];
    let revision = match texto(&v, "reviewDecision") {
        "APPROVED" => "approved",
        "CHANGES_REQUESTED" => "changes requested",
        "REVIEW_REQUIRED" => "review required",
        _ => "no review",
    };
    let fusion = match texto(&v, "mergeable") {
        "MERGEABLE" => "mergeable",
        "CONFLICTING" => "conflicts",
        _ => "merge unknown",
    };
    filas.push(FilaPr { label: format!("{} ← {}", limpio(texto(&v, "baseRefName")), limpio(texto(&v, "headRefName"))), hint: format!("{revision} · {fusion}"), url: url.to_string(), ..Default::default() });
    let mut checks: Vec<(Est, FilaPr)> = v["statusCheckRollup"].as_array().map_or(vec![], |a| a.iter().map(check).collect());
    checks.sort_by_key(|(e, _)| *e as u8); // estable: conserva el orden de gh dentro de cada grupo
    let n = |e| checks.iter().filter(|(x, _)| *x == e).count();
    let (ok, mal, pend) = (n(Est::Ok), n(Est::Falla), n(Est::Pend));
    let resumen = if checks.is_empty() { "no checks".to_string() } else { format!("✓ {ok}  ✗ {mal}  ● {pend}") };
    filas.extend(checks.into_iter().map(|(_, f)| f));
    Some(Vista { titulo: format!("PR · {resumen}"), filas })
}

// ---- runs (sin PR) ----

pub fn parsear_runs(json: &str, rama: &str, ahora: i64) -> Option<Vista> {
    let v: Value = serde_json::from_str(json).ok()?;
    let runs = v.as_array()?;
    let titulo = format!("CI · {} (no PR)", limpio(rama));
    if runs.is_empty() {
        let label = format!("No pull request or CI runs for {}", limpio(rama));
        return Some(Vista { titulo, filas: vec![FilaPr { label, ..Default::default() }] });
    }
    let filas: Vec<FilaPr> = runs.iter().map(|r| {
        let marca = match (texto(r, "status"), texto(r, "conclusion")) {
            ("completed", "success") => '✓',
            ("completed", "skipped" | "neutral") => '–',
            ("completed", _) => '✗',
            _ => '●',
        };
        let edad = iso_a_unix(texto(r, "createdAt")).map_or(String::new(), |t| hace(ahora - t));
        FilaPr { label: {
            let (wf, t) = (limpio(texto(r, "workflowName")), limpio(texto(r, "displayTitle")));
            if wf.is_empty() { format!("{marca} {t}") } else { format!("{marca} {wf} · {t}") } // gh real: workflowName "" en runs sin nombre
        }, hint: edad, url: texto(r, "url").to_string(), color: color_marca(marca) }
    }).collect();
    let n = |m: char| filas.iter().filter(|f| f.label.starts_with(m)).count();
    let titulo = format!("{titulo} · ✓ {}  ✗ {}  ● {}", n('✓'), n('✗'), n('●'));
    Some(Vista { titulo, filas })
}

fn error(msg: &str) -> Vista {
    Vista { titulo: "PR".into(), filas: vec![FilaPr { label: limpio(msg), ..Default::default() }] }
}

fn consultar(cwd: Option<PathBuf>) -> Vista {
    let Some(cwd) = cwd else { return error("Unknown folder for this pane") };
    let sin_leer = || error("Could not read gh output");
    match gh(&cwd, &["pr", "view", "--json", "number,title,state,isDraft,url,headRefName,baseRefName,reviewDecision,mergeable,statusCheckRollup"]) {
        Ok(j) => parsear_pr(&j).unwrap_or_else(sin_leer),
        Err(Fallo::Texto(t)) => error(&t),
        Err(Fallo::SinPr) => {
            let mut c = git_cmd(&["branch", "--show-current"]);
            c.current_dir(&cwd);
            let rama = run_timeout(c, Duration::from_secs(3)).map(|s| s.trim().to_string()).unwrap_or_default();
            if rama.is_empty() {
                return error("No pull request (detached HEAD, no branch)");
            }
            match gh(&cwd, &["run", "list", "--branch", &rama, "--limit", "8", "--json", "databaseId,displayTitle,workflowName,status,conclusion,url,createdAt"]) {
                Ok(j) => parsear_runs(&j, &rama, ahora()).unwrap_or_else(sin_leer),
                Err(Fallo::Texto(t)) => error(&t),
                Err(Fallo::SinPr) => error("No pull request found"),
            }
        }
    }
}

impl App {
    pub fn pr_view(&mut self) {
        let cwd = self.sessions.get(&self.foco()).and_then(|s| s.cwd());
        self.pr.turno += 1;
        self.pr.urls = vec![String::new()];
        self.overlay.abrir("pr", "PR", vec![Fila { label: "Loading…".into(), ..Default::default() }], false);
        self.overlay.recargable = true; // `r` / Cmd+R vuelven a llamar a esta función
        let turno = self.pr.turno;
        self.pr.bg.spawn(move || (turno, consultar(cwd)));
        self.redraw();
    }

    // Desde pump: pinta el resultado si el overlay "pr" sigue abierto y no hay un pedido más nuevo.
    pub fn pr_recoger(&mut self) {
        for (turno, v) in self.pr.bg.drain() {
            if turno != self.pr.turno || !self.overlay.open || self.overlay.id != "pr" {
                continue;
            }
            self.pr.urls = v.filas.iter().map(|f| f.url.clone()).collect();
            let filas = v.filas.into_iter().map(|f| Fila { label: f.label, hint: f.hint, color: f.color }).collect();
            self.overlay.reemplazar(&v.titulo, filas);
            self.redraw();
        }
    }

    pub fn pr_elegido(&mut self, i: usize, alt: bool) {
        let Some(url) = self.pr.urls.get(i).filter(|u| !u.is_empty()).cloned() else { return };
        if alt {
            crate::input::copiar(&url); // Cmd+Enter: copia en vez de abrir
        } else {
            crate::links::abrir(&url);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AHORA: i64 = 1_714_566_000; // 2024-05-01T12:20:00Z

    const PR: &str = r#"{"number":123,"title":"Add \u001b[31mthing","state":"OPEN","isDraft":false,"url":"https://github.com/o/r/pull/123",
"headRefName":"feat","baseRefName":"main","reviewDecision":"CHANGES_REQUESTED","mergeable":"MERGEABLE","statusCheckRollup":[
{"__typename":"CheckRun","name":"build","status":"COMPLETED","conclusion":"SUCCESS","startedAt":"2024-05-01T12:00:00Z","completedAt":"2024-05-01T12:03:05Z","detailsUrl":"https://x/build"},
{"__typename":"CheckRun","name":"test","status":"COMPLETED","conclusion":"FAILURE","startedAt":"2024-05-01T12:00:00Z","completedAt":"2024-05-01T12:00:42Z","detailsUrl":"https://x/test"},
{"__typename":"CheckRun","name":"lint","status":"IN_PROGRESS","conclusion":"","startedAt":"2024-05-01T12:10:00Z","completedAt":"0001-01-01T00:00:00Z","detailsUrl":"https://x/lint"},
{"__typename":"CheckRun","name":"docs","status":"COMPLETED","conclusion":"SKIPPED","detailsUrl":"https://x/docs"},
{"__typename":"StatusContext","context":"vercel","state":"SUCCESS","targetUrl":"https://v/1","startedAt":"2024-05-01T12:00:00Z"},
{"__typename":"StatusContext","context":"deploy","state":"PENDING","targetUrl":"https://v/2"}]}"#;

    #[test]
    fn pr_con_checks_mixtos_ordenados() {
        let v = parsear_pr(PR).unwrap();
        assert_eq!(v.titulo, "PR · ✓ 2  ✗ 1  ● 2");
        assert_eq!(v.filas[0], FilaPr { label: "#123 Add [31mthing".into(), hint: "OPEN".into(), url: "https://github.com/o/r/pull/123".into(), color: None });
        assert_eq!(v.filas[1].label, "main ← feat");
        assert_eq!(v.filas[1].hint, "changes requested · mergeable");
        let l: Vec<&str> = v.filas[2..].iter().map(|f| f.label.as_str()).collect();
        assert_eq!(l, ["✗ test", "● lint", "● deploy", "✓ build", "✓ vercel", "– docs"]);
        assert_eq!(v.filas[2].hint, "42s");
        assert_eq!(v.filas[2].url, "https://x/test");
        assert_eq!(v.filas[3].hint, "running");
        assert_eq!(v.filas[5].hint, "3m 05s");
        assert_eq!(v.filas[6].url, "https://v/1"); // StatusContext usa targetUrl
        assert_eq!(v.filas[6].hint, "success");
        assert_eq!(v.filas[7].hint, "skipped");
    }

    #[test]
    fn draft_merged_y_sin_checks() {
        let d = r#"{"number":7,"title":"wip","state":"OPEN","isDraft":true,"url":"u","headRefName":"a","baseRefName":"main","reviewDecision":"","mergeable":"UNKNOWN","statusCheckRollup":[]}"#;
        let v = parsear_pr(d).unwrap();
        assert_eq!((v.filas[0].hint.as_str(), v.titulo.as_str()), ("DRAFT", "PR · no checks"));
        assert_eq!(v.filas[1].hint, "no review · merge unknown");
        let m = d.replace(r#""isDraft":true"#, r#""isDraft":false"#).replace("OPEN", "MERGED").replace("\"\",\"mergeable\":\"UNKNOWN\"", "\"APPROVED\",\"mergeable\":\"CONFLICTING\"");
        let v = parsear_pr(&m).unwrap();
        assert_eq!((v.filas[0].hint.as_str(), v.filas[1].hint.as_str()), ("MERGED", "approved · conflicts"));
        assert!(parsear_pr("no json").is_none());
    }

    #[test]
    fn runs_con_edad_y_vacio() {
        let j = r#"[{"displayTitle":"fix","workflowName":"CI","status":"completed","conclusion":"success","url":"https://r/1","createdAt":"2024-05-01T09:20:00Z"},
{"displayTitle":"fix2","workflowName":"CI","status":"in_progress","conclusion":"","url":"https://r/2","createdAt":"2024-05-01T12:19:30Z"},
{"displayTitle":"x","workflowName":"Lint","status":"completed","conclusion":"failure","url":"https://r/3","createdAt":"2024-04-28T12:00:00Z"}]"#;
        let v = parsear_runs(j, "feat", AHORA).unwrap();
        assert_eq!(v.titulo, "CI · feat (no PR) · ✓ 1  ✗ 1  ● 1");
        let t: Vec<(&str, &str)> = v.filas.iter().map(|f| (f.label.as_str(), f.hint.as_str())).collect();
        assert_eq!(t, [("✓ CI · fix", "3h ago"), ("● CI · fix2", "just now"), ("✗ Lint · x", "3d ago")]);
        let e = parsear_runs("[]", "feat", AHORA).unwrap();
        assert_eq!(e.filas[0].label, "No pull request or CI runs for feat");
        assert!(e.filas[0].url.is_empty());
    }

    // JSON real de gh (rust-lang/rust y vercel/next.js, recortado): PR abierto, checks CheckRun + StatusContext.
    #[test]
    fn json_real_de_gh() {
        let j = r#"{"baseRefName":"main","headRefName":"issue-53839","isDraft":false,"mergeable":"MERGEABLE","number":168183,"reviewDecision":"REVIEW_REQUIRED","state":"OPEN","title":"t","url":"https://github.com/rust-lang/rust/pull/168183","statusCheckRollup":[
{"__typename":"CheckRun","completedAt":"2026-12-25T01:13:45Z","conclusion":"SUCCESS","detailsUrl":"https://github.com/rust-lang/rust/actions/runs/1/job/2","name":"Calculate job matrix","startedAt":"2026-12-25T01:12:49Z","status":"COMPLETED","workflowName":"CI"},
{"__typename":"CheckRun","completedAt":"0001-01-01T00:00:00Z","conclusion":"","detailsUrl":"https://github.com/rust-lang/rust/actions/runs/1/job/3","name":"PR - test-aarch64-gnu-llvm-22-1","startedAt":"2026-12-25T01:13:50Z","status":"IN_PROGRESS","workflowName":"CI"},
{"__typename":"StatusContext","context":"Vercel CI","startedAt":"2026-12-25T00:18:37Z","state":"SUCCESS","targetUrl":"https://vercel.com/vercel/~/ci/8h"}]}"#;
        let v = parsear_pr(j).unwrap();
        assert_eq!(v.titulo, "PR · ✓ 2  ✗ 0  ● 1");
        assert_eq!(v.filas[1].hint, "review required · mergeable");
        let t: Vec<(&str, &str, Option<u32>)> = v.filas[2..].iter().map(|f| (f.label.as_str(), f.hint.as_str(), f.color)).collect();
        assert_eq!(t, [("● PR - test-aarch64-gnu-llvm-22-1", "running", Some(AMARILLO)), ("✓ Calculate job matrix", "56s", Some(VERDE)), ("✓ Vercel CI", "success", Some(VERDE))]);
        let r = r#"[{"conclusion":"success","createdAt":"2026-12-25T01:36:54Z","databaseId":1,"displayTitle":"Consider bounds","status":"completed","url":"https://github.com/rust-lang/rust/actions/runs/1","workflowName":""},
{"conclusion":"","createdAt":"2026-12-25T01:36:54Z","databaseId":2,"displayTitle":"Consider bounds","status":"in_progress","url":"https://github.com/rust-lang/rust/actions/runs/2","workflowName":"CI"}]"#;
        let v = parsear_runs(r, "b", iso_a_unix("2026-12-25T01:37:54Z").unwrap()).unwrap();
        assert_eq!((v.filas[0].label.as_str(), v.filas[0].hint.as_str()), ("✓ Consider bounds", "1m ago"));
        assert_eq!(v.filas[1].label, "● CI · Consider bounds");
    }

    #[test]
    fn tiempo_y_errores() {
        assert_eq!(iso_a_unix("2024-05-01T12:20:00Z"), Some(AHORA));
        assert_eq!(iso_a_unix("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(iso_a_unix(""), None);
        assert_eq!((duracion(59), duracion(125), duracion(3700)), ("59s".into(), "2m 05s".into(), "1h 01m".into()));
        assert_eq!(clasificar("no pull requests found for branch \"x\""), Fallo::SinPr);
        assert_eq!(clasificar("To get started with GitHub CLI, please run:  gh auth login"), Fallo::Texto("Run: gh auth login".into()));
        assert_eq!(clasificar("fatal: not a git repository (or any of the parent directories): .git"), Fallo::Texto("Not a git repository".into()));
        assert_eq!(clasificar("none of the git remotes configured for this repository point to a known GitHub host"), Fallo::Texto("No GitHub remote for this folder".into()));
        assert_eq!(clasificar("\n boom \x1b[0m\n"), Fallo::Texto("boom [0m".into()));
    }
}
