//! 재현 사례(`case=`) — 파이썬 판 app/gridcase.py 의 frame · stations · acc_rows 와 gridview.emd(case) · bivar._case.
//! 사례 격자(500m 60분, 매시)는 `server/data/cases/map/{사례}/obs60` 파일을 바이너리에 넣었다(`case_files.rs`).
//! 파이썬 판 없이(GN_NO_PYTHON)만 쓴다 — 파이썬 판이 있으면 그 판이 답한다.

use std::io::Read;

use serde_json::{Map, Value, json};

use super::{Arr, Frame, OrPass, Res, case_files::OBS, fields, lookup, siguns_of, truthy_str};
use crate::{
    grid,
    gridnum::{self, Grid, round_n},
};

/// 파이썬 판 gridcase._SLUG + meta.json 있음 — 아니면 Lookup
pub(super) fn meta(slug: &str) -> Res<Value> {
    let ok = !slug.is_empty()
        && slug.len() <= 64
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    match ok.then(|| grid::case_meta(slug)).transpose()?.flatten() {
        Some(m) => Ok(m),
        None => lookup(format!("모르는 사례: {slug}")),
    }
}

fn frames_of(m: &Value) -> Res<Vec<String>> {
    m.get("frames")
        .and_then(Value::as_array)
        .or_pass()?
        .iter()
        .map(|t| t.as_str().map(str::to_owned).or_pass())
        .collect()
}

fn end_of(m: &Value, tm: Option<&str>) -> Res<String> {
    match truthy_str(tm) {
        Some(t) => Ok(t.to_owned()),
        None => Ok(m.get("end").and_then(Value::as_str).or_pass()?.to_owned()),
    }
}

/// 파이썬 판 gridcase.obs — 그 시각 60분 격자(없으면 Lookup)
pub(super) fn obs(slug: &str, tm: &str) -> Res<Vec<f64>> {
    let Some((_, _, gz)) = OBS.iter().find(|(s, t, _)| *s == slug && *t == tm) else {
        return lookup(format!("{slug} {tm} 없음"));
    };
    let mut raw = Vec::new();
    flate2::read::MultiGzDecoder::new(*gz).read_to_end(&mut raw)?;
    gridnum::decode(&raw, Grid::Hr)
}

/// 파이썬 판 gridcase.acc — 처음부터 tm 까지 칸마다 더한 것(결측은 결측)
fn acc(slug: &str, frames: &[String], tm: &str) -> Res<Vec<f64>> {
    let Some(i) = frames.iter().position(|f| f == tm) else {
        return lookup(format!("{slug} {tm} 없음"));
    };
    let mut tot = obs(slug, &frames[0])?;
    for k in &frames[1..=i] {
        for (x, y) in tot.iter_mut().zip(obs(slug, k)?) {
            *x += y;
        }
    }
    Ok(tot)
}

fn check_layer(layer: &str) -> Res<()> {
    if matches!(layer, "obs60" | "acc") {
        Ok(())
    } else {
        lookup(format!("사례에는 1시간(obs60)·누적(acc)만 있다: {layer}"))
    }
}

/// 파이썬 판 gridcase.frame
pub(super) fn frame(slug: &str, layer: &str, tm: Option<&str>) -> Res<Frame> {
    let m = meta(slug)?;
    let tm = end_of(&m, tm)?;
    check_layer(layer)?;
    let (arr, mut f) = if layer == "obs60" {
        (obs(slug, &tm)?, Vec::new())
    } else {
        let start = m.get("start").cloned().or_pass()?;
        (acc(slug, &frames_of(&m)?, &tm)?, vec![("from", start)])
    };
    f.splice(
        0..0,
        [
            ("grid", json!("hr")),
            ("tm", json!(tm)),
            ("case", json!(slug)),
        ],
    );
    Ok(Frame {
        grid: Grid::Hr,
        fields: fields(f),
        arr: Arr::Data(arr),
    })
}

/// 파이썬 판 gridcase.stations — 관측소는 기상청만(base), 값은 meta['stations'] 의 매시 RN_HR1
pub(super) fn stations(
    slug: &str,
    layer: &str,
    tm: Option<&str>,
    base: &[Map<String, Value>],
) -> Res<Map<String, Value>> {
    let m = meta(slug)?;
    let tm = end_of(&m, tm)?;
    check_layer(layer)?;
    let frames = frames_of(&m)?;
    let Some(i) = frames.iter().position(|f| *f == tm) else {
        return lookup(format!("{slug} {tm} 없음"));
    };
    let with = |b: &Map<String, Value>, v: Value, q: &str| {
        let mut r = b.clone();
        r.insert("v".into(), v);
        r.insert("q".into(), json!(q));
        Value::Object(r)
    };
    let st = m.get("stations").filter(|s| super::pyval::truthy(s));
    let Some(st) = st else {
        return Ok(fields(vec![
            ("tm", json!(tm)),
            ("status", json!("none")),
            ("src", json!("")),
            (
                "rows",
                Value::Array(base.iter().map(|b| with(b, Value::Null, "none")).collect()),
            ),
        ]));
    };
    let h1 = st.get("h1").or_pass()?;
    let mut rows = Vec::new();
    for b in base {
        let stn = b.get("stn").and_then(Value::as_str).unwrap_or_default();
        let Some(h) = h1.get(stn).filter(|h| !h.is_null()) else {
            rows.push(with(b, Value::Null, "none"));
            continue;
        };
        let h = h.as_array().or_pass()?;
        let seg = if layer == "obs60" {
            &h[i.min(h.len())..(i + 1).min(h.len())]
        } else {
            &h[..(i + 1).min(h.len())]
        };
        let have: Vec<f64> = seg.iter().filter_map(Value::as_f64).collect();
        if have.is_empty() {
            rows.push(with(b, Value::Null, "missing"));
        } else {
            let v = round_n(crate::py::sum(have.iter().copied()), 1);
            let q = if have.len() == seg.len() {
                "ok"
            } else {
                "part"
            };
            rows.push(with(b, json!(v), q));
        }
    }
    Ok(fields(vec![
        ("tm", json!(tm)),
        ("status", json!("ok")),
        ("src", st.get("src").cloned().unwrap_or(Value::Null)),
        ("rows", Value::Array(rows)),
    ]))
}

