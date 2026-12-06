//! 우려지역 지구 좌표 — 파이썬 판 app/geocode.py · contacts.districts 를 **Rust 메모리에 따로**(스위치 `GN_GEOCODE=1`, 기본 꺼짐).
//!
//! 브이월드 약관상 지오코더 응답은 저장 금지 — 파이썬 판처럼 메모리에만 두고, 켤 때마다(그리고 `POST /api/geocode` ·
//! 화면에서 넣은 좌표를 지웠을 때) 다시 받는다. 파이썬 판도 그대로 받으므로 **브이월드 호출이 두 배**(켤 때 한 번씩 —
//! 지적도 · 위키 좌표가 없는 지구 수만큼, 실패하면 지번 · 도로명 × 4번).
//!
//! - 스위치: `GN_GEOCODE=1`(정확히) + 위키 스위치(`GN_AI_WIKI=1` — 위키 data/ 의 CSV 를 읽는다) + `GN_STATE`.
//! - 주소 `GN_GEOCODE_URL` 은 loopback 만, 진짜 주소는 `GN_GEOCODE_LIVE=1` 과 글자 그대로의 `https://api.vworld.kr/req/address` 일 때만
//!   (`live::conf` — 하천 · ITS · 산사태와 같은 문). 키는 `GN_GEOCODE_KEY`(환경변수만 — 키 파일은 읽지 않는다, 없으면 '키 없음').
//! - 경로: GET `/api/geocode` · `/api/districts?sigun=` · `/api/districts/geo`, (쓰기 스위치 문) POST `/api/geocode`.
//!   `/api/districts/all` 은 지형 · 하천 · 저수지 메모리(terrain.live)가 들어 넘긴다. 좌표 고치기(PUT /api/districts/geo)도 넘긴다 —
//!   파이썬 판이 DB `dz_pos` 를 바꾸면 여기서 다음 요청 때 그 차이를 같은 차례(set_manual · 지우면 다시 받기)로 얹는다.
//! - 파이썬 판이 예외로 멈출 꼴(키 오류 판단에 글 아닌 이유 · `float(None)` · 열 없는 CSV 등)이나 따라 하기 애매한 꼴이면
//!   `unsure` — 그 뒤로는 모두 넘긴다(다시 받기로 풀린다).

use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    path::Path,
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::Duration,
};

use axum::{
    extract::{ConnectInfo, Request, State},
    response::Response,
};
use futures_util::StreamExt;
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::{
    AppState,
    contacts::{Row, field, truthy},
    cpyjson::{self, Val},
    db::Db,
    events::SIGUN_FULL,
    live, ported,
    pyjson::strip,
    pyval::query_one,
    setting,
    tide::{Sent, send},
    wiki::{self, Wiki},
};

const LIVE_URL: &str = "https://api.vworld.kr/req/address";
const GU: [&str; 5] = ["의창구", "성산구", "마산합포구", "마산회원구", "진해구"];
const BOUNDS: (f64, f64, f64, f64) = (34.4, 35.95, 127.5, 129.5);
/// ai.FAMILY — 우려지역 유형 → 기준 가족
const FAMILY: [(&str, &[&str]); 5] = [
    (
        "산사태",
        &[
            "산사태",
            "산사태취약지구",
            "급경사지(붕괴위험)",
            "급경사지(위험사면)",
            "태양광(경사지)",
            "태양광(산지)",
            "산지부 복개시설",
            "시특법시설(붕괴우려)",
            "자연재해위험개선지구(붕괴)",
            "소규모시설(농로)",
        ],
    ),
    (
        "하천",
        &[
            "하천변산책로",
            "둔치주차장",
            "세천",
            "소교량",
            "위험저수지, 댐",
        ],
    ),
    (
        "지하공간",
        &["지하차도", "지하시설,지하주차장,지하상가", "반지하주택가"],
    ),
    (
        "침수·해안",
        &[
            "침수우려도로",
            "침수위험",
            "해안가 저지대",
            "해안가 산책로",
            "해일위험",
        ],
    ),
    (
        "야외·기타",
        &["야영장", "낚시터", "수상레져", "기타", "1종", "2종", "3종"],
    ),
];

fn family_of(kind: &str) -> &'static str {
    // dict 를 만들 때 뒤 것이 이긴다 — 겹치는 이름은 없다
    FAMILY
        .iter()
        .rev()
        .find(|(_, ts)| ts.contains(&kind))
        .map_or("야외·기타", |(f, _)| f)
}

/// geocode.STATE 칸
#[derive(Clone)]
struct Progress {
    state: &'static str,
    total: i64,
    done: i64,
    found: i64,
    manual: i64,
    at: Option<String>,
    err: String,
}

#[derive(Default)]
struct Mem {
    pos: HashMap<String, (f64, f64)>,
    approx: HashSet<String>,
    src: HashMap<String, String>,
    /// 지역ID → 못 찾은 이유 — 넣은 차례(파이썬 dict)
    fail: Vec<(String, String)>,
    st: Option<Progress>,
    /// 파이썬 판이 예외로 멈출 꼴을 만났다 — 다시 받기 전까지 넘긴다
    unsure: bool,
    /// 마지막으로 얹은 DB `dz_pos` 글
    dz_seen: Option<Option<String>>,
}

impl Mem {
    fn fail_set(&mut self, rid: &str, why: String) {
        match self.fail.iter_mut().find(|(k, _)| k == rid) {
            Some(slot) => slot.1 = why,
            None => self.fail.push((rid.to_owned(), why)),
        }
    }

