//! GET /api/bivar — 파이썬 판 app/bivar.py `build`(실황 — `case` 없음). 위키 스위치(`GN_AI_WIKI=1`) 뒤(끊는 값 · 근거 글이 위키 판정값 CSV).
//!
//! 시각(정시)마다 경남 500m 칸을 9색(이번 비 누적 3단 × 최근 1시간 3단) · 빗금 4단(앞으로 6시간) 으로 나누고 시군마다 최대값 줄.
//! 그림 셋(now RGBA · mask RGB · h1 L)과 읍면동 그림(RGB)은 **'풀어 낸 픽셀이 같다'** 약속(qpf 와 같은 규칙 — PIL 이 누른 PNG 바이트는 같게 못 만든다):
//! 모드 · 크기 · 픽셀이 같고 바이트는 다르다.
//!
//! 파이썬 판 기억 `_CACHE` 의 열쇠는 (시각들 · 초단기 발표 · 끊는 값 7개)뿐이다 — 같은 열쇠 동안 늦게 온 정시 격자 · 바뀐 판정값 CSV(근거 글 ·
//! 다른 판정값)는 옛 답에 안 들어간다. 그래서 Rust 는 **그 열쇠가 생길 수 있었던 가장 이른 때**(마지막 정시 격자 · 쓴 초단기 격자의 mtime 중 늦은 것,
//! 여유 2초)보다 뒤에 생긴(mtime · ctime) 다른 입력 — 구간의 정시 격자 · 판정값 CSV — 이 있으면 넘긴다. 파일을 고쳐 쓴 흔적(만든 때보다 2초 넘게 늦은
//! mtime, 파일 시스템이 만든 때를 알려 줄 때만)도 넘긴다. 같은 이름의 파일을 내용만 바꿔 끼우는 것은 acc 와 같은 약속(수집기는 고쳐 쓰지 않는다).
//!
//! 넘기는 것: 위키 스위치 꺼짐 · 다른 위키 폴더 · 판정값을 장담 못 함(`Rules::read`) · `case`(재현 사례 — 파이썬 판 없이(GN_NO_PYTHON)만 Rust 가 `case.rs` 로) · 404 ·
//! 못 읽는 격자 · 위의 기억 구멍.

use std::{
    collections::VecDeque,
    net::SocketAddr,
    path::Path,
    time::{Duration, SystemTime},
};

use axum::{
    extract::{ConnectInfo, RawQuery, Request, State},
    response::Response,
};
use base64::Engine;
use serde_json::{Map, Value, json};

use super::{Cx, Lookup, OrPass, Pass, Q, Res, acc_keys, acc_window, lookup, pass_on, run};
use crate::{
    AppState, grid,
    gridnum::{self, GEO, round_n},
    ported,
    wiki::{
        Wiki,
        rules::{self, Rules, csv_records},
    },
};

/// 파이썬 판 PAL · NAMES
const PAL: [[&str; 3]; 3] = [
    ["#3a414b", "#8c3f63", "#ff4f8b"],
    ["#2f6c8c", "#7b5aa6", "#c4479e"],
    ["#36b3e6", "#8f86f5", "#f05bff"],
];
const NAMES: [[&str; 3]; 3] = [
    ["평온", "비 시작", "갑자기 쏟아짐"],
    ["조금 옴 · 그침", "꾸준히 옴", "많이 오는 중"],
    ["많이 왔고 그침", "많이 왔고 계속", "많이 왔고 쏟아짐"],
];
/// 열쇠가 생긴 때와 다른 입력이 생긴 때 사이 여유
const SLACK: Duration = Duration::from_secs(2);
/// 앞으로 몇 시각(초단기 +1 ~ +6 · 빗금 창)
const AHEAD: usize = 6;

fn rgb(hex: &str) -> [u8; 3] {
    let n = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or_default();
    [n(1), n(3), n(5)]
}

/// 파이썬 판 _cls — 결측은 -1, 아니면 넘은 끊는 값 수
fn cls(v: f64, cut: &[i64]) -> i64 {
    if v.is_finite() {
        cut.iter().filter(|&&c| v >= c as f64).count() as i64
    } else {
        -1
    }
}

/// 파이썬 판 _md
fn md(t: &str) -> Res<String> {
    let n = |r: std::ops::Range<usize>| t.get(r).and_then(|s| s.parse::<u32>().ok()).or_pass();
    Ok(format!(
        "{}. {}. {}시",
        n(4..6)?,
        n(6..8)?,
        t.get(8..10).or_pass()?
    ))
}

