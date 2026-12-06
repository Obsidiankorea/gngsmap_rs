//! AI 자유 질문의 LLM — 파이썬 판 app/llm.py + main 의 `/api/ai/ask` · `/api/settings/ai-llm(/start)`. 파이썬 판 없이(GN_NO_PYTHON)만 붙는다(`nopy.rs`).
//!
//! 방식(설정 › AI 답변, DB `ai_llm` = {mode, url, model} — 파이썬 판과 같은 칸):
//! - `auto` — 환경변수로: `GN_AI`(openai · claude-cli · claude-api) › `ANTHROPIC_API_KEY` 가 있으면 claude-api ›
//!   `CLAUDE_CODE_OAUTH_TOKEN` 이 있으면 claude-cli. Rust 판은 키 파일(config/api_keys.txt · config/claude/token.txt)을 **읽지 않는다** — 환경변수만.
//! - `claude-cli` — `claude -p`(Claude Code). 자리는 `GN_CLAUDE_BIN`, 없으면 PATH · `~/.local/bin/claude`. 모델은 `GN_AI_MODEL`(--model).
//!   도구를 다 막고(`--disallowedTools`) 받은 맥락만으로 답하게 한다. 150초(`GN_LLM_TIMEOUT` 초로 바꿀 수 있다).
//! - `claude-api` — Anthropic Messages API(`ANTHROPIC_API_KEY`, 모델 `GN_AI_MODEL` › `ANTHROPIC_MODEL` › claude-opus-5-5, 주소 `GN_ANTHROPIC_URL`).
//! - `openai` — OpenAI 호환 `/v1/chat/completions`(`GN_AI_URL` · `GN_AI_KEY` · `GN_AI_MODEL`).
//! - `local` — 이 PC 의 llama-server(설정 주소, 기본 127.0.0.1:8080). 꺼져 있으면 켠다(`GN_LLAMA_DIR`, 기본 ~/llm).
//!
//! **바깥 호출 · 프로그램 띄우기 스위치 `GN_LLM=1`(정확히 이 글, 기본 꺼짐)** — 꺼져 있으면 어느 방식이든 부르지도 띄우지도 않는다
//! (자유 질문은 '부르기가 꺼져 있다' 답, 로컬 서버 확인(ping) · 켜기도 하지 않는다). 시험은 가짜 CLI 대본 · loopback 가짜 서버로만.
//! 반복 제한: 자유 질문 · 예상 질문 모두 사람(로그인 아이디, 없으면 손님 주소)마다 10분에 30번(파이썬 판 RATE) — 이 컴퓨터는 세지 않는다.

use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use axum::{
    extract::Request,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::Response,
};
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::{AppState, ported};

pub const MODES: [&str; 6] = ["auto", "off", "claude-api", "claude-cli", "local", "openai"];
const API_MODEL: &str = "claude-opus-5-5";
pub const LOCAL_URL: &str = "http://127.0.0.1:8080";
const DENY: &str = "Bash Edit Write Read Glob Grep WebFetch WebSearch NotebookEdit Task Agent";
const TIMEOUT_S: u64 = 150;
/// 파이썬 판 RATE `("POST", "/api/ai/ask", 30, 600)`
const RATE: (usize, f64) = (30, 600.0);

/// `GN_LLM=1` — LLM 을 실제로 부르거나 로컬 서버를 띄운다(기본 꺼짐)
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("GN_LLM").as_deref() == Ok("1");
        if on {
            tracing::warn!(
                "스위치 켜짐: GN_LLM=1 — AI 자유 질문이 설정된 LLM(claude CLI · API · 로컬 서버)을 부른다(사용량이 나간다)"
            );
        }
        on
    })
}

fn env(k: &str) -> String {
    std::env::var(k)
        .map(|v| v.trim().to_owned())
        .unwrap_or_default()
}

fn timeout() -> Duration {
    Duration::from_secs(
        env("GN_LLM_TIMEOUT")
            .parse()
            .ok()
            .filter(|s| *s > 0)
            .unwrap_or(TIMEOUT_S),
    )
}

// ── 설정 ────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
    pub mode: String,
    pub url: String,
    pub model: String,
}

impl Setting {
    fn json(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("mode".into(), json!(self.mode));
        m.insert("url".into(), json!(self.url));
        m.insert("model".into(), json!(self.model));
        m
    }
}

fn str_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_owned(),
        _ => String::new(),
    }
}