    fn fail_pop(&mut self, rid: &str) {
        self.fail.retain(|(k, _)| k != rid);
    }

    fn progress(&self) -> Progress {
        self.st.clone().unwrap_or(Progress {
            state: "대기",
            total: 0,
            done: 0,
            found: 0,
            manual: 0,
            at: None,
            err: String::new(),
        })
    }

    /// geocode.status()
    fn status(&self) -> Value {
        let p = self.progress();
        let mut why: Vec<(&str, i64)> = Vec::new();
        for (_, v) in &self.fail {
            match why.iter_mut().find(|(k, _)| k == v) {
                Some(slot) => slot.1 += 1,
                None => why.push((v, 1)),
            }
        }
        why.sort_by_key(|(_, n)| -n); // 안정 정렬 — 같은 수는 먼저 생긴 것부터
        let why: Map<String, Value> = why
            .into_iter()
            .take(5)
            .map(|(k, n)| (k.to_owned(), json!(n)))
            .collect();
        json!({"state": p.state, "total": p.total, "done": p.done, "found": p.found, "manual": p.manual,
               "at": p.at, "err": p.err, "fail": self.fail.len(), "why": why})
    }
}

pub struct Geo {
    url: String,
    key: String,
    verify: bool,
    db: Db,
    mem: Mutex<Mem>,
}

/// 켠 스위치(main 이 한 번 넣는다)
pub static SWITCH: OnceLock<Arc<Geo>> = OnceLock::new();

impl Geo {
    /// `GN_GEOCODE=1` 이면 Some. 켰는데 이상하면 뜨지 않는다(Err).
    pub fn from_env(db: Option<&Db>) -> anyhow::Result<Option<Arc<Self>>> {
        let get = |k: &str| std::env::var(k).ok();
        let Some(c) = live::conf(&get, "GEOCODE", LIVE_URL, live::demo(), db.is_some())? else {
            return Ok(None);
        };
        if wiki::SWITCH.get().is_none() {
            anyhow::bail!(
                "GN_GEOCODE=1 은 위키 스위치(GN_AI_WIKI=1)와 같이 켠다 — 우려지역 · 좌표 CSV 를 위키에서 읽는다"
            );
        }
        let Some(db) = db.cloned() else {
            anyhow::bail!("GN_GEOCODE=1 인데 GN_STATE 가 없다");
        };
        if c.every.is_some() || c.cutover {
            anyhow::bail!(
                "GN_GEOCODE_EVERY · GN_GEOCODE_CUTOVER 는 없다 — 켤 때 · 다시 받기 때만 받는다"
            );
        }
        Ok(Some(Arc::new(Self {
            url: c.url,
            key: live::key(&get, "GN_GEOCODE_KEY")?.unwrap_or_default(),
            verify: c.verify,
            db,
            mem: Mutex::new(Mem::default()),
        })))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Mem> {
        self.mem.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// geocode.run() — 이미 받는 중이면 그대로. 망 앞 일(CSV · 설정 · 상태)은 곧바로, 브이월드는 뒤에서.
    pub fn run(self: &Arc<Self>) {
        let plan = match self.prepare() {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(error = %e, "지구 좌표 — 준비 실패, 넘긴다");
                self.lock().unsure = true;
                return;
            }
        };
        if let Some(todo) = plan {
            let me = self.clone();
            tokio::spawn(async move { me.fetch(todo).await });
        }
    }

    /// 망 앞 — None 이면 끝(받을 것 없음 · 키 없음 · 이미 받는 중).
    fn prepare(&self) -> anyhow::Result<Option<Vec<(String, String)>>> {
        let con = self.db.open()?;
        let root = wiki::SWITCH
            .get()
            .map(|w| w.root().join("data"))
            .ok_or_else(|| anyhow::anyhow!("위키 스위치 없음"))?;
        if !Wiki::same_folder(&con)? {
            anyhow::bail!("위키 폴더 설정이 파이썬 판과 다를 수 있다");
        }
        let mut m = self.lock();
        if m.st.as_ref().is_some_and(|p| p.state == "받는 중") {
            return Ok(None);
        }
        let dz_raw = dz_raw(&con)?;
        let (Some(rows), Some(cad), Some(wman), Some(dbp), Some(meth), Some(approx)) = (
            district_rows(&root),
            manual_csv(&root.join("지구좌표.csv")),
            manual_csv(&root.join("지구좌표_수동.csv")),
            dz_pos(&dz_raw),
            methods(&root),
            approx_set(&root),
        ) else {
            anyhow::bail!("파이썬 판이 멈추거나 같게 못 읽는 CSV · 설정");
        };
        m.unsure = false;
        m.dz_seen = Some(dz_raw);
        // man = {**cad, **wman, **dbp}
        let mut man: Vec<(String, (f64, f64))> = Vec::new();
        for (k, v) in cad.iter().chain(&wman).chain(&dbp) {
            match man.iter_mut().find(|(n, _)| n == k) {
                Some(slot) => slot.1 = *v,
                None => man.push((k.clone(), *v)),
            }
        }
        m.src.clear();
        for (k, _) in &cad {
            let how = meth
                .get(k)
                .filter(|s| !s.is_empty())
                .map_or("정확", |s| s.as_str());
            m.src.insert(k.clone(), format!("지적도 · {how}"));
        }
        for (k, _) in &wman {
            m.src.insert(k.clone(), "위키 수동".into());
        }
        for (k, _) in &dbp {
            m.src.insert(k.clone(), "직접 입력".into());
        }
        m.approx = approx
            .into_iter()
            .filter(|k| !wman.iter().any(|(n, _)| n == k) && !dbp.iter().any(|(n, _)| n == k))
            .collect();
        for (k, v) in &man {
            m.pos.insert(k.clone(), *v);
        }
        let in_man = |rid: &str| man.iter().any(|(n, _)| n == rid);
        let total = rows.len() as i64;
        m.st = Some(Progress {
            state: "받는 중",
            total,
            done: 0,
            found: m.pos.len() as i64,
            manual: man.len() as i64,
            at: None,
            err: String::new(),
        });
        let need: Vec<(String, String)> = rows
            .iter()
            .filter_map(|r| {
                let rid = field(r, "지역ID")?;
                (!in_man(rid) || m.approx.contains(rid)).then(|| (rid.to_owned(), address(r)))
            })
            .collect();
        let now = || live::iso(live::now());
        if need.is_empty() {
            let st = m.st.as_mut().expect("방금 넣었다");
            st.state = "끝";
            st.done = total;
            st.at = Some(now());
            return Ok(None);
        }
        if self.key.is_empty() {
            let (n_approx, n_man) = (m.approx.len(), man.len() as i64);
            let st = m.st.as_mut().expect("방금 넣었다");
            st.state = "키 없음";
            st.done = total;
            st.err = format!(
                "좌표 없는 {}곳 · 근사 {n_approx}곳은 읍면동 기준(VWORLD_KEY 없음)",
                total - n_man
            );
            return Ok(None);
        }
        // 묻지 않는 줄은 곧바로 끝 — 파이썬 판 one() 이 망을 기다리지 않는 줄
        let found = m.pos.len() as i64;
        let st = m.st.as_mut().expect("방금 넣었다");
        st.done = total - need.len() as i64;
        st.found = found;
        Ok(Some(need))
    }

    async fn fetch(self: Arc<Self>, todo: Vec<(String, String)>) {
        let cli = match live::client(15, self.verify) {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(error = %e, "지구 좌표 — 연결을 못 만들었다");
                let mut m = self.lock();
                m.unsure = true;
                if let Some(st) = m.st.as_mut() {
                    st.state = "오류";
                }
                return;
            }
        };
        let me = &self;
        let cli = &cli;
        futures_util::stream::iter(todo)
            .for_each_concurrent(2, |(rid, addr)| async move {
                let got = ask(cli, &me.url, &me.key, &addr).await;
                tokio::time::sleep(Duration::from_millis(100)).await;
                let mut m = me.lock();
                match got {
                    Asked::Pos(p) => {
                        m.pos.insert(rid.clone(), p);
                        m.approx.remove(&rid);
                        m.src.insert(rid.clone(), "브이월드".into());
                        m.fail_pop(&rid);
                    }
                    Asked::Why(why) => {
                        if key_error(&why)
                            && let Some(st) = m.st.as_mut()
                        {
                            st.err = why.clone();
                        }
                        m.fail_set(&rid, why);
                    }
                    Asked::Unsure => m.unsure = true,
                }
                let found = m.pos.len() as i64;
                if let Some(st) = m.st.as_mut() {
                    st.done += 1;
                    st.found = found;
                }
            })
            .await;
        let mut m = self.lock();
        let (n, total, nfail) = (m.pos.len(), m.progress().total, m.fail.len());
        if let Some(st) = m.st.as_mut() {
            st.state = if st.err.is_empty() { "끝" } else { "오류" };
            st.at = Some(live::iso(live::now()));
        }
        tracing::info!("지구 좌표 {n}/{total}곳 — 못 찾음 {nfail}");
    }

