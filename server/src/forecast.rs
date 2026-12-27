//! GET /api/forecast — 파이썬 판 queries.forecast: 최신 초단기 발표분의 읍면동 · 시군 예측 강수(RN1).

use std::{cmp::Ordering, collections::HashMap, net::SocketAddr};

use axum::{
    extract::{ConnectInfo, RawQuery, Request, State},
    response::Response,
};
use chrono::{NaiveDateTime, TimeDelta, Timelike};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

use crate::{
    AppState, clock, ported,
    py::{self, round1},
    query,
    regions::ORDER,
    setting,
};

pub async fn handle(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
    req: Request,
) -> Response {
    ported::read(app, peer, req, move |_, con| {
        let Some((hours, sigun)) = params(query.as_deref()) else {
            return Ok(None);
        };
        if !setting::origin_local(con)? {
            return Ok(None);
        }
        let out = forecast(con, hours, clock::now(), sigun.as_deref())?;
        Ok(Some(ported::json(&out)))
    })
    .await
}

fn params(q: Option<&str>) -> Option<(usize, Option<String>)> {
    let mut p = query::params(q, &["hours", "sigun"])?;
    let hours = query::int(p.get("hours"), 6, 1, 6)?;
    let sigun = p.remove("sigun");
    // 제어 글자는 파이썬 str.strip 과 Rust trim 이 다르게 본다
    if sigun
        .as_ref()
        .is_some_and(|s| s.chars().any(char::is_control))
    {
        return None;
    }
    Some((hours as usize, sigun))
}

struct Emd {
    sigun: String,
    emd: String,
    d: Vec<f64>,
    sum: f64,
    peak: f64,
}

impl Emd {
    fn json(&self) -> Value {
        json!({"sigun": self.sigun, "emd": self.emd, "d": self.d, "sum": self.sum, "peak": self.peak})
    }
}

/// 파이썬 `sort(key=lambda x: (-x["sum"], -x["peak"]))` — 안정 정렬
fn by_rain(a: &Emd, b: &Emd) -> Ordering {
    b.sum
        .partial_cmp(&a.sum)
        .unwrap_or(Ordering::Equal)
        .then(b.peak.partial_cmp(&a.peak).unwrap_or(Ordering::Equal))
}

pub(crate) fn forecast(
    con: &Connection,
    hours: usize,
    now: NaiveDateTime,
    sigun: Option<&str>,
) -> rusqlite::Result<Value> {
    let tmfc: Option<String> =
        con.query_row("SELECT MAX(tmfc) AS t FROM fcst_rn1", [], |r| r.get(0))?;
    let Some(tmfc) = tmfc.filter(|t| !t.is_empty()) else {
        return Ok(json!({"tmfc": null, "labels": [], "emd": [], "sigun": []}));
    };
    // 발표가 늦으면 첫 예측 시각이 이미 지났다 — 지난 것은 버린다(글자 비교, 파이썬 판과 같게)
    let now_h = now.format("%Y%m%d%H").to_string();
    let tmefs: Vec<String> = con
        .prepare("SELECT DISTINCT tmef FROM fcst_rn1 WHERE tmfc=?1 ORDER BY tmef")?
        .query_map([&tmfc], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter(|t| *t > now_h)
        .take(hours)
        .collect();
    let idx: HashMap<&str, usize> = tmefs
        .iter()
        .enumerate()
        .map(|(i, t)| (t.as_str(), i))
        .collect();

    // 읍면동 차례는 DB 가 준 차례(파이썬 dict) — 동률이 많아 정렬 뒤 차례가 여기에 달린다
    let mut list: Vec<Emd> = Vec::new();
    let mut at: HashMap<(String, String), usize> = HashMap::new();
    let mut st = con.prepare("SELECT tmef, sigun, emd, rn1 FROM fcst_rn1 WHERE tmfc=?1")?;
    let rows = st.query_map([&tmfc], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, f64>(3)?,
        ))
    })?;
    for r in rows {
        let (tmef, sg, emd, rn1) = r?;
        let Some(&i) = idx.get(tmef.as_str()) else {
            continue;
        };
        let k = *at.entry((sg.clone(), emd.clone())).or_insert_with(|| {
            list.push(Emd {
                sigun: sg,
                emd,
                d: vec![0.0; tmefs.len()],
                sum: 0.0,
                peak: 0.0,
            });
            list.len() - 1
        });
        list[k].d[i] = rn1;
    }
    for e in &mut list {
        e.sum = round1(py::sum(e.d.iter().copied()));
        e.peak = e.d.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    }
    list.sort_by(by_rain);

    let mut sig: Vec<&Emd> = ORDER
        .iter()
        .filter_map(|s| list.iter().find(|e| e.sigun == *s))
        .collect();
    sig.sort_by(|a, b| by_rain(a, b));

    let mut out = json!({
        "tmfc": tmfc,
        "labels": tmefs.iter().map(|t| t.chars().skip(8).take(2).collect::<String>()).collect::<Vec<_>>(),
        "emd": list.iter().take(24).map(Emd::json).collect::<Vec<_>>(),
        "sigun": sig.iter().map(|e| e.json()).collect::<Vec<_>>(),
    });
    match sigun {
        Some("all") => out["emd_sigun"] = list.iter().map(Emd::json).collect(),
        Some(s) if !s.is_empty() => {
            let want: Vec<&str> = s
                .split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .collect();
            out["emd_sigun"] = list
                .iter()
                .filter(|e| want.contains(&e.sigun.as_str()))
                .map(Emd::json)
                .collect();
        }
        _ => {}
    }
    Ok(out)
}

