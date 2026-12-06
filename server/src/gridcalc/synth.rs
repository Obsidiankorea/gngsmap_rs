//! 합성 격자(`test=1`) · `testrain` · 단기 오늘 · 내일 읍면동(`emdday`) — 파이썬 판 app/gridview.py 의
//! synth · frame(test) · acc_sum(test) · aws_frame(test) · aws_hour_frame(test) · _test_station_values · acc(test) ·
//! flow(test) · test_rain · emd_day. 파이썬 판 없이(GN_NO_PYTHON)만 쓴다.
//!
//! 합성 값의 끝자리는 Rust 셈(`exp` · `cos`)이다 — 비 없는 날 화면 점검용이라 파이썬 판과 같을 까닭이 없다(PORTING.md '파이썬 판 없이').
//! `emdday` 는 파이썬 판의 프로세스 기억(`_DAYC`)을 두지 않고 매번 센다 — 'siguns' 는 sigun 을 주었을 때만 목록.

use chrono::{Duration, NaiveDateTime, Timelike};
use serde_json::{Map, Value, json};

use super::{
    Arr, Cx, Frame, Kind, OrPass, Res, emdwin, fields, key_of, kma_gn_base, lookup, mark_off,
    siguns_of, span_hours, stn_of, truthy_str, with,
};
use crate::gridnum::{self, GEO, Grid, hr_xy, round_n};

/// (경도, 위도, 봉우리 비율, 반경 km) — 파이썬 판 _BLOBS
const BLOBS: [(f64, f64, f64, f64); 6] = [
    (128.60, 35.23, 1.0, 5.0),
    (128.10, 35.18, 0.55, 8.0),
    (127.85, 35.40, 0.8, 4.0),
    (128.62, 34.88, 0.4, 9.0),
    (129.03, 35.37, 0.3, 6.0),
    (128.37, 35.33, 0.45, 3.0),
];

fn peak(kind: &str) -> f64 {
    match kind {
        "obs15" => 14.0,
        "obs60" => 42.0,
        "obsday" => 180.0,
        "odam" => 38.0,
        "vsrt" => 30.0,
        "shrt_today" => 120.0,
        "shrt_tomorrow" => 60.0,
        _ => 30.0,
    }
}

/// 파이썬 판 gridproj.dfs_xy — 경위도 → 5km 칸(0부터)
fn dfs_xy(lon: f64, lat: f64) -> (f64, f64) {
    use std::f64::consts::PI;
    const D: f64 = PI / 180.0;
    let (s1, s2, o0) = (30.0 * D, 60.0 * D, 38.0 * D);
    let sn = (s1.cos() / s2.cos()).ln()
        / ((PI / 4.0 + s2 / 2.0).tan() / (PI / 4.0 + s1 / 2.0).tan()).ln();
    let sf = (PI / 4.0 + s1 / 2.0).tan().powf(sn) * s1.cos() / sn;
    let re = 6371.00877 / 5.0;
    let ro = re * sf / (PI / 4.0 + o0 / 2.0).tan().powf(sn);
    let ra = re * sf / (PI / 4.0 + lat * D / 2.0).tan().powf(sn);
    let mut th = (lon - 126.0) * D;
    if th > PI {
        th -= 2.0 * PI;
    }
    if th < -PI {
        th += 2.0 * PI;
    }
    th *= sn;
    (ra * th.sin() + 42.0, ro - ra * th.cos() + 135.0)
}

