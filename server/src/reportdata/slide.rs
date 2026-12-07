//! `slide-img` — 받아 둔 산림청 위험도 등급(원본 `raw_<anal>.png`, EPSG:4326 · 0.001° — watch/sansatai/risk.rs `BBOX`)을
//! 요청한 Web Mercator(EPSG:3857) 상자 · 크기로 다시 뽑는다. 보고서 `rust/reports/src/slide.rs` 가 산림청 iServer
//! `HAZARD/image.png?viewBounds=…&prjCoordSys={"epsgCode":3857}` 로 받던 그림 자리.
//!
//! - 픽셀 가운데의 경위도에 가장 가까운 원본 픽셀(최근접) — 색은 산림청 등급 색 그대로(알파 255), 고르지 않은 등급 · 산림 아님은 투명.
//! - 저장된 격자가 상자를 다 덮지 못하면 그리지 않는다(없는 픽셀을 지어내지 않는다) — 부르는 쪽이 404 로.
//! - 메르카토르는 x 가 경도만, y 가 위도만 바꾸므로 열 · 행 번호를 따로 셈한다.

use std::f64::consts::PI;

use crate::watch::sansatai::risk::{BBOX, GradeSet, Grades, PX, cells_png};

/// 웹 메르카토르 반지름 × π(EPSG:3857 한 끝)
pub const R: f64 = 20_037_508.342_789_244;
/// 한 변 최대 픽셀 · 전체 최대
pub const MAX_SIDE: usize = 4096;
pub const MAX_PIXELS: usize = 8 * 1024 * 1024;

/// 경위도 → EPSG:3857 미터
pub fn to_merc(lon: f64, lat: f64) -> (f64, f64) {
    let x = lon / 180.0 * R;
    let y = (PI / 4.0 + lat.to_radians() / 2.0).tan().ln() / PI * R;
    (x, y)
}

/// EPSG:3857 미터 → 경위도
pub fn to_lonlat(x: f64, y: f64) -> (f64, f64) {
    (x / R * 180.0, (y / R * PI).sinh().atan().to_degrees())
}

/// 메르카토르 상자 `[왼, 아래, 오른, 위]`(미터)의 경위도 범위가 저장된 격자 안인가. 아니면 그 범위(글).
pub fn covers(m: [f64; 4]) -> Result<(), String> {
    let (lo0, la0) = to_lonlat(m[0], m[1]);
    let (lo1, la1) = to_lonlat(m[2], m[3]);
    // 실수 끝자리만큼은 봐준다(0.001° 의 1/1000)
    let e = PX * 1e-3;
    if lo0 >= BBOX[0] - e && la0 >= BBOX[1] - e && lo1 <= BBOX[2] + e && la1 <= BBOX[3] + e {
        Ok(())
    } else {
        Err(format!(
            "요청 범위(경도 {lo0:.4}~{lo1:.4}, 위도 {la0:.4}~{la1:.4})가 저장된 산림청 등급 격자(경도 {}~{}, 위도 {}~{}) 밖으로 나간다 — 그리지 않는다",
            BBOX[0], BBOX[2], BBOX[1], BBOX[3]
        ))
    }
}

/// 등급 격자 → 상자 · 크기의 등급(행 북→남). `covers` 를 먼저 본 뒤에 부른다.
pub fn resample(src: &Grades, m: [f64; 4], w: usize, h: usize) -> Vec<u8> {
    let col = |i: usize| -> usize {
        let x = m[0] + (i as f64 + 0.5) * (m[2] - m[0]) / w as f64;
        let lon = to_lonlat(x, 0.0).0;
        (((lon - BBOX[0]) / PX).floor().max(0.0) as usize).min(src.w.saturating_sub(1))
    };
    let row = |j: usize| -> usize {
        let y = m[3] - (j as f64 + 0.5) * (m[3] - m[1]) / h as f64;
        let lat = to_lonlat(0.0, y).1;
        (((BBOX[3] - lat) / PX).floor().max(0.0) as usize).min(src.h.saturating_sub(1))
    };
    let cols: Vec<usize> = (0..w).map(col).collect();
    let mut out = Vec::with_capacity(w * h);
    for j in 0..h {
        let r = row(j) * src.w;
        out.extend(cols.iter().map(|&c| src.g[r + c]));
    }
    out
}

