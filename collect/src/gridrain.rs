//! 격자 강수 수집 — 파이썬 판 app/collectors/grid_rain.py.
//!
//! - `grid`: 500m NetCDF(`sfc_grid_nc_down.php`) rn_15m · rn_60m · rn_day 를 경남 상자로 잘라 둔다, 60분 정각 메움,
//!   같은 시각 관측소 매분. NetCDF 는 `nc.rs`(좁은 HDF5 리더)가 읽고, 모르는 꼴이면 `Unsupported` 로 멈춘다.
//! - 기온(같은 자료의 ta)은 30분마다 한 장 — 겨울 화면의 기온 분포(2027-01-02). 못 받아도 `grid` 의 실패로 치지 않는다.
//! - `odam`: 동네예보 실황 RN1 5km.
//! - 누적 구간(gridview.acc_window · span_hours)은 메움 칸 수를 정하는 데만 쓴다. 그 구간이 짧아도 5일은 거슬러 메운다([`BACK_MIN`]).

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{LazyLock, Mutex},
};

use chrono::{Duration, NaiveDate, NaiveDateTime, Timelike};

use crate::pyjson::Val;
use crate::{Ctx, Fail, gridstore, nc, py, rain, text};

const NC_PATH: &str = "/api/typ01/url/sfc_grid_nc_down.php";
/// grid_rain.OBS — (기상청 obs, 층), 차례도 같다
const OBS: [(&str, &str); 3] = [
    ("rn_15m", "obs15"),
    ("rn_60m", "obs60"),
    ("rn_day", "obsday"),
];
const LAG_MIN: i64 = 6;
const SKIP_DAY: [&str; 2] = ["0000", "0005"];
const BACKFILL: usize = 4;
/// 한 바퀴에 묻는 정각 — 받은 것 · 없는 것 합쳐. 없는 시각이 많아도 이만큼만 두드린다
const ASK_MAX: usize = 6;
/// 지도 누적이 짧아도 이만큼은 메운다 — 상황판단의 48시간 누적 · 선행강수(5일)가 끊긴 뒤 며칠 동안 낮게 나왔다(2026-12-27)
const BACK_MIN: i64 = 120;
/// 이만큼 지난 정각이 '없음'이면 늦는 것이 아니다 — 한 시간에 한 번만 다시 묻는다
const LATE_HOURS: i64 = 6;
/// 오래된 '없음'을 마지막으로 물은 때(시) — 열쇠는 (캐시 폴더, 정각). 다시 뜨면 비고, 그때 한 번씩 더 묻는다
static NONE_AT: LazyLock<Mutex<HashMap<(PathBuf, String), String>>> = LazyLock::new(Mutex::default);
/// gridview.ACC_SPAN_MAX = 24 × (ACC_DATE_DAYS 7 + 1)
const ACC_SPAN_MAX: i64 = 192;

fn floor10(t: NaiveDateTime) -> NaiveDateTime {
    let t = t
        .with_second(0)
        .and_then(|t| t.with_nanosecond(0))
        .expect("분");
    t - Duration::minutes(i64::from(t.minute() % 10))
}

fn stamp(t: NaiveDateTime) -> String {
    t.format("%Y%m%d%H%M").to_string()
}

/// grid_rain.hr_slots — 6분 물러선 10분 칸과 그 앞 칸
pub fn hr_slots(now: NaiveDateTime) -> [NaiveDateTime; 2] {
    let t = floor10(now - Duration::minutes(LAG_MIN));
    [t, t - Duration::minutes(10)]
}

/// grid_rain._fetch_hr 의 결과
enum Hr {
    /// 아직 안 만들어졌다(`#` 로 시작하는 한 줄)
    NotYet,
    Grid(Vec<f64>),
    /// 파이썬 판 KmaError 글 — 조회 실패 · 격자 틀 · 크기 · NetCDF 아님
    Failed(String),
}