/// 파이썬 판 gridview.synth — 늘 같은 모양, off_min(지금부터 몇 분 뒤/앞)만큼 북동쪽으로 흐른다. 육지 한 조각은 결측.
pub(super) fn synth(kind: &str, grid: Grid, off_min: f64) -> Vec<f64> {
    let off = off_min.round_ties_even();
    let b = grid.bbox();
    let hr = grid == Grid::Hr;
    let step = if hr { 0.5 } else { 5.0 };
    let h = off / 60.0;
    let mut out = vec![0.0; b.len()];
    for (k, &(lon, lat, amp, rad)) in BLOBS.iter().enumerate() {
        let (dlon, dlat) = (0.10 * h, 0.035 * h);
        let a = amp * (0.55 + 0.45 * (h * 0.9 + k as f64 * 1.3).cos());
        let (x, y) = if hr {
            hr_xy(lon + dlon, lat + dlat)
        } else {
            dfs_xy(lon + dlon, lat + dlat)
        };
        for r in 0..b.h {
            let row = (r as i64 + b.j0) as f64;
            for c in 0..b.w {
                let col = (c as i64 + b.i0) as f64;
                let d2 = ((col - x).powi(2) + (row - y).powi(2)) * step * step;
                out[r * b.w + c] += a * (-d2 / (2.0 * rad * rad)).exp();
            }
        }
    }
    let p = peak(kind);
    let cut = (p * 0.01).max(0.1);
    let nd = if hr { 10.0 } else { 1.0 };
    for v in &mut out {
        *v *= p;
        if *v < cut {
            *v = 0.0;
        }
        *v = (*v * nd).round_ties_even() / nd;
    }
    if hr {
        let (x, y) = hr_xy(128.35, 35.55);
        for r in 0..b.h {
            let row = (r as i64 + b.j0) as f64;
            for c in 0..b.w {
                let col = (c as i64 + b.i0) as f64;
                if (col - x).abs() < 6.0 && (row - y).abs() < 4.0 {
                    out[r * b.w + c] = f64::NAN;
                }
            }
        }
    }
    out
}

fn floor10(t: NaiveDateTime) -> NaiveDateTime {
    let t = t
        .with_second(0)
        .and_then(|t| t.with_nanosecond(0))
        .unwrap_or(t);
    t - Duration::minutes(i64::from(t.minute() % 10))
}

/// 분(소수) — (t - now)
fn off_of(t: NaiveDateTime, now: NaiveDateTime) -> f64 {
    super::minutes(t - now)
}

fn obs60_at(k: &str, now: NaiveDateTime) -> Res<Vec<f64>> {
    Ok(synth("obs60", Grid::Hr, off_of(super::dt(k)?, now)))
}

/// 파이썬 판 _acc_keys(test) — 지어낸 정시들(마지막 = 6분 물러선 10분 칸의 정시)
fn acc_keys(cx: &Cx, hours: i64, since: Option<&str>) -> Vec<String> {
    let last = floor10(cx.now - Duration::minutes(6))
        .with_minute(0)
        .unwrap_or(cx.now);
    let n = span_hours(since, last, hours);
    (0..n)
        .rev()
        .map(|h| key_of(last - Duration::hours(h)))
        .collect()
}

/// 파이썬 판 _hour_keys(test) — 지난 하루의 정시
fn hour_keys(cx: &Cx) -> Vec<String> {
    acc_keys(cx, 24, None)
}

fn add(tot: &mut [f64], a: &[f64]) {
    for (x, y) in tot.iter_mut().zip(a) {
        *x += y;
    }
}

/// 파이썬 판 acc_sum(test) — (정시 키, 합)
fn acc_sum(cx: &Cx, hours: i64, since: Option<&str>) -> Res<(Vec<String>, Vec<f64>)> {
    let want = acc_keys(cx, hours, since);
    let mut tot = obs60_at(&want[0], cx.now)?;
    for k in &want[1..] {
        add(&mut tot, &obs60_at(k, cx.now)?);
    }
    Ok((want, tot))
}

/// 관측소 자리에서 읽은 값(비활성 지점은 뺀다) — 파이썬 판 _sampled_pts
fn sampled_pts(cx: &Cx, arr: &[f64]) -> Res<Vec<(f64, f64, f64)>> {
    let off = cx.off()?;
    let mut pts = Vec::new();
    for s in kma_gn_base()? {
        let key = s.get("key").and_then(Value::as_str).unwrap_or_default();
        let (Some(x), Some(y)) = (s["x"].as_f64(), s["y"].as_f64()) else {
            continue;
        };
        if off.contains(key) {
            continue;
        }
        if let Some(v) = at(arr, x, y).filter(|v| v.is_finite()) {
            pts.push((x, y, v));
        }
    }
    Ok(pts)
}