/// `Image.fromarray(img[::-1], mode).save(b, "PNG")` → base64 — 행을 뒤집어(위가 북) PNG 로
fn png(data: &[u8], chans: usize, color: png::ColorType) -> Res<String> {
    let (w, h) = (GEO.hr.w, GEO.hr.h);
    let row = w * chans;
    let mut flipped = Vec::with_capacity(data.len());
    for r in (0..h).rev() {
        flipped.extend_from_slice(&data[r * row..(r + 1) * row]);
    }
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, u32::try_from(w)?, u32::try_from(h)?);
    enc.set_color(color);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header()?;
    wr.write_image_data(&flipped)?;
    wr.finish()?;
    Ok(base64::engine::general_purpose::STANDARD.encode(out))
}

/// 파일의 (mtime, mtime · ctime 중 늦은 것). 고쳐 쓴 흔적(만든 때보다 SLACK 넘게 늦은 mtime)이 있으면 Pass.
fn times(p: &Path) -> Res<(SystemTime, SystemTime)> {
    let m = std::fs::metadata(p)?;
    let mtime = m.modified()?;
    // 파이썬 판 없이(GN_NO_PYTHON) — 기억 구멍이 없다(늘 새로 셈)
    if !crate::nopy::on()
        && let Ok(born) = m.created()
        && mtime > born + SLACK
    {
        return Err(Pass.into());
    }
    Ok((mtime, mtime.max(rules::ctime(&m)?)))
}

/// 판정값 CSV 가 마지막으로 바뀐 때(mtime · ctime 중 늦은 것) — 손으로 고쳐 쓰는 파일이라 고쳐 쓴 흔적은 보지 않는다
fn changed(p: &Path) -> Res<SystemTime> {
    let m = std::fs::metadata(p)?;
    Ok(m.modified()?.max(rules::ctime(&m)?))
}

/// 파이썬 판 _cuts 의 근거 글 — `{r["항목"]: (r.get("근거 문서") or "", r.get("원문") or "")}`(csv.DictReader, 같은 항목은 뒤의 것).
/// 못 읽음(UTF-8 아님) · 항목 칸 없음(KeyError)은 빈 것.
fn docs(wiki: &Path) -> Res<Vec<(String, (String, String))>> {
    let bytes = match std::fs::read(wiki.join("data").join("판정값.csv")) {
        Ok(b) => b,
        // 파이썬 판 없이(GN_NO_PYTHON) — 파이썬 판 _cuts 처럼 OSError 는 빈칸
        Err(_) if crate::nopy::on() => return Ok(Vec::new()),
        Err(_) => return Err(Pass.into()),
    };
    let body = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let Ok(text) = std::str::from_utf8(body) else {
        return Ok(Vec::new());
    };
    let mut recs = csv_records(text).into_iter();
    let Some(fields) = recs.next() else {
        return Ok(Vec::new());
    };
    let col = |name: &str| fields.iter().rposition(|f| f == name);
    let mut out: Vec<(String, (String, String))> = Vec::new();
    for row in recs.filter(|r| !r.is_empty()) {
        let Some(k) = col("항목") else {
            return Ok(Vec::new()); // r["항목"] KeyError → 통째로 빈 것
        };
        // 짧은 줄은 restval None — 열쇠 None 은 판정값 이름과 같을 수 없다
        let Some(key) = row.get(k) else { continue };
        let cell = |name: &str| {
            col(name)
                .and_then(|i| row.get(i))
                .cloned()
                .unwrap_or_default()
        };
        let v = (cell("근거 문서"), cell("원문"));
        match out.iter_mut().find(|(n, _)| n == key) {
            Some(slot) => slot.1 = v,
            None => out.push((key.clone(), v)),
        }
    }
    Ok(out)
}

/// 한 시각의 원자료 — 정시(결측 NaN 그대로) · 초단기(결측 0)
enum Src {
    Obs(Option<String>),
    Vsrt(String),
    /// 재현 사례(사례, 시각) — 파이썬 판 없이만
    Case(String, String),
}

