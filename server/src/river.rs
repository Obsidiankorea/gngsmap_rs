//! 하천 수위 · 댐 · 보 — 파이썬 판 app/river.py(refresh · status)와 `GET /api/river`.
//!
//! **기본은 꺼짐.** `GN_RIVER=1`(정확히 이 글)일 때만 켜진다. 꺼져 있으면 `/api/river` 는 경로 표에 없어 파이썬 판으로 넘어가고,
//! 상황판단회의도 지금처럼 파이썬 판 `/api/river` 에 묻는다 — 바깥 요청 0 · 쓰기 0.
//!
//! 켜면 Rust 가 홍수통제소를 **따로** 부른다(파이썬 판도 그대로 — 호출이 두 배, 홍수통제소는 한도가 알려져 있지 않다).
//! - `GN_RIVER_URL` — loopback 만. 진짜 주소는 `GN_RIVER_LIVE=1` 과 글자 그대로의 [`LIVE_URL`].
//! - `GN_RIVER_KEY` — 파이썬 판 HRFCO_KEY. 주소 길에 들어가므로 영숫자 `-._~` 만.
//! - `GN_RIVER_CUTOVER=1`(+ `GN_WRITE=1`) — 파이썬 판도 쓰는 DB 설정 `river_fld` 와 `cache/river_info.json` 을 파이썬 판처럼 쓴다.
//!   없으면(기본) 둘 다 **Rust 메모리**에만 둔다(제원은 하루 한 번 받아 메모리에 · 홍수예보 기억은 처음에 DB 값을 읽고 그다음 메모리).
//! - 알림(`_notify` — 텔레그램 · DB `river_alert`)은 따로 `GN_RIVER_ALERT=1`(+ CUTOVER · 텔레그램 설정) 뒤에(`alert.rs`).
//! - `road`(ITS 상태)는 ITS 스위치가 켜졌으면 Rust 의 것, 꺼져 있으면 파이썬 판 `/api/river` 에 물어 그 `road` 를 붙인다.

use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

use anyhow::{Context, bail};
use axum::{
    extract::{ConnectInfo, Request, State},
    response::Response,
};
use chrono::{NaiveDateTime, TimeDelta, Timelike};

use crate::{
    AppState,
    cpyjson::{Val, obj},
    db::Db,
    gridnum::{hr_xy, round_n},
    live::{self, Fetch, content_rows, dget, f_of, fl, hashable, py_eq, str_or_blank, unsupported},
    ported, proxy, py,
    reports::loads_bytes,
    tide::{finite, strptime},
};

/// 진짜 홍수통제소 — 파이썬 판 river.BASE. `GN_RIVER_LIVE=1` 일 때 이 글자 그대로만.
pub const LIVE_URL: &str = "https://api.hrfco.go.kr";
const INFO_V: &str = "2";
const HIST_KEEP: usize = 40;
const STALE_MIN: f64 = 90.0;
const FLD_KEEP_H: i64 = 96;
const UP_WL: [&str; 2] = ["성하리", "일중리"];
/// 파이썬 판 스케줄러 — 켠 지 20초 뒤 첫 수집, 10분마다
const FIRST: u64 = 20;
const EVERY: u64 = 600;

pub static SWITCH: OnceLock<Arc<River>> = OnceLock::new();

/// 관측소 하나(제원 + 고른 결과) — 파이썬 판 `_st` 의 dict(파일에도 그대로 쓴다).
#[derive(Clone)]
struct Station {
    id: String,
    wl: bool,
    thr: Vec<Option<f64>>,
    obj: Val,
}

impl Station {
    /// 파일에서 읽은 dict — 파이썬 판이 셈할 수 없는 꼴은 Err.
    fn of(v: &Val) -> Result<Self, String> {
        let Val::Obj(_) = v else {
            return Err(unsupported("제원 줄이 dict 아님"));
        };
        let id = match v.get("id") {
            Some(Val::Str(s)) => s.clone(),
            None => return Err("'id'".into()),
            Some(_) => return Err(unsupported("관측소 코드가 글 아님")),
        };
        let wl = match v.get("kind") {
            Some(Val::Str(k)) => k == "wl",
            None => return Err("'kind'".into()),
            Some(_) => return Err(unsupported("kind 가 글 아님")),
        };
        let thr = if wl {
            match v.get("thr") {
                Some(Val::List(l)) => l
                    .iter()
                    .map(|t| match t {
                        Val::Null => Ok(None),
                        Val::Float(f) => Ok(Some(*f)),
                        _ => Err(unsupported("기준 수위가 실수 아님")),
                    })
                    .collect::<Result<_, _>>()?,
                None => return Err("'thr'".into()),
                Some(_) => return Err(unsupported("기준 수위가 목록 아님")),
            }
        } else {
            Vec::new()
        };
        Ok(Self {
            id,
            wl,
            thr,
            obj: v.clone(),
        })
    }
}

