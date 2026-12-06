//! 쿼리 읽기 — 파이썬 판(starlette)처럼 `+` 와 `%XX` 를 풀어 읽는다.
//! 파이썬 판과 다르게 읽힐 수 있는 것(같은 이름 둘 · UTF-8 아님 · 애매한 숫자)은 None — 파이썬 판으로 넘긴다.

use std::collections::HashMap;

/// `known` 이름만 골라 (이름 → 값). 같은 이름이 둘이거나 값이 UTF-8 이 아니면 None.
pub fn params<'a>(query: Option<&str>, known: &[&'a str]) -> Option<HashMap<&'a str, String>> {
    let mut out = HashMap::new();
    for (k, v) in form_urlencoded::parse(query.unwrap_or("").as_bytes()) {
        let Some(&name) = known.iter().find(|n| **n == k) else {
            continue;
        };
        if v.contains('\u{FFFD}') || out.insert(name, v.into_owned()).is_some() {
            return None;
        }
    }
    Some(out)
}

/// 정수 `lo..=hi` — 없으면 `default`. 앞의 0 · 부호 · 공백처럼 파이썬 판이 달리 읽을 수 있는 것은 None.
pub fn int(v: Option<&String>, default: i64, lo: i64, hi: i64) -> Option<i64> {
    let Some(v) = v else {
        return Some(default);
    };
    if v.is_empty() || v.len() > 4 || v.starts_with('0') || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse().ok().filter(|n| (lo..=hi).contains(n))
}

/// 참 · 거짓 — `1 · 0 · true · false` 만(그 밖은 파이썬 판이 판단한다).
pub fn flag(v: Option<&String>, default: bool) -> Option<bool> {
    match v.map(String::as_str) {
        None => Some(default),
        Some("1" | "true") => Some(true),
        Some("0" | "false") => Some(false),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{flag, int, params};

    #[test]
    fn parse() {
        let p = params(
            Some("hours=3&src=bangjae&x=%FF&sigun=%EC%B0%BD%EC%9B%90%2C+a"),
            &["hours", "src", "sigun"],
        )
        .unwrap();
        assert_eq!(p["hours"], "3");
        assert_eq!(p["sigun"], "창원, a");
        assert!(params(Some("hours=1&hours=2"), &["hours"]).is_none());
        assert!(params(Some("sigun=%FF"), &["sigun"]).is_none());
        assert!(params(None, &["hours"]).unwrap().is_empty());
        let s = |x: &str| Some(x.to_owned());
        assert_eq!(int(None, 12, 1, 192), Some(12));
        assert_eq!(int(s("192").as_ref(), 12, 1, 192), Some(192));
        for bad in ["0", "193", "", "012", "+1", "-1", " 1", "1.0", "a", "99999"] {
            assert_eq!(int(s(bad).as_ref(), 12, 1, 192), None, "{bad}");
        }
        assert_eq!(flag(s("0").as_ref(), true), Some(false));
        assert_eq!(flag(None, true), Some(true));
        assert_eq!(flag(s("yes").as_ref(), true), None);
    }
}
