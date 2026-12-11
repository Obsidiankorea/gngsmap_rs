//! GET /api/ai/emdwin · /api/ai/ante — 파이썬 판 gridview.emd_windows · emd_antecedent(격자 기준).
//!
//! 읍면동마다 1 · 3 · 12 · 24 · 48시간 누적 · 15분의 가장 큰 칸, 그리고 직전 5일(120시간) 누적. 강수 누적 카드와 같은 합
//! (정시 60분 격자를 차례로 더하고 '지금' 칸 — 일강수 증분)이다. 파이썬 판 기억(_WIN_CACHE · _ANTE_CACHE)은 그 열쇠가
//! 읽는 파일 이름(받은 정시 · 지금 칸 · 마지막 15분)이라, 한 번 저장되면 안 바뀌는 격자 파일을 다시 셈하면 같다(acc 와 같은 약속).
//!
//! 넘기는 것: AWS 면(`basis=aws` — IDW, 옮기지 않음) · 지구 자리(`pts` 가 0 아님 — 지구 좌표가 파이썬 판 메모리) ·
//! 404(정시 격자 없음) · 못 읽는 파일.

use std::net::SocketAddr;

use axum::{
    extract::{ConnectInfo, RawQuery, Request, State},
    response::Response,
};
use serde_json::{Map, Value, json};

use super::{Cx, OrPass, Q, Res, acc_keys, grid_tail, grid_tail_key, pass_on, run};
use crate::{
    AppState,
    gridnum::{self, GEO, round_n},
    ported,
};

/// 파이썬 판 main.api_grid_emdwin 의 창
pub const WINDOWS: [usize; 5] = [1, 3, 12, 24, 48];
/// 파이썬 판 gridview.ANTE_MISS_OK
const ANTE_MISS_OK: usize = 3;
const ANTE_HOURS: i64 = 120;

/// 정시 격자를 차례로 더한 것(`tot = got[0].copy(); tot = tot + f …`) + 지금 칸(`np.where(isfinite(tail), tot + tail, tot)`).
/// 받은 것이 하나도 없으면 None.
fn sum(frames: &[Option<Vec<f64>>], tail: Option<&[f64]>) -> Option<Vec<f64>> {
    let mut got = frames.iter().flatten();
    let mut tot = got.next()?.clone();
    for f in got {
        for (x, y) in tot.iter_mut().zip(f) {
            *x += y;
        }
    }
    if let Some(t) = tail {
        for (x, &y) in tot.iter_mut().zip(t) {
            if y.is_finite() {
                *x += y;
            }
        }
    }
    Some(tot)
}

/// (want 차례의 정시 격자 — 안 받은 것은 None, 지금 칸 열쇠, 지금 칸)
type Frames = (Vec<Option<Vec<f64>>>, Option<String>, Option<Vec<f64>>);

fn frames(cx: &Cx, want: &[String], have: &[String]) -> Res<Frames> {
    let mut out = Vec::with_capacity(want.len());
    for k in want {
        out.push(if have.contains(k) {
            cx.load("obs60", k)?
        } else {
            None
        });
    }
    let last = want.last().or_pass()?;
    let tk = grid_tail_key(cx, last)?;
    let tail = match &tk {
        Some(k) => Some(grid_tail(cx, last, k)?),
        None => None,
    };
    Ok((out, tk, tail))
}

/// 파이썬 판 gridview.IDW_K · IDW_POW(2 — 거리 제곱의 1제곱) · IDW_STEP
const IDW_K: usize = 8;
const IDW_STEP: usize = 2;

