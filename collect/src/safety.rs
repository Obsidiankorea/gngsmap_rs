//! 침수흔적도(재난안전데이터 DSSP-IF-00117) — 파이썬 판 `safety.run()` 중 `flood` 갈래만(`gn-collect safety_flood`).
//!
//! 파이썬 판 safety 의 나머지(산사태 예보 · 예측 · 위험저수지)는 결과가 **프로세스 메모리**(`_LIVE`)뿐이라 한 번 돌고 끝나는
//! gn-collect 로는 남는 것이 없다 — 옮기지 않았다(COLLECTORS.md '옮기지 않은 주기 일'). 침수흔적은 결과가 파일
//! `cache/safety_flood.json`(Rust 서버 `/api/safety/flood` 가 그대로 낸다)과 DB 호출 수 `sd_calls_flood` 뿐이라 옮겼다.
//!
//! 차례: `slide_why()` 가 예외를 낼지(설정 sd_slide · 특보 스냅숏 — 파이썬 판은 여기서 run 전체가 멈춘다) → `_due`(파일 시각 + 7일 − 1분,
//! 프로세스를 막 켠 파이썬 판처럼) → 쪽마다 [하루 호출 수 확인 · 950 이면 멈춤 → 수 +1 을 DB 에 → GET] → `parse_flood` → 파일.
//! 실패하면 파이썬 판처럼 아무것도 쓰지 않는다(이미 올린 호출 수만 남는다 — 파이썬 판은 오류 글을 메모리에만 둔다).
//!
//! 켜는 문(`Portal::from_env`): `GN_COLLECT_STATE`(guard::trial_state) · `GN_COLLECT_SD_BASE` — **loopback 만**, 진짜 포털은
//! `GN_COLLECT_LIVE=1` 과 글자 그대로의 `https://www.safetydata.go.kr/V2/api/` 일 때만 · 키 `GN_COLLECT_SD_FLOODMAP_KEY`(환경변수만).

use std::{path::Path, time::Duration as StdDuration};

use chrono::{Duration, NaiveDateTime};
use reqwest::{Url, redirect};
use rusqlite::OptionalExtension;

use crate::{
    Fail, guard, kma, py,
    pyjson::{self, Val},
    rain::py_int,
    store::Store,
};

/// 파이썬 판 `safety.BASE`
pub const LIVE_BASE: &str = "https://www.safetydata.go.kr/V2/api/";
const API: &str = "DSSP-IF-00117";
const STOP_AT: i64 = 950;
/// SETS["flood"] 의 7일(분) — `_due` 는 그보다 1분 적게
const EVERY_MIN: i64 = 7 * 24 * 60;
/// safety.SGG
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

/// 켜는 데 드는 것 — 키는 Debug 로 찍히지 않게 따로
pub struct Portal {
    pub state: std::path::PathBuf,
    base: String,
    key: String,
    verify_tls: bool,
}