/// 파이썬 판 bivar.build(case=) — 재현 사례 전부(파이썬 판 없이만)
fn build_case(cx: &Cx, w: &Wiki, slug: &str) -> Res<Value> {
    let r = Rules::read(w.root(), SystemTime::now(), rules::FRESH).or_pass()?;
    let (tms, now_i, info) = super::case::bivar_frames(slug)?;
    let srcs: Vec<Src> = tms
        .iter()
        .map(|t| Src::Case(slug.to_owned(), t.clone()))
        .collect();
    let mut out = finish(cx, w, &r, &srcs, &tms, now_i, false)?;
    let o = out.as_object_mut().or_pass()?;
    o.extend(info);
    Ok(out)
}

/// 파이썬 판 bivar.build(case 없음)
pub(super) fn build(cx: &Cx, w: &Wiki) -> Res<Value> {
    if !Wiki::same_folder(cx.con)? {
        return Err(Pass.into());
    }
    let r = Rules::read(w.root(), SystemTime::now(), rules::FRESH).or_pass()?;
    // _live
    let (hours, since) = acc_window(cx, None, None)?;
    let (want, have) = acc_keys(cx, hours, since.as_deref())?;
    if have.is_empty() {
        return lookup("이 구간에 받은 정시 격자가 없다");
    }
    let last = want.last().or_pass()?.clone();
    let mut tms = want.clone();
    let mut srcs: Vec<Src> = want
        .iter()
        .map(|k| Src::Obs(have.contains(k).then(|| k.clone())))
        .collect();
    let run_of = grid::vsrt_run(&cx.keys("vsrt")?, None).or_pass()?;
    let tmfc = run_of.as_ref().map(|(t, _)| t.clone());
    // 열쇠가 생길 수 있었던 가장 이른 때 — 마지막 정시 · 쓴 초단기 격자의 mtime
    let mut born = times(&cx.root.join("obs60").join(format!("{last}.u16.gz")))?.0;
    if let Some((t, efs)) = run_of.as_ref().filter(|(t, _)| !t.is_empty()) {
        let pad = |e: &str| format!("{e:0<12}");
        for e in efs.iter().filter(|e| pad(e) > last).take(AHEAD) {
            let key = format!("{t}_{e}");
            let p = cx.root.join("vsrt").join(format!("{key}.u16.gz"));
            if !p.exists() {
                break;
            }
            born = born.max(times(&p)?.0);
            srcs.push(Src::Vsrt(key));
            tms.push(pad(e));
        }
    }
    // 파이썬 판 기억 구멍 — 파이썬 판 없이(GN_NO_PYTHON)는 늘 새로 세므로 보지 않는다
    if !crate::nopy::on() {
        let born = born.checked_sub(SLACK).or_pass()?;
        for k in have.iter().filter(|k| **k != last) {
            if times(&cx.root.join("obs60").join(format!("{k}.u16.gz")))?.1 > born {
                return Err(Pass.into());
            }
        }
        if changed(&w.root().join("data").join("판정값.csv"))? > born {
            return Err(Pass.into());
        }
    }
    let now_i = want.len() - 1;
    let mut out = finish(cx, w, &r, &srcs, &tms, now_i, true)?;
    let o = out.as_object_mut().or_pass()?;
    let head = [
        ("live", json!(true)),
        ("tmfc", json!(tmfc)),
        ("missing", json!(want.len() - have.len())),
        ("title", json!(format!("{}부터", md(&want[0])?))),
    ];
    for (k, v) in head {
        o.insert(k.to_owned(), v);
    }
    Ok(out)
}

/// 끊는 값 · 근거 글 · 그림 — 실황 · 사례가 같이 쓴다
fn finish(
    cx: &Cx,
    w: &Wiki,
    r: &Rules,
    srcs: &[Src],
    tms: &[String],
    now_i: usize,
    live: bool,
) -> Res<Value> {
    // _cuts
    let acc_cut = [r.get("상황전파_일"), r.get("하천_사전대피_누적")];
    let h1_cut = [r.get("상황전파_1시간"), r.get("긴급재난문자_1시간")];
    let fut_cut = [
        r.get("상황전파_1시간"),
        r.get("하천_사전대피_예보시우량"),
        r.get("산사태_사전대피_예보시우량"),
    ];
    let doc = docs(w.root())?;
    let mut v = Map::new();
    for (k, x) in &r.v {
        let d = doc.iter().find(|(n, _)| n == k).map(|(_, d)| d);
        let first = d.map(|d| d.0.as_str()).filter(|s| !s.is_empty());
        v.insert(
            (*k).to_owned(),
            json!({"v": x, "doc": first.unwrap_or("판정값"), "src": d.map_or("", |d| d.1.as_str())}),
        );
    }
    let frames = frames(cx, srcs, tms, now_i, live, &acc_cut, &h1_cut, &fut_cut)?;
    // 읍면동 그림 — R 번호 >> 8, G 번호 & 255
    let mut ed = vec![0u8; GEO.memd.len() * 3];
    for (i, &m) in GEO.memd.iter().enumerate() {
        ed[3 * i] = (m >> 8) as u8;
        ed[3 * i + 1] = (m & 255) as u8;
    }
    let mut emd = Map::new();
    for e in &GEO.emds {
        emd.insert(e.id.to_string(), json!(format!("{} {}", e.sigun, e.name)));
    }
    Ok(json!({
        "acc": acc_cut, "h1": h1_cut, "fut": fut_cut, "pal": PAL, "names": NAMES, "v": v, "now_i": now_i,
        "emd": emd, "emdpng": png(&ed, 3, png::ColorType::Rgb)?, "frames": frames,
        "w": GEO.hr.w, "h": GEO.hr.h,
    }))
}

