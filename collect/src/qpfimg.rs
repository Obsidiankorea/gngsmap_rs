//! 예측 분포 그림(PNG) 다루기 — 파이썬 판 app/collectors/qpf.py 의 PIL 부분(`_crop` · `_legend`).
//!
//! 짝 맞춤 규칙(사용자 결정, docs/COLLECTORS.md): 저장한 PNG 는 **바이트가 아니라 풀어 낸 그림**이 같아야 한다 —
//! PIL 로 열었을 때 모드 · 크기 · 픽셀(팔레트 번호), 그리고 그려지는 색(팔레트 · 투명)이 같다.
//! 그래서 PIL 이 연 모드(`1` · `L` · `P` · `LA` · `RGB` · `RGBA`)를 그대로 두고 잘라 같은 모드로 다시 쓴다.
//!
//! PIL 이 어떻게 읽을지 장담 못 하는 응답은 **모두 `Unsupported`** 로 멈춘다(추측하지 않는다):
//! PNG 가 아닌 것(GIF · JPEG · 글), 깨진/잘린 PNG, 16비트 회색(`I;16`), APNG, 아래 목록 밖의 덩이(iCCP · zTXt · iTXt …),
//! IDAT 뒤의 PLTE · tRNS, info 이름과 겹치는 tEXt 열쇠, 팔레트 밖 번호, 아주 큰 그림.

use std::io::Cursor;

use png::{BitDepth, ColorType, Transformations};

use crate::pyjson::{self, Val};

/// size=1800 응답(1835×1820) 기준 경남 광역 박스 (x0, y0, x1, y1)
pub const CROP: [u32; 4] = [660, 560, 660 + 950, 560 + 800];
/// 이보다 어두우면 해안선으로 센다
const COAST_RGB_MAX: u8 = 120;
const COAST_MIN: usize = 1000;
/// 색 띠가 지나는 세로줄
const LEGEND_X: u32 = 1803;
/// 원본 범례에 찍힌 경계값(그림 속 글자라 옮겨 적었다) — 정수는 정수, 실수는 실수(json.dumps 글이 다르다)
const LEGEND_BOUNDS: [&str; 24] = [
    "0.1", "0.1", "0.5", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "15", "20", "25", "30",
    "40", "50", "60", "70", "80", "90", "110",
];
/// PIL `Image.MAX_IMAGE_PIXELS` — 넘으면 PIL 은 경고(두 배면 오류)한다. 여기서는 넘으면 멈춘다.
const MAX_PIXELS: u64 = 89_478_485;
/// `getcolors(maxcolors=1 << 16)`
const MAX_COLORS: usize = 1 << 16;

const MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// PIL 모드 — 픽셀은 모드마다 한 칸 1 · 1 · 1 · 2 · 3 · 4 바이트
#[derive(Debug, Clone, PartialEq)]
pub enum Mode {
    /// `1` — 0 또는 255 로 담는다. `trns` 는 PIL 이 쓸 tRNS 두 바이트
    One {
        trns: Option<[u8; 2]>,
    },
    L {
        trns: Option<[u8; 2]>,
    },
    /// `P` — 픽셀은 팔레트 번호. `trns` 는 PNG tRNS 원문(PIL info 로 다시 만든다)
    P {
        plte: Vec<u8>,
        trns: Option<Vec<u8>>,
    },
    La,
    Rgb {
        trns: Option<[u8; 6]>,
    },
    Rgba,
}

impl Mode {
    fn channels(&self) -> usize {
        match self {
            Mode::One { .. } | Mode::L { .. } | Mode::P { .. } => 1,
            Mode::La => 2,
            Mode::Rgb { .. } => 3,
            Mode::Rgba => 4,
        }
    }

