//! 재난안전데이터 — 산사태 예보 · 예측 · 위험저수지. 파이썬 판 app/safety.py(run 의 fcst · pred · res 갈래 · status)와
//! `GET /api/safety` · `PUT /api/settings/slide`(+ GN_WRITE=1).
//!
//! **기본은 꺼짐, 켜는 것은 갈아타기 때만.** 포털 API 마다 **하루 1000건**(파이썬 판 950에서 멈춤)이고 호출 수를 DB 설정
//! `sd_calls_{fcst,pred,res}` 로 센다. 두 판이 나란히 부르면 같은 키의 한도를 두 배로 깎고, 같은 열쇠를 잠금 없이 고쳐
//! 수가 빠진다. 그래서 `GN_SAFETY=1` 은 `GN_SAFETY_CUTOVER=1` · `GN_WRITE=1` 이 같이 있어야 뜬다(PORTING.md '산사태 · 저수지').
//! - `GN_SAFETY_URL` — 포털 앞(`…/V2/api/` 꼴, 끝 `/` 까지). loopback 만, 진짜는 `GN_SAFETY_LIVE=1` 과 글자 그대로의 [`LIVE_URL`].
//! - 키(환경변수로만, 하나 이상): `GN_SAFETY_FCST_KEY`(SD_SLIDE_FCST_KEY) · `GN_SAFETY_PRED_KEY`(SD_SLIDE_PRED_KEY) ·
//!   `GN_SAFETY_RES_KEY`(SD_RESERVOIR_KEY).
//! - 침수흔적도(flood)는 여기서 받지 않는다 — 파이썬 판(SD_FLOODMAP_KEY 를 남겨 둔 경우) 또는 gn-collect `safety_flood`.
//!   `calls.flood` · `flood`(파일 있음)은 DB · 파일을 읽어 그대로. `keys.flood` 는 거짓 — 다른 곳이 받고 있으면
//!   `GN_SAFETY_FLOOD=1` 로 참(화면이 '키가 없다' 대신 다각형 수를 보인다), `at.flood` 는 파일 수정 시각(갓 켠 파이썬 판의 `_due` 와 같다).

