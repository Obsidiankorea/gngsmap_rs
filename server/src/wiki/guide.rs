//! 산사태 단계별 '해야 할 일' — 위키 글에서만 읽는다(`GET /api/ai/landslide-guide`).
//!
//! 기준 · 절차 · 문구는 위키에만 있다는 원칙: 이 파일은 **글을 만들지 않고** 위키 표 · 목록을 찾아 옮길 뿐이다.
//! 글 · 절 · 표가 없으면 그 칸은 빈 목록(`found: false` 또는 `[]`)이고 화면이 '위키에 해당 단계 조치가 없다'고 적는다.
//! 읽는 글(이름으로 찾는다 — 폴더가 바뀌어도 된다):
//! - [[산사태 위기경보 4단계]] — 법령 표(단계 | 발령기준 | 조치기준)의 단계별 조치 · 발령기준의 시군 비율(15% · 30%)
//! - [[통제·대피 기준]] — 3대 유형 표의 산사태 열(통제 · 사전대피 · 긴급대피) · '실행 절차'
//! - [[산사태 주민 행동요령]] — 주의보 · 경보 '할 일' 표
//! - [[산사태·홍수 행동요령]] — '산사태 —' 로 시작하는 절의 목록 · 표
//! - [[산사태 예측정보와 토양함수지수]] — `- **주의보**: …` 꼴의 단계 뜻

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

pub const ALERT_PAGE: &str = "산사태 위기경보 4단계";
pub const EVAC_PAGE: &str = "통제·대피 기준";
pub const RESIDENT_PAGE: &str = "산사태 주민 행동요령";
pub const PHRASE_PAGE: &str = "산사태·홍수 행동요령";
pub const FOREST_PAGE: &str = "산사태 예측정보와 토양함수지수";

/// 산림청 예측정보의 종류 — 위기경보 발령기준의 '주의보 예측정보' · '경보 예측정보'
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pred {
    Watch,
    Warn,
}

impl Pred {
    pub fn name(self) -> &'static str {
        match self {
            Pred::Watch => "주의보",
            Pred::Warn => "경보",
        }
    }
}

/// 위기경보 한 단계 — 위키 법령 표 한 줄
#[derive(Clone, Debug, PartialEq)]
pub struct AlertRow {
    pub stage: String,
    pub criteria: String,
    pub actions: Vec<String>,
    /// 칸 앞의 굵은 머리(예: '주의·경계 공통') · '위와 같음' 표시
    pub note: Option<String>,
    /// 발령기준에 적힌 시군 비율(예: 주의보 예측정보 15% 이상) — 하나라도 넘으면 그 단계
    pub ratios: Vec<(Pred, u32)>,
}

// ── 마크다운 조각 ───────────────────────────────────────────────────

/// 머리말(`---` … `---`)을 뺀 몸
pub fn body(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---") else {
        return text;
    };
    match rest.find("\n---") {
        Some(i) => {
            let after = &rest[i + 4..];
            after.strip_prefix('\n').unwrap_or(after)
        }
        None => text,
    }
}

