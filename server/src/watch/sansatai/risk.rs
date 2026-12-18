//! 강우반영 산사태위험도 그림 → 칸 지도 · 시군 면적 — 파이썬 판 sansatai.grade_image · _cell_pxf · _sub_px · to_sub ·
//! to_cells · sigun_area · cells_png 그대로.
//!
//! 셈은 numpy 와 같은 차례(`np.gradient` 가운데 차분 · 가장자리 한쪽 차분, `a + b*ok + c*orr`)로 해 끝자리까지 같게 한다
//! (경위도는 gridnum::hr_lonlat — 같은 libm). 그림(PNG)은 바이트가 아니라 **풀어 낸 픽셀**이 같다(qpf 와 같은 규칙).

use std::{io::Write, sync::LazyLock};

use png::{BitDepth, ColorType, Transformations};

use crate::gridnum::{GEO, hr_lonlat, round_n};

/// 경남 500m 격자 전체를 덮는 경위도 상자 · 한 픽셀 0.001°
pub const BBOX: [f64; 4] = [127.32, 34.30, 129.73, 36.11];
pub const PX: f64 = 0.001;
pub const SUB: usize = 5;
/// `(0.5 / SUB) ** 2`
const SUB_KM2: f64 = (0.5 / SUB as f64) * (0.5 / SUB as f64);
/// 위험도 색(iServer HAZARD 층) → 등급
const RGB_GRADE: [([u8; 3], u8); 5] = [
    ([255, 0, 0], 1),
    ([255, 201, 0], 2),
    ([182, 255, 142], 3),
    ([48, 194, 255], 4),
    ([0, 0, 255], 5),
];
/// PIL `Image.MAX_IMAGE_PIXELS` — 이보다 큰 그림은 풀지 않는다(파이썬 판은 두 배까지 경고만 — 압축 폭탄 막기)
const MAX_PIXELS: u64 = 89_478_485;

/// 한 자리 둘레 — 그 자리 등급(0 = 산림 아님 · 등급 없음)과 둘레 r m 안 등급별 픽셀 수(`n[0]` 은 산림 아님)
#[derive(Debug, PartialEq, Eq)]
pub struct Around {
    pub at: u8,
    pub n: [u32; 6],
}

impl Around {
    /// 둘레에서 가장 위험한(작은) 등급 — 없으면 0
    pub fn worst(&self) -> u8 {
        (1..=5u8).find(|&g| self.n[g as usize] > 0).unwrap_or(0)
    }
}

/// 원본 등급(0.001° · `BBOX`)에서 경위도 자리와 둘레 r m(원). 그 자리 픽셀과, 가운데가 원 안인 픽셀을 센다. 상자 밖이면 None.
/// 경도 0.001° ≈ 111km × cos(위도) · 위도 0.001° ≈ 111m.
pub fn around(src: &Grades, lat: f64, lon: f64, r_m: f64) -> Option<Around> {
    if !(BBOX[0]..BBOX[2]).contains(&lon) || !(BBOX[1]..BBOX[3]).contains(&lat) {
        return None;
    }
    let (fx, fy) = ((lon - BBOX[0]) / PX, (BBOX[3] - lat) / PX);
    let (c, r) = (fx.floor() as usize, fy.floor() as usize);
    if c >= src.w || r >= src.h {
        return None;
    }
    let my = 111_320.0 * PX;
    let mx = my * lat.to_radians().cos();
    let (rx, ry) = ((r_m / mx).ceil() as usize, (r_m / my).ceil() as usize);
    let mut n = [0u32; 6];
    for y in r.saturating_sub(ry)..=(r + ry).min(src.h - 1) {
        for x in c.saturating_sub(rx)..=(c + rx).min(src.w - 1) {
            let (dx, dy) = ((x as f64 + 0.5 - fx) * mx, (y as f64 + 0.5 - fy) * my);
            if (x, y) == (c, r) || dx * dx + dy * dy <= r_m * r_m {
                let g = src.g[y * src.w + x];
                n[if (1..=5).contains(&g) { g as usize } else { 0 }] += 1;
            }
        }
    }
    let at = src.g[r * src.w + c];
    Some(Around {
        at: if (1..=5).contains(&at) { at } else { 0 },
        n,
    })
}