/// 파이썬 판 gridview.idw_surface — [(열, 행, 값)](500m 칸 좌표) → 경남 bbox 500m 면(경남 땅 밖 0).
/// 가까운 8곳(1km 칸 가운데에서) · 1/max(d², 0.25) 가중 평균 → 500m 로 늘림 → `np.round(…, 1)`.
/// ⚠️ 파이썬 판은 같은 거리의 이웃 고르기를 `np.argpartition` 에 맡긴다(차례가 정해지지 않음) — Rust 는 지점 차례(먼저 온 것)로 정한다.
/// 값 있는 관측소가 없으면 None(파이썬 판 LookupError).
pub(super) fn idw_surface(pts: &[(f64, f64, f64)]) -> Option<Vec<f64>> {
    if pts.is_empty() {
        return None;
    }
    let hb = &GEO.hr;
    let (h, w) = (hb.h, hb.w);
    let p: Vec<(f64, f64, f64)> = pts
        .iter()
        .map(|&(x, y, v)| (x - hb.i0 as f64, y - hb.j0 as f64, v))
        .collect();
    let k = IDW_K.min(p.len());
    let half = (IDW_STEP as f64 - 1.0) / 2.0;
    let (ch, cw) = (h.div_ceil(IDW_STEP), w.div_ceil(IDW_STEP));
    let mut coarse = vec![0.0; ch * cw];
    let mut near: Vec<(f64, usize)> = Vec::with_capacity(p.len());
    for (ri, row) in coarse.chunks_mut(cw).enumerate() {
        let qy = (ri * IDW_STEP) as f64 + half;
        for (ci, out) in row.iter_mut().enumerate() {
            let qx = (ci * IDW_STEP) as f64 + half;
            near.clear();
            near.extend(p.iter().enumerate().map(|(i, &(px, py, _))| {
                let (dx, dy) = (qx - px, qy - py);
                (dx * dx + dy * dy, i)
            }));
            // 가까운 k 곳 — 같은 거리는 지점 차례
            near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let (mut num, mut den) = (0.0, 0.0);
            for &(d2, i) in &near[..k] {
                let wt = 1.0 / d2.max(0.25);
                num += wt * p[i].2;
                den += wt;
            }
            *out = num / den;
        }
    }
    let mut gn = vec![false; h * w];
    for s in GEO.siguns.iter().filter(|s| s.kind == "gn") {
        for &i in s.cells() {
            gn[i] = true;
        }
    }
    let mut full = vec![0.0; h * w];
    for r in 0..h {
        for c in 0..w {
            let i = r * w + c;
            if gn[i] {
                let v = coarse[(r / IDW_STEP) * cw + c / IDW_STEP];
                full[i] = (v * 10.0).round_ties_even() / 10.0;
            }
        }
    }
    Some(full)
}

/// 파이썬 판 gridview.aws_frame(hours)["arr"] — 누적 구간의 관측소 합(기상청 + 경남 AWS, 가장 최근 매분까지)을 IDW 로. 값 있는 곳이 없으면 None.
fn aws_frame(cx: &Cx, hours: i64) -> Res<Option<Vec<f64>>> {
    let base = super::kma_gn_base()?;
    let st = super::acc_station_values(cx, hours, None, &base, super::Upto::Minute)?;
    Ok(idw_surface(&station_pts(&st, &["ok", "part"])?))
}

/// 관측소 줄(`rows`) 중 q 가 ok · part(또는 `only` 하나)이고 값이 있는 것 → (x, y, v)
pub(super) fn station_pts(st: &Map<String, Value>, qs: &[&str]) -> Res<Vec<(f64, f64, f64)>> {
    let mut pts = Vec::new();
    for s in st.get("rows").and_then(Value::as_array).or_pass()? {
        if qs.contains(&s["q"].as_str().unwrap_or_default())
            && let Some(v) = s["v"].as_f64()
        {
            pts.push((s["x"].as_f64().or_pass()?, s["y"].as_f64().or_pass()?, v));
        }
    }
    Ok(pts)
}

/// 쓴 관측소 중 경남 AWS 수(파이썬 판 n_gn — 자리가 경남 AWS 자리와 같은 것)
pub(super) fn n_gn(pts: &[(f64, f64, f64)]) -> usize {
    let gn = crate::sites::gn_sites();
    pts.iter()
        .filter(|(x, y, _)| {
            gn.iter().any(|g| {
                g["x"].as_f64().is_some_and(|gx| (x - gx).abs() < 1e-6)
                    && g["y"].as_f64().is_some_and(|gy| (y - gy).abs() < 1e-6)
            })
        })
        .count()
}

/// 파이썬 판 gridview.aws_frame(hours, since) — 층 `aws`(AWS 누적 면)
pub(super) fn aws_layer(cx: &Cx, hours: i64, since: Option<&str>) -> Res<super::Frame> {
    let base = super::kma_gn_base()?;
    let (want, _) = acc_keys(cx, hours, since)?;
    let st = super::acc_station_values(cx, hours, since, &base, super::Upto::Minute)?;
    let pts = station_pts(&st, &["ok", "part"])?;
    let live = st.get("live").and_then(Value::as_str).map(str::to_owned);
    let Some(arr) = idw_surface(&pts) else {
        return super::lookup("값이 있는 관측소가 없다");
    };
    let last = want.last().or_pass()?;
    let mut f = super::fields(vec![
        ("grid", json!("hr")),
        ("tm", json!(live.clone().unwrap_or_else(|| last.clone()))),
        ("from", json!(want[0])),
        ("n", json!(pts.len())),
        ("n_gn", json!(n_gn(&pts))),
    ]);
    if let Some(l) = live {
        f.insert("live".into(), json!(l));
    }
    Ok(super::Frame {
        grid: gridnum::Grid::Hr,
        fields: f,
        arr: super::Arr::Data(arr),
    })
}