/// 시각마다의 그림 · 줄 — 앞으로 6시각 창만 들고 차례로 읽는다(파이썬 판은 전부 들고 있다)
#[allow(clippy::too_many_arguments)]
fn frames(
    cx: &Cx,
    srcs: &[Src],
    tms: &[String],
    now_i: usize,
    live: bool,
    acc_cut: &[i64],
    h1_cut: &[i64],
    fut_cut: &[i64],
) -> Res<Vec<Value>> {
    let ncell = GEO.hr.len();
    let load = |s: &Src| -> Res<Vec<f64>> {
        Ok(match s {
            Src::Obs(None) => vec![f64::NAN; ncell],
            Src::Obs(Some(k)) => cx.load("obs60", k)?.or_pass()?,
            Src::Case(c, t) => super::case::obs(c, t)?,
            Src::Vsrt(k) => gridnum::to_hr(&cx.load("vsrt", k)?.or_pass()?)
                .into_iter()
                .map(|x| if x.is_finite() { x } else { 0.0 })
                .collect(),
        })
    };
    let msig = &GEO.msig;
    let w = GEO.hr.w;
    let mut gn = vec![false; ncell];
    let siguns: Vec<_> = GEO.siguns.iter().filter(|s| s.kind == "gn").collect();
    for s in &siguns {
        for &i in s.cells() {
            gn[i] = true;
        }
    }
    let mut edge = vec![false; ncell];
    for i in 0..ncell {
        let (r, c) = (i / w, i % w);
        edge[i] = gn[i] && ((r > 0 && msig[i] != msig[i - w]) || (c > 0 && msig[i] != msig[i - 1]));
    }
    let n = srcs.len();
    let mut win: VecDeque<Vec<f64>> = VecDeque::new();
    let mut next = 0;
    let mut acc = vec![0.0f64; ncell];
    let mut out = Vec::with_capacity(n);
    let z = |x: f64| if x.is_nan() { 0.0 } else { x };
    for (i, tm) in tms.iter().enumerate().take(n) {
        while next < n.min(i + 1 + AHEAD) {
            win.push_back(load(&srcs[next])?);
            next += 1;
        }
        let hi = win.pop_front().or_pass()?;
        let mut img = vec![0u8; ncell * 4];
        let mut mk = vec![0u8; ncell * 3];
        let mut hp = vec![0u8; ncell];
        let mut cnt = [0u64; 36];
        let mut a = vec![f64::NAN; ncell];
        let mut fm = vec![0.0f64; ncell];
        let mut ok = vec![false; ncell];
        for j in 0..ncell {
            let zi = z(hi[j]);
            acc[j] += zi;
            if hi[j].is_finite() {
                a[j] = acc[j];
            }
            // 앞으로 6시각의 가장 센 값(없으면 0)
            let mut m = f64::NEG_INFINITY;
            for f in &win {
                m = m.max(z(f[j]));
            }
            fm[j] = if win.is_empty() { 0.0 } else { m };
            let (ca, ch, cf) = (cls(a[j], acc_cut), cls(hi[j], h1_cut), cls(fm[j], fut_cut));
            ok[j] = gn[j] && ca >= 0 && ch >= 0;
            if ok[j] {
                let c = rgb(PAL[ca as usize][ch as usize]);
                img[4 * j..4 * j + 3].copy_from_slice(&c);
                img[4 * j + 3] = 255;
                mk[3 * j] = (cf * 80) as u8;
                cnt[(ca * 12 + ch * 4 + cf) as usize] += 1;
            } else if gn[j] {
                img[4 * j..4 * j + 4].copy_from_slice(&[90, 90, 90, 255]);
            }
            if edge[j] {
                img[4 * j..4 * j + 4].copy_from_slice(&[20, 22, 26, 255]);
            }
            hp[j] = (zi * 2.0).round_ties_even().clamp(0.0, 255.0) as u8;
        }
        let mut rows = Vec::new();
        for s in &siguns {
            let ix: Vec<usize> = s.cells().iter().copied().filter(|&j| ok[j]).collect();
            if ix.is_empty() {
                continue;
            }
            let mx = |v: &[f64]| ix.iter().map(|&j| v[j]).fold(f64::NEG_INFINITY, f64::max);
            let (am, hm, fmx) = (mx(&a), mx(&hi), mx(&fm));
            let over = |x: f64, cut: &[i64]| cut.iter().filter(|&&c| x >= c as f64).count();
            rows.push(json!([
                s.name,
                am.round_ties_even() as i64,
                round_n(hm, 1),
                round_n(fmx, 1),
                over(am, acc_cut),
                over(hm, h1_cut),
                over(fmx, fut_cut)
            ]));
        }
        let c3: Vec<Vec<Vec<u64>>> = (0..3)
            .map(|x| {
                (0..3)
                    .map(|y| cnt[x * 12 + y * 4..x * 12 + y * 4 + 4].to_vec())
                    .collect()
            })
            .collect();
        out.push(json!({
            "tm": tm, "fc": live && i > now_i, "now": png(&img, 4, png::ColorType::Rgba)?,
            "mask": png(&mk, 3, png::ColorType::Rgb)?, "h1": png(&hp, 1, png::ColorType::Grayscale)?,
            "c3": c3, "rows": rows, "left": AHEAD.min(n - 1 - i),
        }));
    }
    Ok(out)
}