use std::{
    net::SocketAddr,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

use anyhow::bail;
use axum::{
    extract::{ConnectInfo, Request, State},
    http::header,
    response::{IntoResponse, Response},
};
use chrono::{NaiveDateTime, TimeDelta};

use crate::{
    AppState,
    cpyjson::{Val, obj},
    db::Db,
    live::{self, dget, hashable, py_eq, py_float, str_or_blank, unsupported},
    ported, proxy, py,
    tide::{finite, strptime},
    write::Out,
};

/// 진짜 포털 — 파이썬 판 safety.BASE. `GN_SAFETY_LIVE=1` 일 때 이 글자 그대로만.
pub const LIVE_URL: &str = "https://www.safetydata.go.kr/V2/api/";
const STOP_AT: i64 = 950;
const FCST_KEEP_H: f64 = 72.0;
const PRED_KEEP_H: f64 = 24.0;
/// (이름, API, 몇 분마다) — 파이썬 판 SETS 차례(flood 는 gn-collect)
const SETS: [(&str, &str, i64); 3] = [
    ("fcst", "DSSP-IF-00734", 10),
    ("pred", "DSSP-IF-00735", 30),
    ("res", "DSSP-IF-20592", 30),
];
const ALL: [&str; 4] = ["fcst", "pred", "res", "flood"];
const RES_LV: [&str; 6] = ["", "관심", "주의", "경계", "심각", "대피"];
const SGG: [(&str, &str); 18] = [
    ("4812", "창원"),
    ("48170", "진주"),
    ("48220", "통영"),
    ("48240", "사천"),
    ("48250", "김해"),
    ("48270", "밀양"),
    ("48310", "거제"),
    ("48330", "양산"),
    ("48720", "의령"),
    ("48730", "함안"),
    ("48740", "창녕"),
    ("48820", "고성"),
    ("48840", "남해"),
    ("48850", "하동"),
    ("48860", "산청"),
    ("48870", "함양"),
    ("48880", "거창"),
    ("48890", "합천"),
];
const CN_NOTE: &str = "* 계측기 고장 등에 의한 오측이 발생할수도 있으니 참고하시기 바랍니다.";
/// 파이썬 판 스케줄러 — 켠 지 40초 뒤 첫 수집, 10분마다
const FIRST: u64 = 40;
const EVERY: u64 = 600;

pub static SWITCH: OnceLock<Arc<Safety>> = OnceLock::new();

/// 파이썬 판 `_LIVE`
struct Live {
    /// 이름 → 마지막 성공 시각(isoformat 초) — dict 차례 그대로
    at: Vec<(String, String)>,
    err: Vec<(String, String)>,
    fcst: Vec<Val>,
    pred: Vec<Val>,
    res: Vec<Val>,
}

pub struct Safety {
    url: String,
    /// fcst · pred · res 차례
    keys: [Option<String>; 3],
    /// 침수흔적도를 다른 곳(파이썬 판 · gn-collect)이 받는다(GN_SAFETY_FLOOD=1)
    flood_elsewhere: bool,
    verify: bool,
    every: Option<u64>,
    db: Db,
    run: tokio::sync::Mutex<()>,
    state: Mutex<Live>,
}

fn set(v: &mut Vec<(String, String)>, k: &str, x: String) {
    match v.iter_mut().find(|(a, _)| a == k) {
        Some(slot) => slot.1 = x,
        None => v.push((k.to_owned(), x)),
    }
}

fn pop(v: &mut Vec<(String, String)>, k: &str) {
    v.retain(|(a, _)| a != k);
}

impl Safety {
    pub fn new(
        get: &impl Fn(&str) -> Option<String>,
        db: Option<Db>,
        writes: bool,
    ) -> anyhow::Result<Option<Self>> {
        let Some(c) = live::conf(get, "SAFETY", LIVE_URL, db.is_some())? else {
            return Ok(None);
        };
        if !c.cutover || !writes {
            bail!(
                "GN_SAFETY=1 은 갈아타기 전용 — GN_SAFETY_CUTOVER=1 과 GN_WRITE=1 이 같이 있어야 한다(하루 1000건 한도를 DB sd_calls_* 로 파이썬 판과 같이 센다). \
                 파이썬 판 산사태 · 저수지(SD_SLIDE_FCST_KEY · SD_SLIDE_PRED_KEY · SD_RESERVOIR_KEY)를 먼저 끈다 — PORTING.md '산사태 · 저수지'"
            );
        }
        let keys = [
            live::key(get, "GN_SAFETY_FCST_KEY")?,
            live::key(get, "GN_SAFETY_PRED_KEY")?,
            live::key(get, "GN_SAFETY_RES_KEY")?,
        ];
        if keys.iter().all(Option::is_none) {
            bail!(
                "GN_SAFETY=1 인데 키(GN_SAFETY_FCST_KEY · _PRED_KEY · _RES_KEY)가 하나도 없다 — 키 파일은 읽지 않는다"
            );
        }
        let Some(db) = db else {
            bail!("GN_SAFETY=1 인데 GN_STATE 가 없다")
        };
        Ok(Some(Self {
            url: c.url,
            keys,
            // 다른 곳이 받는다 — 또는 이 서버가 받는다(GN_SAFETY_FLOOD_KEY — flood.rs)
            flood_elsewhere: get("GN_SAFETY_FLOOD").as_deref() == Some("1")
                || crate::flood::wanted(get),
            verify: c.verify,
            every: c.every,
            db,
            run: tokio::sync::Mutex::new(()),
            state: Mutex::new(Live {
                at: Vec::new(),
                err: Vec::new(),
                fcst: Vec::new(),
                pred: Vec::new(),
                res: Vec::new(),
            }),
        }))
    }

    pub fn start(self: &Arc<Self>) {
        let every = self.every.unwrap_or(EVERY);
        if every == 0 {
            tracing::warn!(
                "산사태 · 저수지 스케줄러 끔(GN_SAFETY_EVERY=0) — 시험 문 · 설정 바꾸기로만"
            );
            return;
        }
        let r = self.clone();
        live::schedule(
            "safety",
            self.db.clone(),
            FIRST.min(every),
            every,
            move || {
                let r = r.clone();
                async move { r.run().await }
            },
        );
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Live> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 파이썬 판 safety.run — 키가 있고 때가 된 것만. 산사태 둘은 특보 · '늘 받기' 때만.
    pub async fn run(&self) {
        let _one = self.run.lock().await;
        self.run_locked().await;
    }

    async fn run_locked(&self) {
        let now = live::now();
        let db = self.db.clone();
        let slide = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<i64>> {
            Ok(slide_now(&db.open()?, now)?.map(|(_, every)| every))
        })
        .await;
        let slide = match slide {
            Ok(Ok(s)) => s,
            // 파이썬 판 run 은 slide_why() 예외로 통째로 끝난다 — 아무것도 바꾸지 않는다
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "산사태 · 저수지 — 파이썬 판이 예외를 낼 꼴이라 건너뛴다");
                return;
            }
            Err(_) => return,
        };
        let cli = match live::client(60, self.verify) {
            Ok(c) => c,
            Err(e) => {
                tracing::error!("산사태 · 저수지 — {e}");
                return;
            }
        };
        for (i, (name, api, every)) in SETS.iter().enumerate() {
            let Some(key) = &self.keys[i] else { continue };
            let every = match (*name, slide) {
                ("res", _) => *every,
                (_, Some(slow)) => slow.max(*every),
                (_, None) => continue,
            };
            if !self.due(name, every, now) {
                continue;
            }
            match self
                .pages(&cli, name, api, key, now)
                .await
                .and_then(|rows| match *name {
                    "fcst" => parse_fcst(&rows, now),
                    "pred" => parse_pred(&rows, now),
                    _ => parse_res(&rows, live::now()),
                }) {
                Ok(v) => {
                    let mut l = self.lock();
                    match *name {
                        "fcst" => l.fcst = v,
                        "pred" => l.pred = v,
                        _ => l.res = v,
                    }
                    set(&mut l.at, name, live::iso(now));
                    pop(&mut l.err, name);
                }
                Err(e) => {
                    let err = live::err_text(&e, key, 160);
                    tracing::warn!(name, err = %err, "safetydata 실패");
                    set(&mut self.lock().err, name, err);
                }
            }
        }
    }

    /// 파이썬 판 `_due` — 마지막 성공에서 (주기 − 1)분이 지났나.
    fn due(&self, name: &str, every: i64, now: NaiveDateTime) -> bool {
        let l = self.lock();
        let Some((_, at)) = l.at.iter().find(|(k, _)| k == name) else {
            return true;
        };
        match NaiveDateTime::parse_from_str(at, "%Y-%m-%dT%H:%M:%S") {
            Ok(t) => now - t >= TimeDelta::minutes(every - 1),
            Err(_) => true,
        }
    }

    /// 파이썬 판 `_pages` — 1000행씩 전체 쪽. 쪽마다 호출 수를 먼저 올린다(하루 950에서 멈춤).
    async fn pages(
        &self,
        cli: &reqwest::Client,
        name: &str,
        api: &str,
        key: &str,
        now: NaiveDateTime,
    ) -> Result<Vec<Val>, String> {
        let ymd = now.format("%Y%m%d").to_string();
        let ck = format!("sd_calls_{name}");
        let mut out = Vec::new();
        let mut page: i64 = 1;
        let mut total: Option<i64> = None;
        while total.is_none_or(|t| (page - 1) * 1000 < t) {
            let (db, ck2, ymd2) = (self.db.clone(), ck.clone(), ymd.clone());
            let n = tokio::task::spawn_blocking(move || -> anyhow::Result<Result<i64, i64>> {
                let n = live::calls_int(&live::calls_raw(&db.open()?, &ck2, "ymd", &ymd2)?)?;
                if n >= STOP_AT {
                    return Ok(Err(n));
                }
                live::put_calls(&db.open_rw()?, &ck2, "ymd", &ymd2, n + 1)?;
                Ok(Ok(n))
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| unsupported(&e.to_string()))?;
            if let Err(n) = n {
                return Err(format!("오늘 {n}건 — 내일까지 멈춤"));
            }
            let q = live::query(&[
                ("serviceKey", key),
                ("returnType", "json"),
                ("numOfRows", "1000"),
                ("pageNo", &page.to_string()),
            ]);
            let j = live::get_json(cli, &format!("{}{api}?{q}", self.url))
                .await
                .map_err(live::Fetch::text)?;
            let h = match dget(&j, "header")? {
                Some(h) if h.truthy() => Some(h),
                _ => None,
            };
            let field = |k: &str| -> Result<Option<Val>, String> {
                match h {
                    Some(h) => Ok(dget(h, k)?.cloned()),
                    None => Ok(None),
                }
            };
            let code = field("resultCode")?;
            if !code
                .as_ref()
                .is_some_and(|c| py_eq(c, &Val::Str("00".into())))
            {
                let msg = match field("errorMsg")? {
                    Some(m) if m.truthy() => Some(m),
                    _ => field("resultMsg")?,
                };
                let s = |v: Option<Val>| v.map_or("None".into(), |v| v.py_str());
                return Err(format!("{} {}", s(code), s(msg)));
            }
            match j.get("body") {
                Some(b) if !b.truthy() => {}
                None => {}
                Some(Val::List(v)) => out.extend(v.iter().cloned()),
                Some(Val::Obj(o)) => out.extend(o.iter().map(|(k, _)| Val::Str(k.clone()))),
                Some(Val::Str(s)) => out.extend(s.chars().map(|c| Val::Str(c.to_string()))),
                Some(v) => return Err(format!("'{}' object is not iterable", v.type_name())),
            }
            total = Some(py_int(j.get("totalCount").filter(|v| v.truthy()))?);
            page += 1;
        }
        Ok(out)
    }

    /// 파이썬 판 safety.status(). 파이썬 판이 예외를 낼 꼴이면 Err(넘긴다).
    pub fn status(&self, con: &rusqlite::Connection) -> anyhow::Result<Val> {
        let keys: Vec<(String, Val)> = ALL
            .iter()
            .enumerate()
            .map(|(i, n)| {
                (
                    (*n).to_owned(),
                    Val::Bool(
                        self.keys.get(i).is_some_and(Option::is_some)
                            || (*n == "flood" && self.flood_elsewhere),
                    ),
                )
            })
            .collect();
        let on = keys.iter().any(|(_, v)| v.truthy());
        let mode = live::slide_mode(con)?;
        let now = live::now();
        let why = slide_now(con, now)?.map(|(why, _)| why);
        let ymd = now.format("%Y%m%d").to_string();
        let mut calls = Vec::new();
        for n in ALL {
            calls.push((
                n.to_owned(),
                live::calls_raw(con, &format!("sd_calls_{n}"), "ymd", &ymd)?,
            ));
        }
        let file = self.db.state.join("cache").join("safety_flood.json");
        let flood = file.exists();
        let flood_at = if self.flood_elsewhere {
            mtime_iso(&file)
        } else {
            None
        };
        let l = self.lock();
        let mut at = l.at.clone();
        if let Some(t) = flood_at {
            at.push(("flood".into(), t));
        }
        let d = |v: &[(String, String)]| {
            Val::Obj(
                v.iter()
                    .map(|(k, x)| (k.clone(), Val::Str(x.clone())))
                    .collect(),
            )
        };
        Ok(obj([
            ("on", Val::Bool(on)),
            ("demo", Val::Bool(false)),
            ("keys", Val::Obj(keys)),
            ("at", d(&at)),
            ("err", d(&l.err)),
            (
                "slide",
                obj([
                    ("mode", Val::Str(mode.into())),
                    ("why", why.map_or(Val::Null, Val::Str)),
                ]),
            ),
            ("fcst", still(&l.fcst, FCST_KEEP_H, now)),
            ("pred", still(&l.pred, PRED_KEEP_H, now)),
            ("res", Val::List(l.res.clone())),
            ("calls", Val::Obj(calls)),
            ("flood", Val::Bool(flood)),
        ]))
    }

    /// `PUT /api/settings/slide` 의 처리기(쓰기 문을 지난 뒤) — None 이면 아무것도 쓰기 전에 파이썬 판으로 넘긴다.
    pub async fn put_slide(self: &Arc<Self>, mode: Option<String>) -> Option<Out> {
        let Some(m) = mode.filter(|m| m == "auto" || m == "on") else {
            return Some(crate::write::detail(400, "mode 는 auto · on"));
        };
        let _one = self.run.lock().await;
        // 쓰기 전에 — 쓴 뒤 파이썬 판이 예외를 낼 꼴(특보 스냅숏 · 호출 수)이면 넘긴다
        let me = self.clone();
        let m2 = m.clone();
        let why = tokio::task::spawn_blocking(move || -> anyhow::Result<bool> {
            let con = me.db.open()?;
            for n in ALL {
                live::calls_raw(&con, &format!("sd_calls_{n}"), "ymd", "")?;
            }
            let why = if m2 == "on" {
                true
            } else {
                live::slide_why_auto(&con)?.is_some()
            };
            live::put_setting(
                &me.db.open_rw()?,
                "sd_slide",
                &obj([("mode", Val::Str(m2))]),
            )?;
            Ok(why)
        })
        .await
        .ok()?;
        let why = match why {
            Ok(w) => w,
            Err(e) => {
                tracing::info!(error = %e, "산사태 받기 설정 — 파이썬 판으로 넘긴다");
                return None;
            }
        };
        if why {
            {
                let mut l = self.lock();
                pop(&mut l.at, "fcst");
                pop(&mut l.at, "pred");
            }
            self.run_locked().await;
        }
        let me = self.clone();
        let st = tokio::task::spawn_blocking(move || me.status(&me.db.open()?)).await;
        Some(match st {
            Ok(Ok(v)) if finite(&v) => crate::write::Out::Sec(
                ([(header::CONTENT_TYPE, "application/json")], v.dumps()).into_response(),
            ),
            _ => crate::write::internal(),
        })
    }
}

