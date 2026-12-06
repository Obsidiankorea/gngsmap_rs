//! 설정 읽기 — 파이썬 판 db.get_setting · origin.remote.

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

/// 저장된 설정 값. 없거나 JSON 이 아니면 None(파이썬 판은 기본값을 쓴다).
pub fn get(con: &Connection, key: &str) -> rusqlite::Result<Option<Value>> {
    let raw: Option<String> = con
        .query_row("SELECT value FROM setting WHERE key=?1", [key], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
}

/// 저장된 설정 글 — 파이썬 판 db.get_setting 이 읽는 그대로.
pub enum Stored {
    /// 줄이 없다(파이썬 판은 기본값)
    Missing,
    Text(String),
}

/// 설정 칸 글. 글이 아닌 값(파이썬 판 json.loads 가 TypeError → 500)이면 None.
pub fn raw(con: &Connection, key: &str) -> rusqlite::Result<Option<Stored>> {
    let got: Option<rusqlite::types::Value> = con
        .query_row("SELECT value FROM setting WHERE key=?1", [key], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(match got {
        None => Some(Stored::Missing),
        Some(rusqlite::types::Value::Text(s)) => Some(Stored::Text(s)),
        Some(_) => None,
    })
}

/// 파이썬 `json.loads` 와 **같은 값이 확실할 때만**. 못 읽는 글(파이썬 판은 기본값) · 파이썬만 읽는 글(NaN ·
/// 짝 없는 대리 글자) · 16자리 넘는 숫자(파이썬은 큰 정수를 정확히 둔다)는 None — 부르는 쪽이 넘긴다.
pub fn py_loads(s: &str) -> Option<Value> {
    let mut run = 0;
    for b in s.bytes() {
        run = if b.is_ascii_digit() { run + 1 } else { 0 };
        if run > 15 {
            return None;
        }
    }
    serde_json::from_str(s).ok()
}

/// 파이썬 판 `db.get_setting(key, default)` 의 값 — 없으면 None 이 아니라 `Some(None)`(기본값을 쓸 차례).
/// 애매하면(글이 아님 · 못 읽음) None.
pub fn get_py(con: &Connection, key: &str) -> rusqlite::Result<Option<Option<Value>>> {
    Ok(match raw(con, key)? {
        Some(Stored::Missing) => Some(None),
        Some(Stored::Text(s)) => py_loads(&s).map(Some),
        None => None,
    })
}

/// 파이썬의 bool(x).
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// 이 서버가 직접 답하는가(받는 곳 local). 파이썬 판이 '서버에서 받기'(server · mix)면 그 판의 from_server 가
/// 요청을 다른 서버로 넘기므로, 그 판단은 파이썬 판에 맡긴다 — false. 이상한 모양(오류가 날 것)도 false.
pub fn origin_local(con: &Connection) -> rusqlite::Result<bool> {
    // 파이썬 판 없이(GN_NO_PYTHON) — 다른 서버로 넘기는 파이썬 판 from_server 가 없다: 늘 이 서버의 자료
    if crate::nopy::on() {
        return Ok(true);
    }
    Ok(match get(con, "origin")? {
        None => true,
        Some(Value::Object(o)) => {
            let remote_mode = matches!(
                o.get("mode").and_then(Value::as_str),
                Some("server" | "mix")
            );
            !(remote_mode && o.get("url").is_none_or(truthy))
        }
        Some(v) => !truthy(&v),
    })
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::{get_py, origin_local, py_loads};

    #[test]
    fn origin() {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch("CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        assert!(origin_local(&con).unwrap());
        for (v, local) in [
            (r#"{"mode":"local","url":"http://x"}"#, true),
            (r#"{"mode":"server"}"#, false),
            (r#"{"mode":"mix","url":"http://x"}"#, false),
            (r#"{"mode":"server","url":""}"#, true),
            (r#"{"mode":"odd","url":"http://x"}"#, true),
            ("[1]", false),
            ("[]", true),
            ("not json", true),
        ] {
            con.execute("INSERT OR REPLACE INTO setting VALUES ('origin', ?1)", [v])
                .unwrap();
            assert_eq!(origin_local(&con).unwrap(), local, "{v}");
        }
    }

    #[test]
    fn python_loads() {
        assert_eq!(py_loads(r#"{"a": [1, 2.5, "x"]}"#).unwrap()["a"][1], 2.5);
        for odd in [
            "NaN",
            "[Infinity]",
            r#""\ud800""#,
            "1234567890123456",
            "1e400",
            "not json",
            "\u{feff}{}",
            "",
        ] {
            assert_eq!(py_loads(odd), None, "{odd}");
        }
        assert!(py_loads("123456789012345").is_some());
        let con = rusqlite::Connection::open_in_memory().unwrap();
        con.execute_batch("CREATE TABLE setting (key TEXT PRIMARY KEY, value)")
            .unwrap();
        assert_eq!(get_py(&con, "k").unwrap(), Some(None));
        con.execute("INSERT INTO setting VALUES ('k', 5)", [])
            .unwrap();
        assert_eq!(get_py(&con, "k").unwrap(), None, "글이 아닌 값");
        con.execute("UPDATE setting SET value='{\"on\": true}'", [])
            .unwrap();
        assert_eq!(
            get_py(&con, "k").unwrap(),
            Some(Some(serde_json::json!({"on": true})))
        );
    }
}
