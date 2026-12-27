//! 갈아타기(파이썬 판을 끈 뒤) 몫 중 경로가 아닌 것 — 건강 확인 · 끄기 신호 · 빠진 쿼리.
//!
//! - `GET`/`HEAD /healthz` — 프로세스가 살아 있고 state 의 DB 를 열 수 있는가. 파이썬 판에는 없던 경로(새 답).
//!   문(nopy · 쓰기 문)은 그대로 지난다 — 이 컴퓨터(컨테이너 안 `gn-server healthcheck`)는 늘 통과, 바깥 손님은 계정이 있으면 401.
//! - `gn-server healthcheck` — 도커 HEALTHCHECK 용(이미지에 curl 이 없다). `GN_BIND` 의 포트로 127.0.0.1 에 `/healthz` 를 묻고
//!   200 이면 0, 아니면 1 로 끝난다. 바깥은 부르지 않는다.
//! - 로그 — 색 글자는 터미널일 때만(`docker logs` 에 이스케이프가 섞이던 것). 거르기는 `RUST_LOG`(기본 info).
//! - 끄기 신호 — SIGINT(Ctrl+C) 와 **SIGTERM**(`docker stop`)을 같이 받아 받던 요청을 마치고 끝난다(전에는 SIGINT 만 — 도커는 10초 뒤 SIGKILL).
//!   설정 화면에서 키를 바꾸면 스스로도 이 길로 끝난다([`finish`]) — 도커가 다시 띄운다.
//! - 파이썬 판 없이(`GN_NO_PYTHON=1`) 꼭 있어야 할 쿼리가 빠진 요청 — FastAPI 처럼 422(`missing`). 옮긴 읽기는 그 꼴을 파이썬 판에 넘겼으므로
//!   넘길 곳이 없으면 503 이 되던 것(nopy.rs `refuse` 가 여기를 먼저 본다).

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    sync::OnceLock,
    time::{Duration, Instant},
};

use axum::{
    extract::{Request, State},
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;

use crate::{AppState, ported};

static STARTED: OnceLock<Instant> = OnceLock::new();

/// 뜬 시각 — main 이 맨 먼저 부른다
pub fn mark_start() {
    let _ = STARTED.set(Instant::now());
}

/// `GET`/`HEAD /healthz`
pub async fn healthz(State(app): State<AppState>, req: Request) -> Response {
    let head = req.method() == Method::HEAD;
    if !head && req.method() != Method::GET {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            [(header::ALLOW, "GET, HEAD")],
        )
            .into_response();
    }
    let db = match app.db.clone() {
        None => None,
        Some(db) => Some(
            tokio::task::spawn_blocking(move || {
                db.open()
                    .and_then(|c| c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0)))
                    .is_ok()
            })
            .await
            .unwrap_or(false),
        ),
    };
    let ok = db != Some(false);
    let body = json!({
        "ok": ok,
        "by": "rust",
        "version": std::env::var("APP_VERSION").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").into()),
        "nopy": crate::nopy::on(),
        "db": db,
        "uptime_s": STARTED.get().map_or(0, |t| t.elapsed().as_secs()),
    });
    let mut res = ported::json(&body);
    *res.status_mut() = if ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    res.headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().expect("고정 글"));
    let res = ported::stamp(res);
    if head {
        let (parts, _) = res.into_parts();
        return Response::from_parts(parts, axum::body::Body::empty());
    }
    res
}

/// `gn-server healthcheck` — 0(200) · 1(그 밖). 바깥은 부르지 않는다(127.0.0.1 만).
pub fn healthcheck_cli() -> i32 {
    let bind = std::env::var("GN_BIND").unwrap_or_else(|_| "0.0.0.0:8002".into());
    let port = bind.parse::<SocketAddr>().map(|a| a.port()).unwrap_or(8002);
    match ask_local(port) {
        Ok(200) => 0,
        Ok(code) => {
            eprintln!("healthz {code}");
            1
        }
        Err(e) => {
            eprintln!("healthz 못 물음: {e}");
            1
        }
    }
}

fn ask_local(port: u16) -> std::io::Result<u16> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    write!(
        s,
        "GET /healthz HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )?;
    let mut buf = [0u8; 64];
    let n = s.read(&mut buf)?;
    status_of(&buf[..n]).ok_or_else(|| std::io::Error::other("HTTP 상태 줄이 아니다"))
}

/// `HTTP/1.1 200 OK` → 200
fn status_of(b: &[u8]) -> Option<u16> {
    let line = std::str::from_utf8(b).ok()?.lines().next()?;
    let mut it = line.split_whitespace();
    it.next().filter(|v| v.starts_with("HTTP/"))?;
    it.next()?.parse().ok()
}

