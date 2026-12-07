//! `aws-hourly?format=awsh` — 받아 둔 `obs_hourly` 줄로 기상청 apihub `typ01/url/awsh.php` 응답 **글 꼴**을 요청 때 다시 짠다.
//!
//! 보고서 쪽 파서(재난상황보고서 — 읽기만 했다)가 읽는 그대로 맞춘다:
//! - 줄 1 `#START7777`, 줄 2 `# YYMMDDHHMI STN …`(머리), 줄 3 `#` 단위 줄, 자료 줄, 끝 `#7777END`. 줄 끝 `\n`, 글자는 ASCII 만.
//!   `rust/core/src/obs.rs awsh_ta` 는 trim 뒤 **앞 두 줄을 무조건 건너뛰고**, 파이썬 `_get_kma_weather_data_once` 는 줄 2 를 머리로 ·
//!   줄 3 부터 `#` 아닌 줄을 자료로 읽는다 — 그래서 앞 세 줄은 늘 `#` 줄이다.
//! - 칸 차례(`var`):
//!   - 없음 → `YYMMDDHHMI STN TA WD WS RN_DAY RN_HR1 HM PA PS` (`rust/core/src/rain.rs rn_day` p\[5\] · `kma_data_processor`
//!     `fetch_rn_day` · `weather_report_generator` p\[5\] — 6칸 이상)
//!   - `RN` → `YYMMDDHHMI STN RE_SUM RE_QCM RN_DAY RN_DAY_MI RN_HR1` (`emergency/rain.py fetch_rain_snapshot` ·
//!     `rust/core/src/rtable.rs snapshot` p\[4\] · p\[6\] — 7칸 이상)
//!   - `TA` → `YYMMDDHHMI STN TA HMI AVG QCM MAX MI MIN MI` (파이썬은 머리 10칸으로 DataFrame 을 짜므로 **10칸을 넘으면 안 된다**)
//! - 결측은 `-99.0` 하나 — 강수 파서는 음수를 결측으로(`-9` 규칙), 기온 파서는 `-50` 이하를 결측으로 본다. 둘 다 맞는다.
//!   대시보드가 저장하지 않는 칸(PA · PS · RE_SUM · RE_QCM · RN_DAY_MI · HMI · AVG · QCM · MAX · MIN · MI)은 늘 `-99.0`.
//! - 지점은 rain 수집기가 받는 경남 56지점뿐(전국 아님). 그 정시에 값이 하나도 없는 지점 줄은 내지 않는다
//!   (기상청이 그 지점을 안 줬는지 · 모두 결측으로 줬는지 대시보드는 가리지 못한다 — 두 경우 모두 파서에는 '값 없음').

use chrono::NaiveDateTime;

/// 결측 표시 — 음수(강수 규칙) · -50 이하(기온 규칙) 둘 다
pub const MISSING: &str = "-99.0";

/// `var=` — 기상청 awsh.php 가 받는 것 가운데 보고서가 쓰는 셋
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Var {
    /// var 없음 — 전 요소
    All,
    Rn,
    Ta,
}

impl Var {
    /// 없거나 빈 값 → All, `RN` · `TA`(대소문자 무시). 그 밖(WS · WD · HM · PA …)은 None — 저장하지 않는 꼴이라 pass 로.
    pub fn parse(v: Option<&str>) -> Option<Self> {
        match v.map(str::to_ascii_uppercase).as_deref() {
            None | Some("") => Some(Self::All),
            Some("RN") => Some(Self::Rn),
            Some("TA") => Some(Self::Ta),
            Some(_) => None,
        }
    }

    fn head(self) -> (&'static str, &'static str) {
        match self {
            Self::All => (
                "# YYMMDDHHMI STN    TA    WD    WS RN_DAY RN_HR1    HM    PA    PS",
                "#        KST  ID     C   deg   m/s     mm     mm     %   hPa   hPa",
            ),
            Self::Rn => (
                "# YYMMDDHHMI STN RE_SUM RE_QCM RN_DAY RN_DAY_MI RN_HR1",
                "#        KST  ID    min      -     mm        mi     mm",
            ),
            Self::Ta => (
                "# YYMMDDHHMI STN    TA   HMI   AVG   QCM   MAX    MI   MIN    MI",
                "#        KST  ID     C    mi     C     -     C    mi     C    mi",
            ),
        }
    }
}

/// `obs_hourly` 한 줄(값은 저장된 그대로 — 결측은 None)
#[derive(Clone, Debug, Default)]
pub struct Row {
    pub stn: String,
    pub tm: NaiveDateTime,
    pub ta: Option<f64>,
    pub wd: Option<f64>,
    pub ws: Option<f64>,
    pub rn_day: Option<f64>,
    pub rn_hr1: Option<f64>,
    pub hm: Option<f64>,
}

impl Row {
    /// 그 정시에 기상청이 이 지점 값을 하나라도 줬는가
    pub fn any(&self) -> bool {
        [self.ta, self.wd, self.ws, self.rn_day, self.rn_hr1, self.hm]
            .iter()
            .any(Option::is_some)
    }
}

