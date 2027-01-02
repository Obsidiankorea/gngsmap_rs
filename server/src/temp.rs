//! GET /api/temp — 시군마다 매시 최저 · 평균 · 최고 기온(기상청 AWS 정시, 48시간).
//!
//! 내부망 PC(스방을 모으는 곳)에서는 스방 시군 현재기온으로 답한다(`src: "bangjae"`, 사용자 2027-01-01 '내부망일때는 내부망이어야함').
//! 스방은 시군마다 한 값이라 가운데가 그 시각 기온, 최저 · 최고는 그날 0시부터 그 시각까지다. 스방 기온이 세 시간 넘게 비면 기상청으로.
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
/// 스방 기온이 이보다 묵으면 기상청 값을 쓴다
const BJ_OLD_H: i64 = 3;

pub async fn handle(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        if gn_collect::bangjae::enabled()
            && let Some(v) = bangjae(con, crate::clock::now())?
        {
            return Ok(Some(ported::json(&v)));
        }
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

/// GET /api/temp/stations — 지점마다 오늘(0시부터) 지금 · 평균 · 최저 · 최고와 시군 예상 최저 · 최고(단기예보). 온도 막대 오른쪽 클릭 팝업
pub async fn stations(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        Ok(by_station(con, crate::clock::now())?.map(|v| ported::json(&v)))
    })
    .await
}