    /// 파이썬 판이 화면에서 넣은 좌표(DB dz_pos)를 바꿨으면 그 판의 set_manual 과 같게 얹는다. false = 넘긴다.
    fn follow_dz(self: &Arc<Self>, con: &Connection) -> anyhow::Result<bool> {
        let raw = dz_raw(con)?;
        let rerun = {
            let mut m = self.lock();
            if m.unsure {
                return Ok(false);
            }
            let Some(seen) = m.dz_seen.clone() else {
                return Ok(false); // 아직 한 번도 못 돌았다
            };
            if seen == raw {
                return Ok(true);
            }
            let (Some(old), Some(new)) = (dz_pos(&seen), dz_pos(&raw)) else {
                m.unsure = true;
                return Ok(false);
            };
            m.dz_seen = Some(raw);
            let mut gone = false;
            for (k, _) in &old {
                if !new.iter().any(|(n, _)| n == k) {
                    m.pos.remove(k);
                    m.src.remove(k);
                    gone = true;
                }
            }
            for (k, p) in &new {
                if old.iter().any(|(n, q)| n == k && q == p) {
                    continue;
                }
                m.pos.insert(k.clone(), *p);
                m.approx.remove(k);
                m.src.insert(k.clone(), "직접 입력".into());
                m.fail_pop(k);
            }
            gone
        };
        if rerun {
            self.run();
        }
        Ok(!self.lock().unsure)
    }

    fn status(&self) -> Value {
        self.lock().status()
    }
}

/// DB dz_pos 글(없으면 None)
fn dz_raw(con: &Connection) -> rusqlite::Result<Option<String>> {
    Ok(match setting::raw(con, "dz_pos")? {
        Some(setting::Stored::Text(s)) => Some(s),
        _ => None,
    })
}