impl Portal {
    pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let state = guard::trial_state(&get)?;
        Self::with_state(state, get)
    }

    /// 주소 · 키 · TLS 만 읽는다 — state 는 부르는 쪽이 고른다(시험: `from_env` 의 trial_state, 운영: 서버의 `GN_STATE` — server/src/flood.rs)
    pub fn with_state(
        state: std::path::PathBuf,
        get: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, String> {
        let live = match get("GN_COLLECT_LIVE").as_deref() {
            None | Some("") => false,
            Some("1") => true,
            Some(_) => return Err("GN_COLLECT_LIVE 는 1 이거나 없어야 한다".into()),
        };
        let base = get("GN_COLLECT_SD_BASE")
            .filter(|s| !s.trim().is_empty())
            .ok_or("GN_COLLECT_SD_BASE 가 없다 — 기본값은 없다(가짜 포털 주소를 준다)")?;
        let u = Url::parse(&base).map_err(|e| format!("GN_COLLECT_SD_BASE 를 못 읽었다: {e}"))?;
        if !u.username().is_empty()
            || u.password().is_some()
            || u.query().is_some()
            || u.fragment().is_some()
        {
            return Err("GN_COLLECT_SD_BASE 에 사용자 · 쿼리를 두지 않는다".into());
        }
        if guard::loopback_url(&u) {
            if u.scheme() != "http" || u.path() != "/V2/api/" {
                return Err("GN_COLLECT_SD_BASE 는 http://127.0.0.1:포트/V2/api/ 꼴".into());
            }
        } else if !live {
            return Err(
                "GN_COLLECT_SD_BASE 가 이 컴퓨터(loopback)가 아니다 — 진짜 포털은 GN_COLLECT_LIVE=1 일 때만".into(),
            );
        } else if base != LIVE_BASE
            || u.scheme() != "https"
            || u.host_str() != Some("www.safetydata.go.kr")
            || u.port().is_some()
        {
            return Err(format!(
                "GN_COLLECT_LIVE=1 이어도 받는 주소는 {LIVE_BASE} 하나뿐이다(글자 그대로)"
            ));
        }
        let key = get("GN_COLLECT_SD_FLOODMAP_KEY")
            .filter(|k| !k.is_empty())
            .ok_or("GN_COLLECT_SD_FLOODMAP_KEY 가 없다 — 키 파일은 읽지 않는다")?;
        Ok(Self {
            state,
            base,
            key,
            verify_tls: guard::verify_tls(get("DISABLE_SSL_VERIFICATION").as_deref()),
        })
    }

    fn mask(&self, s: &str) -> String {
        let enc = kma::encode(&[("k", self.key.clone())])[2..].to_string();
        s.replace(&self.key, "***").replace(&enc, "***")
    }
}

/// 한 번 돈 결과(사람이 읽는 것)
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// 때가 안 됨(파일이 7일 안)
    NotDue,
    /// 파일을 썼다 — 경남 다각형 수
    Wrote(usize),
}

/// safety.run() 의 flood 갈래
pub async fn collect(p: &Portal, st: &Store, now: NaiveDateTime) -> Result<Outcome, Fail> {
    slide_why_would_raise(st)?;
    let file = st.cache.join("safety_flood.json");
    if !due(&file, now)? {
        return Ok(Outcome::NotDue);
    }
    let rows = pages(p, st, now).await.map_err(|e| match e {
        Fail::Py(m) => Fail::Py(p.mask(&m)),
        Fail::Io(m) => Fail::Io(p.mask(&m)),
        e => e,
    })?;
    let out = parse_flood(&rows)?;
    let n = out.len();
    let text = compact(&Val::List(out));
    std::fs::create_dir_all(&st.cache).map_err(|e| Fail::Io(e.to_string()))?;
    std::fs::write(&file, text).map_err(|e| Fail::Io(e.to_string()))?;
    Ok(Outcome::Wrote(n))
}

/// 설정 한 줄 — 없음 · JSON 아님은 None(파이썬 판 기본값)
fn setting(st: &Store, key: &str) -> Result<Option<Val>, Fail> {
    let raw: Option<String> = st
        .con
        .query_row("SELECT value FROM setting WHERE key=?", [key], |r| r.get(0))
        .optional()?;
    let Some(t) = raw else { return Ok(None) };
    match pyjson::loads(&t) {
        Ok(v) => Ok(Some(v)),
        Err(pyjson::Error::Decode(_)) => Ok(None),
        Err(pyjson::Error::Unsupported(why)) => Err(Fail::Unsupported(why)),
    }
}

