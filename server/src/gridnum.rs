//! 격자 셈 — 파이썬 판 app/gridstore.py(읽기 · 펼치기 · 시군 · 읍면동 통계)와 domain/gridproj.hr_lonlat.
//!
//! numpy 와 끝자리까지 같게: 평균은 numpy 의 짝 합(pairwise sum, `np_sum`), 반올림은 파이썬 `round`(`round_n`),
//! 5km→500m 칸 짝은 파이썬 판처럼 역행렬로(어느 칸도 .5 경계에서 2e-6 안쪽이 아니라 끝자리 차이에 흔들리지 않는다 — 시험),
//! `math.hypot` 은 CPython 의 셈(vector_norm)을 그대로.
//! 경계 · 칸 지도 파일은 `data/geo` 사본(grid.rs · sites.rs 시험이 원본과 견준다).

use std::{collections::HashMap, io::Read, path::Path, sync::LazyLock};

use serde_json::{Value, json};

const GRIDS_JSON: &[u8] = include_bytes!("../data/geo/grids.json");
const MASK_SIGUN_GZ: &[u8] = include_bytes!("../data/geo/mask_sigun.u8.gz");
const MASK_EMD_GZ: &[u8] = include_bytes!("../data/geo/mask_emd.u16.gz");

pub const MISSING: u16 = 65535;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grid {
    Hr,
    Dfs,
}

impl Grid {
    pub fn name(self) -> &'static str {
        match self {
            Grid::Hr => "hr",
            Grid::Dfs => "dfs",
        }
    }

    /// 파이썬 판 gridstore.GRID_OF — 저장 층의 격자
    pub fn of_store(store: &str) -> Option<Grid> {
        match store {
            "obs15" | "obs60" | "obsday" => Some(Grid::Hr),
            "odam" | "vsrt" | "shrt" => Some(Grid::Dfs),
            _ => None,
        }
    }

    pub fn bbox(self) -> &'static Bbox {
        match self {
            Grid::Hr => &GEO.hr,
            Grid::Dfs => &GEO.dfs,
        }
    }
}

pub struct Bbox {
    pub i0: i64,
    pub j0: i64,
    pub w: usize,
    pub h: usize,
}

impl Bbox {
    pub fn len(&self) -> usize {
        self.w * self.h
    }
}

pub struct Sigun {
    pub name: String,
    pub kind: String,
    /// 그 시군 칸(평탄 인덱스, 래스터 차례) — 파이썬 판 _sigun_cells
    cells: Vec<usize>,
}

impl Sigun {
    /// 그 시군 칸(평탄 인덱스, 래스터 차례 — 행 남→북)
    pub fn cells(&self) -> &[usize] {
        &self.cells
    }
}

pub struct Emd {
    pub id: u64,
    pub sigun: String,
    pub name: String,
    /// 가운데 칸(열, 행) — 파이썬 판 `x["c"]` 가 참일 때만
    pub c: Option<(f64, f64)>,
}

pub struct Geo {
    /// grids.json 그대로(meta 가 bbox · 투영 값을 그대로 낸다)
    pub raw: Value,
    pub hr: Bbox,
    pub dfs: Bbox,
    pub siguns: Vec<Sigun>,
    pub emds: Vec<Emd>,
    emd_index: HashMap<u64, usize>,
    /// 읍면동 번호 → 칸(번호 0 은 뺀다) — 파이썬 판 _emd_cells
    emd_cells: HashMap<u64, Vec<usize>>,
    /// 파이썬 판 gridstore.masks() — 500m 칸의 시군 번호 · 읍면동 번호(래스터 차례, 행 남→북)
    pub msig: Vec<u8>,
    pub memd: Vec<u16>,
    /// 500m 칸 → 5km bbox 칸(밖이면 None) — 파이썬 판 _dfs_index
    dfs_index: Vec<Option<usize>>,
    /// 경남(kind gn) 시군 칸을 시군 차례로 이은 것 — sigun_values 의 '경남'
    gn_cells: Vec<usize>,
}

