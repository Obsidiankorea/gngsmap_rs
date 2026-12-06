//! 격자 강수 프레임 파일 — 파이썬 판 app/gridstore.py 중 수집기가 쓰는 것(crop_dfs · crop_hr · encode · save · has · prune).
//!
//! 형식: 0.1㎜ uint16 리틀엔디언, gzip(6). 0 무강수, 65535 결측. 경로 `cache/grid/{층}/{키}.u16.gz`.
//! ⚠️ gzip 머리의 시각이 파이썬 판과 달라 **압축한 파일 바이트는 다르다** — 풀어서 견준다.

use std::{io::Write, path::Path, sync::LazyLock};

use crate::store::Store;

const MISSING: u16 = 65535;
const KEEP_RUNS: usize = 3;
const KEEP_DAYS: i64 = 3;
const KEEP_HOURLY_DAYS: i64 = 9;

pub struct Dfs {
    nx: usize,
    ny: usize,
    i0: usize,
    i1: usize,
    j0: usize,
    j1: usize,
}

/// data/geo/grids.json 의 dfs 칸 — server/data/geo/grids.json 사본(서버 시험이 원본과 바이트로 견준다)
static DFS: LazyLock<Dfs> = LazyLock::new(|| {
    let g: serde_json::Value =
        serde_json::from_str(include_str!("../../server/data/geo/grids.json")).expect("grids.json");
    let d = &g["dfs"];
    let n = |v: &serde_json::Value| v.as_u64().expect("정수") as usize;
    Dfs {
        nx: n(&d["nx"]),
        ny: n(&d["ny"]),
        i0: n(&d["bbox"]["i0"]),
        i1: n(&d["bbox"]["i1"]),
        j0: n(&d["bbox"]["j0"]),
        j1: n(&d["bbox"]["j1"]),
    }
});

/// data/geo/grids.json 의 hr(500m) 상자 — (i0, i1, j0, j1)
static HR: LazyLock<(usize, usize, usize, usize)> = LazyLock::new(|| {
    let g: serde_json::Value =
        serde_json::from_str(include_str!("../../server/data/geo/grids.json")).expect("grids.json");
    let b = &g["hr"]["bbox"];
    let n = |k: &str| b[k].as_u64().expect("정수") as usize;
    assert_eq!(
        g["hr"]["nx"].as_u64(),
        Some(crate::nc::N as u64),
        "hr 격자 크기"
    );
    (n("i0"), n("i1"), n("j0"), n("j1"))
});

/// gridstore.crop_hr — 2049×2049(행 남→북) → 경남 상자
pub fn crop_hr(full: &[f64]) -> Vec<f64> {
    let (i0, i1, j0, j1) = *HR;
    let n = crate::nc::N;
    (j0..=j1)
        .flat_map(|j| full[j * n + i0..=j * n + i1].iter().copied())
        .collect()
}

/// gridstore.crop_dfs — 37,697칸 → 경남 bbox, -90 이하는 NaN. 크기가 다르면 파이썬 ValueError 글.
pub fn crop_dfs(vals: &[f64]) -> Result<Vec<f64>, String> {
    let g = &*DFS;
    if vals.len() != g.nx * g.ny {
        return Err(format!(
            "격자 크기가 {} — {} 이어야 한다",
            vals.len(),
            g.nx * g.ny
        ));
    }
    let mut out = Vec::with_capacity((g.i1 - g.i0 + 1) * (g.j1 - g.j0 + 1));
    for j in g.j0..=g.j1 {
        for i in g.i0..=g.i1 {
            let v = vals[j * g.nx + i];
            out.push(if v <= -90.0 { f64::NAN } else { v });
        }
    }
    Ok(out)
}

/// gridstore.encode — NaN · 음수 → 65535, 나머지는 ×10 짝수 반올림(np.rint) 후 0~65533
pub fn encode(arr: &[f64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(arr.len() * 2);
    for &a in arr {
        let u = if !a.is_finite() || a < 0.0 {
            MISSING
        } else {
            (a * 10.0)
                .round_ties_even()
                .clamp(0.0, f64::from(MISSING - 2)) as u16
        };
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

/// gridstore.save — 임시 파일에 쓰고 바꿔 끼운다
pub fn save(st: &Store, layer: &str, key: &str, arr: &[f64]) -> std::io::Result<()> {
    let dir = st.cache.join("grid").join(layer);
    std::fs::create_dir_all(&dir)?;
    let p = dir.join(format!("{key}.u16.gz"));
    let tmp = dir.join(format!("{key}.u16.tmp"));
    let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(6));
    z.write_all(&encode(arr))?;
    std::fs::write(&tmp, z.finish()?)?;
    std::fs::rename(&tmp, &p)
}

/// gridstore.has
pub fn has(st: &Store, layer: &str, key: &str) -> bool {
    st.cache
        .join("grid")
        .join(layer)
        .join(format!("{key}.u16.gz"))
        .exists()
}

fn keys(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut ks: Vec<String> = rd
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".u16.gz").map(str::to_string))
        .collect();
    ks.sort();
    ks
}