/// db_pos() 중 좌표가 있는 것 — (지역ID, (lat, lon)). 파이썬 판이 멈출 꼴이면 None.
type DzPos = Vec<(String, (f64, f64))>;

fn dz_pos(raw: &Option<String>) -> Option<DzPos> {
    let Some(text) = raw else {
        return Some(Vec::new());
    };
    let v = match cpyjson::loads(text) {
        Ok(v) => v,
        Err(cpyjson::Error::Decode(_)) => return Some(Vec::new()), // get_setting 기본값
        Err(cpyjson::Error::Unsupported(_)) => return None,
    };
    let items = match v {
        Val::Obj(items) => items,
        x if !x.truthy() => return Some(Vec::new()),
        _ => return None,
    };
    let mut out = Vec::new();
    for (k, v) in items {
        let Val::Obj(_) = &v else { continue };
        let Some(lat) = v.get("lat") else { continue };
        // v["lat"], v["lon"] — 숫자만(화면 set_manual 이 쓴 꼴). 그 밖은 파이썬 판이 그대로 튜플에 넣는다 — 애매
        let (Val::Float(_) | Val::Int(_), Some(lon @ (Val::Float(_) | Val::Int(_)))) =
            (lat, v.get("lon"))
        else {
            return None;
        };
        out.push((k, (num(lat)?, num(lon)?)));
    }
    Some(out)
}

fn num(v: &Val) -> Option<f64> {
    match v {
        Val::Float(f) if f.is_finite() => Some(*f),
        Val::Int(s) if s.len() < 16 => s.parse().ok(),
        _ => None,
    }
}

/// open(…, encoding="utf-8-sig") + DictReader — 없으면 빈 것. 못 읽는 꼴(UTF-8 아님 등)은 None.
fn rows_of(p: &Path) -> Option<Vec<Row>> {
    crate::reply::dict_csv(p)
}

/// _rows() — 지역ID 가 참인 줄
fn district_rows(data: &Path) -> Option<Vec<Row>> {
    Some(
        rows_of(&data.join("인명피해 우려지역.csv"))?
            .into_iter()
            .filter(|r| truthy(r, "지역ID").is_some())
            .collect(),
    )
}

fn has_col(rows: &[Row], k: &str) -> bool {
    rows.iter().all(|r| r.iter().any(|(n, _)| n == k))
}

/// _manual(name) — {지역ID.strip(): (float(위도), float(경도))}. KeyError · ValueError · AttributeError 줄은 건너뛴다.
fn manual_csv(p: &Path) -> Option<Vec<(String, (f64, f64))>> {
    let mut out: Vec<(String, (f64, f64))> = Vec::new();
    for r in rows_of(p)? {
        let col = |k: &str| r.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_deref());
        // w["지역ID"].strip() — 열 없음 KeyError · None AttributeError → 건너뜀
        let Some(Some(id)) = col("지역ID") else {
            continue;
        };
        let id = strip(id).to_owned();
        let (lat, lon) = match (col("위도"), col("경도")) {
            (None, _) => continue,          // KeyError
            (Some(None), _) => return None, // float(None) — TypeError, 파이썬 판이 멈춘다
            (Some(Some(a)), b) => match py_float(a)? {
                None => continue,
                Some(lat) => match b {
                    None => continue,
                    Some(None) => return None,
                    Some(Some(b)) => match py_float(b)? {
                        None => continue,
                        Some(lon) => (lat, lon),
                    },
                },
            },
        };
        match out.iter_mut().find(|(n, _)| *n == id) {
            Some(slot) => slot.1 = (lat, lon),
            None => out.push((id, (lat, lon))),
        }
    }
    Some(out)
}

/// _methods() — {지역ID: 방법 or ""}(열 없음 KeyError → None)
fn methods(data: &Path) -> Option<HashMap<String, String>> {
    let rows = rows_of(&data.join("지구좌표.csv"))?;
    if !has_col(&rows, "지역ID") {
        return None;
    }
    let mut out = HashMap::new();
    for r in &rows {
        // w["지역ID"] 가 None(짧은 줄)이면 열쇠 None — 지역ID 글과 겹치지 않는다
        if let Some(id) = field(r, "지역ID") {
            out.insert(id.to_owned(), field(r, "방법").unwrap_or("").to_owned());
        }
    }
    Some(out)
}

/// _approx() — 방법이 '…중심' 인 지역ID
fn approx_set(data: &Path) -> Option<HashSet<String>> {
    let rows = rows_of(&data.join("지구좌표.csv"))?;
    let mut out = HashSet::new();
    for r in &rows {
        if field(r, "방법").unwrap_or("").ends_with("중심") {
            match r.iter().find(|(n, _)| n == "지역ID") {
                None => return None, // KeyError
                Some((_, Some(id))) => {
                    out.insert(id.clone());
                }
                Some((_, None)) => {}
            }
        }
    }
    Some(out)
}

/// 파이썬 `float(글)` — Some(Some) 수, Some(None) ValueError. 따라 하기 애매한 꼴(밑줄 · nan · inf · 유니코드 숫자 · 넘침)은 None.
fn py_float(s: &str) -> Option<Option<f64>> {
    let t = strip(s);
    let low = t.trim_start_matches(['+', '-']).to_ascii_lowercase();
    if !t.is_ascii() || t.contains('_') || ["nan", "inf", "infinity"].contains(&low.as_str()) {
        return None;
    }
    // 이 글자들 안에서는 러스트와 파이썬이 같은 글을 받는다(부호 · 숫자 · 점 · 지수)
    if !t
        .bytes()
        .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b))
    {
        return Some(None);
    }
    match t.parse::<f64>() {
        Ok(f) if f.is_finite() => Some(Some(f)),
        Ok(_) => None,
        Err(_) => Some(None),
    }
}