/// 파이썬 판 gridview.aws_hour_frame(tm) — 층 `aws60`(AWS 1시간 면)
pub(super) fn aws_hour_layer(cx: &Cx, tm: Option<&str>) -> Res<super::Frame> {
    let base = super::kma_gn_base()?;
    let tm = match tm.filter(|t| !t.is_empty()) {
        Some(t) => t.to_owned(),
        None => {
            // aws_hour_now — 마지막 정시 뒤 매분자료가 있으면 그 분, 없으면 관측소 값이 든 마지막 정시
            let last = super::aws_hour_latest(cx, &base)?;
            match super::live_minute(cx, last.as_deref())?.or(last) {
                Some(t) => t,
                None => return super::lookup("관측소 정시 강수량이 아직 없다"),
            }
        }
    };
    if tm.len() != 12 || !tm.bytes().all(|b| b.is_ascii_digit()) {
        return super::lookup(format!("시각은 YYYYMMDDHHMI: {tm}"));
    }
    let mut pts = if tm.ends_with("00") {
        let st = super::station_sums(cx, std::slice::from_ref(&tm), &base, None, None)?;
        station_pts(&st, &["ok", "part"])?
    } else {
        Vec::new()
    };
    let mut live = None;
    if pts.is_empty() {
        let st = super::minute_values(cx, &tm, &base)?;
        pts = station_pts(&st, &["ok"])?;
        live = (!pts.is_empty()).then(|| tm.clone());
    }
    let Some(arr) = idw_surface(&pts) else {
        return super::lookup(if tm.ends_with("00") {
            format!("AWS 1시간 {tm} — 그 시각 관측소 값이 없다")
        } else {
            format!("AWS 1시간 {tm} — 정시도 아니고 그 분 매분자료도 없다")
        });
    };
    let mut f = super::fields(vec![
        ("grid", json!("hr")),
        ("tm", json!(tm)),
        ("n", json!(pts.len())),
        ("n_gn", json!(n_gn(&pts))),
    ]);
    if let Some(l) = live {
        f.insert("live".into(), json!(l));
    }
    Ok(super::Frame {
        grid: gridnum::Grid::Hr,
        fields: f,
        arr: super::Arr::Data(arr),
    })
}

/// 지구 칸(지역ID, 행, 열) — 파이썬 판 _pt_cells(경남 격자 밖은 뺀다). `points` = (지역ID, (위도, 경도))
fn pt_cells(points: &[(String, (f64, f64))]) -> Vec<(String, usize, usize)> {
    let hb = &GEO.hr;
    points
        .iter()
        .filter_map(|(rid, (lat, lon))| {
            let (x, y) = gridnum::hr_xy(*lon, *lat);
            let c = x.round_ties_even() as i64 - hb.i0;
            let r = y.round_ties_even() as i64 - hb.j0;
            (0 <= r && (r as usize) < hb.h && 0 <= c && (c as usize) < hb.w)
                .then(|| (rid.clone(), r as usize, c as usize))
        })
        .collect()
}

/// 칸과 둘레 8칸 중 가장 큰 값(결측 빼고) — 다 결측이면 None
fn around(a: &[f64], r: usize, c: usize) -> Option<f64> {
    let (h, w) = (GEO.hr.h, GEO.hr.w);
    let mut best: Option<f64> = None;
    for rr in r.saturating_sub(1)..(r + 2).min(h) {
        for cc in c.saturating_sub(1)..(c + 2).min(w) {
            let v = a[rr * w + cc];
            if v.is_finite() {
                best = Some(best.map_or(v, |b| b.max(v)));
            }
        }
    }
    best
}