    /// PIL 이름
    #[cfg(test)]
    pub fn name(&self) -> &'static str {
        match self {
            Mode::One { .. } => "1",
            Mode::L { .. } => "L",
            Mode::P { .. } => "P",
            Mode::La => "LA",
            Mode::Rgb { .. } => "RGB",
            Mode::Rgba => "RGBA",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Img {
    pub w: u32,
    pub h: u32,
    pub mode: Mode,
    px: Vec<u8>,
}

/// 범례 — 설정 `qpf_legend` 에 쓰는 것
#[derive(Debug, Clone, PartialEq)]
pub struct Legend {
    pub colors: Vec<[u8; 3]>,
}

impl Legend {
    /// `{"colors": [...], "bounds": LEGEND_BOUNDS, "unit": "mm/h"}`
    pub fn to_val(&self) -> Val {
        let colors = self
            .colors
            .iter()
            .map(|c| pyjson::s(&format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])))
            .collect();
        let bounds = LEGEND_BOUNDS
            .iter()
            .map(|b| {
                if b.contains('.') {
                    Val::Float(b.parse().expect("경계값"))
                } else {
                    Val::Int((*b).to_string())
                }
            })
            .collect();
        pyjson::obj([
            ("colors", Val::List(colors)),
            ("bounds", Val::List(bounds)),
            ("unit", pyjson::s("mm/h")),
        ])
    }
}

/// 덩이 훑기에서 뽑은 원문
struct Chunks {
    plte: Option<Vec<u8>>,
    trns: Option<Vec<u8>>,
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// PNG 덩이를 먼저 훑는다 — PIL 이 읽는 꼴과 다를 여지가 있는 것은 여기서 멈춘다.
/// PLTE · tRNS 는 png 크레이트가 고쳐 담는다(8비트 tRNS 의 위 바이트를 버린다) — 원문은 여기서 챙긴다.
fn scan(raw: &[u8]) -> Result<Chunks, &'static str> {
    if raw.len() < 8 || &raw[..8] != MAGIC {
        return Err("PNG 가 아닌 응답(PIL 은 다른 꼴로 열거나 못 연다)");
    }
    let mut pos = 8;
    let (mut plte, mut trns) = (None, None);
    let (mut seen_ihdr, mut idat_run, mut after_idat) = (false, false, false);
    loop {
        if pos == raw.len() && after_idat {
            return Ok(Chunks { plte, trns }); // IEND 없이 끝남 — PIL 은 넘어간다(png 크레이트가 못 읽으면 멈춘다)
        }
        if raw.len() - pos < 12 {
            return Err("잘린 PNG 덩이");
        }
        let len = be32(&raw[pos..]) as usize;
        let kind: [u8; 4] = raw[pos + 4..pos + 8].try_into().expect("4바이트");
        let end = pos.checked_add(12 + len).ok_or("잘린 PNG 덩이")?;
        if end > raw.len() {
            return Err("잘린 PNG 덩이");
        }
        let data = &raw[pos + 8..pos + 8 + len];
        // PIL 은 첫 IDAT 앞 덩이의 CRC 를 본다
        if !after_idat {
            let mut crc = flate2::Crc::new();
            crc.update(&kind);
            crc.update(data);
            if crc.sum() != be32(&raw[pos + 8 + len..]) {
                return Err("PNG 덩이 CRC 가 틀림");
            }
        }
        if !seen_ihdr && &kind != b"IHDR" {
            return Err("IHDR 로 시작하지 않는 PNG");
        }
        match &kind {
            b"IHDR" if !seen_ihdr && len == 13 => seen_ihdr = true,
            b"IDAT" => {
                if after_idat && !idat_run {
                    return Err("IDAT 가 떨어져 있다");
                }
                after_idat = true;
                idat_run = true;
            }
            b"IEND" => {
                if !after_idat {
                    return Err("IDAT 없는 PNG");
                }
                return Ok(Chunks { plte, trns });
            }
            b"PLTE" if !after_idat && plte.is_none() => plte = Some(data.to_vec()),
            b"tRNS" if !after_idat && trns.is_none() => trns = Some(data.to_vec()),
            b"gAMA" if len >= 4 => {}
            b"sRGB" if len >= 1 => {}
            b"pHYs" if len >= 9 => {}
            b"cHRM" if len >= 32 => {}
            b"tEXt" => {
                // PIL 은 tEXt 열쇠를 im.info 에 넣는다 — transparency · icc_profile 등과 겹치면 저장이 달라진다
                let key = data.split(|&b| b == 0).next().unwrap_or(&[]);
                const RESERVED: [&[u8]; 12] = [
                    b"transparency",
                    b"icc_profile",
                    b"exif",
                    b"bbox",
                    b"default_image",
                    b"interlace",
                    b"dpi",
                    b"aspect",
                    b"gamma",
                    b"srgb",
                    b"chromaticity",
                    b"background",
                ];
                if RESERVED.contains(&key) {
                    return Err("PIL info 이름과 겹치는 tEXt 열쇠");
                }
            }
            _ => {
                return Err(
                    "옮기지 않은 PNG 덩이(iCCP · zTXt · iTXt · APNG 등) 또는 자리가 틀린 덩이",
                );
            }
        }
        if &kind != b"IDAT" {
            idat_run = false;
        }
        pos = end;
    }
}