fn gunzip(raw: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::MultiGzDecoder::new(raw).read_to_end(&mut out)?;
    Ok(out)
}

fn bbox_of(v: &Value) -> Bbox {
    let n = |k: &str| v[k].as_i64().unwrap_or_default();
    Bbox {
        i0: n("i0"),
        j0: n("j0"),
        w: usize::try_from(n("w")).unwrap_or_default(),
        h: usize::try_from(n("h")).unwrap_or_default(),
    }
}

pub static GEO: LazyLock<Geo> = LazyLock::new(|| {
    let raw: Value = serde_json::from_slice(GRIDS_JSON).unwrap_or_default();
    let hr = bbox_of(&raw["hr"]["bbox"]);
    let dfs = bbox_of(&raw["dfs"]["bbox"]);
    let msig = gunzip(MASK_SIGUN_GZ).unwrap_or_default();
    let memd: Vec<u16> = gunzip(MASK_EMD_GZ)
        .unwrap_or_default()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_owned();
    let siguns: Vec<Sigun> = raw["sigun"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            let id = s["id"].as_u64().unwrap_or(u64::MAX);
            Sigun {
                name: text(s, "name"),
                kind: text(s, "kind"),
                cells: (0..msig.len())
                    .filter(|&i| u64::from(msig[i]) == id)
                    .collect(),
            }
        })
        .collect();
    let emds: Vec<Emd> = raw["emd"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| Emd {
            id: e["id"].as_u64().unwrap_or(u64::MAX),
            sigun: text(e, "sigun"),
            name: text(e, "name"),
            c: e["c"]
                .as_array()
                .filter(|c| !c.is_empty())
                .and_then(|c| Some((c.first()?.as_f64()?, c.get(1)?.as_f64()?))),
        })
        .collect();
    let mut emd_index = HashMap::new();
    for (i, e) in emds.iter().enumerate() {
        emd_index.insert(e.id, i); // 같은 번호면 뒤의 것(파이썬 dict 와 같게)
    }
    let mut emd_cells: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, &id) in memd.iter().enumerate() {
        if id != 0 {
            emd_cells.entry(u64::from(id)).or_default().push(i);
        }
    }
    let gn_cells = siguns
        .iter()
        .filter(|s| s.kind == "gn")
        .flat_map(|s| s.cells.iter().copied())
        .collect();
    let dfs_index = dfs_index(&raw, &hr, &dfs);
    Geo {
        raw,
        hr,
        dfs,
        siguns,
        emds,
        emd_index,
        emd_cells,
        msig,
        memd,
        dfs_index,
        gn_cells,
    }
});

impl Geo {
    pub fn emd(&self, id: u64) -> Option<&Emd> {
        self.emd_index.get(&id).map(|&i| &self.emds[i])
    }

    /// 경남 시군 이름(지도 차례)
    pub fn gn_names(&self) -> Vec<String> {
        self.siguns
            .iter()
            .filter(|s| s.kind == "gn")
            .map(|s| s.name.clone())
            .collect()
    }
}

/// 파이썬 판 gridstore._dfs_index. 2×2 역행렬은 numpy(LAPACK dgesv)가 내는 것과 같은 셈(대각의 역수를 곱한다).
fn dfs_index(raw: &Value, hb: &Bbox, db: &Bbox) -> Vec<Option<usize>> {
    let coef = |k: &str| -> [f64; 3] {
        let a = &raw["dfs_to_hr"][k];
        [0, 1, 2].map(|i| a[i].as_f64().unwrap_or_default())
    };
    let [a, b, c] = coef("col");
    let [d, e, f] = coef("row");
    let inv = inverse2(a, b, d, e);
    let mut out = Vec::with_capacity(hb.len());
    for r in 0..hb.h {
        for cc in 0..hb.w {
            let col = (cc as i64 + hb.i0) as f64 - c;
            let row = (r as i64 + hb.j0) as f64 - f;
            let x5 = inv[0] * col + inv[1] * row;
            let y5 = inv[2] * col + inv[3] * row;
            let ix = x5.round_ties_even() as i64 - db.i0;
            let iy = y5.round_ties_even() as i64 - db.j0;
            let ok = (0..db.w as i64).contains(&ix) && (0..db.h as i64).contains(&iy);
            out.push(ok.then(|| iy as usize * db.w + ix as usize));
        }
    }
    out
}