/// 500m 칸 (열, 행)의 값 — 파이썬 판 `round(x) - i0` · bbox 밖이면 None
fn at(arr: &[f64], x: f64, y: f64) -> Option<f64> {
    let hb = &GEO.hr;
    let c = x.round_ties_even() as i64 - hb.i0;
    let r = y.round_ties_even() as i64 - hb.j0;
    ((0..hb.h as i64).contains(&r) && (0..hb.w as i64).contains(&c))
        .then(|| arr[r as usize * hb.w + c as usize])
}

fn test_fields(mut f: Vec<(&str, Value)>) -> Map<String, Value> {
    f.push(("test", json!(true)));
    fields(f)
}

fn aws_hour(cx: &Cx, tm: Option<&str>) -> Res<Frame> {
    let tm = match truthy_str(tm) {
        Some(t) => t.to_owned(),
        None => hour_keys(cx).pop().or_pass()?,
    };
    if tm.len() != 12 || !tm.bytes().all(|b| b.is_ascii_digit()) {
        return lookup(format!("시각은 YYYYMMDDHHMI: {tm}"));
    }
    let pts = if tm.ends_with("00") {
        sampled_pts(cx, &obs60_at(&tm, cx.now)?)?
    } else {
        Vec::new()
    };
    let Some(arr) = emdwin::idw_surface(&pts) else {
        return lookup(format!("AWS 1시간 {tm} — 그 시각 관측소 값이 없다"));
    };
    Ok(Frame {
        grid: Grid::Hr,
        fields: test_fields(vec![
            ("grid", json!("hr")),
            ("tm", json!(tm)),
            ("n", json!(pts.len())),
            ("n_gn", json!(emdwin::n_gn(&pts))),
        ]),
        arr: Arr::Data(arr),
    })
}

/// 파이썬 판 gridview.frame(test=True)
pub(super) fn frame(
    cx: &Cx,
    kind: Kind,
    tm: Option<&str>,
    hours: Option<i64>,
    since: Option<&str>,
) -> Res<Frame> {
    let now = cx.now;
    match kind {
        Kind::Aws => {
            let (h, s) = super::acc_window(cx, hours, since)?;
            let (want, tot) = acc_sum(cx, h, s.as_deref())?;
            let pts = sampled_pts(cx, &tot)?;
            let Some(arr) = emdwin::idw_surface(&pts) else {
                return lookup("값이 있는 관측소가 없다");
            };
            Ok(Frame {
                grid: Grid::Hr,
                fields: test_fields(vec![
                    ("grid", json!("hr")),
                    ("tm", json!(want.last())),
                    ("from", json!(want[0])),
                    ("n", json!(pts.len())),
                    ("n_gn", json!(emdwin::n_gn(&pts))),
                ]),
                arr: Arr::Data(arr),
            })
        }
        Kind::Aws60 => aws_hour(cx, tm),
        Kind::Acc => {
            let (h, s) = super::acc_window(cx, hours, since)?;
            let (want, tot) = acc_sum(cx, h, s.as_deref())?;
            Ok(Frame {
                grid: Grid::Hr,
                fields: test_fields(vec![
                    ("grid", json!("hr")),
                    ("tm", json!(want.last())),
                    ("from", json!(want[0])),
                    ("n", json!(want.len())),
                    ("missing", json!(0)),
                ]),
                arr: Arr::Data(tot),
            })
        }
        Kind::Vsrt(n) => {
            let tm = (now + Duration::hours(n as i64))
                .format("%Y%m%d%H00")
                .to_string();
            Ok(Frame {
                grid: Grid::Dfs,
                fields: test_fields(vec![
                    ("grid", json!("dfs")),
                    ("tm", json!(tm)),
                    ("tmfc", json!(key_of(floor10(now)))),
                    ("n", json!(n)),
                ]),
                arr: Arr::Data(synth("vsrt", Grid::Dfs, n as f64 * 60.0)),
            })
        }
        Kind::Shrt(today) => {
            let d = now + Duration::days(if today { 0 } else { 1 });
            let name = if today { "shrt_today" } else { "shrt_tomorrow" };
            Ok(Frame {
                grid: Grid::Dfs,
                fields: test_fields(vec![
                    ("grid", json!("dfs")),
                    ("tm", json!(d.format("%Y%m%d").to_string())),
                    ("tmfc", json!(now.format("%Y%m%d%H").to_string())),
                    ("capped", json!(0)),
                    (
                        "hours",
                        json!([
                            d.format("%Y%m%d01").to_string(),
                            (d + Duration::days(1)).format("%Y%m%d00").to_string()
                        ]),
                    ),
                ]),
                arr: Arr::Data(synth(name, Grid::Dfs, 0.0)),
            })
        }
        Kind::Obs(store) => {
            let grid = Grid::of_store(store).or_pass()?;
            let tm = match truthy_str(tm) {
                Some(t) => t.to_owned(),
                None => key_of(floor10(now - Duration::minutes(6))),
            };
            let off = off_of(super::dt(&tm)?, now);
            Ok(Frame {
                grid,
                fields: test_fields(vec![("grid", json!(grid.name())), ("tm", json!(tm))]),
                arr: Arr::Data(synth(store, grid, off)),
            })
        }
    }
}