/// 단기예보(3시간마다)를 이만큼(시간) 넘게 못 받았으면 묵은 것 — 두 번 거른 때
const SHORT_OLD_H: i64 = 7;

/// 예보를 얼마나 쥐고 있나 — '못 받음' 과 '비가 안 온다' 를 가르는 값. 상황판단 · AI 보고 · 현장 링크가 같이 쓴다
#[derive(Clone, Debug, Default)]
pub(crate) struct Have {
    /// 초단기예보 마지막 발표(YYYYMMDDHHMM) — 받은 적이 없으면 None
    tmfc: Option<String>,
    /// 초단기예보에서 아직 안 지난 시각 수(0~6)
    pub n: usize,
    /// 단기예보가 없거나 묵었으면 Some(마지막 발표 YYYYMMDDHH)
    short: Option<Option<String>>,
}

impl Have {
    /// `fc` 는 [`forecast`] 의 답(6시간). 단기예보는 상황판단이 쓰는 발표(다 받은 가장 최근, 없으면 값이 든 가장 최근)의 나이로 본다
    pub fn read(con: &Connection, fc: &Value, now: NaiveDateTime) -> rusqlite::Result<Self> {
        let short: Option<String> = con
            .query_row(
                "SELECT COALESCE((SELECT MAX(tmfc) FROM fcst_short_run WHERE complete=1),
                                 (SELECT MAX(tmfc) FROM fcst_short)) AS t",
                [],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        Ok(Self::of(fc, short, now))
    }

    pub(crate) fn of(fc: &Value, short: Option<String>, now: NaiveDateTime) -> Self {
        let old = short
            .as_deref()
            .and_then(tmfc_time)
            .is_none_or(|t| now - t > TimeDelta::hours(SHORT_OLD_H));
        Self {
            tmfc: fc.get("tmfc").and_then(Value::as_str).map(str::to_owned),
            n: fc
                .get("labels")
                .and_then(Value::as_array)
                .map_or(0, Vec::len),
            short: old.then_some(short),
        }
    }

    /// 앞으로 몇 시간을 아는가 — '앞으로 6시간' 의 6(예보가 몇 시간 치만 남았으면 그 수)
    pub fn hours(&self) -> usize {
        if self.n == 0 { 6 } else { self.n }
    }

    /// 초단기예보가 하나도 안 남았으면 '초단기예보를 받지 못함(마지막 발표 26일 17시)'
    pub fn vsrt_miss(&self) -> Option<String> {
        (self.n == 0).then(|| miss("초단기예보", self.tmfc.as_deref()))
    }

    /// 단기예보가 없거나 묵었으면 '단기예보를 받지 못함(마지막 발표 26일 14시)'
    pub fn short_miss(&self) -> Option<String> {
        self.short.as_ref().map(|t| miss("단기예보", t.as_deref()))
    }
}

fn tmfc_time(t: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(&format!("{:0<12}", t.get(..t.len().min(12))?), "%Y%m%d%H%M").ok()
}

fn miss(name: &str, last: Option<&str>) -> String {
    let at = last.and_then(tmfc_time).map_or(String::new(), |t| {
        let hm = if t.minute() == 0 {
            "%-d일 %-H시"
        } else {
            "%-d일 %H:%M"
        };
        format!("(마지막 발표 {})", t.format(hm))
    });
    format!("{name}를 받지 못함{at}")
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDateTime;
    use serde_json::json;

    use super::{Have, params};

    #[test]
    fn forecast_left_and_missing() {
        let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M").unwrap();
        // 정상 — 여섯 시간 다 있고 단기예보도 새것
        let fc = json!({"tmfc": "202612261700", "labels": ["18", "19", "20", "21", "22", "23"]});
        let h = Have::of(&fc, Some("2026122614".into()), t("202612261720"));
        assert_eq!((h.hours(), h.vsrt_miss(), h.short_miss()), (6, None, None));
        // 두 시간 치만 남음 — 시간 수만 바뀐다
        let fc = json!({"tmfc": "202612261700", "labels": ["22", "23"]});
        let h = Have::of(&fc, Some("2026122620".into()), t("202612262120"));
        assert_eq!((h.hours(), h.vsrt_miss()), (2, None));
        // 하루 끊김 — 둘 다 못 받음
        let fc = json!({"tmfc": "202612261700", "labels": []});
        let h = Have::of(&fc, Some("2026122614".into()), t("202612272000"));
        assert_eq!(
            h.vsrt_miss().unwrap(),
            "초단기예보를 받지 못함(마지막 발표 26일 17시)"
        );
        assert_eq!(
            h.short_miss().unwrap(),
            "단기예보를 받지 못함(마지막 발표 26일 14시)"
        );
        // 받은 적 없음
        let h = Have::of(
            &json!({"tmfc": null, "labels": []}),
            None,
            t("202612272000"),
        );
        assert_eq!(h.vsrt_miss().unwrap(), "초단기예보를 받지 못함");
        assert_eq!(h.short_miss().unwrap(), "단기예보를 받지 못함");
    }

    #[test]
    fn query() {
        assert_eq!(params(None), Some((6, None)));
        assert_eq!(
            params(Some(
                "hours=3&sigun=%ED%95%A8%EC%96%91%2C%EA%B1%B0%EC%B0%BD"
            )),
            Some((3, Some("함양,거창".into())))
        );
        for q in ["hours=7", "hours=0", "sigun=a%0A", "sigun=a&sigun=b"] {
            assert_eq!(params(Some(q)), None, "{q}");
        }
    }
}