/// llm.setting() — 없거나 이상하면 자동
pub fn setting(con: &Connection) -> rusqlite::Result<Setting> {
    let s = match crate::setting::get(con, "ai_llm")? {
        Some(Value::Object(o)) => o,
        _ => Map::new(),
    };
    let mode = match s.get("mode") {
        Some(Value::String(m)) if MODES.contains(&m.as_str()) => m.clone(),
        _ => "auto".into(),
    };
    Ok(Setting {
        mode,
        url: str_of(s.get("url")),
        model: str_of(s.get("model")),
    })
}

/// 파이썬 `str(v or "")`
fn py_text(v: Option<&Value>) -> String {
    match v {
        None => String::new(),
        Some(x) if !crate::setting::truthy(x) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(x) => x.to_string(),
    }
}

/// llm.put_setting(body) — Err = 400 글
pub fn put_setting(
    con: &Connection,
    body: &Map<String, Value>,
) -> anyhow::Result<Result<Setting, String>> {
    let m = match body.get("mode") {
        Some(v) if crate::setting::truthy(v) => py_text(Some(v)),
        _ => "auto".into(),
    };
    if !MODES.contains(&m.as_str()) {
        return Ok(Err(format!("모르는 방식: {m}")));
    }
    let url = py_text(body.get("url"))
        .trim()
        .trim_end_matches('/')
        .to_owned();
    if !url.is_empty() && !(url.starts_with("http://") || url.starts_with("https://")) {
        return Ok(Err("주소는 http:// 또는 https:// 로".into()));
    }
    let model = py_text(body.get("model")).trim().to_owned();
    // db.put_setting — json.dumps(ensure_ascii=False) 꼴(", " · ": ")
    let q = |s: &str| Value::String(s.to_owned()).to_string();
    let text = format!(
        "{{\"mode\": {}, \"url\": {}, \"model\": {}}}",
        q(&m),
        q(&url),
        q(&model)
    );
    con.execute(
        "INSERT OR REPLACE INTO setting(key, value) VALUES(?1, ?2)",
        [&"ai_llm".to_owned(), &text],
    )?;
    Ok(Ok(setting(con)?))
}

/// llm.configured() — 환경변수만(키 파일은 읽지 않는다)
pub fn configured() -> Option<&'static str> {
    match env("GN_AI").to_lowercase().as_str() {
        "openai" => return Some("openai"),
        "claude-cli" => return Some("claude-cli"),
        "claude-api" => return Some("claude-api"),
        _ => {}
    }
    if !env("ANTHROPIC_API_KEY").is_empty() {
        return Some("claude-api");
    }
    (!env("CLAUDE_CODE_OAUTH_TOKEN").is_empty()).then_some("claude-cli")
}

/// llm.mode() — None 은 끔
pub fn mode(s: &Setting) -> Option<String> {
    match s.mode.as_str() {
        "off" => None,
        "auto" => configured().map(str::to_owned),
        m => Some(m.to_owned()),
    }
}

// ── 부르기 ──────────────────────────────────────────────────────────

/// HTTP 손님 — 이 PC(loopback) 주소면 프록시 환경변수를 타지 않는다
fn client(t: Duration, url: &str) -> Result<reqwest::Client, String> {
    let mut b = reqwest::Client::builder()
        .timeout(t)
        .connect_timeout(Duration::from_secs(10));
    if local_port(url).is_some() {
        b = b.no_proxy();
    }
    b.build().map_err(|e| format!("HTTP 준비 실패 — {e}"))
}

async fn json_of(r: reqwest::Response) -> Option<Value> {
    serde_json::from_slice(&r.bytes().await.ok()?).ok()
}

/// OpenAI 호환 호출의 실패 — 로컬 서버 다시 켜기에 갈래를 쓴다
enum OaErr {
    Connect(String),
    Status(u16, String),
    Other(String),
}

impl OaErr {
    fn msg(self) -> String {
        match self {
            Self::Connect(m) | Self::Status(_, m) | Self::Other(m) => m,
        }
    }
}