/// `datetime.fromtimestamp(path.stat().st_mtime).isoformat()` — st_mtime 은 실수(초 + 나노초 × 1e-9),
/// fromtimestamp 는 마이크로초로 반올림(짝수 쪽). 없으면 None.
fn mtime_iso(path: &std::path::Path) -> Option<String> {
    let d = std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    let t = d.as_secs() as f64 + f64::from(d.subsec_nanos()) * 1e-9;
    let (mut sec, frac) = (t.trunc() as i64, t.fract());
    let mut us = (frac * 1e6).round_ties_even() as i64;
    if us >= 1_000_000 {
        sec += 1;
        us -= 1_000_000;
    }
    let dt = chrono::DateTime::from_timestamp(sec, 0)?
        .with_timezone(&chrono::Local)
        .naive_local();
    let base = dt.format("%Y-%m-%dT%H:%M:%S").to_string();
    Some(if us == 0 {
        base
    } else {
        format!("{base}.{us:06}")
    })
}

/// `int(x or 0)` — 파이썬 판 totalCount
fn py_int(v: Option<&Val>) -> Result<i64, String> {
    match v {
        None => Ok(0),
        Some(Val::Int(s)) => s
            .parse()
            .map_err(|_| unsupported("totalCount 가 i64 를 넘는다")),
        Some(Val::Bool(b)) => Ok(i64::from(*b)),
        Some(Val::Float(f)) => {
            if f.is_nan() {
                Err("cannot convert float NaN to integer".into())
            } else if f.is_infinite() {
                Err("cannot convert float infinity to integer".into())
            } else {
                Ok(f.trunc() as i64)
            }
        }
        Some(Val::Str(s)) => py::int_str(s).ok_or_else(|| {
            if s.is_ascii() {
                format!(
                    "invalid literal for int() with base 10: {}",
                    py::str_repr(s)
                )
            } else {
                unsupported("totalCount 글에 ASCII 밖 글자")
            }
        }),
        Some(v) => Err(format!(
            "int() argument must be a string, a bytes-like object or a real number, not '{}'",
            v.type_name()
        )),
    }
}

