//! LLM 시험 — 진짜 LLM · 바깥 주소는 부르지 않는다: 가짜 claude 대본(sh) · loopback 가짜 HTTP 서버만.

use std::{net::SocketAddr, os::unix::fs::PermissionsExt, path::PathBuf, time::Duration};

use axum::{Json, Router, http::StatusCode, routing::post};
use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gn-llm-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 가짜 claude — 대본을 쓰고 실행 권한(대본마다 다른 이름)
fn script(dir: &std::path::Path, body: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let p = dir.join(format!("claude{n}"));
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

/// 시험이 여러 실에서 대본을 쓰고 띄우면 갓 쓴 파일이 'Text file busy'(ETXTBSY)일 수 있다 — 몇 번 다시
fn run(
    exe: &std::path::Path,
    cwd: &std::path::Path,
    model: &str,
    t: Duration,
    s: &str,
    u: &str,
) -> Result<String, String> {
    for _ in 0..20 {
        match claude_cli(exe, cwd, model, t, s, u) {
            Err(e) if e.contains("Text file busy") => {
                std::thread::sleep(Duration::from_millis(50));
            }
            r => return r,
        }
    }
    claude_cli(exe, cwd, model, t, s, u)
}

#[test]
fn cli_args_stdin_and_output() {
    let d = tmp("ok");
    let exe = script(
        &d,
        r#"printf 'ARGS:'; printf '%s|' "$@"; printf ' IN:'; cat; printf '\n'"#,
    );
    let out = claude_cli(
        &exe,
        &d,
        "haiku",
        Duration::from_secs(10),
        "지시",
        "질문 하나",
    )
    .unwrap();
    assert!(out.starts_with("ARGS:-p|--output-format|text|--no-session-persistence|--model|haiku|--append-system-prompt|지시|--disallowedTools|Bash Edit"), "{out}");
    assert!(out.ends_with("IN:질문 하나"), "{out}");
    // 모델이 없으면 --model 을 넘기지 않는다
    let out = run(&exe, &d, "", Duration::from_secs(10), "s", "u").unwrap();
    assert!(!out.contains("--model"));
}

#[test]
fn cli_login_error_and_tail() {
    let d = tmp("auth");
    let exe = script(&d, "echo 'Invalid API key · Please run /login' >&2; exit 1");
    let e = run(&exe, &d, "", Duration::from_secs(10), "s", "u").unwrap_err();
    assert!(e.starts_with("Claude 로그인이 없거나 만료됐다"), "{e}");
    assert!(e.contains("CLAUDE_CODE_OAUTH_TOKEN"), "{e}");
    let exe = script(&d, "echo 'boom' ; exit 3");
    assert_eq!(
        run(&exe, &d, "", Duration::from_secs(10), "s", "u").unwrap_err(),
        "boom\n"
    );
    let exe = script(&d, "exit 2");
    assert_eq!(
        run(&exe, &d, "", Duration::from_secs(10), "s", "u").unwrap_err(),
        "claude 실패"
    );
}

#[test]
fn cli_timeout_kills() {
    let d = tmp("slow");
    let exe = script(&d, "exec sleep 30");
    let t0 = std::time::Instant::now();
    let e = run(&exe, &d, "", Duration::from_secs(1), "s", "u").unwrap_err();
    assert!(e.contains("1초 안에 답하지 않았다"), "{e}");
    assert!(t0.elapsed() < Duration::from_secs(10));
}

#[test]
fn missing_binary_is_clear() {
    // GN_CLAUDE_BIN 을 이 시험에서 바꿀 수 없으니(환경은 프로세스 공유) 자리 찾기 글만 본다
    let e = "claude 명령이 없다";
    if let Err(m) = claude_exe() {
        assert!(m.starts_with(e), "{m}");
    }
}

#[test]
fn think_and_fence_like_python() {
    assert_eq!(drop_think("<think>a\nb</think>답"), "답");
    assert_eq!(drop_think("x<think>1</think>y<think>2</think>z"), "xyz");
    assert_eq!(drop_think("x<think>열림만"), "x<think>열림만");
    assert_eq!(drop_fence("```md\n- 하나\n- 둘\n```"), "- 하나\n- 둘");
    assert_eq!(drop_fence("```\n\n```"), "");
    assert_eq!(drop_fence("```md 말\n본문\n```"), "```md 말\n본문\n```");
    assert_eq!(drop_fence("앞 ```\nx\n```"), "앞 ```\nx\n```");
}

#[test]
fn tail_and_port() {
    assert_eq!(tail_chars("가나다라", 2), "다라");
    assert_eq!(tail_chars("ab", 5), "ab");
    assert_eq!(local_port("http://127.0.0.1:8080").as_deref(), Some("8080"));
    assert_eq!(local_port("http://localhost").as_deref(), Some("80"));
    assert_eq!(local_port("https://localhost:9/v1").as_deref(), Some("9"));
    assert_eq!(local_port("http://192.168.0.2:8080"), None);
}

fn db() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT)")
        .unwrap();
    c
}

