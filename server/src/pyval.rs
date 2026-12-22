//! 옮긴 읽기 경로들이 같이 쓰는 '파이썬 판 흉내' — sqlite 칸 → JSON(`dict(row)`), 참 · 거짓(`bool(x)`),
//! `round(x, 1)`, 쿼리 값 읽기, 꺼 둔 AWS(`sites.off_keys`).
//!
//! 파이썬 판이 500 을 낼 값(inf · 깨진 글자 · 바이트)은 `None` — 부르는 쪽이 요청을 파이썬 판으로 넘긴다.

use std::collections::HashSet;

use rusqlite::{
    Connection, OptionalExtension, Row,
    types::{Value as Sql, ValueRef},
};
use serde_json::{Map, Value};

/// sqlite 칸 하나 → JSON. 파이썬 판이 JSON 으로 못 쓰는 것(inf · 바이트 · 깨진 UTF-8)은 None.
pub fn cell(v: ValueRef<'_>) -> Option<Value> {
    match v {
        ValueRef::Null => Some(Value::Null),
        ValueRef::Integer(i) => Some(i.into()),
        ValueRef::Real(f) => f.is_finite().then(|| f.into()),
        ValueRef::Text(t) => std::str::from_utf8(t).ok().map(Value::from),
        ValueRef::Blob(_) => None,
    }
}

/// `dict(row)` — 칸 이름 그대로. 못 옮기는 칸이 하나라도 있으면 None.
pub fn row(r: &Row<'_>) -> rusqlite::Result<Option<Map<String, Value>>> {
    let st = r.as_ref();
    let mut out = Map::new();
    for i in 0..st.column_count() {
        let Some(v) = cell(r.get_ref(i)?) else {
            return Ok(None);
        };
        out.insert(st.column_name(i)?.to_owned(), v);
    }
    Ok(Some(out))
}

/// sqlite 값의 파이썬 참 · 거짓(`bool(x)`).
pub fn sql_truthy(v: &Sql) -> bool {
    match v {
        Sql::Null => false,
        Sql::Integer(i) => *i != 0,
        Sql::Real(f) => *f != 0.0,
        Sql::Text(s) => !s.is_empty(),
        Sql::Blob(b) => !b.is_empty(),
    }
}

/// JSON 값의 파이썬 참 · 거짓.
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

/// 파이썬 `round(x, 1)` — 이진 값 그대로 소수 한 자리(같은 거리면 짝수 쪽).
pub fn round1(x: f64) -> f64 {
    format!("{x:.1}").parse().unwrap_or(x)
}

/// 파이썬 `s[:n]` — 글자(코드 포인트) 단위.
pub fn head(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i])
}

/// 쿼리에서 `key` 값 하나(`+` · `%XX` 를 푼다). 없으면 `Some(None)`, 둘 이상이면 None(파이썬 판이 고르게 넘긴다).
pub fn query_one(query: Option<&str>, key: &str) -> Option<Option<String>> {
    let mut got = form_urlencoded::parse(query.unwrap_or("").as_bytes())
        .filter(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned());
    let first = got.next();
    got.next().is_none().then_some(first)
}