/// 파이썬 판 gridview._tfac — 지점마다 늘 같은 비율(0.7~1.3)
fn tfac(stn: &str) -> f64 {
    let k: i128 = if !stn.is_empty() && stn.bytes().all(|b| b.is_ascii_digit()) {
        stn.parse().unwrap_or(0)
    } else {
        stn.chars()
            .enumerate()
            .map(|(i, ch)| i128::from(u32::from(ch)) * (i as i128 + 7))
            .sum()
    };
    0.7 + 0.6 * ((k * 37).rem_euclid(100)) as f64 / 100.0
}

/// 파이썬 판 gridview._test_station_values(+ 예측 층은 자리만)
pub(super) fn stations(cx: &Cx, layer: &str, tm: Option<&str>) -> Res<Map<String, Value>> {
    let base = kma_gn_base()?;
    let kind = super::split(layer)?;
    if matches!(kind, Kind::Vsrt(_) | Kind::Shrt(_)) {
        return Ok(fields(vec![
            ("tm", json!(tm)),
            ("status", json!("forecast")),
            ("src", json!("")),
            (
                "rows",
                json!(
                    base.iter()
                        .map(|b| with(b, vec![("v", Value::Null), ("q", Value::Null)]))
                        .collect::<Vec<_>>()
                ),
            ),
        ]));
    }
    let fr = frame(cx, kind, tm, None, None)?;
    let tm = fr.fields["tm"].clone();
    let a = fr.hr(cx)?;
    let rows = base
        .iter()
        .map(|b| {
            let v = match (b["x"].as_f64(), b["y"].as_f64()) {
                (Some(x), Some(y)) => at(&a, x, y).unwrap_or(f64::NAN),
                _ => f64::NAN,
            };
            let f = tfac(stn_of(b));
            if v.is_nan() {
                with(b, vec![("v", Value::Null), ("q", json!("missing"))])
            } else {
                with(b, vec![("v", json!(round_n(v * f, 1))), ("q", json!("ok"))])
            }
        })
        .collect();
    Ok(fields(vec![
        ("tm", tm),
        ("status", json!("test")),
        ("src", json!("합성 — 실제 자료 아님")),
        ("rows", json!(mark_off(cx, rows)?)),
    ]))
}

