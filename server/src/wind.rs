//! GET /api/wind — 지점마다 지금 바람: 10분 평균(풍향 · 풍속)과 순간최대(지금 · 1시간 · 오늘).
//!
//! 강풍 화면과 호우 화면의 '바람' 층이 같이 쓴다. 자료는 기상청 매분자료(obs_minute) — 강수를 받을 때 같은 답에 실려 온 값이라
//! 기상청을 더 부르지 않는다. 매분자료에 평균 바람이 없으면(옛 판이 모은 분) 정시 값(obs_hourly)을 쓴다.

use std::{collections::HashMap, net::SocketAddr};

use axum::{
    extract::{ConnectInfo, Request, State},
    response::Response,
};
use chrono::{NaiveDateTime, TimeDelta};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

use crate::{AppState, obs::site, ported, pyval::Off};

const FMT: &str = "%Y-%m-%d %H:%M";
/// 지점의 '지금' 값으로 볼 폭 — 그 분에 빠진 지점은 이만큼 앞의 값까지 쓴다
const NOW_MIN: i64 = 10;
const SPAN_H: i64 = 24;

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

#[derive(Default)]
struct Row {
    /// 순간최대 (시각, 값) — 지금 · 1시간 · 오늘. 같은 값이면 먼저 분 때
    now: Option<(String, f64)>,
    hour: Option<(String, f64)>,
    day: Option<(String, f64)>,
    /// 10분 평균 (시각, 풍속, 풍향)
    avg: Option<(String, f64, Option<f64>)>,
    /// 정시 (시각, 풍속, 풍향) — 24시간, 시각 차례
    hourly: Vec<(String, f64, Option<f64>)>,
}

/// 기계가 낼 수 있는 풍속만(m/s) — 고장 값은 버린다
fn speed(v: Option<f64>) -> Option<f64> {
    v.filter(|v| (0.0..=90.0).contains(v))
}

fn dir(v: Option<f64>) -> Option<f64> {
    v.filter(|v| (0.0..=360.0).contains(v))
}

fn newest(con: &Connection, sql: &str) -> rusqlite::Result<Option<NaiveDateTime>> {
    let tm: Option<String> = con.query_row(sql, [], |r| r.get(0))?;
    Ok(tm.and_then(|t| NaiveDateTime::parse_from_str(&t, FMT).ok()))
}

