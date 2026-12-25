// Ayuda con IA (Claude). CONTRATO entre el backend (este archivo) y la UI (render.rs/main.rs).
// La UI solo usa lo `pub` de aquí; el backend puede cambiar todo lo privado.

use crate::config::Config;
use anthropic::{
    CallError, Client, ClientBuilder, OptionExt,
    beta::BetaRefusalFallbackMiddleware,
    error::{ApiErrorKind, RequestError, StreamError},
    types::{
        beta::messages::{
            BetaEffortLevel, BetaFallbackParam, BetaJsonOutputFormat, BetaMessageParam, BetaOutputConfig, BetaStopReason,
            BetaThinkingConfigAdaptive, MessageCreateParams,
        },
        messages::Model,
    },
};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use winit::event_loop::EventLoopProxy;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AiKind {
    Command, // "lenguaje natural -> un comando de shell"
    Explain, // "explica / arregla el último comando"
}

#[derive(Clone, Debug, Default)]
pub struct AiContext {
    pub cwd: Option<String>,
    pub shell: String,
    pub last_command: Option<String>,
    pub last_output: Option<String>,
    pub last_exit: Option<i32>,
}

#[derive(Clone, Debug)]
pub struct AiRequest {
    pub kind: AiKind,
    pub prompt: String, // lo que escribió el usuario (puede estar vacío en Explain)
    pub context: AiContext,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum AiStatus {
    #[default]
    Idle,
    Thinking,      // pedido enviado, sin texto todavía
    Streaming,     // llegando texto
    Done,
    NoKey,         // no hay credenciales: la UI muestra cómo ponerlas
    Error(String), // mensaje corto para mostrar
}

#[derive(Clone, Debug, Default)]
pub struct AiState {
    pub status: AiStatus,
    pub text: String,            // respuesta (explicación) que va llegando
    pub command: Option<String>, // comando sugerido, si hay
}

// Estado compartido con la tarea de fondo.
struct Shared {
    state: Mutex<AiState>,
    gen_: AtomicU64,       // número de pedido: ignora escrituras de tareas canceladas
    wake: AtomicBool,      // ya hay un aviso pendiente al event loop
    proxy: EventLoopProxy<()>,
    client: Mutex<Option<Client>>, // se resuelve en el primer ask y se guarda
}

impl Shared {
    fn set(&self, gen_: u64, st: AiState) {
        let mut g = self.state.lock().unwrap();
        if self.gen_.load(SeqCst) != gen_ {
            return;
        }
        *g = st;
        // un solo aviso hasta que snapshot() lo limpie: el stream de tokens no inunda el loop
        if !self.wake.swap(true, SeqCst) {
            let _ = self.proxy.send_event(());
        }
    }
}

pub struct Ai {
    shared: Arc<Shared>,
    rt: OnceLock<Option<tokio::runtime::Runtime>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    model: String,
    effort: String,
    enabled: bool,
}

impl Ai {
    // No bloquea. Lee el modelo/esfuerzo de la config.
    pub fn new(cfg: &Config, proxy: EventLoopProxy<()>) -> Ai {
        Ai {
            shared: Arc::new(Shared {
                state: Mutex::new(AiState::default()),
                gen_: AtomicU64::new(0),
                wake: AtomicBool::new(false),
                proxy,
                client: Mutex::new(None),
            }),
            rt: OnceLock::new(),
            task: Mutex::new(None),
            model: cfg.ai_model.clone(),
            effort: cfg.ai_effort.clone(),
            enabled: cfg.ai_enabled,
        }
    }

    // Recarga de config: el modelo, el esfuerzo y el interruptor se leen en cada pedido.
    pub fn configurar(&mut self, cfg: &Config) {
        (self.model, self.effort, self.enabled) = (cfg.ai_model.clone(), cfg.ai_effort.clone(), cfg.ai_enabled);
    }