/// `slide_why()` — 값은 flood 와 상관없지만 예외면 파이썬 판 run 이 통째로 멈춘다.
/// 설정 sd_slide 가 참인 dict 아님 → AttributeError. mode 가 "on" 이 아니면 특보 스냅숏을 읽는다 — 그 꼴이 깨끗하지 않으면 따라 하지 않는다.
fn slide_why_would_raise(st: &Store) -> Result<(), Fail> {
    let mode = match setting(st, "sd_slide")? {
        Some(Val::Obj(items)) => items
            .iter()
            .rev()
            .find(|(k, _)| k == "mode")
            .map(|(_, v)| v.clone()),
        Some(v) if v.truthy() => {
            return Err(Fail::Py(format!(
                "'{}' object has no attribute 'get'",
                v.type_name()
            )));
        }
        _ => None,
    };
    if mode == Some(Val::Str("on".into())) {
        return Ok(());
    }
    let payload: Option<String> = st
        .con
        .query_row(
            "SELECT payload FROM snapshot WHERE kind='alerts' ORDER BY base_time DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(|_| Fail::Unsupported("특보 스냅숏 payload 가 글이 아니다"))?;
    let Some(payload) = payload else {
        return Ok(());
    };
    let unclean = Fail::Unsupported("특보 스냅숏 꼴이 파이썬 판이 그대로 읽는 꼴이 아니다");
    let Ok(Val::Obj(data)) = pyjson::loads(&payload) else {
        return Err(unclean);
    };
    let groups = data.iter().rev().find(|(k, _)| k == "groups");
    let Some((_, Val::List(groups))) = groups else {
        return Err(unclean);
    };
    for g in groups {
        let Val::Obj(_) = g else { return Err(unclean) };
        let sea = g.get("sea").is_some_and(Val::truthy);
        if !sea && !matches!(g.get("name"), Some(Val::Str(_))) {
            return Err(unclean);
        }
    }
    Ok(())
}

/// `_due("flood", now)` — 갓 켠 파이썬 판: 파일이 있으면 그 수정 시각(`datetime.fromtimestamp` — 이 컴퓨터 시간대, 마이크로초)
fn due(file: &Path, now: NaiveDateTime) -> Result<bool, Fail> {
    let Ok(meta) = std::fs::metadata(file) else {
        return Ok(true);
    };
    let m = meta.modified().map_err(|e| Fail::Io(e.to_string()))?;
    let d = m
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| Fail::Unsupported("1970 앞 파일 시각"))?;
    // fromtimestamp 는 마이크로초로 반올림(짝수 쪽)
    let (secs, nanos) = (d.as_secs() as i64, d.subsec_nanos() as i64);
    let (q, r) = (nanos / 1000, nanos % 1000);
    let micros = if r > 500 || (r == 500 && q % 2 == 1) {
        q + 1
    } else {
        q
    };
    let at = chrono::DateTime::from_timestamp(secs, 0)
        .ok_or(Fail::Unsupported("파일 시각"))?
        .with_timezone(&chrono::Local)
        .naive_local()
        + Duration::microseconds(micros);
    Ok(now - at >= Duration::minutes(EVERY_MIN - 1))
}

/// `_calls("flood", now)` — 오늘 호출 수
fn calls(st: &Store, ymd: &str) -> Result<i64, Fail> {
    let d = match setting(st, "sd_calls_flood")? {
        Some(Val::Obj(items)) => items,
        Some(v) if v.truthy() => {
            return Err(Fail::Py(format!(
                "'{}' object has no attribute 'get'",
                v.type_name()
            )));
        }
        _ => return Ok(0),
    };
    let get = |k: &str| d.iter().rev().find(|(a, _)| a == k).map(|(_, v)| v);
    if get("ymd") != Some(&Val::Str(ymd.to_string())) {
        return Ok(0);
    }
    match get("n") {
        None => Ok(0),
        Some(Val::Int(s)) => s
            .parse()
            .map_err(|_| Fail::Unsupported("호출 수가 i64 를 넘는다")),
        Some(Val::Bool(b)) => Ok(i64::from(*b)),
        // 실수면 파이썬 판은 실수로 더해 적는다 — 따라 하지 않는다. 글 · None 은 `>=` 에서 TypeError
        Some(Val::Float(_)) => Err(Fail::Unsupported("호출 수가 실수")),
        Some(v) => Err(Fail::Py(format!(
            "'>=' not supported between instances of '{}' and 'int'",
            v.type_name()
        ))),
    }
}

