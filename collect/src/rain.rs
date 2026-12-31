//! AWS 강수량 수집 — 파이썬 판 app/collectors/rain.py(collect · collect_minute · fetch_hour · fetch_minute · store_minute).
//!
//! 정시(awsh.php)를 보관 깊이(설정 `rain_depth`, 기본 26시간)만큼 채우고, 마지막 정시 뒤를 매분자료(nph-aws2_min)로 보강한다.
//! 값 없는 정시는 6시간 안이면 다음 주기에 다시 묻고, 그보다 오래되면 결측으로 굳힌다.
//!
//! 파이썬 판과 다른 것(2026-12-27): 56곳 가운데 한두 곳만 온 정시를 '받았다'로 굳히던 것을 40곳([`FULL_STNS`])으로, 기온만 모두 0.0℃ 로 온 답은
//! 기온을 결측으로([`drop_zero_ta`]), 다시 받을 때는 온 값만 덮어쓴다. 메우는 깊이는 적어도 48시간, 이어 세 번 못 받으면 그 바퀴는 그만 묻는다.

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
/// 깊이 설정이 짧아도 이만큼은 거슬러 메운다 — 하루 넘게 끊겼다 돌아온 때
const DEPTH_MIN: i64 = 48;
/// 한 바퀴에 이만큼 이어서 못 받으면 나머지 정시는 다음 바퀴에
const MISS_MAX: usize = 3;
/// 강수 · 기온이 온 지점이 이보다 적으면 덜 온 정시 — 6시간 안에는 다시 묻는다(사본 709시간에서 온전한 정시는 가장 적을 때 49곳)
const FULL_STNS: i64 = 40;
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
    ws10: Option<f64>,
    wd10: Option<f64>,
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
    drop_zero_ta(&mut out);
    Ok(out)
}

/// 기온이 온 지점의 절반 넘게 정확히 0.0℃ 면 기온만 결측으로 — 정시 직후에 기온 칸이 0 으로 채워진 답이 온다(비 · 바람 · 습도는 맞다).
/// 진짜 0.0℃ 는 많아야 56곳에 6곳이었다(사본 709시간, 가짜는 7시간)
fn drop_zero_ta(rows: &mut HashMap<String, Hour>) {
    let ta = || rows.values().filter_map(|r| r.ta);
    if ta().filter(|t| *t == 0.0).count() * 2 > ta().count() {
        rows.values_mut().for_each(|r| r.ta = None);
    }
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
        out.insert(p[1].to_string(), minute_of(&p));
    }
    Ok(out)
}