/// 파이썬 판 gridview.acc(test=True) — 합성 누적 표
pub(super) fn acc_table(
    cx: &Cx,
    hours: i64,
    sigun: Option<&str>,
    since: Option<&str>,
) -> Res<Value> {
    let want = acc_keys(cx, hours, since);
    let frames: Vec<Vec<f64>> = want
        .iter()
        .map(|k| obs60_at(k, cx.now))
        .collect::<Res<_>>()?;
    let mut tot = frames[0].clone();
    for f in &frames[1..] {
        add(&mut tot, f);
    }
    let sg = match truthy_str(sigun) {
        Some(_) => Some(siguns_of(sigun)?),
        None => None,
    };
    let (mut rows, cells) = gridnum::acc_table(&tot, want.len(), sg.as_deref(), None);
    for (fi, f) in frames.iter().enumerate() {
        for (row, cell) in rows.iter_mut().zip(&cells) {
            if let Some(i) = cell
                && f[*i].is_finite()
            {
                row["d"][fi] = json!(round_n(f[*i], 1));
            }
        }
    }
    Ok(json!({
        "basis": "grid", "hours": want.len(), "frames": want, "tm": want.last(), "sigun": sigun,
        "missing": 0, "test": true, "src": "합성 — 실제 자료 아님", "rows": rows,
    }))
}

/// 파이썬 판 gridview.flow(test=True) — src grid · aws
pub(super) fn flow(cx: &Cx, hours: i64, step: i64, aws: bool) -> Res<Value> {
    let now = cx.now;
    let start = now - Duration::hours(hours);
    let mut frames: Vec<Value> = Vec::new();
    if aws {
        let ks = hour_keys(cx);
        let last = super::dt(ks.last().or_pass()?)?;
        for k in &ks {
            let t = super::dt(k)?;
            if start <= t && t <= last {
                frames.push(json!({"t": k, "kind": "obs", "layer": "aws60", "key": k}));
            }
        }
    } else {
        let latest = floor10(now - Duration::minutes(6));
        let mut t = latest;
        while t >= start {
            if (i64::from(t.hour()) * 60 + i64::from(t.minute())) % step == 0 || t == latest {
                let k = key_of(t);
                frames.push(json!({"t": k, "kind": "obs", "layer": "obs60", "key": k}));
            }
            t -= Duration::minutes(10);
        }
        frames.reverse();
    }
    let tmfc = key_of(floor10(now));
    for n in 1..=6i64 {
        let ef = (now + Duration::hours(n)).format("%Y%m%d%H00").to_string();
        frames.push(
            json!({"t": ef, "kind": "fcst", "layer": format!("vsrt+{n}"), "n": n,
            "key": format!("{tmfc}_{ef}"), "tmfc": tmfc}),
        );
    }
    let names = GEO.gn_names();
    let mut series: Vec<(String, Vec<Value>, Vec<Value>)> = names
        .iter()
        .cloned()
        .chain(std::iter::once("경남".to_owned()))
        .map(|s| (s, Vec::new(), Vec::new()))
        .collect();
    for f in &frames {
        let t = f["t"].as_str().unwrap_or_default();
        let a = if f["layer"] == "aws60" {
            aws_hour(cx, Some(t))?.hr(cx)?
        } else if f["kind"] == "obs" {
            obs60_at(t, now)?
        } else {
            let n = f["n"].as_i64().unwrap_or(1) as f64;
            gridnum::to_hr(&synth("vsrt", Grid::Dfs, n * 60.0))
        };
        let vals = gridnum::sigun_values(&a);
        for (s, mx, mean) in &mut series {
            let (x, y) = vals
                .iter()
                .find(|(n, _)| n == s)
                .map_or((None, None), |(_, v)| *v);
            mx.push(json!(x));
            mean.push(json!(y));
        }
    }
    let total = series.pop().or_pass()?;
    Ok(json!({
        "now": key_of(now), "start": key_of(start), "hours": hours,
        "step": if aws { 60 } else { step }, "src": if aws { "aws" } else { "grid" },
        "tmfc": tmfc, "frames": frames,
        "series": series.into_iter().map(|(s, mx, mean)| json!({"sigun": s, "max": mx, "mean": mean})).collect::<Vec<_>>(),
        "total": {"max": total.1, "mean": total.2},
    }))
}

