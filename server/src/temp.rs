//! GET /api/temp — 시군마다 매시 최저 · 평균 · 최고 기온(기상청 AWS 정시, 48시간).
//!
//! 호우 화면의 '기온' 층(시군명 색 · 왼쪽 목록)이 쓴다. 평균은 그 시군 지점들의 산술 평균 — 산 위 지점(지리산 · 가야산)도 한 곳으로 친다.
//! 이미 모아 둔 정시 자료(obs_hourly)를 읽을 뿐 기상청을 더 부르지 않는다.

use std::{collections::BTreeSet, collections::HashMap, net::SocketAddr};

use axum::{
    extract::{ConnectInfo, Request, State},
    response::Response,
};
use chrono::{NaiveDateTime, TimeDelta};
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::{
    AppState,
    obs::{ORDER, site},
    ported,
    pyval::{Off, round1},
};

const FMT: &str = "%Y-%m-%d %H:%M";
const SPAN_H: i64 = 48;

pub async fn handle(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        Ok(status(con)?.map(|v| ported::json(&v)))
    })
    .await
}

fn status(con: &Connection) -> anyhow::Result<Option<Value>> {
    let Some(off) = Off::load(con)? else {
        return Ok(None);
    };
    let last: Option<String> = con.query_row(
        "SELECT MAX(tm) FROM obs_hourly WHERE ta IS NOT NULL",
        [],
        |r| r.get(0),
    )?;
    let Some(t) = last.and_then(|t| NaiveDateTime::parse_from_str(&t, FMT).ok()) else {
        return Ok(Some(
            json!({"tm": null, "n": 0, "tms": [], "rows": [], "err": null}),
        ));
    };
    let from = (t - TimeDelta::hours(SPAN_H - 1)).format(FMT).to_string();
    let obs = con
        .prepare(
            "SELECT stn, tm, ta FROM obs_hourly WHERE ta IS NOT NULL AND tm >= ?1 ORDER BY tm, stn",
        )?
        .query_map([&from], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<Vec<(String, String, f64)>>>()?;
    let obs: Vec<_> = obs
        .into_iter()
        // 기계 고장 값(-99.9 따위)은 버린다
        .filter(|(stn, _, ta)| !off.contains(stn) && -50.0 < *ta && *ta < 60.0)
        .filter_map(|(stn, tm, ta)| site(&stn).map(|(name, sig)| (name, sig, tm, ta)))
        .collect();
    Ok(Some(build(&obs)))
}

/// (지점 이름, 시군, 시각, 기온) — 시각 차례
fn build(obs: &[(&str, &str, String, f64)]) -> Value {
    let tms: Vec<&str> = obs
        .iter()
        .map(|o| o.2.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut by: HashMap<(&str, &str), Vec<(f64, &str)>> = HashMap::new();
    for (name, sig, tm, ta) in obs {
        by.entry((sig, tm.as_str())).or_default().push((*ta, name));
    }
    let rows: Vec<Value> = ORDER
        .iter()
        .filter(|sig| tms.iter().any(|t| by.contains_key(&(**sig, *t))))
        .map(|sig| {
            let v: Vec<Value> = tms
                .iter()
                .map(|t| by.get(&(*sig, *t)).map_or(Value::Null, |l| spread(l)))
                .collect();
            json!({"sigun": sig, "v": v})
        })
        .collect();
    let last = tms.last().copied();
    json!({"tm": last, "n": obs.iter().filter(|o| Some(o.2.as_str()) == last).count(), "tms": tms, "rows": rows, "err": null})
}

/// [최저, 평균, 최고, 최저 지점, 최고 지점, 지점 수] — 같은 값이면 먼저 온 지점
fn spread(l: &[(f64, &str)]) -> Value {
    let (mut lo, mut hi, mut sum) = (l[0], l[0], 0.0);
    for v in l {
        if v.0 < lo.0 {
            lo = *v;
        }
        if v.0 > hi.0 {
            hi = *v;
        }
        sum += v.0;
    }
    json!([
        lo.0,
        round1(sum / l.len() as f64),
        hi.0,
        lo.1,
        hi.1,
        l.len()
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(rows: &[(&str, &str, f64)]) -> Connection {
        let con = Connection::open_in_memory().expect("DB");
        gn_collect::store::init(&con).expect("표");
        for (stn, tm, ta) in rows {
            con.execute(
                "INSERT INTO obs_hourly(stn, tm, ta, quality, fetched_at) VALUES(?1,?2,?3,'ok','x')",
                rusqlite::params![stn, tm, ta],
            )
            .expect("넣기");
        }
        con
    }

    fn row<'a>(v: &'a Value, sig: &str) -> &'a Value {
        v["rows"]
            .as_array()
            .and_then(|r| r.iter().find(|r| r["sigun"] == sig))
            .expect("시군")
    }

    #[test]
    fn empty() {
        let v = status(&db(&[])).expect("답").expect("값");
        assert_eq!(
            v,
            json!({"tm": null, "n": 0, "tms": [], "rows": [], "err": null})
        );
    }

    /// 시군마다 최저 · 평균 · 최고, 빠진 시각은 null, 고장 값과 48시간 앞은 뺀다
    #[test]
    fn spread_by_sigun() {
        let (a, b) = (stn_of("산청", 0), stn_of("산청", 1));
        let c = stn_of("통영", 0);
        let v = status(&db(&[
            (&a, "2026-12-30 05:00", 9.0),
            (&a, "2027-01-01 04:00", -3.0),
            (&a, "2027-01-01 05:00", -10.4),
            (&b, "2027-01-01 05:00", -3.0),
            (&c, "2027-01-01 05:00", -99.9),
            (&c, "2027-01-01 04:00", 1.5),
        ]))
        .expect("답")
        .expect("값");
        assert_eq!(v["tms"], json!(["2027-01-01 04:00", "2027-01-01 05:00"]));
        assert_eq!(v["tm"], "2027-01-01 05:00");
        assert_eq!(v["n"], 2);
        let r = &row(&v, "산청")["v"];
        assert_eq!(r[0][1], -3.0);
        assert_eq!(
            (&r[1][0], &r[1][1], &r[1][2]),
            (&json!(-10.4), &json!(-6.7), &json!(-3.0))
        );
        assert_eq!(r[1][5], 2);
        assert_eq!(row(&v, "통영")["v"][1], Value::Null);
    }

    /// 그 시군의 n 번째 지점 번호
    fn stn_of(sig: &str, n: usize) -> String {
        let mut l: Vec<String> = (1..1000)
            .map(|i| i.to_string())
            .filter(|s| site(s).is_some_and(|x| x.1 == sig))
            .collect();
        l.sort();
        l.swap_remove(n)
    }
}
