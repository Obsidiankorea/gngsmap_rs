//! 상황판단회의 '과거사례'(파이썬 판 meeting.past_lines) — 특보 시군마다 피해액 큰 A 등급 사건 1~2개(종류가 맞는 사건 먼저).
//!
//! 위키 CSV 둘(`data/경남 풍수해 사건 이력.csv` · `data/경남 풍수해 사건×시군 피해.csv`)만 읽는다 — 파이썬 판은 부를 때마다 읽고
//! 기억하지 않는다. 위키 스위치(GN_AI_WIKI)가 켜졌고 파이썬 판이 같은 폴더를 읽을 때(설정 `ai_wiki` 빈 값)만 부른다.
//! 파이썬 판이 예외를 낼 모양(빠진 칸 · 못 읽는 글)이나 `float()` 이 달리 읽을 수 있는 숫자 글(공백 · 지수 · 밑줄 · nan · 유니코드 숫자)은 None.

use std::path::Path;

use chrono::{DateTime, Local};

use crate::{cpyjson::Val, meeting::fmt_g, wiki::rules::csv_records};

/// 파이썬 `_csv` 필드 한도(131072) — 이만큼이면 넘긴다
const FIELD_LIMIT: usize = 131_072;

/// csv.DictReader 한 줄 — 이름 → 값(None = 짧은 줄의 restval). 없는 이름은 바깥 None(KeyError · .get 의 None 은 부르는 쪽이 가른다).
struct Rows {
    fields: Vec<String>,
    rows: Vec<Vec<String>>,
}

impl Rows {
    /// `r.get(name)` — 이름이 없거나 줄 밖이면 None
    fn get<'a>(&self, row: &'a [String], name: &str) -> Option<&'a str> {
        let p = self.fields.iter().rposition(|f| f == name)?;
        row.get(p).map(String::as_str)
    }

    /// `r[name]` — 이름이 없으면 Err(KeyError), 줄 밖이면 Ok(None)
    fn index<'a>(&self, row: &'a [String], name: &str) -> Result<Option<&'a str>, ()> {
        let p = self.fields.iter().rposition(|f| f == name).ok_or(())?;
        Ok(row.get(p).map(String::as_str))
    }
}

/// `_csv(name)` — 없거나 폴더면 빈 것(OSError), UTF-8 아님 · NUL · 필드 한도 · 그 밖의 읽기 오류는 None(넘김).
fn read(path: &Path) -> Option<Rows> {
    let raw = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(21) => {
            return Some(Rows {
                fields: Vec::new(),
                rows: Vec::new(),
            });
        }
        Err(_) => return None,
    };
    let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw);
    let text = std::str::from_utf8(raw).ok()?;
    if text.contains('\0') {
        return None;
    }
    let mut recs = csv_records(text);
    if recs
        .iter()
        .flatten()
        .any(|f| f.chars().count() >= FIELD_LIMIT)
    {
        return None;
    }
    if recs.is_empty() {
        // 머리 줄도 없다 — list(DictReader) 는 빈 목록
        return Some(Rows {
            fields: Vec::new(),
            rows: Vec::new(),
        });
    }
    let fields = recs.remove(0);
    recs.retain(|r| !r.is_empty());
    Some(Rows { fields, rows: recs })
}

/// `_num(v)` — `float(str(v).replace(",", ""))`, 못 읽으면 Ok(None). 파이썬 float 이 달리 읽을 수 있는 꼴은 Err(넘김).
/// 받는 꼴: (빈 글 · None → None) · `-`? 숫자(점 하나까지, 숫자 하나 이상).
fn num(v: Option<&str>) -> Result<Option<f64>, ()> {
    let Some(v) = v else { return Ok(None) };
    let t = v.replace(',', "");
    if t.is_empty() {
        return Ok(None);
    }
    let body = t.strip_prefix('-').unwrap_or(&t);
    let digits = body.bytes().filter(u8::is_ascii_digit).count();
    let dots = body.bytes().filter(|b| *b == b'.').count();
    if digits == 0 || dots > 1 || digits + dots != body.len() {
        return Err(());
    }
    t.parse().map(Some).map_err(|_| ())
}

