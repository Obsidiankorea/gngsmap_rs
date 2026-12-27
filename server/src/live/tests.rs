//! 하천 · ITS · 산사태 공통 시험 — 정답은 파이썬 판 함수로 잰 값(`truth.py` → `truth.jsonl`).
//! 스위치: 셋 다 꺼져 있으면 경로 · 쓰기 문 · 시험 문이 **같은 차례로 가짜 파이썬 판에** 가고 바깥 요청 0 · state 그대로.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use axum::{Router, extract::Request, routing::any};
use chrono::{NaiveDate, NaiveDateTime};
use rusqlite::Connection;

use super::{
    conf, floordiv, hide, hoou, key, setting_dict, setting_val, slide_after, slide_why,
    strptime_dash,
};
use crate::{
    AppState,
    cpyjson::{self, Val},
    db::Db,
    proxy, router,
    write::Writes,
};

/// 파이썬 판이 잰 (입력, 결과) — 결과가 `{"raise": …}` 면 예외
pub(crate) fn cases(name: &str) -> Vec<(Val, Val)> {
    include_str!("truth.jsonl")
        .lines()
        .filter_map(|l| {
            let v = cpyjson::loads(l).unwrap();
            (v.get("case") == Some(&Val::Str(name.into())))
                .then(|| (v.get("in").unwrap().clone(), v.get("out").unwrap().clone()))
        })
        .collect()
}

/// truth.py 의 NOW
pub(crate) fn now() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 6)
        .unwrap()
        .and_hms_micro_opt(10, 0, 30, 123_456)
        .unwrap()
}

pub(crate) fn raised(v: &Val) -> bool {
    v.get("raise").is_some()
}

pub(crate) fn s(v: &Val) -> &str {
    match v {
        Val::Str(s) => s,
        _ => panic!("글 아님: {v:?}"),
    }
}

pub(crate) fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
    let m: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |k| m.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone())
}

#[test]
fn hide_like_keymask() {
    let cs = cases("hide");
    assert!(cs.len() >= 9);
    for (i, o) in cs {
        let Val::List(a) = &i else { panic!() };
        assert_eq!(hide(s(&a[0]), s(&a[1])), s(&o), "{i:?}");
    }
}

#[test]
fn strptime_like_python() {
    let cs = cases("strptime_dash");
    assert!(cs.len() >= 16);
    for (i, o) in cs {
        let want = (!raised(&o))
            .then(|| NaiveDateTime::parse_from_str(s(&o), "%Y-%m-%dT%H:%M:%S").unwrap());
        assert_eq!(strptime_dash(s(&i)), want, "{i:?}");
    }
}

#[test]
fn floordiv_like_python() {
    for (i, o) in cases("floordiv") {
        let (Val::Float(x), Val::Float(want)) = (&i, &o) else {
            panic!("{i:?}")
        };
        let got = floordiv(*x, 24.0);
        assert_eq!(got.to_bits(), want.to_bits(), "{x}");
    }
}

const RIVER_OK: [(&str, &str); 3] = [
    ("GN_RIVER", "1"),
    ("GN_RIVER_URL", "http://127.0.0.1:9"),
    ("GN_RIVER_KEY", "fakekey"),
];

#[test]
fn switches_are_exact_and_refuse_what_could_be_live() {
    let live = crate::river::LIVE_URL;
    for v in ["", "0", "true", " 1", "1 "] {
        let g = env(&[
            ("GN_RIVER", v),
            ("GN_RIVER_URL", live),
            ("GN_RIVER_LIVE", "1"),
        ]);
        assert!(conf(&g, "RIVER", live, true).unwrap().is_none(), "{v:?}");
    }
    assert!(
        conf(&env(&RIVER_OK), "RIVER", live, true)
            .unwrap()
            .is_some()
    );
    let with = |k: &'static str, v: &'static str| {
        let mut p: Vec<(&str, &str)> = RIVER_OK.iter().filter(|(x, _)| *x != k).copied().collect();
        p.push((k, v));
        env(&p)
    };
    for (k, v, why) in [
        ("GN_RIVER_URL", "", "주소 없음"),
        ("GN_RIVER_URL", live, "진짜 주소인데 live 아님"),
        ("GN_RIVER_URL", "http://api.hrfco.go.kr", "바깥 이름"),
        (
            "GN_RIVER_URL",
            "http://127.0.0.1.nip.io:9",
            "loopback 처럼 보이는 이름",
        ),
        ("GN_RIVER_URL", "http://10.0.0.1:9", "사설 주소"),
        ("GN_RIVER_URL", "http://127.0.0.1:9/x?serviceKey=a", "쿼리"),
        ("GN_RIVER_URL", "http://u@127.0.0.1:9", "사용자"),
        ("GN_RIVER_URL", "ftp://127.0.0.1/x", "http 아님"),
        ("GN_RIVER_EVERY", "x", "주기 글"),
    ] {
        assert!(conf(&with(k, v), "RIVER", live, true).is_err(), "{why}");
    }
    // 진짜 주소는 LIVE=1 과 글자 그대로일 때만
    let g = env(&[
        ("GN_RIVER", "1"),
        ("GN_RIVER_URL", live),
        ("GN_RIVER_LIVE", "1"),
    ]);
    assert!(conf(&g, "RIVER", live, true).unwrap().unwrap().live);
    let g = env(&[
        ("GN_RIVER", "1"),
        ("GN_RIVER_URL", "https://api.hrfco.go.kr/"),
        ("GN_RIVER_LIVE", "1"),
    ]);
    assert!(
        conf(&g, "RIVER", live, true).is_err(),
        "글자가 다르면 진짜 주소 아님"
    );
    assert!(
        conf(&env(&RIVER_OK), "RIVER", live, false).is_err(),
        "state 없음"
    );
    // 키
    assert!(key(&env(&[("K", "a b")]), "K").is_err());
    assert!(key(&env(&[("K", "a\u{7}")]), "K").is_err());
    assert_eq!(key(&env(&[("K", "")]), "K").unwrap(), None);
}

