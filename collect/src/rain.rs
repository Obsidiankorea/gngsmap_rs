//! AWS 강수량 수집 — 파이썬 판 app/collectors/rain.py(collect · collect_minute · fetch_hour · fetch_minute · store_minute).
//!
//! 정시(awsh.php)를 보관 깊이(설정 `rain_depth`, 기본 26시간)만큼 채우고, 마지막 정시 뒤를 매분자료(nph-aws2_min)로 보강한다.
//! 값 없는 정시는 6시간 안이면 다음 주기에 다시 묻고, 그보다 오래되면 결측으로 굳힌다.

use std::{collections::HashMap, sync::LazyLock};

use chrono::{Duration, NaiveDateTime, Timelike};
use rusqlite::{OptionalExtension, params};

use crate::{
    Ctx, Fail,
    kma::{self, KmaError},
    py,
    pyjson::Val,
};

const RETRY_HOURS: i64 = 6;
const DEPTH_DEFAULT: i64 = 26;
const HM_BACK_HOURS: i64 = 5 * 24;
const HM_PER_RUN: i64 = 6;
/// 보관 깊이가 이보다 크면 하지 않는다 — 파이썬 판은 그만큼 기상청을 부른다(화면이 늘리는 것은 200까지)
const DEPTH_SANE: i64 = 10_000;

/// 경남 AWS 지점(파이썬 판 GN_STN) — server/data/aws_stations.json(원본 data/aws_stations.json 사본, 서버 시험이 견준다)
static GN_STN: LazyLock<Vec<String>> = LazyLock::new(|| {
    let v: serde_json::Value =
        serde_json::from_str(include_str!("../../server/data/aws_stations.json"))
            .expect("aws_stations.json");
    let mut out: Vec<String> = v["stations"]
        .as_array()
        .expect("stations")
        .iter()
        .map(|s| s["stn"].as_str().expect("stn").to_string())
        .collect();
    out.sort();
    out.dedup();
    out
});

fn gn(stn: &str) -> bool {
    GN_STN.binary_search_by(|s| s.as_str().cmp(stn)).is_ok()
}

#[derive(Clone, Copy)]
struct Hour {
    ta: Option<f64>,
    wd: Option<f64>,
    ws: Option<f64>,
    rn_day: Option<f64>,
    rn_hr1: Option<f64>,
    hm: Option<f64>,
}

#[derive(Clone, Copy)]
pub struct Minute {
    rn_15m: Option<f64>,
    rn_60m: Option<f64>,
    rn_day: Option<f64>,
    wss: Option<f64>,
}

fn hm(t: NaiveDateTime, f: &str) -> String {
    t.format(f).to_string()
}

/// rain._ta — 기온은 -50 이하만 결측
fn ta(v: &str) -> Option<f64> {
    py::float(v).filter(|f| py::above(*f, -50.0))
}

/// rain.fetch_hour — 한 정시의 경남 지점(같은 지점이 둘이면 뒤의 것)
async fn fetch_hour(cx: &Ctx<'_>, slot: NaiveDateTime) -> Result<HashMap<String, Hour>, KmaError> {
    let text = cx
        .kma
        .fetch_text(
            cx.st,
            "/api/typ01/url/awsh.php",
            &[("tm", hm(slot, "%Y%m%d%H00")), ("help", "0".into())],
            false,
        )
        .await?;
    let mut out = HashMap::new();
    for p in kma::parse_rows(&text) {
        if p.len() < 7 || !gn(p[1]) {
            continue;
        }
        out.insert(
            p[1].to_string(),
            Hour {
                ta: ta(p[2]),
                wd: kma::num(p[3]),
                ws: kma::num(p[4]),
                rn_day: kma::num(p[5]),
                rn_hr1: kma::num(p[6]),
                hm: p.get(7).and_then(|v| kma::num(v)),
            },
        );
    }
    Ok(out)
}