/// 보이는 글로 — `**` 빼기, `[[글#절|별칭]]` → 별칭(없으면 글 이름), 백틱 빼기, 공백 정리
pub fn clean(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("[[") {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 2..];
        match tail.find("]]") {
            Some(j) => {
                let link = &tail[..j];
                let shown = match link.split_once('|') {
                    Some((_, alias)) => alias,
                    None => link.split('#').next().unwrap_or(link),
                };
                out.push_str(shown);
                rest = &tail[j + 2..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    let out = out.replace("**", "").replace('`', "");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 표 하나 — 머리 줄과 몸 줄(구분 줄 `|---|` 은 뺀다). 칸은 원문 그대로(앞뒤 공백만 뺌)
#[derive(Debug)]
struct Table {
    head: Vec<String>,
    rows: Vec<Vec<String>>,
}

fn cells(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    // `\|` 와 `[[글|별칭]]` 안의 `|` 에서는 자르지 않는다(옵시디언 표)
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut link = 0usize;
    let mut it = t.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' if it.peek() == Some(&'|') => {
                it.next();
                cur.push('|');
            }
            '[' if it.peek() == Some(&'[') => {
                it.next();
                link += 1;
                cur.push_str("[[");
            }
            ']' if it.peek() == Some(&']') && link > 0 => {
                it.next();
                link -= 1;
                cur.push_str("]]");
            }
            '|' if link == 0 => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out.into_iter().map(|c| c.trim().to_owned()).collect()
}

fn is_rule_row(cs: &[String]) -> bool {
    !cs.is_empty()
        && cs.iter().all(|c| {
            let c = c.trim_matches(':');
            c.len() >= 2 && c.bytes().all(|b| b == b'-')
        })
}

fn tables(md: &str) -> Vec<Table> {
    let mut out = Vec::new();
    let mut cur: Vec<Vec<String>> = Vec::new();
    let flush = |cur: &mut Vec<Vec<String>>, out: &mut Vec<Table>| {
        if cur.len() >= 2 {
            let mut rows: Vec<Vec<String>> = std::mem::take(cur);
            let head = rows.remove(0);
            rows.retain(|r| !is_rule_row(r));
            out.push(Table { head, rows });
        }
        cur.clear();
    };
    for line in md.lines() {
        if line.trim_start().starts_with('|') {
            cur.push(cells(line));
        } else {
            flush(&mut cur, &mut out);
        }
    }
    flush(&mut cur, &mut out);
    out
}

/// 머리 칸 가운데 `want` 를 담은 첫 칸의 차례
fn col(t: &Table, want: &str) -> Option<usize> {
    t.head.iter().position(|h| clean(h).contains(want))
}

/// `#` 머리의 수준과 글
fn heading(line: &str) -> Option<(usize, &str)> {
    let n = line.bytes().take_while(|b| *b == b'#').count();
    (n > 0 && n <= 6 && line[n..].starts_with(' ')).then(|| (n, line[n..].trim()))
}

/// 머리 글이 `pred` 를 만족하는 절들 — (머리 글, 절 몸). 절은 같거나 높은 수준의 다음 머리까지
fn sections(md: &str, pred: impl Fn(&str) -> bool) -> Vec<(String, &str)> {
    let mut out = Vec::new();
    let lines: Vec<(usize, &str)> = md
        .lines()
        .scan(0usize, |at, l| {
            let start = *at;
            *at += l.len() + 1;
            Some((start, l))
        })
        .collect();
    for (k, (start, l)) in lines.iter().enumerate() {
        let Some((lv, h)) = heading(l) else {
            continue;
        };
        // 글 제목(`# `)은 절이 아니다
        if lv < 2 || !pred(&clean(h)) {
            continue;
        }
        let from = (start + l.len() + 1).min(md.len());
        let to = lines[k + 1..]
            .iter()
            .find(|(_, x)| heading(x).is_some_and(|(n, _)| n <= lv))
            .map_or(md.len(), |(s, _)| *s);
        out.push((clean(h), &md[from..to.max(from)]));
    }
    out
}

/// 글머리표 · 번호 목록의 줄(들여 쓴 줄 포함) — 보이는 글로
fn list_items(md: &str) -> Vec<String> {
    md.lines()
        .filter_map(|l| {
            let t = l.trim_start();
            let rest = if let Some(r) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
                r
            } else {
                let n = t.bytes().take_while(u8::is_ascii_digit).count();
                if n == 0 {
                    return None;
                }
                t[n..]
                    .strip_prefix(". ")
                    .or_else(|| t[n..].strip_prefix(") "))?
            };
            let c = clean(rest);
            (!c.is_empty()).then_some(c)
        })
        .collect()
}

/// 칸 안 여러 줄(`<br>`)
fn br_split(cell: &str) -> Vec<String> {
    cell.split("<br>")
        .flat_map(|x| x.split("<br/>"))
        .flat_map(|x| x.split("<br />"))
        .map(clean)
        .filter(|x| !x.is_empty())
        .collect()
}

/// 문장 나누기 — '. ' 뒤에서 자르고 끝 마침표는 둔다
fn sentences(s: &str) -> Vec<String> {
    let c = clean(s);
    let mut out = Vec::new();
    let mut rest = c.as_str();
    while let Some(i) = rest.find(". ") {
        out.push(rest[..=i].trim().to_owned());
        rest = &rest[i + 2..];
    }
    if !rest.trim().is_empty() {
        out.push(rest.trim().to_owned());
    }
    out.retain(|x| !x.is_empty());
    out
}

/// 쉼표 목록 — 괄호 안 쉼표에서는 자르지 않는다
fn comma_items(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for ch in s.chars() {
        match ch {
            '(' | '（' => depth += 1,
            ')' | '）' => depth -= 1,
            _ => {}
        }
        if ch == ',' && depth <= 0 {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    out.push(cur);
    out.into_iter()
        .map(|x| clean(&x))
        .filter(|x| !x.is_empty())
        .collect()
}

// ── 위기경보 ────────────────────────────────────────────────────────

/// 발령기준 글의 '주의보 예측정보 … 15%' · '경보 예측정보 … 30%'
pub fn ratios(criteria: &str) -> Vec<(Pred, u32)> {
    const KEY: &str = "예측정보";
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = criteria[from..].find(KEY) {
        let at = from + i;
        from = at + KEY.len();
        let before = criteria[..at].trim_end();
        let kind = if before.ends_with("주의보") {
            Pred::Watch
        } else if before.ends_with("경보") {
            Pred::Warn
        } else {
            continue;
        };
        // 뒤 스무 글자 안의 첫 '숫자 %'
        let tail: String = criteria[from..].chars().take(20).collect();
        let mut pct = None;
        for (k, _) in tail.char_indices() {
            let digits: String = tail[k..].chars().take_while(char::is_ascii_digit).collect();
            if digits.is_empty() || (k > 0 && tail[..k].ends_with(|c: char| c.is_ascii_digit())) {
                continue;
            }
            if tail[k + digits.len()..].trim_start().starts_with('%') {
                pct = digits.parse().ok();
                break;
            }
        }
        if let Some(p) = pct {
            out.push((kind, p));
        }
    }
    out
}

/// 조치기준 칸 — 앞의 굵은 머리(`**주의·경계 공통**(…): `)는 note 로, 나머지는 쉼표 목록
fn action_cell(raw: &str) -> (Option<String>, Vec<String>) {
    let t = raw.trim();
    if let Some(rest) = t.strip_prefix("**")
        && let Some(j) = rest.find("**")
    {
        let after = &rest[j + 2..];
        if let Some(k) = after.find(':')
            && !after[..k].contains("**")
        {
            let note = clean(&format!("{}{}", &rest[..j], &after[..k]));
            return (Some(note), comma_items(&after[k + 1..]));
        }
    }
    (None, comma_items(t))
}

fn same_as_above(cell: &str) -> bool {
    let c = clean(cell);
    let c = c.trim_matches(|ch| ch == '(' || ch == ')' || ch == ' ');
    c == "위와 같음" || c == "위와 같다" || c == "상동"
}

/// [[산사태 위기경보 4단계]] — 머리에 '단계' 와 '조치' 가 있는 첫 표
pub fn alert_rows(md: &str) -> Vec<AlertRow> {
    let Some(t) = tables(md)
        .into_iter()
        .find(|t| col(t, "단계").is_some() && col(t, "조치").is_some())
    else {
        return Vec::new();
    };
    let (Some(si), Some(ai)) = (col(&t, "단계"), col(&t, "조치")) else {
        return Vec::new();
    };
    let ci = t
        .head
        .iter()
        .enumerate()
        .position(|(i, h)| i != si && i != ai && clean(h).contains("기준"));
    let mut out: Vec<AlertRow> = Vec::new();
    for r in &t.rows {
        let Some(stage) = r.get(si).map(|s| clean(s)).filter(|s| !s.is_empty()) else {
            continue;
        };
        let criteria = ci
            .and_then(|i| r.get(i))
            .map(|c| clean(c))
            .unwrap_or_default();
        let raw = r.get(ai).map_or("", String::as_str);
        let (note, actions) = if same_as_above(raw) {
            let prev = out.last().map(|p| p.actions.clone()).unwrap_or_default();
            (Some(clean(raw)), prev)
        } else {
            action_cell(raw)
        };
        out.push(AlertRow {
            ratios: ratios(&criteria),
            stage,
            criteria,
            actions,
            note,
        });
    }
    out
}

// ── 통제 · 대피 ─────────────────────────────────────────────────────

/// [[통제·대피 기준]] — 머리에 '단계' 와 '산사태' 가 있는 첫 표의 (단계, 산사태 칸 줄들)
pub fn evac_rows(md: &str) -> Vec<(String, Vec<String>)> {
    let Some(t) = tables(md)
        .into_iter()
        .find(|t| col(t, "단계").is_some() && col(t, "산사태").is_some())
    else {
        return Vec::new();
    };
    let (Some(si), Some(li)) = (col(&t, "단계"), col(&t, "산사태")) else {
        return Vec::new();
    };
    t.rows
        .iter()
        .filter_map(|r| {
            let stage = clean(r.get(si)?);
            (!stage.is_empty()).then(|| (stage, r.get(li).map(|c| br_split(c)).unwrap_or_default()))
        })
        .collect()
}

/// 머리에 `key` 가 든 첫 절의 목록
fn section_items(md: &str, key: &str) -> Vec<String> {
    sections(md, |h| h.contains(key))
        .into_iter()
        .next()
        .map(|(_, s)| list_items(s))
        .unwrap_or_default()
}

// ── 주민 행동요령 ───────────────────────────────────────────────────

/// [[산사태 주민 행동요령]] — 머리에 '단계' 와 '할 일' 이 있는 첫 표의 (단계, 문장들)
pub fn resident_rows(md: &str) -> Vec<(String, Vec<String>)> {
    let Some(t) = tables(md)
        .into_iter()
        .find(|t| col(t, "단계").is_some() && col(t, "할 일").is_some())
    else {
        return Vec::new();
    };
    let (Some(si), Some(ai)) = (col(&t, "단계"), col(&t, "할 일")) else {
        return Vec::new();
    };
    t.rows
        .iter()
        .filter_map(|r| {
            let stage = clean(r.get(si)?);
            (!stage.is_empty())
                .then(|| (stage, r.get(ai).map(|c| sentences(c)).unwrap_or_default()))
        })
        .collect()
}

/// [[산사태·홍수 행동요령]] — 머리가 '산사태' 로 시작하는 절마다 목록 + 표(첫 칸 — 둘째 칸)
pub fn phrase_sections(md: &str) -> Vec<(String, Vec<String>)> {
    sections(md, |h| h.starts_with("산사태"))
        .into_iter()
        .map(|(h, s)| {
            let mut items = list_items(s);
            for t in tables(s) {
                for r in &t.rows {
                    let a = r.first().map(|x| clean(x)).unwrap_or_default();
                    let b = r.get(1).map(|x| clean(x)).unwrap_or_default();
                    if !a.is_empty() || !b.is_empty() {
                        items.push(if b.is_empty() {
                            a
                        } else {
                            format!("{a} — {b}")
                        });
                    }
                }
            }
            (h, items)
        })
        .filter(|(_, items)| !items.is_empty())
        .collect()
}

/// [[산사태 예측정보와 토양함수지수]] — `- **주의보**: …` 꼴 줄(처음 나온 것)
pub fn forest_meanings(md: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for l in md.lines() {
        let Some(rest) = l.trim_start().strip_prefix("- **") else {
            continue;
        };
        let Some(j) = rest.find("**") else {
            continue;
        };
        let name = rest[..j].trim();
        let Some(text) = rest[j + 2..].trim_start().strip_prefix(':') else {
            continue;
        };
        if ["주의보", "예비경보", "경보"].contains(&name) && !out.iter().any(|(n, _)| n == name)
        {
            out.push((name.to_owned(), clean(text)));
        }
    }
    out
}

// ── 글 찾기 · 묶기 ──────────────────────────────────────────────────

/// 이름마다 위키 글 몸(머리말 뺀 것). 없음 · 둘 이상(파이썬 판과 다를 수 있음) · 못 읽음은 None
pub fn read_pages(root: &Path, names: &[&str]) -> Vec<Option<String>> {
    let paths: Vec<Option<PathBuf>> = super::page_paths(root, names);
    paths
        .into_iter()
        .map(|p| {
            let t = super::read_text(&p?)?;
            Some(body(&t).to_owned())
        })
        .collect()
}

/// 위기경보 표만(판정이 시군 비율을 셀 때)
pub fn alert_rows_at(root: &Path) -> Option<Vec<AlertRow>> {
    let md = read_pages(root, &[ALERT_PAGE]).pop().flatten()?;
    Some(alert_rows(&md))
}

/// 다섯 글을 읽은 몸(차례: 위기경보 · 통제대피 · 주민 · 문안 · 예측정보)으로 답 묶음
pub fn guide_json(pages: &[Option<String>]) -> Value {
    let get = |i: usize| pages.get(i).and_then(Option::as_deref);
    let alert = get(0).map(alert_rows).unwrap_or_default();
    let evac = get(1).map(evac_rows).unwrap_or_default();
    let proc_ = get(1)
        .map(|m| section_items(m, "실행 절차"))
        .unwrap_or_default();
    let res = get(2).map(resident_rows).unwrap_or_default();
    let phr = get(3).map(phrase_sections).unwrap_or_default();
    let fm = get(4).map(forest_meanings).unwrap_or_default();
    json!({
        "alert": {
            "page": ALERT_PAGE, "found": get(0).is_some(),
            "stages": alert.iter().map(|r| json!({
                "stage": r.stage, "criteria": r.criteria, "actions": r.actions, "note": r.note,
                "ratios": r.ratios.iter().map(|(k, p)| json!({"kind": k.name(), "pct": p})).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        },
        "evac": {
            "page": EVAC_PAGE, "found": get(1).is_some(),
            "stages": evac.iter().map(|(s, c)| json!({"stage": s, "criteria": c})).collect::<Vec<_>>(),
            "procedure": proc_,
        },
        "resident": {
            "page": RESIDENT_PAGE, "found": get(2).is_some(),
            "stages": res.iter().map(|(s, a)| json!({"stage": s, "actions": a})).collect::<Vec<_>>(),
        },
        "phrases": {
            "page": PHRASE_PAGE, "found": get(3).is_some(),
            "sections": phr.iter().map(|(h, i)| json!({"heading": h, "items": i})).collect::<Vec<_>>(),
        },
        "forest": {
            "page": FOREST_PAGE, "found": get(4).is_some(),
            "stages": fm.iter().map(|(s, m)| json!({"stage": s, "meaning": m})).collect::<Vec<_>>(),
        },
    })
}

pub fn guide(root: &Path) -> Value {
    let pages = read_pages(
        root,
        &[
            ALERT_PAGE,
            EVAC_PAGE,
            RESIDENT_PAGE,
            PHRASE_PAGE,
            FOREST_PAGE,
        ],
    );
    guide_json(&pages)
}

#[cfg(test)]
mod tests;