#[test]
fn services_refuse_without_their_gates() {
    let db = || Some(Db::new(std::env::temp_dir()));
    // 하천 — 키가 주소 길에 들어간다 · 갈아타기는 쓰기 스위치와 같이
    let r = |p: &[(&str, &str)], w| crate::river::River::new(&env(p), db(), w);
    assert!(r(&RIVER_OK, false).unwrap().is_some());
    let mut p = RIVER_OK.to_vec();
    p[2] = ("GN_RIVER_KEY", "a/b");
    assert!(r(&p, false).is_err(), "주소 길에 못 넣는 키");
    let mut p = RIVER_OK.to_vec();
    p.push(("GN_RIVER_CUTOVER", "1"));
    assert!(r(&p, false).is_err(), "갈아타기인데 GN_WRITE 없음");
    assert!(r(&p, true).unwrap().unwrap().cutover);
    // ITS · 산사태 — 갈아타기 전용(CUTOVER + GN_WRITE + 키)
    let its = [
        ("GN_ITS", "1"),
        ("GN_ITS_URL", "http://127.0.0.1:9/disasterInfo"),
        ("GN_ITS_KEY", "k"),
        ("GN_ITS_CUTOVER", "1"),
    ];
    let i = |p: &[(&str, &str)], w| crate::its::Its::new(&env(p), db(), w);
    assert!(i(&its, true).unwrap().is_some());
    assert!(i(&its, false).is_err(), "GN_WRITE 없음");
    assert!(i(&its[..3], true).is_err(), "CUTOVER 없음");
    assert!(i(&[its[0], its[1], its[3]], true).is_err(), "키 없음");
    let sd = [
        ("GN_SAFETY", "1"),
        ("GN_SAFETY_URL", "http://127.0.0.1:9/V2/api/"),
        ("GN_SAFETY_CUTOVER", "1"),
        ("GN_SAFETY_RES_KEY", "k"),
    ];
    let f = |p: &[(&str, &str)], w| crate::safety::Safety::new(&env(p), db(), w);
    assert!(f(&sd, true).unwrap().is_some());
    assert!(f(&sd, false).is_err(), "GN_WRITE 없음");
    assert!(f(&sd[..3], true).is_err(), "키 하나도 없음");
    assert!(f(&[sd[0], sd[1], sd[3]], true).is_err(), "CUTOVER 없음");
    // 스위치가 꺼져 있으면 나머지는 읽지도 않는다
    assert!(
        i(&[("GN_ITS_URL", crate::its::LIVE_URL)], false)
            .unwrap()
            .is_none()
    );
    assert!(
        f(&[("GN_SAFETY_URL", crate::safety::LIVE_URL)], false)
            .unwrap()
            .is_none()
    );
}

fn db_with(rows: &[(&str, &str)], snap: Option<&str>) -> Connection {
    let con = Connection::open_in_memory().unwrap();
    con.execute_batch(
        "CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE snapshot (kind TEXT, base_time TEXT, fetched_at TEXT, payload TEXT);",
    )
    .unwrap();
    for (k, v) in rows {
        con.execute("INSERT INTO setting VALUES (?1, ?2)", [k, v])
            .unwrap();
    }
    if let Some(p) = snap {
        con.execute("INSERT INTO snapshot VALUES ('alerts', '2', 'f', ?1)", [p])
            .unwrap();
        con.execute(
            "INSERT INTO snapshot VALUES ('alerts', '1', 'f', '{\"groups\": [{\"name\": \"호우경보\"}]}')",
            [],
        )
        .unwrap();
    }
    con
}