/// GET /api/bivar — 위키 스위치가 있고 `case` 가 없거나 빈 글일 때만
pub async fn bivar(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
    req: Request,
) -> Response {
    let wiki = crate::wiki::SWITCH.get().cloned();
    let case = Q::parse(query.as_deref(), &["case"]).map(|q| q.get("case").map(str::to_owned));
    // 재현 사례는 파이썬 판 없이(GN_NO_PYTHON)만
    let case = match case {
        Some(Some(c)) if !c.is_empty() => crate::nopy::on().then_some(Some(c)),
        Some(_) => Some(None),
        None => None,
    };
    let (Some(w), Some(case)) = (wiki, case) else {
        return pass_on(app, peer, req).await;
    };
    if let Some(slug) = case {
        return run(app, peer, req, move |cx| {
            Ok(ported::json(&build_case(cx, &w, &slug)?))
        })
        .await;
    }
    // 404(Lookup) 말고는 모두 넘긴다 — 못 읽는 파일 · 사라진 파일 등은 파이썬 판이 답한다(500 이면 500)
    run(app, peer, req, move |cx| match build(cx, &w) {
        Ok(v) => Ok(ported::json(&v)),
        Err(e) if e.is::<Lookup>() => Err(e),
        Err(_) => Err(Pass.into()),
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gn_sigun_ids_are_unique_and_masks_fit() {
        // 파이썬 판 sig = {s["id"]: s["name"] …} — 같은 번호가 있으면 dict 가 접는다(Rust 는 목록 그대로)
        let ids: Vec<u64> = GEO.raw["sigun"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["kind"] == "gn")
            .map(|s| s["id"].as_u64().unwrap())
            .collect();
        let mut u = ids.clone();
        u.sort_unstable();
        u.dedup();
        assert_eq!(u.len(), ids.len());
        assert_eq!(GEO.msig.len(), GEO.hr.len());
        assert_eq!(GEO.memd.len(), GEO.hr.len());
    }

    #[test]
    fn small_pieces() {
        assert_eq!(cls(f64::NAN, &[1, 2]), -1);
        assert_eq!(cls(1.0, &[1, 2]), 1);
        assert_eq!(cls(0.99, &[1, 2]), 0);
        assert_eq!(md("202612041400").unwrap(), "12. 4. 14시");
        assert_eq!(rgb("#3a414b"), [0x3a, 0x41, 0x4b]);
    }
}
