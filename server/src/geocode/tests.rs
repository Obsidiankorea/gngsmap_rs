use super::{Asked, address, family_of, parse, py_float};
use crate::cpyjson::loads;

fn why(j: &str) -> String {
    match parse(&loads(j).unwrap()) {
        Ok(Asked::Why(w)) => w,
        Ok(Asked::Pos(p)) => format!("pos {p:?}"),
        Ok(Asked::Unsure) => "unsure".into(),
        Err(e) => format!("exc {e}"),
    }
}

#[test]
fn parse_like_python() {
    // python: geocode.parse(...) — 예외는 그 이름
    for (j, want) in [
        (
            r#"{"response": {"status": "OK", "result": {"point": {"x": "128.5", "y": "35.2"}}}}"#,
            "pos (35.2, 128.5)",
        ),
        (
            r#"{"response": {"status": "OK", "result": {"point": {"x": 128, "y": " 35.5 "}}}}"#,
            "pos (35.5, 128.0)",
        ),
        (
            r#"{"response": {"status": "OK", "result": {"point": {"x": "1", "y": "1"}}}}"#,
            "경남 밖(1.000,1.000)",
        ),
        (
            r#"{"response": {"status": "OK", "result": {"point": {"x": "x", "y": "35"}}}}"#,
            "좌표 없음",
        ),
        (
            r#"{"response": {"status": "OK", "result": {"point": {"y": "35"}}}}"#,
            "좌표 없음",
        ),
        (
            r#"{"response": {"status": "OK", "result": {"point": [1]}}}"#,
            "좌표 없음",
        ),
        (
            r#"{"response": {"status": "OK", "result": {"point": {"x": null, "y": "35"}}}}"#,
            "좌표 없음",
        ),
        (
            r#"{"response": {"status": "OK", "result": {"point": {"x": "1_0", "y": "35"}}}}"#,
            "unsure",
        ),
        (
            r#"{"response": {"status": "OK", "result": []}}"#,
            "좌표 없음",
        ),
        (
            r#"{"response": {"status": "OK", "result": [1]}}"#,
            "exc AttributeError",
        ),
        (r#"{"response": {"status": "NOT_FOUND"}}"#, "NOT_FOUND"),
        (
            r#"{"response": {"status": "ERROR", "error": {"text": "인증키 오류"}}}"#,
            "인증키 오류",
        ),
        (
            r#"{"response": {"status": "ERROR", "error": "x"}}"#,
            "exc AttributeError",
        ),
        (r#"{"response": {"status": "", "error": {}}}"#, "응답 이상"),
        (r#"{"response": {"status": 3}}"#, "unsure"),
        (r#"{"response": []}"#, "응답 이상"),
        (r#"{"response": [1]}"#, "exc AttributeError"),
        (r#"[1]"#, "exc AttributeError"),
        (r#"null"#, "exc AttributeError"),
    ] {
        assert_eq!(why(j), want, "{j}");
    }
}

#[test]
fn float_and_address() {
    for (s, want) in [
        ("35.1", Some(Some(35.1))),
        (" 35 ", Some(Some(35.0))),
        ("1e1", Some(Some(10.0))),
        ("5.", Some(Some(5.0))),
        (".5", Some(Some(0.5))),
        ("x", Some(None)),
        ("", Some(None)),
        ("1-2", Some(None)),
        ("nan", None),
        ("1_0", None),
        ("３５", None),
    ] {
        assert_eq!(py_float(s), want, "{s:?}");
    }
    let row = |kv: &[(&str, Option<&str>)]| -> crate::contacts::Row {
        kv.iter()
            .map(|(k, v)| ((*k).to_owned(), v.map(str::to_owned)))
            .collect()
    };
    // python: geocode.address({...})
    assert_eq!(
        address(&row(&[
            ("시군", Some("창원시")),
            ("지구명", Some(" 성산구 ")),
            ("읍면동", Some("가음정동")),
            ("리", Some("–")),
            ("지번", Some("12-3번지"))
        ])),
        "경상남도 창원시 성산구 가음정동 12-3"
    );
    assert_eq!(
        address(&row(&[
            ("시군", None),
            ("지구명", Some("횡천지구")),
            ("지번", Some(" - "))
        ])),
        "경상남도"
    );
    assert_eq!(family_of("지하차도"), "지하공간");
    assert_eq!(family_of("모름"), "야외·기타");
}