/// 값 하나 — 기상청처럼 소수 한 자리(받은 글이 한 자리라 그대로 돌아온다). 한 자리로 안 맞는 값은 줄이지 않는다.
fn val(v: Option<f64>) -> String {
    match v.filter(|f| f.is_finite()) {
        None => MISSING.to_owned(),
        Some(f) => {
            let s = format!("{f:.1}");
            if s.parse::<f64>() == Ok(f) {
                s
            } else {
                format!("{f}")
            }
        }
    }
}

/// 자료 줄 하나(칸은 오른쪽 맞춤 — 파서는 모두 공백으로 가른다)
fn line(var: Var, r: &Row) -> String {
    let m = || MISSING.to_owned();
    let cols: Vec<String> = match var {
        Var::All => vec![
            val(r.ta),
            val(r.wd),
            val(r.ws),
            val(r.rn_day),
            val(r.rn_hr1),
            val(r.hm),
            m(),
            m(),
        ],
        Var::Rn => vec![m(), m(), val(r.rn_day), m(), val(r.rn_hr1)],
        Var::Ta => vec![val(r.ta), m(), m(), m(), m(), m(), m(), m()],
    };
    let mut s = format!("{} {:>5}", r.tm.format("%Y%m%d%H%M"), r.stn);
    for c in cols {
        s.push(' ');
        s.push_str(&format!("{c:>6}"));
    }
    s
}

/// 응답 글 전체 — 줄은 받은 차례 그대로(부르는 쪽이 시각 · 지점 차례로 준다). 값 없는 지점 줄은 뺀다.
pub fn render(var: Var, rows: &[Row]) -> String {
    let (h1, h2) = var.head();
    let mut out = String::from("#START7777\n");
    out.push_str(h1);
    out.push('\n');
    out.push_str(h2);
    out.push('\n');
    for r in rows.iter().filter(|r| r.any()) {
        out.push_str(&line(var, r));
        out.push('\n');
    }
    out.push_str("#7777END\n");
    out
}

#[cfg(test)]
mod tests {
    //! 보고서 쪽 파서를 **옮겨 적은 것**(재난상황보고서 — 읽기만)에 이 글을 넣어 본다. 파서를 고치면 여기도 따라 고친다.
    use super::*;
    use std::collections::HashMap;

    fn tm(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M").unwrap()
    }

    fn rows() -> Vec<Row> {
        vec![
            Row {
                stn: "155".into(),
                tm: tm("202612070100"),
                ta: Some(3.2),
                wd: Some(270.0),
                ws: Some(2.5),
                rn_day: Some(12.5),
                rn_hr1: Some(0.5),
                hm: Some(80.0),
            },
            // 기온 결측(의령 263 처럼) · 습도 안 받음
            Row {
                stn: "263".into(),
                tm: tm("202612070100"),
                ta: None,
                wd: Some(90.0),
                ws: Some(1.0),
                rn_day: Some(0.0),
                rn_hr1: Some(0.0),
                hm: None,
            },
            // 강수 결측 · 영하 기온
            Row {
                stn: "955".into(),
                tm: tm("202612070100"),
                ta: Some(-3.4),
                rn_day: None,
                rn_hr1: None,
                ..Row::default()
            },
            // 값이 하나도 없다 — 줄이 없어야
            Row {
                stn: "288".into(),
                tm: tm("202612070100"),
                ..Row::default()
            },
        ]
    }

    /// rust/core/src/rtable.rs `snapshot` · emergency/rain.py `fetch_rain_snapshot`(var=RN)
    fn rtable_snapshot(t: &str) -> HashMap<String, (Option<f64>, Option<f64>)> {
        let num = |x: &str| x.parse::<f64>().ok().filter(|v| *v >= 0.0);
        let mut out = HashMap::new();
        for ln in t.trim().split('\n') {
            if ln.starts_with('#') || ln.trim().is_empty() {
                continue;
            }
            let p: Vec<&str> = ln.split_whitespace().collect();
            if p.len() >= 7 {
                out.insert(p[1].to_string(), (num(p[4]), num(p[6])));
            }
        }
        out
    }

    /// rust/core/src/obs.rs `awsh_ta`(var=TA) — 앞 두 줄은 무조건 건너뛴다 + min_max_at 의 -50..=50 거르기
    fn obs_awsh_ta(t: &str) -> HashMap<u32, Option<f64>> {
        let mut out = HashMap::new();
        let lines: Vec<&str> = t.trim().split('\n').collect();
        assert!(lines.len() >= 3);
        for ln in &lines[2..] {
            let ln = ln.trim();
            if ln.is_empty() || ln.starts_with('#') {
                continue;
            }
            let p: Vec<&str> = ln.split_whitespace().collect();
            if p.len() < 2 {
                continue;
            }
            let Ok(stn) = p[1].parse::<f64>() else {
                continue;
            };
            out.insert(
                stn as u32,
                p.get(2)
                    .and_then(|x| x.parse::<f64>().ok())
                    .filter(|v| (-50.0..=50.0).contains(v)),
            );
        }
        out
    }