#[test]
fn settings_and_alerts_like_python() {
    // get_setting: 없음 · JSON 아님 → 기본값, dict 는 그대로, 참인 dict 아님은 `.get` 에서 AttributeError
    let con = db_with(
        &[
            ("a", "not json"),
            ("b", "[1]"),
            ("c", "[]"),
            ("d", "{\"n\": 3}"),
        ],
        None,
    );
    assert_eq!(setting_val(&con, "a").unwrap(), None);
    assert_eq!(setting_val(&con, "zz").unwrap(), None);
    assert_eq!(setting_dict(&con, "c").unwrap(), Val::Obj(vec![]));
    assert!(setting_dict(&con, "b").is_err());
    assert_eq!(
        setting_dict(&con, "d").unwrap().get("n"),
        Some(&Val::Int("3".into()))
    );
    // 특보 — 가장 새 스냅숏만(base_time), 앞에서 참이면 뒤의 깨진 묶음은 보지 않는다(any)
    let g = |p: &str| db_with(&[], Some(p));
    assert!(!hoou(&db_with(&[], None)).unwrap());
    assert!(hoou(&g(r#"{"groups": [{"name": "호우주의보"}, 5]}"#)).unwrap());
    assert!(hoou(&g(r#"{"groups": [5, {"name": "호우주의보"}]}"#)).is_err());
    assert!(hoou(&g(r#"{"groups": [{"name": 1}]}"#)).is_err());
    assert!(hoou(&g(r#"{"groups": [{"x": 1}]}"#)).is_err());
    assert!(hoou(&g(r#"{"pending": []}"#)).is_err());
    assert!(
        hoou(&g(r#"{"groups": "abc"}"#)).is_err(),
        "글자를 돌면 g[\"name\"] TypeError"
    );
    // slide_why — 바다 빼고 호우 · 태풍, 가나다 차례 · 겹침 없음. 바다면 이름을 보지 않는다
    let why = |snap: &str, mode: Option<&str>| {
        let rows: Vec<(&str, &str)> = mode.map(|m| ("sd_slide", m)).into_iter().collect();
        slide_why(&db_with(&rows, Some(snap))).map_err(|_| ())
    };
    let snap = r#"{"groups": [{"name": "태풍주의보"}, {"name": "호우경보", "sea": false}, {"sea": true}, {"name": "호우경보"}, {"name": "강풍"}]}"#;
    assert_eq!(why(snap, None), Ok(Some("태풍주의보 · 호우경보 중".into())));
    assert_eq!(
        why(r#"{"groups": [{"name": "태풍", "sea": 1}]}"#, None),
        Ok(None)
    );
    assert_eq!(why(r#"{"groups": [7]}"#, None), Err(()));
    assert_eq!(
        why(r#"{"groups": [7]}"#, Some(r#"{"mode": "on"}"#)),
        Ok(Some("늘 받기(수동)".into()))
    );
    assert_eq!(
        why(r#"{"groups": []}"#, Some(r#"{"mode": "ON"}"#)),
        Ok(None)
    );
    assert_eq!(why(r#"{"groups": []}"#, Some("[1]")), Err(()));
}

/// 특보가 풀린 뒤 48시간은 산사태를 더 받는다 — 바다 · 예비특보만 있던 때는 아니다
#[test]
fn 특보가_풀려도_이틀은_받는다() {
    let con = db_with(&[], None);
    let put = |t: &str, p: &str| {
        con.execute(
            "INSERT INTO snapshot VALUES ('alerts', ?1, 'f', ?2)",
            [t, p],
        )
        .unwrap();
    };
    let at = |t: &str| {
        let t = NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M").unwrap();
        slide_after(&con, t).unwrap()
    };
    put(
        "2026-07-01 09:00",
        r#"{"groups": [{"name": "호우경보"}, {"name": "호우주의보"}], "pending": []}"#,
    );
    put(
        "2026-07-02 10:00",
        r#"{"groups": [{"name": "호우주의보"}], "pending": []}"#,
    );
    put(
        "2026-07-02 10:01",
        r#"{"groups": [{"name": "태풍주의보", "sea": true}], "pending": [{"name": "호우 예비"}]}"#,
    );
    put("2026-07-02 10:02", "호우 — 못 읽는 글");
    put("2026-07-02 10:03", r#"{"groups": [], "pending": []}"#);
    let why = Some("호우주의보 해제 뒤 48시간(한 시간마다)".to_owned());
    assert_eq!(slide_why(&con).unwrap(), None, "지금은 특보가 없다");
    assert_eq!(at("2026-07-02 10:03"), why);
    assert_eq!(at("2026-07-04 10:00"), why);
    assert_eq!(at("2026-07-04 10:01"), None, "48시간이 지났다");
}

// ── 스위치 꺼짐 — 경로 · 쓰기 문 · 시험 문 모두 파이썬 판으로, 바깥 요청 0 · state 그대로 ──

type Seen = Arc<Mutex<Vec<String>>>;

async fn fake() -> (String, Seen) {
    let seen: Seen = Arc::default();
    let log = seen.clone();
    let app = Router::new().fallback(any(move |req: Request| {
        let log = log.clone();
        async move {
            log.lock()
                .unwrap()
                .push(format!("{} {}", req.method(), req.uri()));
            (
                axum::http::StatusCode::from_u16(299).unwrap(),
                [("content-type", "application/json")],
                r#"{"python": true}"#,
            )
        }
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (format!("http://{addr}"), seen)
}

fn state(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gn-live-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let con = Connection::open(dir.join("gnweather.db")).unwrap();
    con.execute_batch(
        "CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE snapshot (kind TEXT, base_time TEXT, fetched_at TEXT, payload TEXT);
         CREATE TABLE app_user (id INTEGER PRIMARY KEY, login TEXT UNIQUE NOT NULL, name TEXT NOT NULL DEFAULT '',
           role TEXT NOT NULL, sigun TEXT, pw TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1, created TEXT,
           last_login TEXT, pending INTEGER NOT NULL DEFAULT 0, must_change INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE app_session (token_hash TEXT PRIMARY KEY, user_id INTEGER NOT NULL, created TEXT, expires TEXT, ip TEXT);
         INSERT INTO snapshot VALUES ('alerts', '1', 'f', '{\"groups\": [{\"name\": \"호우경보\"}], \"pending\": []}');
         INSERT INTO setting VALUES ('sd_slide', '{\"mode\": \"on\"}');",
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

fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<_> = walk(dir);
    v.sort();
    v
}

fn walk(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap()) {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push((
                p.display().to_string(),
                std::fs::read(&p).unwrap_or_default(),
            ));
        }
    }
    out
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

#[tokio::test(flavor = "multi_thread")]
async fn switches_off_forward_and_never_call_out() {
    let (out_url, called) = fake().await;
    let (up, seen) = fake().await;
    for write in [false, true] {
        let dir = state(if write { "off-w" } else { "off" });
        let db = Db::new(dir.clone());
        // 스위치만 꺼짐 — 주소 · 키 · 갈아타기가 있어도 아무것도 하지 않는다
        let g = env(&[
            ("GN_RIVER", "0"),
            ("GN_RIVER_URL", &out_url),
            ("GN_RIVER_KEY", "k"),
            ("GN_RIVER_CUTOVER", "1"),
            ("GN_ITS_URL", &out_url),
            ("GN_ITS_KEY", "k"),
            ("GN_ITS_CUTOVER", "1"),
            ("GN_SAFETY_URL", &out_url),
            ("GN_SAFETY_RES_KEY", "k"),
            ("GN_SAFETY_CUTOVER", "1"),
        ]);
        assert!(
            crate::river::River::new(&g, Some(db.clone()), write)
                .unwrap()
                .is_none()
        );
        assert!(
            crate::its::Its::new(&g, Some(db.clone()), write)
                .unwrap()
                .is_none()
        );
        assert!(
            crate::safety::Safety::new(&g, Some(db.clone()), write)
                .unwrap()
                .is_none()
        );
        assert!(crate::river::SWITCH.get().is_none() && crate::its::SWITCH.get().is_none());
        assert!(crate::safety::SWITCH.get().is_none());
        let w = Writes::new(write.then_some("1"), Some(&db)).unwrap();
        let before = files(&dir);
        let app = AppState {
            up: proxy::Upstream::new(&up).unwrap(),
            db: Some(db.clone()),
            out: None,
            tide: None,
        };
        let addr = serve(router(app, w)).await;
        seen.lock().unwrap().clear();
        let cli = reqwest::Client::builder().no_proxy().build().unwrap();
        let paths = [
            ("GET", "/api/river"),
            ("GET", "/api/safety"),
            ("PUT", "/api/settings/slide"),
            ("GET", "/api/river?x=1"),
        ];
        for (m, path) in paths {
            let r = cli
                .request(m.parse().unwrap(), format!("http://{addr}{path}"))
                .header("host", "gisang.test:8002")
                .header("cookie", "gn_sess=admintok")
                .header("content-type", "application/json")
                .body(r#"{"mode": "on"}"#)
                .send()
                .await
                .unwrap();
            assert_eq!(r.status().as_u16(), 299, "{m} {path}");
            assert!(!r.headers().contains_key("x-gn-by"), "{m} {path}");
        }
        let want: Vec<String> = paths.iter().map(|(m, p)| format!("{m} {p}")).collect();
        assert_eq!(*seen.lock().unwrap(), want);
        assert_eq!(files(&dir), before, "state 그대로");
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert!(called.lock().unwrap().is_empty(), "바깥 요청 0");
}