/// `re.sub(r"<think>.*?</think>", "", out, flags=re.S)`
fn drop_think(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("<think>") {
        let after = &rest[i + "<think>".len()..];
        match after.find("</think>") {
            Some(j) => {
                out.push_str(&rest[..i]);
                rest = &after[j + "</think>".len()..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

/// `re.sub(r"\A```\w*\n(.*)\n```\Z", r"\1", out, flags=re.S)` — 답 전체를 감싼 코드 블록을 벗긴다
fn drop_fence(s: &str) -> String {
    let Some(rest) = s.strip_prefix("```") else {
        return s.to_owned();
    };
    let lang = rest
        .char_indices()
        .find(|(_, c)| !(c.is_alphanumeric() || *c == '_'))
        .map_or(rest.len(), |(i, _)| i);
    let Some(body) = rest[lang..].strip_prefix('\n') else {
        return s.to_owned();
    };
    match body.strip_suffix("\n```") {
        Some(inner) => inner.to_owned(),
        None => s.to_owned(),
    }
}

async fn openai(
    url: &str,
    key: &str,
    model: &str,
    system: &str,
    user: &str,
    local: bool,
) -> Result<String, OaErr> {
    let mut body = json!({
        "model": if model.is_empty() { "default" } else { model },
        "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}],
    });
    if local {
        body["chat_template_kwargs"] = json!({"enable_thinking": false});
        body["max_tokens"] = json!(700);
    }
    let t = if local {
        Duration::from_secs(300)
    } else {
        timeout()
    };
    let c = client(t, url).map_err(OaErr::Other)?;
    let ep = format!("{}/v1/chat/completions", url.trim_end_matches('/'));
    let mut rb = c
        .post(&ep)
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.to_string());
    if !key.is_empty() {
        rb = rb.bearer_auth(key);
    }
    let r = rb.send().await.map_err(|e| {
        if e.is_connect() {
            OaErr::Connect(format!("{ep} 에 연결하지 못했다"))
        } else if e.is_timeout() {
            OaErr::Other(format!("{ep} 가 {}초 안에 답하지 않았다", t.as_secs()))
        } else {
            OaErr::Other(format!("{ep} 요청 실패"))
        }
    })?;
    let st = r.status().as_u16();
    if !(200..300).contains(&st) {
        return Err(OaErr::Status(st, format!("HTTP {st} — {ep}")));
    }
    let v = json_of(r)
        .await
        .ok_or_else(|| OaErr::Other("답이 JSON 이 아니다".into()))?;
    let out = v["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or_default();
    Ok(drop_fence(drop_think(out).trim()))
}

async fn claude_api(system: &str, user: &str) -> Result<String, String> {
    let key = env("ANTHROPIC_API_KEY");
    if key.is_empty() {
        return Err("ANTHROPIC_API_KEY 가 없다 — 서버 환경변수로 넣는다".into());
    }
    let model = [env("GN_AI_MODEL"), env("ANTHROPIC_MODEL")]
        .into_iter()
        .find(|m| !m.is_empty())
        .unwrap_or_else(|| API_MODEL.to_owned());
    let base = match env("GN_ANTHROPIC_URL") {
        u if u.is_empty() => "https://api.anthropic.com".to_owned(),
        u => u.trim_end_matches('/').to_owned(),
    };
    claude_api_at(&base, &key, &model, system, user, timeout()).await
}

/// Messages API 한 번(주소 · 키 · 모델을 받는다 — 시험은 loopback 가짜 서버)
async fn claude_api_at(
    base: &str,
    key: &str,
    model: &str,
    system: &str,
    user: &str,
    t: Duration,
) -> Result<String, String> {
    let body = json!({
        "model": model, "max_tokens": 4000, "system": system,
        "messages": [{"role": "user", "content": user}],
        // 계산 · 기준 대조는 코드가 했다 — 읽고 정리만
        "output_config": {"effort": "low"},
    });
    let c = client(t, base)?;
    // SDK 처럼 연결 오류 · 408 · 409 · 429 · 5xx 는 두 번까지 다시
    let mut last = String::new();
    for n in 0..3u32 {
        if n > 0 {
            tokio::time::sleep(Duration::from_millis(500 * 2u64.pow(n - 1))).await;
        }
        let r = c
            .post(format!("{base}/v1/messages"))
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01")
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .send()
            .await;
        let r = match r {
            Ok(r) => r,
            Err(_) => {
                last = "Anthropic API 에 연결하지 못했다(인터넷)".into();
                continue;
            }
        };
        let st = r.status().as_u16();
        match st {
            200..=299 => {}
            401 => {
                return Err("Anthropic API 키가 맞지 않는다 — 환경변수 ANTHROPIC_API_KEY".into());
            }
            403 => return Err("Anthropic API 키에 권한이 없다(크레딧 · 조직 설정)".into()),
            408 | 409 | 429 | 500..=599 => {
                last = if st == 429 {
                    "Anthropic API 사용 한도 — 잠시 뒤 다시 묻는다".into()
                } else {
                    format!("Anthropic API 오류 {st}")
                };
                continue;
            }
            _ => return Err(format!("Anthropic API 오류 {st}")),
        }
        let v = json_of(r)
            .await
            .ok_or_else(|| "Anthropic API 답이 JSON 이 아니다".to_owned())?;
        if v["stop_reason"] == "refusal" {
            return Err("모델이 이 질문에 답하지 않았다".into());
        }
        let text: String = v["content"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect();
        return Ok(text.trim().to_owned());
    }
    Err(last)
}

// ── claude CLI(하위 프로세스) ─────────────────────────────────────────

/// claude 자리 — `GN_CLAUDE_BIN`, 없으면 PATH 의 claude, 없으면 ~/.local/bin/claude(.exe)
fn claude_exe() -> Result<PathBuf, String> {
    let set = env("GN_CLAUDE_BIN");
    if !set.is_empty() {
        let p = PathBuf::from(&set);
        return if p.is_file() {
            Ok(p)
        } else {
            Err(format!(
                "claude 명령이 없다 — GN_CLAUDE_BIN({set}) 이 파일이 아니다"
            ))
        };
    }
    if let Some(path) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&path) {
            let p = d.join("claude");
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        for n in ["claude.exe", "claude"] {
            let p = Path::new(&home).join(".local").join("bin").join(n);
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    Err("claude 명령이 없다 — Claude Code 를 설치했으면 PATH 에 넣거나 GN_CLAUDE_BIN 으로 자리를 알려 준다".into())
}

/// 파이썬 `s[-n:]`(글자 단위)
fn tail_chars(s: &str, n: usize) -> &str {
    let c = s.chars().count();
    if c <= n {
        return s;
    }
    let (i, _) = s.char_indices().nth(c - n).unwrap_or((0, ' '));
    &s[i..]
}

/// 출력 끝까지 읽기(다른 실에서 — 막힌 파이프로 자식이 서지 않게)
fn drain(mut r: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = r.read_to_end(&mut b);
        b
    })
}

/// `claude -p` 한 번(막는 함수 — `spawn_blocking` 에서). cwd 는 이 서버의 state 폴더.
fn claude_cli(
    exe: &Path,
    cwd: &Path,
    model: &str,
    t: Duration,
    system: &str,
    user: &str,
) -> Result<String, String> {
    let mut cmd = Command::new(exe);
    cmd.args(["-p", "--output-format", "text", "--no-session-persistence"]);
    if !model.is_empty() {
        cmd.args(["--model", model]);
    }
    cmd.args(["--append-system-prompt", system, "--disallowedTools", DENY])
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // 장기 토큰이 있으면 API 키가 이기지 않게(그쪽은 API 요금으로 나간다)
    if !env("CLAUDE_CODE_OAUTH_TOKEN").is_empty() {
        cmd.env_remove("ANTHROPIC_API_KEY");
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("claude 를 띄우지 못했다 — {e}"))?;
    let out = drain(child.stdout.take().ok_or("claude 출력 없음")?);
    let err = drain(child.stderr.take().ok_or("claude 출력 없음")?);
    if let Some(mut stdin) = child.stdin.take() {
        let u = user.to_owned();
        std::thread::spawn(move || {
            let _ = stdin.write_all(u.as_bytes());
        });
    }
    let end = Instant::now() + t;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("claude 가 {}초 안에 답하지 않았다", t.as_secs()));
            }
            Err(e) => return Err(format!("claude 를 기다리지 못했다 — {e}")),
        }
    };
    let out = String::from_utf8_lossy(&out.join().unwrap_or_default()).into_owned();
    let err = String::from_utf8_lossy(&err.join().unwrap_or_default()).into_owned();
    if !status.success() {
        let src = if !err.is_empty() {
            err
        } else if !out.is_empty() {
            out
        } else {
            "claude 실패".into()
        };
        let mut msg = tail_chars(&src, 300).to_owned();
        let low = msg.to_lowercase();
        if ["auth", "log in", "logged in", "/login", "401"]
            .iter()
            .any(|w| low.contains(w))
        {
            let short: String = msg.trim().chars().take(120).collect();
            msg = format!(
                "Claude 로그인이 없거나 만료됐다 — `claude setup-token` 값을 서버 환경변수 CLAUDE_CODE_OAUTH_TOKEN 에. ({short})"
            );
        }
        return Err(msg);
    }
    Ok(out.trim().to_owned())
}

// ── 로컬 llama-server ────────────────────────────────────────────────

/// 이 서버가 띄운 llama-server
static PROC: Mutex<Option<Child>> = Mutex::new(None);

fn proc_alive() -> bool {
    let mut p = PROC.lock().unwrap_or_else(PoisonError::into_inner);
    match p.as_mut() {
        Some(c) => matches!(c.try_wait(), Ok(None)),
        None => false,
    }
}

fn llama_dir() -> PathBuf {
    match env("GN_LLAMA_DIR") {
        d if !d.is_empty() => PathBuf::from(d),
        _ => std::env::var_os("HOME")
            .map_or_else(|| PathBuf::from("llm"), |h| Path::new(&h).join("llm")),
    }
}

/// llm.ping — 로컬일 때만(2초). 스위치가 꺼져 있으면 묻지 않는다.
pub async fn ping(s: &Setting) -> Map<String, Value> {
    let mut m = Map::new();
    if s.mode != "local" {
        return m;
    }
    if !on() {
        m.insert("up".into(), json!(false));
        m.insert("err".into(), json!("GN_LLM 꺼짐"));
        return m;
    }
    let url = if s.url.is_empty() { LOCAL_URL } else { &s.url };
    let got = async {
        let c = client(Duration::from_secs(2), url).map_err(|_| "ClientError")?;
        let r = c
            .get(format!("{url}/v1/models"))
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    "TimeoutException"
                } else {
                    "ConnectError"
                }
            })?;
        if !r.status().is_success() {
            return Err("HTTPStatusError");
        }
        let v = json_of(r).await.ok_or("JSONDecodeError")?;
        let models: Vec<Value> = v["data"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|x| {
                let id = x["id"].as_str().unwrap_or_default();
                json!(id.rsplit(['/', '\\']).next().unwrap_or_default())
            })
            .take(5)
            .collect();
        Ok(models)
    }
    .await;
    match got {
        Ok(models) => {
            m.insert("up".into(), json!(true));
            m.insert("models".into(), json!(models));
        }
        Err(e) => {
            m.insert("up".into(), json!(false));
            m.insert("err".into(), json!(e));
        }
    }
    m
}