/// grid_rain._fetch_hr — KmaError 는 `Hr::Failed`, h5py 가 다르게 할 수 있는 꼴은 `Fail::Unsupported`
async fn fetch_hr(cx: &Ctx<'_>, obs: &str, tm: &str) -> Result<Hr, Fail> {
    let body = match cx
        .kma
        .fetch(cx.st, NC_PATH, &[("obs", obs.into()), ("tm", tm.into())])
        .await
    {
        Ok(r) => r.body,
        Err(e) => return Ok(Hr::Failed(e.0)),
    };
    if body.starts_with(b"\x89HDF") {
        return match nc::parse_nc(&body) {
            Ok(a) => Ok(Hr::Grid(a)),
            Err(nc::Bad::Kma(m)) => Ok(Hr::Failed(m)),
            Err(nc::Bad::Unsupported(why)) => Err(Fail::Unsupported(why)),
        };
    }
    let head = text::euc_kr(&body[..body.len().min(120)]);
    let head = py::strip(&head);
    if head.starts_with('#') {
        return Ok(Hr::NotYet);
    }
    Ok(Hr::Failed(format!(
        "NetCDF 가 아니다: {}",
        py::head(head, 60)
    )))
}

/// 기온 층 — 영하가 있어 100 을 더해 둔다(저장 꼴은 음수를 결측으로 친다). 화면이 다시 뺀다
pub const TA_LAYER: &str = "ta";
pub const TA_BASE: f64 = 100.0;

/// 기온을 물을 시각 — 6분 물러선 30분 칸과 그 앞 칸
fn ta_slots(now: NaiveDateTime) -> [NaiveDateTime; 2] {
    let t = hr_slots(now)[0];
    let t = t - Duration::minutes(i64::from(t.minute() % 30));
    [t, t - Duration::minutes(30)]
}

/// 경남 상자의 기온(℃) → 저장할 값. 자료의 눈금(단위)이 바뀌었으면 그리지 않는다
fn ta_store(full: &[f64]) -> Result<Vec<f64>, String> {
    let a = gridstore::crop_hr(full);
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in a.iter().filter(|v| v.is_finite()) {
        (lo, hi) = (lo.min(*v), hi.max(*v));
    }
    if lo > hi {
        return Err("값이 없다".into());
    }
    if lo < -50.0 || hi > 50.0 {
        return Err(format!("기온이 아니다({lo:.1} ~ {hi:.1})"));
    }
    Ok(a.iter().map(|v| v + TA_BASE).collect())
}

/// 500m 기온 한 장 — 받은 시각(이미 있으면 그것)과 못 받은 까닭
async fn ta_grid(cx: &Ctx<'_>) -> Result<(Option<String>, Option<String>), Fail> {
    for t in ta_slots(cx.now) {
        let tm = stamp(t);
        if gridstore::has(cx.st, TA_LAYER, &tm) {
            return Ok((Some(tm), None));
        }
        let why = match fetch_hr(cx, "ta", &tm).await {
            Ok(Hr::NotYet) => continue,
            Ok(Hr::Grid(full)) => match ta_store(&full) {
                Ok(a) => {
                    gridstore::save(cx.st, TA_LAYER, &tm, &a)
                        .map_err(|e| Fail::Io(e.to_string()))?;
                    return Ok((Some(tm), None));
                }
                Err(e) => e,
            },
            Ok(Hr::Failed(e)) => e,
            Err(Fail::Unsupported(e)) => e.to_string(),
            Err(e) => return Err(e),
        };
        return Ok((None, Some(why)));
    }
    Ok((None, None))
}

fn save_hr(cx: &Ctx<'_>, layer: &str, tm: &str, full: &[f64]) -> Result<(), Fail> {
    gridstore::save(cx.st, layer, tm, &gridstore::crop_hr(full))
        .map_err(|e| Fail::Io(e.to_string()))
}