/// 파이썬 판 safety.sigun_of — '경상남도 창원시 의창구' → '창원'
fn sigun_of(addr: Option<&Val>) -> Result<Option<String>, String> {
    let a = str_or_blank(addr)?;
    let p = py::split_ws(&a);
    if p.first() == Some(&"경상남도") && p.len() > 1 {
        let w = p[1];
        if let Some(last) = w.chars().last()
            && (last == '시' || last == '군')
        {
            // `p[1][:-1]` — '시' 한 글자면 빈 글(부르는 쪽 `if not sg` 가 거른다)
            let sg = &w[..w.len() - last.len_utf8()];
            return Ok((!sg.is_empty()).then(|| sg.to_owned()));
        }
    }
    Ok(None)
}

/// 파이썬 판 safety.sigun_of_code
fn sigun_of_code(code: Option<&Val>) -> Option<&'static str> {
    let c = match code {
        Some(v) if v.truthy() => v.py_str(),
        _ => String::new(),
    };
    let look = |n: usize| {
        SGG.iter()
            .find(|(k, _)| *k == py::head(&c, n))
            .map(|(_, v)| *v)
    };
    look(4).or_else(|| look(5))
}

fn age_h(now: NaiveDateTime, t: NaiveDateTime) -> f64 {
    live::secs(now, t) / 3600.0
}

