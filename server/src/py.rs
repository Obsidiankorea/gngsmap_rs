//! 파이썬 숫자 셈을 그대로 — `round(x, 1)` · `sum(floats)`(3.12 부터 보정 합).

/// 파이썬 `round(x, 1)` — 십진으로 정확히 반올림(끝이 딱 5면 짝수 쪽)한 값.
pub fn round1(x: f64) -> f64 {
    format!("{x:.1}").parse().unwrap_or(x)
}

/// 파이썬 `sum(xs)`(시작 0, 실수만) — CPython 3.12+ 는 Neumaier 보정 합을 쓴다. 그냥 더하면 끝자리가 달라
/// `round(…, 1)` 이 0.1 어긋난다(차분 시험에서 실제로 났다).
pub fn sum(xs: impl IntoIterator<Item = f64>) -> f64 {
    let mut it = xs.into_iter();
    let Some(first) = it.next() else {
        return 0.0;
    };
    let (mut f, mut c) = (0.0 + first, 0.0);
    for x in it {
        let t = f + x;
        c += if f.abs() >= x.abs() {
            (f - t) + x
        } else {
            (x - t) + f
        };
        f = t;
    }
    if c != 0.0 && c.is_finite() {
        f += c;
    }
    f
}

#[cfg(test)]
mod tests {
    use super::{round1, sum};

    #[test]
    fn round_like_python() {
        // 파이썬 round(x, 1) 로 잰 값
        for (x, want) in [
            (0.25, 0.2),
            (0.35, 0.3),
            (0.45, 0.5),
            (2.675, 2.7),
            (1.05, 1.1),
            (0.15000000000000002, 0.2),
            (12.349999, 12.3),
            (-0.04, -0.0),
            (0.1 + 0.2, 0.3),
        ] {
            assert_eq!(round1(x), want, "{x}");
        }
    }

    #[test]
    fn sum_like_python() {
        // 파이썬 3.13 sum(...) 으로 잰 값
        let v = [0.1, 0.2, 0.05, 0.25, 12.3, 0.05, 0.1, 0.3, 3.55, 0.05];
        assert_eq!(sum(v), 16.95);
        assert_eq!(v.iter().sum::<f64>(), 16.950000000000003);
        assert_eq!(sum([1e16, 1.0, -1e16]), 1.0);
        assert_eq!(sum([]), 0.0);
        assert!(sum([-0.0]).is_sign_positive());
    }
}

/// 파이썬 `repr(float)` · `repr(str)` — 수집기(collect)와 같은 파일을 쓴다(`cpyjson` 이 `crate::py` 로 부른다).
#[allow(dead_code)]
#[path = "../../collect/src/py.rs"]
mod shared;
pub use shared::{
    float, float_repr, from, head, int_str, is_space, len, slice, split_ws, str_repr, strip,
};
