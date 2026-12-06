//! 현장 사진 올리기 — 파이썬 판 reply._photo(`POST /r/{token}` · `/note` 의 `photo`). 사진 스위치(`GN_REPLY_PHOTO=1`) 뒤.
//!
//! 파이썬 판: `Image.open(io.BytesIO(base64.b64decode(data_url.split(",", 1)[-1])))` → `convert("RGB")` →
//! `thumbnail((1600, 1600))` → `save(<state>/replies/<기록 번호>.jpg, "JPEG", quality=82)`. 못 읽으면 400(그 줄도 되돌림).
//!
//! **Rust 는 파이썬 판이 틀림없이 받을 꼴만 받는다** — 나머지는 아무것도 쓰기 전에 넘긴다(거절도 파이썬 판이 한다):
//! - 엄격한 base64(표준 글자 · 맞는 `=` · 공백 없음 — 파이썬 판은 엉뚱한 글자를 버리고 읽지만 이 꼴에서는 같은 바이트).
//! - 기본(baseline, SOF0) 8비트 JPEG, 회색(1성분, 1×1) 또는 YCbCr(성분 번호 1 · 2 · 3, Y 1×1 · 2×1 · 1×2 · 2×2, Cb · Cr 1×1).
//!   표지는 SOI 다음 빈틈 없이 이어지고, 표(DQT · DHT · DRI)는 libjpeg 가 멈출(ERREXIT) 꼴이 아니며, 쓰는 표가 모두 정의돼 있고,
//!   훑기(SOS)는 하나 · 성분 전부 · Ss 0 Se 63 Ah Al 0, 그 뒤 엔트로피 자료가 EOI 로 끝나고 EOI 뒤에 아무것도 없다.
//!   → libjpeg 가 더 읽을 것 없이 끝까지 간다(잘린 파일 — 파이썬 판 'image file is truncated' — 은 EOI 가 없어 넘긴다).
//! - PIL 이 따로 읽어 결과가 갈릴 수 있는 덧붙임은 넘긴다: Exif(dpi 읽기) · ICC · MPF(MPO 로 연다) · Photoshop · Adobe(색 변환).
//!   PNG · 점진(progressive) · 산술 부호 · CMYK · 12비트 · 그 밖의 꼴도 모두 넘긴다(화면은 늘 canvas JPEG 를 보낸다 — r.html).
//! - 크기 한도: 가로 · 세로 8192 이하 · 2,400만 칸 이하(파이썬 판은 89,478,485 넘으면 경고, 그 두 배면 400 — Rust 는 훨씬 아래에서 넘긴다).
//!   색차를 줄인(4:2:0 · 4:2:2 · 4:4:0) 그림은 가로 · 세로 16 이상만(가장자리 색차 늘리기가 풀이기마다 달라 작은 그림은 눈에 띄게 다르다).
//! - zune-jpeg(엄격 모드)가 풀지 못하면 넘긴다.
//!
//! 파이썬 판과 같게 하는 것: 크기는 PIL `thumbnail` 의 `round_aspect`(긴 변 1600, 바닥 · 천장 중 가로세로 비가 가까운 것, 같으면 바닥, 1 이상),
//! 방향은 돌리지 않는다(PIL 도 EXIF 방향을 쓰지 않는다 — Exif 든 사진은 어차피 넘긴다), 메타는 PIL `_save` 그대로 —
//! JFIF APP0(1.01 · 단위 0 · 1×1, libjpeg 기본)과 **마지막 COM 주석**(`info["comment"]`, 비었으면 안 씀)만, 그 밖은 버린다.
//! 다른 것(알고 두는 차이): 바이트 — 다른 풀이기(zune-jpeg) · 줄이기(Catmull-Rom 한 번, PIL 은 2배 넘게 줄일 때 먼저 상자 줄이기) ·
//! 부호기(image, 같은 IJG 표 quality 82 이지만 색차를 줄이지 않는 4:4:4 — PIL 은 4:2:0).

use std::sync::OnceLock;

use base64::Engine;

/// 사진 스위치 — main 이 `GN_REPLY_PHOTO=1`(쓰기 스위치와 같이)일 때만 채운다
pub static SWITCH: OnceLock<()> = OnceLock::new();

/// `GN_REPLY_PHOTO=1` 이면 Ok(true). 쓰기 스위치 없이 켜면 뜨지 않는다(잘못 켠 것을 조용히 넘기지 않게).
pub fn from_env(writes: bool) -> anyhow::Result<bool> {
    if std::env::var("GN_REPLY_PHOTO").ok().as_deref() != Some("1") {
        return Ok(false);
    }
    if !writes {
        anyhow::bail!("GN_REPLY_PHOTO=1 은 GN_WRITE=1(쓸 수 있는 GN_STATE)과 같이 켠다");
    }
    let _ = SWITCH.set(());
    Ok(true)
}