/// 파이썬 판 `_LIVE`
struct Live {
    at: Option<String>,
    err: Option<String>,
    rows: Vec<Val>,
    fld: Vec<Val>,
    nfld: usize,
}

/// 수집 사이에 남는 것 — 파이썬 판 `_HIST` · 제원 파일 · DB `river_fld`(갈아타기 전에는 메모리)
#[derive(Default)]
struct Mem {
    hist: HashMap<String, Vec<(String, f64)>>,
    /// (받은 시각(초까지), 고른 관측소) — 갈아타기 전 제원 파일 대신
    info: Option<(NaiveDateTime, Vec<Station>)>,
    /// 홍수예보 기억 — 갈아타기 전 DB `river_fld` 대신(처음 한 번은 DB 를 읽는다)
    fld: Option<Val>,
}

/// 켜졌을 때의 설정 · 메모리. 키가 들어 있어 `Debug` 를 붙이지 않는다.
pub struct River {
    /// 텔레그램 알림(GN_RIVER_ALERT=1) — 켰을 때만 Some
    alert: Option<Arc<crate::watch::Tg>>,
    url: String,
    key: String,
    verify: bool,
    every: Option<u64>,
    pub cutover: bool,
    db: Db,
    /// 한 번에 하나 — 수집 사이 기억도 여기
    run: tokio::sync::Mutex<Mem>,
    state: Mutex<Live>,
}

impl River {
    /// `GN_RIVER=1` 이 아니면 Ok(None). 켰는데 이상하면 Err(뜨지 않는다).
    pub fn new(
        get: &impl Fn(&str) -> Option<String>,
        db: Option<Db>,
        writes: bool,
    ) -> anyhow::Result<Option<Self>> {
        let Some(c) = live::conf(get, "RIVER", LIVE_URL, db.is_some())? else {
            return Ok(None);
        };
        let key = live::key(get, "GN_RIVER_KEY")?
            .context("GN_RIVER=1 인데 GN_RIVER_KEY 가 없다 — 키 파일은 읽지 않는다")?;
        if !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._~".contains(c))
        {
            bail!("GN_RIVER_KEY 는 영숫자와 -._~ 만(주소 길에 그대로 들어간다)");
        }
        if c.cutover && !writes {
            bail!(
                "GN_RIVER_CUTOVER=1 은 GN_WRITE=1 과 같이 — DB river_fld · cache/river_info.json 을 쓴다"
            );
        }
        let Some(db) = db else {
            bail!("GN_RIVER=1 인데 GN_STATE 가 없다")
        };
        let alert = match get("GN_RIVER_ALERT").as_deref() {
            Some("1") => {
                if !c.cutover {
                    bail!(
                        "GN_RIVER_ALERT=1 은 GN_RIVER_CUTOVER=1 과 같이 — DB river_alert 를 쓴다"
                    );
                }
                Some(crate::watch::tg_init(get)?.cloned().context(
                    "GN_RIVER_ALERT=1 인데 텔레그램(GN_TG_API · GN_TG_TOKEN · GN_TG_CHAT)이 없다",
                )?)
            }
            _ => None,
        };
        Ok(Some(Self {
            alert,
            url: c.url,
            key,
            verify: c.verify,
            every: c.every,
            cutover: c.cutover,
            db,
            run: tokio::sync::Mutex::new(Mem::default()),
            state: Mutex::new(Live {
                at: None,
                err: None,
                rows: Vec::new(),
                fld: Vec::new(),
                nfld: 0,
            }),
        }))
    }

    pub fn start(self: &Arc<Self>) {
        let every = self.every.unwrap_or(EVERY);
        if every == 0 {
            tracing::warn!(
                "하천 스케줄러 끔(GN_RIVER_EVERY=0) — /api/river 첫 요청 · 시험 문으로만"
            );
            return;
        }
        let r = self.clone();
        live::schedule(
            "river",
            self.db.clone(),
            FIRST.min(every),
            every,
            move || {
                let r = r.clone();
                async move { r.run().await }
            },
        );
    }

    /// 파이썬 판 river.run — 실패하면 이전 값을 두고 err 만(키를 가리고 160자).
    pub async fn run(&self) {
        let mut mem = self.run.lock().await;
        if let Err(e) = self.refresh(&mut mem).await {
            let err = live::err_text(&e, &self.key, 160);
            tracing::warn!(err = %err, "하천 수집 실패");
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .err = Some(err);
            return;
        }
        if let Some(tg) = &self.alert {
            let rows = self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .rows
                .clone();
            alert::notify(&self.db, tg, rows).await;
        }
    }

    async fn get(&self, cli: &reqwest::Client, path: &str) -> Result<Val, Fetch> {
        live::get_json(cli, &format!("{}/{}/{path}", self.url, self.key)).await
    }