/// 산사태 둘을 지금 받는 까닭과 몇 분마다 — 특보 · '늘 받기' 때는 제 주기(0), 특보가 풀린 뒤 48시간과
/// 특보를 오래 확인하지 못한 동안([`live::alert_late`])은 한 시간마다, 그 밖에는 받지 않는다(None)
fn slide_now(
    con: &rusqlite::Connection,
    now: NaiveDateTime,
) -> anyhow::Result<Option<(String, i64)>> {
    if live::slide_mode(con)? == "on" {
        return Ok(live::slide_why(con)?.map(|w| (w, 0)));
    }
    let late = live::alert_late(con, now);
    let got = match live::slide_why(con)? {
        Some(w) => Some((w, 0)),
        None => slide_after(con, now).map(|w| (w, live::SLIDE_AFTER_EVERY)),
    };
    Ok(match (got, late) {
        (Some((w, n)), Some(l)) => Some((format!("{w}({l})"), n)),
        (None, Some(l)) => Some((
            format!("{l} · 받을 때인지 몰라 한 시간마다"),
            live::SLIDE_AFTER_EVERY,
        )),
        (got, None) => got,
    })
}

/// 특보가 풀린 지 48시간 안인가([`live::slide_after`]) — 못 읽으면 아닌 것으로(받는 까닭 하나 더일 뿐이다)
fn slide_after(con: &rusqlite::Connection, now: NaiveDateTime) -> Option<String> {
    live::slide_after(con, now).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "지난 특보를 읽지 못했다 — 산사태를 더 받지 않는다");
        None
    })
}

