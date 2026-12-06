//! 파이썬 `json.loads` · `json.dumps(ensure_ascii=False)` 그대로.
//!
//! - 읽기는 CPython `_json.c`(C 스캐너)의 차례 · 오류 글(`Expecting value: line 1 column 5 (char 4)` 등)까지 따른다 —
//!   특보 응답이 잘려 오면 이 글이 `collect_log.detail` 로 나간다.
//! - 묶음(dict)은 들어온 차례를 지킨다. 같은 이름이 둘이면 처음 자리에 마지막 값(파이썬 dict).
//! - 정수는 글 그대로 둔다(파이썬 int 는 끝이 없다). 실수는 f64. NaN · Infinity · -Infinity 를 받는다.
//! - ⚠️ 짝 없는 서로게이트(`"\ud800"`)는 러스트 글에 담을 수 없다 → `Unsupported`(파이썬 판은 저장할 때 UnicodeEncodeError).
//! - ⚠️ 깊이 한도(파이썬 RecursionError)는 옮기지 않았다 — 깊이 1000 넘는 묶음은 `Unsupported`.

use std::cell::Cell;

use crate::py;

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Null,
    Bool(bool),
    /// 정수 — 파이썬 `str(int)` 글(앞 0 없음, `-0` 은 `0`)
    Int(String),
    Float(f64),
    Str(String),
    List(Vec<Val>),
    Obj(Vec<(String, Val)>),
}

/// 짝 없는 서로게이트 \ud800~\udfff 를 담는 표지 글자 U+100000~U+1007FF
const LONE_BASE: u32 = 0x10_0000;

fn is_lone(c: char) -> bool {
    (LONE_BASE..LONE_BASE + 0x800).contains(&(c as u32))
}

#[derive(Debug, PartialEq)]
pub enum Error {
    /// 파이썬 `JSONDecodeError` 의 `str(e)`
    Decode(String),
    /// 파이썬 판과 같은 결과를 장담 못 하는 입력
    Unsupported(&'static str),
}

impl Val {
    /// 파이썬 참 · 거짓(`bool(x)`)
    pub fn truthy(&self) -> bool {
        match self {
            Val::Null => false,
            Val::Bool(b) => *b,
            Val::Int(s) => s != "0",
            Val::Float(f) => *f != 0.0,
            Val::Str(s) => !s.is_empty(),
            Val::List(v) => !v.is_empty(),
            Val::Obj(v) => !v.is_empty(),
        }
    }

