//! 정답은 파이썬 판 gridview.put_setting 으로 잰 것(`truth.py` → `truth.jsonl`) — 저장 글 바이트 · 오류 글까지.

use chrono::NaiveDateTime;
use rusqlite::Connection;

use super::{CHOICES, OVERLAYS, SHOW_T, VIEW, apply, put, tuple_texts};
use crate::pyjson::{PyVal, dumps, get, loads, set};

const TRUTH: &str = include_str!("truth.jsonl");
/// truth.py 의 STORED
const STORED: &str = r#"{"layer": "obs15", "extra": [1, "x"], "acc_from": "hours"}"#;

fn now() -> NaiveDateTime {
    NaiveDateTime::parse_from_str("20261204143712", "%Y%m%d%H%M%S").unwrap()
}

#[test]
fn same_as_python_put_setting() {
    let mut n = 0;
    for line in TRUTH.lines() {
        let Some(PyVal::List(row)) = loads(line) else {
            panic!("{line}")
        };
        let (PyVal::Dict(body), PyVal::Str(kind), PyVal::Str(want)) = (&row[0], &row[1], &row[2])
        else {
            panic!("{line}")
        };
        let mut cur = VIEW.0.clone();
        let Some(PyVal::Dict(stored)) = loads(STORED) else {
            unreachable!()
        };
        for (k, v) in stored {
            set(&mut cur, &k, v);
        }
        match apply(&mut cur, body, now()) {
            Ok(()) => {
                assert_eq!(kind, "ok", "{line}");
                assert_eq!(&dumps(&PyVal::Dict(cur)).unwrap(), want, "{line}");
            }
            Err(Some((400, msg))) => {
                assert_eq!(kind, "err", "{line}");
                assert_eq!(&msg, want, "{line}");
            }
            Err(e) => panic!("넘기면 안 되는 것을 넘겼다 {e:?}: {line}"),
        }
        n += 1;
    }
    assert!(n >= 50, "{n}");
}

#[test]
fn forwards_what_python_reads_differently() {
    for body in [
        r#"{"vsrt_n": null}"#,
        r#"{"vsrt_n": "x"}"#,
        r#"{"vsrt_n": " 3"}"#,
        r#"{"flow_step": "２０"}"#,
        r#"{"layer": 1.5}"#,
        r#"{"layer": ["obs60"]}"#,
        r#"{"layer": "vsrt＋1"}"#,
        r#"{"layer": "vsrt٣"}"#,
        r#"{"acc_date": "２０２６１２０４"}"#,
        r#"{"aws_off": [{"id": "a", "name": 1.5}]}"#,
        r#"{"shows": [{"name": [1], "items": [{"t": "h1"}]}]}"#,
        r#"{"shows": [{"name": "a", "items": [{"t": "h1", "sec": null}]}]}"#,
        r#"{"shows": [{"name": "a", "items": [{"t": "h1", "h": "1.5"}]}]}"#,
    ] {
        let Some(PyVal::Dict(b)) = loads(body) else {
            panic!("{body}")
        };
        let mut cur = VIEW.0.clone();
        assert!(matches!(apply(&mut cur, &b, now()), Err(None)), "{body}");
    }
    // 먼저 걸린 오류가 있으면 파이썬 판도 거기서 멈춘다 — 그 답은 Rust 가 낸다
    let Some(PyVal::Dict(b)) = loads(r#"{"vsrt_n": 9, "flow_step": "２０"}"#) else {
        unreachable!()
    };
    let mut cur = VIEW.0.clone();
    assert_eq!(
        apply(&mut cur, &b, now()),
        Err(Some((400, "vsrt_n 은 1~6".into())))
    );
}

