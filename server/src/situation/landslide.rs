//! 상황판단 지구 줄의 산사태 단계 — 판정(`judge`)이 지구마다 붙이는 `landslide` 묶음과 도 단위 위기경보 추정.
//!
//! - `forest` — 그 지구 시군의 산림청 단계: 예측정보(안전디딤돌 DSSP-IF-00735, 시군 단위)와 발령(DSSP-IF-00734, 시군이 낸 주의보 · 경보).
//!   `/api/safety` 메모리의 `pred` · `fcst` 줄 중 그 시군의 `on`(발령 중 · 하루 안 분석) 가운데 가장 높은 것. 받은 적이 없으면 null(모름).
//! - `ladder` — 경남 통제 · 대피 단계: 판정이 이미 센 단계 줄(`b.<기준>.st`) 가운데 `met` 인 가장 높은 단계와 그 기준 글.
//!   산사태 유형 지구에만(다른 유형은 그 유형의 단계라 산사태 단계가 아니다).
//! - `alert`(도 단위) — 산사태 위기경보 **참고 추정**. 위키 [[산사태 위기경보 4단계]] 법령 표 발령기준의 시군 비율
//!   (예: 주의보 예측정보 15% 이상)을 경남 18개 시군의 예측정보로 센다. 비율 숫자는 위키 글에서 읽고(`wiki::guide::ratios`),
//!   위키에 없으면 단계를 정하지 않는다. 산림청이 실제 낸 위기경보와 다를 수 있다.

use chrono::{NaiveDateTime, TimeDelta};
use serde_json::{Map, Value, json};

use crate::wiki::guide::{AlertRow, Pred};

/// 산림청 산사태 자료를 이만큼(시간) 넘게 못 받았으면 '없음' 이 아니라 '모름' — 받기는 호우 · 태풍 특보 때만 한다(`crate::safety`)
const OLD_H: i64 = 3;

/// `/api/safety` 의 `at.<k>`(isoformat) 가 묵었나 — 사다리 · 지구 카드 · 산사태 단계 칸 · 위기경보 추정이 같이 쓴다
pub fn old(at: NaiveDateTime, now: NaiveDateTime) -> bool {
    now - at > TimeDelta::hours(OLD_H)
}

/// 그 자료(`pred` · `fcst`)를 언제 받았나(글 그대로)와 그것이 묵었나 — 받은 적이 없으면 None. 시각을 못 읽으면 묵은 것으로 친다
pub fn got<'v>(safety: &'v Value, k: &str, now: NaiveDateTime) -> Option<(&'v str, bool)> {
    let at = safety
        .get("at")
        .and_then(|a| a.get(k))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;
    let t = NaiveDateTime::parse_from_str(at, "%Y-%m-%dT%H:%M:%S%.f").ok();
    Some((at, t.is_none_or(|t| old(t, now))))
}

/// 경남 시군 수 — 위기경보 비율의 분모(위키: '18개 시군이면 15% ≈ 3곳')
pub const SIGUN_N: u32 = 18;

/// 산림청 단계 이름 → 세기(없음 0 · 주의보 1 · 예비경보 2 · 경보 3)
pub fn forest_rank(kind: &str) -> u8 {
    if kind.contains("예비") {
        2
    } else if kind.contains("주의보") {
        1
    } else if kind.contains("경보") {
        3
    } else {
        0
    }
}

fn rank_name(r: u8) -> &'static str {
    ["없음", "주의보", "예비경보", "경보"][usize::from(r.min(3))]
}

/// 그 목록(`pred` · `fcst`)에서 시군 `sg` 의 지금 단계 — None = 그 자료를 받은 적이 없다(모름).
/// 묵었으면(3시간) 단계는 '모름' 이고 `last` 에 마지막 단계, `got` 에 그것을 받은 때를 둔다
fn one(safety: &Value, k: &str, sg: &str, now: NaiveDateTime) -> Option<Value> {
    let list = safety.get(k).and_then(Value::as_array);
    let (got_at, late) = match got(safety, k, now) {
        Some((at, late)) => (Some(at), late),
        None => (None, false),
    };
    if got_at.is_none() && list.is_none_or(Vec::is_empty) {
        return None;
    }
    let mut best: Option<(u8, &Value)> = None;
    for x in list.map(Vec::as_slice).unwrap_or_default() {
        if x.get("sigun").and_then(Value::as_str) != Some(sg)
            || x.get("on").and_then(Value::as_bool) != Some(true)
        {
            continue;
        }
        let r = forest_rank(x.get("kind").and_then(Value::as_str).unwrap_or_default());
        if r > 0 && best.is_none_or(|(b, _)| r > b) {
            best = Some((r, x));
        }
    }
    if late {
        let last = best.map_or(0, |(r, _)| r);
        return Some(
            json!({"stage": "모름", "rank": null, "at": got_at, "late": true, "last": rank_name(last)}),
        );
    }
    Some(match best {
        Some((r, x)) => {
            json!({"stage": rank_name(r), "rank": r, "at": x.get("at").cloned().unwrap_or(Value::Null)})
        }
        None => json!({"stage": "없음", "rank": 0, "at": got_at}),
    })
}