/// 매분자료 한 줄 — 때 · 지점 · 풍향1 풍속1 · 순간 풍향 풍속 · 10분 풍향 풍속 · 기온 · 감우 · 강수 15분 60분 12시간 일
fn minute_of(p: &[&str]) -> Minute {
    let v = |i: usize| py::float(p[i]).filter(|f| py::above(*f, -50.0));
    Minute {
        rn_15m: v(10),
        rn_60m: v(11),
        rn_day: v(13),
        wss: v(5),
        ws10: v(7),
        wd10: v(6),
    }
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
                   (stn, tm, rn_15m, rn_60m, rn_day, wss, ws10, wd10, quality, fetched_at)
                   VALUES(?,?,?,?,?,?,?,?,?,?)",
            params![
                stn,
                tm,
                r.rn_15m,
                r.rn_60m,
                r.rn_day,
                r.wss,
                r.ws10,
                r.wd10,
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
                "UPDATE obs_hourly SET ws=COALESCE(?, ws), wd=COALESCE(?, wd), hm=COALESCE(?, hm)
                   WHERE stn=? AND tm=?",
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
    let back_hours = depth(cx)?.max(DEPTH_MIN);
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
        "SELECT tm FROM obs_hourly WHERE tm >= ? GROUP BY tm
           HAVING SUM(CASE WHEN quality='ok' THEN 1 ELSE 0 END) >= ? AND COUNT(ta) >= ?",
        params![lo, FULL_STNS, FULL_STNS],
    )?;
    let old_cut = hm(sub_hours(now, RETRY_HOURS)?, "%Y-%m-%d %H:00");
    have.extend(strings(
        cx,
        "SELECT tm FROM obs_hourly WHERE tm < ? GROUP BY tm",
        [old_cut],
    )?);
    let recent = sub_hours(now, RETRY_HOURS)?;
    let top = top_of_hour(now);
    let mut missed = 0;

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
                missed += 1;
                if missed >= MISS_MAX {
                    break;
                }
                continue;
            }
        };
        missed = 0;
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
            // 다시 받은 정시 — 온 값만 덮어쓴다(먼저 받아 둔 값을 빈칸으로 지우지 않는다)
            tx.execute(
                "INSERT INTO obs_hourly
                       (stn, tm, rn_hr1, rn_day, ta, ws, wd, hm, quality, fetched_at) VALUES(?,?,?,?,?,?,?,?,?,?)
                   ON CONFLICT(stn, tm) DO UPDATE SET
                       rn_hr1=COALESCE(excluded.rn_hr1, obs_hourly.rn_hr1),
                       rn_day=COALESCE(excluded.rn_day, obs_hourly.rn_day),
                       ta=COALESCE(excluded.ta, obs_hourly.ta),
                       ws=COALESCE(excluded.ws, obs_hourly.ws),
                       wd=COALESCE(excluded.wd, obs_hourly.wd),
                       hm=COALESCE(excluded.hm, obs_hourly.hm),
                       quality=CASE WHEN excluded.quality='ok' THEN 'ok' ELSE obs_hourly.quality END,
                       fetched_at=excluded.fetched_at",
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

    /// 매분자료 칸 차례 — 2027-01-01 04:53 진주 대곡(실제 줄의 모양)
    #[test]
    fn minute_columns() {
        let t = "#START7777\n202701010453   192  327.0    5.3  323.7    9.1  336.9    4.3   -2.1  -99.9    0.0    0.5    1.0    2.5   41.6 1012.8 1016.5  -13.4\n";
        let rows = kma::parse_rows(t);
        let m = minute_of(&rows[0]);
        assert_eq!((m.wss, m.ws10, m.wd10), (Some(9.1), Some(4.3), Some(336.9)));
        assert_eq!(
            (m.rn_15m, m.rn_60m, m.rn_day),
            (Some(0.0), Some(0.5), Some(2.5))
        );
    }

    /// awsh.php 한 정시 — 앞에서 `n` 곳, 기온은 `ta`
    fn hour(tm: &str, n: usize, ta: &str) -> String {
        let mut out = String::from("# TM STN TA WD WS RN_DAY RN_HR1 HM\n");
        for s in GN_STN.iter().take(n) {
            out.push_str(&format!("{tm} {s} {ta} 27 1.5 3.0 0.5 60.0\n"));
        }
        out
    }

    /// 주소에서 tm=
    fn tm_of(url: &str) -> &str {
        let i = url.find("tm=").expect("tm") + 3;
        &url[i..i + 12]
    }

    /// (정상 지점, 기온 있는 지점, 기온 평균)
    fn state(cx: &Ctx<'_>, tm: &str) -> (i64, i64, Option<f64>) {
        cx.st
            .con
            .query_row(
                "SELECT SUM(CASE WHEN quality='ok' THEN 1 ELSE 0 END), COUNT(ta), AVG(ta)
                   FROM obs_hourly WHERE tm=?",
                [tm],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .expect("읽기")
    }

    /// 덜 온 정시 · 기온만 0 으로 온 정시는 6시간 안에 다시 받고, 온 값만 덮어쓴다. 온전한 정시는 다시 묻지 않는다
    #[tokio::test]
    async fn 덜_온_정시를_굳히지_않는다() {
        use std::sync::{
            Arc,
            atomic::{AtomicU32, Ordering},
        };
        let n = GN_STN.len();
        let round = Arc::new(AtomicU32::new(0));
        let r = round.clone();
        let b = crate::testkit::Bench::new(move |url| {
            if !url.contains("awsh.php") {
                return Some("# 없음\n".into());
            }
            let tm = tm_of(url);
            Some(match (r.load(Ordering::SeqCst), tm) {
                (0, "202612271400") => hour(tm, 1, "9.0"), // 한 곳만
                (0, "202612271300") => hour(tm, n, "0.0"), // 기온만 0
                (0, "202612270300") => hour(tm, 2, "9.0"), // 11시간 전 — 더 올 것이 없다
                (1, "202612271400") => hour(tm, n, "-99.9").replacen(" 0.5 ", " -9.9 ", 1),
                (_, "202612271200") => {
                    hour(tm, 5, "0.0")
                        + &hour(tm, n, "3.0")
                            .lines()
                            .skip(6)
                            .map(|l| format!("{l}\n"))
                            .collect::<String>()
                } // 진짜 0℃ 다섯 곳
                _ => hour(tm, n, "5.0"),
            })
        })
        .await;
        let cx = b.at("202612271437");
        collect(&cx).await.expect("수집");
        assert_eq!(b.asked("awsh.php").len(), 48, "처음에는 48시간");
        let all = n as i64;
        assert_eq!(state(&cx, "2026-12-27 14:00"), (1, 1, Some(9.0)));
        assert_eq!(
            state(&cx, "2026-12-27 13:00"),
            (all, 0, None),
            "비는 남는다"
        );
        assert_eq!(state(&cx, "2026-12-27 12:00").1, all, "진짜 0℃ 는 둔다");
        assert_eq!(state(&cx, "2026-12-27 11:00"), (all, all, Some(5.0)));

        round.store(1, Ordering::SeqCst);
        collect(&cx).await.expect("수집");
        let asked: Vec<String> = b
            .asked("awsh.php")
            .iter()
            .map(|u| tm_of(u).to_owned())
            .collect();
        assert_eq!(asked, ["202612271400", "202612271300"], "덜 온 둘만");
        assert_eq!(
            state(&cx, "2026-12-27 14:00"),
            (all, 1, Some(9.0)),
            "새 답에 없는 값은 앞의 것을 둔다"
        );
        assert_eq!(state(&cx, "2026-12-27 13:00"), (all, all, Some(5.0)));
        assert_eq!(state(&cx, "2026-12-27 03:00").0, 2, "오래된 것은 그대로");

        // 기온이 아직 모자란 하나만 다시 — 다 오면 더 묻지 않는다
        round.store(2, Ordering::SeqCst);
        collect(&cx).await.expect("수집");
        assert_eq!(b.asked("awsh.php").len(), 1);
        assert_eq!(state(&cx, "2026-12-27 14:00"), (all, all, Some(5.0)));
        collect(&cx).await.expect("수집");
        assert!(b.asked("awsh.php").is_empty(), "온전하면 묻지 않는다");
    }

    /// 이어 세 번 못 받으면 나머지 정시는 다음 바퀴에
    #[tokio::test]
    async fn 못_받으면_그_바퀴는_그만() {
        let b = crate::testkit::Bench::new(|_| None).await;
        collect(&b.at("202612271437")).await.expect("수집");
        assert_eq!(b.asked("awsh.php").len(), 6, "정시 셋 × 두 번");
        let detail: String =
            b.st.con
                .query_row("SELECT detail FROM collect_log", [], |r| r.get(0))
                .expect("기록");
        assert_eq!(detail, "정시 0건 · 보강 없음 · 깊이 48h · 실패 4");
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