/// PIL `Image.open` + 픽셀 읽기. 못 하는 꼴은 Err(이유).
pub fn decode(raw: &[u8]) -> Result<Img, &'static str> {
    let ch = scan(raw)?;
    let mut dec = png::Decoder::new(Cursor::new(raw));
    dec.set_transformations(Transformations::IDENTITY);
    let mut reader = dec
        .read_info()
        .map_err(|_| "png 크레이트가 머리를 못 읽음")?;
    let info = reader.info();
    let (w, h, color, depth) = (info.width, info.height, info.color_type, info.bit_depth);
    if info.animation_control.is_some() {
        return Err("APNG");
    }
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err("PIL 이 큰 그림 경고를 낼 크기");
    }
    let size = reader.output_buffer_size().ok_or("그림 크기가 너무 크다")?;
    let mut buf = vec![0u8; size];
    let out = reader
        .next_frame(&mut buf)
        .map_err(|_| "png 크레이트가 그림을 못 풀었다(잘림 · 깨짐)")?;
    let line = out.line_size;
    let bits = depth as u8;
    let (wu, hu) = (w as usize, h as usize);

    // 한 줄에서 i 번째 칸(샘플)의 값 — 1 · 2 · 4 · 8 비트는 그대로, 16 비트는 위 바이트(PIL `;16B`)
    let sample = |row: &[u8], i: usize| -> u8 {
        match bits {
            16 => row[i * 2],
            8 => row[i],
            b => {
                let per = 8 / b as usize;
                let byte = row[i / per];
                let shift = 8 - b as usize * (i % per + 1);
                (byte >> shift) & ((1u8 << b) - 1)
            }
        }
    };
    let rows = || (0..hu).map(|y| &buf[y * line..(y + 1) * line]);

    let trns2 = |t: &Option<Vec<u8>>| -> Result<Option<[u8; 2]>, &'static str> {
        match t {
            None => Ok(None),
            Some(v) if v.len() >= 2 => Ok(Some([v[0], v[1]])),
            Some(_) => Err("짧은 tRNS(PIL 은 오류)"),
        }
    };

    if matches!(color, ColorType::GrayscaleAlpha | ColorType::Rgba) && ch.trns.is_some() {
        return Err("알파 그림의 tRNS");
    }
    let (mode, px) = match (color, depth) {
        (ColorType::Grayscale, BitDepth::Sixteen) => return Err("16비트 회색(PIL I;16)"),
        (ColorType::Grayscale, BitDepth::One) => {
            // PIL `1` — tRNS 는 0 이 아니면 255 로 읽는다
            let trns = trns2(&ch.trns)?.map(|t| {
                if u16::from_be_bytes(t) != 0 {
                    [0, 255]
                } else {
                    [0, 0]
                }
            });
            let px = rows()
                .flat_map(|r| (0..wu).map(move |x| if sample(r, x) != 0 { 255 } else { 0 }))
                .collect();
            (Mode::One { trns }, px)
        }
        (ColorType::Grayscale, _) => {
            // PIL `L;2` · `L;4` 는 0~255 로 늘린다(×0x55 · ×0x11). tRNS 는 늘리지 않은 값 그대로 둔다(PIL 도)
            let k = match bits {
                2 => 0x55,
                4 => 0x11,
                _ => 1,
            };
            let px = rows()
                .flat_map(|r| (0..wu).map(move |x| sample(r, x) * k))
                .collect();
            (
                Mode::L {
                    trns: trns2(&ch.trns)?,
                },
                px,
            )
        }
        (ColorType::Rgb, _) => {
            let trns = match &ch.trns {
                None => None,
                Some(v) if v.len() >= 6 => Some([v[0], v[1], v[2], v[3], v[4], v[5]]),
                Some(_) => return Err("짧은 tRNS(PIL 은 오류)"),
            };
            let px = rows()
                .flat_map(|r| (0..wu * 3).map(move |i| sample(r, i)))
                .collect();
            (Mode::Rgb { trns }, px)
        }
        (ColorType::Indexed, _) => {
            let plte = ch.plte.ok_or("PLTE 없는 팔레트 그림")?;
            if plte.is_empty() || plte.len() % 3 != 0 || plte.len() > 256 * 3 {
                return Err("PLTE 길이가 이상하다");
            }
            if ch.trns.as_ref().is_some_and(Vec::is_empty) {
                return Err("빈 tRNS");
            }
            let n = plte.len() / 3;
            let px: Vec<u8> = rows()
                .flat_map(|r| (0..wu).map(move |x| sample(r, x)))
                .collect();
            if px.iter().any(|&i| usize::from(i) >= n) {
                return Err("팔레트 밖 번호(PIL 은 엉뚱한 색으로 칠한다)");
            }
            (
                Mode::P {
                    plte,
                    trns: ch.trns,
                },
                px,
            )
        }
        (ColorType::GrayscaleAlpha, BitDepth::Sixteen) => {
            // PIL 은 이것을 RGBA 로 연다(`LA;16B` → RGBA)
            let px = rows()
                .flat_map(|r| {
                    (0..wu).flat_map(move |x| {
                        let (l, a) = (sample(r, x * 2), sample(r, x * 2 + 1));
                        [l, l, l, a]
                    })
                })
                .collect();
            (Mode::Rgba, px)
        }
        (ColorType::GrayscaleAlpha, _) => {
            let px = rows()
                .flat_map(|r| (0..wu * 2).map(move |i| sample(r, i)))
                .collect();
            (Mode::La, px)
        }
        (ColorType::Rgba, _) => {
            let px = rows()
                .flat_map(|r| (0..wu * 4).map(move |i| sample(r, i)))
                .collect();
            (Mode::Rgba, px)
        }
    };
    Ok(Img { w, h, mode, px })
}