    /// 파이썬 판 river.refresh — Err 는 파이썬 판 예외의 str.
    async fn refresh(&self, mem: &mut Mem) -> Result<(), String> {
        let cli = live::client(30, self.verify)?;
        let sts = self.infos(&cli, mem).await?;
        let mut rows_by: HashMap<String, Val> = HashMap::new();
        for (h, field) in [
            ("waterlevel", "wlobscd"),
            ("dam", "dmobscd"),
            ("bo", "boobscd"),
        ] {
            let body = self
                .get(&cli, &format!("{h}/list/10M.json"))
                .await
                .map_err(Fetch::text)?;
            for r in content_rows(&body) {
                let k = r.get(field).ok_or_else(|| format!("'{field}'"))?;
                hashable(k)?;
                // 글 아닌 열쇠(수 · None)는 글 코드와 맞을 일이 없다 — 파이썬 판도 dict 에 넣기만 한다
                if let Val::Str(s) = k {
                    rows_by.insert(s.clone(), r.clone());
                }
            }
        }
        // 발령이 없으면 990(자료 없음)이 온다 — httpx 오류 · JSON 오류는 빈 목록
        let fld = match self.get(&cli, "fldfct/list.json").await {
            Ok(b) => content_rows(&b),
            Err(_) => Vec::new(),
        };
        for s in &sts {
            if let Some(r) = rows_by.get(&s.id) {
                let ym = ymdhm(r)?;
                push(
                    &mut mem.hist,
                    &s.id,
                    ym,
                    f_of(r.get(if s.wl { "wl" } else { "tototf" })),
                );
            }
        }
        // 이미 높은 곳은 3시간 전부터 한 번 더 — 지점당 한 번, 많아야 8곳
        let mut warm = 0;
        for s in &sts {
            let Some(r) = rows_by.get(&s.id) else {
                continue;
            };
            if !s.wl || mem.hist.get(&s.id).map_or(0, Vec::len) > 6 || warm >= 8 {
                continue;
            }
            let wl = f_of(r.get("wl"));
            let (st, _) = stage(wl, &s.thr);
            if st >= 1 || near(&s.thr, wl) {
                warm += 1;
                let end = strptime(ymdhm(r)?)?;
                if !s
                    .id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-._~".contains(c))
                {
                    return Err(unsupported("관측소 코드에 주소 길에 못 넣는 글자"));
                }
                let path = format!(
                    "waterlevel/list/10M/{}/{}/{}.json",
                    s.id,
                    stamp(end - TimeDelta::hours(3)),
                    stamp(end)
                );
                if let Ok(b) = self.get(&cli, &path).await {
                    for h in content_rows(&b).iter().rev() {
                        let ym = ymdhm(h)?;
                        push(&mut mem.hist, &s.id, ym, f_of(h.get("wl")));
                    }
                }
            }
        }
        drop(cli);
        let clock = crate::clock::now();
        let mut rows: Vec<Val> = sts
            .iter()
            .map(|s| row(s, rows_by.get(&s.id), &mem.hist, clock))
            .collect::<Result<_, _>>()?;
        let wl_ids: HashSet<&str> = sts.iter().filter(|s| s.wl).map(|s| s.id.as_str()).collect();
        let old = self.fld_old(mem).await?;
        let now_fld = fld_state(&old, &fld, &wl_ids, live::now())?;
        if !py_eq(&now_fld, &old) && self.cutover {
            let (db, v) = (self.db.clone(), now_fld.clone());
            tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
                live::put_setting(&db.open_rw()?, "river_fld", &v)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        }
        mem.fld = Some(now_fld.clone());
        for o in &mut rows {
            if let (Some(Val::Str(id)), Val::Obj(items)) = (o.get("id").cloned(), &mut *o)
                && let Some(fc) = now_fld.get(&id)
            {
                items.push(("fc".into(), fc.clone()));
            }
        }
        let ids: HashSet<&str> = sts.iter().map(|s| s.id.as_str()).collect();
        let mut names: Vec<Val> = Vec::new();
        for s in &sts {
            let n = s.obj.get("name").cloned().unwrap_or(Val::Null);
            hashable(&n)?;
            names.push(n);
        }
        let mut mine = Vec::new();
        for f in &fld {
            let l = low(f);
            let by_id = match l.get("sttnm") {
                Some(v) => {
                    hashable(v)?;
                    matches!(v, Val::Str(s) if ids.contains(s.as_str()))
                }
                None => false,
            };
            let hit = by_id
                || {
                    let o = l.get("obsnm").cloned().unwrap_or(Val::Null);
                    hashable(&o)?;
                    names.iter().any(|n| py_eq(n, &o))
                }
                || l.get("rvrnm")
                    .map_or(String::new(), Val::py_str)
                    .contains("낙동");
            if hit {
                let either = |a: &str, b: &str| -> Val {
                    match f.get(a) {
                        Some(v) if v.truthy() => v.clone(),
                        _ => f.get(b).cloned().unwrap_or(Val::Null),
                    }
                };
                mine.push(obj([
                    ("kind", either("KIND", "kind")),
                    ("obs", either("OBSNM", "obsnm")),
                    ("river", either("RVRNM", "rvrnm")),
                    ("at", either("ANCDT", "ancdt")),
                    ("no", either("NO", "no")),
                    ("area", either("WRNARANM", "wrnaranm")),
                    ("cur", either("STTCURHGT", "sttcurhgt")),
                    ("eta", either("FCTDT", "fctdt")),
                ]));
            }
        }
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        *st = Live {
            at: Some(live::iso(live::now())),
            err: None,
            rows,
            fld: mine,
            nfld: fld.len(),
        };
        Ok(())
    }