#[test]
fn setting_round_trip() {
    let c = db();
    assert_eq!(setting(&c).unwrap().mode, "auto");
    let b = |v: Value| v.as_object().unwrap().clone();
    assert_eq!(
        put_setting(&c, &b(json!({"mode": "nope"})))
            .unwrap()
            .unwrap_err(),
        "모르는 방식: nope"
    );
    assert_eq!(
        put_setting(&c, &b(json!({"mode": "local", "url": "ftp://x"})))
            .unwrap()
            .unwrap_err(),
        "주소는 http:// 또는 https:// 로"
    );
    let s = put_setting(
        &c,
        &b(json!({"mode": "local", "url": " http://127.0.0.1:8080// ", "model": " q.gguf "})),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        s,
        Setting {
            mode: "local".into(),
            url: "http://127.0.0.1:8080".into(),
            model: "q.gguf".into()
        }
    );
    let raw: String = c
        .query_row("SELECT value FROM setting WHERE key='ai_llm'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        raw,
        r#"{"mode": "local", "url": "http://127.0.0.1:8080", "model": "q.gguf"}"#
    );
    // 빈 mode 는 자동, 끔은 None
    put_setting(&c, &b(json!({"mode": ""}))).unwrap().unwrap();
    assert_eq!(setting(&c).unwrap().mode, "auto");
    put_setting(&c, &b(json!({"mode": "off"})))
        .unwrap()
        .unwrap();
    assert_eq!(mode(&setting(&c).unwrap()), None);
    // 이상한 저장 값 — 자동
    c.execute("UPDATE setting SET value='[1]' WHERE key='ai_llm'", [])
        .unwrap();
    assert_eq!(setting(&c).unwrap().mode, "auto");
}

#[test]
fn rate_like_python() {
    let k = format!("ip:test-{}", std::process::id());
    for i in 0..30 {
        assert_eq!(rate_hit(&k, 1000.0 + f64::from(i)), None);
    }
    assert_eq!(rate_hit(&k, 1100.0), Some(501));
    // 창(600초)이 지나면 다시
    assert_eq!(rate_hit(&k, 1601.0), None);
}

/// loopback 가짜 서버 — (경로, 상태, 몸)
async fn fake(status: StatusCode, body: Value) -> String {
    let app = Router::new()
        .route(
            "/v1/messages",
            post({
                let body = body.clone();
                move |Json(req): Json<Value>| async move {
                    // 받은 요청 모양을 몸에 되돌려 준다
                    let mut b = body.clone();
                    if b["content"].as_array().is_some_and(|a| !a.is_empty()) {
                        b["content"][0]["text"] = json!(format!(
                            "{}|{}|{}",
                            b["content"][0]["text"].as_str().unwrap_or(""),
                            req["model"].as_str().unwrap_or(""),
                            req["output_config"]["effort"].as_str().unwrap_or("")
                        ));
                    }
                    (status, Json(b))
                }
            }),
        )
        .route(
            "/v1/chat/completions",
            post(move |Json(req): Json<Value>| async move {
                let local = req["max_tokens"] == 700;
                (
                    status,
                    Json(json!({"choices": [{"message": {"content": format!(
                        "<think>생각</think>\n```md\n- 답 {local}\n```"
                    )}}]})),
                )
            }),
        );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

#[tokio::test]
async fn anthropic_api_shape_and_errors() {
    let ok = fake(
        StatusCode::OK,
        json!({"stop_reason": "end_turn", "content": [{"type": "text", "text": " 답"}, {"type": "thinking", "thinking": ""}]}),
    )
    .await;
    let t = Duration::from_secs(5);
    assert_eq!(
        claude_api_at(&ok, "k", "claude-opus-5-5", "s", "u", t)
            .await
            .unwrap(),
        "답|claude-opus-5-5|low"
    );
    let refuse = fake(
        StatusCode::OK,
        json!({"stop_reason": "refusal", "content": []}),
    )
    .await;
    assert_eq!(
        claude_api_at(&refuse, "k", "m", "s", "u", t)
            .await
            .unwrap_err(),
        "모델이 이 질문에 답하지 않았다"
    );
    let bad = fake(StatusCode::UNAUTHORIZED, json!({})).await;
    assert!(
        claude_api_at(&bad, "k", "m", "s", "u", t)
            .await
            .unwrap_err()
            .starts_with("Anthropic API 키가 맞지 않는다")
    );
    let nf = fake(StatusCode::NOT_FOUND, json!({})).await;
    assert_eq!(
        claude_api_at(&nf, "k", "m", "s", "u", t).await.unwrap_err(),
        "Anthropic API 오류 404"
    );
    // 닫힌 loopback 자리 — 연결 실패(다시 두 번 뒤)
    assert_eq!(
        claude_api_at("http://127.0.0.1:9", "k", "m", "s", "u", t)
            .await
            .unwrap_err(),
        "Anthropic API 에 연결하지 못했다(인터넷)"
    );
}

#[tokio::test]
async fn openai_strips_think_and_fence() {
    let u = fake(StatusCode::OK, json!({})).await;
    let out = openai(&u, "", "", "s", "u", true).await;
    assert_eq!(out.ok().as_deref(), Some("- 답 true"));
    let out = openai(&u, "key", "m", "s", "u", false).await;
    assert_eq!(out.ok().as_deref(), Some("- 답 false"));
    let u = fake(StatusCode::INTERNAL_SERVER_ERROR, json!({})).await;
    assert!(matches!(
        openai(&u, "", "", "s", "u", true).await,
        Err(OaErr::Status(500, _))
    ));
    assert!(matches!(
        openai("http://127.0.0.1:9", "", "", "s", "u", true).await,
        Err(OaErr::Connect(_))
    ));
}
