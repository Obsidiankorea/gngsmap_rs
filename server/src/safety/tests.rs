//! 산사태 · 저수지 시험 — 정답은 파이썬 판 app/safety.py 로 잰 값(`live/truth.py`).

use chrono::NaiveDateTime;

use super::{parse_fcst, parse_pred, parse_res, py_int};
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
            false,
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