/// gridview._start_of — `strptime(s, "%Y%m%d%H" | "%Y%m%d")` 를 ASCII 숫자 글에. 파이썬 정규식처럼 칸마다 앞 갈래부터,
/// 끝에 남는 글이 있으면 실패(unconverted data remains), 없는 날짜도 실패.
fn start_of(s: &str) -> Option<NaiveDateTime> {
    type Alt = &'static [(u8, u8)];
    const Y: &[Alt] = &[&[(b'0', b'9'); 4]];
    const M: &[Alt] = &[
        &[(b'1', b'1'), (b'0', b'2')],
        &[(b'0', b'0'), (b'1', b'9')],
        &[(b'1', b'9')],
    ];
    const D: &[Alt] = &[
        &[(b'3', b'3'), (b'0', b'1')],
        &[(b'1', b'2'), (b'0', b'9')],
        &[(b'0', b'0'), (b'1', b'9')],
        &[(b'1', b'9')],
    ];
    const H: &[Alt] = &[
        &[(b'2', b'2'), (b'0', b'3')],
        &[(b'0', b'1'), (b'0', b'9')],
        &[(b'0', b'9')],
    ];
    /// 맞은 값들과 끝 자리 — 앞 갈래가 먼저, 뒤 칸이 못 맞으면 앞 칸의 다음 갈래(정규식 되짚기)
    fn go(b: &[u8], at: usize, fields: &[&[Alt]], out: &mut Vec<u32>) -> Option<usize> {
        let Some((first, rest)) = fields.split_first() else {
            return Some(at);
        };
        for alt in *first {
            let ok = alt.len() <= b.len() - at
                && alt
                    .iter()
                    .zip(&b[at..])
                    .all(|(&(lo, hi), &c)| (lo..=hi).contains(&c));
            if !ok {
                continue;
            }
            let v = b[at..at + alt.len()]
                .iter()
                .fold(0, |n, &c| n * 10 + u32::from(c - b'0'));
            out.push(v);
            if let Some(end) = go(b, at + alt.len(), rest, out) {
                return Some(end);
            }
            out.pop();
        }
        None
    }
    let b = s.as_bytes();
    let fields: &[&[Alt]] = if b.len() == 10 {
        &[Y, M, D, H]
    } else {
        &[Y, M, D]
    };
    let mut v = Vec::new();
    if go(b, 0, fields, &mut v)? != b.len() || v[0] == 0 {
        return None;
    }
    NaiveDate::from_ymd_opt(v[0] as i32, v[1], v[2])?.and_hms_opt(
        v.get(3).copied().unwrap_or(0),
        0,
        0,
    )
}

/// gridview.valid_date 와 since_day 의 글 갈래 — 날짜 지정 시작. 파이썬 `isdigit` 은 유니코드 숫자도 받으니
/// ASCII 숫자가 아닌 숫자 글자가 섞이면 멈춘다.
fn valid_date(v: &Val) -> Result<Option<NaiveDateTime>, Fail> {
    let Val::Str(s) = v else {
        return Ok(None);
    };
    let n = s.chars().count();
    if n != 8 && n != 10 {
        return Ok(None);
    }
    if !s.bytes().all(|c| c.is_ascii_digit()) {
        if s.chars().all(char::is_numeric) {
            return Err(Fail::Unsupported(
                "ASCII 가 아닌 숫자로 쓴 누적 날짜(map.acc_date)",
            ));
        }
        return Ok(None);
    }
    Ok(start_of(s))
}

/// 누적 구간의 시작 갈래 — today · yesterday · 날짜 지정
enum Since {
    Today,
    Yesterday,
    Date(NaiveDateTime),
}

/// gridview.acc_window() — 지도 설정(map)의 (acc_hours, 시작). 설정이 dict 가 아니면 파이썬 판 AttributeError 글.
fn acc_window(cx: &Ctx<'_>) -> Result<(i64, Option<Since>), Fail> {
    let st = match cx.st.setting("map")? {
        None | Some(None) => None,
        Some(Some(v @ Val::Obj(_))) => Some(v),
        Some(Some(other)) => {
            return Err(Fail::Py(format!(
                "'{}' object has no attribute 'get'",
                other.type_name()
            )));
        }
    };
    let get = |k: &str| st.as_ref().and_then(|v| v.get(k));
    let hours = match get("acc_hours") {
        Some(v) if v.truthy() => rain::py_int(v)?,
        _ => 12,
    };
    let default_from = Val::Str("hours".into());
    let default_date = Val::Str(String::new());
    let mut since = get("acc_from").unwrap_or(&default_from);
    if matches!(since, Val::Str(s) if s == "date") {
        since = get("acc_date").unwrap_or(&default_date);
    }
    let since = match since {
        Val::Str(s) if s == "today" => Some(Since::Today),
        Val::Str(s) if s == "yesterday" => Some(Since::Yesterday),
        other => valid_date(other)?.map(Since::Date),
    };
    Ok((hours, since))
}