/// 로그 색 — 표준 출력이 터미널일 때만, `NO_COLOR` 가 있으면 끔(도커 · 파일로 가는 로그는 맨 글자)
pub fn ansi() -> bool {
    use std::io::IsTerminal;
    std::env::var_os("NO_COLOR").is_none() && std::io::stdout().is_terminal()
}

/// 스스로 끝내기 — 키를 바꾼 뒤(keys/win.rs)
static FINISH: tokio::sync::Notify = tokio::sync::Notify::const_new();
/// 받던 요청을 기다리는 한도 — `docker stop` 이 SIGKILL 까지 주는 10초보다 짧게
const FINISH_MAX: Duration = Duration::from_secs(8);

/// `docker stop` 과 같은 끝내기를 스스로 건다: 받던 요청 · 쓰던 DB 를 마치고 끝난다. 긴 요청이 매달려 있어도 [`FINISH_MAX`] 뒤에는 끝난다.
pub fn finish() {
    std::thread::spawn(|| {
        std::thread::sleep(FINISH_MAX);
        tracing::warn!("받던 요청이 다 끝나지 않았다 — 그대로 끝낸다");
        std::process::exit(0);
    });
    FINISH.notify_one();
}

/// SIGINT · SIGTERM · 스스로 끝내기([`finish`]) 중 먼저 온 것
pub async fn shutdown_signal() {
    let int = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(e) => {
                tracing::warn!(error = %e, "SIGTERM 을 받을 수 없다 — Ctrl+C 만");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        () = int => tracing::info!("SIGINT — 받던 요청을 마치고 끝낸다"),
        () = term => tracing::info!("SIGTERM — 받던 요청을 마치고 끝낸다"),
        () = FINISH.notified() => tracing::info!("스스로 끝내기 — 받던 요청을 마치고 끝낸다"),
    }
}

/// 파이썬 판 처리기의 기본값 없는 쿼리(FastAPI 가 없으면 422) — 이관 때 옛 앱의 경로 목록에서 뽑은 표(monitoring-rs 기록)
const REQUIRED: &[(&str, &str, &[&str])] = &[
    ("GET", "/api/grid/sigun", &["layer"]),
    ("GET", "/api/grid/stations", &["layer"]),
    ("GET", "/api/grid/emd", &["sigun"]),
    ("GET", "/api/grid/emdday", &["layer"]),
    ("GET", "/api/ai/shrt_emd", &["sigun", "start"]),
    ("GET", "/api/contacts", &["sigun"]),
    ("GET", "/api/reply/history", &["rid"]),
    ("GET", "/api/wiki/page", &["name"]),
    ("GET", "/api/wiki/src", &["name"]),
    ("GET", "/api/districts", &["sigun"]),
    ("GET", "/api/ai/situation", &["sigun"]),
    ("GET", "/api/sansatai/history", &["fr", "to"]),
    ("DELETE", "/api/reports/wait", &["id"]),
    ("GET", "/api/reports/wait/file", &["id"]),
    ("GET", "/api/reports/logos/img", &["name"]),
    ("GET", "/api/kma/raw", &["path"]),
    ("GET", "/api/kma/pass", &["path"]),
    ("GET", "/api/docs/view", &["path"]),
];

/// 빠진 쿼리 이름들(차례대로) — 없으면 빈 목록
fn missing(method: &str, path: &str, query: Option<&str>) -> Vec<&'static str> {
    let Some((_, _, names)) = REQUIRED.iter().find(|(m, p, _)| *m == method && *p == path) else {
        return Vec::new();
    };
    let have: Vec<String> = form_urlencoded::parse(query.unwrap_or("").as_bytes())
        .map(|(k, _)| k.into_owned())
        .collect();
    names
        .iter()
        .copied()
        .filter(|n| !have.iter().any(|h| h == n))
        .collect()
}

