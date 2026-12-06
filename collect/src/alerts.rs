//! 기상특보 수집 — 파이썬 판 app/collectors/alerts.py(collect · normalize · parse) + domain/regions.py 의 특보 규칙.
//!
//! 응답은 JSON(UTF-8, 2026.10 부터) 또는 콤마/공백 글(euc-kr). 읽은 행이 없는데 자료 줄이 있으면 실패 — '특보 없음'으로 숨지 않게.
//! 켤 때 72시간 원자료 채우기(`backfill_raw`)는 `gn-collect alerts_backfill` — 파이썬 판은 `datetime.now()`, 여기는 `GN_NOW`.

use chrono::NaiveDateTime;

use crate::{
    Ctx, Fail,
    kma::KmaError,
    py,
    pyjson::{self, Val, obj, opt_s, s},
    text,
};

const I_REG_UP: usize = 1;
const I_REG: usize = 3;
const I_TM_FC: usize = 4;
const I_TM_EF: usize = 5;
const I_WRN: usize = 6;
const I_LVL: usize = 7;
const I_CMD: usize = 8;
const KEYS: [&str; 10] = [
    "REG_UP",
    "REG_UP_KO",
    "REG_ID",
    "REG_KO",
    "TM_FC",
    "TM_EF",
    "WRN",
    "LVL",
    "CMD",
    "ED_TM",
];

// ── domain/regions.py ─────────────────────────────────────────────────
const ORDER: [&str; 18] = [
    "창원", "진주", "통영", "사천", "김해", "밀양", "거제", "양산", "의령", "함안", "창녕", "고성",
    "남해", "하동", "산청", "함양", "거창", "합천",
];
const SUBZONES: [(&str, &[&str]); 5] = [
    ("합천", &["합천서북부", "합천중부", "합천남부"]),
    ("산청", &["산청북부", "산청서남부", "산청동남부"]),
    ("함양", &["함양중부", "함양서북부"]),
    ("거창", &["거창북부", "거창남부"]),
    ("하동", &["하동북부", "하동남부"]),
];
const SEA_PARENTS: [&str; 2] = ["남해동부전해상", "남해동부앞바다"];
const SEA_EXCLUDE: [&str; 3] = ["부산", "전남", "남해서부"];
const GN_SEA_KEYS: [&str; 3] = ["거제", "경남", "통영"];
const PRE_SLOTS: [(&str, &str); 13] = [
    ("0259", "새벽(00~03시)"),
    ("0559", "새벽(03~06시)"),
    ("0859", "아침(06~09시)"),
    ("1159", "오전(09~12시)"),
    ("1459", "낮(12~15시)"),
    ("1759", "늦은 오후(15~18시)"),
    ("2059", "저녁(18~21시)"),
    ("2359", "밤(21~24시)"),
    ("0558", "새벽(00~06시)"),
    ("1158", "오전(06~12시)"),
    ("1458", "오후(12~18시)"),
    ("1758", "오후(12~18시)"),
    ("2358", "밤(18~24시)"),
];

fn rank(sigun: Option<&str>) -> usize {
    sigun
        .and_then(|s| ORDER.iter().position(|o| *o == s))
        .unwrap_or(99)
}

fn is_sea(reg_up: &str, reg: &str) -> bool {
    SEA_PARENTS.contains(&reg_up)
        || reg.contains("바다")
        || reg.contains("해상")
        || reg_up.contains("바다")
        || reg_up.contains("해상")
}

fn in_gyeongnam(reg_up: &str, reg: &str) -> bool {
    if is_sea(reg_up, reg) {
        if SEA_EXCLUDE
            .iter()
            .any(|x| reg.contains(x) || reg_up.contains(x))
        {
            return false;
        }
        return SEA_PARENTS.contains(&reg_up)
            || reg.starts_with("남해동부")
            || GN_SEA_KEYS.iter().any(|k| reg.contains(k));
    }
    if reg_up == "경상남도" {
        return true;
    }
    let up = reg_up.strip_suffix('군').unwrap_or(reg_up);
    SUBZONES.iter().any(|(s, _)| *s == up)
}

