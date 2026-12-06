//! 파이썬 `zipfile.ZipFile(buf, "w", ZIP_STORED)` 에 `writestr(이름, 바이트)` 를 차례로 한 것과 같은 바이트.
//!
//! 파이썬 3.13 zipfile 그대로: 지역 머리(버전 20 · 시각 = 지금 지역 시각 · 이름이 ASCII 가 아니면 플래그 0x800),
//! 가운데 목록(만든 시스템 3 = 유닉스, 바깥 속성 0o600<<16), 끝 기록. 데이터 서술자 · zip64 · 설명 없음.
//! 같은 초(짝수 초 단위)에 만들면 파이썬 판과 바이트가 같았다(이관 때 차분 시험 — monitoring-rs 기록).

use chrono::{Datelike, NaiveDateTime, Timelike};

/// 파이썬 ZIP64_LIMIT — 이보다 큰 파일은 파이썬 판도 zip64 머리를 쓴다(여기서는 만들지 않는다).
const ZIP64_LIMIT: usize = (1 << 31) - 1;

fn dos(t: NaiveDateTime) -> (u16, u16) {
    // 파이썬은 1980 앞 · 2107 뒤를 ValueError 로 막는다 — 지금 시각이라 그 범위다
    let date = ((t.year() - 1980) as u16) << 9 | (t.month() as u16) << 5 | t.day() as u16;
    let time = (t.hour() as u16) << 11 | (t.minute() as u16) << 5 | (t.second() / 2) as u16;
    (time, date)
}

/// `files` 를 차례로 담은 zip — 하나라도 zip64 크기면 None.
pub fn stored(files: &[(String, Vec<u8>)], now: NaiveDateTime) -> Option<Vec<u8>> {
    let (time, date) = dos(now);
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        // 파이썬 1.05 배 여유: file_size * 1.05 > ZIP64_LIMIT 면 zip64
        if data.len() as f64 * 1.05 > ZIP64_LIMIT as f64 || out.len() > ZIP64_LIMIT {
            return None;
        }
        let flags: u16 = if name.is_ascii() { 0 } else { 0x800 };
        let fname = name.as_bytes();
        let mut crc = flate2::Crc::new();
        crc.update(data);
        let crc = crc.sum();
        let size = u32::try_from(data.len()).ok()?;
        let offset = u32::try_from(out.len()).ok()?;
        let flen = u16::try_from(fname.len()).ok()?;
        // 지역 머리 "<4s2B4HL2L2H"
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&[20, 0]);
        for v in [flags, 0, time, date] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [crc, size, size] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&flen.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(fname);
        out.extend_from_slice(data);
        // 가운데 목록 "<4s4B4HL2L5H2L"
        central.extend_from_slice(b"PK\x01\x02");
        central.extend_from_slice(&[20, 3, 20, 0]);
        for v in [flags, 0, time, date] {
            central.extend_from_slice(&v.to_le_bytes());
        }
        for v in [crc, size, size] {
            central.extend_from_slice(&v.to_le_bytes());
        }
        for v in [flen, 0, 0, 0, 0] {
            central.extend_from_slice(&v.to_le_bytes());
        }
        central.extend_from_slice(&(0o600u32 << 16).to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(fname);
    }
    let start = u32::try_from(out.len()).ok()?;
    let size = u32::try_from(central.len()).ok()?;
    let count = u16::try_from(files.len()).ok()?;
    out.extend_from_slice(&central);
    // 끝 기록 "<4s4H2LH"
    out.extend_from_slice(b"PK\x05\x06");
    for v in [0, 0, count, count] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_bytes_as_python_zipfile() {
        // python3.13: t=(2026,7,1,14,37,9); z=ZipFile(b,'w'); for n,d in files: zi=ZipInfo(n,t); zi.external_attr=0o600<<16; z.writestr(zi,d)
        let t = NaiveDateTime::parse_from_str("2026-07-01 14:37:09", "%Y-%m-%d %H:%M:%S").unwrap();
        let got = stored(
            &[
                ("a.png".into(), b"PNG!".to_vec()),
                ("특보.gif".into(), vec![0, 1, 2]),
            ],
            t,
        )
        .unwrap();
        let want = "504b0304140000000000a474e15ce8b91c63040000000400000005000000612e706e67504e4721\
504b0304140000080000a474e15c7f89540803000000030000000a000000ed8ab9ebb3b42e676966000102\
504b01021403140000000000a474e15ce8b91c630400000004000000050000000000000000000000800100000000612e706e67\
504b01021403140000080000a474e15c7f89540803000000030000000a0000000000000000000000800127000000ed8ab9ebb3b42e676966\
504b050600000000020002006b000000520000000000";
        let hex: String = got.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, want);
    }
}
