//! AI 알림 시험 — 기대값은 파이썬 판 aiwatch._diff · _msg · events.record 를 손으로 따라 센 것.
//! (이관 때의 파이썬 판 차분 시험은 monitoring-rs 기록에 있다.)

use chrono::NaiveDateTime;
use rusqlite::Connection;
use serde_json::json;

use super::{Hit, New, Scanned, cfg_on, diff, log_round, msg, record, status};
use crate::cpyjson::{self, Val};

fn hit(key: &str, st: &'static str, x: [&str; 5], pct: Option<serde_json::Value>) -> Hit {
    Hit {
        key: key.into(),
        st,
        x: x.map(str::to_owned),
        pct,
    }
}

fn obj(t: &str) -> Vec<(String, Val)> {
    match cpyjson::loads(t).unwrap() {
        Val::Obj(o) => o,
        v => panic!("{v:?}"),
    }
}

fn t(s: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S").unwrap()
}

#[test]
fn diff_holds_keeps_and_raises() {
    let ts = 10_000.0;
    let now = vec![
        hit(
            "a",
            "near",
            ["창원", "가동", "산사태", "사전대피", "r1"],
            Some(json!(80)),
        ),
        hit("b", "near", ["창원", "나동", "하천", "통제", "r2"], None),
        hit(
            "c",
            "met",
            ["김해", "다동", "산사태", "긴급대피", "r3"],
            Some(json!(120.5)),
        ),
        hit(
            "d",
            "near",
            ["김해", "라동", "산사태", "긴급대피", "r4"],
            Some(json!(71)),
        ),
        hit("e", "met", ["밀양", "마동", "하천", "통제", "r5"], None),
    ];
    // a: 30분 안에 met → near — 붙든다 / b: 30분 넘게 지나 met → near — 새 상태(알리지 않음) /
    // c: near → met — 올라감(알림) / d: 처음 / e: 같은 상태 / x: 안 보임 · 59분 / y: 안 보임 · 61분(지움)
    let state = obj(
        r#"{"x": ["near", 6500.0], "a": ["met", 9000], "b": ["met", 8000.5], "c": ["near", 9990.0],
            "e": ["met", 9999.0], "y": ["met", 6399.0]}"#,
    );
    let (new, keep) = diff(&now, &state, ts).unwrap();
    assert_eq!(
        new.iter().map(|n| n.x[1].as_str()).collect::<Vec<_>>(),
        ["다동", "라동"]
    );
    assert_eq!(new[0].pct, Some(json!(120.5)));
    assert_eq!(
        Val::Obj(keep).dumps(),
        r#"{"x": ["near", 6500.0], "a": ["met", 9000], "b": ["near", 10000.0], "c": ["met", 10000.0], "d": ["near", 10000.0], "e": ["met", 10000.0]}"#
    );
    // 상태 모양이 이상하면 파이썬 판 예외 글
    assert_eq!(
        diff(&now, &obj(r#"{"zz": 5}"#), ts).unwrap_err(),
        "'int' object is not subscriptable"
    );
    assert_eq!(
        diff(&now, &obj(r#"{"a": [["met"], 1]}"#), ts).unwrap_err(),
        "unhashable type: 'list'"
    );
    // 보이는 열쇠의 낡은 값은 높았을 때만 시각을 본다 — 같거나 낮으면 v[1] 을 안 읽는다
    let (new, _) = diff(&now, &obj(r#"{"e": ["met"]}"#), ts).unwrap();
    assert_eq!(new.len(), 4);
}

fn n(st: &'static str, x: [&str; 5]) -> New {
    New {
        st,
        x: x.map(str::to_owned),
        pct: None,
    }
}

#[test]
fn message_like_python() {
    let new = vec![
        n("near", ["창원", "가동", "산사태", "사전대피", "r"]),
        n("met", ["도", "비상 2단계", "비상단계", "", "호우경보 3곳"]),
        n("met", ["창원", "가동", "하천", "통제", "r"]),
        n("met", ["김해", "나동", "산사태", "긴급대피", "r"]),
        n("near", ["창원", "가동", "산사태", "사전대피", "r2"]),
        n("met", ["창원", "가동", "산사태", "사전대피", "r3"]),
        n("near", ["밀양", "다동", "지하공간", "사전대피", "r"]),
        n("near", ["창원", "가동", "침수·해안", "통제", "r"]),
    ];
    assert_eq!(
        msg(&new, "12.05 10:50").unwrap(),
        "⚠️ 경남 AI 상황판단 — 12.05 10:50 기준에 가까워졌거나 넘은 곳 3곳 · 비상 2단계 진입\n\
         • 도 비상단계 비상 2단계 — 호우경보 3곳\n\
         • 김해 나동 — 산사태 🚨 긴급대피 충족\n\
         • 창원 가동 — 산사태 🚶 사전대피 충족 · 하천 🚧 통제 충족 · 침수·해안 🚧 근접\n\
         • 밀양 다동 — 지하공간 🚶 근접\n\
         \n\
         지도에서 I 키(AI 상황판단)로 대상 지구 · 대피장소를 본다. 판단 · 대피명령은 권한자(시장 · 군수) — 기준과의 대조일 뿐이다."
    );
    // 대설 기준은 STAGE_RANK 에 없다 — 파이썬 판 KeyError
    let snow = vec![
        n("near", ["창원", "가동", "산사태", "사전대피", "r"]),
        n(
            "met",
            [
                "거창",
                "거창",
                "대설",
                "대설경보 기준",
                "24시간 신적설 20cm — 지금 21cm",
            ],
        ),
    ];
    assert_eq!(msg(&snow, "x").unwrap_err(), "'대설경보 기준'");
    // 열한 곳 — 열 줄과 '외 1곳', 그림글자 이름은 처음 한 번(세 줄 밖에서 본 것도 센다)
    let many: Vec<New> = (0..11)
        .map(|i| New {
            st: "near",
            x: [
                "창원".into(),
                format!("동{i:02}"),
                "하천".into(),
                "통제".into(),
                "r".into(),
            ],
            pct: None,
        })
        .collect();
    let m = msg(&many, "x").unwrap();
    assert!(m.contains("• 창원 동00 — 하천 🚧 통제 근접\n• 창원 동01 — 하천 🚧 근접\n"));
    assert!(m.contains("• 창원 동09 — 하천 🚧 근접\n… 외 1곳\n\n"));
    assert!(!m.contains("동10"));
}

fn db() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch(
        "CREATE TABLE setting(key TEXT PRIMARY KEY, value TEXT);
         CREATE TABLE event(id INTEGER PRIMARY KEY AUTOINCREMENT, start TEXT NOT NULL, end TEXT, last TEXT NOT NULL, alerts TEXT NOT NULL DEFAULT '[]');
         CREATE TABLE stage_log(id INTEGER PRIMARY KEY AUTOINCREMENT, event INTEGER NOT NULL, at TEXT NOT NULL, sigun TEXT NOT NULL,
           emd TEXT, fam TEXT, stage TEXT, st TEXT NOT NULL, rule TEXT, pct INTEGER);",
    )
    .unwrap();
    c
}

fn rows(c: &Connection, sql: &str) -> Vec<String> {
    let mut st = c.prepare(sql).unwrap();
    let n = st.column_count();
    st.query_map([], |r| {
        Ok((0..n)
            .map(|i| match r.get_ref(i).unwrap() {
                rusqlite::types::ValueRef::Text(t) => {
                    format!("Text({:?})", String::from_utf8_lossy(t))
                }
                v => format!("{v:?}"),
            })
            .collect::<Vec<_>>()
            .join("|"))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

#[test]
fn event_opens_logs_and_closes() {
    let mut c = db();
    let new = vec![
        New {
            pct: Some(json!(85)),
            ..n("near", ["창원", "가동", "산사태", "사전대피", "r"])
        },
        n("met", ["도", "비상 1단계", "비상단계", "", "w"]),
        New {
            pct: Some(json!(100.5)),
            ..n("met", ["김해", "나동", "하천", "통제", "r"])
        },
    ];
    let names = ["대설주의보".to_owned(), "호우경보".to_owned()];
    assert_eq!(
        record(&mut c, t("2026-12-05T10:50:00"), &names, true, &new).unwrap(),
        Some(1)
    );
    // 같은 사건에 특보가 더해진다(합쳐 글자 차례)
    assert_eq!(
        record(
            &mut c,
            t("2026-12-05T11:00:00"),
            &["태풍주의보".into()],
            false,
            &[]
        )
        .unwrap(),
        Some(1)
    );
    assert_eq!(
        rows(&c, "SELECT * FROM event"),
        [
            r#"Integer(1)|Text("2026-12-05T10:50:00")|Null|Text("2026-12-05T11:00:00")|Text("[\"대설주의보\", \"태풍주의보\", \"호우경보\"]")"#
        ]
    );
    assert_eq!(
        rows(&c, "SELECT event, at, sigun, emd, st, pct FROM stage_log"),
        [
            r#"Integer(1)|Text("2026-12-05T10:50:00")|Text("창원")|Text("가동")|Text("near")|Integer(85)"#,
            r#"Integer(1)|Text("2026-12-05T10:50:00")|Text("김해")|Text("나동")|Text("met")|Real(100.5)"#,
        ]
    );
    // 아무것도 없지만 6시간이 안 됨 — 열린 채, 단계 이력은 그 사건에
    assert_eq!(
        record(&mut c, t("2026-12-05T16:59:59"), &[], false, &new[..1]).unwrap(),
        Some(1)
    );
    // 6시간 — 닫힘(끝 = 마지막으로 무언가 있던 때), 단계 이력은 적지 않는다
    assert_eq!(
        record(&mut c, t("2026-12-05T17:00:00"), &[], false, &new[..1]).unwrap(),
        None
    );
    assert_eq!(
        rows(&c, "SELECT end FROM event"),
        [r#"Text("2026-12-05T11:00:00")"#]
    );
    assert_eq!(rows(&c, "SELECT id FROM stage_log").len(), 3);
    // 닫힌 뒤 조용하면 사건 없음
    assert_eq!(
        record(&mut c, t("2026-12-05T18:00:00"), &[], false, &new[..1]).unwrap(),
        None
    );
    assert_eq!(rows(&c, "SELECT id FROM stage_log").len(), 3);
}

#[test]
fn log_round_writes_state_after_event() {
    let mut c = db();
    let sc = Scanned {
        hits: vec![
            hit(
                "stage|비상 1단계",
                "met",
                ["도", "비상 1단계", "비상단계", "", "w"],
                None,
            ),
            hit(
                "k",
                "near",
                ["창원", "가동", "산사태", "사전대피", "r"],
                Some(json!(72)),
            ),
        ],
        names: vec![],
    };
    log_round(&mut c, &sc, 100.25, t("2026-12-05T10:50:00")).unwrap();
    assert_eq!(
        rows(&c, "SELECT value FROM setting WHERE key='ai_stage_state'"),
        [r#"Text("{\"stage|비상 1단계\": [\"met\", 100.25], \"k\": [\"near\", 100.25]}")"#]
    );
    assert_eq!(
        rows(&c, "SELECT sigun, pct FROM stage_log"),
        [r#"Text("창원")|Integer(72)"#]
    );
    // 도 단계만 보이면 사건을 열지 않는다(특보 이름도 없음)
    let mut c = db();
    let only = Scanned {
        hits: vec![hit(
            "stage|비상 1단계",
            "met",
            ["도", "비상 1단계", "비상단계", "", "w"],
            None,
        )],
        names: vec![],
    };
    log_round(&mut c, &only, 1.0, t("2026-12-05T10:50:00")).unwrap();
    assert!(rows(&c, "SELECT id FROM event").is_empty());
    // 상태가 dict 아님 — 아무것도 쓰지 않는다
    c.execute(
        "INSERT OR REPLACE INTO setting VALUES('ai_stage_state', '[1]')",
        [],
    )
    .unwrap();
    assert_eq!(
        log_round(&mut c, &sc, 1.0, t("2026-12-05T10:50:00")).unwrap_err(),
        "'list' object has no attribute 'items'"
    );
    assert!(rows(&c, "SELECT id FROM event").is_empty());
}

#[test]
fn settings_shapes() {
    let c = db();
    let put = |v: &str| {
        c.execute("INSERT OR REPLACE INTO setting VALUES('ai_alert', ?)", [v])
            .unwrap();
    };
    assert!(!cfg_on(&c).unwrap(), "없음");
    for (v, on) in [
        (r#"{"on": true}"#, true),
        (r#"{"on": 0}"#, false),
        (r#"{"x": 1}"#, false),
        ("[]", false),
        ("not json", false),
        ("null", false),
    ] {
        put(v);
        assert_eq!(cfg_on(&c).unwrap(), on, "{v}");
    }
    put("[1]");
    assert!(cfg_on(&c).is_err());
    assert!(status(&c).unwrap().is_none(), "파이썬 판 TypeError(500)");
    put(r#"{"x": 1, "on": true, "every_s": 5}"#);
    c.execute(
        "INSERT INTO setting VALUES('ai_alert_last', '{\"at\": \"12.05 10:50\", \"sent\": 1}')",
        [],
    )
    .unwrap();
    let v = status(&c).unwrap().unwrap();
    assert_eq!(
        v,
        json!({"on": true, "x": 1, "every_s": 300, "ready": false, "last": {"at": "12.05 10:50", "sent": 1}})
    );
    // 키 차례(파이썬 dict) — on · 저장된 것 · ready · last · every_s 는 이미 있던 자리
    let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
    assert_eq!(keys.len(), 5);
}
