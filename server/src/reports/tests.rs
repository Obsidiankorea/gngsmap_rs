//! 보고서 창 시험 — **바깥 호출 스위치가 꺼져 있으면(기본) 보고서 창 경로가 모두 파이썬 판으로 가고 보고서 서버에
//! 한 번도 닿지 않는다**. 켜면 같은 요청을 Rust 가 답하고 가짜 보고서 서버(127.0.0.1)만 부른다.
//! 기대 값은 파이썬 3.13 에서 app/reports.py 를 불러 잰 것(주석).

use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    body::Bytes,
    extract::Request,
    http::{Method, StatusCode},
    routing::any,
};
use chrono::NaiveDateTime;
use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;
use crate::{account, outbound::Outbound, router, write::Writes};

// ── 파이썬 판에서 잰 값 ──────────────────────────────────────────────

#[test]
fn strptime_like_python() {
    // [datetime.strptime(d, "%Y%m%d%H%M") 가 되나]
    for (d, ok) in [
        ("202607011230", true),
        ("2026070112", true),
        ("20260701", false),
        ("202613011230", false),
        ("202602301200", false),
        ("000001011200", false),
        ("20260229", false),
        ("20240229", false),
        ("2026070", false),
        ("202607011", false),
        ("2026071", false),
        ("20261231235", true),
        ("202612312359", true),
        ("2026123123590", false),
        ("", false),
    ] {
        assert_eq!(strptime_ok(d), ok, "{d}");
    }
}

fn opts(rid: &str, o: Value) -> Result<Value, String> {
    let Ok(Val::Obj(d)) = cpyjson::loads(&o.to_string()) else {
        panic!("dict");
    };
    match opts_query(rep(rid).unwrap(), &d) {
        Ok(q) => Ok(q.into_iter().map(|(k, v)| (k, Value::String(v))).collect()),
        Err(Some(m)) => Err(m),
        Err(None) => panic!("넘김"),
    }
}

#[test]
fn opts_like_python() {
    // reports._opts(BY_ID[rid], o)
    assert_eq!(
        opts(
            "weather",
            json!({"tm": "2026-07-01 12:30", "wicon": "text", "wicon_mm": "12", "alert_compact": 1.0, "alert_compact_n": " 3 "})
        ),
        Ok(
            json!({"tm": "202607011230", "wicon": "text", "wicon_mm": "12", "alert_compact": "1", "alert_compact_n": "3"})
        )
    );
    let err = |rid, o, m: &str| assert_eq!(opts(rid, o), Err(m.to_owned()));
    err(
        "weather",
        json!({"wicon_mm": "31"}),
        "아이콘 높이(mm)은 3~30 사이 숫자로 넣어 주세요",
    );
    err(
        "weather",
        json!({"wicon": "x"}),
        "날씨 칸에서 고를 수 없는 값입니다",
    );
    err(
        "weather",
        json!({"tm": "abc"}),
        "기준 일시은 YYYYMMDDHHMM 열두 자리로 넣어 주세요",
    );
    err(
        "nature",
        json!({"wrn": "호우, 태풍,호우,x", "kind": "아주아주긴재난이름입니다요", "tail": "(1보)", "step": true}),
        "특보 훑기 간격(분)은 1~60 사이 숫자로 넣어 주세요",
    );
    assert_eq!(opts("nature", json!({"wrn": []})), Ok(json!({})));
    err(
        "nature",
        json!({"wrn": ["x"]}),
        "특보 이력에 넣을 종류을 하나 이상 골라 주세요",
    );
    assert_eq!(
        opts("nature", json!({"wrn": ["호우", 1]})),
        Ok(json!({"wrn": "호우"}))
    );
    assert_eq!(
        opts(
            "report",
            json!({"codes": ["R", "W", "R"], "rain_mode": "hours", "interval": 10, "forecast": "off"})
        ),
        Ok(json!({"codes": "R,W", "rain_mode": "hours", "forecast": "0", "interval": "10"}))
    );
    assert_eq!(
        opts("typhoon", json!({"typ": "007", "title": null})),
        Ok(json!({"typ": "007"}))
    );
    err(
        "typhoon",
        json!({"typ": "0"}),
        "태풍 번호은 1~60 사이 숫자로 넣어 주세요",
    );
    err(
        "typhoon",
        json!({"typ": "99999999999999999999999"}),
        "태풍 번호은 1~60 사이 숫자로 넣어 주세요",
    );
    assert_eq!(
        opts("temp", json!({"extra_n": 0})),
        Ok(json!({"extra_n": "0"}))
    );
    assert_eq!(
        opts("combo", json!({"pages": "", "theme": "dark", "x": 1})),
        Ok(json!({"theme": "dark"}))
    );
    assert_eq!(
        opts("cold", json!({"stage": 5, "tm": 202_607_011_230_i64})),
        Ok(json!({"tm": "202607011230", "stage": "5"}))
    );
    assert_eq!(
        opts(
            "weather",
            json!({"alert_compact": "on", "tm": "2026070112"})
        ),
        Ok(json!({"tm": "2026070112", "alert_compact": "1"}))
    );
    // 유니코드 숫자는 파이썬 \d · int() 가 받는다 — 넘긴다
    let Ok(Val::Obj(d)) = cpyjson::loads(r#"{"typ": "٣"}"#) else {
        panic!()
    };
    assert_eq!(opts_query(rep("typhoon").unwrap(), &d), Err(None));
}