/// `raw_size()` — (2410, 1810)
pub fn raw_size() -> (usize, usize) {
    (
        ((BBOX[2] - BBOX[0]) / PX).round_ties_even() as usize,
        ((BBOX[3] - BBOX[1]) / PX).round_ties_even() as usize,
    )
}

/// 픽셀 등급 그림
pub struct Grades {
    pub w: usize,
    pub h: usize,
    pub g: Vec<u8>,
}

/// 파이썬 판 grade_image — PIL `convert("RGBA")` 와 같게 RGBA 로 풀어 색이 정확히 맞고 알파가 0 이 아닌 것만 등급.
/// Err 는 풀지 못함(파이썬 판 PIL 오류와 글은 다르다 — PORTING.md).
pub fn grade_image(png_bytes: &[u8]) -> Result<Grades, String> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(png_bytes));
    dec.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let mut reader = dec
        .read_info()
        .map_err(|e| format!("cannot identify image file ({e})"))?;
    let info = reader.info();
    let (w, h) = (info.width as usize, info.height as usize);
    if info.animation_control.is_some() {
        return Err("APNG 는 다루지 않는다".into());
    }
    if (w as u64) * (h as u64) > MAX_PIXELS {
        return Err(format!("그림이 너무 크다({w}×{h}) — 압축 폭탄으로 본다"));
    }
    let size = reader.output_buffer_size().ok_or("그림 크기가 너무 크다")?;
    let mut buf = vec![0u8; size];
    let out = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("image file is truncated ({e})"))?;
    let (color, depth) = (out.color_type, out.bit_depth);
    if depth != BitDepth::Eight {
        return Err("8비트로 풀지 못했다".into());
    }
    let line = out.line_size;
    let n = match color {
        ColorType::Grayscale => 1,
        ColorType::GrayscaleAlpha => 2,
        ColorType::Rgb => 3,
        ColorType::Rgba => 4,
        ColorType::Indexed => return Err("팔레트를 풀지 못했다".into()),
    };
    let mut g = vec![0u8; w * h];
    for y in 0..h {
        let row = &buf[y * line..y * line + w * n];
        for x in 0..w {
            let p = &row[x * n..x * n + n];
            let (rgb, a) = match n {
                1 => ([p[0], p[0], p[0]], 255),
                2 => ([p[0], p[0], p[0]], p[1]),
                3 => ([p[0], p[1], p[2]], 255),
                _ => ([p[0], p[1], p[2]], p[3]),
            };
            if a == 0 {
                continue;
            }
            if let Some((_, grade)) = RGB_GRADE.iter().find(|(c, _)| *c == rgb) {
                g[y * w + x] = *grade;
            }
        }
    }
    Ok(Grades { w, h, g })
}

/// 100m 칸마다 원본 픽셀 (열, 행) — 그림 밖이면 None. 파이썬 판 _sub_px(한 번만 셈).
static SUB_PX: LazyLock<Vec<Option<(u16, u16)>>> = LazyLock::new(sub_px);

/// `np.gradient(a, axis)` — 가운데는 (뒤 - 앞) / 2, 가장자리는 한쪽 차분
fn gradient(a: &[f64], w: usize, h: usize, along_cols: bool) -> Vec<f64> {
    let mut out = vec![0.0; a.len()];
    for r in 0..h {
        for k in 0..w {
            let at = |rr: usize, kk: usize| a[rr * w + kk];
            let (i, n) = if along_cols { (k, w) } else { (r, h) };
            let get = |j: usize| if along_cols { at(r, j) } else { at(j, k) };
            out[r * w + k] = if n < 2 {
                0.0
            } else if i == 0 {
                (get(1) - get(0)) / 1.0
            } else if i == n - 1 {
                (get(n - 1) - get(n - 2)) / 1.0
            } else {
                (get(i + 1) - get(i - 1)) / 2.0
            };
        }
    }
    out
}