/// 파이썬 판 gridview.flow(src="aws", test 거짓) — AWS 1시간 면을 정시마다(+ 실시간 감시면 '지금' 칸) → 초단기 +1~6h
pub(super) fn flow_aws(cx: &Cx, hours: i64) -> Res<Value> {
    let now = cx.now;
    let start = now - Duration::hours(hours);
    let base = kma_gn_base()?;
    let last = super::aws_hour_latest(cx, &base)?;
    let mut frames: Vec<Value> = Vec::new();
    if let Some(l) = &last {
        let lt = super::dt(l)?;
        for k in cx.keys("obs60")?.iter().filter(|k| k.ends_with("00")) {
            let t = super::dt(k)?;
            if start <= t && t <= lt && super::hour_has_pts(cx, k, &base)? {
                frames.push(json!({"t": k, "kind": "obs", "layer": "aws60", "key": k}));
            }
        }
    }
    if let Some(live) = super::live_minute(cx, last.as_deref())? {
        frames.push(json!({"t": live, "kind": "obs", "layer": "aws60", "key": live, "live": true}));
    }
    let (tmfc, tmefs) = match crate::grid::vsrt_run(&cx.keys("vsrt")?, None).or_pass()? {
        Some((t, efs)) => (Some(t), efs),
        None => (None, Vec::new()),
    };
    let tf = tmfc.clone().unwrap_or_default();
    for (i, ef) in tmefs.iter().take(6).enumerate() {
        let n = i + 1;
        frames.push(
            json!({"t": ef, "kind": "fcst", "layer": format!("vsrt+{n}"), "n": n,
            "key": format!("{tf}_{ef}"), "tmfc": tf}),
        );
    }
    let names = GEO.gn_names();
    let mut series: Vec<(String, Vec<Value>, Vec<Value>)> = names
        .iter()
        .cloned()
        .chain(std::iter::once("경남".to_owned()))
        .map(|s| (s, Vec::new(), Vec::new()))
        .collect();
    for f in &frames {
        let key = f["key"].as_str().unwrap_or_default();
        let vals = if f["layer"] == "aws60" {
            gridnum::sigun_values(&emdwin::aws_hour_layer(cx, Some(key))?.hr(cx)?)
        } else {
            match cx.load("vsrt", key)? {
                Some(a) => gridnum::sigun_values(&gridnum::to_hr(&a)),
                None => Vec::new(),
            }
        };
        for (s, mx, mean) in &mut series {
            let (x, y) = vals
                .iter()
                .find(|(n, _)| n == s)
                .map_or((None, None), |(_, v)| *v);
            mx.push(json!(x));
            mean.push(json!(y));
        }
    }
    let total = series.pop().or_pass()?;
    Ok(json!({
        "now": key_of(now), "start": key_of(start), "hours": hours, "step": 60, "src": "aws",
        "tmfc": tmfc, "frames": frames,
        "series": series.into_iter().map(|(s, mx, mean)| json!({"sigun": s, "max": mx, "mean": mean})).collect::<Vec<_>>(),
        "total": {"max": total.1, "mean": total.2},
    }))
}