    /// 짝 없는 서로게이트가 들어 있나 — 파이썬 판은 이것을 sqlite 에 쓰다 UnicodeEncodeError 로 멈춘다
    pub fn has_lone(&self) -> bool {
        match self {
            Val::Str(s) => s.chars().any(is_lone),
            Val::List(v) => v.iter().any(Val::has_lone),
            Val::Obj(v) => v
                .iter()
                .any(|(k, x)| k.chars().any(is_lone) || x.has_lone()),
            _ => false,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Val> {
        match self {
            Val::Obj(v) => v.iter().find(|(k, _)| k == key).map(|(_, x)| x),
            _ => None,
        }
    }

    /// 파이썬 형 이름(`type(x).__name__`)
    pub fn type_name(&self) -> &'static str {
        match self {
            Val::Null => "NoneType",
            Val::Bool(_) => "bool",
            Val::Int(_) => "int",
            Val::Float(_) => "float",
            Val::Str(_) => "str",
            Val::List(_) => "list",
            Val::Obj(_) => "dict",
        }
    }

    /// 파이썬 `str(x)`
    pub fn py_str(&self) -> String {
        match self {
            Val::Str(s) => s.clone(),
            other => other.py_repr(),
        }
    }

    /// 파이썬 `repr(x)`
    pub fn py_repr(&self) -> String {
        match self {
            Val::Null => "None".into(),
            Val::Bool(true) => "True".into(),
            Val::Bool(false) => "False".into(),
            Val::Int(s) => s.clone(),
            Val::Float(f) => py::float_repr(*f),
            Val::Str(s) => py::str_repr(s),
            Val::List(v) => format!(
                "[{}]",
                v.iter().map(Val::py_repr).collect::<Vec<_>>().join(", ")
            ),
            Val::Obj(v) => format!(
                "{{{}}}",
                v.iter()
                    .map(|(k, x)| format!("{}: {}", py::str_repr(k), x.py_repr()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    /// 파이썬 `json.dumps(x, ensure_ascii=False)`
    pub fn dumps(&self) -> String {
        let mut out = String::new();
        self.dump_into(&mut out);
        out
    }

    fn dump_into(&self, out: &mut String) {
        match self {
            Val::Null => out.push_str("null"),
            Val::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Val::Int(s) => out.push_str(s),
            Val::Float(f) => out.push_str(&if f.is_nan() {
                "NaN".to_string()
            } else if f.is_infinite() {
                if *f > 0.0 { "Infinity" } else { "-Infinity" }.to_string()
            } else {
                py::float_repr(*f)
            }),
            Val::Str(s) => dump_str(s, out),
            Val::List(v) => {
                out.push('[');
                for (i, x) in v.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    x.dump_into(out);
                }
                out.push(']');
            }
            Val::Obj(v) => {
                out.push('{');
                for (i, (k, x)) in v.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    dump_str(k, out);
                    out.push_str(": ");
                    x.dump_into(out);
                }
                out.push('}');
            }
        }
    }
}

/// 묶음 만들기 — `obj([("a", x), …])`
pub fn obj<const N: usize>(items: [(&str, Val); N]) -> Val {
    Val::Obj(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

pub fn s(x: &str) -> Val {
    Val::Str(x.to_string())
}

pub fn opt_s(x: Option<&str>) -> Val {
    x.map_or(Val::Null, s)
}

pub fn int(n: i64) -> Val {
    Val::Int(n.to_string())
}

fn dump_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// 파이썬 `json.loads(text)`
pub fn loads(text: &str) -> Result<Val, Error> {
    let p = Parser {
        s: text.chars().collect(),
        depth: Cell::new(0),
    };
    if text.chars().any(is_lone) {
        return Err(Error::Unsupported(
            "입력에 평면 16 사용자 영역 글자(표지와 겹친다)",
        ));
    }
    if text.starts_with('\u{feff}') {
        return Err(p.err("Unexpected UTF-8 BOM (decode using utf-8-sig)", 0));
    }
    let idx = p.ws(0);
    let (v, end) = match p.scan(idx) {
        Ok(x) => x,
        Err(Fail::Stop(i)) => return Err(p.err("Expecting value", i)),
        Err(Fail::Err(e)) => return Err(e),
    };
    let end = p.ws(end);
    if end != p.s.len() {
        return Err(p.err("Extra data", end));
    }
    Ok(v)
}

enum Fail {
    /// 파이썬 StopIteration(idx) — 위에서 'Expecting value' 가 된다
    Stop(usize),
    Err(Error),
}

struct Parser {
    s: Vec<char>,
    depth: Cell<usize>,
}

const MAX_DEPTH: usize = 1000;

impl Parser {
    fn ws(&self, mut i: usize) -> usize {
        while i < self.s.len() && matches!(self.s[i], ' ' | '\t' | '\n' | '\r') {
            i += 1;
        }
        i
    }

    /// `'%s: line %d column %d (char %d)'`
    fn err(&self, msg: &str, pos: usize) -> Error {
        let before = &self.s[..pos.min(self.s.len())];
        let lineno = before.iter().filter(|c| **c == '\n').count() + 1;
        let colno = match before.iter().rposition(|c| *c == '\n') {
            Some(nl) => pos - nl,
            None => pos + 1,
        };
        Error::Decode(format!("{msg}: line {lineno} column {colno} (char {pos})"))
    }

    fn at(&self, i: usize) -> Option<char> {
        self.s.get(i).copied()
    }

    fn starts(&self, i: usize, word: &str) -> bool {
        let w: Vec<char> = word.chars().collect();
        self.s.len() >= i + w.len() && self.s[i..i + w.len()] == w[..]
    }

    fn scan(&self, idx: usize) -> Result<(Val, usize), Fail> {
        let Some(c) = self.at(idx) else {
            return Err(Fail::Stop(idx));
        };
        match c {
            '"' => self.string(idx + 1).map(|(s, e)| (Val::Str(s), e)),
            '{' => self.nested(|p| p.object(idx + 1)),
            '[' => self.nested(|p| p.array(idx + 1)),
            'n' if self.starts(idx, "null") => Ok((Val::Null, idx + 4)),
            't' if self.starts(idx, "true") => Ok((Val::Bool(true), idx + 4)),
            'f' if self.starts(idx, "false") => Ok((Val::Bool(false), idx + 5)),
            'N' if self.starts(idx, "NaN") => Ok((Val::Float(f64::NAN), idx + 3)),
            'I' if self.starts(idx, "Infinity") => Ok((Val::Float(f64::INFINITY), idx + 8)),
            '-' if self.starts(idx, "-Infinity") => Ok((Val::Float(f64::NEG_INFINITY), idx + 9)),
            _ => self.number(idx),
        }
    }

    fn nested(
        &self,
        f: impl FnOnce(&Self) -> Result<(Val, usize), Fail>,
    ) -> Result<(Val, usize), Fail> {
        let d = self.depth.get();
        if d >= MAX_DEPTH {
            return Err(Fail::Err(Error::Unsupported("JSON 깊이 1000 넘음")));
        }
        self.depth.set(d + 1);
        let r = f(self);
        self.depth.set(d);
        r
    }

    fn number(&self, start: usize) -> Result<(Val, usize), Fail> {
        let n = self.s.len();
        let digit = |i: usize| self.at(i).is_some_and(|c| c.is_ascii_digit());
        let mut idx = start;
        if self.at(idx) == Some('-') {
            idx += 1;
            if idx >= n {
                return Err(Fail::Stop(start));
            }
        }
        match self.at(idx) {
            Some('1'..='9') => {
                idx += 1;
                while digit(idx) {
                    idx += 1;
                }
            }
            Some('0') => idx += 1,
            _ => return Err(Fail::Stop(start)),
        }
        let mut is_float = false;
        if idx + 1 < n && self.s[idx] == '.' && digit(idx + 1) {
            is_float = true;
            idx += 2;
            while digit(idx) {
                idx += 1;
            }
        }
        if idx + 1 < n && matches!(self.s[idx], 'e' | 'E') {
            let e_start = idx;
            idx += 1;
            if idx + 1 < n && matches!(self.s[idx], '-' | '+') {
                idx += 1;
            }
            while digit(idx) {
                idx += 1;
            }
            if digit(idx - 1) {
                is_float = true;
            } else {
                idx = e_start;
            }
        }
        let lit: String = self.s[start..idx].iter().collect();
        if is_float {
            let f: f64 = lit.parse().map_err(|_| Fail::Stop(start))?;
            Ok((Val::Float(f), idx))
        } else {
            let t = lit.trim_start_matches('-');
            let v = if t == "0" { "0".to_string() } else { lit };
            Ok((Val::Int(v), idx))
        }
    }

    fn object(&self, mut idx: usize) -> Result<(Val, usize), Fail> {
        let n = self.s.len();
        let mut items: Vec<(String, Val)> = Vec::new();
        idx = self.ws(idx);
        if idx >= n || self.s[idx] != '}' {
            loop {
                if idx >= n || self.s[idx] != '"' {
                    return Err(Fail::Err(
                        self.err("Expecting property name enclosed in double quotes", idx),
                    ));
                }
                let (key, next) = self.string(idx + 1)?;
                idx = self.ws(next);
                if idx >= n || self.s[idx] != ':' {
                    return Err(Fail::Err(self.err("Expecting ':' delimiter", idx)));
                }
                idx = self.ws(idx + 1);
                let (val, next) = self.scan(idx)?;
                match items.iter_mut().find(|(k, _)| *k == key) {
                    Some(slot) => slot.1 = val,
                    None => items.push((key, val)),
                }
                idx = self.ws(next);
                if idx < n && self.s[idx] == '}' {
                    break;
                }
                if idx >= n || self.s[idx] != ',' {
                    return Err(Fail::Err(self.err("Expecting ',' delimiter", idx)));
                }
                let comma = idx;
                idx = self.ws(idx + 1);
                if idx < n && self.s[idx] == '}' {
                    return Err(Fail::Err(
                        self.err("Illegal trailing comma before end of object", comma),
                    ));
                }
            }
        }
        Ok((Val::Obj(items), idx + 1))
    }

    fn array(&self, mut idx: usize) -> Result<(Val, usize), Fail> {
        let n = self.s.len();
        let mut items = Vec::new();
        idx = self.ws(idx);
        if idx >= n || self.s[idx] != ']' {
            loop {
                let (val, next) = self.scan(idx)?;
                items.push(val);
                idx = self.ws(next);
                if idx < n && self.s[idx] == ']' {
                    break;
                }
                if idx >= n || self.s[idx] != ',' {
                    return Err(Fail::Err(self.err("Expecting ',' delimiter", idx)));
                }
                let comma = idx;
                idx = self.ws(idx + 1);
                if idx < n && self.s[idx] == ']' {
                    return Err(Fail::Err(
                        self.err("Illegal trailing comma before end of array", comma),
                    ));
                }
            }
        }
        Ok((Val::List(items), idx + 1))
    }

    /// `scanstring(s, end, strict=True)` — end 는 여는 따옴표 다음
    fn string(&self, mut end: usize) -> Result<(String, usize), Fail> {
        let n = self.s.len();
        let begin = end - 1;
        let mut out = String::new();
        loop {
            let mut next = end;
            let mut c = '\0';
            while next < n {
                c = self.s[next];
                if c == '"' || c == '\\' {
                    break;
                }
                if (c as u32) <= 0x1f {
                    return Err(Fail::Err(self.err("Invalid control character at", next)));
                }
                next += 1;
            }
            if next >= n || !(c == '"' || c == '\\') {
                return Err(Fail::Err(
                    self.err("Unterminated string starting at", begin),
                ));
            }
            out.extend(&self.s[end..next]);
            next += 1;
            if c == '"' {
                return Ok((out, next));
            }
            if next == n {
                return Err(Fail::Err(
                    self.err("Unterminated string starting at", begin),
                ));
            }
            let e = self.s[next];
            if e != 'u' {
                end = next + 1;
                let ch = match e {
                    '"' => '"',
                    '\\' => '\\',
                    '/' => '/',
                    'b' => '\x08',
                    'f' => '\x0c',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    _ => return Err(Fail::Err(self.err("Invalid \\escape", end - 2))),
                };
                out.push(ch);
                continue;
            }
            next += 1;
            end = next + 4;
            if end >= n {
                return Err(Fail::Err(self.err("Invalid \\uXXXX escape", next - 1)));
            }
            let hex4 = |from: usize, end: usize| -> Result<u32, Fail> {
                let mut v = 0u32;
                for i in from..from + 4 {
                    let d = self.s[i]
                        .to_digit(16)
                        .ok_or_else(|| Fail::Err(self.err("Invalid \\uXXXX escape", end - 5)))?;
                    v = (v << 4) | d;
                }
                Ok(v)
            };
            let mut cp = hex4(next, end)?;
            next = end;
            if (0xd800..0xdc00).contains(&cp) && end + 6 < n {
                let mut nx = next;
                let b1 = self.s[nx] == '\\';
                nx += 1;
                let b2 = b1 && self.s[nx] == 'u';
                if b1 {
                    nx += 1;
                }
                if b2 {
                    end += 6;
                    let c2 = hex4(nx, end)?;
                    if (0xdc00..0xe000).contains(&c2) {
                        cp = 0x10000 + ((cp - 0xd800) << 10) + (c2 - 0xdc00);
                    } else {
                        end -= 6;
                    }
                }
            }
            match char::from_u32(cp) {
                Some(ch) => out.push(ch),
                None => {
                    // 짝 없는 서로게이트 — 표지 글자(평면 16 사용자 영역)로 담는다. 쓰기 전에 `has_lone` 으로 거른다
                    out.push(char::from_u32(LONE_BASE + (cp - 0xd800)).expect("평면 16"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(text: &str) -> String {
        match loads(text) {
            Err(Error::Decode(m)) => m,
            other => panic!("{text:?} → {other:?}"),
        }
    }

    #[test]
    fn errors_like_cpython() {
        // 파이썬 3.13 json.loads 의 str(e) 로 잰 글
        let cases = [
            ("", "Expecting value: line 1 column 1 (char 0)"),
            ("[", "Expecting value: line 1 column 2 (char 1)"),
            (
                "{",
                "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
            ),
            (
                "[1,]",
                "Illegal trailing comma before end of array: line 1 column 3 (char 2)",
            ),
            (
                "{\"a\":1,}",
                "Illegal trailing comma before end of object: line 1 column 7 (char 6)",
            ),
            (
                "[{\"a\": \"b",
                "Unterminated string starting at: line 1 column 8 (char 7)",
            ),
            ("[1 2]", "Expecting ',' delimiter: line 1 column 4 (char 3)"),
            (
                "{\"a\" 1}",
                "Expecting ':' delimiter: line 1 column 6 (char 5)",
            ),
            ("[1]x", "Extra data: line 1 column 4 (char 3)"),
            ("\n [\n  -", "Expecting value: line 3 column 3 (char 6)"),
            (
                "\"a\nb\"",
                "Invalid control character at: line 1 column 3 (char 2)",
            ),
            ("\"\\x\"", "Invalid \\escape: line 1 column 2 (char 1)"),
            (
                "\"\\u12\"",
                "Invalid \\uXXXX escape: line 1 column 3 (char 2)",
            ),
            (
                "\"\\u12x4\"",
                "Invalid \\uXXXX escape: line 1 column 3 (char 2)",
            ),
            (
                "[\"가나\", 1",
                "Expecting ',' delimiter: line 1 column 9 (char 8)",
            ),
        ];
        for (text, want) in cases {
            assert_eq!(msg(text), want, "{text:?}");
        }
    }

    #[test]
    fn values_like_cpython() {
        let v = loads(
            "{\"b\": [1, -0, 1.5e3, NaN, true, null, \"\\ud83d\\ude00\"], \"a\": 2, \"b\": 3}",
        )
        .expect("읽힌다");
        // 같은 이름은 처음 자리 · 마지막 값
        assert_eq!(v.dumps(), "{\"b\": 3, \"a\": 2}");
        let v = loads(
            "[1, -0, 1.5e3, 1E400, 0.1, \"\\ud83d\\ude00\\n\\u0001\", 12345678901234567890123]",
        )
        .expect("읽힌다");
        assert_eq!(
            v.dumps(),
            "[1, 0, 1500.0, Infinity, 0.1, \"😀\\n\\u0001\", 12345678901234567890123]"
        );
        assert_eq!(
            v.py_repr(),
            "[1, 0, 1500.0, inf, 0.1, '😀\\n\\x01', 12345678901234567890123]"
        );
        assert!(loads("\"\\ud800\"").expect("읽힌다").has_lone());
        assert!(
            !loads("{\"a\": \"\\ud800\", \"a\": 1}")
                .expect("읽힌다")
                .has_lone(),
            "덮어쓴 값"
        );
    }

    /// 파이썬이 만든 말뭉치(`GN_COLLECT_PYJSON` — 줄마다 JSON [입력, 결과], 결과는 dumps 글 또는 "ERR:" + str(e))와 견준다.
    #[test]
    fn corpus_like_cpython() {
        let Ok(path) = std::env::var("GN_COLLECT_PYJSON") else {
            return;
        };
        let text = std::fs::read_to_string(path).expect("말뭉치");
        let (mut n, mut skip) = (0, 0);
        for line in text.lines() {
            let Ok(Val::List(pair)) = loads(line) else {
                panic!("말뭉치 줄: {line}")
            };
            let (Val::Str(input), Val::Str(want)) = (&pair[0], &pair[1]) else {
                panic!("말뭉치 줄: {line}")
            };
            let got = match loads(input) {
                Ok(v) if v.has_lone() => {
                    skip += 1;
                    continue;
                }
                Ok(v) => v.dumps(),
                Err(Error::Decode(m)) => format!("ERR:{m}"),
                Err(Error::Unsupported(_)) => {
                    skip += 1;
                    continue;
                }
            };
            assert_eq!(&got, want, "입력 {input:?}");
            n += 1;
        }
        eprintln!("말뭉치 {n}건 같음, 건너뜀 {skip}");
    }
}
