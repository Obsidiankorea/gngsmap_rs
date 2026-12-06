use super::*;

/// 시험용 JPEG — image 부호기(SOF0 · YCbCr 1 · 2 · 3 · 1×1)
fn jpeg(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([
            (x * 7 % 256) as u8,
            (y * 5 % 256) as u8,
            ((x + y) % 256) as u8,
        ])
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .unwrap();
    out
}

/// 표지 m 의 첫 자리
fn find(b: &[u8], m: u8) -> usize {
    b.windows(2).position(|w| w == [0xFF, m]).unwrap()
}

/// SOI 뒤에 세그먼트 하나 끼우기
fn with_seg(b: &[u8], m: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = b[..2].to_vec();
    out.extend_from_slice(&[0xFF, m]);
    out.extend_from_slice(&u16::try_from(payload.len() + 2).unwrap().to_be_bytes());
    out.extend_from_slice(payload);
    out.extend_from_slice(&b[2..]);
    out
}

fn b64(b: &[u8]) -> String {
    format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(b)
    )
}

#[test]
fn thumb_is_pil_thumbnail() {
    // 파이썬 판 PIL 13 Image.thumbnail((1600, 1600)) 이 낸 크기 533가지(netguard 아래 — photo_thumb.txt)
    let table = include_str!("../photo_thumb.txt");
    let mut n = 0;
    for line in table.lines() {
        let v: Vec<u32> = line.split(' ').map(|x| x.parse().unwrap()).collect();
        let got = thumb(v[0], v[1]).unwrap_or((v[0], v[1]));
        assert_eq!(got, (v[2], v[3]), "{line}");
        n += 1;
    }
    assert_eq!(n, 533);
}

