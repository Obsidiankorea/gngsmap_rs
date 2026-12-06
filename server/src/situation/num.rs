//! 파이썬 숫자(int · float 를 가른다)와 그 글 — 상황판단 셈(`round` · `max(x, 0)` · 뺄셈)과 f-글(`{x}` · `:g` · `:+g` · `:.2f`).
//!
//! JSON 으로 받은 값(serde `Value`)에서 정수는 `I`, 실수는 `F`. 파이썬처럼 int 끼리 뺀 것은 int, 하나라도 float 면 float,
//! 나눗셈은 늘 float. bool(파이썬에서는 int)은 받지 않는다(`of` 가 None — 부르는 쪽이 넘긴다).

use serde_json::{Number, Value, json};

use crate::{cpyjson::Val, meeting::fmt_g, py};

/// 끝없는 수가 응답에 들어가면 파이썬 판은 500(allow_nan=False) — 이 표지 글이 응답에 있으면 넘긴다.
pub const NONFINITE: &str = "\u{0}nonfinite";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Num {
    I(i64),
    F(f64),
}

impl Num {
    /// JSON 수 — 64비트 정수 · 끝있는 실수만
    pub fn of(v: &Value) -> Option<Num> {
        match v {
            Value::Number(n) => match (n.as_i64(), n.as_f64()) {
                (Some(i), _) if !n.is_f64() => Some(Num::I(i)),
                (_, Some(f)) if n.is_f64() && f.is_finite() => Some(Num::F(f)),
                _ => None,
            },
            _ => None,
        }
    }

    /// 칸 하나 — 없거나 null 이면 Some(None), 수면 Some(Some), 그 밖(글 · bool …)은 None(파이썬 판이 달리 셀 꼴)
    pub fn opt(v: Option<&Value>) -> Option<Option<Num>> {
        match v {
            None | Some(Value::Null) => Some(None),
            Some(x) => Num::of(x).map(Some),
        }
    }

    pub fn f(self) -> f64 {
        match self {
            Num::I(i) => i as f64,
            Num::F(f) => f,
        }
    }

    pub fn json(self) -> Value {
        match self {
            Num::I(i) => json!(i),
            Num::F(f) => Number::from_f64(f).map_or_else(|| json!(NONFINITE), Value::Number),
        }
    }

    pub fn truthy(self) -> bool {
        match self {
            Num::I(i) => i != 0,
            Num::F(f) => f != 0.0,
        }
    }

    /// 파이썬 `a - b`
    pub fn sub(self, b: Num) -> Num {
        match (self, b) {
            (Num::I(x), Num::I(y)) => x.checked_sub(y).map_or(Num::F(x as f64 - y as f64), Num::I),
            _ => Num::F(self.f() - b.f()),
        }
    }

    /// 파이썬 `a + b`
    pub fn add(self, b: Num) -> Num {
        match (self, b) {
            (Num::I(x), Num::I(y)) => x.checked_add(y).map_or(Num::F(x as f64 + y as f64), Num::I),
            _ => Num::F(self.f() + b.f()),
        }
    }

    /// 파이썬 `a > b`(int 끼리는 정수로)
    pub fn gt(self, b: Num) -> bool {
        match (self, b) {
            (Num::I(x), Num::I(y)) => x > y,
            _ => self.f() > b.f(),
        }
    }

    pub fn ge(self, b: Num) -> bool {
        match (self, b) {
            (Num::I(x), Num::I(y)) => x >= y,
            _ => self.f() >= b.f(),
        }
    }

    pub fn eq(self, b: Num) -> bool {
        match (self, b) {
            (Num::I(x), Num::I(y)) => x == y,
            _ => self.f() == b.f(),
        }
    }

    /// 파이썬 `max(a, b)` — 앞의 것, 뒤가 더 클 때만 뒤
    pub fn max(self, b: Num) -> Num {
        if b.gt(self) { b } else { self }
    }