/// 파이썬 판 `int` 쿼리 · 경로 값 중 모양이 분명한 것만 — `-`? 숫자(앞 0 없이, 18자리까지).
pub fn plain_int(s: &str) -> Option<i64> {
    let digits = s.strip_prefix('-').unwrap_or(s);
    let ok = !digits.is_empty()
        && digits.len() <= 18
        && digits.bytes().all(|b| b.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'));
    ok.then(|| s.parse().ok()).flatten()
}

/// 지도 판에서 비활성화한 AWS — 파이썬 판 sites.off_keys(설정 map.aws_off). 경남 AWS 전체는 `sites::gn_out`.
pub struct Off {
    ids: HashSet<String>,
    all_gn: bool,
}

impl Off {
    /// 파이썬 판이 오류를 내거나 `str(id)` 모양이 애매한 설정(소수 · 참거짓 · 묶음 id)이면 None.
    pub fn load(con: &Connection) -> rusqlite::Result<Option<Self>> {
        let raw: Option<String> = con
            .query_row("SELECT value FROM setting WHERE key='map'", [], |r| {
                r.get(0)
            })
            .optional()?;
        let map = match raw {
            None => Value::Null,
            Some(s) => match serde_json::from_str::<Value>(&s) {
                Ok(v) => v,
                Err(_) => return Ok(None), // 파이썬 json 은 NaN 등도 읽는다 — 애매하면 넘긴다
            },
        };
        let empty = Map::new();
        let map = match &map {
            Value::Object(m) => m,
            v if !truthy(v) => &empty,
            _ => return Ok(None), // `m.get` 이 없는 값 — 파이썬 판 500
        };
        let mut ids = HashSet::new();
        match map.get("aws_off") {
            Some(Value::Array(xs)) => {
                for x in xs {
                    let Some(id) = x.as_object().and_then(|o| o.get("id")) else {
                        continue;
                    };
                    match id {
                        _ if !truthy(id) => {}
                        Value::String(s) => {
                            ids.insert(s.clone());
                        }
                        Value::Number(n) if n.is_i64() || n.is_u64() => {
                            ids.insert(n.to_string());
                        }
                        _ => return Ok(None),
                    }
                }
            }
            // 글자 · 묶음은 파이썬에서 돌면 글자 · 열쇠라 dict 가 아니어서 건너뛴다
            None | Some(Value::String(_) | Value::Object(_)) => {}
            Some(v) if !truthy(v) => {}
            Some(_) => return Ok(None),
        }
        Ok(Some(Self {
            ids,
            all_gn: crate::sites::gn_out(),
        }))
    }

    pub fn contains(&self, stn: &str) -> bool {
        self.ids.contains(stn) || (self.all_gn && stn.starts_with("gn:"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_like_python() {
        // python3 -c 'print([round(x, 1) for x in (0.25, 0.35, 2.675, -0.05, 1.45, 12.349999, -3.25)])'
        let got: Vec<f64> = [0.25, 0.35, 2.675, -0.05, 1.45, 12.349999, -3.25]
            .into_iter()
            .map(round1)
            .collect();
        assert_eq!(got, [0.2, 0.3, 2.7, -0.1, 1.4, 12.3, -3.2]);
    }

    #[test]
    fn ints_and_queries() {
        assert_eq!(plain_int("30"), Some(30));
        assert_eq!(plain_int("-5"), Some(-5));
        assert_eq!(plain_int("0"), Some(0));
        for s in [
            "",
            "-",
            "+5",
            "05",
            " 5",
            "5a",
            "1e3",
            "1234567890123456789",
        ] {
            assert_eq!(plain_int(s), None, "{s}");
        }
        assert_eq!(query_one(None, "a"), Some(None));
        assert_eq!(
            query_one(Some("x=1&a=b%20c+d"), "a"),
            Some(Some("b c d".into()))
        );
        assert_eq!(query_one(Some("a=1&a=2"), "a"), None);
        assert_eq!(head("가나다라", 2), "가나");
        assert_eq!(head("ab", 5), "ab");
    }

    #[test]
    fn off_keys() {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch("CREATE TABLE setting (key TEXT, value TEXT)")
            .unwrap();
        let load = |v: &str| {
            con.execute("DELETE FROM setting", []).unwrap();
            con.execute("INSERT INTO setting VALUES ('map', ?1)", [v])
                .unwrap();
            Off::load(&con).unwrap()
        };
        let off =
            load(r#"{"aws_off":[{"id":"155"},{"id":162},{"id":""},"x",{"nm":1}],"gn_off":1}"#)
                .unwrap();
        assert!(off.contains("155") && off.contains("162"));
        assert!(!off.contains("gn:x")); // 저장된 gn_off 는 보지 않는다
        assert!(!off.contains("192"));
        assert!(load(r#"{"aws_off":"abc"}"#).is_some());
        assert!(load("[]").is_some());
        for bad in [
            r#"{"aws_off":[{"id":1.5}]}"#,
            r#"{"aws_off":3}"#,
            "[1]",
            "nope",
        ] {
            assert!(load(bad).is_none(), "{bad}");
        }
    }
}