fn is_up(m: &Map<String, Value>) -> bool {
    m.get("up") == Some(&Value::Bool(true))
}

/// `^https?://(?:127\.0\.0\.1|localhost)(?::(\d+))?` — Some(포트 글) 이면 이 PC
fn local_port(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))?;
    let rest = rest
        .strip_prefix("127.0.0.1")
        .or_else(|| rest.strip_prefix("localhost"))?;
    let port: String = rest
        .strip_prefix(':')
        .map(|p| p.chars().take_while(char::is_ascii_digit).collect())
        .unwrap_or_default();
    Some(if port.is_empty() { "80".into() } else { port })
}

/// (started, up) — llm.start_local(wait)
pub async fn start_local(
    s: &Setting,
    state: &Path,
    wait: Duration,
) -> Result<(bool, bool), String> {
    if !on() {
        return Err("여기서 켤 수 없다 — 서버 설정 GN_LLM=1 이 꺼져 있다".into());
    }
    let url = if s.url.is_empty() {
        LOCAL_URL.to_owned()
    } else {
        s.url.clone()
    };
    let probe = Setting {
        mode: "local".into(),
        url: url.clone(),
        model: s.model.clone(),
    };
    if is_up(&ping(&probe).await) {
        return Ok((false, true));
    }
    let dir = llama_dir();
    let exe = ["llama-server.exe", "llama-server"]
        .iter()
        .map(|n| dir.join("vulkan").join(n))
        .find(|p| p.is_file());
    let gguf = dir.join(if s.model.ends_with(".gguf") {
        s.model.as_str()
    } else {
        "qwen3-8b.gguf"
    });
    let port = local_port(&url);
    let (Some(port), Some(exe)) = (port.clone(), exe.filter(|_| gguf.is_file())) else {
        return Err(if port.is_none() {
            "여기서 켤 수 없다 — 이 PC 주소가 아니다".into()
        } else {
            format!(
                "여기서 켤 수 없다 — {} 에 vulkan/llama-server 와 모델(.gguf)이 없다",
                dir.display()
            )
        });
    };
    if !proc_alive() {
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(state.join("llama-server.log"))
            .map_err(|e| format!("로그 파일을 열지 못했다 — {e}"))?;
        let log2 = log.try_clone().map_err(|e| e.to_string())?;
        // -b · -ub 작게: 한 번에 큰 묶음을 GPU 에 넘기면 GPU 시간 제한에 걸려 죽는다(파이썬 판 그대로)
        let child = Command::new(&exe)
            .args(["-m"])
            .arg(&gguf)
            .args([
                "-ngl",
                "99",
                "-c",
                "16384",
                "--jinja",
                "-np",
                "1",
                "-b",
                "512",
                "-ub",
                "256",
                "--host",
                "127.0.0.1",
                "--port",
                &port,
            ])
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(log2)
            .spawn()
            .map_err(|e| format!("llama-server 를 띄우지 못했다 — {e}"))?;
        *PROC.lock().unwrap_or_else(PoisonError::into_inner) = Some(child);
    }
    let end = Instant::now() + wait;
    while Instant::now() < end {
        if !proc_alive() {
            return Err("llama-server 가 바로 꺼졌다 — state/llama-server.log 를 본다".into());
        }
        if is_up(&ping(&probe).await) {
            return Ok((true, true));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Ok((true, is_up(&ping(&probe).await)))
}

/// llm.ask(system, user) — Err 는 사람이 읽을 글
pub async fn ask(s: &Setting, state: &Path, system: &str, user: &str) -> Result<String, String> {
    if !on() {
        return Err(
            "LLM 부르기가 꺼져 있다 — 서버 설정 GN_LLM=1(사용량이 나가는 바깥 호출 · 프로그램 띄우기)".into(),
        );
    }
    match mode(s).as_deref() {
        Some("local") => {
            let url = if s.url.is_empty() { LOCAL_URL } else { &s.url };
            match openai(url, "", &s.model, system, user, true).await {
                Ok(t) => Ok(t),
                Err(OaErr::Other(m)) => Err(m),
                Err(e) => {
                    // 500 = GPU 가 끊겨 서버가 못 쓰게 됐다 — 내가 켠 것이면 껐다 켠다
                    if let OaErr::Status(code, _) = &e {
                        if *code < 500 || !proc_alive() {
                            return Err(e.msg());
                        }
                        if let Some(mut c) =
                            PROC.lock().unwrap_or_else(PoisonError::into_inner).take()
                        {
                            let _ = c.kill();
                            let _ = c.wait();
                        }
                    }
                    if !start_local(s, state, Duration::from_secs(60)).await?.1 {
                        return Err(
                            "로컬 LLM 서버를 켰지만 1분 안에 뜨지 않았다 — 잠시 뒤 다시 묻는다"
                                .into(),
                        );
                    }
                    openai(url, "", &s.model, system, user, true)
                        .await
                        .map_err(OaErr::msg)
                }
            }
        }
        Some("claude-api") => claude_api(system, user).await,
        Some("openai") => {
            let url = env("GN_AI_URL");
            if url.is_empty() {
                return Err("GN_AI_URL 이 없다".into());
            }
            openai(
                &url,
                &env("GN_AI_KEY"),
                &env("GN_AI_MODEL"),
                system,
                user,
                false,
            )
            .await
            .map_err(OaErr::msg)
        }
        Some("claude-cli") => {
            let exe = claude_exe()?;
            let (cwd, sys, usr) = (state.to_path_buf(), system.to_owned(), user.to_owned());
            let model = env("GN_AI_MODEL");
            tokio::task::spawn_blocking(move || {
                claude_cli(&exe, &cwd, &model, timeout(), &sys, &usr)
            })
            .await
            .map_err(|_| "claude 실행이 끊겼다".to_owned())?
        }
        _ => Err("LLM 이 꺼져 있다(GN_AI)".into()),
    }
}

// ── 반복 제한(파이썬 판 rate_and_headers 의 /api/ai/ask 줄) ────────────────

static HITS: LazyLock<Mutex<HashMap<String, Vec<f64>>>> = LazyLock::new(Default::default);

fn epoch() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// 넘으면 Some(Retry-After 초)
fn rate_hit(key: &str, now: f64) -> Option<i64> {
    let (limit, win) = RATE;
    let mut h = HITS.lock().unwrap_or_else(PoisonError::into_inner);
    let kept: Vec<f64> = h
        .get(key)
        .map(|v| v.iter().copied().filter(|t| now - t < win).collect())
        .unwrap_or_default();
    if kept.len() >= limit {
        return Some((win - (now - kept[0])) as i64 + 1);
    }
    let mut kept = kept;
    kept.push(now);
    h.insert(key.to_owned(), kept);
    if h.len() > 5000 {
        h.clear();
    }
    None
}

/// 누구 — 로그인 아이디, 없으면 손님 주소(같은 망 안이면 Cloudflare 가 붙인 원래 주소)
fn who_key(login: Option<&str>, peer: IpAddr, h: &HeaderMap) -> String {
    if let Some(l) = login {
        return format!("u:{l}");
    }
    let ip = peer.to_canonical();
    match h.get("cf-connecting-ip").and_then(|v| v.to_str().ok()) {
        Some(c) if !c.is_empty() && crate::write::is_private(ip) => format!("ip:{c}"),
        _ => format!("ip:{ip}"),
    }
}

// ── 처리기(nopy::defined 가 부른다) ──────────────────────────────────────

fn detail(code: StatusCode, msg: &str) -> Response {
    let mut res = ported::json(&json!({"detail": msg}));
    *res.status_mut() = code;
    res
}

async fn with_db<T: Send + 'static>(
    app: &AppState,
    f: impl FnOnce(&Connection) -> anyhow::Result<T> + Send + 'static,
) -> Option<T> {
    let db = app.db.clone()?;
    match tokio::task::spawn_blocking(move || f(&db.open_rw()?)).await {
        Ok(Ok(v)) => Some(v),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "AI 답변 설정 — DB 실패");
            None
        }
        Err(_) => None,
    }
}

