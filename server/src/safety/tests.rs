//! 산사태 · 저수지 시험 — 정답은 파이썬 판 app/safety.py 로 잰 값(`live/truth.py`).

use chrono::NaiveDateTime;

use super::{FCST_KEEP_H, parse_fcst, parse_pred, parse_res, py_int, slide_now, still};
use crate::{
    cpyjson::{self, Val},
    live::tests::{cases, s},
};

fn run(name: &str, f: fn(&[Val], NaiveDateTime) -> Result<Vec<Val>, String>) {
    let (i, want) = cases(name).remove(0);
    let now =
        NaiveDateTime::parse_from_str(s(i.get("now").unwrap()), "%Y-%m-%dT%H:%M:%S%.f").unwrap();
    let Some(Val::List(rows)) = i.get("rows") else {
        panic!()
    };
    assert_eq!(Val::List(f(rows, now).unwrap()), want, "{name}");
}

#[test]
fn parse_like_python() {
    run("fcst", parse_fcst);
    run("pred", parse_pred);
    run("res", parse_res);
}

/// 받을 때 '발령 중'이던 것도 사흘이 지나면 아니다 — 새로 받지 않아도
#[test]
fn 발령_중은_내줄_때_다시_센다() {
    let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
    let rows = cpyjson::loads(
        r#"[{"sigun": "산청", "at": "2026-07-01 10:00", "on": true}, {"sigun": "하동", "at": "2026-07-03 10:00", "on": true}, {"sigun": "진주", "at": "2026-07-03 10:00", "on": false}]"#,
    )
    .unwrap();
    let Val::List(rows) = rows else { panic!() };
    let on = |now: &str| -> Vec<bool> {
        let Val::List(l) = still(&rows, FCST_KEEP_H, t(now)) else {
            panic!()
        };
        l.iter().map(|r| r.get("on").unwrap().truthy()).collect()
    };
    assert_eq!(
        on("2026-07-04 10:00"),
        [true, true, false],
        "사흘까지는 그대로"
    );
    assert_eq!(on("2026-07-04 10:01"), [false, true, false]);
}

#[test]
fn total_count_like_python_int() {
    let v = |t: &str| cpyjson::loads(t).unwrap();
    for (t, want) in [
        ("1500", Ok(1500)),
        ("\" 12 \"", Ok(12)),
        ("\"1_000\"", Ok(1000)),
        ("2.9", Ok(2)),
        ("true", Ok(1)),
        (
            "\"1.5\"",
            Err("invalid literal for int() with base 10: '1.5'"),
        ),
        (
            "[1]",
            Err(
                "int() argument must be a string, a bytes-like object or a real number, not 'list'",
            ),
        ),
    ] {
        assert_eq!(py_int(Some(&v(t))), want.map_err(str::to_owned), "{t}");
    }
    assert_eq!(py_int(None), Ok(0));
}

/// 특보를 오래 확인하지 못했으면 '특보가 없다' 로 멈추지 않고 한 시간마다 받는다 — 제때 받는 날은 앞과 같다
#[test]
fn 특보를_못_받으면_산사태는_한_시간마다() {
    let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
    let (ok, old) = (t("2026-12-26 17:30"), t("2026-12-27 20:05"));
    let why = |groups: &str, now| {
        let p = format!(r#"{{"groups": [{groups}]}}"#);
        let con = crate::alertage::tests::db(Some("2026-12-26 17:18"), Some(&p));
        slide_now(&con, now).unwrap()
    };
    let sea = r#"{"name": "풍랑경보", "sea": true}"#;
    assert_eq!(why(sea, ok), None, "특보 없음 — 받지 않는다");
    assert_eq!(
        why(sea, old),
        Some((
            "특보를 12.26. 17:18 뒤로 받지 못함 · 받을 때인지 몰라 한 시간마다".into(),
            60
        ))
    );
    let rain = r#"{"name": "호우주의보", "sea": false}"#;
    assert_eq!(why(rain, ok), Some(("호우주의보 중".into(), 0)));
    assert_eq!(
        why(rain, old),
        Some((
            "호우주의보 중(특보를 12.26. 17:18 뒤로 받지 못함)".into(),
            0
        ))
    );
}

#[test]
fn flood_elsewhere_shows_key_and_file_time() {
    let dir = std::env::temp_dir().join(format!("gn-safety-flood-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("cache")).unwrap();
    let con = rusqlite::Connection::open(dir.join("gnweather.db")).unwrap();
    con.execute_batch("CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL); CREATE TABLE snapshot (kind TEXT, base_time TEXT, fetched_at TEXT, payload TEXT);")
        .unwrap();
    let mk = |flood: &str| {
        crate::safety::Safety::new(
            &crate::live::tests::env(&[
                ("GN_SAFETY", "1"),
                ("GN_SAFETY_URL", "http://127.0.0.1:9/V2/api/"),
                ("GN_SAFETY_CUTOVER", "1"),
                ("GN_SAFETY_RES_KEY", "k"),
                ("GN_SAFETY_FLOOD", flood),
            ]),
            Some(crate::db::Db::new(dir.clone())),
            true,
        )
        .unwrap()
        .unwrap()
    };
    let st = |s: &crate::safety::Safety| s.status(&con).unwrap();
    // 꺼짐 — 키 없음, 파일이 없으면 at.flood 도 없다
    assert_eq!(
        st(&mk("")).get("keys").unwrap().get("flood"),
        Some(&Val::Bool(false))
    );
    assert_eq!(st(&mk("1")).get("at"), Some(&Val::Obj(vec![])));
    std::fs::write(dir.join("cache").join("safety_flood.json"), "[]").unwrap();
    let on = st(&mk("1"));
    assert_eq!(on.get("keys").unwrap().get("flood"), Some(&Val::Bool(true)));
    assert_eq!(on.get("flood"), Some(&Val::Bool(true)));
    let Some(Val::Str(at)) = on.get("at").unwrap().get("flood") else {
        panic!("{on:?}")
    };
    let day = chrono::Local::now().format("%Y-%m-%dT").to_string();
    assert!(
        at.starts_with(&day) && (at.len() == 19 || at.len() == 26),
        "{at}"
    );
    assert_eq!(st(&mk("0")).get("at"), Some(&Val::Obj(vec![])));
    let _ = std::fs::remove_dir_all(&dir);
}