/// (a) 그 시군의 산림청 예측정보 · 발령 단계
pub fn forest(safety: &Value, sg: &str, now: NaiveDateTime) -> Value {
    let pred = one(safety, "pred", sg, now);
    let issued = one(safety, "fcst", sg, now);
    let rank = |v: &Option<Value>| v.as_ref().and_then(|x| x["rank"].as_u64());
    let late = |v: &Option<Value>| v.as_ref().is_some_and(|x| x["rank"].is_null());
    let top = match (rank(&pred), rank(&issued)) {
        (None, None) => Value::Null,
        // 하나가 묵었으면 나머지가 '없음' 이라고 시군 단계까지 '없음' 이라 하지 않는다
        (a, b) if a.max(b) == Some(0) && (late(&pred) || late(&issued)) => Value::Null,
        (a, b) => {
            let r = a.unwrap_or(0).max(b.unwrap_or(0));
            json!(rank_name(u8::try_from(r).unwrap_or(0)))
        }
    };
    json!({"stage": top, "pred": pred, "issued": issued})
}

/// (b) 판정 단계 줄(`b.<기준>` — `st: {통제: {met, rule, pct}, …}`)에서 충족한 가장 높은 통제 · 대피 단계
pub fn ladder(b: &Value) -> Value {
    let st = b.get("st").and_then(Value::as_object);
    let Some(st) = st else {
        return Value::Null;
    };
    for s in ["긴급대피", "사전대피", "통제"] {
        if let Some(c) = st.get(s)
            && c.get("met").and_then(Value::as_bool) == Some(true)
        {
            return json!({"stage": s, "rule": c.get("rule").cloned().unwrap_or(Value::Null),
                          "by_site": c.get("by_site").and_then(Value::as_bool).unwrap_or(false)});
        }
    }
    // 아직 — 가장 많이 찬 단계를 곁들인다(충족 아님)
    let mut near: Option<(&str, i64, &Value)> = None;
    for s in ["통제", "사전대피", "긴급대피"] {
        if let Some(c) = st.get(s)
            && let Some(p) = c.get("pct").and_then(Value::as_i64)
            && near.is_none_or(|(_, b, _)| p > b)
        {
            near = Some((s, p, c));
        }
    }
    json!({"stage": "해당 없음", "rule": null,
           "near": near.map(|(s, p, c)| json!({"stage": s, "pct": p, "rule": c.get("rule")}))})
}