/// gridview.span_hours — 누적 구간 시간 수
fn span_hours(since: Option<&Since>, end: NaiveDateTime, hours: i64) -> i64 {
    let midnight = end.date().and_hms_opt(0, 0, 0).expect("0시");
    let (d0, cap) = match since {
        None => return hours.clamp(1, ACC_SPAN_MAX),
        Some(Since::Today) => (midnight, 48),
        Some(Since::Yesterday) => (midnight - Duration::days(1), 48),
        Some(Since::Date(d)) => (*d, ACC_SPAN_MAX),
    };
    (end - d0).num_seconds().div_euclid(3600).min(cap).max(1)
}

/// grid_rain._backfill_hours — 누적 구간(적어도 5일) 안의 빠진 60분 정각을 최근 것부터 BACKFILL 장까지, 묻기는 ASK_MAX 번까지
async fn backfill_hours(cx: &Ctx<'_>, failed: &mut Vec<String>) -> Result<usize, Fail> {
    let t = (cx.now - Duration::minutes(LAG_MIN))
        .with_second(0)
        .and_then(|t| t.with_nanosecond(0))
        .expect("분");
    let top = t - Duration::minutes(i64::from(t.minute()));
    let (hours, since) = acc_window(cx)?;
    let hours = span_hours(since.as_ref(), top, hours).max(BACK_MIN);
    let this_hour = cx.now.format("%Y%m%d%H").to_string();
    let none_at = || NONE_AT.lock().unwrap_or_else(|p| p.into_inner());
    let (mut n, mut asked) = (0, 0);
    for h in 0..hours.clamp(1, ACC_SPAN_MAX) {
        let tm = stamp(top - Duration::hours(h));
        if gridstore::has(cx.st, "obs60", &tm) {
            continue;
        }
        let key = (cx.st.cache.clone(), tm.clone());
        if none_at().get(&key) == Some(&this_hour) {
            continue; // 이 시간에 이미 물었다
        }
        if n >= BACKFILL || asked >= ASK_MAX {
            break;
        }
        asked += 1;
        match fetch_hr(cx, "rn_60m", &tm).await? {
            Hr::Failed(e) => {
                failed.push(format!("rn_60m 메움 {}: {e}", &tm[8..]));
                break;
            }
            Hr::NotYet if h > LATE_HOURS => {
                let mut m = none_at();
                m.retain(|_, at| *at == this_hour); // 지난 시간에 적은 것은 쓸 일이 없다
                m.insert(key, this_hour.clone());
            }
            Hr::NotYet => {}
            Hr::Grid(full) => {
                save_hr(cx, "obs60", &tm, &full)?;
                n += 1;
            }
        }
    }
    Ok(n)
}