#[test]
fn names_like_python() {
    for (n, want) in [
        (
            "기상상황보고_202607011230.hwp",
            "attachment; filename=\"_______202607011230.hwp\"; filename*=UTF-8''%EA%B8%B0%EC%83%81%EC%83%81%ED%99%A9%EB%B3%B4%EA%B3%A0_202607011230.hwp",
        ),
        (
            "a b\"c.zip",
            "attachment; filename=\"a_b_c.zip\"; filename*=UTF-8''a%20b%22c.zip",
        ),
        ("", "attachment; filename=\"report.hwp\"; filename*=UTF-8''"),
        (
            "x/y.hwp",
            "attachment; filename=\"x_y.hwp\"; filename*=UTF-8''x/y.hwp",
        ),
        ("é", "attachment; filename=\"_\"; filename*=UTF-8''%C3%A9"),
    ] {
        assert_eq!(disposition(n), want, "{n}");
    }
    let now = NaiveDateTime::parse_from_str("2026-12-03 14:06", "%Y-%m-%d %H:%M").unwrap();
    let r = rep("weather").unwrap();
    for (f, want) in [
        (
            "20260701_123000_weather_기상상황보고.hwp",
            "기상상황보고.hwp",
        ),
        ("20260701_123000_weather_", "20260701_123000_weather_"),
        ("20260701_123000__x.hwp", "20260701_123000__x.hwp"),
        ("2026070_123000_w_x", "2026070_123000_w_x"),
        ("20260701_123000_w_x\n", "x"),
        ("20260701_123000_w_a\nb", "20260701_123000_w_a\nb"),
        ("plain.png", "plain.png"),
        ("", "기상상황보고_202612031406.hwp"),
    ] {
        assert_eq!(file_name(f, r, now), want, "{f:?}");
    }
    for (n, m) in [
        ("a.HWPX", "application/x-hwp"),
        ("a.gif", "image/gif"),
        ("zip", "application/octet-stream"),
        ("a.tar.zip", "application/zip"),
        ("b.", "application/octet-stream"),
    ] {
        assert_eq!(media(n), m, "{n}");
    }
    let w = cpyjson::loads(
        r#"[{"label":"기상특보","fail":18,"total":207},{"label":"파고","fail":1,"total":1},{"label":"","fail":1,"total":1},
            {"label":"x","fail":1.0,"total":2},{"label":"참","fail":true,"total":true},"s"]"#,
    )
    .unwrap();
    assert_eq!(
        warn_text(Some(&w)).unwrap(),
        "기상특보 18/207번 · 파고 1/1번(못 받음) · 참 True/True번(못 받음)"
    );
}

