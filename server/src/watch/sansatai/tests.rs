//! 산사태정보시스템 — 셈 · 풀기를 파이썬 판으로 잰 값과 견준다.

use sha2::{Digest, Sha256};

use super::*;

fn hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// 시험 그림 — 이관 때 파이썬 판 시험 도구(parity_sansatai `synth`, monitoring-rs 기록)와 같은 규칙
pub(crate) fn synth(w: usize, h: usize, seed: u32) -> Vec<u8> {
    const COLORS: [[u8; 4]; 7] = [
        [0, 0, 0, 0],
        [255, 0, 0, 255],
        [255, 201, 0, 255],
        [182, 255, 142, 255],
        [48, 194, 255, 255],
        [0, 0, 255, 255],
        [255, 0, 0, 0],
    ];
    let mut px = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let v =
                ((x as u32 / 37 + seed) * 7 + (y as u32 / 23) * 13 + (x as u32 * y as u32) % 5) % 9;
            let c = if v < 7 {
                COLORS[v as usize]
            } else {
                [254, 0, 0, 255]
            };
            px.extend_from_slice(&c);
        }
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().unwrap();
        wr.write_image_data(&px).unwrap();
    }
    out
}

#[test]
fn build_risk_like_python() {
    let (w, h) = risk::raw_size();
    let png = synth(w, h, 3);
    let g = risk::grade_image(&png).unwrap();
    let sub = risk::to_sub(&g).unwrap();
    let cells = risk::to_cells(&sub);
    let area = risk::sigun_area(&sub);
    let area_val = Val::Obj(
        area.iter()
            .map(|(n, v)| {
                (
                    n.clone(),
                    Val::List(v.iter().map(|x| Val::Float(*x)).collect()),
                )
            })
            .collect(),
    );
    // 파이썬 판 sansatai.build_risk(같은 그림)로 잰 값(이관 때 잰 것)
    let want = include_str!("truth.json");
    let want: serde_json::Value = serde_json::from_str(want).unwrap();
    assert_eq!(hex(&sub), want["sub"].as_str().unwrap(), "100m 칸");
    assert_eq!(hex(&cells), want["cells"].as_str().unwrap(), "500m 칸");
    assert_eq!(
        area_val.dumps(),
        want["area"].as_str().unwrap(),
        "시군 면적"
    );
    let s = summary("2026120609", &area, &area_val);
    assert_eq!(s.dumps(), want["summary"].as_str().unwrap(), "요약");
    // 작은 그림 — numpy IndexError 글
    let small = risk::grade_image(&synth(100, 50, 0)).unwrap();
    assert_eq!(
        risk::to_sub(&small).unwrap_err(),
        want["small_err"].as_str().unwrap()
    );
}

#[test]
fn cells_png_decodes_to_same_pixels() {
    let cells: Vec<u8> = (0..12).map(|i| (i % 6) as u8).collect();
    let png = risk::cells_png(&cells, 4, 3, risk::GradeSet::upto(3), 2).unwrap();
    let mut dec = png::Decoder::new(std::io::Cursor::new(&png))
        .read_info()
        .unwrap();
    let mut buf = vec![0; dec.output_buffer_size().unwrap()];
    let info = dec.next_frame(&mut buf).unwrap();
    assert_eq!((info.width, info.height), (8, 6));
    // (0,0) 등급 0 → 투명, (1,0) 1 → 빨강, (2,0) 2 → 노랑, (3,0) 3 → 연두, (0,1) 4 → max 3 넘어 투명
    let at = |x: usize, y: usize| &buf[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4];
    assert_eq!(at(0, 0), [0, 0, 0, 0]);
    assert_eq!(at(2, 1), [255, 0, 0, 255]);
    assert_eq!(at(5, 0), [255, 201, 0, 255]);
    assert_eq!(at(7, 1), [182, 255, 142, 255]);
    assert_eq!(at(0, 2), [0, 0, 0, 0]);
}