/// grid_rain.collect — 500m 세 층, 정각 메움, 같은 시각 관측소 매분
pub async fn collect_grid(cx: &Ctx<'_>) -> Result<(), Fail> {
    let at = cx.at();
    let mut got: Vec<String> = Vec::new();
    let (mut fresh, mut failed) = (0, Vec::new());
    for (obs, layer) in OBS {
        for t in hr_slots(cx.now) {
            let tm = stamp(t);
            if layer == "obsday" && SKIP_DAY.contains(&&tm[8..]) {
                continue;
            }
            if gridstore::has(cx.st, layer, &tm) {
                got.push(tm);
                break;
            }
            match fetch_hr(cx, obs, &tm).await? {
                Hr::Failed(e) => {
                    failed.push(format!("{obs} {}: {e}", &tm[8..]));
                    break;
                }
                Hr::NotYet => continue, // 아직 없다 — 한 칸 물러선다
                Hr::Grid(full) => {
                    save_hr(cx, layer, &tm, &full)?;
                    got.push(tm);
                    fresh += 1;
                    break;
                }
            }
        }
    }
    let filled = if failed.is_empty() {
        backfill_hours(cx, &mut failed).await?
    } else {
        0
    };
    let (ta, ta_why) = ta_grid(cx).await?;
    gridstore::prune_obs(cx.st, &["obs15", "obs60", "obsday", TA_LAYER], cx.now);
    let ok = failed.is_empty();
    got.sort();
    got.dedup();
    let (stn_new, stn_failed) = stations_at(cx, &got, &at).await?;
    let mut msg = match got.last() {
        Some(g) => format!("500m {}:{}", &g[8..10], &g[10..12]),
        None => "500m 아직 없음".into(),
    };
    msg.push_str(&format!(" · 새로 {fresh}"));
    if filled > 0 {
        msg.push_str(&format!(" · 정각 메움 {filled}"));
    }
    if stn_new > 0 {
        msg.push_str(&format!(" · 관측소 {stn_new}"));
    }
    if let Some(t) = ta {
        msg.push_str(&format!(" · 기온 {}:{}", &t[8..10], &t[10..12]));
    }
    if let Some(e) = ta_why {
        msg.push_str(&format!(" · 기온 못 받음({e})"));
    }
    if !failed.is_empty() || !stn_failed.is_empty() {
        let all: Vec<String> = failed.iter().chain(&stn_failed).cloned().collect();
        msg.push_str(&format!(" · 실패 {}", all.join("; ")));
    }
    cx.st.log_collect("grid", ok, &at, &msg)?;
    Ok(())
}

/// grid_rain.odam_slots — 5분 물러선 10분 칸과 그 앞 칸
pub fn odam_slots(now: NaiveDateTime) -> [NaiveDateTime; 2] {
    let t = (now - Duration::minutes(5))
        .with_second(0)
        .and_then(|t| t.with_nanosecond(0))
        .expect("분");
    let t = t - Duration::minutes(i64::from(t.minute() % 10));
    [t, t - Duration::minutes(10)]
}

fn minute_key(tm: &str) -> String {
    format!(
        "{}-{}-{} {}:{}",
        &tm[..4],
        &tm[4..6],
        &tm[6..8],
        &tm[8..10],
        &tm[10..12]
    )
}

/// grid_rain.stations_at — 격자 시각마다 매분자료를 한 번씩(이미 ok 가 있으면 건너뛴다). 실패는 글로만.
pub async fn stations_at(
    cx: &Ctx<'_>,
    tms: &[String],
    at: &str,
) -> Result<(usize, Vec<String>), Fail> {
    let mut tms = tms.to_vec();
    tms.sort();
    tms.dedup();
    let (mut fresh, mut failed) = (0, Vec::new());
    for tm in &tms {
        let key = minute_key(tm);
        if rain::have_minute(cx, &key)? {
            continue;
        }
        let t = NaiveDateTime::parse_from_str(tm, "%Y%m%d%H%M")
            .map_err(|_| Fail::Unsupported("격자 시각을 못 읽었다"))?;
        match rain::fetch_minute(cx, t).await {
            Err(e) => failed.push(format!("관측소 {}: {e}", &tm[8..])),
            Ok(rows) => {
                if !rows.is_empty() {
                    rain::store_minute(cx, &key, &rows, at)?;
                    fresh += 1;
                }
            }
        }
    }
    Ok((fresh, failed))
}