    /// `db.get_setting("river_fld", {}) or {}` — 갈아타기 전에는 처음만 DB, 그다음은 메모리.
    async fn fld_old(&self, mem: &Mem) -> Result<Val, String> {
        if !self.cutover
            && let Some(v) = &mem.fld
        {
            return Ok(v.clone());
        }
        let db = self.db.clone();
        let v = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<Val>> {
            live::setting_val(&db.open()?, "river_fld")
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| unsupported(&e.to_string()))?;
        match v {
            Some(v @ Val::Obj(_)) => Ok(v),
            Some(v) if v.truthy() => Err(unsupported("river_fld 가 dict 아님")),
            _ => Ok(Val::Obj(Vec::new())),
        }
    }

    /// 파이썬 판 `_infos` — 제원은 하루 한 번(갈아타기면 파일, 아니면 메모리).
    async fn infos(&self, cli: &reqwest::Client, mem: &mut Mem) -> Result<Vec<Station>, String> {
        if self.cutover {
            if let Some(sts) = read_info(&self.info_file())? {
                return Ok(sts);
            }
        } else if let Some((at, sts)) = &mem.info
            && *at > live::now() - TimeDelta::hours(24)
            && !sts.is_empty()
        {
            return Ok(sts.clone());
        }
        let mut infos = Vec::new();
        for h in ["waterlevel", "dam", "bo"] {
            let b = self
                .get(cli, &format!("{h}/info.json"))
                .await
                .map_err(Fetch::text)?;
            infos.push(content_rows(&b));
        }
        let sts = pick(&infos[0], &infos[1], &infos[2])?;
        let now = live::now();
        if self.cutover {
            let text = obj([
                ("v", Val::Int(INFO_V.into())),
                ("at", Val::Str(live::iso(now))),
                (
                    "stations",
                    Val::List(sts.iter().map(|s| s.obj.clone()).collect()),
                ),
            ])
            .dumps();
            let f = self.info_file();
            let wrote = f
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&f, text));
            if let Err(e) = wrote {
                tracing::warn!(error = %e, "하천 제원 파일을 못 썼다(파이썬 판도 넘어간다)");
            }
        } else {
            mem.info = Some((now.with_nanosecond(0).unwrap_or(now), sts.clone()));
        }
        Ok(sts)
    }

    fn info_file(&self) -> PathBuf {
        self.db.state.join("cache").join("river_info.json")
    }

    /// 파이썬 판 river.status() — `{on, demo, at, err, rows, fld, nfld, high}`.
    pub fn status(&self) -> Val {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let high = st
            .rows
            .iter()
            .filter(|r| matches!(r.get("stage"), Some(Val::Int(s)) if s.parse::<i64>().is_ok_and(|n| n >= 1)))
            .count();
        let opt = |s: &Option<String>| s.clone().map_or(Val::Null, Val::Str);
        obj([
            ("on", Val::Bool(true)),
            ("demo", Val::Bool(false)),
            ("at", opt(&st.at)),
            ("err", opt(&st.err)),
            (
                "rows",
                Val::List(st.rows.iter().map(|r| aged(r, live::now())).collect()),
            ),
            ("fld", Val::List(st.fld.clone())),
            ("nfld", Val::Int(st.nfld.to_string())),
            ("high", Val::Int(high.to_string())),
        ])
    }

    fn collected(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .at
            .is_some()
    }
}

/// 상황판단회의(reports.river_rows)가 읽는 값 — 스위치가 켜졌으면 이 메모리. 끝없는 수가 있으면 None(넘긴다).
pub fn status_for_meeting(r: &River) -> Option<Val> {
    let st = r.status();
    finite(&st).then_some(st)
}

fn stamp(t: NaiveDateTime) -> String {
    t.format("%Y%m%d%H%M").to_string()
}