impl Img {
    /// PIL `convert("RGB")` 한 칸 — 알파 · 투명은 버린다
    fn rgb(&self, x: u32, y: u32) -> [u8; 3] {
        let n = self.mode.channels();
        let i = (y as usize * self.w as usize + x as usize) * n;
        let p = &self.px[i..i + n];
        match &self.mode {
            Mode::One { .. } | Mode::L { .. } | Mode::La => [p[0], p[0], p[0]],
            Mode::P { plte, .. } => {
                let j = usize::from(p[0]) * 3;
                [plte[j], plte[j + 1], plte[j + 2]]
            }
            Mode::Rgb { .. } | Mode::Rgba => [p[0], p[1], p[2]],
        }
    }

    /// qpf._legend — 세로 색 띠에서 단계별 색을 뽑는다. 약한 쪽이 아래이므로 뒤집어 담는다.
    pub fn legend(&self) -> Option<Legend> {
        if self.w <= LEGEND_X {
            return None;
        }
        let mut runs: Vec<([u8; 3], usize)> = Vec::new();
        for y in 0..self.h {
            let c = self.rgb(LEGEND_X, y);
            match runs.last_mut() {
                Some((pc, n)) if *pc == c => *n += 1,
                _ => runs.push((c, 1)),
            }
        }
        let bands: Vec<[u8; 3]> = runs
            .iter()
            .filter(|(_, n)| *n >= 20)
            .map(|(c, _)| *c)
            .collect();
        if bands.len() < LEGEND_BOUNDS.len() {
            return None;
        }
        let white = |c: &[u8; 3]| c.iter().all(|&v| v > 245);
        let mut cols: Vec<[u8; 3]> = bands.into_iter().rev().skip_while(white).collect();
        cols.truncate(LEGEND_BOUNDS.len());
        (cols.len() == LEGEND_BOUNDS.len()).then_some(Legend { colors: cols })
    }