/// geocode.address(w)
fn address(r: &Row) -> String {
    let gu = strip(field(r, "지구명").unwrap_or(""));
    let jibun = field(r, "지번").unwrap_or("").replace("번지", "");
    let parts = [
        "경상남도",
        field(r, "시군").unwrap_or(""),
        if GU.contains(&gu) { gu } else { "" },
        field(r, "읍면동").unwrap_or(""),
        field(r, "리").unwrap_or(""),
        &jibun,
    ];
    parts
        .iter()
        .map(|p| strip(p))
        .filter(|p| !matches!(*p, "" | "–" | "-"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn key_error(why: &str) -> bool {
    ["인증키", "KEY", "제한량"].iter().any(|s| why.contains(s))
}

enum Asked {
    Pos((f64, f64)),
    Why(String),
    /// 파이썬 판이 멈추거나 같게 못 셀 꼴
    Unsure,
}

/// geocode.parse(j) — Ok(답) · Err(예외 이름 — 다시 묻는다)
fn parse(j: &Val) -> Result<Asked, &'static str> {
    let Val::Obj(_) = j else {
        return Err("AttributeError");
    };
    let r = match j.get("response") {
        Some(v) if v.truthy() => v,
        _ => &Val::Obj(Vec::new()),
    };
    let Val::Obj(_) = r else {
        return Err("AttributeError");
    };
    if r.get("status") != Some(&Val::Str("OK".into())) {
        let e = match r.get("error") {
            Some(v) if v.truthy() => v,
            _ => &Val::Obj(Vec::new()),
        };
        let Val::Obj(_) = e else {
            return Err("AttributeError");
        };
        let why = [e.get("text"), r.get("status")]
            .into_iter()
            .flatten()
            .find(|v| v.truthy());
        return Ok(match why {
            None => Asked::Why("응답 이상".into()),
            Some(Val::Str(s)) => Asked::Why(s.clone()),
            Some(_) => Asked::Unsure, // 글 아닌 이유 — 파이썬 판 _key_error 가 TypeError
        });
    }
    let res = match r.get("result") {
        Some(v) if v.truthy() => v,
        _ => &Val::Obj(Vec::new()),
    };
    let Val::Obj(_) = res else {
        return Err("AttributeError");
    };
    let none = Val::Obj(Vec::new());
    let p = match res.get("point") {
        Some(v) if v.truthy() => v,
        _ => &none,
    };
    // float(p["y"]), float(p["x"]) — 묶음 아닌 p · 없는 칸 · 묶음 값(TypeError · KeyError) · 못 읽는 글(ValueError) → '좌표 없음'
    let coord = |k: &str| -> Option<Option<f64>> {
        let Val::Obj(_) = p else { return Some(None) };
        match p.get(k) {
            Some(Val::Bool(b)) => Some(Some(f64::from(u8::from(*b)))),
            Some(Val::Int(s)) => s.parse::<f64>().ok().filter(|f| f.is_finite()).map(Some),
            Some(Val::Float(f)) => f.is_finite().then_some(Some(*f)),
            Some(Val::Str(s)) => py_float(s),
            _ => Some(None),
        }
    };
    let no = || Ok(Asked::Why("좌표 없음".into()));
    let lat = match coord("y") {
        None => return Ok(Asked::Unsure),
        Some(None) => return no(),
        Some(Some(v)) => v,
    };
    let lon = match coord("x") {
        None => return Ok(Asked::Unsure),
        Some(None) => return no(),
        Some(Some(v)) => v,
    };
    let (a, b, c, d) = BOUNDS;
    if !(a < lat && lat < b && c < lon && lon < d) {
        return Ok(Asked::Why(format!("경남 밖({lat:.3},{lon:.3})")));
    }
    Ok(Asked::Pos((lat, lon)))
}

/// geocode.ask — 지번(PARCEL) 다음 도로명(ROAD), 실패마다 1.5 · 3 · 6 · 12초 쉬고 4번까지.
async fn ask(cli: &reqwest::Client, url: &str, key: &str, addr: &str) -> Asked {
    let mut why = String::new();
    for kind in ["PARCEL", "ROAD"] {
        let q = live::query(&[
            ("service", "address"),
            ("request", "getcoord"),
            ("version", "2.0"),
            ("crs", "epsg:4326"),
            ("address", addr),
            ("refine", "true"),
            ("simple", "false"),
            ("format", "json"),
            ("type", kind),
            ("key", key),
        ]);
        let full = format!("{url}?{q}");
        let mut r = Asked::Why(String::new());
        for n in 0..4 {
            let got = match send(cli, &full).await {
                Err(Sent::Timeout(name)) => Err(name),
                Err(Sent::Other(s)) if s == "All connection attempts failed" => Err("ConnectError"),
                Err(Sent::Other(_)) => Err("RemoteProtocolError"),
                Ok((_, _, body)) => match json_of(&body) {
                    Some(Ok(j)) => parse(&j),
                    Some(Err(name)) => Err(name),
                    None => return Asked::Unsure,
                },
            };
            match got {
                Ok(a) => {
                    r = a;
                    break;
                }
                Err(name) => {
                    r = Asked::Why(format!("요청 실패 {name}"));
                    tokio::time::sleep(Duration::from_secs_f64(1.5 * f64::from(1u32 << n))).await;
                }
            }
        }
        match r {
            Asked::Why(w) => {
                if why.is_empty() {
                    why = w.clone();
                }
                if key_error(&w) {
                    break;
                }
            }
            other => return other,
        }
    }
    Asked::Why(why)
}

/// httpx Response.json() — Some(Err(예외 이름)), 따라 하기 애매하면 None.
fn json_of(body: &[u8]) -> Option<Result<Val, &'static str>> {
    let b = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
    if b.starts_with(b"\xff\xfe") || b.starts_with(b"\xfe\xff") || b.iter().take(4).any(|x| *x == 0)
    {
        return None;
    }
    let Ok(text) = std::str::from_utf8(b) else {
        return Some(Err("UnicodeDecodeError"));
    };
    match cpyjson::loads(text) {
        Ok(v) if v.has_lone() => None,
        Ok(v) => Some(Ok(v)),
        Err(cpyjson::Error::Decode(_)) => Some(Err("JSONDecodeError")),
        Err(cpyjson::Error::Unsupported(_)) => None,
    }
}

// ── 경로 ────────────────────────────────────────────────────────────

/// 켜져 있고(스위치) · 위키 폴더가 같고 · 확실할 때만 Some
fn ready(con: &Connection) -> anyhow::Result<Option<&'static Arc<Geo>>> {
    let Some(g) = SWITCH.get() else {
        return Ok(None);
    };
    if !Wiki::same_folder(con)? || !g.follow_dz(con)? {
        return Ok(None);
    }
    Ok(Some(g))
}