/// `_pages(cli, "flood", now)` — 전체 쪽(1000행씩)
async fn pages(p: &Portal, st: &Store, now: NaiveDateTime) -> Result<Vec<Val>, Fail> {
    let t = StdDuration::from_secs(60); // httpx.AsyncClient(timeout=60)
    let http = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(t)
        .read_timeout(t)
        .danger_accept_invalid_certs(!p.verify_tls)
        .redirect(redirect::Policy::none()) // httpx AsyncClient 는 따라가지 않는다 → raise_for_status
        .build()
        .map_err(|e| Fail::Io(e.to_string()))?;
    let ymd = now.format("%Y%m%d").to_string();
    let mut out = Vec::new();
    let mut page: i64 = 1;
    let mut total: Option<i64> = None;
    while total.is_none_or(|t| (page - 1) * 1000 < t) {
        let n = calls(st, &ymd)?;
        if n >= STOP_AT {
            return Err(Fail::Py(format!("오늘 {n}건 — 내일까지 멈춤")));
        }
        st.put_setting(
            "sd_calls_flood",
            &Val::Obj(vec![
                ("ymd".into(), Val::Str(ymd.clone())),
                ("n".into(), pyjson::int(n + 1)),
            ]),
        )?;
        let url = format!(
            "{}{API}?{}",
            p.base,
            kma::encode(&[
                ("serviceKey", p.key.clone()),
                ("returnType", "json".into()),
                ("numOfRows", "1000".into()),
                ("pageNo", page.to_string()),
            ])
        );
        let resp = http
            .get(&url)
            .send()
            .await
            .map_err(|e| Fail::Io(format!("요청 실패: {}", e.without_url())))?;
        let status = resp.status();
        let body = resp
            .bytes()
            .await
            .map_err(|e| Fail::Io(format!("본문 실패: {}", e.without_url())))?;
        if !status.is_success() {
            return Err(Fail::Py(format!("HTTP {}", status.as_u16())));
        }
        let j = json_of(&body)?;
        let Val::Obj(_) = &j else {
            return Err(Fail::Py(format!(
                "'{}' object has no attribute 'get'",
                j.type_name()
            )));
        };
        let h = j.get("header").filter(|h| h.truthy());
        let code = match h {
            None => None,
            Some(h @ Val::Obj(_)) => h.get("resultCode"),
            Some(h) => {
                return Err(Fail::Py(format!(
                    "'{}' object has no attribute 'get'",
                    h.type_name()
                )));
            }
        };
        if code != Some(&Val::Str("00".into())) {
            return Err(Fail::Py("결과 코드가 00 이 아니다".into()));
        }
        // out += j.get("body") or []
        match j.get("body") {
            Some(b) if !b.truthy() => {}
            None => {}
            Some(Val::List(v)) => out.extend(v.iter().cloned()),
            // dict · 글이면 열쇠 · 글자가 붙어 parse_flood 에서 AttributeError — 그 전에 쪽은 다 받는다
            Some(Val::Obj(items)) => out.extend(items.iter().map(|(k, _)| Val::Str(k.clone()))),
            Some(Val::Str(s)) => out.extend(s.chars().map(|c| Val::Str(c.to_string()))),
            Some(v) => {
                return Err(Fail::Py(format!(
                    "'{}' object is not iterable",
                    v.type_name()
                )));
            }
        }
        let tc = j.get("totalCount").filter(|v| v.truthy());
        total = Some(match tc {
            None => 0,
            Some(Val::Str(s)) if !s.is_ascii() => {
                return Err(Fail::Unsupported("totalCount 글에 ASCII 밖 글자"));
            }
            Some(v) => py_int(v)?,
        });
        page += 1;
    }
    Ok(out)
}

/// httpx `r.json()` — 바이트 → json.loads(UTF-8, BOM 은 뗀다). UTF-16/32 는 파이썬 판이 읽는다 — 따라 하지 않는다.
fn json_of(body: &[u8]) -> Result<Val, Fail> {
    let b = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
    if body.starts_with(b"\xff\xfe")
        || body.starts_with(b"\xfe\xff")
        || body.iter().take(4).any(|c| *c == 0)
    {
        return Err(Fail::Unsupported("UTF-16/32 로 보이는 응답"));
    }
    let t = std::str::from_utf8(b).map_err(|_| Fail::Py("UnicodeDecodeError".into()))?;
    match pyjson::loads(t) {
        Ok(v) => Ok(v),
        Err(pyjson::Error::Decode(m)) => Err(Fail::Py(m)),
        Err(pyjson::Error::Unsupported(why)) => Err(Fail::Unsupported(why)),
    }
}

/// 파이썬 `str.split()` 의 ASCII 공백(\x1c~\x1f 도)
fn py_split(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| {
        matches!(
            c,
            ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r' | '\x1c'..='\x1f'
        )
    })
    .filter(|t| !t.is_empty())
}