/// 파이썬 판 gridview.test_rain — /api/rain 과 같은 모양의 합성 지점(실제 자료가 아니다)
pub(super) fn test_rain(cx: &Cx, hours: i64) -> Res<Value> {
    let now = cx.now;
    let top = super::floor_hour(now);
    let slots: Vec<NaiveDateTime> = (0..hours).rev().map(|h| top - Duration::hours(h)).collect();
    let frames: Vec<Vec<f64>> = slots
        .iter()
        .map(|t| synth("obs60", Grid::Hr, off_of(*t, now)))
        .collect();
    let mut pts: Vec<(String, String, String, f64, f64)> = Vec::new();
    for s in super::STATIONS["stations"].as_array().or_pass()? {
        let t = |k: &str| s[k].as_str().unwrap_or_default().to_owned();
        pts.push((
            t("stn"),
            t("name"),
            t("sigun"),
            s["x"].as_f64().or_pass()?,
            s["y"].as_f64().or_pass()?,
        ));
    }
    for sg in GEO.siguns.iter().filter(|s| s.kind == "gn") {
        let emds: Vec<_> = GEO
            .emds
            .iter()
            .filter(|e| e.sigun == sg.name && e.c.is_some())
            .collect();
        let stride = (emds.len() / 3).max(1);
        for e in emds.iter().step_by(stride).take(3) {
            let (x, y) = e.c.or_pass()?;
            pts.push((
                format!("T{}", e.id),
                format!("{}(가상)", e.name),
                sg.name.clone(),
                x,
                y,
            ));
        }
    }
    let mut rows = Vec::new();
    for (stn, name, sig, x, y) in &pts {
        let f = tfac(stn);
        let d: Vec<Option<f64>> = frames
            .iter()
            .map(|a| {
                at(a, *x, *y)
                    .filter(|v| v.is_finite())
                    .map(|v| round_n(v * f, 1))
            })
            .collect();
        let ok: Vec<f64> = d.iter().flatten().copied().collect();
        let mut row = json!({"stn": stn, "name": name, "sigun": sig, "rep": false, "d": d, "m60": null,
            "sum": round_n(crate::py::sum(ok.iter().copied()), 1), "bad": d.len() - ok.len()});
        if stn.starts_with('T') {
            row["pos"] = crate::sites::position(stn, name, sig).unwrap_or(Value::Null);
        }
        rows.push(row);
    }
    Ok(json!({
        "labels": slots.iter().map(|t| t.format("%H").to_string()).collect::<Vec<_>>(),
        "hours": hours, "src": "test", "src_label": "테스트", "count": rows.len(),
        "base_hour": top.format("%H:%M").to_string(), "minute_tm": null, "missing": 0, "rows": rows,
    }))
}

const DAY_WIN: [&str; 4] = ["06", "12", "18", "24"];

/// 'YYYYMMDDHH' 한 시간 → 0~3 구간(00시는 그 전날 24시)
fn win_of(tmef: &str) -> Res<usize> {
    let h: usize = tmef.get(8..10).and_then(|s| s.parse().ok()).or_pass()?;
    let h = if h == 0 { 24 } else { h };
    Ok((h - 1) / 6)
}