/// `r["ymdhm"]` — 글이어야 한다(아니면 파이썬 판은 비교 · strptime 에서 TypeError)
fn ymdhm(r: &Val) -> Result<&str, String> {
    match r.get("ymdhm") {
        Some(Val::Str(s)) => Ok(s),
        None => Err("'ymdhm'".into()),
        Some(_) => Err(unsupported("ymdhm 이 글 아님")),
    }
}

/// 파이썬 판 `_push`
fn push(hist: &mut HashMap<String, Vec<(String, f64)>>, code: &str, ymdhm: &str, v: Option<f64>) {
    let Some(v) = v else { return };
    let h = hist.entry(code.to_owned()).or_default();
    if h.last().is_none_or(|l| l.0.as_str() < ymdhm) {
        h.push((ymdhm.to_owned(), v));
        if h.len() > HIST_KEEP {
            h.drain(..h.len() - HIST_KEEP);
        }
    }
}

fn truthy(t: Option<f64>) -> bool {
    t.is_some_and(|x| x != 0.0)
}

/// 파이썬 판 river.stage — (단계 0~4, 다음 단계 수위). 기준이 없으면 (-1, None).
fn stage(wl: Option<f64>, thr: &[Option<f64>]) -> (i64, Option<f64>) {
    let Some(w) = wl else { return (-1, None) };
    if !thr.iter().any(|t| truthy(*t)) {
        return (-1, None);
    }
    let mut s = 0;
    for (i, t) in thr.iter().enumerate() {
        if let Some(t) = t
            && *t != 0.0
            && w >= *t
        {
            s = i + 1;
        }
    }
    let nxt = thr[s.min(thr.len())..]
        .iter()
        .copied()
        .find(|t| truthy(*t))
        .flatten();
    (s as i64, nxt)
}

/// 파이썬 판 `_near` — 다음 단계 수위의 70% 이상
fn near(thr: &[Option<f64>], wl: Option<f64>) -> bool {
    let t = thr.iter().copied().find(|t| truthy(*t)).flatten();
    matches!((wl, t), (Some(w), Some(t)) if w >= 0.7 * t)
}

/// 파이썬 판 `_at` — minutes 분 전(±12분) 값
fn at_before(hist: &[(String, f64)], ymdhm: &str, minutes: i64) -> Option<f64> {
    let t = strptime(ymdhm).ok()? - TimeDelta::minutes(minutes);
    let mut best: Option<(f64, f64)> = None;
    for (k, v) in hist {
        let Ok(kt) = strptime(k) else { continue };
        let d = live::secs(kt, t).abs();
        if d <= 720.0 && best.is_none_or(|b| d < b.0) {
            best = Some((d, *v));
        }
    }
    best.map(|b| b.1)
}

/// 파이썬 판 `_row` — 제원 + 최신값 → 화면 한 줄.
fn row(
    s: &Station,
    r: Option<&Val>,
    hist: &HashMap<String, Vec<(String, f64)>>,
    clock: NaiveDateTime,
) -> Result<Val, String> {
    let mut o: Vec<(String, Val)> = Vec::new();
    for k in [
        "id", "kind", "name", "agency", "addr", "sigun", "up", "x", "y", "pfh", "lim", "thr",
    ] {
        let v = s.obj.get(k).ok_or_else(|| format!("'{k}'"))?;
        o.push((k.into(), v.clone()));
    }
    fn put(o: &mut Vec<(String, Val)>, k: &str, v: Val) {
        o.push((k.into(), v));
    }
    let Some(r) = r else {
        put(&mut o, "t", Val::Null);
        put(&mut o, "v", Val::Null);
        put(&mut o, "stage", Val::Int("-1".into()));
        return Ok(Val::Obj(o));
    };
    let empty = Vec::new();
    let h = hist.get(&s.id).unwrap_or(&empty);
    let ym = ymdhm(r)?;
    put(&mut o, "t", Val::Str(ym.into()));
    let stale = live::secs(clock, strptime(ym)?) > STALE_MIN * 60.0;
    put(&mut o, "stale", Val::Bool(stale));
    let p = at_before(h, ym, 60);
    let tail = &h[h.len().saturating_sub(37)..];
    if s.wl {
        let wl = f_of(r.get("wl"));
        let (st, nxt) = stage(wl, &s.thr);
        put(&mut o, "v", fl(wl));
        put(&mut o, "q", fl(f_of(r.get("fw"))));
        put(&mut o, "stage", Val::Int(st.to_string()));
        put(&mut o, "next", fl(nxt));
        put(
            &mut o,
            "gap",
            match (wl, nxt) {
                (Some(w), Some(n)) if n != 0.0 => Val::Float(round_n(n - w, 2)),
                _ => Val::Null,
            },
        );
        put(
            &mut o,
            "d1h",
            match (wl, p) {
                (Some(w), Some(p)) => Val::Float(round_n(w - p, 2)),
                _ => Val::Null,
            },
        );
        put(
            &mut o,
            "hist",
            Val::List(
                tail.iter()
                    .map(|(_, v)| Val::Float(round_n(*v, 2)))
                    .collect(),
            ),
        );
    } else {
        let out = f_of(r.get("tototf"));
        put(&mut o, "v", fl(f_of(r.get("swl"))));
        put(&mut o, "inf", fl(f_of(r.get("inf"))));
        put(&mut o, "out", fl(out));
        put(&mut o, "owl", fl(f_of(r.get("owl"))));
        put(&mut o, "stage", Val::Int("-1".into()));
        let rise = matches!((out, p), (Some(o), Some(p)) if o - p >= 10.0 && o >= p * 1.2);
        put(&mut o, "rise", Val::Bool(rise));
        put(
            &mut o,
            "d1h",
            match (out, p) {
                (Some(o), Some(p)) => Val::Float(round_n(o - p, 1)),
                _ => Val::Null,
            },
        );
        put(
            &mut o,
            "hist",
            Val::List(
                tail.iter()
                    .map(|(_, v)| Val::Float(round_n(*v, 1)))
                    .collect(),
            ),
        );
    }
    Ok(Val::Obj(o))
}