    // Lanza el pedido en segundo plano; al llegar datos manda UN aviso al proxy (nunca en bucle).
    pub fn ask(&self, req: AiRequest) {
        self.cancel();
        let g = self.shared.gen_.load(SeqCst);
        let sh = self.shared.clone();
        if !self.enabled {
            return sh.set(g, AiState { status: AiStatus::Error("AI is disabled (ai_enabled = false)".into()), ..Default::default() });
        }
        sh.set(g, AiState { status: AiStatus::Thinking, ..Default::default() });
        let Some(rt) = self.rt.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().ok()).as_ref() else {
            return sh.set(g, AiState { status: AiStatus::Error("could not start the AI runtime".into()), ..Default::default() });
        };
        let (model, effort) = (self.model.clone(), self.effort.clone());
        let h = rt.spawn(async move {
            let cached = sh.client.lock().unwrap().clone();
            let client = match cached {
                Some(c) => c,
                None => match tokio::task::spawn_blocking(resolve_client).await.ok().flatten() {
                    Some(c) => {
                        *sh.client.lock().unwrap() = Some(c.clone());
                        c
                    }
                    None => return sh.set(g, AiState { status: AiStatus::NoKey, ..Default::default() }),
                },
            };
            run(&client, &req, &model, &effort, &|st| sh.set(g, st)).await;
        });
        *self.task.lock().unwrap() = Some(h);
    }

    // Copia del estado actual para dibujar.
    pub fn snapshot(&self) -> AiState {
        self.shared.wake.store(false, SeqCst); // antes de copiar: así no se pierde ningún cambio
        self.shared.state.lock().unwrap().clone()
    }

    // Cancela el pedido en curso (si hay) y vuelve a Idle.
    pub fn cancel(&self) {
        if let Some(h) = self.task.lock().unwrap().take() {
            h.abort();
        }
        let mut g = self.shared.state.lock().unwrap();
        self.shared.gen_.fetch_add(1, SeqCst);
        *g = AiState::default();
    }
}

// Clave: 1) entorno / `ant auth login`, 2) llavero de macOS. Nunca se imprime.
fn build(b: ClientBuilder) -> Option<Client> {
    b.timeout(std::time::Duration::from_secs(120))
        .middleware(BetaRefusalFallbackMiddleware::new([BetaFallbackParam::new(Model::ClaudeOpus4_8)]))
        .build()
        .ok()
}