/// 가로 · 세로 한도(파이썬 판보다 좁다 — 넘으면 넘긴다)
const MAX_SIDE: u32 = 8192;
/// 칸 수 한도
const MAX_PIXELS: u64 = 24_000_000;
/// PIL thumbnail((1600, 1600))
const THUMB: u32 = 1600;
/// PIL save(quality=82)
const QUALITY: u8 = 82;

/// 화면이 보낸 data URL → 저장할 JPEG 바이트. None = 파이썬 판이 틀림없이 받는다고 말할 수 없다(넘긴다).
pub fn prepare(data_url: &str) -> Option<Vec<u8>> {
    // data_url.split(",", 1)[-1] — 앞 글은 보지 않는다
    let b64 = data_url.split_once(',').map_or(data_url, |(_, b)| b);
    let raw = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let head = scan(&raw)?;
    let rgb = decode(&raw, &head)?;
    let rgb = match thumb(head.w, head.h) {
        None => rgb,
        Some((w, h)) => {
            image::imageops::resize(&rgb, w, h, image::imageops::FilterType::CatmullRom)
        }
    };
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, QUALITY)
        .encode_image(&rgb)
        .ok()?;
    rewrap(&out, head.comment.as_deref())
}

/// 파이썬 판 없이(GN_NO_PYTHON) — `prepare` 가 넘기던 꼴의 Rust 답(PORTING.md '남은 일' 4 제안):
/// 느슨한 base64(알파벳 밖 글자는 버림 · `=` 는 있어도 없어도) · 점진 · CMYK · Exif · ICC 든 JPEG(zune-jpeg 느슨한 모드) · PNG(8비트로 펼침, 알파는 버림)를
/// 받아 같은 크기 줄이기 · 같은 부호기로. Exif 방향은 **돌리지 않는다**(지금처럼), 메타는 JFIF 만. 그 밖은 None(400 '사진을 읽지 못했습니다').
/// 한도는 가로 · 세로 8192 · 2,400만 칸 그대로.
pub fn prepare_lenient(data_url: &str) -> Option<Vec<u8>> {
    if let Some(j) = prepare(data_url) {
        return Some(j);
    }
    let b64 = data_url.split_once(',').map_or(data_url, |(_, b)| b);
    let clean: String = b64
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/'))
        .collect();
    let engine = base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new()
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
    );
    let raw = engine.decode(clean).ok()?;
    let rgb = if raw.starts_with(&[0xFF, 0xD8, 0xFF]) {
        let opts = zune_core::options::DecoderOptions::default()
            .set_max_width(MAX_SIDE as usize)
            .set_max_height(MAX_SIDE as usize)
            .jpeg_set_out_colorspace(zune_core::colorspace::ColorSpace::RGB);
        let mut dec = zune_jpeg::JpegDecoder::new_with_options(
            zune_core::bytestream::ZCursor::new(&raw),
            opts,
        );
        let px = dec.decode().ok()?;
        let (w, h) = dec.dimensions()?;
        let (w, h) = (u32::try_from(w).ok()?, u32::try_from(h).ok()?);
        if u64::from(w) * u64::from(h) > MAX_PIXELS {
            return None;
        }
        image::RgbImage::from_raw(w, h, px)?
    } else if raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        png_rgb(&raw)?
    } else {
        return None;
    };
    let (w, h) = rgb.dimensions();
    let rgb = match thumb(w, h) {
        None => rgb,
        Some((w, h)) => {
            image::imageops::resize(&rgb, w, h, image::imageops::FilterType::CatmullRom)
        }
    };
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, QUALITY)
        .encode_image(&rgb)
        .ok()?;
    rewrap(&out, None)
}