#[test]
fn anal_and_indent_like_python() {
    assert_eq!(
        latest_anal("x/real_time_hazard_12345/real_time_hazard_2026120609/y").as_deref(),
        Some("2026120609")
    );
    assert_eq!(latest_anal("real_time_hazard_202612060"), None);
    let v = cpyjson::loads(r#"{"a": [], "b": {"c": [1, {"d": null}]}, "e": {}}"#).unwrap();
    // json.dumps(v, indent=1, ensure_ascii=False)
    assert_eq!(
        dumps_indent1(&v),
        "{\n \"a\": [],\n \"b\": {\n  \"c\": [\n   1,\n   {\n    \"d\": null\n   }\n  ]\n },\n \"e\": {}\n}"
    );
    let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap();
    let z = |c: &str| cpyjson::loads(&format!("{{\"checked\": \"{c}\"}}")).unwrap();
    assert!(!zones_due(
        Some(&z("2026-11-07T00:00:01")),
        t("2026-12-07 00:00:00")
    ));
    assert!(zones_due(
        Some(&z("2026-11-07T00:00:00")),
        t("2026-12-07 00:00:00")
    ));
    assert!(zones_due(
        Some(&z("2026-11-30T00:00:00+09:00")),
        t("2026-12-07 00:00:00")
    ));
    assert!(zones_due(None, t("2026-12-07 00:00:00")));
}

#[test]
fn grade_filter_keeps_only_chosen() {
    // 지어낸 칸 — 0 · 1 · 2 · 3 · 4 · 5 등급 한 줄
    let cells: Vec<u8> = (0..6).collect();
    let png = risk::cells_png(&cells, 6, 1, risk::GradeSet::parse("2,5").unwrap(), 1).unwrap();
    let mut dec = png::Decoder::new(std::io::Cursor::new(&png))
        .read_info()
        .unwrap();
    let mut buf = vec![0; dec.output_buffer_size().unwrap()];
    dec.next_frame(&mut buf).unwrap();
    let alpha: Vec<u8> = buf.chunks(4).map(|p| p[3]).collect();
    assert_eq!(alpha, [0, 0, 255, 0, 0, 255]);
    assert_eq!(&buf[8..12], [255, 201, 0, 255]);
    assert_eq!(&buf[20..24], [0, 0, 255, 255]);
}

#[test]
fn png_query_grades() {
    let keep = |q: &str| png_query(Some(q)).map(|p| p.keep);
    let g = |s: &str| risk::GradeSet::parse(s).unwrap();
    // 없으면 전체(옛 기본 max=5), 옛 max 는 1~max
    assert_eq!(png_query(None).map(|p| p.keep), Some(risk::GradeSet::ALL));
    assert_eq!(keep("max=3"), Some(g("1,2,3")));
    assert_eq!(keep("max=5&res=100"), Some(risk::GradeSet::ALL));
    // g — 차례는 상관없다
    assert_eq!(keep("g=3,1"), Some(g("1,3")));
    assert_eq!(keep("anal=2026120718&g=4&res=100"), Some(g("4")));
    assert_eq!(keep("g=1,2,3,4,5"), Some(risk::GradeSet::ALL));
    assert!(g("1,3").has(3) && !g("1,3").has(2) && !g("1,3").has(0));
    // 엄격히 — 빈 · 범위 밖 · 겹침 · 공백 · 다른 글자 · 끝 쉼표 · 둘 다 · 두 번
    for bad in [
        "g=",
        "g=0",
        "g=6",
        "g=1,1",
        "g=1,,2",
        "g=1,",
        "g=%201",
        "g=a",
        "g=12",
        "g=1&max=3",
        "g=1&g=2",
        "max=0",
        "max=6",
    ] {
        assert!(png_query(Some(bad)).is_none(), "{bad}");
    }
}

#[test]
fn around_counts_grades_in_the_circle() {
    use super::risk::{Around, BBOX, Grades, PX, around};
    // 원본 크기 가짜 — 모두 5등급, (128.5°, 35.2°) 자리 한 픽셀만 1등급, 그 동쪽 3픽셀(≈270m) 2등급, 동쪽 20픽셀은 산림 아님
    let (w, h) = super::risk::raw_size();
    let mut g = vec![5u8; w * h];
    let (c, r) = (
        ((128.5005 - BBOX[0]) / PX) as usize,
        ((BBOX[3] - 35.2005) / PX) as usize,
    );
    g[r * w + c] = 1;
    g[r * w + c + 3] = 2;
    g[r * w + c + 20] = 0;
    let src = Grades { w, h, g };
    let a = around(&src, 35.2005, 128.5005, 300.0).unwrap();
    assert_eq!(a.at, 1);
    assert_eq!(a.worst(), 1);
    assert_eq!((a.n[1], a.n[2], a.n[0]), (1, 1, 0));
    assert!(a.n[5] > 20);
    // 반경 0 — 그 자리 한 픽셀만
    assert_eq!(
        around(&src, 35.2005, 128.5005, 0.0),
        Some(Around {
            at: 1,
            n: [0, 1, 0, 0, 0, 0]
        })
    );
    // 2km — 산림 아님 픽셀도 센다
    assert_eq!(around(&src, 35.2005, 128.5005, 2000.0).unwrap().n[0], 1);
    // 상자 밖
    assert_eq!(around(&src, 33.0, 128.5, 300.0), None);
}