/// 파이썬 `bool(x)` — None · 0.0 은 거짓
fn truthy(x: Option<f64>) -> bool {
    x.is_some_and(|x| x != 0.0)
}

/// `f"{x:,.1f}"`
fn comma1(x: f64) -> String {
    let s = format!("{x:.1}");
    let (sign, s) = s.strip_prefix('-').map_or(("", s.as_str()), |r| ("-", r));
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{sign}{out}.{frac}")
}

/// `_event_label(eid)` — '20250716_호우' → '2025.7 호우'. 앞 조각이 8글자인데 ASCII 숫자가 아닌 것이 있으면 None(isdigit 갈래).
fn event_label(eid: &str) -> Option<String> {
    let (d, nm) = eid.split_once('_').unwrap_or((eid, ""));
    if d.chars().count() != 8 {
        return Some(eid.to_owned());
    }
    if d.bytes().all(|b| b.is_ascii_digit()) {
        let m: u32 = d[4..6].parse().ok()?;
        return Some(format!("{}.{m} {nm}", &d[..4]));
    }
    if d.is_ascii() {
        Some(eid.to_owned())
    } else {
        None
    }
}

fn text_line(text: String, subs: Vec<String>) -> Val {
    Val::Obj(vec![
        ("text".into(), Val::Str(text)),
        (
            "subs".into(),
            Val::List(subs.into_iter().map(Val::Str).collect()),
        ),
    ])
}