/// PNG → RGB(8비트로 펼침 · 팔레트 펼침 · 알파 버림 — PIL convert("RGB") 처럼 섞지 않는다)
fn png_rgb(raw: &[u8]) -> Option<image::RgbImage> {
    use png::{BitDepth, ColorType, Transformations};
    let mut dec = png::Decoder::new(std::io::Cursor::new(raw));
    dec.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let mut reader = dec.read_info().ok()?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return None;
    }
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let out = reader.next_frame(&mut buf).ok()?;
    if out.bit_depth != BitDepth::Eight {
        return None;
    }
    let n = match out.color_type {
        ColorType::Grayscale => 1,
        ColorType::GrayscaleAlpha => 2,
        ColorType::Rgb => 3,
        ColorType::Rgba => 4,
        ColorType::Indexed => return None,
    };
    let (wu, line) = (w as usize, out.line_size);
    let mut px = Vec::with_capacity(wu * h as usize * 3);
    for y in 0..h as usize {
        let row = buf.get(y * line..y * line + wu * n)?;
        for p in row.chunks_exact(n) {
            if n < 3 {
                px.extend_from_slice(&[p[0], p[0], p[0]]);
            } else {
                px.extend_from_slice(&p[..3]);
            }
        }
    }
    image::RgbImage::from_raw(w, h, px)
}

/// SOF 와 PIL 이 기억하는 주석
#[derive(Debug, PartialEq)]
struct Head {
    w: u32,
    h: u32,
    /// 마지막 COM(PIL `info["comment"]` — 뒤의 것이 앞의 것을 덮는다). 빈 것도 그대로(빈 COM 은 앞 주석을 지운다)
    comment: Option<Vec<u8>>,
}

fn be16(b: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes([
        *b.get(at)?,
        *b.get(at + 1)?,
    ])))
}

/// 표지 하나씩 — 파이썬 판(PIL + libjpeg)이 받을 꼴만 Some
fn scan(b: &[u8]) -> Option<Head> {
    // PIL _accept: FF D8 FF
    if !b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return None;
    }
    let mut pos = 2;
    let mut quant = [false; 4];
    // [DC · AC][번호]
    let mut huff = [[false; 4]; 2];
    let mut restart = false;
    let mut frame: Option<Frame> = None;
    let mut comment = None;
    loop {
        // 채움 바이트(FF FF) · 쓰레기 바이트 없이 바로 다음 표지
        if *b.get(pos)? != 0xFF {
            return None;
        }
        let m = *b.get(pos + 1)?;
        if m == 0xDA {
            let Frame { w, h, comps } = frame?;
            let len = be16(b, pos + 2)?;
            let seg = b.get(pos + 4..pos + 2 + len)?;
            sos(seg, &comps, &quant, &huff)?;
            entropy(b, pos + 2 + len, restart)?;
            return Some(Head { w, h, comment });
        }
        let len = be16(b, pos + 2)?;
        if len < 2 {
            return None;
        }
        let seg = b.get(pos + 4..pos + 2 + len)?;
        match m {
            0xE0..=0xEF => app(m, seg)?,
            0xFE => comment = Some(seg.to_vec()),
            0xDB => dqt(seg, &mut quant)?,
            0xC4 => dht(seg, &mut huff)?,
            0xDD => {
                if seg.len() != 2 {
                    return None;
                }
                restart = be16(seg, 0)? != 0;
            }
            0xC0 if frame.is_none() => frame = Some(sof(seg)?),
            _ => return None,
        }
        pos += 2 + len;
    }
}

/// APPn — PIL 이 따로 읽는 것 중 결과가 갈릴 수 있는 것은 넘긴다
fn app(m: u8, s: &[u8]) -> Option<()> {
    let bad = match m {
        // JFIF: PIL i16(s, 5) 는 짧으면 struct.error, libjpeg 는 14바이트부터 JFIF 로 본다
        0xE0 => s.starts_with(b"JFIF") && !(s.len() >= 14 && s[4] == 0),
        0xE1 => s.starts_with(b"Exif\0\0"),
        0xE2 => s.starts_with(b"ICC_PROFILE\0") || s.starts_with(b"MPF\0"),
        0xED => s.starts_with(b"Photoshop 3.0\0"),
        0xEE => s.starts_with(b"Adobe"),
        _ => false,
    };
    (!bad).then_some(())
}

/// DQT — libjpeg get_dqt: 번호 4 넘음 · 길이 안 맞음은 ERREXIT
fn dqt(mut s: &[u8], quant: &mut [bool; 4]) -> Option<()> {
    while let Some((&pq_tq, rest)) = s.split_first() {
        let (pq, tq) = (pq_tq >> 4, usize::from(pq_tq & 15));
        if pq > 1 || tq > 3 {
            return None;
        }
        let n = 64 * (usize::from(pq) + 1);
        s = rest.get(n..)?;
        quant[tq] = true;
    }
    Some(())
}