fn status(con: &Connection) -> anyhow::Result<Option<Value>> {
    let Some(off) = Off::load(con)? else {
        return Ok(None);
    };
    let use_stn = |s: &str| site(s).is_some() && !off.contains(s);
    let mut by: HashMap<String, Row> = HashMap::new();

    let last = newest(con, "SELECT MAX(tm) FROM obs_minute WHERE wss IS NOT NULL")?;
    if let Some(last) = last {
        let key = |t: NaiveDateTime| t.format(FMT).to_string();
        let (now, hour) = (
            key(last - TimeDelta::minutes(NOW_MIN)),
            key(last - TimeDelta::minutes(60)),
        );
        let day = last.format("%Y-%m-%d 00:00").to_string();
        let from = day.as_str().min(hour.as_str());
        let mut q = con.prepare(
            "SELECT stn, tm, wss, ws10, wd10 FROM obs_minute WHERE tm >= ?1 AND tm <= ?2 ORDER BY tm",
        )?;
        let mut rows = q.query(params![from, key(last)])?;
        while let Some(r) = rows.next()? {
            let (stn, tm): (String, String) = (r.get(0)?, r.get(1)?);
            if !use_stn(&stn) {
                continue;
            }
            let s = by.entry(stn).or_default();
            if let Some(g) = speed(r.get(2)?) {
                let top = |c: &Option<(String, f64)>| c.as_ref().is_none_or(|c| g > c.1);
                if tm >= day && top(&s.day) {
                    s.day = Some((tm.clone(), g));
                }
                if tm > hour && top(&s.hour) {
                    s.hour = Some((tm.clone(), g));
                }
                if tm > now {
                    s.now = Some((tm.clone(), g));
                }
            }
            if let Some(w) = speed(r.get(3)?).filter(|_| tm > now) {
                s.avg = Some((tm, w, dir(r.get(4)?)));
            }
        }
    }

    let last_h = newest(con, "SELECT MAX(tm) FROM obs_hourly WHERE ws IS NOT NULL")?;
    let mut hours: Vec<String> = Vec::new();
    if let Some(h) = last_h {
        hours = (0..SPAN_H)
            .rev()
            .map(|i| (h - TimeDelta::hours(i)).format(FMT).to_string())
            .collect();
        let mut q = con.prepare(
            "SELECT stn, tm, ws, wd FROM obs_hourly WHERE tm >= ?1 AND tm <= ?2 AND ws IS NOT NULL ORDER BY tm",
        )?;
        let mut rows = q.query(params![hours[0], h.format(FMT).to_string()])?;
        while let Some(r) = rows.next()? {
            let stn: String = r.get(0)?;
            if let Some(w) = speed(r.get(2)?).filter(|_| use_stn(&stn)) {
                let v = (r.get(1)?, w, dir(r.get(3)?));
                by.entry(stn).or_default().hourly.push(v);
            }
        }
    }

    let mut stns: Vec<(&String, &Row)> = by.iter().collect();
    stns.sort_by(|a, b| a.0.cmp(b.0));
    let mut n = 0;
    let rows: Vec<Value> = stns
        .into_iter()
        .filter_map(|(stn, s)| {
            // 평균 바람 — 매분자료가 먼저, 없으면 가장 새 정시(그 정시가 아니면 묵은 값이라 안 쓴다)
            let hour = s.hourly.last().filter(|h| Some(&h.0) == hours.last());
            let avg = s.avg.as_ref().or(hour);
            if avg.is_none() && s.hour.is_none() {
                return None;
            }
            n += 1;
            let (name, sigun) = site(stn)?;
            let at = |v: &Option<(String, f64)>| {
                v.as_ref()
                    .map_or((Value::Null, Value::Null), |v| (json!(v.1), json!(v.0)))
            };
            let ((g, _), (g60, g60_tm), (gd, gd_tm)) = (at(&s.now), at(&s.hour), at(&s.day));
            let d: Vec<Option<f64>> = hours
                .iter()
                .map(|t| s.hourly.iter().find(|h| h.0 == *t).map(|h| h.1))
                .collect();
            Some(json!({
                "stn": stn, "name": name, "sigun": sigun,
                "ws": avg.map(|a| a.1), "wd": avg.and_then(|a| a.2), "ws_tm": avg.map(|a| &a.0),
                "g": g, "g60": g60, "g60_tm": g60_tm, "gd": gd, "gd_tm": gd_tm, "d": d,
            }))
        })
        .collect();
    let tm = last
        .into_iter()
        .chain(last_h)
        .max()
        .map(|t| t.format(FMT).to_string());
    Ok(Some(json!({"tm": tm, "n": n, "rows": rows})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let con = Connection::open_in_memory().expect("DB");
        gn_collect::store::init(&con).expect("표");
        con
    }

    fn minute(con: &Connection, stn: &str, tm: &str, wss: f64, ws: Option<f64>, wd: Option<f64>) {
        con.execute(
            "INSERT INTO obs_minute(stn, tm, wss, ws10, wd10, quality, fetched_at) VALUES(?1,?2,?3,?4,?5,'ok','x')",
            params![stn, tm, wss, ws, wd],
        )
        .expect("넣기");
    }

    fn row<'a>(v: &'a Value, stn: &str) -> &'a Value {
        v["rows"]
            .as_array()
            .and_then(|r| r.iter().find(|r| r["stn"] == stn))
            .expect("지점")
    }

    #[test]
    fn empty() {
        let v = status(&db()).expect("답").expect("값");
        assert_eq!(v, json!({"tm": null, "n": 0, "rows": []}));
    }

    /// 순간최대는 지금 · 1시간 · 오늘을 따로, 평균은 매분자료의 10분 평균
    #[test]
    fn gust_windows() {
        let con = db();
        minute(&con, "155", "2026-12-31 23:50", 30.0, None, None); // 어제 — 오늘 최대에 안 든다
        minute(&con, "155", "2027-01-01 00:10", 21.5, None, None);
        minute(&con, "155", "2027-01-01 03:20", 14.0, None, None); // 1시간 밖(딱 60분 전)
        minute(&con, "155", "2027-01-01 03:40", 12.0, None, None);
        minute(&con, "155", "2027-01-01 04:20", 7.0, Some(3.1), Some(301.0));
        minute(&con, "192", "2027-01-01 04:20", 999.0, Some(-99.9), None); // 고장 값
        minute(&con, "108", "2027-01-01 04:20", 9.0, Some(3.0), Some(10.0)); // 경남 밖
        let v = status(&con).expect("답").expect("값");
        assert_eq!(v["tm"], "2027-01-01 04:20");
        assert_eq!(v["n"], 1);
        let r = row(&v, "155");
        assert_eq!(
            (&r["g"], &r["g60"], &r["gd"]),
            (&json!(7.0), &json!(12.0), &json!(21.5))
        );
        assert_eq!(r["g60_tm"], "2027-01-01 03:40");
        assert_eq!(r["gd_tm"], "2027-01-01 00:10");
        assert_eq!(
            (&r["ws"], &r["wd"], &r["sigun"]),
            (&json!(3.1), &json!(301.0), &json!("창원"))
        );
    }

    /// 매분자료에 평균 바람이 없으면 가장 새 정시 값으로 — 그 정시에 빠진 지점은 묵은 값을 쓰지 않는다
    #[test]
    fn hourly_fallback() {
        let con = db();
        for (stn, tm, ws, wd) in [
            ("155", "2027-01-01 03:00", 2.0, 90.0),
            ("155", "2027-01-01 04:00", 5.0, 270.0),
            ("192", "2027-01-01 03:00", 6.0, 180.0),
        ] {
            con.execute(
                "INSERT INTO obs_hourly(stn, tm, ws, wd, quality, fetched_at) VALUES(?1,?2,?3,?4,'ok','x')",
                params![stn, tm, ws, wd],
            )
            .expect("넣기");
        }
        let v = status(&con).expect("답").expect("값");
        assert_eq!(v["n"], 1, "진주는 04시 값이 없다");
        let r = row(&v, "155");
        assert_eq!(
            (&r["ws"], &r["wd"], &r["g"]),
            (&json!(5.0), &json!(270.0), &Value::Null)
        );
        let d = r["d"].as_array().expect("24시간");
        assert_eq!((d.len(), &d[22], &d[23]), (24, &json!(2.0), &json!(5.0)));
    }
}