#[test]
fn thumbs_match_static_folder() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // 썸네일 목록 = 화면 폴더 static/img/reports/*.png
    let mut have: Vec<String> = std::fs::read_dir(root.join("data/static/img/reports"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_suffix(".png")
                .map(str::to_owned)
        })
        .collect();
    have.sort();
    assert_eq!(have, THUMBS.to_vec());
    // 등록부(server/data/reports.json) — 보고서마다 id · 이름이 비지 않았다
    assert!(!REG.reps.is_empty());
    for r in &REG.reps {
        assert!(!r.id.is_empty() && !r.name.is_empty(), "{}", r.id);
    }
}

#[test]
fn layout_like_python() {
    let l = |s: &str| layout_of(&cpyjson::loads(s).unwrap()).map(|l| l.json());
    let base = l("{}").unwrap();
    assert_eq!(
        base["groups"],
        json!(["풍수해", "기후재난", "재난상황과", "움짤"])
    );
    assert_eq!(base["place"]["weather"], "재난상황과");
    assert_eq!(base["order"][0], "weather");
    let got = l(r#"{"groups":["가"," ",1,"나"],"place":{"weather":"나","daily":"없는"},"order":["gif","gif",5,"x"]}"#)
        .unwrap();
    assert_eq!(got["groups"], json!(["가", "나"]));
    assert_eq!(got["place"]["weather"], "나");
    assert_eq!(got["place"]["daily"], "가");
    assert_eq!(got["order"][0], "gif");
    assert_eq!(got["order"][1], "gif");
    // 파이썬 판이 500 을 낼 모양
    assert!(l(r#"{"place":[1]}"#).is_none());
    assert!(l(r#"{"order":[[1]]}"#).is_none());
    assert!(l(r#"{"order":3}"#).is_none());
    assert!(l("[1]").is_none());
    // 글 차례는 부분 글로 본다: 'weather' 가 빠진다(목록은 rank KeyError — 넘긴다)
    let o = l(r#"{"order":"weather"}"#).unwrap();
    assert!(!o["order"].as_array().unwrap().contains(&json!("weather")));
}

// ── 스위치 ──────────────────────────────────────────────────────────

const SCHEMA: &str = "
CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE app_user (id INTEGER PRIMARY KEY, login TEXT UNIQUE NOT NULL, name TEXT NOT NULL DEFAULT '',
  role TEXT NOT NULL CHECK (role IN ('admin','do','sigun')), sigun TEXT, pw TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1,
  created TEXT, last_login TEXT, pending INTEGER NOT NULL DEFAULT 0, must_change INTEGER NOT NULL DEFAULT 0);
CREATE TABLE app_session (token_hash TEXT PRIMARY KEY, user_id INTEGER NOT NULL, created TEXT, expires TEXT, ip TEXT);
";
const HOST: &str = "gisang.test:8002";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake";

fn state(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gn-reports-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let con = Connection::open(dir.join("gnweather.db")).unwrap();
    con.execute_batch(SCHEMA).unwrap();
    con.execute(
        "INSERT INTO app_user (id, login, name, role, pw, created) VALUES (1, 'boss', '관리', 'admin', 'x', '2026-01-01 00:00:00')",
        [],
    )
    .unwrap();
    con.execute(
        "INSERT INTO app_session VALUES (?1, 1, '2026-01-01 00:00:00', '2999-01-01 00:00:00', '')",
        [account::token_hash("admintok")],
    )
    .unwrap();
    dir
}

/// 보고서 창의 모든 경로(옮긴 것 + 옮기지 않은 것) — (방법, 경로, 본문, 옮긴 묶음).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// 바깥 호출(GN_REPORTS) — 읽기
    OutRead,
    /// 바깥 호출 — 쓰기 문(GN_REPORTS + GN_WRITE)
    OutWrite,
    /// DB 설정만(GN_WRITE)
    Db,
    /// 옮기지 않음
    Never,
}

fn requests() -> Vec<(Method, &'static str, Vec<u8>, Kind)> {
    use Kind::*;
    let j = |s: &str| s.as_bytes().to_vec();
    vec![
        (Method::GET, "/api/reports", vec![], OutRead),
        (Method::GET, "/api/reports/progress", vec![], OutRead),
        (Method::GET, "/api/reports/phrases", vec![], OutRead),
        (Method::GET, "/api/reports/logos", vec![], OutRead),
        (
            Method::GET,
            "/api/reports/logos/img?name=a",
            vec![],
            OutRead,
        ),
        (
            Method::POST,
            "/api/reports/run",
            j(r#"{"id":"weather","opts":{"tm":"202607011230"}}"#),
            OutWrite,
        ),
        (
            Method::PUT,
            "/api/reports/logos/selected",
            j(r#"{"name":"a"}"#),
            OutWrite,
        ),
        (
            Method::POST,
            "/api/reports/logos?name=b",
            PNG.to_vec(),
            OutWrite,
        ),
        (
            Method::PUT,
            "/api/reports/layout",
            j(r#"{"groups":["가","나"]}"#),
            Db,
        ),
        (Method::DELETE, "/api/reports/layout", vec![], Db),
        (
            Method::PUT,
            "/api/reports/meta/weather",
            j(r#"{"memo":"메모"}"#),
            Db,
        ),
        // 옮기지 않은 것(이 시험에서) — 상황판단회의(파이썬 판이 하천 수위를 답하지 않으면 넘긴다) ·
        // 17시 대기(대기 스위치 GN_REPORTS_TICK 이 따로 — wait_switch_owns_the_wait_file) · 샘플
        (
            Method::POST,
            "/api/reports/run",
            j(r#"{"id":"meeting","items":{}}"#),
            Never,
        ),
        (
            Method::POST,
            "/api/reports/wait",
            j(r#"{"id":"weather"}"#),
            Never,
        ),
        (
            Method::DELETE,
            "/api/reports/wait?id=weather",
            vec![],
            Never,
        ),
        (Method::GET, "/api/reports/sample/weather", vec![], Never),
        // 태풍 브리핑 샘플 — 링크 앞(GN_PUBLIC_URL)이 바깥 호출 설정에, state/share 를 쓴다(12-05 옮김, share.rs)
        (Method::POST, "/api/reports/brief-sample", vec![], OutWrite),
    ]
}

type Seen = Arc<Mutex<Vec<(String, String, Option<String>, Bytes)>>>;

/// 받은 요청을 적고 `answer` 로 답하는 가짜 서버(127.0.0.1).
async fn fake(answer: fn(&str, &str) -> (u16, Vec<u8>)) -> (String, Seen) {
    let seen: Seen = Arc::default();
    let log = seen.clone();
    let app = Router::new().fallback(any(move |req: Request| {
        let log = log.clone();
        async move {
            let (p, b) = req.into_parts();
            let body = axum::body::to_bytes(b, usize::MAX)
                .await
                .unwrap_or_default();
            let pq = p.uri.path_and_query().map_or("", |x| x.as_str()).to_owned();
            let auth = p
                .headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            log.lock()
                .unwrap()
                .push((p.method.to_string(), pq.clone(), auth, body));
            let (code, out) = answer(p.method.as_str(), &pq);
            (StatusCode::from_u16(code).unwrap(), out)
        }
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (format!("http://{addr}"), seen)
}

fn python(_: &str, _: &str) -> (u16, Vec<u8>) {
    (299, b"python".to_vec())
}

fn jaenan(m: &str, pq: &str) -> (u16, Vec<u8>) {
    let j = |v: Value| (200, v.to_string().into_bytes());
    match (m, pq.split('?').next().unwrap_or("")) {
        ("GET", "/api/progress") => {
            j(json!({"running": true, "job": "weather", "jobs": [{"job": "weather"}]}))
        }
        ("GET", "/api/phrases/meeting") => j(
            json!({"유의사항": [{"text": "a", "kinds": ["호우", "x"], "subs": [1]}], "조치계획": []}),
        ),
        ("GET", "/api/logos") => {
            j(json!({"logos": [{"name": "a", "user": 1}], "selected": "a", "default": "b"}))
        }
        ("GET", "/api/logos/img") => (200, PNG.to_vec()),
        ("PUT", "/api/logos/selected") => j(json!({"selected": "a"})),
        ("POST", "/api/logos") => j(json!({"name": "b"})),
        ("GET", "/api/run/weather") => j(
            json!({"ok": true, "files": ["/files/20260701_123000_weather_기상상황보고.hwp"],
            "basis": [{"name": "단기예보", "at": "11시"}]}),
        ),
        ("GET", p) if p.starts_with("/files/") => (200, b"HWP-BYTES".to_vec()),
        _ => (404, b"{}".to_vec()),
    }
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

/// (상태, Rust 가 답했나, 본문)
async fn send_all(addr: SocketAddr) -> Vec<(u16, bool, Bytes)> {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let mut out = Vec::new();
    for (m, path, body, _) in requests() {
        let r = client
            .request(m, format!("http://{addr}{path}"))
            .header("host", HOST)
            .header("cookie", "gn_sess=admintok")
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap();
        let by = r.headers().contains_key("x-gn-by");
        out.push((r.status().as_u16(), by, r.bytes().await.unwrap()));
    }
    out
}

fn fingerprint(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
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

fn on(jaenan: &str) -> Option<Arc<Outbound>> {
    let env = [
        ("GN_REPORTS", "1".to_owned()),
        ("GN_REPORT_URL", jaenan.to_owned()),
        ("GN_REPORT_TOKEN", "faketok".to_owned()),
        ("GN_PUBLIC_URL", "http://share.invalid".to_owned()),
    ];
    Outbound::new(
        |k| env.iter().find(|(x, _)| *x == k).map(|(_, v)| v.clone()),
        false,
    )
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn switch_off_forwards_every_report_route_and_never_calls_out() {
    let (jaenan_url, called) = fake(jaenan).await;
    // GN_REPORTS 가 정확히 "1" 이 아니면 꺼짐 — 주소 · 토큰이 다 있어도
    for v in ["", "0", "true", "on"] {
        let env = [
            ("GN_REPORTS", v),
            ("GN_REPORT_URL", jaenan_url.as_str()),
            ("GN_REPORT_TOKEN", "t"),
            ("GN_PUBLIC_URL", "http://x"),
        ];
        let got = Outbound::new(
            |k| {
                env.iter()
                    .find(|(x, _)| *x == k)
                    .map(|(_, v)| (*v).to_owned())
            },
            false,
        )
        .unwrap();
        assert!(got.is_none(), "{v:?}");
    }
    for write in [false, true] {
        let dir = state(if write { "off-w" } else { "off" });
        let db = Db::new(dir.clone());
        let before = fingerprint(&dir);
        let (up, seen) = fake(python).await;
        let app = AppState {
            up: proxy::Upstream::new(&up).unwrap(),
            db: Some(db.clone()),
            out: None,
            tide: None,
        };
        let w = Writes::new(write.then_some("1"), Some(&db), false).unwrap();
        let addr = serve(router(app, w)).await;
        let got = send_all(addr).await;
        let reqs = requests();
        let mut forwarded = Vec::new();
        for ((m, path, body, kind), (status, by_rust, _)) in reqs.iter().zip(&got) {
            // 쓰기 스위치만 켰으면 DB 설정 셋은 Rust(4단계 쓰기), 나머지는 전부 파이썬 판
            let rust = write && *kind == Kind::Db;
            assert_eq!(*by_rust, rust, "{m} {path} (write={write})");
            if !rust {
                assert_eq!(*status, 299, "{m} {path}");
                forwarded.push((m.to_string(), *path, body.clone()));
            }
        }
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), forwarded.len());
        for ((m, path, body), (sm, sp, _, sb)) in forwarded.iter().zip(&seen) {
            assert_eq!((m, *path, body.as_slice()), (sm, sp.as_str(), sb.as_ref()));
        }
        if !write {
            assert_eq!(
                db.rw_opens(),
                0,
                "쓰기 스위치도 꺼져 있으면 DB 를 쓰기로 열지 않는다"
            );
            assert_eq!(fingerprint(&dir), before, "state 폴더가 그대로다");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert!(
        called.lock().unwrap().is_empty(),
        "스위치가 꺼져 있으면 보고서 서버를 부르지 않는다"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn switch_on_answers_and_calls_only_the_fake_report_server() {
    let (jaenan_url, called) = fake(jaenan).await;
    for write in [false, true] {
        called.lock().unwrap().clear();
        let dir = state(if write { "on-w" } else { "on" });
        let db = Db::new(dir.clone());
        let (up, seen) = fake(python).await;
        let app = AppState {
            up: proxy::Upstream::new(&up).unwrap(),
            db: Some(db.clone()),
            out: on(&jaenan_url),
            tide: None,
        };
        let w = Writes::new(write.then_some("1"), Some(&db), false).unwrap();
        let addr = serve(router(app, w)).await;
        let got = send_all(addr).await;
        let mut n_python = 0;
        for ((m, path, _, kind), (status, by_rust, body)) in requests().iter().zip(&got) {
            let rust = match kind {
                Kind::OutRead => true,
                Kind::OutWrite | Kind::Db => write,
                Kind::Never => false,
            };
            assert_eq!(*by_rust, rust, "{m} {path} (write={write}) → {status}");
            if rust {
                assert!(*status < 300, "{m} {path} → {status} {body:?}");
            } else {
                n_python += 1;
            }
        }
        assert_eq!(seen.lock().unwrap().len(), n_python);
        // 보고서 서버에 간 것 — 모두 토큰을 달고, 받기는 파일까지
        let called = called.lock().unwrap().clone();
        assert!(
            called
                .iter()
                .all(|c| c.2.as_deref() == Some("Bearer faketok"))
        );
        let paths: Vec<&str> = called.iter().map(|c| c.1.as_str()).collect();
        assert!(paths.contains(&"/api/progress"));
        assert!(paths.contains(&"/api/logos/img?name=a"));
        assert_eq!(
            paths.iter().any(|p| p.starts_with("/files/")),
            write,
            "받기는 쓰기 문(GN_WRITE)까지 켰을 때만"
        );
        if write {
            let run = &got[5];
            assert_eq!(run.2.as_ref(), b"HWP-BYTES");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn file_urls_outside_the_report_server_are_refused() {
    let base = "http://127.0.0.1:8881";
    assert!(file_url(base, &format!("{base}/files/a.hwp")).is_ok());
    for f in ["@evil.test/x", "@127.0.0.1:9/x", "@localhost/x"] {
        assert!(
            matches!(file_url(base, &format!("{base}{f}")), Err(Fail::Runtime(_))),
            "{f}"
        );
    }
    // 못 읽는 주소 — 파이썬 판도 InvalidURL(500)
    assert!(matches!(
        file_url(base, &format!("{base}:9/x")),
        Err(Fail::Crash)
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn wait_switch_owns_the_wait_file() {
    // GN_REPORTS_TICK=1 은 GN_REPORTS=1 없이 켜지 않는다
    assert!(Outbound::new(|k| (k == "GN_REPORTS_TICK").then(|| "1".to_owned()), false).is_err());
    let (jaenan_url, called) = fake(jaenan).await;
    let dir = state("tick");
    let db = Db::new(dir.clone());
    let (up, seen) = fake(python).await;
    let env = [
        ("GN_REPORTS", "1".to_owned()),
        ("GN_REPORTS_TICK", "1".to_owned()),
        ("GN_REPORT_URL", jaenan_url.clone()),
        ("GN_REPORT_TOKEN", "faketok".to_owned()),
        ("GN_PUBLIC_URL", "http://share.invalid".to_owned()),
    ];
    let out = Outbound::new(
        |k| env.iter().find(|(x, _)| *x == k).map(|(_, v)| v.clone()),
        false,
    )
    .unwrap();
    assert!(out.as_ref().is_some_and(|o| o.tick));
    let app = AppState {
        up: proxy::Upstream::new(&up).unwrap(),
        db: Some(db.clone()),
        out,
        tide: None,
    };
    let w = Writes::new(Some("1"), Some(&db), false).unwrap();
    let addr = serve(router(app, w)).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let send = |m: Method, path: &str, body: &str| {
        client
            .request(m, format!("http://{addr}{path}"))
            .header("host", HOST)
            .header("cookie", "gn_sess=admintok")
            .header("content-type", "application/json")
            .body(body.to_owned())
            .send()
    };
    // 걸 수 없는 보고서 · 옵션 꼴 틀림 — 400, 파일 없음
    let r = send(Method::POST, "/api/reports/wait", r#"{"id":"daily"}"#)
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 400);
    let r = send(
        Method::POST,
        "/api/reports/wait",
        r#"{"id":"weather","opts":{"wicon":"x"}}"#,
    )
    .await
    .unwrap();
    assert_eq!(r.status().as_u16(), 400);
    assert!(!dir.join("reports_wait.json").exists());
    // 걸기 → Rust 가 답하고 곧바로 한 바퀴(보고서 서버에 wait1700=1) → 파일 · ready
    let r = send(
        Method::POST,
        "/api/reports/wait",
        r#"{"id":"weather","tg":true}"#,
    )
    .await
    .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert!(r.headers().contains_key("x-gn-by"));
    let j: Value = serde_json::from_slice(&r.bytes().await.unwrap()).unwrap();
    assert_eq!(j["wait"]["weather"]["state"], "waiting");
    let mut ready = Value::Null;
    for _ in 0..100 {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let text = std::fs::read_to_string(dir.join("reports_wait.json")).unwrap_or_default();
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if v["weather"]["state"] == "ready" {
            ready = v;
            break;
        }
    }
    assert_eq!(ready["weather"]["name"], "기상상황보고.hwp");
    // 텔레그램 키가 없으니 보내기 실패 글(파이썬 판과 같은 글)
    assert_eq!(
        ready["weather"]["tg_st"],
        "fail: 텔레그램 키(TELEGRAM_BOT_TOKEN · TELEGRAM_CHAT_ID)가 없다"
    );
    let f = ready["weather"]["file"].as_str().unwrap().to_owned();
    assert_eq!(
        std::fs::read(dir.join("reports").join(&f)).unwrap(),
        b"HWP-BYTES"
    );
    let paths: Vec<String> = called.lock().unwrap().iter().map(|c| c.1.clone()).collect();
    assert!(
        paths[0].starts_with("/api/run/weather?wait1700=1"),
        "{paths:?}"
    );
    // 풀기 → 파일도 지운다
    let r = send(Method::DELETE, "/api/reports/wait?id=weather", "")
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    let j: Value = serde_json::from_slice(&r.bytes().await.unwrap()).unwrap();
    assert_eq!(j["wait"], json!({}));
    assert!(!dir.join("reports").join(&f).exists());
    // 빠진 id(422) 는 파이썬 판
    let r = send(Method::DELETE, "/api/reports/wait", "").await.unwrap();
    assert_eq!(r.status().as_u16(), 299);
    assert_eq!(seen.lock().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}