/// [[a, b], [d, e]] 의 역 — LU(부분 피벗) 뒤 대각 역수를 곱하는 셈. 행 바꿈이 없는 경우(|a| ≥ |d|)만 쓴다.
fn inverse2(a: f64, b: f64, d: f64, e: f64) -> [f64; 4] {
    let r = 1.0 / a;
    let l = d * r;
    let ru = 1.0 / (e - l * b);
    [(1.0 - b * (-l * ru)) * r, (0.0 - b * ru) * r, -l * ru, ru]
}

// ── 파이썬 숫자 셈 ──────────────────────────────────────────────────────

/// 파이썬 `round(x, n)` — 이진 값 그대로 십진 n 자리(같은 거리면 짝수 쪽).
pub fn round_n(x: f64, n: usize) -> f64 {
    format!("{x:.n$}").parse().unwrap_or(x)
}

/// numpy `np.add.reduce`(float64, 이어진 배열) — 8칸씩 펼친 짝 합.
pub fn np_sum(a: &[f64]) -> f64 {
    let n = a.len();
    if n < 8 {
        let mut res = 0.0;
        for &x in a {
            res += x;
        }
        res
    } else if n <= 128 {
        let mut r = [a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]];
        let mut i = 8;
        while i < n - n % 8 {
            for (j, rj) in r.iter_mut().enumerate() {
                *rj += a[i + j];
            }
            i += 8;
        }
        let mut res = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        for &x in &a[i..] {
            res += x;
        }
        res
    } else {
        let mut n2 = n / 2;
        n2 -= n2 % 8;
        np_sum(&a[..n2]) + np_sum(&a[n2..])
    }
}

/// numpy `a.mean()`(float64)
pub fn np_mean(a: &[f64]) -> f64 {
    np_sum(a) / a.len() as f64
}

/// 첫 최대(numpy argmax — NaN 없는 배열)
fn argmax(a: &[f64]) -> usize {
    let mut k = 0;
    for (i, &x) in a.iter().enumerate() {
        if x > a[k] {
            k = i;
        }
    }
    k
}

// ── 파일 · 부호 ─────────────────────────────────────────────────────────

/// 파이썬 판 gridstore.decode — 0.1㎜ uint16 → ㎜, 65535 → NaN. 크기가 다르면 오류(파이썬 판 reshape 오류).
pub fn decode(raw: &[u8], grid: Grid) -> anyhow::Result<Vec<f64>> {
    let n = grid.bbox().len();
    anyhow::ensure!(raw.len() == n * 2, "격자 크기가 다르다");
    Ok(raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| match u16::from_le_bytes(*c) {
            MISSING => f64::NAN,
            u => f64::from(u) / 10.0,
        })
        .collect())
}

/// 파이썬 판 gridstore.load — 파일이 없으면 None. 읽지 못하면(폴더 · 깨진 gzip) 오류(파이썬 판 500).
pub fn load(root: &Path, store: &str, key: &str) -> anyhow::Result<Option<Vec<f64>>> {
    let grid = Grid::of_store(store).ok_or_else(|| anyhow::anyhow!("모르는 층"))?;
    let p = root.join(store).join(format!("{key}.u16.gz"));
    if !p.exists() {
        return Ok(None);
    }
    let gz = std::fs::read(&p)?;
    Ok(Some(decode(&gunzip(&gz)?, grid)?))
}

