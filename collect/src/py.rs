//! 파이썬 글 · 숫자 다루기를 그대로 — `str.strip/split/splitlines`, `bytes.splitlines/lstrip`, `float(s)`, `repr(float)`,
//! `int(x)`. 기상청 글을 파이썬 판과 같게 자르려면 이 자리들이 바이트까지 같아야 한다.

/// 파이썬 `str.isspace()` 의 글자 — 유니코드 White_Space 에 \x1c~\x1f(정보 구분자)를 더한 것.
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// `s.strip()`
pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `s.split()`(인자 없이)
pub fn split_ws(s: &str) -> Vec<&str> {
    s.split(is_space).filter(|t| !t.is_empty()).collect()
}

/// `s.splitlines()` — \n · \r · \r\n · \v · \f · \x1c · \x1d · \x1e · \x85 · U+2028 · U+2029 에서 끊는다. 끝 줄바꿈 뒤 빈 줄은 없다.
pub fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let brk = matches!(
            c,
            '\n' | '\r'
                | '\x0b'
                | '\x0c'
                | '\x1c'
                | '\x1d'
                | '\x1e'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if brk {
            out.push(&s[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r' && matches!(it.peek(), Some((_, '\n'))) {
                it.next();
                end += 1;
            }
            start = end;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// `b.splitlines()`(bytes) — \n · \r · \r\n 만.
pub fn bsplitlines(b: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < b.len() {
        match b[i] {
            b'\n' => {
                out.push(&b[start..i]);
                start = i + 1;
            }
            b'\r' => {
                out.push(&b[start..i]);
                if b.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if start < b.len() {
        out.push(&b[start..]);
    }
    out
}

/// `b.lstrip()`(bytes) — ASCII 공백 \t \n \v \f \r 와 빈칸.
pub fn blstrip(b: &[u8]) -> &[u8] {
    let n = b
        .iter()
        .take_while(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c))
        .count();
    &b[n..]
}

/// 파이썬 `None if f <= floor else f` 에서 값이 남는가 — NaN 은 비교가 다 거짓이라 **남는다**.
pub fn above(f: f64, floor: f64) -> bool {
    !matches!(
        f.partial_cmp(&floor),
        Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
    )
}

/// 앞 n 글자(코드 포인트) — 파이썬 `s[:n]`.
pub fn head(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// 글자 수(코드 포인트) — 파이썬 `len(s)`.
pub fn len(s: &str) -> usize {
    s.chars().count()
}

/// 파이썬 `s[a:]`(코드 포인트, a ≥ 0)
pub fn from(s: &str, a: usize) -> &str {
    match s.char_indices().nth(a) {
        Some((i, _)) => &s[i..],
        None => "",
    }
}

/// 파이썬 `s[a:b]`(코드 포인트, 0 ≤ a ≤ b)
pub fn slice(s: &str, a: usize, b: usize) -> &str {
    head(from(s, a), b.saturating_sub(a))
}

/// `float()` · `int()` 가 떼는 공백 — ASCII 는 \t \n \v \f \r 빈칸만(\x1c~\x1f 는 안 뗀다), 그 밖은 유니코드 공백.
fn num_strip(s: &str) -> &str {
    s.trim_matches(|c: char| {
        if c.is_ascii() {
            matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')
        } else {
            c.is_whitespace()
        }
    })
}

/// 파이썬 `float(s)` — 앞뒤 공백, 숫자 사이 밑줄, inf · infinity · nan(대소문자 무관)을 받는다. 못 읽으면 None(ValueError).
/// ⚠️ 유니코드 숫자(전각 · 아랍 숫자)는 받지 않는다 — 파이썬은 받는다(기상청 글에는 없다).
pub fn float(s: &str) -> Option<f64> {
    let t = num_strip(s);
    if t.is_empty() || !t.is_ascii() {
        return None;
    }
    let b = t.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        if c == b'_' {
            let ok = i > 0
                && b[i - 1].is_ascii_digit()
                && b.get(i + 1).is_some_and(|n| n.is_ascii_digit());
            if !ok {
                return None;
            }
        }
    }
    let clean: String = t.chars().filter(|&c| c != '_').collect();
    let body = clean.trim_start_matches(['+', '-']);
    if clean.len() - body.len() > 1 {
        return None;
    }
    let low = body.to_ascii_lowercase();
    if low == "inf" || low == "infinity" || low == "nan" {
        return clean.parse().ok();
    }
    // 러스트가 받는데 파이썬이 안 받는 꼴은 없다(숫자 · 점 · e 만 남았다) — 그래도 글자를 한 번 더 본다
    if !body
        .bytes()
        .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E' | b'+' | b'-'))
    {
        return None;
    }
    clean.parse().ok()
}

/// 파이썬 `repr(float)` / `str(float)` — 가장 짧은 되돌림 자릿수, 10^16 이상 · 10^-4 미만이면 지수(`1e+16`, `1e-05`).
pub fn float_repr(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.into();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    // 러스트 `{:e}` 는 가장 짧은 되돌림 자릿수를 준다: "1.2345e6"
    let e = format!("{:e}", x.abs());
    let (mant, exp) = e.split_once('e').expect("{:e} 에는 e 가 있다");
    let exp: i32 = exp.parse().expect("지수는 정수");
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let sign = if x < 0.0 { "-" } else { "" };
    let decpt = exp + 1; // 소수점 앞 자릿수
    let out = if !(-4 < decpt && decpt <= 16) {
        let rest = &digits[1..];
        let m = if rest.is_empty() {
            digits[..1].to_string()
        } else {
            format!("{}.{}", &digits[..1], rest)
        };
        format!("{m}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs())
    } else if decpt <= 0 {
        format!("0.{}{}", "0".repeat((-decpt) as usize), digits)
    } else if decpt as usize >= digits.len() {
        format!("{}{}.0", digits, "0".repeat(decpt as usize - digits.len()))
    } else {
        format!(
            "{}.{}",
            &digits[..decpt as usize],
            &digits[decpt as usize..]
        )
    };
    format!("{sign}{out}")
}

/// 파이썬 `repr(str)` — 따옴표 고르기와 흔한 이스케이프. ⚠️ 출력 가능 여부(isprintable)는 근사(제어 · 서식 · 줄/문단 구분 · 공백류).
pub fn str_repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c if !printable(c) => {
                let n = c as u32;
                if n < 0x100 {
                    out.push_str(&format!("\\x{n:02x}"));
                } else if n < 0x10000 {
                    out.push_str(&format!("\\u{n:04x}"));
                } else {
                    out.push_str(&format!("\\U{n:08x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

fn printable(c: char) -> bool {
    if c == ' ' {
        return true;
    }
    !(c.is_control()
        || is_space(c)
        || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{feff}')
        || ('\u{e000}'..='\u{f8ff}').contains(&c))
}

/// 파이썬 `int(s)`(글, 10진) — 앞뒤 공백, 부호 하나, 숫자 사이 밑줄. i64 를 넘으면 None 으로 본다(파이썬은 큰 정수).
pub fn int_str(s: &str) -> Option<i64> {
    let t = num_strip(s);
    let (neg, body) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    if body.is_empty() || body.starts_with('_') || body.ends_with('_') || body.contains("__") {
        return None;
    }
    if !body.bytes().all(|c| c.is_ascii_digit() || c == b'_') {
        return None;
    }
    let digits: String = body.chars().filter(|c| *c != '_').collect();
    let v: i64 = digits.parse().ok()?;
    Some(if neg { -v } else { v })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_like_python() {
        // 파이썬 3.13 float() 로 잰 값(None = ValueError)
        let cases: [(&str, Option<f64>); 18] = [
            ("1.5", Some(1.5)),
            (" -9.0 ", Some(-9.0)),
            ("1_0", Some(10.0)),
            ("1__0", None),
            ("_1", None),
            ("1_", None),
            ("1e1_0", Some(1e10)),
            ("1.", Some(1.0)),
            (".5", Some(0.5)),
            ("-.5e-3", Some(-0.0005)),
            ("+-1", None),
            ("e5", None),
            ("", None),
            ("-", None),
            ("1,5", None),
            ("0x10", None),
            ("INF", Some(f64::INFINITY)),
            ("-Infinity", Some(f64::NEG_INFINITY)),
        ];
        for (s, want) in cases {
            assert_eq!(float(s), want, "{s:?}");
        }
        assert!(float("nan").is_some_and(f64::is_nan));
        assert_eq!(
            float("\x1c3\x1f"),
            None,
            "float() 는 \\x1c~\\x1f 를 떼지 않는다"
        );
        assert_eq!(float("\u{3000}+inf\u{a0}"), Some(f64::INFINITY));
    }

    #[test]
    fn repr_like_python() {
        // 파이썬 3.13 repr(float) 로 잰 글
        let cases = [
            (1.0, "1.0"),
            (0.1, "0.1"),
            (-0.0, "-0.0"),
            (1e16, "1e+16"),
            (1e15, "1000000000000000.0"),
            (123456789012345680.0, "1.2345678901234568e+17"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (1.5e-7, "1.5e-07"),
            (2.5e100, "2.5e+100"),
            (202612031400.0, "202612031400.0"),
            (-12.25, "-12.25"),
            (f64::INFINITY, "inf"),
        ];
        for (x, want) in cases {
            assert_eq!(float_repr(x), want, "{x:e}");
        }
    }

    #[test]
    fn lines_and_words_like_python() {
        assert_eq!(
            splitlines("a\r\nb\rc\nd\x0be\x1cf\u{2028}g\n"),
            ["a", "b", "c", "d", "e", "f", "g"]
        );
        assert_eq!(splitlines("\n\nx"), ["", "", "x"]);
        assert_eq!(splitlines(""), Vec::<&str>::new());
        assert_eq!(bsplitlines(b"a\r\n\x0bb\rc"), [&b"a"[..], b"\x0bb", b"c"]);
        assert_eq!(split_ws(" a\t b\x1fc\u{3000}d "), ["a", "b", "c", "d"]);
        assert_eq!(strip("\x1e x \u{a0}"), "x");
        assert_eq!(blstrip(b"\x0c\x0b [1]"), b"[1]");
    }

    #[test]
    fn int_and_repr_like_python() {
        assert_eq!(int_str(" 30 "), Some(30));
        assert_eq!(int_str("-0_1"), Some(-1));
        assert_eq!(int_str("1.5"), None);
        assert_eq!(int_str("+"), None);
        assert_eq!(str_repr("a'b"), "\"a'b\"");
        assert_eq!(str_repr("a'b\""), "'a\\'b\"'");
        assert_eq!(str_repr("가\n\x00"), "'가\\n\\x00'");
    }

    #[test]
    fn slices_by_code_point() {
        assert_eq!(head("합천중부", 2), "합천");
        assert_eq!(from("하동군북부", 3), "북부");
        assert_eq!(slice("202612031400", 8, 10), "14");
        assert_eq!(len("거창남부"), 4);
    }
}