#[test]
fn stored_row_decides_who_answers() {
    let con = Connection::open_in_memory().unwrap();
    con.execute_batch("CREATE TABLE setting (key TEXT PRIMARY KEY, value)")
        .unwrap();
    let Some(PyVal::Dict(body)) = loads(r#"{"layer": "obs60"}"#) else {
        unreachable!()
    };
    // 줄 없음(파이썬 판은 기본값 객체를 고친다) · 못 읽는 JSON · dict 아님 · 글 아닌 값 · 소수 → 넘긴다
    assert_eq!(put(&con, &body, now()).unwrap(), None, "줄 없음");
    for v in ["not json", "[1]", "null", r#"{"layer": "obs15", "f": 1.5}"#] {
        con.execute("INSERT OR REPLACE INTO setting VALUES ('map', ?1)", [v])
            .unwrap();
        assert_eq!(put(&con, &body, now()).unwrap(), None, "{v}");
    }
    con.execute("INSERT OR REPLACE INTO setting VALUES ('map', 5)", [])
        .unwrap();
    assert_eq!(put(&con, &body, now()).unwrap(), None, "글 아닌 값");
    con.execute(
        "INSERT OR REPLACE INTO setting VALUES ('map', '{\"x4\": true}')",
        [],
    )
    .unwrap();
    let got = put(&con, &body, now()).unwrap().unwrap().unwrap();
    assert_eq!(
        crate::pyjson::get(&got, "layer"),
        Some(&PyVal::Str("obs60".into()))
    );
    assert_eq!(crate::pyjson::get(&got, "x4"), Some(&PyVal::Bool(true)));
}

#[test]
fn tables_have_expected_size() {
    // 설정 기본값(SETTING_DEFAULT 차례 그대로 — 저장 글 바이트가 이 차례다) · 덧그림 목록
    assert_eq!(VIEW.0.len(), 34);
    assert_eq!(VIEW.1.len(), 10);
    assert!(!CHOICES.is_empty() && !SHOW_T.is_empty() && !OVERLAYS.is_empty());
    let _ = tuple_texts(&SHOW_T);
}

#[test]
fn missing_row_starts_from_defaults_without_python() {
    // 파이썬 판 없이(GN_NO_PYTHON) — 저장된 map 줄이 없어도 넘기지 않고 기본값에서 시작한다
    let con = Connection::open_in_memory().unwrap();
    con.execute_batch("CREATE TABLE setting(key TEXT PRIMARY KEY, value TEXT)")
        .unwrap();
    let now = NaiveDateTime::parse_from_str("2026-12-07 20:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
    let body = vec![("aws_live".to_owned(), PyVal::Bool(true))];
    // nopy 가 꺼져 있으면(시험 기본) 예전처럼 넘긴다
    assert!(put(&con, &body, now).unwrap().is_none());
}

/// 바다 위젯 [특보] 탭 · 모양 · 쌓인 눈 목록 모양 — 파이썬 판에는 없던 값이라 정답표(truth.jsonl) 밖에서 본다
#[test]
fn new_looks_are_taken() {
    for (k, v, ok) in [
        ("sea_w", "alert", true),
        ("sea_w", "avg", true),
        ("sea_w", "alerts", false),
        ("sea_look", "text", true),
        ("sea_look", "box", true),
        ("sea_look", "panel", false),
        ("snow_look", "big", true),
        ("snow_look", "hill", true),
        ("snow_look", "row", false),
    ] {
        let Some(PyVal::Dict(b)) = loads(&format!(r#"{{"{k}": "{v}"}}"#)) else {
            unreachable!()
        };
        let mut cur = VIEW.0.clone();
        assert_eq!(apply(&mut cur, &b, now()).is_ok(), ok, "{k} {v}");
        assert_eq!(
            get(&cur, k).and_then(PyVal::as_str) == Some(v),
            ok,
            "{k} {v}"
        );
    }
}

/// 지도 화면이 켜고 끄는 층(js/05-layers.js 의 OVL)은 모두 저장할 수 있어야 한다.
/// ⚠️ 하나라도 빠지면 그 층이 켜져 있는 동안 층 목록 전체가 400 으로 안 남는다(도로망 · 눈이 그랬다)
#[test]
fn every_map_layer_can_be_saved() {
    let js = include_str!("../../data/static/js/05-layers.js");
    let list = js
        .split_once("const OVL = [")
        .and_then(|(_, r)| r.split_once("];"))
        .expect("OVL")
        .0;
    let ids: Vec<&str> = list
        .split("{ id: \"")
        .skip(1)
        .filter_map(|x| x.split('"').next())
        .collect();
    assert!(ids.len() > 15, "{ids:?}");
    for id in ids {
        assert!(OVERLAYS.contains(&id), "{id} 를 저장할 수 없다");
    }
}
