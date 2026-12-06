//! 바이트 → 글, 파이썬 `bytes.decode(…, errors="replace")` 그대로.
//!
//! - `euc-kr`: 파이썬 코덱은 **KS X 1001 만**(A1~FE × A1~FE) 읽는다. encoding_rs 의 EUC-KR 은 WHATWG(=CP949/UHC)라
//!   81~A0 앞 바이트 · 41~A0 뒷 바이트(확장 완성형)도 읽어 버린다. 그래서 두 바이트가 KS X 1001 자리일 때만
//!   encoding_rs 로 읽고(같은 표 — 시험 `ksx1001_table` 이 파이썬 코덱과 8,836 칸을 견준다), 나머지는 파이썬 CJK 코덱처럼
//!   잘못된 바이트 하나를 U+FFFD 하나로 바꾸고 한 바이트만 넘긴다. 끝에 앞 바이트만 남으면 남은 것 전부가 U+FFFD 하나.
//! - `utf-8`: `String::from_utf8_lossy` — 파이썬과 같은 '최대 부분' 바꾸기(시험에서 견줬다).

use encoding_rs::EUC_KR;

/// KS X 1001:1998 부록 3 '채움 조합'(A4D4 로 시작하는 8바이트) — 파이썬 코덱만 아는 꼴. 만나면 None(오류 한 바이트).
const JAMO_FIRST: u8 = 0xa4;
const JAMO_FILLER: u8 = 0xd4;

fn ksx1001(a: u8, b: u8) -> Option<char> {
    if !(0xa1..=0xfe).contains(&a) || !(0xa1..=0xfe).contains(&b) {
        return None;
    }
    let pair = [a, b];
    let (s, bad) = EUC_KR.decode_without_bom_handling(&pair);
    let mut it = s.chars();
    match (bad, it.next(), it.next()) {
        (false, Some(c), None) => Some(c),
        _ => None,
    }
}

pub fn euc_kr(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c < 0x80 {
            out.push(c as char);
            i += 1;
            continue;
        }
        if i + 1 >= b.len() {
            out.push('\u{fffd}'); // 모자란 다바이트 — 남은 것 전부가 한 글자
            break;
        }
        if c == JAMO_FIRST && b[i + 1] == JAMO_FILLER {
            if b.len() - i < 8 {
                out.push('\u{fffd}');
                break;
            }
            out.push('\u{fffd}'); // ⚠️ 채움 조합은 옮기지 않았다(파이썬은 맞는 꼴이면 한 글자로 합친다)
            i += 1;
            continue;
        }
        match ksx1001(c, b[i + 1]) {
            Some(ch) => {
                out.push(ch);
                i += 2;
            }
            None => {
                out.push('\u{fffd}');
                i += 1;
            }
        }
    }
    out
}

pub fn utf8(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn euc_kr_like_python() {
        // 파이썬 3.13 b.decode("euc-kr", errors="replace") 로 잰 글
        let cases: [(&[u8], &str); 7] = [
            (b"\xb0\xa1\xb3\xaa abc", "가나 abc"),
            (b"\x81\x41", "\u{fffd}A"), // CP949 확장(갂) — 파이썬은 못 읽는다
            (b"\xb0\x41", "\u{fffd}A"), // 뒷 바이트가 ASCII
            (b"\xb0", "\u{fffd}"),      // 끝에 앞 바이트만
            (b"x\xc9\xa1y", "x\u{fffd}\u{fffd}y"), // 사용자 정의 영역(C9)
            (b"\xa4\xd4\xa4", "\u{fffd}"), // 모자란 채움 조합 — 남은 것 전부
            (b"\xff\xb0\xa1", "\u{fffd}가"),
        ];
        for (b, want) in cases {
            assert_eq!(euc_kr(b), want, "{b:x?}");
        }
    }

    /// 파이썬 코덱 표와 칸마다 견준다 — `GN_COLLECT_KSX1001` 에 파이썬이 만든 표(줄마다 `a b 코드포인트|-1`)를 주면.
    #[test]
    fn ksx1001_table() {
        let Ok(path) = std::env::var("GN_COLLECT_KSX1001") else {
            return;
        };
        let text = std::fs::read_to_string(path).expect("표 파일");
        let mut n = 0;
        for line in text.lines() {
            let f: Vec<i64> = line.split(' ').map(|x| x.parse().expect("숫자")).collect();
            if (f[0], f[1]) == (0xa4, 0xd4) {
                // 채움 조합 앞머리 — euc_kr() 이 따로 다룬다(두 바이트만이면 파이썬도 오류)
                assert_eq!(euc_kr(&[0xa4, 0xd4]), "\u{fffd}");
                n += 1;
                continue;
            }
            let got = ksx1001(f[0] as u8, f[1] as u8).map_or(-1, |c| c as i64);
            assert_eq!(got, f[2], "{:x} {:x}", f[0], f[1]);
            n += 1;
        }
        assert_eq!(n, 94 * 94);
    }

    #[test]
    fn utf8_like_python() {
        // 파이썬 b.decode("utf-8", errors="replace")
        let cases: [(&[u8], &str); 4] = [
            (b"\xed\xa0\x80a", "\u{fffd}\u{fffd}\u{fffd}a"),
            (b"\xe2\x82", "\u{fffd}"),
            (b"\xf0\x9f\x98", "\u{fffd}"),
            (b"\xc3\x28", "\u{fffd}("),
        ];
        for (b, want) in cases {
            assert_eq!(utf8(b), want, "{b:x?}");
        }
    }
}