/// 파이썬 판 gridcase.acc_rows — 사례 누적 표(시군 줄 또는 sigun 의 읍면동 줄)
pub(super) fn acc_rows(slug: &str, tm: Option<&str>, sigun: Option<&str>) -> Res<Value> {
    let m = meta(slug)?;
    let tm = end_of(&m, tm)?;
    let frames = frames_of(&m)?;
    let Some(i) = frames.iter().position(|f| *f == tm) else {
        return lookup(format!("{slug} {tm} 없음"));
    };
    let keys = &frames[..=i];
    let total = acc(slug, &frames, &tm)?;
    let sg = match truthy_str(sigun) {
        Some(_) => Some(siguns_of(sigun)?),
        None => None,
    };
    let (mut rows, cells) = gridnum::acc_table(&total, keys.len(), sg.as_deref(), None);
    if cells.iter().any(Option::is_some) {
        for (fi, k) in keys.iter().enumerate() {
            let f = obs(slug, k)?;
            for (row, cell) in rows.iter_mut().zip(&cells) {
                if let Some(c) = cell
                    && f[*c].is_finite()
                {
                    row["d"][fi] = json!(round_n(f[*c], 1));
                }
            }
        }
    }
    Ok(json!({
        "basis": "grid", "hours": keys.len(), "frames": keys, "tm": tm, "sigun": sigun,
        "missing": 0, "case": slug, "src": "기상청 고해상도 격자(500m) · 매시 60분 합 — 재현",
        "rows": rows,
    }))
}

/// 파이썬 판 gridview.emd(case=) — 1시간 격자를 tm 까지 hours 장 더한다
pub(super) fn emd(slug: &str, tm: Option<&str>, hours: i64) -> Res<(Vec<f64>, Map<String, Value>)> {
    let m = meta(slug)?;
    let tm = end_of(&m, tm)?;
    let frames = frames_of(&m)?;
    let Some(i) = frames.iter().position(|f| *f == tm) else {
        return lookup(format!("{slug} {tm} 없음"));
    };
    let lo = (i + 1).saturating_sub(usize::try_from(hours.max(1)).unwrap_or(1));
    let keys = &frames[lo..=i];
    let mut hr = obs(slug, &keys[0])?;
    for k in &keys[1..] {
        for (x, y) in hr.iter_mut().zip(obs(slug, k)?) {
            *x += y;
        }
    }
    let out = fields(vec![
        ("grid", json!("hr")),
        ("tm", json!(tm)),
        ("case", json!(slug)),
        ("hours", json!(keys.len())),
    ]);
    Ok((hr, out))
}

/// 파이썬 판 bivar._case — (시각들, 각 시각 격자, 지금 칸(peak), 덧붙일 칸)
pub(super) fn bivar_frames(slug: &str) -> Res<(Vec<String>, usize, Map<String, Value>)> {
    let m = meta(slug)?;
    let frames = frames_of(&m)?;
    let peak = m.get("peak").cloned().unwrap_or(Value::Null);
    let i = peak
        .as_str()
        .and_then(|p| frames.iter().position(|f| f == p))
        .unwrap_or(frames.len().saturating_sub(1));
    let info = fields(vec![
        ("live", json!(false)),
        ("title", m.get("title").cloned().or_pass()?),
        ("peak", peak),
    ]);
    Ok((frames, i, info))
}

#[cfg(test)]
mod tests {
    use super::{acc_rows, frame, meta, obs};

    #[test]
    fn case_files_and_frames() {
        assert!(meta("nope").is_err());
        assert!(meta("../x").is_err());
        let m = meta("geoje-20260816").unwrap();
        let frames = m["frames"].as_array().unwrap();
        assert_eq!(frames.len(), super::OBS.len());
        let first = frames[0].as_str().unwrap();
        let a = obs("geoje-20260816", first).unwrap();
        assert_eq!(a.len(), crate::gridnum::GEO.hr.len());
        let f = frame("geoje-20260816", "acc", None).unwrap();
        assert_eq!(f.fields["from"], m["start"]);
        assert!(frame("geoje-20260816", "obs15", None).is_err());
        let t = acc_rows("geoje-20260816", None, None).unwrap();
        assert_eq!(t["hours"], frames.len());
        assert_eq!(t["rows"].as_array().unwrap().len(), 18);
    }

    /// case_files.rs 표가 server/data/cases/map 폴더의 격자 파일과 같다 — 사례를 더하면 case_files.rs 를 다시 만든다
    #[test]
    fn case_files_match_folder() {
        let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/data/cases/map"));
        let mut n = 0;
        for (slug, tm, bytes) in super::OBS {
            let src =
                std::fs::read(root.join(slug).join("obs60").join(format!("{tm}.u16.gz"))).unwrap();
            assert_eq!(&src[..], bytes, "{slug} {tm}");
            n += 1;
        }
        let have = std::fs::read_dir(root.join("geoje-20260816").join("obs60"))
            .unwrap()
            .count();
        assert_eq!(n, have);
    }
}