/// (c) 도 단위 위기경보 참고 추정 — 18개 시군의 예측정보(시군 단위)와 위키 표의 비율
pub fn province(
    safety: &Value,
    rows: Option<&[AlertRow]>,
    sigun: &[&str],
    now: NaiveDateTime,
) -> Value {
    let page = crate::wiki::guide::ALERT_PAGE;
    let mut ranks: Vec<(&str, u8)> = Vec::new();
    let mut known = false;
    for sg in sigun {
        // 묵은 것(rank 가 null)은 세지 않는다
        if let Some(r) = one(safety, "pred", sg, now).and_then(|v| v["rank"].as_u64()) {
            known = true;
            ranks.push((sg, u8::try_from(r).unwrap_or(0)));
        }
    }
    let total = u32::try_from(sigun.len()).unwrap_or(SIGUN_N);
    // '주의보 예측정보' 는 주의보 이상(예비경보 · 경보 포함), '경보 예측정보' 는 경보만
    let watch: Vec<&str> = ranks
        .iter()
        .filter(|(_, r)| *r >= 1)
        .map(|(s, _)| *s)
        .collect();
    let warn: Vec<&str> = ranks
        .iter()
        .filter(|(_, r)| *r >= 3)
        .map(|(s, _)| *s)
        .collect();
    let n = |k: Pred| {
        u32::try_from(if k == Pred::Watch {
            watch.len()
        } else {
            warn.len()
        })
        .unwrap_or(0)
    };
    let rules: Vec<&AlertRow> = rows
        .map(|r| r.iter().filter(|x| !x.ratios.is_empty()).collect())
        .unwrap_or_default();
    let mut level: Option<(&str, String)> = None;
    if known {
        // 위키 표 차례(낮은 단계 → 높은 단계) — 마지막으로 넘은 것
        for r in &rules {
            if let Some((k, p)) = r.ratios.iter().find(|(k, p)| n(*k) * 100 >= p * total) {
                level = Some((r.stage.as_str(), format!("{} 예측정보 {p}% 이상", k.name())));
            }
        }
    }
    let mut out = Map::new();
    out.insert("known".into(), json!(known));
    out.insert("level".into(), json!(level.as_ref().map(|(s, _)| *s)));
    out.insert("by".into(), json!(level.as_ref().map(|(_, w)| w)));
    out.insert("total".into(), json!(total));
    out.insert("watch".into(), json!(watch));
    out.insert("warn".into(), json!(warn));
    out.insert(
        "rules".into(),
        json!(rules.iter().map(|r| json!({"stage": r.stage,
            "ratios": r.ratios.iter().map(|(k, p)| json!({"kind": k.name(), "pct": p})).collect::<Vec<_>>()})).collect::<Vec<_>>()),
    );
    out.insert("wiki".into(), json!(!rules.is_empty()));
    out.insert(
        "at".into(),
        safety
            .get("at")
            .and_then(|a| a.get("pred"))
            .cloned()
            .unwrap_or(Value::Null),
    );
    out.insert("page".into(), json!(page));
    out.insert("ref".into(), json!(true));
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{forest, forest_rank, ladder, province};
    use crate::wiki::guide::{AlertRow, Pred};

    fn rows() -> Vec<AlertRow> {
        let r = |stage: &str, ratios: Vec<(Pred, u32)>| AlertRow {
            stage: stage.into(),
            criteria: String::new(),
            actions: vec![],
            note: None,
            ratios,
        };
        vec![
            r("관심", vec![]),
            r("주의", vec![(Pred::Watch, 15)]),
            r("경계", vec![(Pred::Watch, 30), (Pred::Warn, 15)]),
            r("심각", vec![(Pred::Warn, 30)]),
        ]
    }

    /// 견본 자료(10:05 에 받음)를 보는 때
    fn at(hm: &str) -> chrono::NaiveDateTime {
        chrono::NaiveDateTime::parse_from_str(&format!("2026-07-01 {hm}"), "%Y-%m-%d %H:%M")
            .unwrap()
    }

    const SG: [&str; 6] = ["가", "나", "다", "라", "마", "바"];

    fn safety(pred: &[(&str, &str, bool)]) -> serde_json::Value {
        let p: Vec<_> = pred
            .iter()
            .map(|(s, k, on)| json!({"sigun": s, "kind": k, "lv": 1, "at": "2026-07-01 10:00", "on": on}))
            .collect();
        json!({"pred": p, "fcst": [], "at": {"pred": "2026-07-01T10:05:00"}})
    }

    #[test]
    fn rank_names() {
        assert_eq!(forest_rank("주의보"), 1);
        assert_eq!(forest_rank("예비경보"), 2);
        assert_eq!(forest_rank("경보"), 3);
        assert_eq!(forest_rank("없음"), 0);
    }

    #[test]
    fn forest_picks_highest_on() {
        let mut s = safety(&[
            ("가", "주의보", true),
            ("가", "경보", false),
            ("나", "경보", true),
        ]);
        s["fcst"] =
            json!([{"sigun": "가", "kind": "경보", "lv": 2, "at": "2026-07-01 11:00", "on": true}]);
        s["at"]["fcst"] = json!("2026-07-01T11:01:00");
        let f = forest(&s, "가", at("11:30"));
        assert_eq!(f["pred"]["stage"], "주의보");
        assert_eq!(f["issued"]["stage"], "경보");
        assert_eq!(f["issued"]["at"], "2026-07-01 11:00");
        assert_eq!(f["stage"], "경보");
        // 다른 시군은 없음 — 받은 시각을 곁들인다
        let f = forest(&s, "다", at("11:30"));
        assert_eq!(f["pred"]["stage"], "없음");
        assert_eq!(f["pred"]["at"], "2026-07-01T10:05:00");
        // 받은 적 없음 — 모름(null)
        let f = forest(
            &json!({"pred": [], "fcst": [], "at": {}}),
            "가",
            at("11:30"),
        );
        assert!(f["stage"].is_null() && f["pred"].is_null());
    }

    #[test]
    fn old_forest_data_is_unknown() {
        let mut s = safety(&[("가", "주의보", true)]);
        s["at"]["fcst"] = json!("2026-07-01T10:05:00");
        // 세 시간까지는 그대로
        assert_eq!(forest(&s, "가", at("13:05"))["stage"], "주의보");
        assert_eq!(forest(&s, "다", at("13:05"))["stage"], "없음");
        // 넘으면 모름 — 마지막 단계와 받은 때를 남긴다
        let f = forest(&s, "가", at("13:06"));
        assert!(f["stage"].is_null());
        assert_eq!(f["pred"]["stage"], "모름");
        assert_eq!(f["pred"]["last"], "주의보");
        assert_eq!(f["issued"]["last"], "없음");
        assert_eq!(f["issued"]["at"], "2026-07-01T10:05:00");
        // 도 위기경보 추정도 묵은 예측정보로 세지 않는다
        let p = province(&s, Some(&rows()), &SG, at("13:06"));
        assert_eq!(p["known"], false);
        assert!(p["level"].is_null());
        // 예측만 묵고 발령은 새것(없음) — '없음' 이라 하지 않는다
        s["at"]["fcst"] = json!("2026-07-01T13:00:00");
        assert!(forest(&s, "가", at("13:06"))["stage"].is_null());
    }

    #[test]
    fn ladder_highest_met() {
        let b = json!({"st": {
            "통제": {"met": true, "pct": 120, "rule": "12시간 1㎜↑(실황)"},
            "사전대피": {"met": true, "pct": 100, "rule": "가짜 사전 기준"},
            "긴급대피": {"met": false, "pct": 60, "rule": "가짜 긴급 기준"}}});
        let l = ladder(&b);
        assert_eq!(l["stage"], "사전대피");
        assert_eq!(l["rule"], "가짜 사전 기준");
        let b = json!({"st": {"통제": {"met": false, "pct": 40, "rule": "a"}, "사전대피": {"met": false, "pct": 70, "rule": "b"}}});
        let l = ladder(&b);
        assert_eq!(l["stage"], "해당 없음");
        assert_eq!(l["near"]["stage"], "사전대피");
        assert!(ladder(&json!({})).is_null());
    }

    #[test]
    fn province_ratios_from_wiki_rows() {
        let r = rows();
        // 6곳 중 주의보 1곳(16.7%) → 주의(15%)
        let s = safety(&[("가", "주의보", true)]);
        let p = province(&s, Some(&r), &SG, at("11:30"));
        assert_eq!(p["level"], "주의");
        assert_eq!(p["by"], "주의보 예측정보 15% 이상");
        // 주의보 2곳(33%) → 경계
        let s = safety(&[("가", "주의보", true), ("나", "예비경보", true)]);
        assert_eq!(province(&s, Some(&r), &SG, at("11:30"))["level"], "경계");
        // 경보 2곳 → 심각(경보 30% 이상), 꺼진 줄은 세지 않는다
        let s = safety(&[
            ("가", "경보", true),
            ("나", "경보", true),
            ("다", "경보", false),
        ]);
        let p = province(&s, Some(&r), &SG, at("11:30"));
        assert_eq!(p["level"], "심각");
        assert_eq!(p["warn"], json!(["가", "나"]));
        // 아무 곳도 — 비율 기준 미달(단계를 정하지 않는다)
        let s = safety(&[]);
        let p = province(&s, Some(&r), &SG, at("11:30"));
        assert!(p["level"].is_null() && p["known"] == true);
        // 위키 표가 없으면 단계를 정하지 않는다
        let s = safety(&[("가", "경보", true), ("나", "경보", true)]);
        let p = province(&s, None, &SG, at("11:30"));
        assert!(p["level"].is_null() && p["wiki"] == false);
        // 예측정보를 받은 적 없음 — 모름
        let p = province(&json!({}), Some(&r), &SG, at("11:30"));
        assert_eq!(p["known"], false);
    }

    #[test]
    fn province_eighteen_boundary() {
        // 18곳 기준 15% = 2.7 → 3곳부터
        let sg: Vec<String> = (0..18).map(|i| format!("시{i}")).collect();
        let sg: Vec<&str> = sg.iter().map(String::as_str).collect();
        let r = rows();
        let s = safety(&[("시0", "주의보", true), ("시1", "주의보", true)]);
        assert!(province(&s, Some(&r), &sg, at("11:30"))["level"].is_null());
        let s = safety(&[
            ("시0", "주의보", true),
            ("시1", "주의보", true),
            ("시2", "주의보", true),
        ]);
        assert_eq!(province(&s, Some(&r), &sg, at("11:30"))["level"], "주의");
    }
}
