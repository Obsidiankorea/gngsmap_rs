//! 파이썬 `str.encode("euc-kr")` 가운데 **틀림없이 같은 바이트**인 것만.
//!
//! 파이썬 코덱은 KS X 1001(A1~FE × A1~FE) 두 바이트 칸과, 그 표에 없는 한글 음절을 KS X 1001:1998 부록 3
//! '채움 조합'(A4D4 + 자모 셋, 8바이트)으로 쓴다(8,822자). encoding_rs 의 EUC-KR 은 WHATWG(=CP949/UHC)라 그런 음절을
//! 확장 완성형 두 바이트로 쓴다 — 다르다. 그래서 Rust 는 `s.encode("euc-kr", errors="replace")` 를 이렇게만 쓴다:
//! ASCII 는 그대로, KS X 1001 칸 글자는 두 바이트, 한글 음절(U+AC00~D7A3)인데 그 칸이 아니면 **None**(채움 조합 — 옮기지 않았다,
//! 부르는 쪽이 파이썬 판으로 넘긴다), 그 밖은 파이썬 코덱이 못 쓰는 글자라 `?` 하나(코드 포인트마다).
//! 칸마다 같은지 · 못 쓰는 글자가 정말 그 밖뿐인지는 시험 `ksx_table` 이 파이썬이 만든 표(`ksx_truth.py`)와 견준다.
//! (특보 원자료 머리 줄의 '—'(U+2014)도 파이썬 코덱에 없어 `?` 가 된다 — KS X 1001 A1AA 는 U+2015.)

use encoding_rs::EUC_KR;

/// 한 글자의 KS X 1001 두 바이트 — 그 칸이 아니면 None.
fn ksx(c: char) -> Option<[u8; 2]> {
    let mut tmp = [0u8; 4];
    let (b, _, bad) = EUC_KR.encode(c.encode_utf8(&mut tmp));
    if bad {
        return None;
    }
    match *b {
        [a, t] if (0xa1..=0xfe).contains(&a) && (0xa1..=0xfe).contains(&t) => Some([a, t]),
        _ => None,
    }
}

/// 한글 음절 — 파이썬 코덱이 KS X 1001 칸이 없으면 채움 조합(8바이트)으로 쓰는 글자.
fn syllable(c: char) -> bool {
    ('\u{ac00}'..='\u{d7a3}').contains(&c)
}

/// `s.encode("euc-kr", errors="replace")` — 채움 조합이 드는 글이면 None.
pub fn encode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii() {
            out.push(c as u8);
        } else if let Some(b) = ksx(c) {
            out.extend_from_slice(&b);
        } else if syllable(c) {
            return None;
        } else {
            out.push(b'?');
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{encode, ksx, syllable};

    #[test]
    fn known() {
        // 파이썬 3.13 "…".encode("euc-kr")
        assert_eq!(encode("가 a").unwrap(), b"\xb0\xa1 a");
        assert_eq!(
            encode("특보 창원·").unwrap(),
            b"\xc6\xaf\xba\xb8 \xc3\xa2\xbf\xf8\xa1\xa4"
        );
        // "a😀—b\u0301\x80".encode("euc-kr", "replace")
        assert_eq!(encode("a😀—b\u{301}\u{80}").unwrap(), b"a??b??");
        assert_eq!(encode("똠"), None); // 파이썬은 채움 조합 a4d4a4a8a4c7a4b1
        assert_eq!(encode("").unwrap(), b"");
    }

    /// 파이썬 코덱 표와 칸마다 — `GN_KSX_ENCODE` 에 `ksx_truth.py` 가 만든 파일을 주면.
    #[test]
    fn ksx_table() {
        let Ok(path) = std::env::var("GN_KSX_ENCODE") else {
            return;
        };
        let text = std::fs::read_to_string(path).expect("표 파일");
        let want: HashMap<u32, Vec<u8>> = text
            .lines()
            .map(|l| {
                let (cp, hex) = l.split_once(' ').expect("줄");
                let b = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("16진"))
                    .collect();
                (cp.parse().expect("수"), b)
            })
            .collect();
        let (mut same, mut python_only) = (0, 0);
        for cp in 0x80..=0x10ffffu32 {
            let Some(c) = char::from_u32(cp) else {
                continue;
            };
            match (ksx(c), want.get(&cp)) {
                (Some(got), Some(w)) => {
                    assert_eq!(got.as_slice(), w.as_slice(), "U+{cp:04X}");
                    same += 1;
                }
                (Some(got), None) => panic!("U+{cp:04X}: 파이썬은 못 쓰는데 Rust 는 {got:x?}"),
                (None, Some(w)) if w.len() == 2 => {
                    panic!("U+{cp:04X}: KS X 1001 칸 {w:x?} 을 Rust 가 못 쓴다")
                }
                (None, Some(w)) => {
                    assert!(w.len() == 8 && syllable(c), "U+{cp:04X} {w:x?}");
                    python_only += 1;
                }
                (None, None) => assert!(!syllable(c), "U+{cp:04X}"),
            }
        }
        assert_eq!((same, python_only), (8226, 8822));
    }
}
