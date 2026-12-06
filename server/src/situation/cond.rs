//! 지구 원문 대피기준 읽기 — 파이썬 판 ai.conditions · site_groups · site_prog 그대로.
//!
//! 파이썬 정규식 `_COND` · `_COND_H` 에는 앞뒤 보기(`(?<![가-힣])` · `(?!\s*\d+\s*h)` · `(?![a-z])`)가 있는데 Rust 정규식(regex-automata)에는 없다.
//! 그래서 앞뒤 보기를 뺀 식으로 가장 왼쪽 맞음을 찾고, 앞뒤 보기를 손으로 확인해 아니면 **그 시작 자리 다음 글자부터** 다시 찾는다.
//! 한 시작 자리에서 숫자(㎜ 앞)의 자리는 하나로 정해지므로(앞의 말 묶음은 숫자를 먹지 않는다) 파이썬 되짚기가 다른 갈래로 맞을 길은 없다 —
//! 앞뒤 보기가 틀리면 파이썬도 그 자리를 버린다.
//! `\s` 는 파이썬 `str.isspace` 글자 그대로 적었고, `\d` 는 ASCII 숫자만 적었다 — ASCII 가 아닌 숫자 글자가 든 기준은 None(넘김).

use std::sync::LazyLock;

use regex_automata::{Input, meta::Regex, util::captures::Captures};
use serde_json::{Value, json};

use super::num::Num;

/// 파이썬 `\s`(str) — ASCII 공백 · \x1c–\x1f · 유니코드 공백 19자
const S: &str = r"[\t\n\x0B\x0C\r\x1C-\x20\x{85}\x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}]";

static COND: LazyLock<Regex> = LazyLock::new(|| {
    let p = r"(?:([0-9]+)S*시간당?S*(?:기준S*)?(?:누적S*)?|(일)S*(?:누적S*)?강[우수]량?|((?:누적|연속)S*(?:강[우수]량?)?|강[우수]량)|(시간당|시우량|시간S*강[우수]량?))이?S*(?:최고S*|최대S*)?(?:강[우수]량?이?S*)?([0-9]+(?:\.[0-9]+)?)S*(?:mm|㎜)";
    Regex::new(&p.replace('S', S)).expect("COND 정규식")
});

static COND_H: LazyLock<Regex> = LazyLock::new(|| {
    let p = r"(?i)([0-9]+(?:\.[0-9]+)?)S*(?:mm|㎜)S*/?S*h";
    Regex::new(&p.replace('S', S)).expect("COND_H 정규식")
});

fn is_space(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0B' | '\x0C' | '\r' | '\x1C'..='\x20' | '\u{85}' | '\u{A0}' | '\u{1680}'
        | '\u{2000}'..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}')
}

/// 파이썬 `(?!\s*\d+\s*h)` 가 막는 꼴인가(뒤 글)
fn hours_after(rest: &str) -> bool {
    let t = rest.trim_start_matches(is_space);
    let d = t.trim_start_matches(|c: char| c.is_ascii_digit());
    d.len() < t.len() && d.trim_start_matches(is_space).starts_with('h')
}

/// 파이썬 re.I `[a-z]` — ASCII 글자와 İ ı ſ K
fn letter_ci(c: char) -> bool {
    c.is_ascii_alphabetic() || matches!(c, '\u{130}' | '\u{131}' | '\u{17F}' | '\u{212A}')
}