/// 파이썬 판 gridstore.encode
pub fn encode(a: &[f64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(a.len() * 2);
    for &x in a {
        let u = if !x.is_finite() || x < 0.0 {
            MISSING
        } else {
            (x * 10.0)
                .round_ties_even()
                .clamp(0.0, f64::from(MISSING - 2)) as u16
        };
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

/// 파이썬 판 gridstore.to_hr — 5km bbox 격자를 500m bbox 로 펼친다.
pub fn to_hr(a5: &[f64]) -> Vec<f64> {
    GEO.dfs_index
        .iter()
        .map(|i| i.map_or(f64::NAN, |i| a5[i]))
        .collect()
}

/// 500m 로(5km 면 펼친다)
pub fn as_hr(grid: Grid, a: Vec<f64>) -> Vec<f64> {
    match grid {
        Grid::Hr => a,
        Grid::Dfs => to_hr(&a),
    }
}

// ── 통계 ───────────────────────────────────────────────────────────────

/// 시군 하나의 (최대, 평균) — 다 결측이면 둘 다 None
pub type Stat = (Option<f64>, Option<f64>);

/// 파이썬 판 gridstore.sigun_values — (이름, (최대, 평균)), 시군 차례 + 끝에 '경남'.
pub fn sigun_values(a: &[f64]) -> Vec<(String, Stat)> {
    let stat = |idx: &[usize]| {
        let v: Vec<f64> = idx
            .iter()
            .map(|&i| a[i])
            .filter(|x| x.is_finite())
            .collect();
        if v.is_empty() {
            (None, None)
        } else {
            (
                Some(round_n(v[argmax(&v)], 1)),
                Some(round_n(np_mean(&v), 2)),
            )
        }
    };
    let mut out: Vec<(String, Stat)> = Vec::new();
    for s in &GEO.siguns {
        let v = stat(&s.cells);
        match out.iter_mut().find(|(n, _)| *n == s.name) {
            Some(slot) => slot.1 = v, // 같은 이름이면 뒤의 것(dict)
            None => out.push((s.name.clone(), v)),
        }
    }
    let v = stat(&GEO.gn_cells);
    match out.iter_mut().find(|(n, _)| n == "경남") {
        Some(slot) => slot.1 = v,
        None => out.push(("경남".into(), v)),
    }
    out
}

/// 같은 시군에서 가운데가 (col, row)에 가장 가까운 읍면동(파이썬 min — 처음 것)
fn nearest_emd(sigun: &str, col: i64, row: i64) -> Option<&'static Emd> {
    let mut best: Option<(&Emd, f64)> = None;
    for e in GEO.emds.iter().filter(|e| e.sigun == sigun) {
        let Some((x, y)) = e.c else { continue };
        let d = (x - col as f64).powi(2) + (y - row as f64).powi(2);
        if best.is_none_or(|(_, b)| d < b) {
            best = Some((e, d));
        }
    }
    best.map(|(e, _)| e)
}

/// 파이썬 판 gridstore.sigun_stats
pub fn sigun_stats(a: &[f64]) -> Vec<Value> {
    let g = &*GEO;
    let hb = &g.hr;
    g.siguns
        .iter()
        .map(|s| {
            let vals: Vec<f64> = s.cells.iter().map(|&i| a[i]).collect();
            let good: Vec<f64> = vals.iter().copied().filter(|x| x.is_finite()).collect();
            let mut row = json!({"sigun": s.name, "kind": s.kind, "cells": s.cells.len(),
                "missing": vals.len() - good.len(), "max": null, "mean": null, "where": null});
            if good.is_empty() {
                return row;
            }
            let mx = good[argmax(&good)];
            row["max"] = json!(round_n(mx, 1));
            row["mean"] = json!(round_n(np_mean(&good), 2));
            let wet = good.iter().filter(|&&x| x >= 0.1).count() as f64 / good.len() as f64;
            row["wet"] = json!(round_n(wet, 3));
            if mx < 0.1 {
                return row;
            }
            // 같은 최대 칸들의 한가운데에서 가장 가까운 칸
            let at: Vec<(usize, usize)> = s
                .cells
                .iter()
                .filter(|&&i| a[i].is_finite() && a[i] >= mx - 1e-9)
                .map(|&i| (i / hb.w, i % hb.w))
                .collect();
            let n = at.len() as f64;
            let rm = at.iter().map(|p| p.0 as f64).sum::<f64>() / n;
            let cm = at.iter().map(|p| p.1 as f64).sum::<f64>() / n;
            let dist = |p: &(usize, usize)| {
                let (dr, dc) = (p.0 as f64 - rm, p.1 as f64 - cm);
                dr * dr + dc * dc
            };
            let mut k = 0;
            for (i, p) in at.iter().enumerate() {
                if dist(p) < dist(&at[k]) {
                    k = i;
                }
            }
            let (r, c) = at[k];
            let (col, lat_row) = (c as i64 + hb.i0, r as i64 + hb.j0);
            let e = g
                .emd(u64::from(g.memd[r * hb.w + c]))
                .filter(|e| e.sigun == s.name)
                .or_else(|| nearest_emd(&s.name, col, lat_row));
            let (lon, lat) = hr_lonlat(col as f64, lat_row as f64);
            row["where"] = json!({"emd": e.map(|e| e.name.clone()), "col": col, "row": lat_row,
                "lon": round_n(lon, 4), "lat": round_n(lat, 4)});
            row
        })
        .collect()
}

/// 파이썬 판 gridview._emd_max — 읍면동 번호(작은 것부터) → 그 읍면동 안 가장 큰 칸(결측 칸은 뺀다, 다 결측이면 그 읍면동은 없다).
pub fn emd_max(a: &[f64]) -> Vec<(u64, f64)> {
    let g = &*GEO;
    let mut ids: Vec<u64> = g.emd_cells.keys().copied().collect();
    ids.sort_unstable();
    ids.into_iter()
        .filter_map(|id| {
            let best = g.emd_cells[&id]
                .iter()
                .map(|&i| a[i])
                .filter(|x| x.is_finite())
                .reduce(f64::max)?;
            Some((id, best))
        })
        .collect()
}

/// 파이썬 판 gridstore.emd_stats — 그 시군들 읍면동마다 최대(+그 칸).
pub fn emd_stats(a: &[f64], siguns: &[String]) -> Vec<Value> {
    let g = &*GEO;
    let hb = &g.hr;
    g.emds
        .iter()
        .filter(|e| siguns.contains(&e.sigun))
        .filter_map(|e| {
            let idx = g.emd_cells.get(&e.id)?;
            let mut row =
                json!({"sig": e.sigun, "name": e.name, "max": null, "col": null, "row": null});
            let ok: Vec<usize> = idx.iter().copied().filter(|&i| a[i].is_finite()).collect();
            if !ok.is_empty() {
                let v: Vec<f64> = ok.iter().map(|&i| a[i]).collect();
                let k = argmax(&v);
                row["max"] = json!(round_n(v[k], 1));
                if v[k] >= 0.1 {
                    let i = ok[k];
                    row["col"] = json!((i % hb.w) as i64 + hb.i0);
                    row["row"] = json!((i / hb.w) as i64 + hb.j0);
                }
            }
            Some(row)
        })
        .collect()
}

/// 파이썬 판 gridview.acc_table — 누적 격자 → 시군 줄(siguns 없음) 또는 그 시군들 읍면동 줄.
/// 줄마다 매시 값(d)은 `n_frames` 개의 null 로 두고, 그 칸(최대 칸, 0.1㎜ 넘을 때만)을 같이 돌려준다 —
/// 부르는 쪽이 매시 격자를 한 장씩 읽어 채운다(192장을 한꺼번에 들고 있지 않게). h1 은 그 칸의 최근 1시간.
pub fn acc_table(
    acc: &[f64],
    n_frames: usize,
    siguns: Option<&[String]>,
    h1: Option<&[f64]>,
) -> (Vec<Value>, Vec<Option<usize>>) {
    let g = &*GEO;
    let hb = &g.hr;
    let row = |name: &str, sig: &str, idx: &[usize], emd_at: bool| -> (Value, Option<usize>) {
        let mut out = json!({"sig": sig, "name": name, "sum": null, "mean": null,
            "d": vec![Value::Null; n_frames], "col": null, "row": null, "cells": idx.len()});
        let ok: Vec<usize> = idx
            .iter()
            .copied()
            .filter(|&i| acc[i].is_finite())
            .collect();
        if ok.is_empty() {
            return (out, None);
        }
        let v: Vec<f64> = ok.iter().map(|&i| acc[i]).collect();
        let k = argmax(&v);
        let mx = v[k];
        out["sum"] = json!(round_n(mx, 1));
        out["mean"] = json!(round_n(np_mean(&v), 1));
        if mx < 0.1 {
            return (out, None);
        }
        let i = ok[k];
        let (r, c) = (i / hb.w, i % hb.w);
        let (col, lat_row) = (c as i64 + hb.i0, r as i64 + hb.j0);
        out["col"] = json!(col);
        out["row"] = json!(lat_row);
        if let Some(h) = h1
            && h[i].is_finite()
        {
            out["h1"] = json!(round_n(h[i], 1));
        }
        if emd_at {
            let e = g
                .emd(u64::from(g.memd[i]))
                .filter(|e| e.sigun == sig)
                .or_else(|| nearest_emd(sig, col, lat_row));
            out["name"] = json!(e.map_or("", |e| e.name.as_str()));
        }
        (out, Some(i))
    };
    match siguns {
        None => g
            .siguns
            .iter()
            .filter(|s| s.kind == "gn")
            .map(|s| row("", &s.name, &s.cells, true))
            .unzip(),
        Some(sg) => g
            .emds
            .iter()
            .filter(|e| sg.contains(&e.sigun))
            .map(|e| {
                let idx: &[usize] = g.emd_cells.get(&e.id).map_or(&[], Vec::as_slice);
                row(&e.name, &e.sigun, idx, false)
            })
            .unzip(),
    }
}

// ── 투영(500m 타원체 람베르트) — 파이썬 판 domain/gridproj ───────────────────

const D: f64 = std::f64::consts::PI / 180.0;
const HR_A: f64 = 6378137.0;
const HR_F: f64 = 1.0 / 298.257222101;
const HR_XO: f64 = 880.0;
const HR_YO: f64 = 1540.0;
const HR_GRID_M: f64 = 500.0;
const HR_OLON: f64 = 126.0;

struct Lcc {
    e: f64,
    n: f64,
    af: f64,
    rho0: f64,
}

static LCC: LazyLock<Lcc> = LazyLock::new(|| {
    let e = (HR_F * (2.0 - HR_F)).sqrt();
    let m = |phi: f64| {
        let s = phi.sin();
        phi.cos() / (1.0 - e * e * s * s).sqrt()
    };
    let t = |phi: f64| {
        let s = phi.sin();
        (std::f64::consts::PI / 4.0 - phi / 2.0).tan()
            / ((1.0 - e * s) / (1.0 + e * s)).powf(e / 2.0)
    };
    let (p1, p2, p0) = (30.0 * D, 60.0 * D, 38.0 * D);
    let n = (m(p1).ln() - m(p2).ln()) / (t(p1).ln() - t(p2).ln());
    let f = m(p1) / (n * t(p1).powf(n));
    let af = HR_A * f;
    Lcc {
        e,
        n,
        af,
        rho0: af * t(p0).powf(n),
    }
});

/// CPython `math.hypot(x, y)`(Modules/mathmodule.c vector_norm) — glibc hypot 과 끝자리가 다를 수 있어 그대로.
pub(crate) fn py_hypot(x: f64, y: f64) -> f64 {
    let v = [x.abs(), y.abs()];
    let max = v[0].max(v[1]);
    if max.is_infinite() {
        return max;
    }
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    if max == 0.0 {
        return max;
    }
    let max_e = frexp_exp(max);
    if max_e < -1023 {
        return f64::NAN; // 격자 좌표에서는 나오지 않는다(아주 작은 수)
    }
    let scale = 2f64.powi(-max_e);
    let dl_mul = |a: f64, b: f64| {
        let z = a * b;
        (z, a.mul_add(b, -z))
    };
    let dl_fast_sum = |a: f64, b: f64| {
        let s = a + b;
        let z = s - a;
        (s, b - z)
    };
    let (mut csum, mut frac1, mut frac2) = (1.0f64, 0.0f64, 0.0f64);
    for x in v {
        let x = x * scale;
        let (hi, lo) = dl_mul(x, x);
        let (shi, slo) = dl_fast_sum(csum, hi);
        csum = shi;
        frac1 += lo;
        frac2 += slo;
    }
    let mut h = (csum - 1.0 + (frac1 + frac2)).sqrt();
    let (hi, lo) = dl_mul(-h, h);
    let (shi, slo) = dl_fast_sum(csum, hi);
    csum = shi;
    frac1 += lo;
    frac2 += slo;
    let x = csum - 1.0 + (frac1 + frac2);
    h += x / (2.0 * h);
    h / scale
}

/// C `frexp` 의 지수(정규 수만)
fn frexp_exp(x: f64) -> i32 {
    let bits = x.to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i32;
    if exp == 0 {
        // 비정규 수 — 2^54 를 곱해 정규로
        return frexp_exp(x * 2f64.powi(54)) - 54;
    }
    exp - 1022
}

/// 파이썬 판 gridproj.hr_xy — (경도, 위도) → 500m 칸(열, 행). 셈 차례를 파이썬 식 그대로(끝자리까지 같게).
pub fn hr_xy(lon: f64, lat: f64) -> (f64, f64) {
    let l = &*LCC;
    let phi = lat * D;
    let s = phi.sin();
    let t = (std::f64::consts::PI / 4.0 - phi / 2.0).tan()
        / ((1.0 - l.e * s) / (1.0 + l.e * s)).powf(l.e / 2.0);
    let rho = l.af * t.powf(l.n);
    let th = l.n * (lon - HR_OLON) * D;
    let x = rho * th.sin();
    let y = l.rho0 - rho * th.cos();
    (x / HR_GRID_M + HR_XO, y / HR_GRID_M + HR_YO)
}

/// 파이썬 판 gridproj.hr_lonlat — 500m 칸 → (경도, 위도)
pub fn hr_lonlat(col: f64, row: f64) -> (f64, f64) {
    let l = &*LCC;
    let x = (col - HR_XO) * HR_GRID_M;
    let y = (row - HR_YO) * HR_GRID_M;
    let dy = l.rho0 - y;
    let rho = py_hypot(x, dy).copysign(l.n);
    let th = x.atan2(dy);
    let t = (rho / l.af).powf(1.0 / l.n);
    let half_pi = std::f64::consts::PI / 2.0;
    let mut phi = half_pi - 2.0 * t.atan();
    for _ in 0..15 {
        let s = phi.sin();
        let nxt = half_pi - 2.0 * (t * ((1.0 - l.e * s) / (1.0 + l.e * s)).powf(l.e / 2.0)).atan();
        if (nxt - phi).abs() < 1e-12 {
            phi = nxt;
            break;
        }
        phi = nxt;
    }
    (th / l.n / D + HR_OLON, phi / D)
}

#[cfg(test)]
mod tests {
    use super::{
        GEO, Grid, decode, dfs_index, encode, hr_lonlat, np_sum, py_hypot, round_n, sigun_values,
    };

    #[test]
    fn python_numbers() {
        // 파이썬 round(x, n) 으로 잰 값
        for (x, n, want) in [
            (0.125, 2, 0.12),
            (0.375, 2, 0.38),
            (2.675, 2, 2.67),
            (0.0005, 3, 0.001),
            (0.1235, 3, 0.123),
            (128.12345, 4, 128.1234),
            (35.00005, 4, 35.0001),
        ] {
            assert_eq!(round_n(x, n), want, "{x} {n}");
        }
        // numpy (np.array(v)).sum() 으로 잰 값 — 그냥 더하기와 다르다
        let v: Vec<f64> = (0..200)
            .map(|i| f64::from(i * 7 % 5) * 0.1 + 0.03)
            .collect();
        assert_eq!(np_sum(&v), 46.0);
        assert_eq!(v.iter().sum::<f64>(), 45.999999999999964);
        assert_eq!(np_sum(&[]), 0.0);
        // CPython math.hypot 으로 잰 값
        assert_eq!(py_hypot(3.0, 4.0), 5.0);
        assert_eq!(py_hypot(1.0, 1.0), std::f64::consts::SQRT_2);
        assert_eq!(py_hypot(130500.0, 391000.0), 412202.9233278192);
    }

    #[test]
    fn projection_like_python() {
        // 파이썬 gridproj.hr_lonlat 으로 잰 값
        assert_eq!(
            hr_lonlat(1339.92, 933.45),
            (128.5728229363706, 35.17020955167495)
        );
        assert_eq!(
            hr_lonlat(1121.0, 754.0),
            (127.3318046469819, 34.37171392819577)
        );
    }

    #[test]
    fn spread_index_is_stable() {
        // 5km 칸 짝이 끝자리 셈 차이에 흔들리지 않는다 — 모든 칸이 .5 경계에서 1e-6 넘게 떨어져 있다
        let g = &*GEO;
        let shifted = |eps: f64| {
            let mut raw = g.raw.clone();
            let v = raw["dfs_to_hr"]["col"][0].as_f64().unwrap();
            raw["dfs_to_hr"]["col"][0] = serde_json::json!(v * (1.0 + eps));
            dfs_index(&raw, &g.hr, &g.dfs)
        };
        assert_eq!(shifted(1e-13), g.dfs_index);
        assert_eq!(shifted(-1e-13), g.dfs_index);
        let inside = g.dfs_index.iter().filter(|i| i.is_some()).count();
        assert!(inside > g.hr.len() / 2);
    }

    #[test]
    fn codec_round_trip() {
        let n = Grid::Dfs.bbox().len();
        let mut a = vec![0.0; n];
        a[0] = f64::NAN;
        a[1] = -0.1;
        a[2] = 1.25;
        a[3] = 1.35;
        a[4] = 1e9;
        let raw = encode(&a);
        let back = decode(&raw, Grid::Dfs).unwrap();
        assert!(back[0].is_nan() && back[1].is_nan());
        assert_eq!((back[2], back[3], back[4]), (1.2, 1.4, 6553.3));
        assert!(decode(&raw[2..], Grid::Dfs).is_err());
    }

    #[test]
    fn geo_shape() {
        let g = &*GEO;
        assert_eq!((g.hr.h, g.hr.w, g.dfs.h, g.dfs.w), (378, 416, 40, 43));
        assert_eq!(g.gn_names().len(), 18);
        let empty = vec![f64::NAN; g.hr.len()];
        let v = sigun_values(&empty);
        assert_eq!(v.last().unwrap().0, "경남");
        assert!(v.iter().all(|(_, x)| *x == (None, None)));
    }
}