fn by_station(con: &Connection, now: NaiveDateTime) -> anyhow::Result<Option<Value>> {
    let Some(off) = Off::load(con)? else {
        return Ok(None);
    };
    let day = now.format("%Y-%m-%d 00:00").to_string();
    let obs = con
        .prepare(
            "SELECT stn, tm, ta FROM obs_hourly WHERE ta IS NOT NULL AND tm >= ?1 ORDER BY stn, tm",
        )?
        .query_map([&day], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<Vec<(String, String, f64)>>>()?;
    let last = obs.iter().map(|o| o.1.as_str()).max();
    let mut by: HashMap<&str, Vec<(f64, &str)>> = HashMap::new();
    for (stn, tm, ta) in &obs {
        if !off.contains(stn) && -50.0 < *ta && *ta < 60.0 && tm.len() == 16 {
            by.entry(stn).or_default().push((*ta, &tm[11..]));
        }
    }
    let hhmm = last.and_then(|t| t.get(11..));
    let mut rows: HashMap<&str, Vec<Value>> = HashMap::new();
    let mut stns: Vec<_> = by.into_iter().collect();
    stns.sort_by(|a, b| a.0.cmp(b.0));
    for (stn, l) in stns {
        let Some((name, sig)) = site(stn) else {
            continue;
        };
        let s = spread(&l);
        let cur = l.iter().find(|v| Some(v.1) == hhmm).map(|v| v.0);
        rows.entry(sig).or_default().push(
            json!({"stn": stn, "name": name, "now": cur, "avg": s[1], "lo": s[0], "lo_at": s[3], "hi": s[2], "hi_at": s[4], "n": s[5]}),
        );
    }
    Ok(Some(
        json!({"tm": last, "stations": rows, "fc": forecast(con, now)?}),
    ))
}

/// 시군마다 오늘 · 내일 예상 최저 · 최고 — { 시군: [{d, k: "lo"|"hi", at, v: 칸 평균, lo, hi: 칸 최저 · 최고, tmfc}] }
fn forecast(con: &Connection, now: NaiveDateTime) -> anyhow::Result<Value> {
    let from = now.format("%Y%m%d00").to_string();
    let got = con
        .prepare("SELECT tmef, var, x, y, val, tmfc FROM fcst_temp WHERE tmef >= ?1 ORDER BY tmef")?
        .query_map([&from], |r| {
            Ok((
                (r.get(0)?, r.get(1)?),
                (r.get(2)?, r.get(3)?),
                r.get(4)?,
                r.get(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<((String, String), (i64, i64), f64, String)>>>()?;
    let keys: BTreeSet<&(String, String)> = got.iter().map(|g| &g.0).collect();
    let mut out = serde_json::Map::new();
    for sig in ORDER.iter() {
        let Some(xy) = crate::regions::SIGUN_XY.get(*sig) else {
            continue;
        };
        let l: Vec<Value> = keys
            .iter()
            .filter_map(|k| {
                let own: Vec<_> = got
                    .iter()
                    .filter(|g| g.0 == **k && xy.contains(&g.1))
                    .collect();
                let tmfc = own.iter().map(|g| g.3.as_str()).max()?;
                let s = spread(&own.iter().map(|g| (g.2, "")).collect::<Vec<_>>());
                let kind = if k.1 == "TMN" { "lo" } else { "hi" };
                Some(json!({"at": k.0, "k": kind, "v": s[1], "lo": s[0], "hi": s[2], "tmfc": tmfc}))
            })
            .collect();
        if !l.is_empty() {
            out.insert((*sig).into(), json!(l));
        }
    }
    Ok(Value::Object(out))
}

/// 스방 시군 현재기온 — 없거나 묵었으면 None(부르는 쪽이 기상청으로)
pub(crate) fn bangjae(con: &Connection, now: NaiveDateTime) -> anyhow::Result<Option<Value>> {
    let from = (now - TimeDelta::hours(SPAN_H)).format(FMT).to_string();
    let obs = con
        .prepare("SELECT sigun, tm, ta FROM bangjae_temp WHERE tm >= ?1 ORDER BY tm, sigun")?
        .query_map([&from], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<Vec<(String, String, f64)>>>()?;
    let last = obs.last().map(|o| o.1.clone());
    let fresh = last
        .as_deref()
        .and_then(|t| NaiveDateTime::parse_from_str(t, FMT).ok())
        .is_some_and(|t| now - t <= TimeDelta::hours(BJ_OLD_H));
    if !fresh {
        return Ok(None);
    }
    let tms: BTreeSet<&str> = obs.iter().map(|o| o.1.as_str()).collect();
    let rows: Vec<Value> = ORDER
        .iter()
        .filter_map(|sig| {
            let own: Vec<(&str, f64)> = obs
                .iter()
                .filter(|o| o.0 == *sig)
                .map(|o| (o.1.as_str(), o.2))
                .collect();
            let v: Vec<Value> = tms
                .iter()
                .map(|t| {
                    let Some(ta) = own.iter().find(|o| o.0 == *t).map(|o| o.1) else {
                        return Value::Null;
                    };
                    // 그날 0시부터 그 시각까지 — '05:00' 꼴의 때를 지점 이름 자리에
                    let day: Vec<(f64, &str)> = own
                        .iter()
                        .filter(|o| o.0[..10] == t[..10] && o.0 <= *t)
                        .map(|o| (o.1, &o.0[11..]))
                        .collect();
                    let mut s = spread(&day);
                    s[1] = json!(ta);
                    s
                })
                .collect();
            (!own.is_empty()).then(|| json!({"sigun": sig, "v": v}))
        })
        .collect();
    let n = obs.iter().filter(|o| Some(&o.1) == last.as_ref()).count();
    Ok(Some(
        json!({"src": "bangjae", "tm": last, "n": n, "tms": tms, "rows": rows, "err": null}),
    ))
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

    /// 스방 — 가운데는 그 시각 기온, 최저 · 최고는 그날 0시부터. 어제 값은 섞이지 않고, 묵으면 기상청으로
    #[test]
    fn 내부망은_스방_기온으로() {
        let con = db(&[]);
        for (s, tm, ta) in [
            ("창원", "2026-12-31 23:00", -9.0),
            ("창원", "2027-01-01 00:00", -1.0),
            ("창원", "2027-01-01 05:00", -3.5),
            ("창원", "2027-01-01 07:00", -2.0),
            ("거창", "2027-01-01 07:00", -6.1),
        ] {
            con.execute(
                "INSERT INTO bangjae_temp(tm, sigun, ta, fetched_at) VALUES(?1,?2,?3,'x')",
                rusqlite::params![tm, s, ta],
            )
            .expect("넣기");
        }
        let at = |t: &str| NaiveDateTime::parse_from_str(t, FMT).expect("때");
        let v = bangjae(&con, at("2027-01-01 07:20"))
            .expect("답")
            .expect("값");
        assert_eq!(
            (&v["src"], &v["tm"], &v["n"]),
            (&json!("bangjae"), &json!("2027-01-01 07:00"), &json!(2))
        );
        assert_eq!(v["tms"].as_array().map(Vec::len), Some(4));
        let r = &row(&v, "창원")["v"];
        assert_eq!(r[0], json!([-9.0, -9.0, -9.0, "23:00", "23:00", 1]));
        assert_eq!(r[3], json!([-3.5, -2.0, -1.0, "05:00", "00:00", 3]));
        assert_eq!(row(&v, "거창")["v"][2], Value::Null);
        assert!(
            bangjae(&con, at("2027-01-01 10:30")).expect("답").is_none(),
            "묵었다"
        );
        assert!(
            bangjae(&db(&[]), at("2027-01-01 07:20"))
                .expect("답")
                .is_none()
        );
    }

    /// 지점마다 오늘 0시부터, 마지막 정시가 빠진 지점은 지금이 비고, 예보는 그 시군 칸 평균
    #[test]
    fn 지점별_오늘과_예보() {
        let (a, b) = (stn_of("산청", 0), stn_of("산청", 1));
        let con = db(&[
            (&a, "2026-12-31 23:00", -20.0),
            (&a, "2027-01-01 00:00", 1.0),
            (&a, "2027-01-01 05:00", -4.0),
            (&a, "2027-01-01 06:00", -3.0),
            (&b, "2027-01-01 05:00", -99.9),
            (&b, "2027-01-01 05:30", 2.0),
        ]);
        let xy = &crate::regions::SIGUN_XY["산청"];
        for (i, v) in [(0, -6.0), (1, -8.0)] {
            con.execute(
                "INSERT INTO fcst_temp VALUES('2027010206','TMN',?1,?2,?3,'2027010105','x')",
                rusqlite::params![xy[i].0, xy[i].1, v],
            )
            .expect("넣기");
        }
        let now = NaiveDateTime::parse_from_str("2027-01-01 06:20", FMT).expect("때");
        let v = by_station(&con, now).expect("답").expect("값");
        let s = &v["stations"]["산청"];
        assert_eq!(
            (&v["tm"], s.as_array().map(Vec::len)),
            (&json!("2027-01-01 06:00"), Some(2))
        );
        assert_eq!(s[0]["now"], -3.0);
        assert_eq!(s[0]["avg"], -2.0);
        assert_eq!(
            (&s[0]["lo"], &s[0]["lo_at"]),
            (&json!(-4.0), &json!("05:00"))
        );
        assert_eq!(
            (&s[0]["hi"], &s[0]["hi_at"]),
            (&json!(1.0), &json!("00:00"))
        );
        assert_eq!(s[1]["now"], Value::Null);
        assert_eq!(
            v["fc"]["산청"][0],
            json!({"at": "2027010206", "k": "lo", "v": -7.0, "lo": -8.0, "hi": -6.0, "tmfc": "2027010105"})
        );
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