    /// kma_data_processor.py `_get_kma_weather_data_once`(var=TA) — 줄 2 머리, 줄 3 부터 `#` 아닌 줄, 머리 10칸(넘으면 pandas 오류)
    fn py_ta_frame(t: &str) -> Vec<Vec<String>> {
        let lines: Vec<&str> = t.trim().split('\n').collect();
        assert!(lines.len() >= 3, "데이터 형식이 올바르지 않습니다");
        assert!(lines[1].trim().starts_with('#'));
        let rows: Vec<Vec<String>> = lines[2..]
            .iter()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| l.split_whitespace().map(String::from).collect::<Vec<_>>())
            .filter(|v| v.len() >= 2)
            .collect();
        for r in &rows {
            assert!(r.len() <= 10, "DataFrame 칸 수를 넘는다: {r:?}");
        }
        rows
    }

    /// rust/core/src/rain.rs `rn_day` · kma_data_processor `fetch_rn_day` · weather_report_generator(var 없음) — p[5], 음수 결측
    fn rain_rn_day(t: &str) -> HashMap<u32, f64> {
        let mut out = HashMap::new();
        for ln in t.trim().split('\n') {
            if ln.starts_with('#') || ln.trim().is_empty() {
                continue;
            }
            let p: Vec<&str> = ln.split_whitespace().collect();
            if p.len() < 6 {
                continue;
            }
            let Ok(stn) = p[1].parse::<u32>() else {
                continue;
            };
            if let Ok(rn) = p[5].parse::<f64>()
                && rn >= 0.0
            {
                out.insert(stn, rn);
            }
        }
        out
    }

    #[test]
    fn frame_lines_like_kma() {
        let t = render(Var::All, &rows());
        let lines: Vec<&str> = t.split('\n').collect();
        assert_eq!(lines[0], "#START7777");
        assert!(lines[1].starts_with("# YYMMDDHHMI STN"));
        assert!(lines[2].starts_with('#'));
        assert_eq!(lines[lines.len() - 2], "#7777END");
        assert!(t.is_ascii() && !t.contains('\r'));
        // 값 없는 지점(288)은 없다
        assert!(!t.contains(" 288 "));
        assert_eq!(t.lines().filter(|l| !l.starts_with('#')).count(), 3);
        // 머리 칸 수 = 자료 칸 수
        for v in [Var::All, Var::Rn, Var::Ta] {
            let t = render(v, &rows());
            let head = t.lines().nth(1).unwrap().trim_start_matches('#');
            let n = head.split_whitespace().count();
            for l in t.lines().filter(|l| !l.starts_with('#')) {
                assert_eq!(l.split_whitespace().count(), n, "{v:?} {l}");
            }
        }
    }

    #[test]
    fn report_parsers_read_back_the_stored_values() {
        // var=RN — (RN_DAY, RN_HR1)
        let s = rtable_snapshot(&render(Var::Rn, &rows()));
        assert_eq!(s["155"], (Some(12.5), Some(0.5)));
        assert_eq!(s["263"], (Some(0.0), Some(0.0)));
        assert_eq!(s["955"], (None, None));
        assert!(!s.contains_key("288"));
        // var=TA — Rust 판(앞 두 줄 건너뛰기)
        let ta = obs_awsh_ta(&render(Var::Ta, &rows()));
        assert_eq!(ta[&155], Some(3.2));
        assert_eq!(ta[&263], None, "-99.0 은 -50 아래라 결측");
        assert_eq!(ta[&955], Some(-3.4));
        // var=TA — 파이썬 판(10칸)
        let f = py_ta_frame(&render(Var::Ta, &rows()));
        assert_eq!(f.len(), 3);
        assert_eq!(f[0][1], "155");
        assert_eq!(f[0][2], "3.2");
        assert!(f[1][2].parse::<f64>().unwrap() <= -50.0);
        // var 없음 — RN_DAY
        let d = rain_rn_day(&render(Var::All, &rows()));
        assert_eq!(d[&155], 12.5);
        assert_eq!(d[&263], 0.0);
        assert!(!d.contains_key(&955));
    }

    #[test]
    fn empty_hour_is_header_only() {
        let t = render(Var::Rn, &[]);
        assert_eq!(t.lines().count(), 4);
        assert!(rtable_snapshot(&t).is_empty());
        assert!(py_ta_frame(&render(Var::Ta, &[])).is_empty());
    }

    #[test]
    fn values_keep_one_decimal_and_odd_values_are_not_rounded() {
        assert_eq!(val(Some(0.0)), "0.0");
        assert_eq!(val(Some(12.0)), "12.0");
        assert_eq!(val(Some(-3.4)), "-3.4");
        assert_eq!(val(Some(3.25)), "3.25");
        assert_eq!(val(None), MISSING);
        assert_eq!(val(Some(f64::NAN)), MISSING);
        assert_eq!(Var::parse(Some("rn")), Some(Var::Rn));
        assert_eq!(Var::parse(Some("")), Some(Var::All));
        assert_eq!(Var::parse(Some("WS")), None);
    }
}
