use rusqlite::Connection;
use serde_json::json;

use super::{Runtime, list_all, origin_body, read, snaps_body, status_body};

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("gn-runtime-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rt_text(at: f64, extra: &str) -> String {
    format!(
        r#"{{"v": 1, "pid": 7, "at": {at}, "reports_busy": 2, "collecting": true, "demo": false, "snap": null,
            "state": "/state", "snaps_dir": "/state/snaps", "snaps_job": {{"name": "snap-1", "done": false}}{extra}}}"#
    )
}

#[test]
fn reads_only_fresh_live_server_files() {
    let d = tmp("read");
    assert_eq!(read(&d, 1000.0), None, "파일 없음 — 옛 파이썬 판");
    std::fs::write(d.join("runtime.json"), rt_text(1000.0, "")).unwrap();
    let rt = read(&d, 1030.0).unwrap();
    assert_eq!(
        rt,
        Runtime {
            reports_busy: 2,
            collecting: true,
            snaps_job: Some(json!({"name": "snap-1", "done": false})),
            snaps_default: true,
        }
    );
    assert_eq!(read(&d, 1091.0), None, "90초 넘게 오래됨");
    assert_eq!(read(&d, 990.0), None, "앞날 시각");
    for (extra, why) in [
        (r#", "demo": true"#, "시연"),
        (r#", "snap": "x""#, "굳힌 시연"),
        (r#", "v": 2"#, "모르는 판"),
        (r#", "reports_busy": "2""#, "수가 아님"),
        (r#", "snaps_job_unknown": false"#, "표지 꼴"),
    ] {
        std::fs::write(d.join("runtime.json"), rt_text(1000.0, extra)).unwrap();
        assert_eq!(read(&d, 1000.0), None, "{why}");
    }
    std::fs::write(
        d.join("runtime.json"),
        rt_text(
            1000.0,
            r#", "snaps_job_unknown": true, "snaps_dir": "/other""#,
        ),
    )
    .unwrap();
    let rt = read(&d, 1000.0).unwrap();
    assert_eq!((rt.snaps_job, rt.snaps_default), (None, false));
    std::fs::write(d.join("runtime.json"), "{\"v\": 1, ").unwrap();
    assert_eq!(read(&d, 1000.0), None, "쓰는 중 잘린 글");
}

fn con() -> Connection {
    let con = Connection::open_in_memory().unwrap();
    con.execute_batch(
        "CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE qpf_publish (tmfc TEXT PRIMARY KEY, detected_at TEXT NOT NULL, delay_min REAL NOT NULL);
         CREATE TABLE collect_log (kind TEXT PRIMARY KEY, ok_at TEXT, tried_at TEXT, ok INTEGER, detail TEXT);
         INSERT INTO collect_log VALUES ('rain', '2026-12-06 10:00', '2026-12-06 10:00', 1, NULL),
                                        ('qpf', NULL, '2026-12-06 10:01', 0, '오류');",
    )
    .unwrap();
    con
}

fn rt(collecting: bool) -> Runtime {
    Runtime {
        reports_busy: 3,
        collecting,
        snaps_job: Some(json!(null)),
        snaps_default: true,
    }
}

#[test]
fn status_like_python() {
    let c = con();
    let s = status_body(&c, &rt(true)).unwrap().unwrap();
    assert_eq!(s["reports_busy"], 3);
    assert_eq!(
        s["collect"]["qpf"],
        json!({"ok_at": null, "tried_at": "2026-12-06 10:01", "ok": false, "detail": "오류"})
    );
    assert_eq!(s["collect"]["rain"]["ok"], true);
    assert_eq!(s["poll"]["short"], 1800);
    assert_eq!(s["qpf"]["ahead"], 360);
    assert_eq!(s["publish"], json!({"n": 0}));
    c.execute(
        "INSERT INTO collect_log VALUES ('x', x'00', NULL, 1, NULL)",
        [],
    )
    .unwrap();
    assert_eq!(status_body(&c, &rt(true)).unwrap(), None, "바이트 칸");
}

#[test]
fn origin_like_python() {
    let c = con();
    assert_eq!(
        origin_body(&c, &rt(false)).unwrap().unwrap(),
        json!({"mode": "local", "url": "https://gisang.day", "collecting": false})
    );
    for (v, want) in [
        (
            r#"{"mode": "mix", "url": "http://a:1"}"#,
            Some(json!({"mode": "mix", "url": "http://a:1", "collecting": true})),
        ),
        (
            r#"{"mode": "cloud", "x": 1}"#,
            Some(json!({"mode": "local", "url": "https://gisang.day", "x": 1, "collecting": true})),
        ),
        (
            r#"{"mode": 3}"#,
            Some(json!({"mode": "local", "url": "https://gisang.day", "collecting": true})),
        ),
        (
            "[]",
            Some(json!({"mode": "local", "url": "https://gisang.day", "collecting": true})),
        ),
        (r#"{"mode": ["x"]}"#, None),
        ("[1]", None),
        ("NaN", None),
    ] {
        c.execute("INSERT OR REPLACE INTO setting VALUES ('origin', ?1)", [v])
            .unwrap();
        assert_eq!(origin_body(&c, &rt(true)).unwrap(), want, "{v}");
    }
}

#[test]
fn snaps_list_like_python() {
    let d = tmp("snaps");
    let base = d.join("snaps");
    assert_eq!(list_all(&base), Some(vec![]), "폴더 없음");
    let put = |name: &str, body: &[u8]| {
        std::fs::create_dir_all(base.join(name)).unwrap();
        std::fs::write(base.join(name).join("meta.json"), body).unwrap();
    };
    put(
        "snap-a",
        br#"{"title": "A", "now": "2026-12-01T10:00", "hours": 6, "warn": ["w"], "mb": 1.5}"#,
    );
    put(
        "snap-b",
        br#"{"title": "B", "now": "2026-12-02T10:00", "acc": {"from": "today"}}"#,
    );
    put("snap-c", br#"{"now": null}"#);
    put(".tmp-x", b"{}");
    put("bad", b"not json");
    put("bom", b"\xef\xbb\xbf{}");
    put("latin", b"{\"t\": \"\xff\"}");
    std::fs::create_dir_all(base.join("empty")).unwrap();
    std::fs::write(base.join("file"), b"x").unwrap();
    let got = list_all(&base).unwrap();
    let names: Vec<&str> = got.iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["snap-b", "snap-a", "snap-c"]);
    assert_eq!(got[1]["acc"], json!({"from": "hours", "hours": 6}));
    assert_eq!(got[2]["warn"], json!([]));
    assert_eq!(got[2]["acc"], json!(null));
    let job = snaps_body(&d, &rt(true)).unwrap();
    assert_eq!(
        (job["this"].clone(), job["demo"].clone(), job["job"].clone()),
        (json!(null), json!(false), json!(null))
    );
    let mut unknown = rt(true);
    unknown.snaps_job = None;
    assert_eq!(snaps_body(&d, &unknown), None, "굳히기 일 모름");
    put("nan", br#"{"now": NaN}"#);
    assert_eq!(list_all(&base), None, "NaN — 파이썬 판 응답 500");
    std::fs::remove_dir_all(base.join("nan")).unwrap();
    put("list", b"[1]");
    assert_eq!(list_all(&base), None, "dict 아님 — AttributeError");
    std::fs::remove_dir_all(base.join("list")).unwrap();
    put("num", br#"{"now": 5}"#);
    assert_eq!(list_all(&base), None, "글 아닌 now");
    std::fs::remove_dir_all(base.join("num")).unwrap();
    std::fs::create_dir_all(base.join("dirmeta").join("meta.json")).unwrap();
    assert_eq!(
        list_all(&base),
        None,
        "meta.json 이 폴더 — IsADirectoryError"
    );
}