/// 파이썬 판 gridview.emd_windows(basis, points) — basis 는 grid · aws. points 를 주면 지구 자리(`pts`)도.
pub(super) fn emd_windows(
    cx: &Cx,
    basis: &str,
    points: Option<&[(String, (f64, f64))]>,
) -> Res<Value> {
    let top = WINDOWS[WINDOWS.len() - 1];
    let cells = points.map(pt_cells).unwrap_or_default();
    let (want, have) = acc_keys(cx, top as i64, None)?;
    let (frames, tk, tail) = frames(cx, &want, &have)?;
    let k15 = cx.keys("obs15")?;
    // per — 읍면동 번호가 처음 나온 차례(파이썬 dict)
    let mut per: Vec<(u64, Map<String, Value>)> = Vec::new();
    let mut put = |id: u64, k: String, v: f64| {
        let at = match per.iter().position(|(i, _)| *i == id) {
            Some(at) => at,
            None => {
                per.push((id, Map::new()));
                per.len() - 1
            }
        };
        per[at].1.insert(k, json!(round_n(v, 1)));
    };
    let mut pts: Map<String, Value> = Map::new();
    let mut pt_put = |rid: &str, k: String, v: Value| {
        if let Value::Object(o) = pts.entry(rid.to_owned()).or_insert_with(|| json!({})) {
            o.insert(k, v);
        }
    };
    for h in WINDOWS {
        let tot = if basis == "aws" {
            match aws_frame(cx, h as i64)? {
                Some(t) => t,
                None => continue,
            }
        } else {
            let from = frames.len().saturating_sub(h);
            match sum(&frames[from..], tail.as_deref()) {
                Some(t) => t,
                None => continue,
            }
        };
        for (id, v) in gridnum::emd_max(&tot) {
            put(id, format!("{h}h"), v);
        }
        for (rid, r, c) in &cells {
            if let Some(v) = around(&tot, *r, *c) {
                pt_put(rid, format!("{h}h"), json!(round_n(v, 1)));
            }
        }
    }
    // 지난 48시간 매시(격자 — AWS 기준에서도 자취 모양은 격자로)
    for (rid, r, c) in &cells {
        let hs: Vec<Value> = frames
            .iter()
            .map(|f| match f {
                Some(a) => around(a, *r, *c).map_or(Value::Null, |v| json!(round_n(v, 1))),
                None => Value::Null,
            })
            .collect();
        pt_put(rid, "hrs".into(), Value::Array(hs));
    }
    if let Some(k) = k15.last()
        && let Some(a15) = cx.load("obs15", k)?
    {
        for (id, v) in gridnum::emd_max(&a15) {
            put(id, "15m".into(), v);
        }
        for (rid, r, c) in &cells {
            if let Some(v) = around(&a15, *r, *c) {
                pt_put(rid, "15m".into(), json!(round_n(v, 1)));
            }
        }
    }
    let rows: Vec<Value> = per
        .into_iter()
        .filter_map(|(id, vals)| {
            let e = GEO.emd(id)?;
            let mut row = Map::new();
            row.insert("sig".into(), json!(e.sigun));
            row.insert("emd".into(), json!(e.name));
            row.extend(vals);
            Some(Value::Object(row))
        })
        .collect();
    let last = want.last().or_pass()?;
    let mut out = json!({
        "tm": tk.clone().unwrap_or_else(|| last.clone()), "hourly_to": last, "tail": tk,
        "m15_tm": k15.last(), "windows": WINDOWS, "missing": want.len() - have.len(),
        "rows": rows, "basis": basis,
    });
    if points.is_some() {
        out["pts"] = Value::Object(pts);
    }
    Ok(out)
}

/// 파이썬 판 gridview.emd_antecedent(120)
pub(super) fn emd_antecedent(cx: &Cx) -> Res<Value> {
    let (want, have) = acc_keys(cx, ANTE_HOURS, None)?;
    let miss = ANTE_HOURS as usize - have.len();
    let mut out = json!({"hours": ANTE_HOURS, "have": have.len(), "want": ANTE_HOURS, "missing": miss,
        "ok": false, "from": want.first(), "to": want.last(), "rows": []});
    if want.len() < ANTE_HOURS as usize || miss > ANTE_MISS_OK {
        return Ok(out);
    }
    let (frames, tk, tail) = frames(cx, &want, &have)?;
    // 받은 것이 다 사라졌으면 파이썬 판은 got[0] 에서 IndexError(500)
    let tot = sum(&frames, tail.as_deref()).or_pass()?;
    let rows: Vec<Value> = gridnum::emd_max(&tot)
        .into_iter()
        .filter_map(|(id, v)| {
            let e = GEO.emd(id)?;
            Some(json!({"sig": e.sigun, "emd": e.name, "mm": round_n(v, 1)}))
        })
        .collect();
    out["ok"] = json!(true);
    out["tail"] = json!(tk);
    out["rows"] = json!(rows);
    Ok(out)
}