/// 파이썬 판 없이 — 꼭 있어야 할 쿼리가 빠졌으면 FastAPI 꼴 422
pub fn missing_query(method: &Method, path: &str, query: Option<&str>) -> Option<Response> {
    let gone = missing(method.as_str(), path, query);
    if gone.is_empty() {
        return None;
    }
    let detail: Vec<_> = gone
        .iter()
        .map(|n| json!({"type": "missing", "loc": ["query", n], "msg": "Field required", "input": null}))
        .collect();
    let mut res = ported::json(&json!({ "detail": detail }));
    *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    Some(res)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;

    use super::{missing, status_of};

    #[test]
    fn required_query() {
        assert_eq!(missing("GET", "/api/contacts", None), ["sigun"]);
        assert!(missing("GET", "/api/contacts", Some("sigun=%EC%B0%BD")).is_empty());
        assert_eq!(
            missing("GET", "/api/sansatai/history", Some("fr=2026-12-01")),
            ["to"]
        );
        assert_eq!(missing("DELETE", "/api/reports/wait", Some("x=1")), ["id"]);
        // 다른 방법 · 표에 없는 경로는 보지 않는다
        assert!(missing("POST", "/api/reports/wait", None).is_empty());
        assert!(missing("GET", "/api/rain", None).is_empty());
        // 빈 값도 '있다'(FastAPI 도 str 빈 글로 받는다)
        assert!(missing("GET", "/api/districts", Some("sigun=")).is_empty());
    }

    #[test]
    fn law_watch_file_parses() {
        // 이미지에 넣는 법령 감시 목록(server/data/law_watch.json → /srv/law_watch.json) — 이 저장소가 원본이다
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let raw = std::fs::read(root.join("data/law_watch.json")).expect("law_watch.json");
        assert!(serde_json::from_slice::<serde_json::Value>(&raw).is_ok());
    }

    #[test]
    fn status_line() {
        assert_eq!(status_of(b"HTTP/1.1 200 OK\r\n"), Some(200));
        assert_eq!(
            status_of(b"HTTP/1.1 503 Service Unavailable\r\n"),
            Some(503)
        );
        assert_eq!(status_of(b"garbage"), None);
    }

    /// 배포 스크립트(deploy.sh · updater.sh · final-cutover.sh) — 켜기 실패 · 답 없음 · 정상 · 되돌리기를 가짜 docker 로 돌려 본다.
    /// 진짜 컨테이너 · 바깥은 건드리지 않는다(`deploy/unraid/test.sh` 머리글)
    #[cfg(target_os = "linux")]
    #[test]
    fn deploy_scripts_roll_back() {
        let sh = concat!(env!("CARGO_MANIFEST_DIR"), "/../deploy/unraid/test.sh");
        let o = std::process::Command::new("bash")
            .arg(sh)
            .output()
            .expect("bash");
        assert!(
            o.status.success(),
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
    }

    /// deploy/unraid/final-cutover.sh 의 처방(run_final)이 정한 스위치 · 진짜 주소 + 가짜 키(keys/win.rs 시험도 쓴다)
    pub(crate) fn recipe_env() -> HashMap<String, String> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let sh = std::fs::read_to_string(root.join("../deploy/unraid/final-cutover.sh"))
            .expect("스크립트");
        let body = &sh[sh.find("run_final() {").expect("run_final")..];
        let body = &body[..body.find("\n}\n").expect("끝")];
        let mut env: HashMap<String, String> = HashMap::new();
        for tok in body.split_whitespace() {
            let t = tok.trim_matches(|c| matches!(c, '"' | ')' | ';'));
            if let Some((k, v)) = t.split_once('=')
                && k.starts_with("GN_")
                && k.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
            {
                let v = match v {
                    "$PUBLIC_URL" => "https://gisang.day",
                    "$kma" => "https://apihub.kma.go.kr", // kma_base 의 기본(일반 계정)
                    _ => v,
                };
                env.insert(k.into(), v.into());
            }
        }
        assert_eq!(env.get("GN_NO_PYTHON").map(String::as_str), Some("1"));
        // final.env 자리(가짜 값)
        for k in [
            "GN_COLLECT_KMA_KEY",
            "GN_KMA_PASS_KEY",
            "GN_TIDE_KEY",
            "GN_RIVER_KEY",
            "GN_ITS_KEY",
            "GN_GEOCODE_KEY",
            "GN_SAFETY_FCST_KEY",
            "GN_REPORT_TOKEN",
            "GN_API_KEY",
            "GN_TG_TOKEN",
            "GN_LAW_OC",
            "GN_SAFETY_FLOOD_KEY",
        ] {
            env.insert(k.into(), "probe".into());
        }
        env.insert("GN_TG_CHAT".into(), "1".into());
        // 이미지(Dockerfile ENV)가 정하는 것
        env.insert(
            "GN_LAW_WATCH".into(),
            root.join("data/law_watch.json").display().to_string(),
        );
        for k in ["GN_REPORT_URL", "GN_RHWP_REPORT_URL"] {
            env.insert(k.into(), "http://100.106.116.92:8765".into());
        }
        env
    }

    /// 그 처방으로 각 스위치의 설정 읽기가 **받아들이나**(켜기 · 스케줄러 · 바깥 호출은 하지 않는다 — 생성자만).
    /// 처방에 거절될 이름(예: 없는 `GN_GEOCODE_CUTOVER`)이 끼면 여기서 깨진다.
    #[test]
    fn final_recipe_switches_parse() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let sh = std::fs::read_to_string(root.join("../deploy/unraid/final-cutover.sh"))
            .expect("스크립트");
        let mut env = recipe_env();
        // 설정 화면에서 넣은 키가 이기는 스위치 — 파일 자리와 같이
        assert_eq!(env.get("GN_KEYS_WIN").map(String::as_str), Some("1"));
        assert_eq!(
            env.get("GN_KEYS_FILE").map(String::as_str),
            Some("/keys/keys.txt")
        );
        // GN_RIVER_ALERT=1 은 River::new 가 전역 텔레그램 설정(watch::TG)을 채운다 — 다른 시험을 흔들지 않게 빼고 읽고, 텔레그램은 Tg::from_get 으로 따로 본다
        assert_eq!(env.get("GN_RIVER_ALERT").map(String::as_str), Some("1"));
        env.remove("GN_RIVER_ALERT");
        let get = |k: &str| env.get(k).cloned();
        let dir = std::env::temp_dir().join(format!("gn-recipe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("임시 폴더");
        let db = crate::db::Db::new(dir.clone());
        let some = |what: &str, ok: bool| assert!(ok, "{what} 가 처방을 받아들이지 않았다");
        some(
            "tide",
            crate::tide::Tide::new(get, true).expect("tide").is_some(),
        );
        some(
            "river",
            crate::river::River::new(&get, Some(db.clone()), true)
                .expect("river")
                .is_some(),
        );
        some(
            "its",
            crate::its::Its::new(&get, Some(db.clone()), true)
                .expect("its")
                .is_some(),
        );
        some(
            "safety",
            crate::safety::Safety::new(&get, Some(db.clone()), true)
                .expect("safety")
                .is_some(),
        );
        some(
            "kma pass",
            crate::raw::pass::Pass::new(get, true)
                .expect("pass")
                .is_some(),
        );
        some(
            "law",
            crate::watch::law::Law::new(&get, Some(db.clone()), true)
                .expect("law")
                .is_some(),
        );
        some(
            "rhwp",
            crate::watch::rhwp::Rhwp::new(&get, Some(db.clone()), true)
                .expect("rhwp")
                .is_some(),
        );
        some(
            "sansatai",
            crate::watch::sansatai::Sansatai::new(&get, Some(db.clone()), true)
                .expect("sansatai")
                .is_some(),
        );
        some(
            "telegram",
            crate::watch::Tg::from_get(&get).expect("tg").is_some(),
        );
        let out = crate::outbound::Outbound::new(get)
            .expect("outbound")
            .expect("켜짐");
        assert!(out.tick && out.tg.is_some());
        // geocode.rs 가 거절하는 이름(켤 때 · 다시 받기 때만 받는다)
        assert!(!env.contains_key("GN_GEOCODE_CUTOVER") && !env.contains_key("GN_GEOCODE_EVERY"));
        some(
            "geocode",
            crate::live::conf(&get, "GEOCODE", "https://api.vworld.kr/req/address", true)
                .expect("geocode")
                .is_some(),
        );
        some(
            "flood",
            gn_collect::safety::Portal::with_state(dir.clone(), |k| {
                crate::flood::portal_get(&get, k)
            })
            .is_ok(),
        );
        // 기상청 주소 — kma_base 가 고를 수 있는 둘 다 수집기 · 대신 받기가 진짜 주소로 받아들이고, 이미지에는 그 이름표가 있다
        for h in ["apihub", "apihub-pub"] {
            assert!(
                sh.contains("apihub | apihub-pub)"),
                "kma_base 가 고르는 이름"
            );
            let base = format!("https://{h}.kma.go.kr");
            let get = |k: &str| match k {
                "GN_COLLECT_KMA_BASE" | "GN_KMA_PASS_URL" => Some(base.clone()),
                _ => env.get(k).cloned(),
            };
            let c =
                gn_collect::guard::kma_config(&get, |p| std::fs::read_to_string(p), dir.clone())
                    .expect("기상청 설정");
            assert!(c.live && c.kma_base == base);
            let p = crate::raw::pass::Pass::new(get, true).expect("pass");
            assert!(p.expect("켜짐").live, "{base}");
        }
        let docker = std::fs::read_to_string(root.join("../Dockerfile")).expect("Dockerfile");
        assert!(docker.lines().any(|l| l == "LABEL gn.kma-hosts=2"));
        assert!(docker.lines().any(|l| l == "LABEL gn.keys-win=1"));
        // 보고서 서버용 날씨누리 그림 수집기(docs/REPORT-DATA.md) — 진짜 날씨누리로 켜진다
        // 보고서 서버용 브이월드 타일(요청 때만, 키는 GN_GEOCODE_KEY) — 진짜 주소로 켜진다
        let vw = crate::reportdata::vworld::Vworld::new(&get)
            .expect("브이월드 타일 설정")
            .expect("vworld-tile 켜짐");
        assert!(vw.live);
        let nuri = gn_collect::nuri::config(&get)
            .expect("날씨누리 설정")
            .expect("nuri 켜짐");
        assert!(nuri.live);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