/// 내줄 때 `on`(발령 중 · 하루 안 분석)을 발표 시각으로 다시 센다 — 받을 때 정한 것만 두면 받기를 멈춘 뒤 며칠이 지나도 '발령 중'이었다
fn still(rows: &[Val], keep_h: f64, now: NaiveDateTime) -> Val {
    let one = |r: &Val| {
        let mut r = r.clone();
        let old = match r.get("at") {
            Some(Val::Str(at)) => live::strptime_dash(at).is_some_and(|t| age_h(now, t) > keep_h),
            _ => false,
        };
        if old
            && let Val::Obj(o) = &mut r
            && let Some((_, v)) = o.iter_mut().find(|(k, _)| k == "on")
        {
            *v = Val::Bool(false);
        }
        r
    };
    Val::List(rows.iter().map(one).collect())
}

/// 비교에 쓰는 글 — `x.get(k) or ""` 가 글이 아니면(파이썬 판 TypeError) Err
fn cmp_str(x: &Val, k: &str) -> Result<String, String> {
    str_or_blank(dget(x, k)?)
}

/// 파이썬 판 safety.parse_fcst — 시군 · 종류마다 마지막 기록. on = 발령 중(72시간 안).
fn parse_fcst(rows: &[Val], now: NaiveDateTime) -> Result<Vec<Val>, String> {
    let mut last: Vec<((String, Val), Val)> = Vec::new();
    for x in rows {
        let Some(sg) = sigun_of(dget(x, "OCRN_FRCST_APNT_INST_NM")?)? else {
            continue;
        };
        let kind = x.get("FRCST_APNT_KND_CD_NM").cloned().unwrap_or(Val::Null);
        hashable(&kind)?;
        let dt = cmp_str(x, "FRCST_APNT_DT")?;
        match last
            .iter_mut()
            .find(|((s, k), _)| *s == sg && py_eq(k, &kind))
        {
            None => last.push(((sg, kind), x.clone())),
            Some(slot) => {
                if dt > cmp_str(&slot.1, "FRCST_APNT_DT")? {
                    slot.1 = x.clone();
                }
            }
        }
    }
    let mut out: Vec<(bool, i64, String, Val)> = Vec::new();
    for ((sg, kind), x) in last {
        let at = cmp_str(&x, "FRCST_APNT_DT")?;
        let at16 = py::head(&at, 16).to_owned();
        let Some(t) = live::strptime_dash(&at16) else {
            continue;
        };
        let age = age_h(now, t);
        let lv: i64 = if matches!(&kind, Val::Str(k) if k == "경보") {
            2
        } else {
            1
        };
        let stts = x.get("FRCST_APNT_STTS").cloned().unwrap_or(Val::Null);
        let on = matches!(&stts, Val::Str(s) if s == "발령") && age <= FCST_KEEP_H;
        out.push((
            on,
            lv,
            at16.clone(),
            obj([
                ("sigun", Val::Str(sg)),
                ("kind", kind),
                ("lv", Val::Int(lv.to_string())),
                ("stts", stts),
                ("at", Val::Str(at16)),
                ("on", Val::Bool(on)),
            ]),
        ));
    }
    // sorted(key=(not on, -lv, at))
    out.sort_by(|a, b| (!a.0, -a.1, &a.2).cmp(&(!b.0, -b.1, &b.2)));
    Ok(out.into_iter().map(|r| r.3).collect())
}