pub async fn status(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        Ok(ready(con)?.map(|g| ported::json(&g.status())))
    })
    .await
}

/// 파이썬 판 없이(GN_NO_PYTHON) — `geocode.exact()`(좌표 − 근사, (위도, 경도)). 꺼져 있거나 메모리가 애매하면 None.
pub(crate) fn exact_points(con: &Connection) -> anyhow::Result<Option<DzPos>> {
    let Some(g) = ready(con)? else {
        return Ok(None);
    };
    let m = g.lock();
    let mut out: Vec<(String, (f64, f64))> = m
        .pos
        .iter()
        .filter(|(k, _)| !m.approx.contains(*k))
        .map(|(k, v)| (k.clone(), *v))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(Some(out))
}

/// 파이썬 판 없이(GN_NO_PYTHON) — 위키 표의 지구마다 (pos, approx)(`/api/districts/geo` 의 두 칸과 같다). 꺼져 있거나 애매하면 None.
pub(crate) fn pos_map(con: &Connection) -> anyhow::Result<Option<HashMap<String, (Value, bool)>>> {
    let Some(g) = ready(con)? else {
        return Ok(None);
    };
    let Some(rows) = wiki_rows() else {
        return Ok(None);
    };
    let m = g.lock();
    let mut out = HashMap::new();
    for r in &rows {
        if let Some(rid) = truthy(r, "지역ID") {
            let pos = m.pos.get(rid).map_or(Value::Null, |(a, b)| json!([a, b]));
            out.insert(rid.to_owned(), (pos, m.approx.contains(rid)));
        }
    }
    Ok(Some(out))
}

/// 파이썬 판 없이(GN_NO_PYTHON) — `GET /api/districts/all`(지도 '우려지역 지구'): 좌표가 있는 지구 + 지역 여건 꼬리표(`tf`) · 지형 값(`tg`).
/// `river` · `safety` 는 Rust 메모리(`nopy::mem`). 꺼져 있거나 애매하면 None.
pub(crate) fn districts_all(
    con: &Connection,
    cache: &std::path::Path,
    river: &Value,
    safety: &Value,
) -> anyhow::Result<Option<Value>> {
    let Some(g) = ready(con)? else {
        return Ok(None);
    };
    let Some(rows) = wiki_rows() else {
        return Ok(None);
    };
    let floods = crate::terrain::floods(cache);
    let wl = crate::terrain::wl_rows(river);
    let res: Option<&[Value]> = match safety.get("res") {
        Some(Value::Array(a)) => Some(a.as_slice()),
        _ => Some(&[]),
    };
    let live = crate::terrain::Live {
        floods: &floods,
        wl: &wl,
        res,
    };
    let mut out = Vec::new();
    for (sg, _) in SIGUN_FULL {
        for (emd, ds) in emd_of(g, &rows, sg) {
            for d in ds {
                let Some(p) = d["pos"].as_array() else {
                    continue; // 좌표 없음
                };
                let (Some(lat), Some(lon)) = (
                    p.first().and_then(Value::as_f64),
                    p.get(1).and_then(Value::as_f64),
                ) else {
                    continue;
                };
                let t = crate::terrain::of(
                    &crate::terrain::District {
                        id: d["id"].as_str().unwrap_or_default(),
                        sigun: sg,
                        emd: &emd,
                        fam: d["fam"].as_str().unwrap_or_default(),
                        pos: Some((lat, lon)),
                    },
                    &live,
                )
                .unwrap_or(Value::Null);
                let mut row = Map::new();
                row.insert("sigun".into(), json!(sg));
                row.insert("emd".into(), json!(emd));
                for k in [
                    "id", "name", "ri", "jibun", "kind", "fam", "shelter", "rule", "pos", "approx",
                ] {
                    row.insert(k.into(), d[k].clone());
                }
                row.insert("tf".into(), t.get("flags").cloned().unwrap_or(Value::Null));
                row.insert("tg".into(), dz_tg(&t));
                out.push(Value::Object(row));
            }
        }
    }
    Ok(Some(json!({"rows": out, "geo": g.status()})))
}