/// 내줄 때 '오래된 값'을 다시 정한다 — 받을 때 정한 것만 두면 수집이 멈춘 뒤에는 몇 시간이 지나도 붙지 않았다(2026-12-27).
/// 오래된 값으로는 '방류 늘어나는 중' 이라 하지 않는다
fn aged(r: &Val, now: NaiveDateTime) -> Val {
    let mut r = r.clone();
    let late = match r.get("t") {
        Some(Val::Str(t)) => strptime(t).is_ok_and(|t| live::secs(now, t) > STALE_MIN * 60.0),
        _ => false,
    };
    if late && let Val::Obj(o) = &mut r {
        for (k, v) in o.iter_mut() {
            match k.as_str() {
                "stale" => *v = Val::Bool(true),
                "rise" => *v = Val::Bool(false),
                _ => {}
            }
        }
    }
    r
}

/// `{k.lower(): v for k, v in d.items()}` — 같은 열쇠가 되면 처음 자리에 마지막 값.
fn low(d: &Val) -> Val {
    let mut out: Vec<(String, Val)> = Vec::new();
    if let Val::Obj(items) = d {
        for (k, v) in items {
            let k = k.to_lowercase();
            match out.iter_mut().find(|(a, _)| *a == k) {
                Some(slot) => slot.1 = v.clone(),
                None => out.push((k, v.clone())),
            }
        }
    }
    Val::Obj(out)
}

/// `str(x.get(k) or "")`
fn str_or(d: &Val, k: &str) -> String {
    match d.get(k) {
        Some(v) if v.truthy() => v.py_str(),
        _ => String::new(),
    }
}

/// 파이썬 판 river.fld_stage
fn fld_stage(kind: &str) -> Option<i64> {
    if kind.contains("해제") {
        return None;
    }
    if kind.contains("경보") {
        Some(3)
    } else if kind.contains("주의보") {
        Some(2)
    } else {
        None
    }
}

/// 파이썬 판 river.fld_state — 지점별 지금 걸린 홍수예보(해제가 올 때까지, 96시간까지).
fn fld_state(
    state: &Val,
    fld: &[Val],
    ids: &HashSet<&str>,
    now: NaiveDateTime,
) -> Result<Val, String> {
    let mut st: Vec<(String, Val)> = match state {
        Val::Obj(o) => o.clone(),
        _ => Vec::new(),
    };
    let mut lows: Vec<Val> = fld.iter().map(low).collect();
    lows.sort_by_cached_key(|f| str_or(f, "ancdt"));
    for f in &lows {
        let c = f.get("sttnm").map_or("None".into(), Val::py_str);
        let kind = str_or(f, "kind");
        let at = str_or(f, "ancdt");
        if !ids.contains(c.as_str()) {
            continue;
        }
        let prev = match st.iter().find(|(k, _)| *k == c) {
            None => String::new(),
            Some((_, v)) => match dget(v, "at").map_err(|e| unsupported(&e))? {
                None => String::new(),
                Some(Val::Str(s)) => s.clone(),
                Some(_) => return Err(unsupported("river_fld 의 at 이 글 아님")),
            },
        };
        if at < prev {
            continue;
        }
        match fld_stage(&kind) {
            Some(lv) => {
                let v = obj([
                    ("lv", Val::Int(lv.to_string())),
                    ("kind", Val::Str(kind.clone())),
                    ("at", Val::Str(at.clone())),
                    ("eta", f.get("fctdt").cloned().unwrap_or(Val::Null)),
                    ("area", f.get("wrnaranm").cloned().unwrap_or(Val::Null)),
                ]);
                match st.iter_mut().find(|(k, _)| *k == c) {
                    Some(slot) => slot.1 = v,
                    None => st.push((c, v)),
                }
            }
            None if kind.contains("해제") => st.retain(|(k, _)| *k != c),
            None => {}
        }
    }
    let cut = stamp(now - TimeDelta::hours(FLD_KEEP_H));
    let mut out = Vec::new();
    for (c, v) in st {
        let Val::Obj(_) = v else {
            return Err(unsupported("river_fld 값이 dict 아님"));
        };
        match v.get("at") {
            None => return Err("'at'".into()),
            Some(Val::Str(a)) => {
                if *a >= cut {
                    out.push((c, v));
                }
            }
            Some(_) => return Err(unsupported("river_fld 의 at 이 글 아님")),
        }
    }
    Ok(Val::Obj(out))
}

