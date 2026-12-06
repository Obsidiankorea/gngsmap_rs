//! GET /api/forecast — 파이썬 판 queries.forecast: 최신 초단기 발표분의 읍면동 · 시군 예측 강수(RN1).

use std::{cmp::Ordering, collections::HashMap, net::SocketAddr};

use axum::{
    extract::{ConnectInfo, RawQuery, Request, State},
    response::Response,
};
use chrono::NaiveDateTime;
use rusqlite::Connection;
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

#[cfg(test)]
mod tests {
    use super::params;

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