/// gridstore.prune — 예측 층(vsrt · shrt)은 최근 발표분 3개만
pub fn prune_runs(st: &Store, layer: &str) {
    let dir = st.cache.join("grid").join(layer);
    let ks = keys(&dir);
    let run = |k: &str| k.split('_').next().unwrap_or("").to_string();
    let mut runs: Vec<String> = ks.iter().map(|k| run(k)).collect();
    runs.sort();
    runs.dedup();
    let keep = &runs[runs.len().saturating_sub(KEEP_RUNS)..];
    for k in &ks {
        if !keep.contains(&run(k)) {
            let _ = std::fs::remove_file(dir.join(format!("{k}.u16.gz")));
        }
    }
}

/// gridstore.prune — 실측 층(obs15 · obsday · odam)은 KEEP_DAYS(3)일, obs60 은 정각만 KEEP_HOURLY_DAYS(9)일까지
pub fn prune_obs(st: &Store, layers: &[&str], now: chrono::NaiveDateTime) {
    let fmt = |d: i64| {
        (now - chrono::Duration::days(d))
            .format("%Y%m%d%H%M")
            .to_string()
    };
    let cut = fmt(KEEP_DAYS);
    let cut_h = fmt(KEEP_HOURLY_DAYS);
    for layer in layers {
        let dir = st.cache.join("grid").join(layer);
        for k in keys(&dir) {
            let gone = if *layer == "obs60" {
                k < cut_h || (k < cut && !k.ends_with("00"))
            } else {
                k < cut
            };
            if gone {
                let _ = std::fs::remove_file(dir.join(format!("{k}.u16.gz")));
            }
        }
    }
}

/// forecast._parse_grid — 쉼표도 공백으로, 숫자가 아닌 것은 건너뛴다
pub fn parse_grid(text: &str) -> Vec<f64> {
    let mut vals = Vec::new();
    for line in crate::py::splitlines(text) {
        let line = crate::py::strip(line);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.replace(',', " ");
        vals.extend(
            crate::py::split_ws(&line)
                .into_iter()
                .filter_map(crate::py::float),
        );
    }
    vals
}

/// 파이썬 `max(vals)` — 앞에서부터 `x > m` 일 때만 바꾼다(NaN 이 앞이면 NaN)
pub fn py_max(vals: &[f64]) -> Option<f64> {
    let (&first, rest) = vals.split_first()?;
    Some(rest.iter().fold(first, |m, &x| if x > m { x } else { m }))
}

/// `not vals or max(vals) <= -90`
pub fn empty(vals: &[f64]) -> bool {
    py_max(vals).is_none_or(|m| m <= -90.0)
}

/// regions.grids() — 읍면동 ↔ 격자 XY(server/data/gyeongnam_grids.json 사본)
pub struct Cell {
    pub sigun: String,
    pub emd: String,
    pub x: i64,
    pub y: i64,
}

pub static GRIDS: LazyLock<(Vec<Cell>, i64)> = LazyLock::new(|| {
    let g: serde_json::Value =
        serde_json::from_str(include_str!("../../server/data/gyeongnam_grids.json"))
            .expect("gyeongnam_grids.json");
    let mut cells = Vec::new();
    for (sig, items) in g["sigun_grids"].as_object().expect("sigun_grids") {
        for it in items.as_array().expect("목록") {
            cells.push(Cell {
                sigun: sig.clone(),
                emd: it["emd"].as_str().expect("emd").to_string(),
                x: it["xy"][0].as_i64().expect("x"),
                y: it["xy"][1].as_i64().expect("y"),
            });
        }
    }
    let width = g
        .get("grid_width")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(149);
    (cells, width)
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_like_numpy() {
        // 파이썬 gridstore.encode(np.array([...])) 로 잰 값
        let got = encode(&[
            0.0,
            0.05,
            0.15,
            0.25,
            1.0,
            -0.1,
            f64::NAN,
            1e9,
            -0.0,
            6553.3,
            6553.35,
        ]);
        let u: Vec<u16> = got
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(u, [0, 0, 2, 2, 10, 65535, 65535, 65533, 0, 65533, 65533]);
    }

    #[test]
    fn grid_text_and_max() {
        assert_eq!(parse_grid("# h\n1, 2 x\n-99.0\n"), [1.0, 2.0, -99.0]);
        assert!(empty(&[]) && empty(&[-99.0, -99.0]) && !empty(&[-99.0, 0.0]));
        assert!(
            !empty(&[f64::NAN, -99.0]),
            "파이썬 max 는 앞의 NaN 을 지킨다"
        );
        assert!(empty(&[-99.0, f64::NAN]));
        assert_eq!(
            crop_dfs(&[0.0; 3]).err().as_deref(),
            Some("격자 크기가 3 — 37697 이어야 한다")
        );
    }
}
