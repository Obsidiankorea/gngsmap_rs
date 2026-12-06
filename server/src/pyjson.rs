//! 쓰기 경로가 받는 JSON 본문을 파이썬 판(FastAPI `body: dict` → `json.loads`)과 **같은 값**으로 읽고,
//! 파이썬 판이 하는 `str(x)` · `int(x)` · `bool(x)` · `s.strip()` · `json.dumps(v, ensure_ascii=False)` 를 흉내 낸다.
//!
//! 같은 값을 장담할 수 없으면(파이썬만 읽는 NaN · BOM · 짝 없는 대리 글자, 16자리 넘는 정수, `str(소수)` ·
//! `str(묶음)` 처럼 파이썬 표기가 필요한 것) None — 부르는 쪽이 요청을 통째로 파이썬 판에 넘긴다.

use std::fmt;

use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, SeqAccess, Visitor},
};
use serde_json::Value;

/// 파이썬 `json.loads` 가 만든 값. dict 는 글 차례(같은 이름은 처음 자리 · 마지막 값 — 파이썬 dict).
#[derive(Debug, Clone, PartialEq)]
pub enum PyVal {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<PyVal>),
    Dict(Dict),
}

pub type Dict = Vec<(String, PyVal)>;

impl<'de> Deserialize<'de> for PyVal {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = PyVal;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("JSON 값")
            }
            fn visit_unit<E>(self) -> Result<PyVal, E> {
                Ok(PyVal::Null)
            }
            fn visit_bool<E>(self, b: bool) -> Result<PyVal, E> {
                Ok(PyVal::Bool(b))
            }
            fn visit_i64<E>(self, i: i64) -> Result<PyVal, E> {
                Ok(PyVal::Int(i))
            }
            fn visit_u64<E: serde::de::Error>(self, u: u64) -> Result<PyVal, E> {
                i64::try_from(u)
                    .map(PyVal::Int)
                    .map_err(|_| E::custom("i64 밖 정수"))
            }
            fn visit_f64<E>(self, f: f64) -> Result<PyVal, E> {
                Ok(PyVal::Float(f))
            }
            fn visit_str<E>(self, s: &str) -> Result<PyVal, E> {
                Ok(PyVal::Str(s.to_owned()))
            }
            fn visit_string<E>(self, s: String) -> Result<PyVal, E> {
                Ok(PyVal::Str(s))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<PyVal, A::Error> {
                let mut out = Vec::new();
                while let Some(v) = seq.next_element()? {
                    out.push(v);
                }
                Ok(PyVal::List(out))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<PyVal, A::Error> {
                let mut out: Dict = Vec::new();
                while let Some((k, v)) = map.next_entry::<String, PyVal>()? {
                    match out.iter_mut().find(|(x, _)| *x == k) {
                        Some(slot) => slot.1 = v,
                        None => out.push((k, v)),
                    }
                }
                Ok(PyVal::Dict(out))
            }
        }
        de.deserialize_any(V)
    }
}

/// 글 밖(따옴표 밖)에 숫자가 16자리 넘게 이어지는가 — serde_json 은 u64 를 넘는 정수를 소수로 읽어 값이 바뀐다.
fn long_number(body: &[u8]) -> bool {
    let (mut in_str, mut esc, mut run) = (false, false, 0);
    for &b in body {
        if in_str {
            match (esc, b) {
                (true, _) => esc = false,
                (false, b'\\') => esc = true,
                (false, b'"') => in_str = false,
                _ => {}
            }
            continue;
        }
        if b == b'"' {
            in_str = true;
            run = 0;
        } else if b.is_ascii_digit() {
            run += 1;
            if run > 15 {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// FastAPI `body: dict` 가 받을 본문 — 파이썬 판과 같은 dict 로 읽힐 것이 확실할 때만.
/// Content-Type 이 없거나 `application/json` 이어야 한다(그 밖은 파이썬 판이 422 · 다른 해석).
pub fn body_dict(content_type: Option<&str>, body: &[u8]) -> Option<Dict> {
    if let Some(ct) = content_type {
        let main = ct.split(';').next().unwrap_or("").trim();
        if !main.eq_ignore_ascii_case("application/json") {
            return None;
        }
    }
    if body.is_empty() || long_number(body) {
        return None;
    }
    match serde_json::from_slice::<PyVal>(body).ok()? {
        PyVal::Dict(d) => Some(d),
        _ => None,
    }
}

/// `d.get(k)` — 없으면 None.
pub fn get<'a>(d: &'a Dict, k: &str) -> Option<&'a PyVal> {
    d.iter().find(|(x, _)| x == k).map(|(_, v)| v)
}

impl PyVal {
    /// 파이썬 `bool(x)`.
    pub fn truthy(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(b) => *b,
            Self::Int(i) => *i != 0,
            Self::Float(f) => *f != 0.0,
            Self::Str(s) => !s.is_empty(),
            Self::List(l) => !l.is_empty(),
            Self::Dict(d) => !d.is_empty(),
        }
    }

    /// 파이썬 `str(x)` — 소수 · 묶음(파이썬 repr)은 None.
    pub fn py_str(&self) -> Option<String> {
        match self {
            Self::Null => Some("None".into()),
            Self::Bool(true) => Some("True".into()),
            Self::Bool(false) => Some("False".into()),
            Self::Int(i) => Some(i.to_string()),
            Self::Str(s) => Some(s.clone()),
            Self::Float(_) | Self::List(_) | Self::Dict(_) => None,
        }
    }

    /// 해시할 수 있는 값인가 — `x in dict` 가 TypeError(500)를 내지 않는다.
    pub fn hashable(&self) -> bool {
        !matches!(self, Self::List(_) | Self::Dict(_))
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }

    /// 응답에 실을 JSON 값.
    pub fn to_json(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(b) => (*b).into(),
            Self::Int(i) => (*i).into(),
            Self::Float(f) => serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number),
            Self::Str(s) => s.clone().into(),
            Self::List(l) => l.iter().map(Self::to_json).collect(),
            Self::Dict(d) => d.iter().map(|(k, v)| (k.clone(), v.to_json())).collect(),
        }
    }
}