/// GET /api/settings/ai-llm 의 몸 — {**setting, now, env, local_url, **ping} (+ exec: GN_LLM)
async fn status(s: &Setting) -> Map<String, Value> {
    let mut m = s.json();
    m.insert("now".into(), json!(mode(s)));
    m.insert("env".into(), json!(configured()));
    m.insert("local_url".into(), json!(LOCAL_URL));
    m.extend(ping(s).await);
    m.insert("exec".into(), json!(on()));
    m
}

pub async fn settings_get(app: &AppState) -> Response {
    match with_db(app, |c| Ok(setting(c)?)).await {
        Some(s) => ported::json(&Value::Object(status(&s).await)),
        None => detail(StatusCode::SERVICE_UNAVAILABLE, "설정을 읽지 못했다"),
    }
}

async fn read_obj(req: Request) -> Result<Map<String, Value>, Response> {
    let Ok(b) = axum::body::to_bytes(req.into_body(), 1 << 20).await else {
        return Err(detail(StatusCode::BAD_REQUEST, "본문을 읽지 못했다"));
    };
    match serde_json::from_slice::<Value>(&b) {
        Ok(Value::Object(o)) => Ok(o),
        _ => Err(detail(StatusCode::UNPROCESSABLE_ENTITY, "본문은 JSON 묶음")),
    }
}