/// DHT — libjpeg get_dht · jpeg_make_d_derived_tbl 이 ERREXIT 할 꼴(번호 · 개수 256 넘음 · 길이 · 부호 넘침 · DC 기호 15 넘음)은 넘긴다
fn dht(mut s: &[u8], huff: &mut [[bool; 4]; 2]) -> Option<()> {
    while let Some((&tc_th, rest)) = s.split_first() {
        let (tc, th) = (usize::from(tc_th >> 4), usize::from(tc_th & 15));
        if tc > 1 || th > 3 {
            return None;
        }
        let counts = rest.get(..16)?;
        let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
        if total > 256 {
            return None;
        }
        let syms = rest.get(16..16 + total)?;
        // 짧은 길이부터 부호를 차례로 — 어느 길이에서도 '모두 1' 부호를 넘으면 안 된다
        let mut code: u32 = 0;
        let (mut first, mut last) = (None, 0);
        for (i, &c) in counts.iter().enumerate() {
            if c > 0 {
                first.get_or_insert(i);
                last = i;
            }
        }
        if let Some(first) = first {
            for (i, &c) in counts.iter().enumerate().take(last + 1) {
                code += u32::from(c);
                if i >= first && code >= 1 << (i + 1) {
                    return None;
                }
                code <<= 1;
            }
        }
        if tc == 0 && syms.iter().any(|&v| v > 15) {
            return None;
        }
        huff[tc][th] = true;
        s = &rest[16 + total..];
    }
    Some(())
}

/// SOF0 — 8비트 · 회색 1×1 또는 YCbCr(1 · 2 · 3) · 한도 안
/// SOF 에서 읽은 것 — 크기와 성분(번호, 양자화 표)
struct Frame {
    w: u32,
    h: u32,
    comps: Vec<(u8, u8)>,
}

fn sof(s: &[u8]) -> Option<Frame> {
    let (&prec, rest) = s.split_first()?;
    let h = u32::try_from(be16(rest, 0)?).ok()?;
    let w = u32::try_from(be16(rest, 2)?).ok()?;
    let nc = usize::from(*rest.get(4)?);
    if prec != 8 || s.len() != 6 + 3 * nc || w == 0 || h == 0 {
        return None;
    }
    if w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return None;
    }
    let comps: Vec<(u8, u8, u8)> = s[6..]
        .as_chunks::<3>()
        .0
        .iter()
        .map(|c| (c[0], c[1], c[2]))
        .collect();
    let ok = match comps.as_slice() {
        [(_, 0x11, q)] => *q <= 3,
        // 색차를 줄인 그림이 가로나 세로 16 칸 아래면 넘긴다 — 파이썬 판도 받지만 풀이기마다 색차 늘리기(가장자리)가 달라
        // 그림이 눈에 띄게 달라진다(2×3 · 3×1700 에서 평균 9 — 이관 때 잰 값). 받는 꼴을 좁히는 것이라 안전하다
        [(1, y, q0), (2, 0x11, q1), (3, 0x11, q2)] => {
            (*y == 0x11 || (matches!(y, 0x21 | 0x12 | 0x22) && w >= 16 && h >= 16))
                && *q0 <= 3
                && *q1 <= 3
                && *q2 <= 3
        }
        _ => false,
    };
    ok.then(|| Frame {
        w,
        h,
        comps: comps.iter().map(|&(id, _, q)| (id, q)).collect(),
    })
}

/// SOS — 성분 전부(SOF 차례) · 쓰는 표가 정의됨 · 순차(Ss 0 · Se 63 · Ah Al 0)
fn sos(s: &[u8], comps: &[(u8, u8)], quant: &[bool; 4], huff: &[[bool; 4]; 2]) -> Option<()> {
    let (&ns, rest) = s.split_first()?;
    let ns = usize::from(ns);
    if ns != comps.len() || s.len() != 4 + 2 * ns {
        return None;
    }
    for (i, &(id, q)) in comps.iter().enumerate() {
        let (cs, t) = (rest[2 * i], rest[2 * i + 1]);
        let (td, ta) = (usize::from(t >> 4), usize::from(t & 15));
        if cs != id || td > 3 || ta > 3 || !huff[0][td] || !huff[1][ta] || !quant[usize::from(q)] {
            return None;
        }
    }
    (rest[2 * ns..] == [0, 63, 0]).then_some(())
}

/// 엔트로피 자료 — FF 00(채움) · RSTn(DRI 가 있을 때만) 말고 다른 표지는 EOI 하나, 그리고 그것이 파일 끝
fn entropy(b: &[u8], mut pos: usize, restart: bool) -> Option<()> {
    loop {
        let at = pos + b.get(pos..)?.iter().position(|&x| x == 0xFF)?;
        match *b.get(at + 1)? {
            0x00 => pos = at + 2,
            0xD0..=0xD7 if restart => pos = at + 2,
            0xD9 => return (at + 2 == b.len()).then_some(()),
            _ => return None,
        }
    }
}