/// 파이썬 `str(d.get(k) or "")`.
pub fn str_or_empty(v: Option<&PyVal>) -> Option<String> {
    match v {
        Some(v) if v.truthy() => v.py_str(),
        _ => Some(String::new()),
    }
}

/// 파이썬 `int(x)` 중 모양이 분명한 것 — 정수, 참거짓(1 · 0), 소수(0 쪽으로 자름, i64 안), `-`? 숫자만 든 글.
/// `Err(())` 는 파이썬 판이 TypeError · ValueError 를 낼 값(None · 묶음 · 숫자 아닌 글), `Ok(None)` 은 애매함(넘긴다).
pub fn py_int(v: &PyVal) -> Result<Option<i64>, ()> {
    match v {
        PyVal::Bool(b) => Ok(Some(i64::from(*b))),
        PyVal::Int(i) => Ok(Some(*i)),
        PyVal::Float(f) => {
            let t = f.trunc();
            // i64 안의 소수만(파이썬은 큰 정수를 그대로 둔다)
            Ok((t.abs() < 9.0e15).then_some(t as i64))
        }
        PyVal::Str(s) => {
            let digits = s.strip_prefix('-').unwrap_or(s);
            if !digits.is_empty()
                && digits.len() <= 15
                && digits.bytes().all(|b| b.is_ascii_digit())
            {
                return Ok(s.parse().ok());
            }
            // 공백 · '+' · '_' · 유니코드 숫자는 파이썬이 받아 줄 수 있다 — 애매
            if s.chars()
                .any(|c| c.is_whitespace() || c.is_numeric() || "+_".contains(c))
            {
                return Ok(None);
            }
            Err(())
        }
        PyVal::Null | PyVal::List(_) | PyVal::Dict(_) => Err(()),
    }
}

/// 파이썬 `str.isspace()` — 유니코드 White_Space 에 정보 구분 글자(0x1c~0x1f)를 더한 것.
fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// 파이썬 `s.strip()`.
pub fn strip(s: &str) -> &str {
    s.trim_matches(py_space)
}

/// 파이썬 `s[:n]` — 글자(코드 포인트) 단위.
pub fn head(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i])
}

/// 파이썬 `json.dumps(v, ensure_ascii=False)`(기본 구분 `, ` · `: `). 소수는 None(파이썬 repr 이 필요).
pub fn dumps(v: &PyVal) -> Option<String> {
    let mut out = String::new();
    write(v, &mut out)?;
    Some(out)
}

fn write(v: &PyVal, out: &mut String) -> Option<()> {
    match v {
        PyVal::Null => out.push_str("null"),
        PyVal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        PyVal::Int(i) => out.push_str(&i.to_string()),
        PyVal::Float(_) => return None,
        PyVal::Str(s) => out.push_str(&crate::script::dumps(s, false)),
        PyVal::List(l) => {
            out.push('[');
            for (i, x) in l.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write(x, out)?;
            }
            out.push(']');
        }
        PyVal::Dict(d) => {
            out.push('{');
            for (i, (k, x)) in d.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&crate::script::dumps(k, false));
                out.push_str(": ");
                write(x, out)?;
            }
            out.push('}');
        }
    }
    Some(())
}