/// 파이썬 판 meeting.past_lines(sgs, kinds) — `sgs` 는 비지 않은 특보 시군(경남 차례, 비면 NO_PAST 는 부르는 쪽이).
/// `kinds` 는 extras 가 만든 것(`[k for k in kinds if k in KINDS] + [특보 이름에 든 KINDS]`).
pub fn past_lines(wiki: &Path, sgs: &[String], kinds: &[String]) -> Option<Val> {
    let data = wiki.join("data");
    let hist = read(&data.join("경남 풍수해 사건 이력.csv"))?;
    // ev = {e["event_id"]: e for e in … if e.get("신뢰도") == "A"} — 같은 열쇠는 뒤의 것
    let mut ev: Vec<(String, &Vec<String>)> = Vec::new();
    for e in &hist.rows {
        if hist.get(e, "신뢰도") != Some("A") {
            continue;
        }
        // 이름이 없으면 KeyError, 짧은 줄이면 열쇠 None(그 뒤 `in ev` 가 None 과 맞을 수 있다) — 둘 다 넘김
        let id = hist.index(e, "event_id").ok()??;
        match ev.iter_mut().find(|(k, _)| k == id) {
            Some(slot) => slot.1 = e,
            None => ev.push((id.to_owned(), e)),
        }
    }
    let dmg_path = data.join("경남 풍수해 사건×시군 피해.csv");
    let dmg = read(&dmg_path)?;
    let full_of = |sg: &str| {
        crate::meeting::SIGUN_FULL
            .iter()
            .find(|(k, _)| *k == sg)
            .map(|(_, v)| *v)
    };
    let mut out = Vec::new();
    for sg in sgs {
        let full = full_of(sg)?;
        // mine = [r for r in dmg if 시군 == full and event_id in ev and _num(총피해액)] — (줄, 피해액, 종류 맞음)
        let mut mine: Vec<(&Vec<String>, f64, bool)> = Vec::new();
        for r in &dmg.rows {
            if dmg.get(r, "시군") != Some(full) {
                continue;
            }
            let Some(id) = dmg.get(r, "event_id") else {
                continue;
            };
            let Some((_, e)) = ev.iter().find(|(k, _)| k == id) else {
                continue;
            };
            let won = num(dmg.get(r, "총피해액_천원")).ok()?;
            let Some(won) = won.filter(|w| *w != 0.0) else {
                continue;
            };
            // match — ev[…].get("재해유형", "") 이 None(짧은 줄)이면 `k in None` TypeError
            let kind = match hist.fields.iter().rposition(|f| f == "재해유형") {
                None => "",
                Some(p) => e.get(p).map(String::as_str)?,
            };
            let hit = kinds.iter().any(|k| kind.contains(k.as_str()));
            mine.push((r, won, hit));
        }
        // sort(key=(not match, -피해액)) — 안정
        mine.sort_by(|a, b| {
            (!a.2).cmp(&!b.2).then(
                (-a.1)
                    .partial_cmp(&-b.1)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
        });
        let line = |r: &Vec<String>, won: f64| -> Option<String> {
            let eid = dmg.index(r, "event_id").ok()??;
            let mut p = vec![format!(
                "{}: 피해 {}억",
                event_label(eid)?,
                comma1(won / 1e5)
            )];
            let m1 = num(dmg.get(r, "max1h")).ok()?;
            if truthy(m1) {
                let stn = dmg
                    .get(r, "max1h_stn")
                    .filter(|s| !s.is_empty())
                    .map_or(String::new(), |s| format!("({s})"));
                p.push(format!("1시간 최대 {}mm{stn}", fmt_g(m1?)));
            }
            let m24 = num(dmg.get(r, "max24h")).ok()?;
            if truthy(m24) {
                p.push(format!("24시간 {}mm", fmt_g(m24?)));
            }
            let sl = num(dmg.get(r, "산사태복구건수")).ok()?;
            if truthy(sl) {
                p.push(format!("산사태 복구 {}건", fmt_g(sl?)));
            }
            if dmg
                .get(r, "특별재난지역여부")
                .is_some_and(|x| x.starts_with('Y'))
            {
                p.push("특별재난지역".into());
            }
            Some(p.join(" · "))
        };
        let Some(first) = mine.first() else {
            out.push(text_line(
                format!("**{full}** — 복구계획(2016~)에 피해액이 적힌 사건 없음"),
                Vec::new(),
            ));
            continue;
        };
        let head = format!("**{full}** — {}", line(first.0, first.1)?);
        let mut subs = Vec::new();
        if let Some(second) = mine.get(1) {
            subs.push(format!("- {}", line(second.0, second.1)?));
        }
        out.push(text_line(head, subs));
    }
    // 위키 자료 날 — 피해 CSV 의 mtime(이 컴퓨터 시간대), 없으면 '-'
    let wd = match std::fs::metadata(&dmg_path).and_then(|m| m.modified()) {
        Ok(t) => DateTime::<Local>::from(t).format("%Y.%m.%d.").to_string(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "-".to_owned(),
        Err(_) => return None,
    };
    out.push(text_line(
        format!(
            "※ 경남도 피해현황 및 복구계획(A 등급, 2016~ — 그 전은 시군 공식 피해액 없음) · 피해액은 그 해 명목가 · \
             강우는 시군 안 AWS 지점 최대(시자료) · 위키 자료 {wd}"
        ),
        Vec::new(),
    ));
    Some(Val::List(out))
}

#[cfg(test)]
mod tests {
    use super::{comma1, event_label, num};

    #[test]
    fn python_number_reading() {
        // 파이썬 3.13 에서 잰 값: float(str(v).replace(",", "")) · f"{x:,.1f}" · _event_label — 넘기는 꼴은 파이썬 float 이 읽는다(" 1" → 1.0 · "١٢" → 12.0)
        assert_eq!(num(Some("1,234.5")), Ok(Some(1234.5)));
        assert_eq!(num(Some("")), Ok(None));
        assert_eq!(num(None), Ok(None));
        assert_eq!(num(Some("-7")), Ok(Some(-7.0)));
        for odd in [
            " 1", "1e3", "1_000", "nan", "inf", "١٢", "1.2.3", "-", ".", "+1", "abc",
        ] {
            assert_eq!(num(Some(odd)), Err(()), "{odd}");
        }
        assert_eq!(comma1(12345678.95), "12,345,678.9");
        assert_eq!(comma1(0.25), "0.2");
        assert_eq!(comma1(999.96), "1,000.0");
        assert_eq!(comma1(-1234.5), "-1,234.5");
        assert_eq!(event_label("20250716_호우").as_deref(), Some("2025.7 호우"));
        assert_eq!(event_label("20251205").as_deref(), Some("2025.12 "));
        assert_eq!(event_label("2025_호우").as_deref(), Some("2025_호우"));
        assert_eq!(event_label("2025ab16_x").as_deref(), Some("2025ab16_x"));
        assert_eq!(event_label("2025０716_x"), None);
    }
}