/// zune-jpeg(엄격 모드)로 RGB — 표지에서 읽은 크기와 같아야
fn decode(raw: &[u8], head: &Head) -> Option<image::RgbImage> {
    let opts = zune_core::options::DecoderOptions::default()
        .set_strict_mode(true)
        .set_max_width(MAX_SIDE as usize)
        .set_max_height(MAX_SIDE as usize)
        .jpeg_set_out_colorspace(zune_core::colorspace::ColorSpace::RGB);
    let mut dec =
        zune_jpeg::JpegDecoder::new_with_options(zune_core::bytestream::ZCursor::new(raw), opts);
    let px = dec.decode().ok()?;
    let (w, h) = dec.dimensions()?;
    if (w, h) != (head.w as usize, head.h as usize) {
        return None;
    }
    image::RgbImage::from_raw(head.w, head.h, px)
}

/// PIL Image.thumbnail((1600, 1600)) 의 preserve_aspect_ratio — 줄일 필요가 없으면 None
fn thumb(w: u32, h: u32) -> Option<(u32, u32)> {
    if THUMB >= w && THUMB >= h {
        return None;
    }
    let (x, y) = (f64::from(THUMB), f64::from(THUMB));
    let aspect = f64::from(w) / f64::from(h);
    // max(min(floor(n), ceil(n), key=key), 1) — 같으면 앞(바닥)
    let round_aspect = |n: f64, key: &dyn Fn(f64) -> f64| {
        let (f, c) = (n.floor(), n.ceil());
        let pick = if key(c) < key(f) { c } else { f };
        pick.max(1.0) as u32
    };
    Some(if x / y >= aspect {
        (round_aspect(y * aspect, &|n| (aspect - n / y).abs()), THUMB)
    } else {
        let key = |n: f64| {
            if n == 0.0 {
                0.0
            } else {
                (aspect - x / n).abs()
            }
        };
        (THUMB, round_aspect(x / aspect, &key))
    })
}

/// 부호기가 쓴 머리(APP0)를 libjpeg 기본 JFIF 로 바꾸고 PIL 처럼 주석(COM)을 그 뒤에 둔다
fn rewrap(enc: &[u8], comment: Option<&[u8]>) -> Option<Vec<u8>> {
    if !enc.starts_with(&[0xFF, 0xD8, 0xFF, 0xE0]) {
        return None;
    }
    let rest = enc.get(4 + be16(enc, 4)?..)?;
    // libjpeg write_file_header: JFIF 1.01, 밀도 단위 0, 1×1, 섬네일 없음
    const APP0: [u8; 18] = [
        0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x00,
        0x01, 0x00, 0x00,
    ];
    let mut out = Vec::with_capacity(enc.len() + 64);
    out.extend_from_slice(&[0xFF, 0xD8]);
    out.extend_from_slice(&APP0);
    if let Some(c) = comment.filter(|c| !c.is_empty()) {
        // COM 에서 읽은 것이라 65533 바이트를 넘지 않는다
        let len = u16::try_from(c.len() + 2).ok()?;
        out.extend_from_slice(&[0xFF, 0xFE]);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(c);
    }
    out.extend_from_slice(rest);
    Some(out)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod lenient_tests {
    use base64::Engine;

    use super::prepare_lenient;

    /// 파이썬 판 없이 — 넘기던 꼴(PNG · 느슨한 base64)을 받고, 그림이 아니면 None(400)
    #[test]
    fn png_and_loose_base64_are_taken() {
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 4, 3);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[200u8; 4 * 3 * 4]).unwrap();
        }
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
        let jpeg = prepare_lenient(&format!("data:image/png;base64,{b64}")).unwrap();
        assert!(jpeg.starts_with(&[0xFF, 0xD8, 0xFF, 0xE0]));
        // 줄바꿈 · 공백이 섞이고 = 가 빠진 base64
        let loose: String = b64
            .trim_end_matches('=')
            .chars()
            .enumerate()
            .flat_map(|(i, c)| if i % 10 == 9 { vec![c, '\n'] } else { vec![c] })
            .collect();
        assert!(prepare_lenient(&loose).is_some());
        assert!(prepare_lenient("data:text/plain;base64,aGVsbG8=").is_none());
        assert!(prepare_lenient("").is_none());
    }
}