/// 그림(PNG, RGBA)
pub fn render(
    src: &Grades,
    m: [f64; 4],
    w: usize,
    h: usize,
    keep: GradeSet,
) -> Result<Vec<u8>, String> {
    covers(m)?;
    cells_png(&resample(src, m, w, h), w, h, keep, 1)
}

/// `bbox=왼,아래,오른,위` — srs 4326(경위도, 기본) 이면 미터로 바꾼다. 꼴이 틀리면 None.
pub fn parse_bbox(s: &str, srs: &str) -> Option<[f64; 4]> {
    let v: Vec<f64> = s
        .split(',')
        .map(|x| x.trim().parse::<f64>().ok().filter(|f| f.is_finite()))
        .collect::<Option<_>>()?;
    let [a, b, c, d] = v[..] else { return None };
    if a >= c || b >= d {
        return None;
    }
    match srs {
        "4326" | "EPSG:4326" => {
            let ok = |lon: f64, lat: f64| {
                (-180.0..=180.0).contains(&lon) && (-85.0..=85.0).contains(&lat)
            };
            if !ok(a, b) || !ok(c, d) {
                return None;
            }
            let (x0, y0) = to_merc(a, b);
            let (x1, y1) = to_merc(c, d);
            Some([x0, y0, x1, y1])
        }
        "3857" | "EPSG:3857" => {
            let ok = |v: f64| (-R..=R).contains(&v);
            [a, b, c, d].iter().all(|v| ok(*v)).then_some([a, b, c, d])
        }
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 원본 격자 크기의 가짜 등급 — 경도 128.5° 서쪽은 1등급, 동쪽은 5등급, 위도 35.0° 남쪽은 산림 아님(0)
    pub(crate) fn fake() -> Grades {
        let (w, h) = crate::watch::sansatai::risk::raw_size();
        let mut g = vec![0u8; w * h];
        for r in 0..h {
            let lat = BBOX[3] - (r as f64 + 0.5) * PX;
            for k in 0..w {
                let lon = BBOX[0] + (k as f64 + 0.5) * PX;
                g[r * w + k] = if lat < 35.0 {
                    0
                } else if lon < 128.5 {
                    1
                } else {
                    5
                };
            }
        }
        Grades { w, h, g }
    }

    #[test]
    fn mercator_round_trip() {
        let (x, y) = to_merc(127.55, 34.47);
        let (lo, la) = to_lonlat(x, y);
        assert!((lo - 127.55).abs() < 1e-9 && (la - 34.47).abs() < 1e-9);
    }

    #[test]
    fn report_box_is_covered_but_wider_is_not() {
        let m = parse_bbox("127.55,34.47,129.27,35.95", "4326").unwrap();
        assert!(covers(m).is_ok());
        let wide = parse_bbox("127.0,34.47,129.27,35.95", "4326").unwrap();
        let e = covers(wide).unwrap_err();
        assert!(e.contains("밖으로"), "{e}");
        // 3857 그대로도 받는다
        let m2 = parse_bbox(&format!("{},{},{},{}", m[0], m[1], m[2], m[3]), "3857").unwrap();
        assert_eq!(m, m2);
        for bad in [
            "1,2,3",
            "129,34,128,35",
            "a,b,c,d",
            "127,34,129,90",
            "1,2,3,4,5",
        ] {
            assert!(parse_bbox(bad, "4326").is_none(), "{bad}");
        }
        assert!(parse_bbox("127,34,129,35", "5186").is_none());
    }

    #[test]
    fn resample_picks_the_grade_under_each_pixel() {
        let src = fake();
        let m = parse_bbox("128.0,34.5,129.0,35.5", "4326").unwrap();
        let (w, h) = (100, 80);
        let g = resample(&src, m, w, h);
        assert_eq!(g.len(), w * h);
        // 왼 위(128.0x°, 35.4x°) 1등급 · 오른 위 5등급 · 아래(34.5x°) 산림 아님
        assert_eq!(g[0], 1);
        assert_eq!(g[w - 1], 5);
        assert_eq!(g[(h - 1) * w], 0);
        // 경도 128.5 가 가운데 열에서 바뀐다
        let first5 = (0..w).position(|k| g[k] == 5).unwrap();
        assert!((49..=51).contains(&first5), "{first5}");
    }
}