/// GET /api/ai/emdwin — `basis`(aws 만 다름) · `pts`(0 만)
pub async fn emdwin(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
    req: Request,
) -> Response {
    let Some(q) = Q::parse(query.as_deref(), &["basis", "pts"]) else {
        return pass_on(app, peer, req).await;
    };
    let aws = q.get("basis") == Some("aws");
    let pts = q.get("pts").is_some_and(|p| p != "0");
    // AWS 면 · 지구 자리는 파이썬 판 없이(GN_NO_PYTHON)만 — 지구 좌표는 Rust 지구 좌표(GN_GEOCODE) 메모리, AWS 면은 Rust IDW
    // (파이썬 판이 있으면 그 판 기억 · 메모리와 같다고 말할 수 없어 넘긴다). `pts` 는 0 · 1 만.
    if (aws || pts) && !crate::nopy::on() || q.get("pts").is_some_and(|p| p != "0" && p != "1") {
        return pass_on(app, peer, req).await;
    }
    let basis = if aws { "aws" } else { "grid" };
    run(app, peer, req, move |cx| {
        let points = if pts {
            Some(crate::geocode::exact_points(cx.con)?.or_pass()?)
        } else {
            None
        };
        Ok(ported::json(&emd_windows(cx, basis, points.as_deref())?))
    })
    .await
}

/// GET /api/ai/ante — 쿼리는 보지 않는다(파이썬 판처럼)
pub async fn ante(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    run(app, peer, req, |cx| Ok(ported::json(&emd_antecedent(cx)?))).await
}

#[cfg(test)]
mod tests {
    use super::{GEO, around, idw_surface};

    /// 관측소 하나면 경남 칸은 모두 그 값(반올림), 밖은 0 · 관측소 없음은 None
    #[test]
    fn idw_one_station() {
        assert!(idw_surface(&[]).is_none());
        let hb = &GEO.hr;
        let (x, y) = (hb.i0 as f64 + 10.0, hb.j0 as f64 + 10.0);
        let a = idw_surface(&[(x, y, 12.34)]).unwrap();
        assert_eq!(a.len(), hb.w * hb.h);
        let gn: Vec<usize> = GEO
            .siguns
            .iter()
            .filter(|s| s.kind == "gn")
            .flat_map(|s| s.cells().iter().copied())
            .collect();
        assert!(!gn.is_empty());
        assert!(gn.iter().all(|&i| a[i] == 12.3));
        let outside = (0..a.len()).find(|i| !gn.contains(i)).unwrap();
        assert_eq!(a[outside], 0.0);
    }

    /// 둘이면 가까운 쪽 값에 가깝고, 같은 거리면 가운데(가중 평균)
    #[test]
    fn idw_weights_and_ties() {
        let hb = &GEO.hr;
        let gn = GEO.siguns.iter().find(|s| s.kind == "gn").unwrap();
        let i = gn.cells()[gn.cells().len() / 2];
        let (r, c) = (i / hb.w, i % hb.w);
        // 1km 칸 가운데(파이썬 판 Q) — 관측소 둘을 그 칸에서 같은 거리에
        let (qx, qy) = ((c / 2 * 2) as f64 + 0.5, (r / 2 * 2) as f64 + 0.5);
        let p = |dx: f64, v: f64| (qx + dx + hb.i0 as f64, qy + hb.j0 as f64, v);
        let a = idw_surface(&[p(-3.0, 10.0), p(3.0, 20.0)]).unwrap();
        assert_eq!(a[i], 15.0);
        let a = idw_surface(&[p(-1.0, 10.0), p(3.0, 20.0)]).unwrap();
        assert!(a[i] < 15.0);
    }

    #[test]
    fn around_takes_max_of_neighbours() {
        let (w, h) = (GEO.hr.w, GEO.hr.h);
        let mut a = vec![f64::NAN; w * h];
        assert_eq!(around(&a, 5, 5), None);
        a[6 * w + 6] = 3.0;
        a[5 * w + 5] = 1.0;
        assert_eq!(around(&a, 5, 5), Some(3.0));
        assert_eq!(around(&a, 0, 0), None);
    }
}