/// 저장된 설정 글 → 값(파이썬 `json.loads`) — 같은 값이 확실할 때만(`setting::py_loads` 와 같은 규칙).
pub fn loads(s: &str) -> Option<PyVal> {
    if long_number(s.as_bytes()) {
        return None;
    }
    serde_json::from_str(s).ok()
}

/// dict 에 넣거나 바꾼다(파이썬 `d[k] = v` — 있던 이름은 제자리).
pub fn set(d: &mut Dict, k: &str, v: PyVal) {
    match d.iter_mut().find(|(x, _)| x == k) {
        Some(slot) => slot.1 = v,
        None => d.push((k.to_owned(), v)),
    }
}

#[cfg(test)]
mod tests {
    use super::{PyVal, body_dict, dumps, get, head, loads, py_int, str_or_empty, strip};

    #[test]
    fn body_like_fastapi() {
        let d = body_dict(None, br#"{"b": 1, "a": "x", "b": 2}"#).unwrap();
        assert_eq!(
            d[0],
            ("b".into(), PyVal::Int(2)),
            "같은 이름 — 처음 자리 · 마지막 값"
        );
        assert_eq!(get(&d, "a"), Some(&PyVal::Str("x".into())));
        assert!(body_dict(Some("application/json; charset=utf-8"), b"{}").is_some());
        assert!(body_dict(Some("Application/JSON"), b"{}").is_some());
        assert!(body_dict(Some("text/plain"), b"{}").is_none());
        assert!(body_dict(Some("application/x-www-form-urlencoded"), b"a=1").is_none());
        // 파이썬 판만 받는 것 · 422 · 값이 바뀌는 것은 넘긴다
        for odd in [
            &b""[..],
            b"[]",
            b"null",
            b"1",
            b"{\"a\": NaN}",
            b"{\"a\": Infinity}",
            b"\xef\xbb\xbf{}",
            br#"{"a": "\ud800"}"#,
            b"{\"a\": 12345678901234567}",
            b"{\"a\": 9223372036854775808}",
            b"{\"a\": 1e400}",
            b"{bad}",
            b"{\"a\": \"\xff\"}",
        ] {
            assert!(
                body_dict(None, odd).is_none(),
                "{}",
                String::from_utf8_lossy(odd)
            );
        }
        // 글 안의 긴 숫자는 괜찮다
        assert!(body_dict(None, br#"{"pw": "12345678901234567890"}"#).is_some());
    }

    #[test]
    fn python_coercions() {
        let s = |v: PyVal| str_or_empty(Some(&v));
        assert_eq!(s(PyVal::Int(0)).as_deref(), Some(""));
        assert_eq!(s(PyVal::Int(-5)).as_deref(), Some("-5"));
        assert_eq!(s(PyVal::Bool(true)).as_deref(), Some("True"));
        assert_eq!(s(PyVal::List(vec![])).as_deref(), Some(""));
        assert_eq!(s(PyVal::Float(1.5)), None);
        assert_eq!(s(PyVal::List(vec![PyVal::Null])), None);
        assert_eq!(str_or_empty(None).as_deref(), Some(""));
        assert_eq!(py_int(&PyVal::Float(-30.9)), Ok(Some(-30)));
        assert_eq!(py_int(&PyVal::Str("007".into())), Ok(Some(7)));
        assert_eq!(py_int(&PyVal::Str(" 7".into())), Ok(None));
        assert_eq!(py_int(&PyVal::Str("٣".into())), Ok(None));
        assert_eq!(py_int(&PyVal::Str("abc".into())), Err(()));
        assert_eq!(py_int(&PyVal::Null), Err(()));
        assert_eq!(py_int(&PyVal::Bool(true)), Ok(Some(1)));
        // python: ''.join(c for c in map(chr, range(0x110000)) if c.isspace())
        let py_spaces = "\u{9}\u{a}\u{b}\u{c}\u{d}\u{1c}\u{1d}\u{1e}\u{1f}\u{20}\u{85}\u{a0}\u{1680}\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}";
        let all: String = (0..0x11_0000u32)
            .filter_map(char::from_u32)
            .filter(|c| strip(&c.to_string()).is_empty())
            .collect();
        assert_eq!(all, py_spaces);
        assert_eq!(head("가나다라", 2), "가나");
    }

    #[test]
    fn dumps_like_python() {
        // python: json.dumps({"gn-a": "따옴\"표\n\x01", "n": [1, True, None], "e": {}}, ensure_ascii=False)
        let v = loads(r#"{"gn-a": "따옴\"표\n\u0001", "n": [1, true, null], "e": {}}"#).unwrap();
        assert_eq!(
            dumps(&v).unwrap(),
            r#"{"gn-a": "따옴\"표\n\u0001", "n": [1, true, null], "e": {}}"#
        );
        assert_eq!(dumps(&PyVal::Float(1.0)), None);
    }
}