fn canon_reg(reg: &str) -> String {
    for (sig, _) in SUBZONES {
        if reg.starts_with(&format!("{sig}군"))
            && reg.ends_with('부')
            && py::len(reg) > py::len(sig) + 2
        {
            return format!("{sig}{}", py::from(reg, py::len(sig) + 1));
        }
    }
    reg.to_string()
}

fn sigun_of(reg: &str) -> Option<String> {
    let reg = canon_reg(reg);
    for (sig, subs) in SUBZONES {
        if subs.contains(&reg.as_str()) {
            return Some(sig.to_string());
        }
    }
    if ORDER.contains(&reg.as_str()) {
        return Some(reg);
    }
    let n = py::len(&reg);
    let cut = py::head(&reg, n.saturating_sub(1));
    ORDER.contains(&cut).then(|| cut.to_string())
}

fn pre_slot(tm_ef: &str) -> Option<&'static str> {
    if py::len(tm_ef) < 4 {
        return None;
    }
    let tail = py::from(tm_ef, py::len(tm_ef) - 4);
    PRE_SLOTS.iter().find(|(k, _)| *k == tail).map(|(_, v)| *v)
}

/// regions.pre_when — '25일 새벽(03~06시)'
fn pre_when(tm_ef: &str) -> String {
    let t = py::strip(tm_ef);
    // ⚠️ 파이썬 isdigit 은 유니코드 숫자도 참이다 — 기상청 시각은 ASCII 라 ASCII 만 본다
    if py::len(t) == 12 && t.bytes().all(|b| b.is_ascii_digit()) {
        let day: u32 = t[6..8].parse().unwrap_or(0);
        return match pre_slot(t) {
            Some(slot) => format!("{day}일 {slot}"),
            None => format!("{day}일 {}시", t[8..10].parse::<u32>().unwrap_or(0)),
        };
    }
    pre_slot(t).map_or_else(|| t.to_string(), str::to_string)
}

// ── 읽기 ──────────────────────────────────────────────────────────────
/// alerts.parse — 행(글자 칸 목록)
pub fn parse(raw: &[u8]) -> Result<Vec<Vec<String>>, Fail> {
    let head = py::blstrip(raw).first().copied();
    let decoded = if matches!(head, Some(b'[' | b'{')) {
        text::utf8(raw)
    } else {
        text::euc_kr(raw)
    };
    let t = py::strip(&decoded);
    if t.starts_with('[') || t.starts_with('{') {
        let j = match pyjson::loads(t) {
            Ok(j) => j,
            Err(pyjson::Error::Decode(e)) => {
                return Err(KmaError(format!("특보 JSON 을 못 읽었다: {e}")).into());
            }
            Err(pyjson::Error::Unsupported(why)) => return Err(Fail::Unsupported(why)),
        };
        let j = match j {
            Val::Obj(items) => items
                .into_iter()
                .map(|(_, v)| v)
                .find(|v| matches!(v, Val::List(_))),
            other => Some(other),
        };
        let Some(Val::List(items)) = j else {
            return Err(KmaError("특보 JSON 모양이 낯설다(목록이 아니다)".into()).into());
        };
        let rows: Vec<Vec<String>> = items
            .iter()
            .filter(|x| matches!(x, Val::Obj(_)))
            .map(|x| {
                KEYS.iter()
                    .map(|k| match x.get(k) {
                        Some(v) if v.truthy() => py::strip(&v.py_str()).to_string(),
                        _ => String::new(),
                    })
                    .collect()
            })
            .collect();
        if rows.len() != items.len() || rows.iter().any(|r: &Vec<String>| r[I_WRN].is_empty()) {
            return Err(KmaError("특보 JSON 키가 낯설다(REG_UP_KO · WRN …)".into()).into());
        }
        return Ok(rows);
    }
    let rows = text_rows(t);
    let has_data = py::splitlines(t).into_iter().any(|ln| {
        let l = py::strip(ln);
        !l.is_empty() && !l.starts_with('#')
    });
    if rows.is_empty() && has_data {
        return Err(KmaError(format!(
            "특보 응답 모양이 낯설다: {}",
            py::str_repr(py::head(t, 80))
        ))
        .into());
    }
    Ok(rows)
}