    /// `im.crop(box)` — box 는 그림 크기로 줄인다(`min(v, s)`). 빈 그림이면 None(PIL 은 저장할 때 ValueError).
    pub fn crop(&self) -> Option<Img> {
        let lim = [self.w, self.h, self.w, self.h];
        let b: Vec<u32> = CROP.iter().zip(lim).map(|(&v, s)| v.min(s)).collect();
        let (x0, y0, x1, y1) = (b[0], b[1], b[2], b[3]);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let n = self.mode.channels();
        let (cw, chh) = (x1 - x0, y1 - y0);
        let mut px = Vec::with_capacity(cw as usize * chh as usize * n);
        for y in y0..y1 {
            let a = (y as usize * self.w as usize + x0 as usize) * n;
            px.extend_from_slice(&self.px[a..a + cw as usize * n]);
        }
        Some(Img {
            w: cw,
            h: chh,
            mode: self.mode.clone(),
            px,
        })
    }

    /// '아직 안 올라온' 그림인가 — `convert("RGB").getcolors(65536)` 이 None(색이 너무 많다)이면 아니다,
    /// 아니면 해안선(가장 밝은 채널 < 120) 픽셀이 1000 보다 적으면 그렇다.
    pub fn not_yet(&self) -> bool {
        let mut seen = vec![0u64; (1 << 24) / 64];
        let (mut colors, mut coast) = (0usize, 0usize);
        for y in 0..self.h {
            for x in 0..self.w {
                let c = self.rgb(x, y);
                let k = (usize::from(c[0]) << 16) | (usize::from(c[1]) << 8) | usize::from(c[2]);
                let (word, bit) = (k / 64, 1u64 << (k % 64));
                if seen[word] & bit == 0 {
                    seen[word] |= bit;
                    colors += 1;
                    if colors > MAX_COLORS {
                        return false;
                    }
                }
                if c.iter().max().copied().unwrap_or(0) < COAST_RGB_MAX {
                    coast += 1;
                }
            }
        }
        coast < COAST_MIN
    }

    /// `save(format="PNG")` 에 해당 — 같은 PIL 모드로 쓴다(바이트는 PIL 과 다르다, 풀어 낸 그림이 같다).
    /// tRNS 는 PIL 이 info 로 다시 쓰는 글과 같게 만든다.
    pub fn encode(&self) -> Result<Vec<u8>, png::EncodingError> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, self.w, self.h);
            let data: Vec<u8> = match &self.mode {
                Mode::One { trns } => {
                    enc.set_color(ColorType::Grayscale);
                    enc.set_depth(BitDepth::One);
                    if let Some(t) = trns {
                        enc.set_trns(t.to_vec());
                    }
                    let line = (self.w as usize).div_ceil(8);
                    let mut packed = vec![0u8; line * self.h as usize];
                    for y in 0..self.h as usize {
                        for x in 0..self.w as usize {
                            if self.px[y * self.w as usize + x] != 0 {
                                packed[y * line + x / 8] |= 0x80 >> (x % 8);
                            }
                        }
                    }
                    packed
                }
                Mode::L { trns } => {
                    enc.set_color(ColorType::Grayscale);
                    if let Some(t) = trns {
                        enc.set_trns(t.to_vec());
                    }
                    self.px.clone()
                }
                Mode::P { plte, trns } => {
                    enc.set_color(ColorType::Indexed);
                    enc.set_palette(plte.clone());
                    if let Some(t) = trns {
                        enc.set_trns(pil_p_trns(t, plte.len() / 3));
                    }
                    self.px.clone()
                }
                Mode::La => {
                    enc.set_color(ColorType::GrayscaleAlpha);
                    self.px.clone()
                }
                Mode::Rgb { trns } => {
                    enc.set_color(ColorType::Rgb);
                    if let Some(t) = trns {
                        enc.set_trns(t.to_vec());
                    }
                    self.px.clone()
                }
                Mode::Rgba => {
                    enc.set_color(ColorType::Rgba);
                    self.px.clone()
                }
            };
            if !matches!(self.mode, Mode::One { .. }) {
                enc.set_depth(BitDepth::Eight);
            }
            enc.set_compression(png::Compression::High);
            let mut wr = enc.write_header()?;
            wr.write_image_data(&data)?;
            wr.finish()?;
        }
        Ok(out)
    }
}