fn sub_px() -> Vec<Option<(u16, u16)>> {
    let b = &GEO.hr;
    let (w, h) = (b.w, b.h);
    let j1 = b.j0 + h as i64 - 1;
    let mut pxf = vec![0.0; w * h];
    let mut pyf = vec![0.0; w * h];
    for r in 0..h {
        let gy = j1 - r as i64;
        for k in 0..w {
            let (lon, lat) = hr_lonlat((b.i0 + k as i64) as f64, gy as f64);
            pxf[r * w + k] = (lon - BBOX[0]) / PX;
            pyf[r * w + k] = (BBOX[3] - lat) / PX;
        }
    }
    let (gxx, gxy) = (gradient(&pxf, w, h, true), gradient(&pxf, w, h, false));
    let (gyx, gyy) = (gradient(&pyf, w, h, true), gradient(&pyf, w, h, false));
    let off: Vec<f64> = (0..SUB)
        .map(|i| (i as f64 + 0.5) / SUB as f64 - 0.5)
        .collect();
    let (rw, rh) = raw_size();
    let (sw, sh) = (w * SUB, h * SUB);
    let mut out = Vec::with_capacity(sw * sh);
    for rr in 0..sh {
        let (r, orr) = (rr / SUB, off[rr % SUB]);
        for cc in 0..sw {
            let (k, ok) = (cc / SUB, off[cc % SUB]);
            let i = r * w + k;
            let px = pxf[i] + gxx[i] * ok + gxy[i] * orr;
            let py = pyf[i] + gyx[i] * ok + gyy[i] * orr;
            let (pxi, pyi) = (px.floor(), py.floor());
            let inside = pxi >= 0.0 && pxi < rw as f64 && pyi >= 0.0 && pyi < rh as f64;
            out.push(inside.then_some((pxi as u16, pyi as u16)));
        }
    }
    out
}

/// 100m 칸 지도 크기(행 북→남)
pub fn sub_shape() -> (usize, usize) {
    (GEO.hr.w * SUB, GEO.hr.h * SUB)
}

/// 파이썬 판 to_sub — 칸 가운데에 가장 가까운 원본 픽셀. 그림이 상자보다 작으면 numpy IndexError 글.
pub fn to_sub(img: &Grades) -> Result<Vec<u8>, String> {
    let px = &*SUB_PX;
    // numpy 는 축 0(행) 번호를 먼저 본다
    if let Some((_, y)) = px.iter().flatten().find(|(_, y)| usize::from(*y) >= img.h) {
        return Err(format!(
            "index {y} is out of bounds for axis 0 with size {}",
            img.h
        ));
    }
    if let Some((x, _)) = px.iter().flatten().find(|(x, _)| usize::from(*x) >= img.w) {
        return Err(format!(
            "index {x} is out of bounds for axis 1 with size {}",
            img.w
        ));
    }
    Ok(px
        .iter()
        .map(|p| match p {
            Some((x, y)) => img.g[usize::from(*y) * img.w + usize::from(*x)],
            None => 0,
        })
        .collect())
}

/// 파이썬 판 to_cells — 500m 칸. 칠한 100m 칸이 절반이 안 되면 0, 넘으면 면적이 가장 넓은 등급(같으면 위험한 쪽).
pub fn to_cells(sub: &[u8]) -> Vec<u8> {
    let (sw, sh) = sub_shape();
    let (w, h) = (sw / SUB, sh / SUB);
    let mut out = vec![0u8; w * h];
    for r in 0..h {
        for k in 0..w {
            let mut cnt = [0usize; 6];
            for dr in 0..SUB {
                for dk in 0..SUB {
                    cnt[usize::from(sub[(r * SUB + dr) * sw + k * SUB + dk])] += 1;
                }
            }
            let total: usize = cnt[1..].iter().sum();
            if total * 2 < SUB * SUB {
                continue;
            }
            let mut best = 1;
            for g in 2..=5 {
                if cnt[g] > cnt[best] {
                    best = g;
                }
            }
            out[r * w + k] = best as u8;
        }
    }
    out
}