fn text_rows(t: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for line in py::splitlines(t) {
        let line = py::strip(line);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<String> = if line.contains(',') {
            line.split(',').map(|c| py::strip(c).to_string()).collect()
        } else {
            py::split_ws(line).into_iter().map(str::to_string).collect()
        };
        if parts.len() > I_CMD {
            out.push(parts);
        }
    }
    out
}

struct Group {
    name: String,
    sea: bool,
    tmfc: String,
    regions: Vec<String>,
    siguns: Vec<String>,
    at: Vec<(String, String)>,
}

/// alerts.normalize — 화면이 바로 쓸 모양
pub fn normalize(raw: &[u8], now: NaiveDateTime) -> Result<(Val, usize), Fail> {
    let stamp = now.format("%Y%m%d%H%M").to_string();
    let mut groups: Vec<Group> = Vec::new();
    let mut pending: Vec<Val> = Vec::new();

    for p in parse(raw)? {
        let (reg_up, reg) = (p[I_REG_UP].as_str(), p[I_REG].as_str());
        if !in_gyeongnam(reg_up, reg) {
            continue;
        }
        let cmd = p[I_CMD].as_str();
        if cmd == "해제" {
            continue;
        }
        let sea = is_sea(reg_up, reg);
        let lvl = p[I_LVL].as_str();
        let disp_lvl = if lvl == "주의" { "주의보" } else { lvl };
        let wrn = p[I_WRN].as_str();

        if cmd == "예비" || lvl == "예비" || wrn.ends_with("예비") {
            let sig = if sea { None } else { sigun_of(reg) };
            pending.push(obj([
                ("kind", s("pre")),
                ("name", s(wrn.strip_suffix("예비").unwrap_or(wrn))),
                ("reg", s(reg)),
                ("sea", Val::Bool(sea)),
                ("sigun", opt_s(sig.as_deref())),
                ("tmfc", s(&p[I_TM_FC])),
                ("when", s(&pre_when(&p[I_TM_EF]))),
            ]));
            continue;
        }

        if p[I_TM_EF] > stamp {
            pending.push(obj([
                ("kind", s("later")),
                ("name", s(&format!("{wrn}{disp_lvl}"))),
                ("reg", s(reg)),
                ("sigun", opt_s(sigun_of(reg).as_deref())),
                ("tmef", s(&p[I_TM_EF])),
            ]));
            continue;
        }

        let name = format!("{wrn}{disp_lvl}");
        let gi = match groups.iter().position(|g| g.name == name && g.sea == sea) {
            Some(i) => i,
            None => {
                groups.push(Group {
                    name,
                    sea,
                    tmfc: p[I_TM_FC].clone(),
                    regions: Vec::new(),
                    siguns: Vec::new(),
                    at: Vec::new(),
                });
                groups.len() - 1
            }
        };
        let g = &mut groups[gi];
        g.regions.push(reg.to_string());
        if p[I_TM_FC] < g.tmfc {
            g.tmfc = p[I_TM_FC].clone();
        }
        let sig = if sea { None } else { sigun_of(reg) };
        if let Some(sig) = sig {
            if !g.siguns.contains(&sig) {
                g.siguns.push(sig.clone());
            }
            match g.at.iter_mut().find(|(k, _)| *k == sig) {
                Some(slot) => {
                    if p[I_TM_FC] > slot.1 {
                        slot.1 = p[I_TM_FC].clone();
                    }
                }
                None => g.at.push((sig, p[I_TM_FC].clone())),
            }
        }
    }

    let lv_of = |name: &str| {
        if name.contains("중대경보") {
            "severe"
        } else if name.ends_with("경보") {
            "warn"
        } else {
            "watch"
        }
    };
    let n_groups = groups.len();
    let mut out: Vec<(usize, bool, i64, Val)> = Vec::new();
    for mut g in groups {
        g.siguns.sort_by_key(|s| rank(Some(s)));
        if !g.sea {
            g.regions.sort_by(|a, b| {
                (rank(sigun_of(a).as_deref()), a).cmp(&(rank(sigun_of(b).as_deref()), b))
            });
        }
        let lv = lv_of(&g.name);
        let count = if g.sea {
            g.regions.len()
        } else {
            g.siguns.len()
        };
        let tmfc = if py::len(&g.tmfc) >= 12 {
            format!(
                "{}:{}",
                py::slice(&g.tmfc, 8, 10),
                py::slice(&g.tmfc, 10, 12)
            )
        } else {
            g.tmfc.clone()
        };
        let order = match lv {
            "severe" => 0,
            "warn" => 1,
            _ => 2,
        };
        let strs = |v: &[String]| Val::List(v.iter().map(|x| s(x)).collect());
        out.push((
            order,
            g.sea,
            -(count as i64),
            obj([
                ("lv", s(lv)),
                ("name", s(&g.name)),
                ("sea", Val::Bool(g.sea)),
                ("tmfc", s(&tmfc)),
                ("count", pyjson::int(count as i64)),
                ("unit", s(if g.sea { "개소" } else { "개시군" })),
                ("regions", strs(&g.regions)),
                ("siguns", strs(&g.siguns)),
                (
                    "at",
                    Val::Obj(g.at.into_iter().map(|(k, v)| (k, Val::Str(v))).collect()),
                ),
            ]),
        ));
    }
    out.sort_by_key(|(o, sea, c, _)| (*o, *sea, *c)); // 안정 정렬 — 파이썬 sort 와 같다
    let data = obj([
        (
            "groups",
            Val::List(out.into_iter().map(|(_, _, _, v)| v).collect()),
        ),
        ("pending", Val::List(pending)),
    ]);
    Ok((data, n_groups))
}