/// 파이썬 판 main._dz_tg — 지도 지구 카드의 '지형' 칸
fn dz_tg(t: &Value) -> Value {
    let Some(m) = t.as_object().filter(|m| !m.is_empty()) else {
        return Value::Null;
    };
    let mut g = Map::new();
    for k in ["el", "cs", "b300", "bk", "bo", "bb", "sv"] {
        if let Some(v) = m.get(k).filter(|v| !v.is_null()) {
            g.insert(k.into(), v.clone());
        }
    }
    if let Some(v) = m
        .get("sl50")
        .or_else(|| m.get("sl"))
        .filter(|v| !v.is_null())
    {
        g.insert("sl".into(), v.clone());
    }
    for k in ["rv", "lk"] {
        if let Some(v) = m.get(k).filter(|v| crate::setting::truthy(v)) {
            g.insert(
                k.into(),
                json!({"n": v.get("n"), "d": v.get("d"), "dh": v.get("dh")}),
            );
        }
    }
    Value::Object(g)
}

/// 파이썬 판 없이(GN_NO_PYTHON) — `PUT /api/districts/geo`(geocode.set_manual): DB `dz_pos` 를 고치고 Rust 메모리에 얹는다(`follow_dz`).
/// 지우면 다시 받기(브이월드 · 지적도). (상태, 답)
pub(crate) fn put_manual(
    con: &Connection,
    body: &Map<String, Value>,
) -> anyhow::Result<(u16, Value)> {
    let Some(g) = SWITCH.get() else {
        return Ok((503, json!({"detail": "지구 좌표가 꺼져 있다(GN_GEOCODE)"})));
    };
    let s = |v: Option<&Value>| match v {
        Some(Value::String(x)) => x.clone(),
        Some(v) if crate::setting::truthy(v) => v.to_string(),
        _ => String::new(),
    };
    let rid = s(body.get("id"));
    let Some(rows) = wiki_rows() else {
        return Ok((503, json!({"detail": "위키 지구 표를 못 읽었다"})));
    };
    if !rows
        .iter()
        .any(|r| field(r, "지역ID") == Some(rid.as_str()))
    {
        return Ok((404, json!({"detail": "그런 지구가 없다"})));
    }
    let num = |v: Option<&Value>| -> Option<Option<f64>> {
        match v {
            None | Some(Value::Null) => Some(None),
            Some(Value::String(x)) if x.is_empty() => Some(None),
            Some(Value::String(x)) => x.trim().parse::<f64>().ok().map(Some),
            Some(Value::Number(n)) => n.as_f64().map(Some),
            Some(_) => None,
        }
    };
    let (Some(lat), Some(lon)) = (num(body.get("lat")), num(body.get("lon"))) else {
        return Ok((400, json!({"detail": "위도 · 경도는 수"})));
    };
    let mut cur: Vec<(String, Val)> = match dz_raw(con)? {
        Some(t) => match cpyjson::loads(&t) {
            Ok(Val::Obj(o)) => o,
            _ => Vec::new(),
        },
        None => Vec::new(),
    };
    cur.retain(|(k, _)| *k != rid);
    let pos = match (lat, lon) {
        (Some(lat), Some(lon)) => {
            let (a, b, c, d) = BOUNDS;
            if !(a < lat && lat < b && c < lon && lon < d) {
                return Ok((
                    400,
                    json!({"detail": format!("경남 밖 좌표다: {lat}, {lon}")}),
                ));
            }
            let (lat, lon) = (
                crate::gridnum::round_n(lat, 6),
                crate::gridnum::round_n(lon, 6),
            );
            let note: String = s(body.get("note")).chars().take(120).collect();
            let at = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
            cur.push((
                rid.clone(),
                cpyjson::obj([
                    ("lat", Val::Float(lat)),
                    ("lon", Val::Float(lon)),
                    ("note", cpyjson::s(&note)),
                    ("at", cpyjson::s(&at)),
                ]),
            ));
            Some((lat, lon))
        }
        _ => None,
    };
    con.execute(
        "INSERT OR REPLACE INTO setting(key, value) VALUES('dz_pos', ?1)",
        [Val::Obj(cur).dumps()],
    )?;
    // 메모리에 얹기(지운 것이 있으면 다시 받기를 건다)
    g.follow_dz(con)?;
    let src = g.lock().src.get(&rid).cloned().unwrap_or_default();
    Ok((
        200,
        json!({"id": rid, "pos": pos.map(|(a, b)| json!([a, b])), "src": src}),
    ))
}

/// POST /api/geocode(쓰기 문 뒤) — 지금 상태를 답하고 다시 받기를 건다(파이썬 판 create_task 다음 status()).
/// 메모리가 애매하면(unsure) 다시 받기만 걸고 답은 파이썬 판에 넘긴다 — 그 판도 다시 받는다(둘 다 다시 받는 것이 맞다).
pub fn rerun(con: &Connection) -> anyhow::Result<Option<Value>> {
    let Some(g) = SWITCH.get() else {
        return Ok(None);
    };
    if !Wiki::same_folder(con)? {
        return Ok(None);
    }
    if !g.follow_dz(con)? {
        g.run();
        return Ok(None);
    }
    let now = g.status();
    g.run();
    Ok(Some(now))
}