/// grid_rain.collect_odam — 동네예보 실황 RN1 5km, 가장 최근 발표분 하나
pub async fn collect_odam(cx: &Ctx<'_>) -> Result<(), Fail> {
    let at = cx.at();
    let (mut got, mut failed): (Option<String>, Vec<String>) = (None, Vec::new());
    for t in odam_slots(cx.now) {
        let tm = t.format("%Y%m%d%H%M").to_string();
        let hh = &tm[8..];
        if gridstore::has(cx.st, "odam", &tm) {
            got = Some(tm);
            break;
        }
        let text = match cx
            .kma
            .fetch_text(
                cx.st,
                "/api/typ01/cgi-bin/url/nph-dfs_odam_grd",
                &[("tmfc", tm.clone()), ("vars", "RN1".into())],
                false,
            )
            .await
        {
            Ok(t) => t,
            Err(e) => {
                failed.push(format!("{hh}: {e}"));
                break;
            }
        };
        let vals = gridstore::parse_grid(&text);
        if vals.is_empty() {
            if text.contains("file_read") {
                continue; // 아직 없다
            }
            failed.push(format!("{hh}: {}", py::head(py::strip(&text), 60)));
            break;
        }
        let arr = match gridstore::crop_dfs(&vals) {
            Ok(a) => a,
            Err(e) => {
                failed.push(format!("{hh}: {e}"));
                break;
            }
        };
        gridstore::save(cx.st, "odam", &tm, &arr).map_err(|e| Fail::Io(e.to_string()))?;
        got = Some(tm);
        break;
    }
    gridstore::prune_obs(cx.st, &["odam"], cx.now);
    let tms: Vec<String> = got.iter().cloned().collect();
    let (_, stn_failed) = stations_at(cx, &tms, &at).await?;
    let mut msg = match &got {
        Some(g) => format!("실황 {}:{}", &g[8..10], &g[10..12]),
        None => "실황 아직 없음".into(),
    };
    if !failed.is_empty() || !stn_failed.is_empty() {
        let all: Vec<String> = failed.iter().chain(&stn_failed).cloned().collect();
        msg.push_str(&format!(" · 실패 {}", all.join("; ")));
    }
    cx.st.log_collect("odam", failed.is_empty(), &at, &msg)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_step_back_five() {
        let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M").expect("시각");
        assert_eq!(
            odam_slots(t("202612031437")),
            [t("202612031430"), t("202612031420")]
        );
        assert_eq!(
            odam_slots(t("202612040004")),
            [t("202612032350"), t("202612032340")]
        );
        assert_eq!(minute_key("202612031430"), "2026-12-03 14:30");
        assert_eq!(
            hr_slots(t("202612031437")),
            [t("202612031430"), t("202612031420")]
        );
        assert_eq!(
            hr_slots(t("202612040005")),
            [t("202612032350"), t("202612032340")]
        );
    }

    #[tokio::test]
    async fn 기온은_30분마다_한_장() {
        let b = crate::testkit::Bench::new(|_| Some("# 자료 없음\n".into())).await;
        let asked = |b: &crate::testkit::Bench| {
            b.asked("obs=ta")
                .iter()
                .map(|u| u.split("tm=").nth(1).expect("tm")[..12].to_owned())
                .collect::<Vec<_>>()
        };
        // 14:37 → 14:30, 아직 없으면 14:00. 둘 다 없으면 실패도 아니다
        assert_eq!(
            ta_grid(&b.at("202612271437")).await.expect("받기"),
            (None, None)
        );
        assert_eq!(asked(&b), ["202612271430", "202612271400"]);
        // 앞 장이 있으면 그것 — 새 장만 묻는다
        gridstore::save(&b.st, TA_LAYER, "202612271400", &[97.5]).expect("저장");
        let got = ta_grid(&b.at("202612271437")).await.expect("받기");
        assert_eq!(got, (Some("202612271400".into()), None));
        assert_eq!(asked(&b), ["202612271430"]);
        gridstore::save(&b.st, TA_LAYER, "202612271430", &[97.5]).expect("저장");
        ta_grid(&b.at("202612271457")).await.expect("받기");
        assert!(asked(&b).is_empty(), "받은 것은 다시 묻지 않는다");
    }

    #[test]
    fn 기온_저장_꼴() {
        let n = nc::N * nc::N;
        let mut a = vec![-9.7; n];
        a[754 * nc::N + 1121] = f64::NAN; // 경남 상자의 첫 칸
        let s = ta_store(&a).expect("저장할 값");
        assert!(s[0].is_nan());
        assert_eq!(gridstore::encode(&s[..2]), [255, 255, 0x87, 0x03]); // 결측 · 903 = (−9.7 + 100) × 10
        assert!(ta_store(&vec![f64::NAN; n]).is_err());
        assert!(
            ta_store(&vec![273.1; n]).is_err(),
            "절대온도로 바뀌면 그리지 않는다"
        );
    }

    /// 5일 안의 빈 정각을 최근 것부터 — 한 바퀴에 여섯 번까지, 오래된 '없음'은 한 시간에 한 번만
    #[tokio::test]
    async fn 메움은_묻는_수를_묶는다() {
        let b = crate::testkit::Bench::new(|_| Some("# 자료 없음\n".into())).await;
        let top = crate::testkit::t("202612271400");
        let ago = |h: i64| stamp(top - Duration::hours(h));
        // 빈 정각 — 2시간 전 하나, 30시간 전부터 여덟, 119시간 전 하나. 120시간 전은 구간 밖
        let holes: Vec<i64> = std::iter::once(2).chain(30..38).chain([119, 120]).collect();
        for h in (0..=120).filter(|h| !holes.contains(h)) {
            gridstore::save(&b.st, "obs60", &ago(h), &[0.0]).expect("저장");
        }
        let round = async |now: &str| -> Vec<String> {
            let mut failed = Vec::new();
            let n = backfill_hours(&b.at(now), &mut failed).await.expect("메움");
            assert!(n == 0 && failed.is_empty(), "{failed:?}");
            b.asked("rn_60m")
                .iter()
                .map(|u| u.split("tm=").nth(1).expect("tm")[..12].to_owned())
                .collect()
        };
        let want = |hs: &[i64]| hs.iter().map(|h| ago(*h)).collect::<Vec<_>>();
        assert_eq!(
            round("202612271407").await,
            want(&[2, 30, 31, 32, 33, 34]),
            "최근 것부터 여섯"
        );
        // 물어본 옛것은 건너뛰어 더 옛것에 차례가 간다. 6시간 안의 것은 다시 묻는다
        assert_eq!(
            round("202612271417").await,
            want(&[2, 35, 36, 37, 119]),
            "구간은 119시간 전까지"
        );
        assert_eq!(round("202612271427").await, want(&[2]));
        // 시(時)가 바뀌면 한 번씩 더(정각은 아직 14시 — 6분 물러선다)
        assert_eq!(round("202612271503").await.len(), 6);
        // 빈 정각이 없으면 묻지 않는다
        for h in holes {
            gridstore::save(&b.st, "obs60", &ago(h), &[0.0]).expect("저장");
        }
        assert!(round("202612271427").await.is_empty());
    }

    #[test]
    fn strptime_like_python() {
        // 파이썬 3.13 datetime.strptime(s, "%Y%m%d%H" if len(s) == 10 else "%Y%m%d") 로 잰 것
        let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M").expect("시각");
        assert_eq!(start_of("20261305"), None); // unconverted data remains: 5
        assert_eq!(start_of("2026120"), Some(t("202601200000")));
        assert_eq!(start_of("20261131"), None); // day is out of range
        assert_eq!(start_of("00001203"), None); // year 0
        assert_eq!(start_of("2026123"), Some(t("202612030000")));
        assert_eq!(start_of("2026120324"), None);
        assert_eq!(start_of("2026120318"), Some(t("202612031800")));
        assert_eq!(start_of("2026121"), Some(t("202612010000")));
        assert_eq!(start_of("20240229"), Some(t("202402290000")));
        assert_eq!(start_of("2026120a"), None);
    }

    #[test]
    fn span_like_gridview() {
        let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M").expect("시각");
        let end = t("202612031400");
        assert_eq!(span_hours(None, end, 12), 12);
        assert_eq!(span_hours(None, end, 0), 1);
        assert_eq!(span_hours(None, end, 1000), 192);
        assert_eq!(span_hours(Some(&Since::Today), end, 12), 14);
        assert_eq!(span_hours(Some(&Since::Yesterday), end, 12), 38);
        assert_eq!(span_hours(Some(&Since::Today), t("202612030000"), 12), 1);
        let d = |s: &str| Since::Date(t(s));
        assert_eq!(span_hours(Some(&d("202611250000")), end, 12), 192);
        assert_eq!(span_hours(Some(&d("202612021800")), end, 12), 20);
        assert_eq!(span_hours(Some(&d("202612051800")), end, 12), 1);
    }
}