/// rain.fetch_minute — 매분자료. 결측 -50 이하.
pub async fn fetch_minute(
    cx: &Ctx<'_>,
    at: NaiveDateTime,
) -> Result<HashMap<String, Minute>, KmaError> {
    let text = cx
        .kma
        .fetch_text(
            cx.st,
            "/api/typ01/cgi-bin/url/nph-aws2_min",
            &[("tm2", hm(at, "%Y%m%d%H%M")), ("stn", "0".into())],
            false,
        )
        .await?;
    let mut out = HashMap::new();
    for p in kma::parse_rows(&text) {
        if p.len() < 14 || !gn(p[1]) {
            continue;
        }
        let v = |i: usize| py::float(p[i]).filter(|f| py::above(*f, -50.0));
        out.insert(
            p[1].to_string(),
            Minute {
                rn_15m: v(10),
                rn_60m: v(11),
                rn_day: v(13),
                wss: v(5),
            },
        );
    }
    Ok(out)
}

/// rain.store_minute
pub fn store_minute(
    cx: &Ctx<'_>,
    tm: &str,
    rows: &HashMap<String, Minute>,
    at: &str,
) -> Result<(), Fail> {
    let tx = cx.st.con.unchecked_transaction()?;
    for (stn, r) in rows {
        tx.execute(
            "INSERT OR REPLACE INTO obs_minute
                   (stn, tm, rn_15m, rn_60m, rn_day, wss, quality, fetched_at)
                   VALUES(?,?,?,?,?,?,?,?)",
            params![
                stn,
                tm,
                r.rn_15m,
                r.rn_60m,
                r.rn_day,
                r.wss,
                if r.rn_60m.is_some() { "ok" } else { "missing" },
                at
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub fn have_minute(cx: &Ctx<'_>, tm: &str) -> Result<bool, Fail> {
    Ok(cx
        .st
        .con
        .query_row(
            "SELECT 1 FROM obs_minute WHERE tm=? AND quality='ok' LIMIT 1",
            [tm],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// 파이썬 `int(x)` — 설정 값(json.loads 한 것)에
pub(crate) fn py_int(v: &Val) -> Result<i64, Fail> {
    let type_err = || {
        Fail::Py(format!(
            "int() argument must be a string, a bytes-like object or a real number, not '{}'",
            v.type_name()
        ))
    };
    match v {
        Val::Bool(b) => Ok(i64::from(*b)),
        Val::Int(s) => s
            .parse()
            .map_err(|_| Fail::Unsupported("i64 를 넘는 정수 설정")),
        Val::Float(f) if f.is_nan() => Err(Fail::Py("cannot convert float NaN to integer".into())),
        Val::Float(f) if f.is_infinite() => {
            Err(Fail::Py("cannot convert float infinity to integer".into()))
        }
        Val::Float(f) => {
            let t = f.trunc();
            if t.abs() >= 9.2e18 {
                return Err(Fail::Unsupported("i64 를 넘는 정수 설정"));
            }
            Ok(t as i64)
        }
        Val::Str(s) => py::int_str(s).ok_or_else(|| {
            Fail::Py(format!(
                "invalid literal for int() with base 10: {}",
                py::str_repr(s)
            ))
        }),
        Val::Null | Val::List(_) | Val::Obj(_) => Err(type_err()),
    }
}

/// rain.depth — `int(db.get_setting("rain_depth", 26))`
fn depth(cx: &Ctx<'_>) -> Result<i64, Fail> {
    match cx.st.setting("rain_depth")? {
        None | Some(None) => Ok(DEPTH_DEFAULT),
        Some(Some(v)) => py_int(&v),
    }
}

fn sub_hours(t: NaiveDateTime, h: i64) -> Result<NaiveDateTime, Fail> {
    Duration::try_hours(h)
        .and_then(|d| t.checked_sub_signed(d))
        .ok_or_else(|| Fail::Py("date value out of range".into()))
}

fn top_of_hour(t: NaiveDateTime) -> NaiveDateTime {
    t.with_minute(0)
        .and_then(|t| t.with_second(0))
        .and_then(|t| t.with_nanosecond(0))
        .expect("정시")
}

fn floor_min(t: NaiveDateTime) -> NaiveDateTime {
    t.with_second(0)
        .and_then(|t| t.with_nanosecond(0))
        .expect("분")
}

fn strings(cx: &Ctx<'_>, sql: &str, p: impl rusqlite::Params) -> Result<Vec<String>, Fail> {
    let mut stmt = cx.st.con.prepare(sql)?;
    let v = stmt
        .query_map(p, |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

/// rain._backfill_hm — 습도가 빈 정시를 다시 받아 ws · wd · hm 만 채운다
async fn backfill_hm(cx: &Ctx<'_>, failed: &mut Vec<String>) -> Result<i64, Fail> {
    let lo = hm(sub_hours(cx.now, HM_BACK_HOURS)?, "%Y-%m-%d %H:00");
    let tms = strings(
        cx,
        "SELECT tm FROM obs_hourly WHERE tm >= ? GROUP BY tm HAVING COUNT(ta) > 0 AND COUNT(hm) = 0 ORDER BY tm DESC LIMIT ?",
        params![lo, HM_PER_RUN],
    )?;
    let mut n = 0;
    for tm in tms {
        let slot = NaiveDateTime::parse_from_str(&tm, "%Y-%m-%d %H:%M").map_err(|_| {
            Fail::Py(format!(
                "time data {} does not match format '%Y-%m-%d %H:%M'",
                py::str_repr(&tm)
            ))
        })?;
        let rows = match fetch_hour(cx, slot).await {
            Ok(r) => r,
            Err(e) => {
                failed.push(format!("습도 {tm}: {e}"));
                continue;
            }
        };
        let tx = cx.st.con.unchecked_transaction()?;
        for (stn, r) in &rows {
            tx.execute(
                "UPDATE obs_hourly SET ws=?, wd=?, hm=? WHERE stn=? AND tm=?",
                params![r.ws, r.wd, r.hm, stn, tm],
            )?;
        }
        tx.commit()?;
        n += i64::from(!rows.is_empty());
    }
    Ok(n)
}

/// rain.collect
pub async fn collect(cx: &Ctx<'_>) -> Result<(), Fail> {
    let now = cx.now;
    let back_hours = depth(cx)?;
    if back_hours > DEPTH_SANE {
        return Err(Fail::Unsupported(
            "보관 깊이가 너무 크다(파이썬 판은 그만큼 기상청을 부른다)",
        ));
    }
    let at = cx.at();
    let (mut filled, mut blank, mut failed) = (0i64, 0i64, Vec::<String>::new());

    let lo = hm(sub_hours(now, back_hours)?, "%Y-%m-%d %H:00");
    let mut have = strings(
        cx,
        "SELECT tm FROM obs_hourly WHERE tm >= ? GROUP BY tm HAVING SUM(quality='ok') > 0",
        [lo],
    )?;
    let old_cut = hm(sub_hours(now, RETRY_HOURS)?, "%Y-%m-%d %H:00");
    have.extend(strings(
        cx,
        "SELECT tm FROM obs_hourly WHERE tm < ? GROUP BY tm",
        [old_cut],
    )?);
    let recent = sub_hours(now, RETRY_HOURS)?;
    let top = top_of_hour(now);

    for i in 0..back_hours.max(0) {
        let slot = sub_hours(top, i)?;
        let tm = hm(slot, "%Y-%m-%d %H:00");
        if have.contains(&tm) {
            continue;
        }
        let rows = match fetch_hour(cx, slot).await {
            Ok(r) => r,
            Err(e) => {
                failed.push(format!("{tm}: {e}"));
                continue;
            }
        };
        if rows.is_empty() && slot >= recent {
            continue; // 아직 안 올라왔다 — 다음 주기에 다시
        }
        if rows.is_empty() {
            blank += 1;
        }
        let tx = cx.st.con.unchecked_transaction()?;
        for stn in GN_STN.iter() {
            let r = rows.get(stn);
            let q = if r.is_some_and(|r| r.rn_hr1.is_some()) {
                "ok"
            } else {
                "missing"
            };
            tx.execute(
                "INSERT OR REPLACE INTO obs_hourly
                       (stn, tm, rn_hr1, rn_day, ta, ws, wd, hm, quality, fetched_at) VALUES(?,?,?,?,?,?,?,?,?,?)",
                params![
                    stn,
                    tm,
                    r.and_then(|r| r.rn_hr1),
                    r.and_then(|r| r.rn_day),
                    r.and_then(|r| r.ta),
                    r.and_then(|r| r.ws),
                    r.and_then(|r| r.wd),
                    r.and_then(|r| r.hm),
                    q,
                    at
                ],
            )?;
        }
        tx.commit()?;
        filled += 1;
    }

    let filled_hm = backfill_hm(cx, &mut failed).await?;

    // 정시 뒤 보강 — 1분 수집기가 이미 받은 시각이면 다시 부르지 않는다
    let mut minute_at: Option<String> = None;
    let mark = floor_min(now) - Duration::minutes(1);
    let mtm = hm(mark, "%Y-%m-%d %H:%M");
    if have_minute(cx, &mtm)? {
        minute_at = Some(mtm);
    } else {
        match fetch_minute(cx, mark).await {
            Ok(rows) => {
                if !rows.is_empty() {
                    store_minute(cx, &mtm, &rows, &at)?;
                    minute_at = Some(mtm);
                }
            }
            Err(e) => failed.push(format!("매분자료: {e}")),
        }
    }

    let ok = filled > 0 || minute_at.is_some();
    let mut detail = format!(
        "정시 {filled}건 · 보강 {} · 깊이 {back_hours}h",
        minute_at.as_deref().unwrap_or("없음")
    );
    if blank > 0 {
        detail.push_str(&format!(" · 빈시각 {blank}"));
    }
    if filled_hm > 0 {
        detail.push_str(&format!(" · 습도 메움 {filled_hm}"));
    }
    if !failed.is_empty() {
        detail.push_str(&format!(" · 실패 {}", failed.len()));
    }
    cx.st.log_collect("rain", ok, &at, &detail)?;
    Ok(())
}

/// rain.collect_minute — 지도 판 AWS 실시간 감시(설정 map.aws_live)를 켠 동안만
pub async fn collect_minute(cx: &Ctx<'_>) -> Result<(), Fail> {
    // db.get_setting("map", {}) → (v or {}).get("aws_live")
    let live = match cx.st.setting("map")? {
        None | Some(None) => false,
        Some(Some(v)) if !v.truthy() => false,
        Some(Some(v @ Val::Obj(_))) => v.get("aws_live").is_some_and(Val::truthy),
        Some(Some(v)) => {
            return Err(Fail::Py(format!(
                "'{}' object has no attribute 'get'",
                v.type_name()
            )));
        }
    };
    if !live {
        return Ok(()); // 끈 동안은 기상청을 부르지 않는다(기록도 남기지 않는다)
    }
    let at = cx.at();
    for back in [1, 2] {
        let mark = floor_min(cx.now) - Duration::minutes(back);
        let tm = hm(mark, "%Y-%m-%d %H:%M");
        if have_minute(cx, &tm)? {
            return Ok(());
        }
        let rows = fetch_minute(cx, mark).await?; // KmaError 는 run_one 이 실패로 적는다
        if !rows.is_empty() {
            store_minute(cx, &tm, &rows, &at)?;
            let n = rows.values().filter(|r| r.rn_60m.is_some()).count();
            cx.st.log_collect(
                "minute",
                true,
                &at,
                &format!("{} · {n}곳", py::from(&tm, 11)),
            )?;
            return Ok(());
        }
    }
    cx.st
        .log_collect("minute", false, &at, "빈 응답 — 아직 안 올라왔다")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pyjson::loads;

    #[test]
    fn stations_are_gyeongnam() {
        assert!(GN_STN.len() >= 50, "경남 AWS 56지점 남짓");
        assert!(gn("155") && !gn("108"), "창원은 있고 서울은 없다");
    }

    #[test]
    fn int_like_python() {
        let ok = |t: &str| py_int(&loads(t).expect("JSON")).ok();
        assert_eq!(ok("30"), Some(30));
        assert_eq!(ok("30.9"), Some(30));
        assert_eq!(ok("-2.5"), Some(-2));
        assert_eq!(ok("\" 48 \""), Some(48));
        assert_eq!(ok("true"), Some(1));
        let err = |t: &str| match py_int(&loads(t).expect("JSON")) {
            Err(Fail::Py(m)) => m,
            other => panic!("{other:?}"),
        };
        // 파이썬 3.13 int(json.loads(t)) 의 str(e)
        assert_eq!(err("\"x\""), "invalid literal for int() with base 10: 'x'");
        assert_eq!(
            err("\"4.5\""),
            "invalid literal for int() with base 10: '4.5'"
        );
        assert_eq!(
            err("null"),
            "int() argument must be a string, a bytes-like object or a real number, not 'NoneType'"
        );
        assert_eq!(
            err("[1]"),
            "int() argument must be a string, a bytes-like object or a real number, not 'list'"
        );
        assert_eq!(err("NaN"), "cannot convert float NaN to integer");
        assert_eq!(err("Infinity"), "cannot convert float infinity to integer");
    }
}