/// 파이썬 판 river._sigun — '경상남도 합천군 야로면' → '합천'
fn sigun(addr: &str, name: &str) -> Val {
    let p = py::split_ws(addr);
    if p.first() == Some(&"경상남도") && p.len() > 1 {
        return Val::Str(p[1].trim_end_matches(['시', '군']).to_owned());
    }
    if name.contains("창녕") {
        return Val::Str("창녕".into());
    }
    Val::Null
}

/// 파이썬 판 river._dms — '128-33-04' → 128.551…
fn dms(v: Option<&Val>) -> Option<f64> {
    let s = v.map_or_else(|| "None".to_owned(), Val::py_str);
    let p: Vec<&str> = py::strip(&s).split('-').collect();
    if p.len() != 3 {
        return None;
    }
    let (d, m, sec) = (py::float(p[0])?, py::float(p[1])?, py::float(p[2])?);
    Some(d + m / 60.0 + sec / 3600.0)
}

/// `r.get(k, "")` — 없을 때만 ""
fn get_or_blank(r: &Val, k: &str) -> Val {
    r.get(k).cloned().unwrap_or_else(|| Val::Str(String::new()))
}

/// 파이썬 판 river._st
fn station(kind: &str, code: &Val, r: &Val, sg: Val, up: bool) -> Result<Station, String> {
    let Val::Str(id) = code else {
        return Err(unsupported("관측소 코드가 글 아님"));
    };
    let (lon, lat) = (dms(r.get("lon")), dms(r.get("lat")));
    let (x, y) = match (lon, lat) {
        (Some(a), Some(b)) if a != 0.0 && b != 0.0 => {
            let (x, y) = hr_xy(a, b);
            (Some(x), Some(y))
        }
        _ => (None, None),
    };
    let addr = format!(
        "{} {}",
        str_or_blank(r.get("addr"))?,
        str_or_blank(r.get("etcaddr"))?
    );
    let wl = kind == "wl";
    let thr: Vec<Option<f64>> = if wl {
        ["attwl", "wrnwl", "almwl", "srswl"]
            .iter()
            .map(|k| f_of(r.get(k)))
            .collect()
    } else {
        Vec::new()
    };
    let lim = f_of(r.get(if kind == "dam" { "fldlmtwl" } else { "spcwl" }));
    let o = obj([
        ("id", Val::Str(id.clone())),
        ("kind", Val::Str(kind.into())),
        ("name", get_or_blank(r, "obsnm")),
        ("agency", get_or_blank(r, "agcnm")),
        ("addr", Val::Str(py::strip(&addr).to_owned())),
        ("sigun", sg),
        ("up", Val::Bool(up)),
        ("lon", fl(lon)),
        ("lat", fl(lat)),
        ("x", fl(x)),
        ("y", fl(y)),
        (
            "thr",
            if wl {
                Val::List(thr.iter().map(|t| fl(*t)).collect())
            } else {
                Val::Null
            },
        ),
        ("pfh", fl(f_of(r.get("pfh")))),
        ("lim", fl(lim)),
    ]);
    Ok(Station {
        id: id.clone(),
        wl,
        thr,
        obj: o,
    })
}

fn req<'a>(r: &'a Val, k: &str) -> Result<&'a Val, String> {
    r.get(k).ok_or_else(|| format!("'{k}'"))
}

fn str_req(v: &Val) -> Result<&str, String> {
    match v {
        Val::Str(s) => Ok(s),
        v => Err(unsupported(&format!(
            "글이어야 할 자리에 {}",
            v.type_name()
        ))),
    }
}