#[test]
fn accepts_plain_baseline() {
    let j = jpeg(40, 30);
    let h = scan(&j).unwrap();
    assert_eq!((h.w, h.h, h.comment), (40, 30, None));
    let out = prepare(&b64(&j)).unwrap();
    // libjpeg 기본 JFIF 머리 · 주석 없음
    assert!(
        out.starts_with(b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00")
    );
    assert!(!out.windows(2).any(|w| w == [0xFF, 0xFE]));
    let back = scan(&out).unwrap();
    assert_eq!((back.w, back.h), (40, 30));
    // 앞 글은 보지 않는다(split(",", 1)[-1]) · 쉼표가 없으면 통째로
    let raw = base64::engine::general_purpose::STANDARD.encode(&j);
    assert!(prepare(&raw).is_some());
    assert!(prepare(&format!("data:text/plain,{raw}")).is_some());
}

#[test]
fn resizes_like_thumbnail() {
    let out = prepare(&b64(&jpeg(1601, 1600))).unwrap();
    let h = scan(&out).unwrap();
    assert_eq!((h.w, h.h), (1600, 1599));
    let out = prepare(&b64(&jpeg(3, 1700))).unwrap();
    let h = scan(&out).unwrap();
    assert_eq!((h.w, h.h), (3, 1600));
}

#[test]
fn keeps_last_comment_only() {
    let j = jpeg(8, 8);
    // 뒤에 끼운 것이 앞에 온다 — 파일 차례는 '둘째' · '첫째'
    let two = with_seg(&with_seg(&j, 0xFE, b"first"), 0xFE, b"second");
    assert_eq!(scan(&two).unwrap().comment.as_deref(), Some(&b"first"[..]));
    let out = prepare(&b64(&two)).unwrap();
    let at = find(&out, 0xFE);
    assert_eq!(&out[at + 4..at + 9], b"first");
    assert_eq!(at, 20, "COM 은 APP0 바로 뒤");
    // 마지막 주석이 비었으면 쓰지 않는다
    let empty = with_seg(&with_seg(&j, 0xFE, b""), 0xFE, b"old");
    let out = prepare(&b64(&empty)).unwrap();
    assert!(!out.windows(2).any(|w| w == [0xFF, 0xFE]));
    // 다른 APP · XMP · JFIF(dpi) 는 버린다
    let app = with_seg(
        &with_seg(&j, 0xE1, b"http://ns.adobe.com/xap/1.0/\0<x/>"),
        0xE3,
        b"junk",
    );
    let out = prepare(&b64(&app)).unwrap();
    assert!(
        !out.windows(2)
            .any(|w| w == [0xFF, 0xE1] || w == [0xFF, 0xE3])
    );
}

#[test]
fn forwards_what_python_may_treat_differently() {
    let j = jpeg(16, 16);
    let bad = |b: &[u8]| scan(b).is_none();
    for (m, p) in [
        (0xE1, &b"Exif\0\0MM\0*"[..]),
        (0xE2, b"ICC_PROFILE\0\x01\x01xx"),
        (0xE2, b"MPF\0II*\0"),
        (0xED, b"Photoshop 3.0\08BIM"),
        (0xEE, b"Adobe\0d\0\0\0\0\x01"),
        (0xE0, b"JFIF\0\x01"),
        (0xE0, b"JFIFx\x01\x01\0\0\x01\0\x01\0\0"),
        (0xC2, b"x"),
        (0xD8, b""),
    ] {
        assert!(bad(&with_seg(&j, m, p)), "{m:x} {p:?}");
    }
    // 잘림 · EOI 뒤 바이트 · 채움 바이트
    assert!(bad(&j[..j.len() - 1]));
    assert!(bad(&j[..j.len() / 2]));
    let mut t = j.clone();
    t.push(0);
    assert!(bad(&t));
    let mut f = j[..2].to_vec();
    f.push(0xFF);
    f.extend_from_slice(&j[2..]);
    assert!(bad(&f));
    // DRI 없는 RSTn
    let mut r = j.clone();
    let eoi = r.len() - 2;
    r.splice(eoi..eoi, [0xFF, 0xD0]);
    assert!(bad(&r));
    // DRI 가 있으면 받는다(풀기는 zune 이 판단)
    let dri = with_seg(&j, 0xDD, &[0, 0]);
    assert!(scan(&dri).is_some());
    assert!(bad(&with_seg(&j, 0xDD, &[0, 0, 0])));
    // 12비트 · 4성분 · RGB 성분 번호 · 0 크기
    let sof = find(&j, 0xC0);
    for (off, v) in [(4, 12u8), (9, 4)] {
        let mut x = j.clone();
        x[sof + off] = v;
        assert!(bad(&x));
    }
    let mut rgb = j.clone();
    for (k, id) in b"RGB".iter().copied().enumerate() {
        rgb[sof + 10 + 3 * k] = id;
    }
    assert!(bad(&rgb));
    let mut zero = j.clone();
    zero[sof + 5] = 0;
    zero[sof + 6] = 0;
    assert!(bad(&zero));
    // 넘친 허프만 표(길이 1 부호 셋) · DC 기호 16
    let dht = find(&j, 0xC4);
    let mut over = j.clone();
    over[dht + 5] = 3;
    assert!(bad(&over));
    let mut dc = j.clone();
    let n: usize = dc[dht + 5..dht + 21].iter().map(|&c| usize::from(c)).sum();
    assert_eq!(dc[dht + 4] >> 4, 0, "첫 DHT 는 DC");
    dc[dht + 21 + n - 1] = 16;
    assert!(bad(&dc));
    // 정의 안 된 양자화 표
    let mut q = j.clone();
    q[sof + 12] = 3;
    assert!(bad(&q));
    // 이미지 없는 파일 · JPEG 아님 · 빈 것
    assert!(bad(b"\xff\xd8\xff\xd9"));
    assert!(bad(b"\x89PNG\r\n\x1a\n"));
    assert!(bad(b""));
}

#[test]
fn base64_must_be_strict() {
    let j = jpeg(8, 8);
    let s = base64::engine::general_purpose::STANDARD.encode(&j);
    assert!(prepare(&format!("data:,{s}")).is_some());
    let (a, b) = s.split_at(10);
    let mut bad = vec![
        format!("data:,{a}\n{b}"),
        format!("data:,{a} {b}"),
        format!("a,b,{s}"),
        "data:,".into(),
        String::new(),
    ];
    if s.contains(['+', '/']) {
        bad.push(format!("data:,{}", s.replace('+', "-").replace('/', "_")));
    }
    if s.ends_with('=') {
        bad.push(format!("data:,{}", s.trim_end_matches('=')));
    }
    for x in bad {
        assert!(prepare(&x).is_none(), "{x:.40}");
    }
}

#[test]
fn size_limits() {
    let j = jpeg(8, 8);
    let sof = find(&j, 0xC0);
    for (h, w) in [(8193u16, 8u16), (8, 8193), (5000, 5000)] {
        let mut x = j.clone();
        x[sof + 5..sof + 7].copy_from_slice(&h.to_be_bytes());
        x[sof + 7..sof + 9].copy_from_slice(&w.to_be_bytes());
        assert!(scan(&x).is_none(), "{w}x{h}");
    }
    // 머리 크기와 풀린 크기가 다르면 넘긴다(zune 이 실패하거나 크기가 다름)
    let mut x = j.clone();
    x[sof + 5..sof + 7].copy_from_slice(&9u16.to_be_bytes());
    assert!(scan(&x).is_some());
    let h = scan(&x).unwrap();
    assert!(decode(&x, &h).is_none_or(|i| i.dimensions() == (8, 9)));
}

#[test]
fn small_subsampled_is_forwarded() {
    // 색차를 줄인 그림(Y 2×2)은 가로 · 세로 16 이상만 — 1×1(4:4:4)은 크기와 상관없이 받는다
    let j = jpeg(8, 8);
    let sof = find(&j, 0xC0);
    let mut x = j.clone();
    x[sof + 11] = 0x22;
    assert!(scan(&x).is_none());
    for (h, w) in [(16u16, 16u16), (40, 40)] {
        let mut y = x.clone();
        y[sof + 5..sof + 7].copy_from_slice(&h.to_be_bytes());
        y[sof + 7..sof + 9].copy_from_slice(&w.to_be_bytes());
        assert!(scan(&y).is_some(), "{w}x{h}");
    }
    for (h, w) in [(15u16, 40u16), (40, 15)] {
        let mut y = x.clone();
        y[sof + 5..sof + 7].copy_from_slice(&h.to_be_bytes());
        y[sof + 7..sof + 9].copy_from_slice(&w.to_be_bytes());
        assert!(scan(&y).is_none(), "{w}x{h}");
    }
    assert!(scan(&jpeg(3, 2)).is_some());
}