    /// 파이썬 `round(x)` — int. 끝없는 수는 None(파이썬 OverflowError · ValueError)
    pub fn round0(self) -> Option<i64> {
        match self {
            Num::I(i) => Some(i),
            Num::F(f) => {
                let r = f.round_ties_even();
                (r.is_finite() && r.abs() < 9.0e15).then_some(r as i64)
            }
        }
    }

    /// 파이썬 `round(x, 1)` — int 는 그대로 int
    pub fn round1(self) -> Num {
        match self {
            Num::I(i) => Num::I(i),
            Num::F(f) => Num::F(py::round1(f)),
        }
    }

    /// 파이썬 `str(x)` · f"{x}"
    pub fn repr(self) -> String {
        match self {
            Num::I(i) => i.to_string(),
            Num::F(f) => Val::Float(f).py_repr(),
        }
    }

    /// f"{x:g}"
    pub fn g(self) -> String {
        fmt_g(self.f())
    }

    /// f"{x:+g}"
    pub fn plus_g(self) -> String {
        let s = fmt_g(self.f());
        if s.starts_with('-') {
            s
        } else {
            format!("+{s}")
        }
    }

    /// f"{x:.2f}"
    pub fn f2(self) -> String {
        format!("{:.2}", self.f())
    }
}

/// f"{x}" — None 이면 'None'
pub fn repr_opt(x: Option<Num>) -> String {
    x.map_or_else(|| "None".into(), Num::repr)
}

pub fn opt_json(x: Option<Num>) -> Value {
    x.map_or(Value::Null, Num::json)
}

/// 파이썬 `sum(xs)`(시작 0) — 빈 것은 int 0, 실수가 있으면 3.12+ 보정 합
pub fn sum_floats(xs: &[f64]) -> Num {
    if xs.is_empty() {
        Num::I(0)
    } else {
        Num::F(py::sum(xs.iter().copied()))
    }
}

/// 파이썬 `max(xs)` — 같은 값이면 앞의 것
pub fn first_max(xs: &[f64]) -> Option<f64> {
    let mut it = xs.iter().copied();
    let mut m = it.next()?;
    for x in it {
        if x > m {
            m = x;
        }
    }
    Some(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_like() {
        assert_eq!(Num::I(5).sub(Num::F(1.5)), Num::F(3.5));
        assert_eq!(Num::I(5).sub(Num::I(7)), Num::I(-2));
        assert_eq!(Num::F(-0.5).max(Num::I(0)), Num::I(0));
        assert_eq!(Num::F(0.0).max(Num::I(0)), Num::F(0.0));
        assert_eq!(Num::F(2.5).round0(), Some(2));
        assert_eq!(Num::F(3.5).round0(), Some(4));
        assert_eq!(Num::F(0.25).round1(), Num::F(0.2));
        assert_eq!(Num::F(30.0).repr(), "30.0");
        assert_eq!(Num::F(1e16).repr(), "1e+16");
        assert_eq!(Num::I(30).g(), "30");
        assert_eq!(Num::F(12.5).g(), "12.5");
        assert_eq!(Num::F(-3.0).plus_g(), "-3");
        assert_eq!(Num::I(0).plus_g(), "+0");
        assert_eq!(Num::F(1.005).f2(), "1.00");
        assert_eq!(Num::F(0.125).f2(), "0.12");
        assert_eq!(sum_floats(&[]), Num::I(0));
        assert_eq!(first_max(&[1.0, 3.0, 3.0]), Some(3.0));
        assert_eq!(Num::of(&json!(true)), None);
        assert_eq!(Num::of(&json!(2)), Some(Num::I(2)));
        assert_eq!(Num::of(&json!(2.0)), Some(Num::F(2.0)));
        assert_eq!(Num::opt(Some(&json!("1"))), None);
        assert_eq!(Num::opt(None), Some(None));
    }
}
