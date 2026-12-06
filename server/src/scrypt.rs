//! 비밀번호 해시 — 파이썬 판 `hashlib.scrypt(pw, salt=, n=2**14, r=8, p=1, dklen=32)`(RFC 7914).
//!
//! 이미 쓰는 `sha2` 위에 HMAC-SHA256 · PBKDF2 · Salsa20/8 · ROMix 를 그대로 옮겼다(새 암호 상자를 들이지 않는다).
//! 맞는지는 RFC 7914 의 시험 값과 파이썬 판 해시를 서로 확인하는 시험이 본다(`tests`, 짝 비교 하네스).

use sha2::{Digest, Sha256};

const BLOCK: usize = 64;

fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    for p in parts {
        inner.update(p);
    }
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// PBKDF2-HMAC-SHA256 — scrypt 는 반복 1번만 쓴다.
fn pbkdf2_once(pw: &[u8], salt: &[u8], out: &mut [u8]) {
    for (i, chunk) in out.chunks_mut(32).enumerate() {
        let idx = u32::try_from(i + 1).unwrap_or(u32::MAX).to_be_bytes();
        let u = hmac_sha256(pw, &[salt, &idx]);
        chunk.copy_from_slice(&u[..chunk.len()]);
    }
}

fn salsa20_8(b: &mut [u32; 16]) {
    let mut x = *b;
    for _ in 0..4 {
        macro_rules! q {
            ($a:expr, $b:expr, $c:expr, $d:expr) => {
                x[$b] ^= x[$a].wrapping_add(x[$d]).rotate_left(7);
                x[$c] ^= x[$b].wrapping_add(x[$a]).rotate_left(9);
                x[$d] ^= x[$c].wrapping_add(x[$b]).rotate_left(13);
                x[$a] ^= x[$d].wrapping_add(x[$c]).rotate_left(18);
            };
        }
        q!(0, 4, 8, 12);
        q!(5, 9, 13, 1);
        q!(10, 14, 2, 6);
        q!(15, 3, 7, 11);
        q!(0, 1, 2, 3);
        q!(5, 6, 7, 4);
        q!(10, 11, 8, 9);
        q!(15, 12, 13, 14);
    }
    for (o, v) in b.iter_mut().zip(x) {
        *o = o.wrapping_add(v);
    }
}

/// BlockMix(Salsa20/8) — `b` 는 2r 개의 64바이트 덩이(u32 16개씩).
fn block_mix(b: &[u32], out: &mut [u32], r: usize) {
    let mut x = [0u32; 16];
    x.copy_from_slice(&b[(2 * r - 1) * 16..]);
    for i in 0..2 * r {
        for (xv, bv) in x.iter_mut().zip(&b[i * 16..(i + 1) * 16]) {
            *xv ^= bv;
        }
        salsa20_8(&mut x);
        // 짝수 덩이는 앞 절반, 홀수 덩이는 뒤 절반
        let at = (i / 2 + (i % 2) * r) * 16;
        out[at..at + 16].copy_from_slice(&x);
    }
}

fn ro_mix(block: &mut [u8], n: usize, r: usize) {
    let words = 32 * r;
    let mut x: Vec<u32> = block
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    let mut v = vec![0u32; words * n];
    let mut t = vec![0u32; words];
    for i in 0..n {
        v[i * words..(i + 1) * words].copy_from_slice(&x);
        block_mix(&x, &mut t, r);
        std::mem::swap(&mut x, &mut t);
    }
    for _ in 0..n {
        // Integerify — 마지막 64바이트 덩이의 첫 낱말(n 은 2의 거듭제곱)
        let j = x[(2 * r - 1) * 16] as usize & (n - 1);
        for (xv, vv) in x.iter_mut().zip(&v[j * words..(j + 1) * words]) {
            *xv ^= vv;
        }
        block_mix(&x, &mut t, r);
        std::mem::swap(&mut x, &mut t);
    }
    for (c, w) in block.as_chunks_mut::<4>().0.iter_mut().zip(x) {
        c.copy_from_slice(&w.to_le_bytes());
    }
}

/// scrypt(RFC 7914). n 은 2의 거듭제곱(1보다 큼)이어야 한다 — 이 판에서 부르는 값은 상수뿐이다.
pub fn scrypt(pw: &[u8], salt: &[u8], n: usize, r: usize, p: usize, dklen: usize) -> Vec<u8> {
    assert!(n > 1 && n.is_power_of_two(), "scrypt n = {n}");
    let mut b = vec![0u8; p * 128 * r];
    pbkdf2_once(pw, salt, &mut b);
    for chunk in b.chunks_exact_mut(128 * r) {
        ro_mix(chunk, n, r);
    }
    let mut out = vec![0u8; dklen];
    pbkdf2_once(pw, &b, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::{hmac_sha256, scrypt};

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn hmac_rfc4231() {
        // RFC 4231 시험 2 · 6(열쇠가 덩이보다 긴 것)
        assert_eq!(
            hex(&hmac_sha256(
                b"Jefe",
                &[b"what do ya want ", b"for nothing?"]
            )),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hex(&hmac_sha256(
                &[0xaa; 131],
                &[b"Test Using Larger Than Block-Size Key - Hash Key First"]
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn rfc7914_vectors() {
        assert_eq!(
            hex(&scrypt(b"", b"", 16, 1, 1, 64)),
            "77d6576238657b203b19ca42c18a0497f16b4844e3074ae8dfdffa3fede21442\
             fcd0069ded0948f8326a753a0fc81f17e8d3e0fb2e0d3628cf35e20c38d18906"
        );
        assert_eq!(
            hex(&scrypt(b"password", b"NaCl", 1024, 8, 16, 64)),
            "fdbabe1c9d3472007856e7190d01e9fe7c6ad7cbc8237830e77376634b373162\
             2eaf30d92e22a3886ff109279d9830dac727afb94a83ee6d8360cbdfa2cc0640"
        );
    }

    #[test]
    fn same_as_python_hashlib() {
        // python -c "import hashlib;print(hashlib.scrypt('비밀번호12'.encode(),salt=bytes(range(16)),n=2**14,r=8,p=1,dklen=32).hex())"
        let got = scrypt(
            "비밀번호12".as_bytes(),
            &(0u8..16).collect::<Vec<_>>(),
            1 << 14,
            8,
            1,
            32,
        );
        assert_eq!(hex(&got), PY_SCRYPT);
    }

    const PY_SCRYPT: &str = "b5f7b6f117fcc3494ed70d6fb161904fc1aeea70cda4b4ddd1e8ff1d414a64ff";
}