/// alerts.collect
pub async fn collect(cx: &Ctx<'_>) -> Result<(), Fail> {
    let at = cx.at();
    let got = async {
        let r = cx
            .kma
            .fetch(
                cx.st,
                "/api/typ01/url/wrn_now_data.php",
                &[
                    ("fe", "f".into()),
                    ("tm", String::new()),
                    ("disp", "1".into()),
                    ("help", "0".into()),
                ],
            )
            .await?;
        let (data, n) = normalize(&r.body, cx.now)?;
        Ok::<_, Fail>((r.body, data, n))
    }
    .await;
    let (raw, data, n) = match got {
        Ok(x) => x,
        Err(Fail::Kma(e)) => {
            cx.st.log_collect("alerts", false, &at, &e.0)?;
            return Err(Fail::Kma(e));
        }
        Err(e) => return Err(e),
    };
    // 그룹 수는 normalize 가 만든 것(정렬 전후 같다)
    let groups = match data.get("groups") {
        Some(Val::List(v)) => v.len(),
        _ => n,
    };
    if data.has_lone() {
        return Err(Fail::Unsupported(
            "짝 없는 서로게이트가 든 특보(파이썬 판은 저장하다 UnicodeEncodeError)",
        ));
    }
    cx.st.put_snapshot("alerts", &at, &at, &data)?;
    if let Ok(body) = std::str::from_utf8(&raw) {
        let _ = cx.st.put_alert_raw(&at, body); // 지도 수집은 막지 않는다
    }
    cx.st
        .log_collect("alerts", true, &at, &format!("{groups}종"))?;
    Ok(())
}