/// `re.findall(r"\(([^()]+)\)", geom)`
fn rings(geom: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let b = geom.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'(' {
            let j = b[i + 1..].iter().position(|c| *c == b'(' || *c == b')');
            if let Some(k) = j
                && k > 0
                && b[i + 1 + k] == b')'
            {
                out.push(&geom[i + 1..i + 1 + k]);
                i = i + 1 + k + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// 파이썬 `round(x, 5)` — 정확한 10진 값에서 반올림(같은 거리는 짝수 쪽, 실제로는 생기지 않는다)
fn round5(x: f64) -> f64 {
    format!("{x:.5}").parse().expect("수")
}

/// safety._ll — 웹 메르카토르 → 경위도. 파이썬 `math.exp` 가 넘치면 OverflowError.
fn ll(x: f64, y: f64) -> Result<(f64, f64), Fail> {
    let pi = std::f64::consts::PI;
    let e = (y / 6378137.0).exp();
    if e.is_infinite() {
        return Err(Fail::Py("math range error".into()));
    }
    Ok((
        round5(x / 6378137.0 * 180.0 / pi),
        round5((2.0 * e.atan() - pi / 2.0) * 180.0 / pi),
    ))
}

fn sigun_of_code(code: Option<&Val>) -> Val {
    let c = match code {
        Some(v) if v.truthy() => v.py_str(),
        _ => String::new(),
    };
    let look = |n: usize| -> Option<&str> {
        let k = py::head(&c, n);
        SGG.iter().find(|(a, _)| *a == k).map(|(_, b)| *b)
    };
    match look(4).or_else(|| look(5)) {
        Some(s) => Val::Str(s.into()),
        None => Val::Null,
    }
}

/// safety.parse_flood — 경남(시도 48) 침수흔적 다각형
fn parse_flood(rows: &[Val]) -> Result<Vec<Val>, Fail> {
    let mut out = Vec::new();
    for x in rows {
        let Val::Obj(_) = x else {
            return Err(Fail::Py(format!(
                "'{}' object has no attribute 'get'",
                x.type_name()
            )));
        };
        let get = |k: &str| x.get(k);
        let ctpv = get("STDG_CTPV_CD").cloned().unwrap_or(Val::Null).py_str();
        if ctpv != "48" {
            continue;
        }
        let geom = match get("GEOM") {
            Some(v) if !v.truthy() => "",
            None => "",
            Some(Val::Str(s)) => s.as_str(),
            Some(_) => {
                return Err(Fail::Py("expected string or bytes-like object".into()));
            }
        };
        if !geom.is_ascii() {
            return Err(Fail::Unsupported("GEOM 에 ASCII 밖 글자"));
        }
        let mut rs = Vec::new();
        for ring in rings(geom) {
            let mut pts: Vec<(f64, f64)> = Vec::new();
            for pair in ring.split(',') {
                let toks: Vec<&str> = py_split(pair).collect();
                let [a, b] = toks[..] else { continue };
                let (Some(a), Some(b)) = (py::float(a), py::float(b)) else {
                    continue;
                };
                if !a.is_finite() || !b.is_finite() {
                    return Err(Fail::Unsupported("GEOM 좌표가 inf · nan"));
                }
                let p = ll(a, b)?;
                if pts.last() != Some(&p) {
                    pts.push(p);
                }
            }
            if pts.len() >= 3 {
                rs.push(Val::List(
                    pts.into_iter()
                        .map(|(a, b)| Val::List(vec![Val::Float(a), Val::Float(b)]))
                        .collect(),
                ));
            }
        }
        if rs.is_empty() {
            continue;
        }
        let or_none = |k: &str| get(k).cloned().unwrap_or(Val::Null);
        let cs = match get("FLDN_CS_DTL_NM") {
            Some(v) if !v.truthy() => Val::Str(String::new()),
            None => Val::Str(String::new()),
            Some(Val::Str(s)) => Val::Str(py::head(s, 80).to_string()),
            Some(Val::List(v)) => Val::List(v.iter().take(80).cloned().collect()),
            Some(v) => {
                return Err(Fail::Py(format!(
                    "'{}' object is not subscriptable",
                    v.type_name()
                )));
            }
        };
        let fmt = |k: &str| match get(k) {
            Some(v) if v.truthy() => v.py_str(),
            _ => String::new(),
        };
        out.push(Val::Obj(vec![
            ("r".into(), Val::List(rs)),
            ("yr".into(), or_none("FLDN_YR")),
            ("nm".into(), or_none("FLDN_DST_NM")),
            ("dep".into(), or_none("FLDN_DOWA")),
            ("sigun".into(), sigun_of_code(get("STDG_SGG_CD"))),
            ("cs".into(), cs),
            (
                "d".into(),
                Val::Str(format!("{}~{}", fmt("FLDN_BGNG_YMD"), fmt("FLDN_END_YMD"))),
            ),
        ]));
    }
    if out.iter().any(Val::has_lone) {
        return Err(Fail::Unsupported(
            "짝 없는 서로게이트(파이썬 판은 파일을 비운 채 멈춘다)",
        ));
    }
    Ok(out)
}

/// `json.dumps(v, ensure_ascii=False, separators=(",", ":"))`
fn compact(v: &Val) -> String {
    match v {
        Val::List(xs) => format!("[{}]", xs.iter().map(compact).collect::<Vec<_>>().join(",")),
        Val::Obj(kv) => format!(
            "{{{}}}",
            kv.iter()
                .map(|(k, x)| format!("{}:{}", Val::Str(k.clone()).dumps(), compact(x)))
                .collect::<Vec<_>>()
                .join(",")
        ),
        other => other.dumps(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
        let v: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| v.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone())
    }

    #[test]
    fn opens_only_loopback_or_the_literal_portal() {
        let d = std::env::temp_dir().join(format!("gn-sd-{}", std::process::id()));
        let s = d.to_str().expect("경로");
        let base = |b: &str, live: Option<&str>| {
            let mut p = vec![
                ("GN_COLLECT_STATE", s),
                ("GN_COLLECT_SD_BASE", b),
                ("GN_COLLECT_SD_FLOODMAP_KEY", "fake"),
            ];
            if let Some(l) = live {
                p.push(("GN_COLLECT_LIVE", l));
            }
            Portal::from_env(env(&p))
        };
        assert!(base("http://127.0.0.1:8865/V2/api/", None).is_ok());
        for bad in [
            "http://127.0.0.1:8865/",
            "http://127.0.0.1:8865/V2/api/?x=1",
            "http://u@127.0.0.1:8865/V2/api/",
            "https://www.safetydata.go.kr/V2/api/",
            "http://127.0.0.1.nip.io:8865/V2/api/",
            "http://10.0.0.1/V2/api/",
        ] {
            assert!(base(bad, None).is_err(), "{bad}");
        }
        assert!(base(LIVE_BASE, Some("1")).is_ok());
        for bad in [
            "https://www.safetydata.go.kr/V2/api",
            "https://www.safetydata.go.kr:443/V2/api/",
            "http://www.safetydata.go.kr/V2/api/",
            "https://WWW.safetydata.go.kr/V2/api/",
            "https://evil.example/V2/api/",
        ] {
            assert!(base(bad, Some("1")).is_err(), "{bad}");
        }
        assert!(base(LIVE_BASE, Some("true")).is_err());
        // 키 없음
        assert!(
            Portal::from_env(env(&[
                ("GN_COLLECT_STATE", s),
                ("GN_COLLECT_SD_BASE", "http://127.0.0.1:8865/V2/api/")
            ]))
            .is_err()
        );
    }

    #[test]
    fn findall_and_mercator() {
        assert_eq!(
            rings("MULTIPOLYGON(((1 2,3 4),(5 6)),((7 8)))x(y)()"),
            ["1 2,3 4", "5 6", "7 8", "y"]
        );
        // 파이썬 3.13 으로 잰 값: safety._ll(14200000.0, 4200000.0)
        assert_eq!(
            ll(14200000.0, 4200000.0).expect("ll"),
            (127.56077, 35.26535)
        );
        assert!(ll(0.0, 1e10).is_err());
    }

    #[test]
    fn sigun_codes() {
        assert_eq!(
            sigun_of_code(Some(&Val::Str("48121".into()))),
            Val::Str("창원".into())
        );
        assert_eq!(
            sigun_of_code(Some(&pyjson::int(48170))),
            Val::Str("진주".into())
        );
        assert_eq!(sigun_of_code(Some(&Val::Str("11000".into()))), Val::Null);
        assert_eq!(sigun_of_code(None), Val::Null);
    }
}