/// 앞뒤 보기를 손으로 확인하는 findall — `ok(text, caps)` 가 거짓이면 그 시작 다음 글자부터 다시.
fn findall(
    re: &Regex,
    text: &str,
    ok: impl Fn(&str, &Captures) -> bool,
) -> Vec<Vec<Option<String>>> {
    let mut caps = re.create_captures();
    let mut out = Vec::new();
    let mut at = 0;
    while at <= text.len() {
        re.search_captures(&Input::new(text).span(at..text.len()), &mut caps);
        let Some(m) = caps.get_match() else { break };
        if ok(text, &caps) {
            out.push(
                (1..caps.group_len())
                    .map(|i| caps.get_group(i).map(|s| text[s.range()].to_owned()))
                    .collect(),
            );
            at = m.end().max(m.start() + 1);
        } else {
            at = m.start() + text[m.start()..].chars().next().map_or(1, char::len_utf8);
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cond {
    pub win: usize,
    pub mm: f64,
    pub label: String,
}

/// 파이썬 판 ai.conditions. ASCII 가 아닌 숫자 글자가 있으면 None(파이썬 `\d` · `int()` 가 읽을 수 있다 — 짐작하지 않는다).
pub fn conditions(text: &str) -> Option<Vec<Cond>> {
    if text.chars().any(|c| !c.is_ascii() && c.is_numeric()) {
        return None;
    }
    let mut out = Vec::new();
    let found = findall(&COND, text, |t, caps| {
        let m = caps.get_match().expect("맞음");
        // (?<![가-힣])강[우수]량 — 셋째 묶음이 '강' 으로 시작하면 그 갈래
        if let Some(g) = caps.get_group(3)
            && t[g.range()].starts_with('강')
            && t[..m.start()]
                .chars()
                .next_back()
                .is_some_and(|c| ('가'..='힣').contains(&c))
        {
            return false;
        }
        !hours_after(&t[m.end()..])
    });
    for g in found {
        let get = |i: usize| g[i].as_deref().unwrap_or("");
        let (h, day, acc, mm) = (get(0), get(1), get(2), get(4));
        let (win, lab) = if !h.is_empty() {
            // int(h) — 너무 큰 수는 창에 없다
            let w = h
                .trim_start_matches('0')
                .parse::<usize>()
                .ok()
                .or(h.chars().all(|c| c == '0').then_some(0));
            (w, format!("{h}시간"))
        } else if !day.is_empty() {
            (Some(24), "일강우(24시간으로)".to_owned())
        } else if !acc.is_empty() {
            let lab = if acc.starts_with("연속") {
                "연속(48시간으로)"
            } else {
                "누적(48시간으로)"
            };
            (Some(48), lab.to_owned())
        } else {
            (Some(1), "시간당".to_owned())
        };
        if let Some(win) = win.filter(|w| super::WINDOWS.contains(w)) {
            out.push(Cond {
                win,
                mm: mm.parse().ok()?,
                label: lab,
            });
        }
    }
    let found = findall(&COND_H, text, |t, caps| {
        let m = caps.get_match().expect("맞음");
        !t[m.end()..].chars().next().is_some_and(letter_ci)
    });
    for g in found {
        let mm: f64 = g[0].as_deref()?.parse().ok()?;
        if !out.iter().any(|c| c.win == 1 && c.mm == mm) {
            out.push(Cond {
                win: 1,
                mm,
                label: "시간당".to_owned(),
            });
        }
    }
    Some(out)
}

/// 파이썬 `_OR_CUT.split` — '또는' · 글머리표 · 쉼표 · 줄바꿈
fn or_cut(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut from, mut i) = (0, 0);
    while i < text.len() {
        let rest = &text[i..];
        let cut = if rest.starts_with("또는") {
            "또는".len()
        } else {
            let c = rest.chars().next().expect("글자");
            if matches!(c, '•' | '‧' | '·' | '∙' | 'ㆍ' | '*' | '※' | '\n' | ',') {
                c.len_utf8()
            } else {
                0
            }
        };
        if cut > 0 {
            out.push(&text[from..i]);
            i += cut;
            from = i;
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    out.push(&text[from..]);
    out
}

const AND_IN: [&str; 6] = ["&", "＆", "이면서", "이고", "동시", "그리고"];

/// 파이썬 판 ai.site_groups
pub fn site_groups(text: &str) -> Option<Vec<Vec<Cond>>> {
    let both = text.contains("누적") && text.contains("연속");
    let mut out = Vec::new();
    for cl in or_cut(text) {
        if cl.contains("취약시간") {
            continue;
        }
        let cs: Vec<Cond> = conditions(cl)?
            .into_iter()
            .filter(|c| !(both && c.label.starts_with("연속")))
            .collect();
        if cs.is_empty() {
            continue;
        }
        if AND_IN.iter().any(|w| cl.contains(w)) && cs.len() > 1 {
            out.push(cs);
        } else {
            out.extend(cs.into_iter().map(|c| vec![c]));
        }
    }
    Some(out)
}

/// 파이썬 판 ai.site_prog — (조건마다 {win, mm, label, now, pct}, 기준 전체 %)
pub fn site_prog(
    rule: &str,
    get: impl Fn(usize) -> Option<Num>,
) -> Option<(Vec<Value>, Option<i64>)> {
    let mut prog = Vec::new();
    let mut best: Option<i64> = None;
    for g in site_groups(rule)? {
        let mut low: Option<i64> = None;
        for c in &g {
            let now = get(c.win);
            let pct = match now {
                None => None,
                Some(v) => Some(Num::F(v.f() / c.mm * 100.0).round0()?),
            };
            let label = if g.len() > 1 {
                format!("{}(함께)", c.label)
            } else {
                c.label.clone()
            };
            prog.push(json!({"win": c.win, "mm": c.mm, "label": label, "now": now.map(Num::json), "pct": pct}));
            let p = pct.unwrap_or(0);
            low = Some(low.map_or(p, |l| l.min(p)));
        }
        best = Some(best.unwrap_or(0).max(low.unwrap_or(0)));
    }
    Some((prog, best))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(win: usize, mm: f64, label: &str) -> Cond {
        Cond {
            win,
            mm,
            label: label.into(),
        }
    }

    #[test]
    fn reads_like_python() {
        assert_eq!(
            conditions("시간당 최고 30mm").unwrap(),
            vec![c(1, 30.0, "시간당")]
        );
        assert_eq!(
            conditions("3시간 강우량 90mm").unwrap(),
            vec![c(3, 90.0, "3시간")]
        );
        assert_eq!(
            conditions("연속강우량 200㎜").unwrap(),
            vec![c(48, 200.0, "연속(48시간으로)")]
        );
        // 한글 뒤 '강우량' 은 누적으로 읽지 않는다
        assert_eq!(
            conditions("일강우량 100mm").unwrap(),
            vec![c(24, 100.0, "일강우(24시간으로)")]
        );
        assert_eq!(conditions("누적강우 250mm 3h").unwrap(), vec![]);
        assert_eq!(conditions("45mm h").unwrap(), vec![c(1, 45.0, "시간당")]);
        assert_eq!(conditions("55mm/hr").unwrap(), vec![]);
        assert!(conditions("٣시간 90mm").is_none());
    }

    #[test]
    fn groups() {
        let g = site_groups("12시간 80mm 이고 24시간 110mm 또는 시간당 30mm").unwrap();
        assert_eq!(
            g,
            vec![
                vec![c(12, 80.0, "12시간"), c(24, 110.0, "24시간")],
                vec![c(1, 30.0, "시간당")]
            ]
        );
        assert_eq!(or_cut("a또는b·c"), vec!["a", "b", "c"]);
    }

    /// 파이썬 판 ai.conditions · site_groups 로 잰 1553가지(cond_truth.py) — ASCII 가 아닌 숫자가 든 글은 넘김(None)만 확인
    #[test]
    fn same_as_python_cases() {
        let cases: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("cond_cases.json")).unwrap();
        let js = |cs: &[Cond]| -> serde_json::Value {
            cs.iter()
                .map(|c| json!({"win": c.win, "mm": c.mm, "label": c.label}))
                .collect()
        };
        let (mut same, mut pass) = (0, 0);
        for c in &cases {
            let text = c["text"].as_str().unwrap();
            match (conditions(text), site_groups(text)) {
                (Some(cs), Some(gs)) => {
                    assert_eq!(js(&cs), c["conds"], "conditions {text:?}");
                    let g: serde_json::Value = gs.iter().map(|g| js(g)).collect();
                    assert_eq!(g, c["groups"], "site_groups {text:?}");
                    same += 1;
                }
                _ => {
                    assert!(
                        text.chars().any(|ch| !ch.is_ascii() && ch.is_numeric()),
                        "{text:?}"
                    );
                    pass += 1;
                }
            }
        }
        assert_eq!(same + pass, cases.len());
        assert!(same > 1500, "{same}");
    }
}