/// 파이썬 판 sigun_area — 경남 시군별 등급 면적(㎢) [(이름, [1..5등급])] + ("경남", 합).
pub fn sigun_area(sub: &[u8]) -> Vec<(String, [f64; 5])> {
    let b = &GEO.hr;
    let (sw, _) = sub_shape();
    let mut out = Vec::new();
    let mut tot = [0.0f64; 5];
    for s in GEO.siguns.iter().filter(|s| s.kind == "gn") {
        let mut cnt = [0u64; 6];
        for &i in s.cells() {
            // 시군 칸 지도는 행 남→북 — 100m 칸 지도(북→남)로 뒤집어 5×5 로 편다
            let (row, col) = (i / b.w, i % b.w);
            let r = b.h - 1 - row;
            for dr in 0..SUB {
                for dk in 0..SUB {
                    cnt[usize::from(sub[(r * SUB + dr) * sw + col * SUB + dk])] += 1;
                }
            }
        }
        let row: [f64; 5] = std::array::from_fn(|g| round_n(cnt[g + 1] as f64 * SUB_KM2, 2));
        for (t, v) in tot.iter_mut().zip(row) {
            *t += v;
        }
        out.push((s.name.clone(), row));
    }
    out.push(("경남".into(), tot.map(|x| round_n(x, 2))));
    out
}

/// 그릴 등급(1~5) 모음 — 비트 g 가 켜지면 g 등급. 화면이 등급을 낱낱이 고른다(`g=1,3`), 옛 `max=3` 은 1~3.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GradeSet(u8);

impl GradeSet {
    #[cfg(test)]
    pub const ALL: Self = Self(0b11_1110);

    /// 1 ~ max 등급(옛 `max`)
    pub fn upto(max: u8) -> Self {
        Self((1..=max.min(5)).fold(0, |m, g| m | 1 << g))
    }

    pub fn has(self, g: u8) -> bool {
        (1..=5).contains(&g) && self.0 & (1 << g) != 0
    }

    /// `g=1,2,3` — 쉼표로 가른 1~5 등급, 하나 이상 · 겹침 없음(빈 칸 · 공백 · 다른 글자 없이). 아니면 None.
    pub fn parse(s: &str) -> Option<Self> {
        let mut m = 0u8;
        for part in s.split(',') {
            let g = match part.as_bytes() {
                [d @ b'1'..=b'5'] => d - b'0',
                _ => return None,
            };
            if m & (1 << g) != 0 {
                return None;
            }
            m |= 1 << g;
        }
        Some(Self(m))
    }
}

/// 파이썬 판 cells_png — 칸 등급 → 투명 RGBA PNG(산림청 색), scale 배(nearest). 줄씩 눌러 쓴다(큰 scale 도 메모리를 다 잡지 않게).
/// 고르지 않은 등급(`keep` 밖)은 투명.
pub fn cells_png(
    cells: &[u8],
    w: usize,
    h: usize,
    keep: GradeSet,
    scale: usize,
) -> Result<Vec<u8>, String> {
    let rgba = |g: u8| -> [u8; 4] {
        if !keep.has(g) {
            return [0; 4];
        }
        RGB_GRADE
            .iter()
            .find(|(_, x)| *x == g)
            .map_or([0; 4], |(c, _)| [c[0], c[1], c[2], 255])
    };
    let (ow, oh) = (w * scale, h * scale);
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, ow as u32, oh as u32);
        enc.set_color(ColorType::Rgba);
        enc.set_depth(BitDepth::Eight);
        let mut wr = enc.write_header().map_err(|e| e.to_string())?;
        let mut st = wr.stream_writer().map_err(|e| e.to_string())?;
        let mut line = vec![0u8; ow * 4];
        for r in 0..h {
            for k in 0..w {
                let p = rgba(cells[r * w + k]);
                for s in 0..scale {
                    let j = (k * scale + s) * 4;
                    line[j..j + 4].copy_from_slice(&p);
                }
            }
            for _ in 0..scale {
                st.write_all(&line).map_err(|e| e.to_string())?;
            }
        }
        st.finish().map_err(|e| e.to_string())?;
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn sizes_like_python() {
        assert_eq!(raw_size(), (2410, 1810));
        assert_eq!(sub_shape(), (2080, 1890));
        assert_eq!(SUB_KM2, 0.010000000000000002);
    }

    #[test]
    fn gradient_like_numpy() {
        // np.gradient(np.array([[1.0, 2.5, 4.5, 4.0]]), axis=1) == [1.5, 1.75, 0.75, -0.5]
        assert_eq!(
            gradient(&[1.0, 2.5, 4.5, 4.0], 4, 1, true),
            vec![1.5, 1.75, 0.75, -0.5]
        );
        assert_eq!(gradient(&[1.0, 4.0], 1, 2, false), vec![3.0, 3.0]);
    }
}