/// 파이썬 판 safety.parse_pred — 시군마다 가장 새 분석. on = 분석 하루 안 · 주의보 이상.
fn parse_pred(rows: &[Val], now: NaiveDateTime) -> Result<Vec<Val>, String> {
    let mut last: Vec<(String, Val)> = Vec::new();
    for x in rows {
        let Some(sg) = sigun_of(dget(x, "SGG_NM")?)? else {
            continue;
        };
        let dt = cmp_str(x, "PREDC_ANLS_DT")?;
        let prev = match last.iter().find(|(s, _)| *s == sg) {
            Some((_, p)) => cmp_str(p, "PREDC_ANLS_DT")?,
            None => String::new(),
        };
        if dt > prev {
            match last.iter_mut().find(|(s, _)| *s == sg) {
                Some(slot) => slot.1 = x.clone(),
                None => last.push((sg, x.clone())),
            }
        }
    }
    let mut out: Vec<(String, Val)> = Vec::new();
    for (sg, x) in last {
        let at = py::head(&cmp_str(&x, "PREDC_ANLS_DT")?, 16).to_owned();
        let nm = x.get("LNLD_FRCST_NM").cloned().unwrap_or(Val::Null);
        let Some(t) = live::strptime_dash(&at) else {
            continue;
        };
        let age = age_h(now, t);
        hashable(&nm)?;
        let lv = match &nm {
            Val::Str(s) if s == "주의보" => 1,
            Val::Str(s) if s == "경보" => 2,
            _ => 0,
        };
        let on = nm.truthy() && age <= PRED_KEEP_H;
        out.push((
            at.clone(),
            obj([
                ("sigun", Val::Str(sg)),
                (
                    "kind",
                    if nm.truthy() {
                        nm
                    } else {
                        Val::Str("없음".into())
                    },
                ),
                ("lv", Val::Int(lv.to_string())),
                ("at", Val::Str(at)),
                ("on", Val::Bool(on)),
            ]),
        ));
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(out.into_iter().map(|r| r.1).collect())
}

/// `int(x)` — Ok(None) 은 파이썬 판이 잡는 ValueError · TypeError
fn int_of(v: &Val) -> Result<Option<i64>, String> {
    Ok(match v {
        Val::Int(s) => Some(
            s.parse()
                .map_err(|_| unsupported("경보 코드가 i64 를 넘는다"))?,
        ),
        Val::Bool(b) => Some(i64::from(*b)),
        Val::Float(f) if f.is_nan() => None,
        Val::Float(f) if f.is_infinite() => {
            return Err("cannot convert float infinity to integer".into());
        }
        Val::Float(f) => Some(f.trunc() as i64),
        Val::Str(s) if !s.is_ascii() => return Err(unsupported("경보 코드 글에 ASCII 밖 글자")),
        Val::Str(s) => py::int_str(s),
        _ => None,
    })
}

/// 파이썬 튜플 `a > b`(글 둘) — 다른 첫 자리에서 견준다. 글이 아니면 TypeError(Err).
fn tuple_gt(a: &(Val, Val), b: &(Val, Val)) -> Result<bool, String> {
    for (x, y) in [(&a.0, &b.0), (&a.1, &b.1)] {
        if py_eq(x, y) {
            continue;
        }
        return match (x, y) {
            (Val::Str(x), Val::Str(y)) => Ok(x > y),
            _ => Err(unsupported("경보 시각이 글 아님")),
        };
    }
    Ok(false)
}

/// 파이썬 판 safety.parse_res — 계측기마다 마지막 경보 기록. on = 발령 중(72시간 안), old = 72시간 넘은 발령.
fn parse_res(rows: &[Val], now: NaiveDateTime) -> Result<Vec<Val>, String> {
    // ((시설, 계측기), (경보 시각, 고친 시각), 줄)
    type Last = ((Val, Val), (Val, Val), Val);
    let mut last: Vec<Last> = Vec::new();
    for x in rows {
        if sigun_of_code(dget(x, "MNG_INST_CD")?).is_none() {
            continue;
        }
        let k = (
            x.get("DST_RSK_DSTRCT_FCLTY_CD")
                .cloned()
                .unwrap_or(Val::Null),
            x.get("MEMENT_SENU").cloned().unwrap_or(Val::Null),
        );
        hashable(&k.0)?;
        hashable(&k.1)?;
        let or_blank = |f: &str| match x.get(f) {
            Some(v) if v.truthy() => v.clone(),
            _ => Val::Str(String::new()),
        };
        let key = (or_blank("WRN_APNT_DT"), or_blank("MDFCN_DT"));
        match last
            .iter_mut()
            .find(|(a, _, _)| py_eq(&a.0, &k.0) && py_eq(&a.1, &k.1))
        {
            None => last.push((k, key, x.clone())),
            Some(slot) => {
                if tuple_gt(&key, &slot.1)? {
                    slot.1 = key;
                    slot.2 = x.clone();
                }
            }
        }
    }
    let mut out: Vec<(bool, i64, String, Val)> = Vec::new();
    for (_, _, x) in last {
        let num = |k: &str| x.get(k).and_then(py_float);
        let (Some(lon), Some(lat)) = (
            x.get("LOT").map(|_| num("LOT")),
            x.get("LAT").map(|_| num("LAT")),
        ) else {
            continue;
        };
        let (Some(lon), Some(lat)) = (lon, lat) else {
            continue;
        };
        let wrn = match x.get("WRN_CD") {
            Some(v) if v.truthy() => v.clone(),
            _ => Val::Int("0".into()),
        };
        let Some(lv) = int_of(&wrn)? else { continue };
        let t = cmp_str(&x, "WRN_APNT_DT")?;
        let age = match strptime(py::head(&t, 12)) {
            Ok(at) => age_h(now, at),
            Err(_) => 0.0,
        };
        let raw = x.get("APNT_SE").map_or("None".into(), Val::py_str) == "1";
        let lvn = if 0 < lv && lv < RES_LV.len() as i64 {
            RES_LV[lv as usize].to_owned()
        } else {
            lv.to_string()
        };
        let at = if py::len(&t) >= 12 {
            format!(
                "{}-{}-{} {}:{}",
                py::slice(&t, 0, 4),
                py::slice(&t, 4, 6),
                py::slice(&t, 6, 8),
                py::slice(&t, 8, 10),
                py::slice(&t, 10, 12)
            )
        } else {
            t.clone()
        };
        let cn = str_or_blank(x.get("WRN_APNT_CN"))?.replace(CN_NOTE, "");
        let cn = py::head(py::strip(&cn), 200).to_owned();
        let on = raw && age <= FCST_KEEP_H;
        let name = match x.get("MEMENT_NM") {
            Some(v) if v.truthy() => v.clone(),
            _ => Val::Str(String::new()),
        };
        out.push((
            on,
            lv,
            at.clone(),
            obj([
                ("name", name),
                (
                    "sigun",
                    sigun_of_code(x.get("MNG_INST_CD")).map_or(Val::Null, |s| Val::Str(s.into())),
                ),
                ("lon", Val::Float(lon)),
                ("lat", Val::Float(lat)),
                ("lv", Val::Int(lv.to_string())),
                ("lvn", Val::Str(lvn)),
                ("on", Val::Bool(on)),
                ("old", Val::Bool(raw && age > FCST_KEEP_H)),
                (
                    "days",
                    Val::Int((live::floordiv(age, 24.0) as i64).to_string()),
                ),
                ("at", Val::Str(at)),
                ("cn", Val::Str(cn)),
            ]),
        ));
    }
    // sorted(key=(on, lv, at), reverse=True) — 같은 것은 들어온 차례
    out.sort_by(|a, b| (b.0, b.1, &b.2).cmp(&(a.0, a.1, &a.2)));
    Ok(out.into_iter().map(|r| r.3).collect())
}

// ── 경로 ────────────────────────────────────────────────────────────

/// `GET /api/safety` — 스위치가 켜졌을 때만 경로 표에 붙는다.
pub async fn handle(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let Some(s) = SWITCH.get().cloned() else {
        return proxy::send(&app.up, peer, req).await;
    };
    if !ported::allowed(&app, req.method().clone(), req.headers().clone()).await {
        return proxy::send(&app.up, peer, req).await;
    }
    let st = tokio::task::spawn_blocking(move || s.status(&s.db.open()?)).await;
    match st {
        Ok(Ok(v)) => live::respond(&v),
        Ok(Err(e)) => {
            tracing::info!(error = %e, "산사태 상태를 장담 못 해 파이썬 판으로 넘긴다");
            proxy::send(&app.up, peer, req).await
        }
        Err(_) => proxy::send(&app.up, peer, req).await,
    }
}

#[cfg(test)]
mod tests;