/// 파이썬 판 gridview.emd_day — 단기 오늘 · 내일 읍면동마다 그날 합 · 6시간 구간 합 · 매시 값
pub(super) fn emd_day(cx: &Cx, layer: &str, sigun: Option<&str>, test: bool) -> Res<Value> {
    let kind = super::split(layer)?;
    let Kind::Shrt(today) = kind else {
        return lookup(format!("단기 오늘·내일만: {layer}"));
    };
    let mut sg = siguns_of(sigun)?;
    if sg.is_empty() {
        sg = GEO.gn_names();
    }
    let now = cx.now;
    let day = (now + Duration::days(if today { 0 } else { 1 }))
        .format("%Y%m%d")
        .to_string();
    let (tmfc, times, hourly): (String, Vec<String>, Vec<Vec<f64>>) = if test {
        let tot = synth(layer, Grid::Dfs, 0.0);
        let d0 = super::fixed(&day).or_pass()?;
        let times = (1..=24)
            .map(|h| (d0 + Duration::hours(h)).format("%Y%m%d%H").to_string())
            .collect();
        let wt: Vec<f64> = (1..=24)
            .map(|h| (-((f64::from(h) - 17.0) / 5.0).powi(2)).exp())
            .collect();
        let ws: f64 = gridnum::np_sum(&wt);
        let hourly = wt
            .iter()
            .map(|w| tot.iter().map(|x| x * (w / ws)).collect())
            .collect();
        (now.format("%Y%m%d%H").to_string(), times, hourly)
    } else {
        let Some((tmfc, tmefs)) = super::shrt_run(cx, None)? else {
            return lookup("단기예보 격자가 아직 없다");
        };
        let mut hours = Vec::new();
        for t in &tmefs {
            if super::day_of(t)? == day {
                hours.push(t.clone());
            }
        }
        if hours.is_empty() {
            return lookup(format!("{tmfc} 발표분에 {day} 몫이 없다"));
        }
        let (mut times, mut hourly) = (Vec::new(), Vec::new());
        for t in hours {
            if let Some(a) = cx.load("shrt", &format!("{tmfc}_{t}"))? {
                times.push(t);
                hourly.push(a);
            }
        }
        if hourly.is_empty() {
            return lookup(format!("{tmfc} 발표분 {day} 격자를 읽지 못했다"));
        }
        (tmfc, times, hourly)
    };
    let mut wins: [Option<Vec<f64>>; 4] = Default::default();
    let mut counts = [0usize; 4];
    for (t, a) in times.iter().zip(&hourly) {
        let w = win_of(t)?;
        match &mut wins[w] {
            Some(s) => add(s, a),
            None => wins[w] = Some(a.clone()),
        }
        counts[w] += 1;
    }
    let mut tot: Option<Vec<f64>> = None;
    for w in wins.iter().flatten() {
        match &mut tot {
            Some(s) => add(s, w),
            None => tot = Some(w.clone()),
        }
    }
    let tot = tot.or_pass()?;
    let stats = |a: &[f64]| gridnum::emd_stats(&gridnum::to_hr(a), &sg);
    let total = stats(&tot);
    let per: Vec<Option<Vec<Value>>> = wins.iter().map(|w| w.as_deref().map(stats)).collect();
    let hr: Vec<Vec<Value>> = hourly.iter().map(|a| stats(a)).collect();
    let mut rows: Vec<Value> = total
        .into_iter()
        .enumerate()
        .map(|(i, mut r)| {
            r["sum"] = r["max"].clone();
            r["w"] = json!(
                per.iter()
                    .map(|p| p.as_ref().map_or(Value::Null, |p| p[i]["max"].clone()))
                    .collect::<Vec<_>>()
            );
            r["h"] = json!(hr.iter().map(|x| x[i]["max"].clone()).collect::<Vec<_>>());
            r
        })
        .collect();
    rows.sort_by(|a, b| {
        let k = |r: &Value| -r["sum"].as_f64().unwrap_or(0.0);
        k(a).total_cmp(&k(b))
    });
    Ok(json!({
        "layer": layer, "tmfc": tmfc, "day": day, "labels": DAY_WIN, "hours": counts, "times": times,
        "siguns": if truthy_str(sigun).is_some() { json!(sg) } else { json!([]) },
        "test": test, "rows": rows,
    }))
}

#[cfg(test)]
mod tests {
    use super::{dfs_xy, synth, tfac, win_of};
    use crate::gridnum::{GEO, Grid};

    #[test]
    fn projection_and_shape() {
        // 기상청 동네예보 칸(1부터) 창원 근처 — 0부터는 (89, 76) 근처
        let (x, y) = dfs_xy(128.68, 35.23);
        assert!(
            (88.0..91.0).contains(&x) && (75.0..78.0).contains(&y),
            "{x} {y}"
        );
        let a = synth("obs60", Grid::Hr, 0.0);
        assert_eq!(a.len(), GEO.hr.len());
        assert!(a.iter().any(|v| v.is_nan()));
        let mx = a
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .fold(0.0, f64::max);
        assert!(mx > 10.0 && mx <= 42.0, "{mx}");
        let d = synth("vsrt", Grid::Dfs, 60.0);
        assert_eq!(d.len(), GEO.dfs.len());
        assert!(d.iter().all(|v| v.is_finite() && v.fract() == 0.0));
    }

    #[test]
    fn small_helpers() {
        assert!((tfac("108") - (0.7 + 0.6 * ((108 * 37) % 100) as f64 / 100.0)).abs() < 1e-12);
        let f = tfac("T12");
        assert!((0.7..=1.3).contains(&f));
        assert_eq!(win_of("2026120601").unwrap(), 0);
        assert_eq!(win_of("2026120700").unwrap(), 3);
        assert_eq!(win_of("2026120613").unwrap(), 2);
    }
}