/// PUT /api/settings/ai-llm — 로컬을 고르면 꺼져 있을 때 바로 켠다(뜨기는 기다리지 않는다)
pub async fn settings_put(app: &AppState, req: Request) -> Response {
    let body = match read_obj(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let got = with_db(app, move |c| put_setting(c, &body)).await;
    match got {
        None => detail(StatusCode::INTERNAL_SERVER_ERROR, "설정을 쓰지 못했다"),
        Some(Err(m)) => detail(StatusCode::BAD_REQUEST, &m),
        Some(Ok(s)) if s.mode == "local" => start_reply(app, &s).await,
        Some(Ok(s)) => ported::json(&Value::Object(status(&s).await)),
    }
}

async fn start_reply(app: &AppState, s: &Setting) -> Response {
    let Some(state) = app.db.as_ref().map(|d| d.state.clone()) else {
        return detail(StatusCode::SERVICE_UNAVAILABLE, "state 가 없다");
    };
    let r = start_local(s, &state, Duration::ZERO).await;
    let mut m = status(s).await;
    match r {
        Err(e) => {
            m.insert("start_err".into(), json!(e));
        }
        Ok((started, up)) => {
            m.insert("starting".into(), json!(started && !up));
        }
    }
    ported::json(&Value::Object(m))
}

/// POST /api/settings/ai-llm/start
pub async fn settings_start(app: &AppState) -> Response {
    match with_db(app, |c| Ok(setting(c)?)).await {
        Some(s) => start_reply(app, &s).await,
        None => detail(StatusCode::SERVICE_UNAVAILABLE, "설정을 읽지 못했다"),
    }
}

const SYSTEM_HEAD: &str = "너는 경상남도 재난안전상황실의 풍수해 상황판단 보조다. 아래 [지시문]과 [지금 상황]만 근거로 짧게 답한다. \
위키에 없는 것은 '모름'이라 하고, 대피 결정은 권한자 몫으로 남긴다. 연락처 · 실명은 쓰지 않는다. \
답은 개조식 — 소제목 아래 '- ' 항목만 쓰고 문단은 쓰지 않는다. 한 항목에 한 사실, \
끝은 '~함 · ~임 · ~필요' 나 명사로 맺고 '~습니다' 는 쓰지 않는다.";
/// deploy/hermes/gn-situation/SKILL.md — 빌드에 넣는다(`GN_AI_SKILL` 파일이 있으면 그것)
const SKILL: &str = include_str!("../data/SKILL.md");

fn skill() -> String {
    let p = env("GN_AI_SKILL");
    if !p.is_empty()
        && let Ok(t) = std::fs::read_to_string(&p)
    {
        return t;
    }
    SKILL.to_owned()
}

fn sections_err(msg: &str, source: Option<String>) -> Response {
    let m: String = msg.chars().take(300).collect();
    ported::json(&json!({"sections": [{"h": "자유 질문", "items": [m]}], "source": source}))
}

/// POST /api/ai/ask — 예상 질문(q)은 규칙으로, 자유 질문(text)은 LLM 으로. `login` = 로그인 아이디(이 컴퓨터면 반복 제한 없음 — `local`).
pub async fn ask_route(
    app: &AppState,
    peer: SocketAddr,
    login: Option<&str>,
    local: bool,
    req: Request,
) -> Response {
    let headers = req.headers().clone();
    if !local {
        let key = who_key(login, peer.ip(), &headers);
        if let Some(retry) = rate_hit(&key, epoch()) {
            let mut r = detail(
                StatusCode::TOO_MANY_REQUESTS,
                &format!(
                    "너무 자주 불렀다 — {}분 안에 {}번까지. 잠시 뒤 다시",
                    RATE.1 as i64 / 60,
                    RATE.0
                ),
            );
            if let Ok(v) = HeaderValue::from_str(&retry.to_string()) {
                r.headers_mut().insert(header::RETRY_AFTER, v);
            }
            return r;
        }
    }
    let body = match read_obj(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    if body.get("base").is_some_and(crate::setting::truthy) {
        return detail(
            StatusCode::BAD_REQUEST,
            "base 는 받지 않는다 — Rust 판은 이 서버의 자료로만 답한다",
        );
    }
    // sigun = body.get("sigun") or None — 경남 18시군 짧은 이름만
    let sigun = match body.get("sigun") {
        Some(v) if crate::setting::truthy(v) => {
            let s = py_text(Some(v));
            match crate::meeting::SIGUN_FULL.iter().find(|(k, _)| *k == s) {
                Some((k, _)) => Some(*k),
                None => return detail(StatusCode::BAD_REQUEST, &format!("모르는 시군: {s}")),
            }
        }
        _ => None,
    };
    if let Some(q) = body.get("q").filter(|q| crate::setting::truthy(q)) {
        return match crate::situation::ask_preset(app, peer, &headers, py_text(Some(q)), sigun)
            .await
        {
            Some(v) => ported::json(&v),
            None => detail(
                StatusCode::SERVICE_UNAVAILABLE,
                "지금 수치 · 위키로 답을 만들지 못했다(위키 · 격자 자료를 확인)",
            ),
        };
    }
    let text: String = py_text(body.get("text")).trim().chars().take(500).collect();
    if text.is_empty() {
        return detail(StatusCode::BAD_REQUEST, "q 또는 text");
    }
    let Some(s) = with_db(app, |c| Ok(setting(c)?)).await else {
        return detail(StatusCode::SERVICE_UNAVAILABLE, "설정을 읽지 못했다");
    };
    let Some(m) = mode(&s) else {
        return ported::json(&json!({"sections": [{"h": "자유 질문", "items": [
            "LLM 이 연결되지 않았다 — 위 예상 질문은 바로 답한다.",
            "켜는 법: 설정(Ctrl+,) › AI 답변에서 Claude · 로컬 · 기타 중 고른다.",
        ]}], "source": "없음"}));
    };
    if !on() {
        return sections_err(
            "LLM 이 답하지 못했다 — 서버 설정 GN_LLM=1 이 꺼져 있다(사용량이 나가는 바깥 호출 · 프로그램 띄우기)",
            Some(m),
        );
    }
    let Some(ctx) = crate::situation::ask_context(app, peer, &headers, sigun).await else {
        return detail(
            StatusCode::SERVICE_UNAVAILABLE,
            "LLM 위키 · 지금 수치로 맥락을 만들지 못했다(GN_WIKI · 격자 자료를 확인)",
        );
    };
    let system = format!("{SYSTEM_HEAD}\n\n[지시문]\n{}", skill());
    let user = format!("[지금 상황]\n{ctx}\n\n[질문]\n{text}");
    let Some(state) = app.db.as_ref().map(|d| d.state.clone()) else {
        return detail(StatusCode::SERVICE_UNAVAILABLE, "state 가 없다");
    };
    match ask(&s, &state, &system, &user).await {
        Ok(out) => ported::json(&json!({"text": out, "source": m})),
        Err(e) => sections_err(&format!("LLM 이 답하지 못했다 — {e}"), Some(m)),
    }
}

#[cfg(test)]
mod tests;