/// 파이썬 판 river.pick — 경남에 영향을 주는 곳만.
fn pick(wl: &[Val], dam: &[Val], bo: &[Val]) -> Result<Vec<Station>, String> {
    let mut out = Vec::new();
    for r in wl {
        let addr = str_or_blank(r.get("addr"))?;
        let nm = str_or_blank(r.get("obsnm"))?;
        let sg = sigun(&addr, &nm);
        if addr.starts_with("경상남도") && !["댐", "방수로"].iter().any(|k| nm.contains(k))
        {
            out.push(station("wl", req(r, "wlobscd")?, r, sg, false)?);
        } else if UP_WL.iter().any(|n| nm.contains(&format!("({n})"))) {
            out.push(station("wl", req(r, "wlobscd")?, r, Val::Null, true)?);
        }
    }
    for r in dam {
        let code = req(r, "dmobscd")?;
        let ad = str_or_blank(r.get("addr"))?;
        if ad.starts_with("경상남도") {
            let sg = sigun(&ad, &str_or_blank(r.get("obsnm"))?);
            out.push(station("dam", code, r, sg, false)?);
        } else if str_req(code)?.starts_with("20") {
            out.push(station("dam", code, r, Val::Null, true)?);
        }
    }
    for r in bo {
        let code = req(r, "boobscd")?;
        if str_req(code)?.starts_with("20") && !str_req(req(r, "obsnm")?)?.contains("하굿둑") {
            let sg = sigun(
                &str_or_blank(r.get("addr"))?,
                &str_or_blank(r.get("obsnm"))?,
            );
            let up = matches!(sg, Val::Null);
            out.push(station("bo", code, r, sg, up)?);
        }
    }
    out.retain(|s| !matches!(s.obj.get("x"), Some(Val::Null)));
    Ok(out)
}

/// 제원 파일(갈아타기) — Ok(None) 이면 다시 받는다. 파이썬 판이 잡지 않는 예외는 Err.
fn read_info(f: &std::path::Path) -> Result<Option<Vec<Station>>, String> {
    let Ok(b) = std::fs::read(f) else {
        return Ok(None);
    };
    let d = match loads_bytes(&b) {
        Ok(d) => d,
        Err(_) => return Ok(None),
    };
    dget(&d, "v")?;
    if !d
        .get("v")
        .is_some_and(|v| py_eq(v, &Val::Int(INFO_V.into())))
    {
        return Ok(None);
    }
    let at = match d.get("at") {
        None => return Ok(None),
        Some(Val::Str(s)) => s.clone(),
        Some(_) => return Err("fromisoformat: argument must be str".into()),
    };
    let Some(at) = [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
    ]
    .iter()
    .find_map(|f| NaiveDateTime::parse_from_str(&at, f).ok()) else {
        // 파이썬 fromisoformat 은 더 많은 꼴을 읽는다 — Rust 는 다시 받는다(PORTING.md)
        return Ok(None);
    };
    if at <= live::now() - TimeDelta::hours(24) {
        return Ok(None);
    }
    match d.get("stations") {
        Some(Val::List(l)) if !l.is_empty() => {
            Ok(Some(l.iter().map(Station::of).collect::<Result<_, _>>()?))
        }
        Some(v) if v.truthy() => Err(unsupported("제원 파일 stations 가 목록 아님")),
        _ => Ok(None),
    }
}

// ── 경로 ────────────────────────────────────────────────────────────

/// `GET /api/river` — 스위치가 켜졌을 때만 경로 표에 붙는다.
/// 파이썬 판처럼 아직 한 번도 못 받았으면 그 자리에서 한 번 받고, `road` 를 붙인다(ITS 스위치 · 아니면 파이썬 판에 묻기).
pub async fn handle(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let Some(r) = SWITCH.get().cloned() else {
        return proxy::send(&app.up, peer, req).await;
    };
    if !ported::allowed(&app, req.method().clone(), req.headers().clone()).await {
        return proxy::send(&app.up, peer, req).await;
    }
    if !r.collected() {
        r.run().await;
    }
    let st = r.status();
    let road = match crate::its::SWITCH.get() {
        Some(its) => its.status_async().await,
        // PC 가 스스로 모을 때(nopy.rs `start`)는 ITS 키가 없다 — 도로 칸만 비운다
        None if crate::nopy::on() => Some(Val::Obj(vec![("on".into(), Val::Bool(false))])),
        None => road_from_python(&app, peer, req.headers()).await,
    };
    let Some(road) = road else {
        return proxy::send(&app.up, peer, req).await;
    };
    let Val::Obj(mut items) = st else {
        return proxy::send(&app.up, peer, req).await;
    };
    items.push(("road".into(), road));
    live::respond(&Val::Obj(items))
}

/// ITS 스위치가 꺼져 있으면 파이썬 판 `/api/river` 의 `road`(= 파이썬 판 its.status()). 못 얻으면 None(넘긴다).
async fn road_from_python(
    app: &AppState,
    peer: SocketAddr,
    headers: &axum::http::HeaderMap,
) -> Option<Val> {
    let (status, body) = proxy::probe(&app.up, peer, headers, "/api/river").await?;
    if status != 200 {
        return None;
    }
    match loads_bytes(&body) {
        Ok(v @ Val::Obj(_)) => v.get("road").cloned(),
        _ => None,
    }
}

mod alert;

#[cfg(test)]
mod tests;
