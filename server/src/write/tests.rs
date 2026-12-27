//! 쓰기 스위치 시험 — **꺼져 있으면(기본) 모든 쓰기 요청이 파이썬 판으로 넘어가고 DB 를 쓰기로 열지 않는다**.
//! 켜면 같은 요청을 Rust 가 답한다(시험이 무엇을 가르는지 보이려고 같이 본다).

use std::{
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use axum::{Router, body::Bytes, extract::Request, http::Method, routing::any};
use rusqlite::Connection;

use super::{COOKIE_DAYS, Route, Writes, cookie_value, is_private, session_cookie, write_ok};
use crate::{AppState, account, db::Db, proxy, router};

/// 파이썬 판 db.SCHEMA 중 쓰기 경로가 닿는 표.
const SCHEMA: &str = "
CREATE TABLE post (id INTEGER PRIMARY KEY, kind TEXT NOT NULL, title TEXT NOT NULL, body TEXT NOT NULL DEFAULT '',
  author TEXT NOT NULL DEFAULT '', created TEXT NOT NULL, updated TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'open',
  reply TEXT NOT NULL DEFAULT '', popup INTEGER NOT NULL DEFAULT 0, gone INTEGER NOT NULL DEFAULT 0);
CREATE TABLE decision (id INTEGER PRIMARY KEY AUTOINCREMENT, at TEXT NOT NULL, sigun TEXT NOT NULL, emd TEXT, fam TEXT,
  stage TEXT, act TEXT NOT NULL, pct INTEGER, eta TEXT, note TEXT, who TEXT, gone TEXT);
CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE app_user (id INTEGER PRIMARY KEY, login TEXT UNIQUE NOT NULL, name TEXT NOT NULL DEFAULT '',
  role TEXT NOT NULL CHECK (role IN ('admin','do','sigun')), sigun TEXT, pw TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1,
  created TEXT, last_login TEXT, pending INTEGER NOT NULL DEFAULT 0, must_change INTEGER NOT NULL DEFAULT 0);
CREATE TABLE app_session (token_hash TEXT PRIMARY KEY, user_id INTEGER NOT NULL, created TEXT, expires TEXT, ip TEXT);
CREATE TABLE duty_link (rid TEXT PRIMARY KEY, token TEXT NOT NULL UNIQUE, sigun TEXT NOT NULL, name TEXT NOT NULL, addr TEXT NOT NULL);
CREATE TABLE duty_person (id INTEGER PRIMARY KEY, rid TEXT NOT NULL, rank TEXT NOT NULL, name TEXT NOT NULL, tel TEXT NOT NULL,
  since TEXT NOT NULL, until TEXT);
CREATE TABLE duty_log (id INTEGER PRIMARY KEY, rid TEXT NOT NULL, at TEXT NOT NULL, kind TEXT NOT NULL, who TEXT NOT NULL,
  action TEXT, more TEXT, memo TEXT NOT NULL, photo TEXT);
";

const HOST: &str = "gisang.test:8002";

/// 관리자 하나(비밀번호 password1, 쿠키 값 'admintok')가 든 state 폴더.
fn state(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gn-write-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let con = Connection::open(dir.join("gnweather.db")).unwrap();
    con.execute_batch(SCHEMA).unwrap();
    con.execute(
        "INSERT INTO app_user (id, login, name, role, pw, created) VALUES (1, 'boss', '관리', 'admin', ?1, '2026-01-01 00:00:00')",
        [account::hash_pw("password1").unwrap()],
    )
    .unwrap();
    con.execute(
        "INSERT INTO app_session VALUES (?1, 1, '2026-01-01 00:00:00', '2999-01-01 00:00:00', '')",
        [account::token_hash("admintok")],
    )
    .unwrap();
    // 지도 설정 줄 — 없으면 파이썬 판 기본값 객체를 고치는 곁효과 때문에 넘긴다(mapset.rs)
    con.execute(
        "INSERT INTO setting VALUES ('map', '{\"layer\": \"obs15\"}')",
        [],
    )
    .unwrap();
    dir
}

/// 모든 옮긴 쓰기 경로 + 이웃(옮기지 않은 쓰기)의 요청 — (방법, 경로, 본문).
fn requests() -> Vec<(Method, &'static str, &'static str)> {
    vec![
        (
            Method::POST,
            "/api/auth/login",
            r#"{"login":"boss","password":"password1"}"#,
        ),
        (Method::POST, "/api/auth/logout", ""),
        (Method::GET, "/api/auth/me", ""),
        (
            Method::POST,
            "/api/auth/password",
            r#"{"old":"password1","new":"password2"}"#,
        ),
        (
            Method::POST,
            "/api/auth/signup",
            r#"{"login":"new1","password":"password1","name":"이름","role":"do"}"#,
        ),
        (
            Method::POST,
            "/api/auth/setup",
            r#"{"login":"x","password":"password1"}"#,
        ),
        (Method::GET, "/api/auth/users", ""),
        (
            Method::POST,
            "/api/auth/users",
            r#"{"login":"u2","password":"password1","role":"do"}"#,
        ),
        (Method::DELETE, "/api/auth/users/9", ""),
        (Method::PUT, "/api/auth/users/1", r#"{"name":"새 이름"}"#),
        (Method::PUT, "/api/prefs", r#"{"data":{"gn-a":"1"}}"#),
        (
            Method::PUT,
            "/api/prefs/default",
            r#"{"data":{"gn-a":"1"}}"#,
        ),
        (
            Method::POST,
            "/api/posts",
            r#"{"kind":"request","title":"t"}"#,
        ),
        (Method::PUT, "/api/posts/1", r#"{"status":"done"}"#),
        (
            Method::POST,
            "/api/ai/decisions",
            r#"{"sigun":"창원","act":"메모"}"#,
        ),
        (Method::DELETE, "/api/ai/decisions/1", ""),
        (Method::PUT, "/api/settings/retention", r#"{"obs_days":7}"#),
        (Method::PUT, "/api/settings/qpf", r#"{"step":20}"#),
        (Method::PUT, "/api/settings/map", r#"{"layer":"obs60"}"#),
        (
            Method::PUT,
            "/api/settings/contacts-pin",
            r#"{"new":"1234"}"#,
        ),
        // 현장 링크 페이지(auth.OPEN) — 없는 링크는 404
        (Method::POST, "/r/tok0000000/stamp", r#"{"step":"ack"}"#),
        (Method::POST, "/r/tok0000000/seen", ""),
        (Method::PUT, "/api/settings/intervals", r#"{"rain":600}"#),
        (Method::PUT, "/api/settings/saver", r#"{"on":true}"#),
        // 옮기지 않은 쓰기 — 스위치와 상관없이 넘긴다
        (Method::POST, "/api/refresh/rain", ""),
        (Method::PUT, "/api/settings/ai-wiki", r#"{"path":""}"#),
        (Method::POST, "/api/reply/ask", "{}"),
        (Method::POST, "/r/tok0000000/gauge", "{}"),
    ]
}

type Seen = Arc<Mutex<Vec<(String, String, Bytes)>>>;

/// 가짜 파이썬 판 — 받은 요청을 적고 299 로 답한다.
async fn fake_python() -> (String, Seen) {
    let seen: Seen = Arc::default();
    let log = seen.clone();
    let app = Router::new().fallback(any(move |req: Request| {
        let log = log.clone();
        async move {
            let (p, b) = req.into_parts();
            let body = axum::body::to_bytes(b, usize::MAX)
                .await
                .unwrap_or_default();
            log.lock()
                .unwrap()
                .push((p.method.to_string(), p.uri.path().to_owned(), body));
            (axum::http::StatusCode::from_u16(299).unwrap(), "python")
        }
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (format!("http://{addr}"), seen)
}

async fn serve(app: Router) -> SocketAddr {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(l, app.into_make_service_with_connect_info::<SocketAddr>())
            .await
            .unwrap()
    });
    addr
}

/// (상태, Rust 가 답했나) 목록
async fn send_all(addr: SocketAddr) -> Vec<(u16, bool)> {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let mut out = Vec::new();
    for (m, path, body) in requests() {
        let r = client
            .request(m, format!("http://{addr}{path}"))
            .header("host", HOST)
            .header("cookie", "gn_sess=admintok")
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap();
        out.push((r.status().as_u16(), r.headers().contains_key("x-gn-by")));
    }
    out
}

fn fingerprint(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap())
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read(e.path()).unwrap_or_default(),
            )
        })
        .collect();
    v.sort();
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn switch_off_forwards_every_write_and_never_opens_db_for_writing() {
    let dir = state("off");
    let db = Db::new(dir.clone());
    // 스위치는 정확히 "1" 일 때만
    for s in [
        None,
        Some(""),
        Some("0"),
        Some("true"),
        Some("yes"),
        Some(" 1"),
    ] {
        assert!(Writes::new(s, Some(&db)).unwrap().is_none(), "{s:?}");
    }
    let before = fingerprint(&dir);
    let (up, seen) = fake_python().await;
    let app = AppState {
        up: proxy::Upstream::new(&up).unwrap(),
        db: Some(db.clone()),
        out: None,
        tide: None,
    };
    let addr = serve(router(app, Writes::new(None, Some(&db)).unwrap())).await;
    let got = send_all(addr).await;
    let reqs = requests();
    for ((m, path, body), (status, by_rust)) in reqs.iter().zip(&got) {
        assert_eq!(
            (*status, *by_rust),
            (299, false),
            "{m} {path} 는 파이썬 판으로 가야 한다"
        );
        let _ = body;
    }
    // 가짜 파이썬 판이 받은 것 — 같은 차례 · 같은 본문(GET /api/auth/me · users 는 읽기 경로가 아니라 fallback 이 넘긴다)
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), reqs.len());
    for ((m, path, body), (sm, sp, sb)) in reqs.iter().zip(&seen) {
        assert_eq!(
            (m.as_str(), *path, body.as_bytes()),
            (sm.as_str(), sp.as_str(), sb.as_ref())
        );
    }
    assert_eq!(
        db.rw_opens(),
        0,
        "스위치가 꺼져 있으면 DB 를 쓰기로 열지 않는다"
    );
    assert_eq!(fingerprint(&dir), before, "state 폴더가 그대로다");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn switch_on_answers_the_same_requests() {
    let dir = state("on");
    let db = Db::new(dir.clone());
    let (up, seen) = fake_python().await;
    let w = Writes::new(Some("1"), Some(&db)).unwrap();
    assert!(w.is_some());
    let app = AppState {
        up: proxy::Upstream::new(&up).unwrap(),
        db: Some(db.clone()),
        out: None,
        tide: None,
    };
    let addr = serve(router(app, w)).await;
    let got = send_all(addr).await;
    let reqs = requests();
    for ((m, path, _), (status, by_rust)) in reqs.iter().zip(&got) {
        // 회신 요청은 위키 스위치(지구 표)가 꺼져 있으면 반복 제한을 세기 전에 넘긴다
        let ported = Route::of(m, path).is_some() && *path != "/api/reply/ask";
        assert_eq!(*by_rust, ported, "{m} {path} → {status}");
    }
    // 옮기지 않은 셋 + 위키 스위치가 없어 넘긴 회신 요청만 파이썬 판으로
    assert_eq!(seen.lock().unwrap().len(), 4);
    assert!(db.rw_opens() > 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn switch_refuses_bad_setups() {
    let dir = state("bad");
    let db = Db::new(dir.clone());
    assert!(Writes::new(Some("1"), None).is_err(), "GN_STATE 없음");
    assert!(
        Writes::new(Some("1"), Some(&Db::new(dir.join("없는 폴더")))).is_err(),
        "DB 없음"
    );
    // 읽기 전용 파일(언레이드 :ro 처럼) — root 가 아니면 쓸 수 없다
    let file = dir.join("gnweather.db");
    let mut perm = std::fs::metadata(&file).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&file, perm).unwrap();
    if std::fs::OpenOptions::new().write(true).open(&file).is_err() {
        assert!(Writes::new(Some("1"), Some(&db)).is_err(), "읽기 전용 DB");
    }
    let mut perm = std::fs::metadata(&file).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    std::fs::set_permissions(&file, perm).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn routes() {
    for (m, p, want) in [
        (Method::POST, "/api/auth/login", Some(Route::Login)),
        (Method::GET, "/api/auth/login", None),
        (Method::HEAD, "/api/auth/me", None),
        (Method::PUT, "/api/auth/users/12", Some(Route::UserPut(12))),
        (Method::PUT, "/api/auth/users/-3", Some(Route::UserPut(-3))),
        (Method::PUT, "/api/auth/users/012", None),
        (Method::PUT, "/api/auth/users/", None),
        (Method::PUT, "/api/auth/users/1/x", None),
        (Method::DELETE, "/api/auth/users/%31", None),
        (Method::PUT, "/api/posts/7", Some(Route::PostPut(7))),
        (
            Method::DELETE,
            "/api/ai/decisions/4",
            Some(Route::DecisionDel(4)),
        ),
        (Method::POST, "/api/posts/", None),
        (Method::PUT, "/api/settings/saver", Some(Route::Saver)),
        (Method::PUT, "/api/settings/ai-wiki", None),
        (Method::POST, "/api/refresh/rain", None),
    ] {
        assert_eq!(Route::of(&m, p), want, "{m} {p}");
    }
}

#[test]
fn cookies_like_starlette() {
    assert_eq!(cookie_value("a=1; gn_sess=abc ; b"), Ok(Some("abc".into())));
    assert_eq!(cookie_value("gn_sess=a; gn_sess=b"), Ok(Some("b".into())));
    assert_eq!(cookie_value("gn_sess="), Ok(Some(String::new())));
    assert_eq!(cookie_value("x=1"), Ok(None));
    assert_eq!(
        cookie_value("gn_sess=\"abc\""),
        Err(()),
        "따옴표는 파이썬 판이 푼다"
    );
}

/// 쿠키는 서버 쪽 기한(쓰는 동안 미뤄진다)보다 오래 산다 — 날마다 쓰는 화면이 14일째에 끊기지 않게
#[test]
fn session_cookie_outlives_login() {
    let cookie = |https| {
        let mut r = axum::response::Response::new(axum::body::Body::empty());
        session_cookie(&mut r, "tok", https);
        r.headers()["set-cookie"].to_str().unwrap().to_owned()
    };
    assert_eq!(
        cookie(false),
        "gn_sess=tok; HttpOnly; Max-Age=34560000; Path=/; SameSite=lax"
    );
    assert!(cookie(true).ends_with("; Secure"));
    const { assert!(COOKIE_DAYS > account::DAYS) };
}

#[test]
fn private_like_python() {
    // python: ipaddress.ip_address(x).is_private (3.13)
    for (ip, want) in [
        ("127.0.0.1", true),
        ("10.1.2.3", true),
        ("172.20.0.2", true),
        ("172.32.0.1", false),
        ("192.168.1.1", true),
        ("100.106.116.92", false),
        ("8.8.8.8", false),
        ("192.0.0.9", false),
        ("192.0.0.8", true),
        ("0.1.2.3", true),
        ("255.255.255.255", true),
        ("::1", true),
        ("fd00::1", true),
        ("fe80::1", true),
        ("2001:db8::1", true),
        ("2001:4860::8888", false),
        ("2001:3::1", false),
        ("::ffff:8.8.8.8", false),
        ("::ffff:10.0.0.1", true),
    ] {
        assert_eq!(is_private(ip.parse::<IpAddr>().unwrap()), want, "{ip}");
    }
}

#[test]
fn write_ok_like_python() {
    for (role, m, p, want) in [
        ("admin", "DELETE", "/api/anything", true),
        ("do", "GET", "/api/anything", true),
        ("do", "PUT", "/api/prefs", true),
        ("do", "PUT", "/api/prefs/default", false),
        ("sigun", "POST", "/api/refresh/rain", true),
        ("sigun", "POST", "/api/reports/run", false),
        ("do", "POST", "/api/reports/run", true),
        ("do", "PUT", "/api/posts/1", false),
        ("guest", "POST", "/api/posts", false),
    ] {
        assert_eq!(write_ok(role, m, p), want, "{role} {m} {p}");
    }
}
