//! 조위 시험 — 정답은 파이썬 판 app/tide.py(파이썬 3.13 · httpx 0.29)로 잰 값.
//! 스위치: 꺼져 있으면 `/api/tide` · 수동 조회가 **같은 차례로 가짜 파이썬 판에** 가고 가짜 조위 API 요청 0 · state 그대로.

use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use axum::{Router, extract::Request, routing::any};
use chrono::{NaiveDate, NaiveDateTime};
use rusqlite::Connection;

use super::{
    LIVE_URL, Num, STATIONS, Tide, aged, build, nums, parse, quote_plus, spring, status_text,
};
use crate::{
    AppState,
    cpyjson::{self, Val},
    db::Db,
    proxy, router,
    write::Writes,
};

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let m: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |k| m.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone())
}

const OK: [(&str, &str); 3] = [
    ("GN_TIDE", "1"),
    ("GN_TIDE_URL", "http://127.0.0.1:9/1192136/x"),
    ("GN_TIDE_KEY", "fakekey"),
];

#[test]
fn off_unless_exactly_one() {
    for s in ["", "0", "true", " 1", "1 "] {
        let mut p = OK.to_vec();
        p[0] = ("GN_TIDE", s);
        assert!(Tide::new(env(&p), true).unwrap().is_none(), "{s:?}");
    }
    // 꺼져 있으면 나머지는 읽지도 않는다(진짜 주소여도)
    assert!(
        Tide::new(env(&[("GN_TIDE_URL", LIVE_URL)]), true)
            .unwrap()
            .is_none()
    );
    assert!(Tide::new(env(&OK), true).unwrap().is_some());
}

#[test]
fn refuses_what_could_be_live() {
    let with = |k: &'static str, v: &'static str| {
        let mut p: Vec<(&str, &str)> = OK.iter().filter(|(x, _)| *x != k).copied().collect();
        if !v.is_empty() {
            p.push((k, v));
        }
        p
    };
    for (k, v, why) in [
        ("GN_TIDE_URL", "", "주소 없음"),
        ("GN_TIDE_URL", LIVE_URL, "진짜 주소인데 live 아님"),
        ("GN_TIDE_URL", "http://apis.data.go.kr/x", "바깥 이름"),
        (
            "GN_TIDE_URL",
            "http://127.0.0.1.nip.io:9/x",
            "loopback 처럼 보이는 이름",
        ),
        ("GN_TIDE_URL", "http://10.0.0.1:9/x", "사설 주소"),
        ("GN_TIDE_URL", "http://127.0.0.1:9/x?serviceKey=a", "쿼리"),
        ("GN_TIDE_URL", "http://u@127.0.0.1:9/x", "사용자"),
        ("GN_TIDE_URL", "ftp://127.0.0.1/x", "http 아님"),
        ("GN_TIDE_KEY", "", "키 없음"),
        ("GN_TIDE_KEY", "a b", "빈칸 든 키"),
        ("GN_TIDE_EVERY", "x", "주기 글"),
    ] {
        assert!(Tide::new(env(&with(k, v)), true).is_err(), "{why}");
    }
    assert!(Tide::new(env(&OK), false).is_err(), "GN_STATE 없음");
    // live 문 — 글자 그대로의 진짜 주소만(이 시험은 만들기만 하고 부르지 않는다)
    let mut live = OK.to_vec();
    live[1] = ("GN_TIDE_URL", LIVE_URL);
    live.push(("GN_TIDE_LIVE", "1"));
    assert!(Tide::new(env(&live), true).unwrap().is_some());
    live[1] = ("GN_TIDE_URL", "https://apis.data.go.kr/other");
    assert!(Tide::new(env(&live), true).is_err(), "다른 경로");
    live[1] = ("GN_TIDE_URL", "https://evil.example/x");
    assert!(Tide::new(env(&live), true).is_err(), "다른 이름");
}