fn resolve_client() -> Option<Client> {
    if let Some(c) = build(ClientBuilder::from_env()) {
        return Some(c);
    }
    let out = std::process::Command::new("security")
        .args(["find-generic-password", "-s", "terminal-claude", "-a", "api", "-w"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let key = String::from_utf8(out.stdout).ok()?.trim().to_string();
    if key.is_empty() {
        return None;
    }
    build(Client::builder().api_key(key))
}

const SYS_COMMAND: &str = "You turn a task description into ONE shell command for zsh on macOS. \
Reply only with the JSON object: `command` (the single command, no markdown) and `explanation` (one short line). \
Never invent flags; prefer standard macOS tools.";
const SYS_EXPLAIN: &str = "You help inside a terminal. Explain briefly why the last command failed (or what it did), \
then suggest a fix. Be concise, plain text, no headings. If you suggest ONE fix command, put it alone in a \
fenced ```sh block at the end.";

// Quita secuencias ANSI y caracteres de control (deja \n y \t).
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\x1b' => match it.next() {
                Some('[') => {
                    for c in it.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(c) = it.next() {
                        if c == '\x07' || (c == '\x1b' && it.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

// Últimas 200 líneas y 16 KB. shortcut: corta por bytes/líneas sin entender la estructura; basta para un prompt.
fn trim_output(s: &str) -> (String, bool) {
    let s = strip_ansi(s);
    let lines: Vec<&str> = s.lines().collect();
    let mut cut = lines.len() > 200;
    let mut t = lines[lines.len().saturating_sub(200)..].join("\n");
    if t.len() > 16 * 1024 {
        let mut i = t.len() - 16 * 1024;
        while !t.is_char_boundary(i) {
            i += 1;
        }
        t = t[i..].to_string();
        cut = true;
    }
    (t, cut)
}

fn user_prompt(req: &AiRequest) -> String {
    let c = &req.context;
    let mut p = format!("Shell: {}\n", c.shell);
    if let Some(d) = &c.cwd {
        p += &format!("Directory: {d}\n");
    }
    if let Some(l) = &c.last_command {
        p += &format!("Last command: {l}\n");
    }
    if let Some(e) = c.last_exit {
        p += &format!("Exit code: {e}\n");
    }
    if let Some(o) = &c.last_output {
        let (t, cut) = trim_output(o);
        p += &format!("Last output{}:\n{t}\n", if cut { " (cut: only the last part is shown)" } else { "" });
    }
    match (req.kind, req.prompt.trim()) {
        (AiKind::Command, q) => p += &format!("\nTask: {q}"),
        (AiKind::Explain, "") => p += "\nExplain the last command's result and how to fix it.",
        (AiKind::Explain, q) => p += &format!("\nQuestion: {q}"),
    }
    p
}

// Respuesta de Command: JSON {command, explanation}; si no, bloque ``` o texto suelto.
fn parse_command(text: &str) -> (Option<String>, String) {
    let t = text.trim();
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(t) {
        let f = |k| v[k].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        return (f("command"), f("explanation").unwrap_or_default());
    }
    match fenced(t) {
        Some(c) => (Some(c.clone()), t.lines().filter(|l| !l.trim_start().starts_with("```") && l.trim() != c).collect::<Vec<_>>().join("\n").trim().to_string()),
        None => (None, t.to_string()),
    }
}

// Primer bloque ``` de una sola línea (el comando sugerido).
fn fenced(t: &str) -> Option<String> {
    let rest = t.split("```").nth(1)?;
    let body = rest.split_once('\n')?.1.trim();
    (!body.is_empty() && !body.contains('\n')).then(|| body.to_string())
}

fn e(m: &str) -> AiStatus {
    AiStatus::Error(m.into())
}

fn err_text(x: &CallError) -> AiStatus {
    match x {
        CallError::Api(a) => match a.kind() {
            ApiErrorKind::Authentication => AiStatus::NoKey,
            ApiErrorKind::RateLimit => e("rate limited, try again in a moment"),
            ApiErrorKind::PermissionDenied => e("API key has no permission for this model"),
            ApiErrorKind::PaymentRequired => e("API credit exhausted"),
            _ => e("the API returned an error"),
        },
        // `Client::from_env()` se construye aunque no haya clave: el fallo llega aquí, en el primer pedido (MissingCredentials).
        CallError::Request(RequestError::MissingCredentials { .. } | RequestError::Credentials(_)) => AiStatus::NoKey,
        CallError::Timeout(_) => e("request timed out"),
        CallError::Connection(_) => e("network error, check your connection"),
        _ => e("AI request failed"),
    }
}

fn stream_err(x: &StreamError) -> AiStatus {
    match x {
        StreamError::Timeout(_) => e("request timed out"),
        StreamError::Connection(_) => e("network error, check your connection"),
        _ => e("the answer was interrupted"),
    }
}

// Núcleo testeable: manda el pedido por streaming y reporta cada cambio con `upd`.
async fn run(client: &Client, req: &AiRequest, model: &str, effort: &str, upd: &(dyn Fn(AiState) + Sync)) {
    let command = req.kind == AiKind::Command;
    let mut cfg = BetaOutputConfig::new().effort(BetaEffortLevel::try_from(effort).ok().or_unset());
    let (sys, max) = if command { (SYS_COMMAND, 4000) } else { (SYS_EXPLAIN, 8000) };
    if command {
        let schema = serde_json::json!({"type":"object","properties":{"command":{"type":"string"},"explanation":{"type":"string"}},"required":["command","explanation"],"additionalProperties":false});
        cfg = cfg.format(BetaJsonOutputFormat::new(schema));
    }
    let params = MessageCreateParams::new(model, [BetaMessageParam::user(user_prompt(req))], max)
        .system(sys)
        .thinking(BetaThinkingConfigAdaptive::new())
        .output_config(cfg);
    let fail = |s: AiStatus| upd(AiState { status: s, ..Default::default() });
    let mut stream = match client.beta().messages().create_stream(params).accumulate().await {
        Ok(s) => s,
        Err(x) => return fail(err_text(&x)),
    };
    let mut text = String::new();
    loop {
        match stream.try_next().await {
            Ok(Some(ev)) => {
                // En Command el texto es JSON: no se muestra hasta tenerlo completo.
                if let (false, Some(d)) = (command, ev.text_delta()) {
                    text += d;
                    upd(AiState { status: AiStatus::Streaming, text: text.clone(), command: None });
                }
            }
            Ok(None) => break,
            Err(x) => return fail(stream_err(&x)),
        }
    }
    let msg = match stream.final_message().await {
        Ok(m) => m,
        Err(x) => return fail(stream_err(&x)),
    };
    match msg.stop_reason {
        Some(BetaStopReason::Refusal) => return fail(e("Claude declined this request")),
        Some(BetaStopReason::MaxTokens) => return fail(e("answer was cut (max tokens)")),
        _ => {}
    }
    let full = msg.text();
    let (cmd, text) = if command { parse_command(&full) } else { (fenced(&full), full) };
    if command && cmd.is_none() {
        return fail(e("no command in the answer"));
    }
    upd(AiState { status: AiStatus::Done, text, command: cmd });
}

#[cfg(test)]
mod tests {
    use super::*;
    use anthropic::transport::mock::MockHttpClient;
    use serde_json::json;

    #[test]
    fn ansi_y_recorte() {
        assert_eq!(strip_ansi("\x1b[31mrojo\x1b[0m \x1b]0;titulo\x07ok\r\n"), "rojo ok\n");
        let largo: String = (0..500).map(|i| format!("l{i}\n")).collect();
        let (t, cut) = trim_output(&largo);
        assert!(cut && t.lines().count() == 200 && t.ends_with("l499"));
        let (t, cut) = trim_output(&"é".repeat(20_000));
        assert!(cut && t.len() <= 16 * 1024);
        assert!(!trim_output("corto").1);
    }

    #[test]
    fn respuesta_command() {
        let (c, x) = parse_command(r#"{"command":"ls -la","explanation":"lista todo"}"#);
        assert_eq!((c.as_deref(), x.as_str()), (Some("ls -la"), "lista todo"));
        let (c, x) = parse_command("Usa esto:\n```sh\nls -la\n```\nLista todo");
        assert_eq!(c.as_deref(), Some("ls -la"));
        assert_eq!(x, "Usa esto:\nLista todo");
        assert_eq!(parse_command("no sé").0, None);
        assert_eq!(fenced("a\n```sh\nx\ny\n```"), None); // varias líneas: no es un comando
    }

    // Flujo SSE mínimo con un solo bloque de texto.
    fn sse(text: &str, stop: &str) -> Vec<(&'static str, serde_json::Value)> {
        vec![
            ("message_start", json!({"type":"message_start","message":{"id":"m","type":"message","role":"assistant","model":"claude-opus-5-6","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":1,"output_tokens":1}}})),
            ("content_block_start", json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}})),
            ("content_block_delta", json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}})),
            ("content_block_stop", json!({"type":"content_block_stop","index":0})),
            ("message_delta", json!({"type":"message_delta","delta":{"stop_reason":stop,"stop_sequence":null},"usage":{"output_tokens":2}})),
            ("message_stop", json!({"type":"message_stop"})),
        ]
    }

    async fn pedido(kind: AiKind, ev: Vec<(&'static str, serde_json::Value)>) -> AiState {
        let mock = MockHttpClient::new();
        mock.push_events(ev);
        let client = build(Client::builder().api_key("k").http_client(mock.clone())).unwrap();
        let last = Mutex::new(AiState::default());
        let req = AiRequest { kind, prompt: "lista archivos".into(), context: AiContext { shell: "zsh".into(), ..Default::default() } };
        run(&client, &req, "claude-opus-5-6", "low", &|s| *last.lock().unwrap() = s).await;
        let r = mock.last_request().json();
        assert_eq!(r["model"], "claude-opus-5-6");
        last.into_inner().unwrap()
    }

    // Sin clave `from_env()` igual construye el cliente; el error llega al pedir y debe ser NoKey (con instrucciones), no un genérico.
    #[tokio::test]
    async fn sin_credenciales_es_nokey() {
        let client = build(Client::builder().http_client(MockHttpClient::new())).unwrap();
        let req = AiRequest { kind: AiKind::Command, prompt: "x".into(), context: AiContext::default() };
        let last = Mutex::new(AiState::default());
        run(&client, &req, "claude-opus-5-6", "low", &|s| *last.lock().unwrap() = s).await;
        assert_eq!(last.into_inner().unwrap().status, AiStatus::NoKey);
    }

    #[tokio::test]
    async fn command_termina_en_done() {
        let st = pedido(AiKind::Command, sse(r#"{"command":"ls -la","explanation":"lista"}"#, "end_turn")).await;
        assert_eq!(st.status, AiStatus::Done);
        assert_eq!((st.command.as_deref(), st.text.as_str()), (Some("ls -la"), "lista"));
    }

    #[tokio::test]
    async fn explain_con_arreglo_y_rechazo() {
        let st = pedido(AiKind::Explain, sse("Falta permiso.\n```sh\nsudo ls\n```", "end_turn")).await;
        assert_eq!((st.status, st.command.as_deref()), (AiStatus::Done, Some("sudo ls")));
        let st = pedido(AiKind::Explain, sse("", "refusal")).await;
        assert_eq!(st.status, AiStatus::Error("Claude declined this request".into()));
    }
}