/// PIL 이 P 그림의 tRNS 를 읽고(`_simple_palette` 면 번호 하나, 아니면 바이트) 다시 쓰는 글
fn pil_p_trns(t: &[u8], colors: usize) -> Vec<u8> {
    let zeros = t.iter().filter(|&&b| b == 0).count();
    let simple = zeros == 1 && t.iter().all(|&b| b == 0 || b == 0xff);
    let mut v = if simple {
        let i = t.iter().position(|&b| b == 0).expect("0 하나");
        let mut a = vec![0xff; i];
        a.push(0);
        a
    } else {
        t.to_vec()
    };
    v.truncate(colors);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_of(w: u32, h: u32, color: ColorType, depth: BitDepth, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(depth);
        if color == ColorType::Indexed {
            enc.set_palette(vec![0, 0, 0, 250, 250, 250, 10, 20, 30, 255, 255, 255]);
        }
        let mut wr = enc.write_header().expect("머리");
        wr.write_image_data(data).expect("자료");
        wr.finish().expect("끝");
        out
    }

    #[test]
    fn unpacks_like_pil() {
        // 2비트 회색은 ×0x55 로 늘린다(PIL L;2)
        let im = decode(&png_of(
            4,
            1,
            ColorType::Grayscale,
            BitDepth::Two,
            &[0b00_01_10_11],
        ))
        .expect("열림");
        assert_eq!(im.px, vec![0, 0x55, 0xaa, 0xff]);
        assert_eq!(im.mode.name(), "L");
        // 1비트는 PIL `1` — 0/255
        let im = decode(&png_of(
            3,
            1,
            ColorType::Grayscale,
            BitDepth::One,
            &[0b101_00000],
        ))
        .expect("열림");
        assert_eq!((im.mode.name(), im.px.clone()), ("1", vec![255, 0, 255]));
        // 4비트 팔레트
        let im = decode(&png_of(2, 1, ColorType::Indexed, BitDepth::Four, &[0x32])).expect("열림");
        assert_eq!(im.rgb(0, 0), [255, 255, 255]);
        assert_eq!(im.rgb(1, 0), [10, 20, 30]);
        // 16비트 RGB 는 위 바이트
        let im = decode(&png_of(
            1,
            1,
            ColorType::Rgb,
            BitDepth::Sixteen,
            &[0x12, 0xff, 0x34, 0x00, 0x56, 0x80],
        ))
        .expect("열림");
        assert_eq!((im.mode.name(), im.rgb(0, 0)), ("RGB", [0x12, 0x34, 0x56]));
        // 16비트 LA 는 PIL 이 RGBA 로 연다
        let im = decode(&png_of(
            1,
            1,
            ColorType::GrayscaleAlpha,
            BitDepth::Sixteen,
            &[0x40, 1, 0x80, 2],
        ))
        .expect("열림");
        assert_eq!(
            (im.mode.name(), im.px.clone()),
            ("RGBA", vec![0x40, 0x40, 0x40, 0x80])
        );
    }

    #[test]
    fn refuses_what_pil_may_read_differently() {
        let ok = png_of(2, 1, ColorType::Indexed, BitDepth::Eight, &[0, 1]);
        assert!(decode(&ok).is_ok());
        assert!(decode(b"GIF89a....").is_err(), "PNG 아님");
        assert!(decode(&ok[..ok.len() - 20]).is_err(), "잘림");
        let mut bad = ok.clone();
        bad[20] ^= 1; // IHDR CRC
        assert!(decode(&bad).is_err(), "CRC");
        assert!(
            decode(&png_of(2, 1, ColorType::Indexed, BitDepth::Eight, &[0, 4])).is_err(),
            "팔레트 밖"
        );
        assert!(
            decode(&png_of(
                1,
                1,
                ColorType::Grayscale,
                BitDepth::Sixteen,
                &[0, 0]
            ))
            .is_err(),
            "I;16"
        );
    }

    #[test]
    fn p_trns_like_pil_save() {
        // 0 이 하나뿐이고 나머지가 ff 면 PIL 은 번호 하나로 읽고 ff…00 으로 쓴다
        assert_eq!(pil_p_trns(&[0xff, 0, 0xff, 0xff], 4), vec![0xff, 0]);
        assert_eq!(pil_p_trns(&[0xff, 0xff, 0xff, 0], 2), vec![0xff, 0xff]);
        // 아니면 바이트 그대로, 팔레트 길이까지
        assert_eq!(pil_p_trns(&[0x80, 0, 0, 0xff], 3), vec![0x80, 0, 0]);
        assert_eq!(pil_p_trns(&[0xff, 0xff], 4), vec![0xff, 0xff]);
    }

    #[test]
    fn round_trip_keeps_pixels() {
        let data: Vec<u8> = (0..6u8).map(|i| i % 4).collect();
        let im = decode(&png_of(3, 2, ColorType::Indexed, BitDepth::Eight, &data)).expect("열림");
        let back = decode(&im.encode().expect("쓰기")).expect("다시");
        assert_eq!(
            (back.w, back.h, &back.px, &back.mode),
            (3, 2, &im.px, &im.mode)
        );
        let im = decode(&png_of(
            9,
            1,
            ColorType::Grayscale,
            BitDepth::One,
            &[0xa5, 0x80],
        ))
        .expect("열림");
        let back = decode(&im.encode().expect("쓰기")).expect("다시");
        assert_eq!((&back.px, back.mode.name()), (&im.px, "1"));
    }

    #[test]
    fn legend_and_coast() {
        // 1835×1820 에 띠 25칸(맨 아래 흰 칸) × 30줄 + 바탕
        let (w, h) = (1835u32, 1820u32);
        let mut px = vec![250u8; (w * h * 3) as usize];
        for band in 0..25u32 {
            let c = if band == 24 {
                [255, 255, 255]
            } else {
                [band as u8 * 10, 100, 200 - band as u8]
            };
            for y in 100 + band * 30..100 + band * 30 + 30 {
                let i = ((y * w + LEGEND_X) * 3) as usize;
                px[i..i + 3].copy_from_slice(&c);
            }
        }
        let im = Img {
            w,
            h,
            mode: Mode::Rgb { trns: None },
            px,
        };
        let lg = im.legend().expect("범례");
        assert_eq!(lg.colors.len(), 24);
        assert_eq!(
            lg.colors[0],
            [230, 100, 177],
            "아래(약함)부터, 흰 칸은 뺀다"
        );
        assert_eq!(lg.colors[23], [0, 100, 200]);
        let cut = im.crop().expect("자르기");
        assert_eq!((cut.w, cut.h), (950, 800));
        assert!(cut.not_yet(), "해안선이 없다");
        assert!(
            lg.to_val().dumps().ends_with(
                "\"bounds\": [0.1, 0.1, 0.5, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 15, 20, 25, 30, 40, 50, 60, 70, 80, 90, 110], \"unit\": \"mm/h\"}"
            )
        );
        let small = Img {
            w: 600,
            h: 10,
            mode: Mode::La,
            px: vec![0; 600 * 10 * 2],
        };
        assert!(small.crop().is_none(), "빈 자르기");
    }
}