/// contacts.districts(sigun)["emd"] — 읍면동(행정동 칸 먼저) → 지구들, 처음 나온 차례.
fn emd_of(g: &Geo, rows: &[Row], sigun: &str) -> Vec<(String, Vec<Value>)> {
    let m = g.lock();
    districts_of(rows, sigun, |rid| {
        (
            m.pos.get(rid).map_or(Value::Null, |(a, b)| json!([a, b])),
            m.approx.contains(rid),
        )
    })
}

/// contacts.districts(sigun)["emd"] — 좌표(`pos`) · 근사(`approx`)는 `at(지역ID)` 가 준다(Rust 메모리 · 파이썬 판에 물은 목록)
pub(crate) fn districts_of(
    rows: &[Row],
    sigun: &str,
    at: impl Fn(&str) -> (Value, bool),
) -> Vec<(String, Vec<Value>)> {
    let full = SIGUN_FULL
        .iter()
        .find(|(s, _)| *s == sigun)
        .map_or(sigun, |(_, f)| f);
    let mut out: Vec<(String, Vec<Value>)> = Vec::new();
    for r in rows {
        if field(r, "시군") != Some(full) {
            continue;
        }
        let Some(rid) = truthy(r, "지역ID") else {
            continue;
        };
        let emd = truthy(r, "행정동")
            .or_else(|| truthy(r, "읍면동"))
            .unwrap_or("")
            .to_owned();
        let kind = truthy(r, "유형").unwrap_or("");
        let (pos, approx) = at(rid);
        let d = json!({
            "id": rid, "name": truthy(r, "지구명").unwrap_or(""), "ri": truthy(r, "리").unwrap_or(""),
            "jibun": truthy(r, "지번").unwrap_or(""), "kind": kind, "fam": family_of(kind),
            "shelter": truthy(r, "대피장소").unwrap_or(""), "rule": strip(field(r, "대피기준").unwrap_or("")),
            "pos": pos, "approx": approx,
        });
        match out.iter_mut().find(|(k, _)| *k == emd) {
            Some(slot) => slot.1.push(d),
            None => out.push((emd, vec![d])),
        }
    }
    out
}

pub(crate) fn wiki_rows() -> Option<Vec<Row>> {
    rows_of(
        &wiki::SWITCH
            .get()?
            .root()
            .join("data")
            .join("인명피해 우려지역.csv"),
    )
}

pub async fn districts(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    // sigun 하나(빠짐 422 · 둘 이상 · 깨진 %XX 는 넘긴다)
    let sigun = query_one(req.uri().query(), "sigun")
        .flatten()
        .filter(|s| !s.contains('\u{fffd}'));
    ported::read(app, peer, req, move |_, con| {
        let (Some(sigun), Some(g)) = (sigun, ready(con)?) else {
            return Ok(None);
        };
        let Some(rows) = wiki_rows() else {
            return Ok(None);
        };
        let emd: Map<String, Value> = emd_of(g, &rows, &sigun)
            .into_iter()
            .map(|(k, v)| (k, Value::Array(v)))
            .collect();
        Ok(Some(ported::json(&json!({"emd": emd}))))
    })
    .await
}

pub async fn districts_geo(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        let Some(g) = ready(con)? else {
            return Ok(None);
        };
        let Some(rows) = wiki_rows() else {
            return Ok(None);
        };
        // geocode.db_pos() — (dbp.get(id) or {}).get("note", "")
        let Some(notes) = dz_notes(&dz_raw(con)?) else {
            return Ok(None);
        };
        let src = g.lock().src.clone();
        let mut out = Vec::new();
        for (sg, _) in SIGUN_FULL {
            for (emd, ds) in emd_of(g, &rows, sg) {
                for mut d in ds {
                    let rid = d["id"].as_str().unwrap_or_default().to_owned();
                    let has_pos = !d["pos"].is_null();
                    let s = src
                        .get(&rid)
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or_else(|| if has_pos { "" } else { "없음" }.into());
                    let note = match notes.iter().find(|(k, _)| *k == rid) {
                        Some((_, Some(n))) => n.clone(),
                        Some((_, None)) => return Ok(None),
                        None => json!(""),
                    };
                    let Value::Object(o) = &mut d else { continue };
                    o.remove("shelter");
                    o.remove("rule");
                    o.insert("sigun".into(), json!(sg));
                    o.insert("emd".into(), json!(emd));
                    o.insert("src".into(), json!(s));
                    o.insert("note".into(), note);
                    out.push(d);
                }
            }
        }
        Ok(Some(ported::json(&json!({"rows": out, "demo": false}))))
    })
    .await
}

/// db_pos() 의 지역ID → `(v or {}).get("note", "")`. 참인 묶음 아닌 값(AttributeError)은 None — 그 지구가 표에 있으면 넘긴다.
fn dz_notes(raw: &Option<String>) -> Option<Vec<(String, Option<Value>)>> {
    let Some(text) = raw else {
        return Some(Vec::new());
    };
    let v = match cpyjson::loads(text) {
        Ok(v) => v,
        Err(cpyjson::Error::Decode(_)) => return Some(Vec::new()),
        Err(cpyjson::Error::Unsupported(_)) => return None,
    };
    let items = match v {
        Val::Obj(items) => items,
        x if !x.truthy() => return Some(Vec::new()),
        _ => return None,
    };
    Some(
        items
            .into_iter()
            .map(|(k, v)| {
                let note = match &v {
                    Val::Obj(_) => v
                        .get("note")
                        .map_or(Some(json!("")), crate::runtime::to_json_val),
                    x if !x.truthy() => Some(json!("")),
                    _ => None,
                };
                (k, note)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests;