#[test]
fn query_and_status_text_like_httpx() {
    // httpx.Request("GET", u, params=…).url 로 잰 값
    assert_eq!(
        quote_plus("a+b/c=d%e f~*'()!한"),
        "a%2Bb%2Fc%3Dd%25e+f~%2A%27%28%29%21%ED%95%9C"
    );
    let u = "http://127.0.0.1:34777/redir?serviceKey=a%2Bb%2Fc%3Dd%25e+f&type=json&min=10";
    assert_eq!(
        status_text(302, Some("http://x/y"), u),
        format!(
            "Redirect response '302 Found' for url '{u}'\nRedirect location: 'http://x/y'\nFor more information check: https://developer.mozilla.org/en-US/docs/Web/HTTP/Status/302"
        )
    );
    let u = "http://127.0.0.1:34777/x?serviceKey=a%2Bb%2Fc%3Dd%25e+f&type=json&min=10";
    assert_eq!(
        status_text(500, Some("http://x/y"), u),
        format!(
            "Server error '500 Internal Server Error' for url '{u}'\nFor more information check: https://developer.mozilla.org/en-US/docs/Web/HTTP/Status/500"
        )
    );
    assert!(status_text(413, None, "u").starts_with("Client error '413 Request Entity Too Large'"));
}

#[test]
fn parse_like_python() {
    let ok = |s: &str| parse(&cpyjson::loads(s).unwrap());
    for (body, want) in [
        ("[1]", "'list' object has no attribute 'get'"),
        ("null", "'NoneType' object has no attribute 'get'"),
        (r#""x""#, "'str' object has no attribute 'get'"),
        (r#"{"header": [1]}"#, "'list' object has no attribute 'get'"),
        (
            r#"{"header": {"resultCode": "03", "resultMsg": "NO DATA"}}"#,
            "조위 API 03: NO DATA",
        ),
        (r#"{"header": {"resultCode": 3.5}}"#, "조위 API 3.5: None"),
        (r#"{"header": {}}"#, "조위 API None: None"),
        (
            r#"{"header": {"resultCode": "00"}, "body": [1]}"#,
            "'list' object has no attribute 'get'",
        ),
        (
            r#"{"header": {"resultCode": 0}, "body": {"items": "x"}}"#,
            "'str' object has no attribute 'get'",
        ),
        (
            r#"{"header": {"resultCode": "0"}, "body": {"items": {"item": {"a": 1}}}}"#,
            "string indices must be integers, not 'str'",
        ),
        (
            r#"{"header": {"resultCode": "00"}, "body": {"items": {"item": 5}}}"#,
            "'int' object is not iterable",
        ),
        (
            r#"{"header": {"resultCode": "00"}, "body": {"items": {"item": [{"x": 1}]}}}"#,
            "'obsrvnDt'",
        ),
        (
            r#"{"header": {"resultCode": "00"}, "body": {"items": {"item": [[1]]}}}"#,
            "list indices must be integers or slices, not str",
        ),
        (
            r#"{"header": {"resultCode": "00"}, "body": {"items": {"item": ["s"]}}}"#,
            "string indices must be integers, not 'str'",
        ),
        (
            r#"{"header": {"resultCode": "00"}, "body": {"items": {"item": [null]}}}"#,
            "'NoneType' object is not subscriptable",
        ),
        (
            r#"{"header": {"resultCode": "00"}, "body": {"items": {"item": [{"obsrvnDt": 5}]}}}"#,
            "'int' object has no attribute 'replace'",
        ),
    ] {
        assert_eq!(ok(body), Err(want.to_owned()), "{body}");
    }
    let got = ok(r#"{"header": {"resultCode": "00"}, "body": {"items": {"item": [{"obsrvnDt": "2026-12-04 12:30:00", "bscTdlvHgt": 1.5, "tdlvHgt": 2}, {"obsrvnDt": "2026-12-04 12:40"}]}}}"#).unwrap();
    assert_eq!(
        nums(got).unwrap(),
        vec![
            ("202612041230".into(), Some(Num::F(1.5)), Some(Num::I(2))),
            ("202612041240".into(), None, None),
        ]
    );
    assert_eq!(
        ok(r#"{"header": {"resultCode": "00"}, "body": null}"#),
        Ok(vec![])
    );
    // 숫자 아닌 높이는 Rust 판이 셈하지 않는다(알고 두는 차이)
    let odd = ok(r#"{"header": {"resultCode": "00"}, "body": {"items": {"item": [{"obsrvnDt": "x", "tdlvHgt": "12"}]}}}"#).unwrap();
    assert!(nums(odd).is_err());
}

fn d(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

#[test]
fn spring_like_python() {
    let vals = [
        300, 310, 320, 330, 340, 350, 345, 335, 320, 310, 300, 305, 315, 325, 335, 345, 355, 350,
        340, 330, 320, 310, 300, 300, 300, 300, 300, 300, 300, 300,
    ];
    let days: Vec<(NaiveDate, Num)> = vals
        .iter()
        .enumerate()
        .map(|(i, v)| {
            (
                d("2026-12-01") + chrono::TimeDelta::days(i as i64),
                Num::I(*v),
            )
        })
        .collect();
    let span = |now: bool, a: &str, b: &str| {
        cpyjson::obj([
            ("now", Val::Bool(now)),
            ("from", cpyjson::s(a)),
            ("to", cpyjson::s(b)),
        ])
    };
    for (today, want) in [
        ("2026-12-01", span(false, "2026-12-04", "2026-12-08")),
        ("2026-12-06", span(true, "2026-12-04", "2026-12-08")),
        ("2026-12-10", span(false, "2026-12-15", "2026-12-19")),
        ("2026-12-20", Val::Null),
        ("2026-12-30", Val::Null),
    ] {
        assert_eq!(spring(&days, d(today)), want, "{today}");
    }
}

#[test]
fn build_like_python() {
    let now =
        NaiveDateTime::parse_from_str("2026-12-04 12:34:56.789", "%Y-%m-%d %H:%M:%S%.f").unwrap();
    let mut rows: Vec<super::Pt> = (0..4)
        .map(|i| {
            let m = i * 10;
            (
                format!("2026120412{m:02}"),
                Some(Num::I(150 + m)),
                Some(Num::F(151.5 + m as f64)),
            )
        })
        .collect();
    rows.push(("202612041240".into(), None, Some(Num::F(190.25))));
    rows.push(("202612041250".into(), None, Some(Num::I(185))));
    let mut pred: Vec<(String, Option<Num>)> = [
        (4, 6, 100.0),
        (4, 9, 170.0),
        (4, 12, 160.0),
        (4, 15, 120.0),
        (4, 18, 165.0),
        (4, 21, 170.0),
        (4, 23, 150.0),
        (5, 3, 229.5),
        (5, 6, 229.5),
        (5, 9, 100.0),
        (9, 6, 300.0),
        (9, 9, 200.0),
        (12, 1, 400.0),
        (12, 3, 100.0),
    ]
    .iter()
    .map(|(dd, h, p): &(i32, i32, f64)| {
        let n = if p.fract() == 0.0 {
            Num::I(*p as i64)
        } else {
            Num::F(*p)
        };
        (format!("202612{dd:02}{h:02}00"), Some(n))
    })
    .collect();
    pred.push(("202612041300".into(), None));
    let got = build(&STATIONS[0], &rows, &pred, now).unwrap().unwrap();
    // json.dumps(tide.build(...)) 그대로
    let want = r#"{"code": "DT_0062", "name": "마산", "sigun": ["창원"], "x": 1340.364457783085, "y": 939.4093567273896, "t": "202612041230", "v": 180, "pred": 181.5, "diff": -1.5, "stage": 1, "cuts": [162, 182, 228, 280], "names": ["안전", "관심", "주의", "경계", "위험"], "col": [0, 1, 2, 3, 4], "scale": "고조정보", "next": {"t": "202612041240", "h": 190.25, "stage": 2}, "top": {"t": "202612090600", "h": 300, "stage": 4}, "facil": [{"name": "진해 용원 의창수협", "h": 182}, {"name": "진해 용원 안골부두", "h": 252}, {"name": "마산합포구 한진수산 부근", "h": 280}, {"name": "진해 용원 남양포구", "h": 291}, {"name": "마산합포구 서항부두", "h": 304}], "wet": ["진해 용원 의창수협", "진해 용원 안골부두", "마산합포구 한진수산 부근", "진해 용원 남양포구"], "series": [["202612040900", null, 170], ["202612041200", 150, 151.5], ["202612041230", 180, 181.5], ["202612041300", null, null], ["202612041500", null, 120], ["202612041800", null, 165], ["202612042100", null, 170], ["202612042300", null, 150], ["202612050300", null, 229.5], ["202612050600", null, 229.5]], "stale": false}"#;
    assert_eq!(got, cpyjson::loads(want).unwrap());
    let got = build(
        &STATIONS[4],
        &[("202612041000".into(), Some(Num::I(120)), None)],
        &[],
        now,
    )
    .unwrap()
    .unwrap();
    let want = r#"{"code": "DT_0056", "name": "부산항신항", "sigun": ["창원"], "x": 1378.4863089595824, "y": 914.5404498038273, "t": "202612041000", "v": 120, "pred": null, "diff": null, "stage": null, "cuts": [], "names": ["안전", "관심", "주의", "경계", "위험"], "col": [0, 1, 2, 3, 4], "scale": null, "next": null, "top": null, "facil": [], "wet": [], "series": [], "stale": true}"#;
    assert_eq!(got, cpyjson::loads(want).unwrap());
    assert_eq!(build(&STATIONS[4], &[], &[], now), Ok(None));
    assert_eq!(
        build(
            &STATIONS[4],
            &[("2026-12".into(), Some(Num::I(1)), None)],
            &[],
            now
        ),
        Err("time data '2026-12' does not match format '%Y%m%d%H%M'".into())
    );
}

/// 받기가 멈추면 — 90분 뒤 '오래된 값', 지난 만조는 '다음 만조' 가 아니다. 제때 받는 동안은 그대로
#[test]
fn 내줄_때_다시_오래됨을_정한다() {
    let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M").unwrap();
    let r = cpyjson::loads(
        r#"{"name": "마산", "t": "202612041230", "v": 120, "next": {"t": "202612041240", "h": 190}, "top": {"t": "202612090600", "h": 300}, "wet": ["가"], "stale": false}"#,
    )
    .unwrap();
    assert_eq!(aged(&r, t("202612041300")), r, "만조가 막 지난 때");
    let a = aged(&r, t("202612041401"));
    assert_eq!(a.get("stale"), Some(&Val::Bool(true)));
    assert_eq!((a.get("v"), a.get("next")), (r.get("v"), Some(&Val::Null)));
    assert_eq!(
        (a.get("top"), a.get("wet")),
        (r.get("top"), r.get("wet")),
        "예측은 아직 앞날이다"
    );
    let a = aged(&r, t("202612100000"));
    assert_eq!(
        (a.get("top"), a.get("wet")),
        (Some(&Val::Null), Some(&Val::List(Vec::new())))
    );
}

// ── 스위치 시험(경로 · 바깥 요청 · state) ─────────────────────────────

type Seen = Arc<Mutex<Vec<String>>>;

/// 가짜 서버 — 받은 요청(방법 경로?쿼리)을 적고 `answer` 로 답한다.
async fn fake(answer: fn(&str) -> (u16, String)) -> (String, Seen) {
    let seen: Seen = Arc::default();
    let log = seen.clone();
    let app = Router::new().fallback(any(move |req: Request| {
        let log = log.clone();
        async move {
            let line = format!("{} {}", req.method(), req.uri());
            log.lock().unwrap().push(line.clone());
            let (st, body) = answer(&line);
            (
                axum::http::StatusCode::from_u16(st).unwrap(),
                [("content-type", "application/json")],
                body,
            )
        }
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (format!("http://{addr}"), seen)
}

fn python(_: &str) -> (u16, String) {
    (299, r#"{"python": true}"#.into())
}

/// 가짜 조위 API — reqDate 하루의 실측 · 예측(분 간격은 min)
fn portal(line: &str) -> (u16, String) {
    let q = |k: &str| {
        line.split(['?', '&', ' '])
            .find_map(|p| p.strip_prefix(&format!("{k}=")))
            .unwrap_or("")
            .to_owned()
    };
    let (day, min): (String, u32) = (q("reqDate"), q("min").parse().unwrap_or(10));
    let mut items = Vec::new();
    let mut m = 0;
    while m < 1440 {
        let (h, mm) = (m / 60, m % 60);
        let wave = 200.0 + 100.0 * ((m as f64) / 745.0 * std::f64::consts::TAU).sin();
        items.push(format!(
            r#"{{"obsrvnDt": "{}-{}-{} {h:02}:{mm:02}:00", "bscTdlvHgt": {}, "tdlvHgt": {:.1}}}"#,
            &day[..4],
            &day[4..6],
            &day[6..8],
            if min == 10 {
                format!("{:.1}", wave + 3.0)
            } else {
                "null".into()
            },
            wave
        ));
        m += min;
    }
    (
        200,
        format!(
            r#"{{"header": {{"resultCode": "00", "resultMsg": "NORMAL SERVICE."}}, "body": {{"items": {{"item": [{}]}}}}}}"#,
            items.join(", ")
        ),
    )
}

fn state(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gn-tide-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let con = Connection::open(dir.join("gnweather.db")).unwrap();
    // 관리자 하나(쿠키 값 'admintok') — 옮긴 읽기 경로는 유효한 접속일 때만 Rust 가 답한다
    con.execute_batch(
        "CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE app_user (id INTEGER PRIMARY KEY, login TEXT UNIQUE NOT NULL, name TEXT NOT NULL DEFAULT '',
           role TEXT NOT NULL, sigun TEXT, pw TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1, created TEXT,
           last_login TEXT, pending INTEGER NOT NULL DEFAULT 0, must_change INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE app_session (token_hash TEXT PRIMARY KEY, user_id INTEGER NOT NULL, created TEXT, expires TEXT, ip TEXT);",
    )
    .unwrap();
    con.execute(
        "INSERT INTO app_user (id, login, name, role, pw, created) VALUES (1, 'boss', '관리', 'admin', 'x', '2026-01-01 00:00:00')",
        [],
    )
    .unwrap();
    con.execute(
        "INSERT INTO app_session VALUES (?1, 1, '2026-01-01 00:00:00', '2999-01-01 00:00:00', '')",
        [crate::account::token_hash("admintok")],
    )
    .unwrap();
    dir
}

fn files(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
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

async fn send(addr: SocketAddr, m: reqwest::Method, path: &str) -> (u16, bool, String) {
    let r = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .request(m, format!("http://{addr}{path}"))
        .header("host", "gisang.test:8002")
        .header("cookie", "gn_sess=admintok")
        .send()
        .await
        .unwrap();
    let by = r.headers().contains_key("x-gn-by");
    (r.status().as_u16(), by, r.text().await.unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn switch_off_forwards_and_never_calls_out() {
    let (portal_url, called) = fake(portal).await;
    let (up, seen) = fake(python).await;
    for write in [false, true] {
        let dir = state(if write { "off-w" } else { "off" });
        let db = Db::new(dir.clone());
        // 조위 스위치만 꺼짐 — 주소 · 키가 있어도 아무것도 하지 않는다
        let tide = Tide::new(
            env(&[
                ("GN_TIDE", "0"),
                ("GN_TIDE_URL", &format!("{portal_url}/t")),
                ("GN_TIDE_KEY", "fakekey"),
            ]),
            true,
        )
        .unwrap();
        assert!(tide.is_none());
        let w = Writes::new(write.then_some("1"), Some(&db)).unwrap();
        let before = files(&dir);
        let app = AppState {
            up: proxy::Upstream::new(&up).unwrap(),
            db: Some(db.clone()),
            out: None,
            tide,
        };
        let addr = serve(router(app, w)).await;
        seen.lock().unwrap().clear();
        for (m, path) in [
            (reqwest::Method::GET, "/api/tide"),
            (reqwest::Method::GET, "/api/tide?x=1"),
            (reqwest::Method::POST, "/api/refresh/tide"),
            (reqwest::Method::GET, "/api/tide"),
        ] {
            let (st, by, _) = send(addr, m.clone(), path).await;
            assert_eq!((st, by), (299, false), "{m} {path}");
        }
        assert_eq!(
            *seen.lock().unwrap(),
            [
                "GET /api/tide",
                "GET /api/tide?x=1",
                "POST /api/refresh/tide",
                "GET /api/tide"
            ]
        );
        assert_eq!(files(&dir), before, "state 그대로");
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert!(called.lock().unwrap().is_empty(), "바깥 요청 0");
}

#[tokio::test(flavor = "multi_thread")]
async fn switch_on_collects_from_the_fake_portal_only() {
    let (portal_url, called) = fake(portal).await;
    let (up, seen) = fake(python).await;
    let dir = state("on");
    let db = Db::new(dir.clone());
    let tide = Tide::new(
        env(&[
            ("GN_TIDE", "1"),
            ("GN_TIDE_URL", &format!("{portal_url}/1192136/t")),
            ("GN_TIDE_KEY", "fake+key"),
            ("GN_TIDE_EVERY", "0"),
        ]),
        true,
    )
    .unwrap();
    assert!(tide.is_some());
    let w = Writes::new(Some("1"), Some(&db)).unwrap();
    let before = files(&dir);
    let app = AppState {
        up: proxy::Upstream::new(&up).unwrap(),
        db: Some(db.clone()),
        out: None,
        tide,
    };
    let addr = serve(router(app, w)).await;
    // 모으기 전 — 파이썬 판 처음 _LIVE
    let (st, by, body) = send(addr, reqwest::Method::GET, "/api/tide").await;
    assert_eq!((st, by), (200, true));
    assert_eq!(
        cpyjson::loads(&body).unwrap(),
        cpyjson::loads(
            r#"{"on": true, "demo": false, "at": null, "err": null, "rows": [], "spring": null}"#
        )
        .unwrap()
    );
    // 쿼리가 붙은 수동 조회(force)는 FastAPI 가 읽는다 — 파이썬 판으로
    let (st, by, _) = send(addr, reqwest::Method::POST, "/api/refresh/tide?force=1").await;
    assert_eq!((st, by), (299, false));
    let (st, by, body) = send(addr, reqwest::Method::POST, "/api/refresh/tide").await;
    assert_eq!((st, by), (200, true), "{body}");
    assert_eq!(
        cpyjson::loads(&body).unwrap(),
        cpyjson::loads(r#"{"ok": true, "kind": "tide", "result": {"rows": 6, "err": null}}"#)
            .unwrap()
    );
    let calls = called.lock().unwrap().clone();
    // 앞날 예측 6곳 × 10일 + 대조기 30일 + 오늘 6곳
    assert_eq!(calls.len(), 60 + 30 + 6);
    assert!(
        calls
            .iter()
            .all(|c| c.starts_with("GET /1192136/t?serviceKey=fake%2Bkey&type=json&obsCode=DT_00"))
    );
    assert!(
        calls[60].contains("obsCode=DT_0014")
            && calls[60].contains("&min=60&numOfRows=24&pageNo=1")
    );
    let (_, _, body) = send(addr, reqwest::Method::GET, "/api/tide").await;
    let st = cpyjson::loads(&body).unwrap();
    let Some(Val::List(rows)) = st.get("rows") else {
        panic!("{body}")
    };
    assert_eq!(rows.len(), 6);
    assert!(st.get("at").is_some_and(Val::truthy));
    // 두 번째는 예측을 다시 받지 않는다(하루 한 번)
    let _ = send(addr, reqwest::Method::POST, "/api/refresh/tide").await;
    assert_eq!(called.lock().unwrap().len(), 96 + 6);
    assert_eq!(
        *seen.lock().unwrap(),
        ["POST /api/refresh/tide?force=1"],
        "파이썬 판에는 force 붙은 조회 하나만"
    );
    assert!(!body.contains("fake+key") && !body.contains("fake%2Bkey"));
    assert_eq!(files(&dir), before, "state 그대로(조위는 메모리만)");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn strptime_like_python() {
    // datetime.strptime(t, "%Y%m%d%H%M") — 파이썬 3.13 으로 잰 값(느슨한 꼴 · 오류 글)
    let dt = |s: &str| Ok(NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap());
    let no = |t: &str| {
        Err(format!(
            "time data '{t}' does not match format '%Y%m%d%H%M'"
        ))
    };
    let cases: Vec<(&str, Result<NaiveDateTime, String>)> = vec![
        ("20261204", dt("2026-01-02 00:04")),
        ("202612041230", dt("2026-12-04 12:30")),
        ("2026120412", dt("2026-12-04 01:02")),
        ("20261204123", dt("2026-12-04 12:03")),
        ("202612041", dt("2026-01-20 04:01")),
        ("202602301200", Err("day is out of range for month".into())),
        ("000001011200", Err("year 0 is out of range".into())),
        ("202613011230", Err("unconverted data remains: 0".into())),
        ("202612041260", Err("unconverted data remains: 0".into())),
        ("2026123112599", Err("unconverted data remains: 9".into())),
        ("2026-12", no("2026-12")),
        ("2026121", no("2026121")),
        ("2026 12", no("2026 12")),
        ("2026010 1200", no("2026010 1200")),
        ("２０２６１２０４１２３０", no("２０２６１２０４１２３０")),
        ("", no("")),
    ];
    for (t, want) in cases {
        assert_eq!(super::strptime(t), want, "{t:?}");
    }
}
