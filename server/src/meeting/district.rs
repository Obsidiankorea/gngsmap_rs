//! 상황판단회의 '특보지역현황'(파이썬 판 meeting.district_lines) — 특보 시군이 있을 때. 파이썬 판 없이(GN_NO_PYTHON)만 부른다.
//!
//! 특보 시군마다 우려지구 수(유형별 — 위키 `인명피해 우려지역.csv`, contacts.districts 와 같은 줄) · 지구 둘레 건물(지형 표) ·
//! 지금 판정 단계별 지구 수. 파이썬 판은 판정을 2분 미리 계산 기억(`judge._BC`)에서 읽었다 — Rust 는 자기 판정(`situation::judge`)을
//! 부르는 쪽이 그 자리에서 센 값(`judged`)을 준다. 못 셌으면 파이썬 판의 '판정 캐시 없음' 줄 그대로.

use std::path::Path;

use chrono::{DateTime, Local};
use serde_json::Value;

use super::{SIGUN_FULL, basis, line};
use crate::cpyjson::Val;

/// ai.FAMILY 열쇠 차례
const FAMILY: [&str; 5] = ["산사태", "하천", "지하공간", "침수·해안", "야외·기타"];
/// judge.STAGES
const STAGES: [&str; 3] = ["통제", "사전대피", "긴급대피"];

/// 파이썬 `f"{n:,}"` — 정수면 천 단위 쉼표, 소수면 쉼표 + 파이썬 repr 끝자리
fn comma(x: f64) -> String {
    let neg = x < 0.0;
    let a = x.abs();
    let (int, frac) = if a.fract() == 0.0 {
        (format!("{a:.0}"), String::new())
    } else {
        let s = format!("{a}");
        match s.split_once('.') {
            Some((i, f)) => (i.to_owned(), format!(".{f}")),
            None => (s, String::new()),
        }
    };
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{}{out}{frac}", if neg { "-" } else { "" })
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

/// 그 시군 지구들의 (지역ID, 유형 가족) — contacts.districts(sg)["emd"] 를 펼친 것
fn districts(sg: &str) -> Vec<(String, String)> {
    let Some(rows) = crate::geocode::wiki_rows() else {
        return Vec::new();
    };
    crate::geocode::districts_of(&rows, sg, |_| (Value::Null, false))
        .into_iter()
        .flat_map(|(_, ds)| ds)
        .map(|d| {
            (
                d["id"].as_str().unwrap_or_default().to_owned(),
                d["fam"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

/// 판정 줄이 그 단계에 닿았나 — `((r["b"].get("grid") or {}).get("st", {}).get(s) or {}).get("met")`
fn met(r: &Value, stage: &str) -> bool {
    crate::setting::truthy(&r["b"]["grid"]["st"][stage]["met"])
}

/// meeting.district_lines(sgs, names) — 특보 시군이 있을 때(없으면 `no_alert`). (줄, 우리 자료 시각)
/// `judged` = 판정(경남 전체) 답의 (rows, computed_at).
pub fn district_lines(
    root: &Path,
    sgs: &[String],
    judged: Option<(&[Value], &str)>,
) -> (Val, Vec<Val>) {
    let mut out = Vec::new();
    for sg in sgs {
        let full = SIGUN_FULL
            .iter()
            .find(|(k, _)| k == sg)
            .map_or(sg.as_str(), |(_, f)| *f);
        let ds = districts(sg);
        if ds.is_empty() {
            out.push(line(format!("**{full}** 우려지구 없음(위키 목록)")));
            continue;
        }
        let mut sub = Vec::new();
        let (mut b100, mut b300, mut bo) = (0.0, 0.0, 0.0);
        for (id, _) in &ds {
            let Some(t) = crate::terrain::table_row(id) else {
                continue;
            };
            let n = |k: &str| t.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            b100 += n("b100");
            b300 += n("b300");
            bo += n("bo");
        }
        if b300 != 0.0 {
            sub.push(format!(
                "- 지구 둘레 건물 100m 안 {}동 · 300m 안 {}동 · 그중 오래된 약한 구조 {}동(지구끼리 겹쳐 센다)",
                comma(b100),
                comma(b300),
                comma(bo)
            ));
        }
        if let Some((rows, _)) = judged {
            let mine: Vec<&Value> = rows.iter().filter(|r| r["sigun"] == sg.as_str()).collect();
            let n: Vec<usize> = STAGES
                .iter()
                .map(|s| mine.iter().filter(|r| met(r, s)).count())
                .collect();
            sub.push(format!(
                "- 지금 판정: 통제 필요 {} · 사전대피 {} · 긴급대피 {}곳(판정한 {}곳 가운데)",
                n[0],
                n[1],
                n[2],
                mine.len()
            ));
        }
        let fams: Vec<String> = FAMILY
            .iter()
            .filter_map(|f| {
                let c = ds.iter().filter(|(_, x)| x == f).count();
                (c > 0).then(|| format!("{f} {c}"))
            })
            .collect();
        out.push(text_line(
            format!("**{full}** 우려지구 {}곳 — {}", ds.len(), fams.join(" · ")),
            sub,
        ));
    }
    let wd = std::fs::metadata(root.join("data").join("인명피해 우려지역.csv"))
        .and_then(|m| m.modified())
        .map_or_else(
            |_| "-".to_owned(),
            |t| DateTime::<Local>::from(t).format("%Y.%m.%d.").to_string(),
        );
    let at = judged.map(|(_, a)| a).filter(|a| !a.is_empty());
    let head = match at {
        Some(a) => format!(
            "판정 {} 기준(지도 상황판단) · ",
            crate::py::slice(a, 11, 16)
        ),
        None => "판정 캐시 없음(상황판단 창을 열면 센다) · ".to_owned(),
    };
    let built = match crate::terrain::built() {
        Value::String(s) if !s.is_empty() => s,
        _ => "-".to_owned(),
    };
    out.push(line(format!(
        "※ {head}지구 자료 위키 {wd} · 건물 지형 표 {built}"
    )));
    let b = at
        .map(|a| {
            vec![basis(
                "우려지역 판정(지도 상황판단)",
                crate::py::slice(&a.replace('T', " "), 0, 16).to_owned(),
            )]
        })
        .unwrap_or_default();
    (Val::List(out), b)
}

#[cfg(test)]
mod tests {
    use super::comma;

    #[test]
    fn comma_like_python() {
        assert_eq!(comma(0.0), "0");
        assert_eq!(comma(999.0), "999");
        assert_eq!(comma(1234.0), "1,234");
        assert_eq!(comma(1_234_567.0), "1,234,567");
        assert_eq!(comma(1234.5), "1,234.5");
    }
}