/// alerts.backfill_raw(hours=72, workers=4) — 특보 원자료를 지난 72시간 10분 간격으로 `alert_raw_bf` 에 채운다.
///
/// 최근 시각부터 16개씩 묶어, 묶음 안에서는 4개씩 동시에(파이썬 판 gather + Semaphore(4) — 빈 일꾼이 다음 것을 집는다).
/// 시각마다 끝나면 0.5초 쉰다(일꾼을 쥔 채). 실패한 시각은 건너뛴다. collect_log 에는 적지 않는다(파이썬 판도 안 적는다).
pub async fn backfill_raw(cx: &Ctx<'_>) -> Result<usize, Fail> {
    use std::{cell::RefCell, collections::VecDeque};

    use chrono::{Duration, Timelike};
    use rusqlite::OptionalExtension;

    const HOURS: i64 = 72;
    const WORKERS: usize = 4;
    let fmt = |t: NaiveDateTime| t.format("%Y-%m-%d %H:%M").to_string();
    let now = cx
        .now
        .with_second(0)
        .and_then(|t| t.with_nanosecond(0))
        .expect("분");
    let first: Option<String> = cx
        .st
        .con
        .query_row("SELECT MIN(at) AS a FROM alert_raw", [], |r| r.get(0))
        .optional()?
        .flatten();
    let end = match first {
        Some(f) => NaiveDateTime::parse_from_str(&f, "%Y-%m-%d %H:%M")
            .map_err(|_| Fail::Unsupported("alert_raw 의 첫 시각을 못 읽었다"))?,
        None => now,
    };
    let floor10 = |t: NaiveDateTime| t.with_minute(t.minute() / 10 * 10).expect("분");
    let start = (now - Duration::hours(HOURS))
        .with_minute(now.minute() / 10 * 10)
        .expect("분");
    let mut todo = Vec::new();
    let mut t = floor10(end);
    while t >= start {
        if t < end {
            let has = cx
                .st
                .con
                .query_row(
                    "SELECT 1 FROM alert_raw_bf WHERE at=?",
                    [fmt(t)],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !has {
                todo.push(t);
            }
        }
        t -= Duration::minutes(10);
    }
    let n = std::cell::Cell::new(0usize);
    for batch in todo.chunks(WORKERS * 4) {
        let queue = RefCell::new(batch.iter().copied().collect::<VecDeque<_>>());
        let worker = || async {
            loop {
                let Some(t) = queue.borrow_mut().pop_front() else {
                    break;
                };
                let got = cx
                    .kma
                    .fetch(
                        cx.st,
                        "/api/typ01/url/wrn_now_data.php",
                        &[
                            ("fe", "f".into()),
                            ("tm", t.format("%Y%m%d%H%M").to_string()),
                            ("disp", "1".into()),
                            ("help", "0".into()),
                        ],
                    )
                    .await;
                if let Ok(r) = got
                    && let Ok(body) = std::str::from_utf8(&r.body)
                    && cx.st.put_alert_raw_at(&fmt(t), body).is_ok()
                {
                    n.set(n.get() + 1);
                }
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
        };
        tokio::join!(worker(), worker(), worker(), worker());
    }
    Ok(n.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_rules_like_python() {
        // 파이썬 판 regions.py 로 잰 값
        assert!(in_gyeongnam("경상남도", "창원"));
        assert!(in_gyeongnam("합천군", "합천중부"));
        assert!(!in_gyeongnam("고성군", "고성"), "강원 고성");
        assert!(!in_gyeongnam("남해서부먼바다", "남해서부서쪽먼바다"));
        assert!(in_gyeongnam("남해동부앞바다", "거제시동부앞바다"));
        assert!(in_gyeongnam("남해동부먼바다", "남해동부바깥먼바다"));
        assert_eq!(sigun_of("하동군북부").as_deref(), Some("하동"));
        assert_eq!(sigun_of("창원시").as_deref(), Some("창원"));
        assert_eq!(sigun_of("부산"), None);
        assert_eq!(sigun_of(""), None);
        assert_eq!(pre_when("202612250559"), "25일 새벽(03~06시)");
        assert_eq!(pre_when("202612251200"), "25일 12시");
        assert_eq!(pre_when(" 1758 "), "오후(12~18시)");
        assert_eq!(pre_when("xyz"), "xyz");
    }

    #[test]
    fn unreadable_shapes_fail_not_empty() {
        let e = |b: &[u8]| match parse(b) {
            Err(Fail::Kma(KmaError(m))) => m,
            other => panic!("{other:?}"),
        };
        assert_eq!(e(b"{\"x\": 1}"), "특보 JSON 모양이 낯설다(목록이 아니다)");
        assert_eq!(
            e(b"[{\"REG_UP\": \"a\"}]"),
            "특보 JSON 키가 낯설다(REG_UP_KO · WRN …)"
        );
        assert_eq!(e(b"[1]"), "특보 JSON 키가 낯설다(REG_UP_KO · WRN …)");
        assert_eq!(
            e(b"[{\"WRN\": \"x\""),
            "특보 JSON 을 못 읽었다: Expecting ',' delimiter: line 1 column 13 (char 12)"
        );
        assert_eq!(e(b"a b c"), "특보 응답 모양이 낯설다: 'a b c'");
        assert!(parse(b"# only head\n\n").expect("빈 특보").is_empty());
        assert!(parse(b"[]").expect("빈 목록").is_empty());
    }
}
