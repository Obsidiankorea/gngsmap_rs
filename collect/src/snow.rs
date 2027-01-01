//! 적설 수집 — 파이썬 판 app/snow.py(`collect` 와 그것이 부르는 parse_stations · parse_values · _alert_snow · pty_by_emd · _pty ·
//! _stations · build).
//!
//! 스냅숏(`snapshot('snow')`)과 지점 목록 설정(`snow_stn`)은 파이썬 `json.dumps` 글 그대로 — dict 차례(같은 이름은 처음 자리 ·
//! 마지막 값)까지 맞추려고 값을 `pyjson::Val` 로 들고 다닌다. 설정 · 특보 스냅숏이 파이썬 판이 쓰는 모양과 다르면(손으로 고친 것)
//! 같은 결과를 장담 못 해 `Unsupported` 로 멈춘다.

use std::sync::LazyLock;

use chrono::{Datelike, Duration, NaiveDateTime, Timelike};
use rusqlite::OptionalExtension;

use crate::{
    Ctx, Fail,
    gridrain::odam_slots,
    gridstore,
    kma::KmaError,
    py,
    pyjson::{self, Val},
};

const P_STN: &str = "/api/typ01/url/stn_snow.php";
const P_SD: &str = "/api/typ01/url/kma_snow1.php";
const MT_HT: f64 = 500.0;
const NOISE: f64 = 0.5;

/// 법정동코드 앞 5자리 → 시군
const LAW_SIGUN: [(&str, &str); 22] = [
    ("48121", "창원"),
    ("48123", "창원"),
    ("48125", "창원"),
    ("48127", "창원"),
    ("48129", "창원"),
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

/// {지점: cm} — 차례 있는 dict
type Values = Vec<(String, Option<f64>)>;

/// 시군 → [(읍면동, X, Y)]
type SigunGrids = Vec<(String, Vec<(String, i64, i64)>)>;

/// 파이썬 dict 처럼 — 같은 열쇠면 처음 자리에 마지막 값
fn put<T>(v: &mut Vec<(String, T)>, k: &str, x: T) {
    match v.iter_mut().find(|(kk, _)| kk == k) {
        Some(slot) => slot.1 = x,
        None => v.push((k.to_string(), x)),
    }
}

fn find<'a, T>(v: &'a [(String, T)], k: &str) -> Option<&'a T> {
    v.iter().find(|(kk, _)| kk == k).map(|(_, x)| x)
}

/// 파이썬 `str.isdigit()` — ASCII 숫자만 옮겼다. 유니코드 숫자류가 섞이면 멈춘다.
fn isdigit(s: &str) -> Result<bool, Fail> {
    if s.chars().any(|c| !c.is_ascii() && c.is_numeric()) {
        return Err(Fail::Unsupported("적설 글에 유니코드 숫자"));
    }
    Ok(!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

/// 파이썬 `float(s)` — 유니코드 숫자류는 py::float 가 받지 않으므로 멈춘다
fn pyfloat(s: &str) -> Result<Option<f64>, Fail> {
    if s.chars().any(|c| !c.is_ascii() && c.is_numeric()) {
        return Err(Fail::Unsupported("적설 글에 유니코드 숫자"));
    }
    Ok(py::float(s))
}

fn fl(x: f64) -> Val {
    Val::Float(x)
}

fn opt_fl(x: Option<f64>) -> Val {
    x.map_or(Val::Null, Val::Float)
}

/// snow.parse_stations — 경남(LAW 48…)만, {지점: 묶음}
pub fn parse_stations(text: &str) -> Result<Vec<(String, Val)>, Fail> {
    let mut out = Vec::new();
    for line in py::splitlines(text) {
        let f = py::split_ws(line);
        if f.is_empty() || line.starts_with('#') || !isdigit(f[0])? || f.len() < 9 {
            continue;
        }
        let law = f[f.len() - 1];
        let Some(sg) = LAW_SIGUN
            .iter()
            .find(|(k, _)| *k == py::head(law, 5))
            .map(|(_, s)| *s)
        else {
            continue;
        };
        let (Some(ht), Some(lon), Some(lat)) = (pyfloat(f[4])?, pyfloat(f[1])?, pyfloat(f[2])?)
        else {
            continue;
        };
        let row = pyjson::obj([
            ("stn", pyjson::s(f[0])),
            ("name", pyjson::s(&f[6..f.len() - 2].join(" "))),
            ("sigun", pyjson::s(sg)),
            ("lon", fl(lon)),
            ("lat", fl(lat)),
            ("ht", fl(ht)),
            ("mt", Val::Bool(ht >= MT_HT)),
            ("sp", pyjson::s(f[3])),
        ]);
        put(&mut out, f[0], row);
    }
    Ok(out)
}

/// snow.parse_values — (첫 TM, {지점: cm}). 음수 · 못 읽음은 None.
pub fn parse_values(text: &str) -> Result<(Option<String>, Values), Fail> {
    let (mut tm, mut out): (Option<String>, Values) = (None, Vec::new());
    for line in py::splitlines(text) {
        if line.starts_with('#') || !line.contains(',') {
            continue;
        }
        let f: Vec<&str> = line.split(',').map(py::strip).collect();
        if f.len() < 7 || !isdigit(f[1])? {
            continue;
        }
        if tm.as_deref().is_none_or(str::is_empty) {
            tm = Some(f[0].to_string());
        }
        let v = pyfloat(f[6])?;
        put(&mut out, f[1], v.filter(|v| *v >= 0.0));
    }
    Ok((tm, out))
}

fn bad_alerts() -> Fail {
    Fail::Unsupported("특보 스냅숏 모양이 파이썬 판이 쓰는 것과 다르다")
}

fn str_of(v: Option<&Val>, default: &'static str) -> Result<String, Fail> {
    match v {
        None => Ok(default.into()),
        Some(Val::Str(s)) => Ok(s.clone()),
        Some(_) => Err(bad_alerts()),
    }
}

fn list_of(v: Option<&Val>) -> Result<&[Val], Fail> {
    match v {
        None => Ok(&[]),
        Some(Val::List(l)) => Ok(l),
        Some(_) => Err(bad_alerts()),
    }
}

/// snow._alert_snow — 최신 특보 스냅숏에서 대설 특보 · 예비특보 시군
fn alert_snow(cx: &Ctx<'_>) -> Result<Vec<String>, Fail> {
    let raw: Option<String> = cx
        .st
        .con
        .query_row(
            "SELECT payload FROM snapshot WHERE kind=? ORDER BY base_time DESC LIMIT 1",
            ["alerts"],
            |r| r.get(0),
        )
        .optional()?;
    // (db.latest_snapshot("alerts") or {}).get("data") or {} — data 는 payload 를 읽은 것
    let data = match raw {
        None => Val::Obj(Vec::new()),
        Some(t) => match pyjson::loads(&t) {
            Ok(v) if v.truthy() => v,
            Ok(_) => Val::Obj(Vec::new()),
            Err(_) => return Err(bad_alerts()),
        },
    };
    let Val::Obj(_) = data else {
        return Err(bad_alerts());
    };
    let mut sg: Vec<String> = Vec::new();
    for g in list_of(data.get("groups"))? {
        let Val::Obj(_) = g else {
            return Err(bad_alerts());
        };
        if str_of(g.get("name"), "")?.contains("대설") && !g.get("sea").is_some_and(Val::truthy) {
            for s in list_of(g.get("siguns"))? {
                let Val::Str(s) = s else {
                    return Err(bad_alerts());
                };
                sg.push(s.clone());
            }
        }
    }
    for p in list_of(data.get("pending"))? {
        let Val::Obj(_) = p else {
            return Err(bad_alerts());
        };
        if str_of(p.get("name"), "")?.contains("대설") {
            match p.get("sigun") {
                Some(Val::Str(s)) if !s.is_empty() => sg.push(s.clone()),
                Some(v) if v.truthy() => return Err(bad_alerts()),
                _ => {}
            }
        }
    }
    sg.sort();
    sg.dedup();
    Ok(sg)
}

/// regions.grids() 의 sigun_grids — 파일 차례 그대로(serde_json 은 이름순으로 바꾼다)
static SIGUN_GRIDS: LazyLock<SigunGrids> = LazyLock::new(|| {
    let g = pyjson::loads(include_str!("../../server/data/gyeongnam_grids.json"))
        .expect("gyeongnam_grids.json");
    let Some(Val::Obj(sg)) = g.get("sigun_grids") else {
        panic!("sigun_grids");
    };
    sg.iter()
        .map(|(sig, items)| {
            let Val::List(items) = items else {
                panic!("목록")
            };
            let cells = items
                .iter()
                .map(|it| {
                    let (Some(Val::Str(emd)), Some(Val::List(xy))) = (it.get("emd"), it.get("xy"))
                    else {
                        panic!("emd · xy")
                    };
                    let n = |v: &Val| match v {
                        Val::Int(s) => s.parse::<i64>().expect("정수"),
                        _ => panic!("정수"),
                    };
                    (emd.clone(), n(&xy[0]), n(&xy[1]))
                })
                .collect();
            (sig.clone(), cells)
        })
        .collect()
});

/// 강수형태 한 시군 — snow · mix · rain 읍면동
type Pty = Vec<(String, [Vec<String>; 3])>;

/// snow.pty_by_emd(vals, width=149) — forecast._pick 차례 그대로
fn pty_by_emd(vals: &[f64]) -> Result<Pty, Fail> {
    const WIDTH: i64 = 149;
    let mut out: Pty = Vec::new();
    for (sg, cells) in SIGUN_GRIDS.iter() {
        // _pick: {읍면동: 값} — 같은 읍면동이면 처음 자리에 마지막 값
        let mut emds: Vec<(String, f64)> = Vec::new();
        for (emd, x, y) in cells {
            let i = (y - 1) * WIDTH + (x - 1);
            if i >= 0 && (i as usize) < vals.len() {
                let v = vals[i as usize];
                put(&mut emds, emd, if v <= -90.0 { 0.0 } else { v });
            }
        }
        if emds.is_empty() {
            continue;
        }
        for (emd, v) in emds {
            // `v and v > 0` → PTY_KIND.get(int(v))
            if v != 0.0 && v > 0.0 {
                if v.is_infinite() {
                    return Err(Fail::Py("cannot convert float infinity to integer".into()));
                }
                let k = match v.trunc() {
                    1.0 | 5.0 => Some(2),
                    2.0 | 6.0 => Some(1),
                    3.0 | 7.0 => Some(0),
                    _ => None,
                };
                if let Some(k) = k {
                    let slot = match out.iter_mut().position(|(s, _)| s == sg) {
                        Some(p) => p,
                        None => {
                            out.push((sg.clone(), Default::default()));
                            out.len() - 1
                        }
                    };
                    out[slot].1[k].push(emd);
                }
            }
        }
    }
    Ok(out)
}

fn pty_val(p: &Pty) -> Val {
    Val::Obj(
        p.iter()
            .map(|(sg, [snow, mix, rain])| {
                let l = |v: &Vec<String>| Val::List(v.iter().map(|e| pyjson::s(e)).collect());
                (
                    sg.clone(),
                    pyjson::obj([("snow", l(snow)), ("mix", l(mix)), ("rain", l(rain))]),
                )
            })
            .collect(),
    )
}

/// 경남 상자(grids.json dfs bbox, 행 남→북) 5km 칸마다 한 글자 — 0 없음 · 1 눈 · 2 비/눈 · 3 비(지도가 격자 단위로 칠한다).
/// 전체 격자 크기가 아니면 빈 글(화면은 읍면동 방식으로 물러선다)
fn pty_cells(vals: &[f64]) -> String {
    gridstore::crop_dfs(vals).map_or_else(
        |_| String::new(),
        |g| {
            g.iter()
                .map(|v| match v.trunc() {
                    3.0 | 7.0 => '1',
                    2.0 | 6.0 => '2',
                    1.0 | 5.0 => '3',
                    _ => '0',
                })
                .collect()
        },
    )
}

/// 예측 강수형태 칸 — pty_cells 에 눈날림을 나눈 것: 4 눈날림 · 5 빗방울눈날림. 눈이 끼인 칸이 없으면 빈 글
fn fc_cells(vals: &[f64]) -> String {
    let s: String = gridstore::crop_dfs(vals).map_or_else(
        |_| String::new(),
        |g| {
            g.iter()
                .map(|v| match v.trunc() {
                    3.0 => '1',
                    2.0 => '2',
                    1.0 | 5.0 => '3',
                    7.0 => '4',
                    6.0 => '5',
                    _ => '0',
                })
                .collect()
        },
    );
    if s.contains(['1', '2', '4', '5']) {
        s
    } else {
        String::new()
    }
}

/// 가장 최근 실황 강수형태 — (시각, 읍면동마다, 5km 칸마다)
type PtyNow = (Option<String>, Pty, String);

/// snow._pty — 가장 최근 실황 PTY
async fn pty(cx: &Ctx<'_>) -> Result<Result<PtyNow, KmaError>, Fail> {
    for t in odam_slots(cx.now) {
        let tm = t.format("%Y%m%d%H%M").to_string();
        let text = match cx
            .kma
            .fetch_text(
                cx.st,
                "/api/typ01/cgi-bin/url/nph-dfs_odam_grd",
                &[("tmfc", tm.clone()), ("vars", "PTY".into())],
                false,
            )
            .await
        {
            Ok(t) => t,
            Err(e) => return Ok(Err(e)),
        };
        let vals = gridstore::parse_grid(&text);
        // 전부 -99 인 격자도 못 받은 것이다('눈 · 비 없음' 이 아니다) — 앞 칸을 묻는다
        if !gridstore::empty(&vals) {
            return Ok(Ok((Some(tm), pty_by_emd(&vals)?, pty_cells(&vals))));
        }
    }
    Ok(Ok((None, Vec::new(), String::new())))
}

fn bad_setting() -> Fail {
    Fail::Unsupported("설정 snow_stn 모양이 파이썬 판이 쓰는 것과 다르다")
}

/// 설정에서 되살린 지점 목록 — {지점: 묶음} 이고 묶음마다 sigun(글) · mt · name 이 있어야 한다
fn rows_of(v: &Val) -> Result<Vec<(String, Val)>, Fail> {
    let Val::Obj(items) = v else {
        return Err(bad_setting());
    };
    for (_, s) in items {
        match (s, s.get("sigun"), s.get("mt"), s.get("name")) {
            (Val::Obj(_), Some(Val::Str(_)), Some(_), Some(_)) => {}
            _ => return Err(bad_setting()),
        }
    }
    Ok(items.clone())
}

/// snow._stations — 하루 한 번 지점 목록, 못 받으면 어제 것
async fn stations(cx: &Ctx<'_>) -> Result<Vec<(String, Val)>, Fail> {
    let day = cx.now.format("%Y-%m-%d").to_string();
    // get_setting("snow_stn", None) or {}
    let got = match cx.st.setting("snow_stn")? {
        Some(Some(v)) if v.truthy() => v,
        _ => Val::Obj(Vec::new()),
    };
    let Val::Obj(_) = got else {
        return Err(bad_setting());
    };
    let rows = got.get("rows").filter(|r| r.truthy());
    if got.get("day") == Some(&pyjson::s(&day))
        && let Some(r) = rows
    {
        return rows_of(r);
    }
    // 실패하면 어제 것을 쓴다(파이썬 판은 log.warning)
    if let Ok(text) = cx
        .kma
        .fetch_text(
            cx.st,
            P_STN,
            &[
                ("mode", "0".into()),
                ("tm", cx.now.format("%Y%m%d%H%M").to_string()),
            ],
            false,
        )
        .await
    {
        let fresh = parse_stations(&text)?;
        if !fresh.is_empty() {
            let v = pyjson::obj([("day", pyjson::s(&day)), ("rows", Val::Obj(fresh.clone()))]);
            cx.st.put_setting("snow_stn", &v)?;
            return Ok(fresh);
        }
    }
    if let Some(r) = rows {
        return rows_of(r);
    }
    Err(KmaError("적설 지점 목록을 못 받았다(아직 한 번도)".into()).into())
}

fn num(v: &Val) -> f64 {
    match v {
        Val::Float(f) => *f,
        _ => 0.0,
    }
}

/// `(x or 0)` — 여기 값은 float 또는 None 뿐
fn or0(v: Option<&Val>) -> f64 {
    v.map_or(0.0, num)
}

fn cut(v: Option<f64>) -> Val {
    match v {
        None => Val::Null,
        Some(v) if v < NOISE => fl(0.0),
        Some(v) => fl(v),
    }
}

/// snow.build — 화면 · AI 가 읽는 모양
fn build(
    stns: &[(String, Val)],
    tot: &Values,
    more: &[(String, Values)],
    alert: &[String],
    tm: Option<&str>,
    pty: &Pty,
    pty_tm: Option<&str>,
) -> Val {
    let more_of = |key: &str, k: &str| -> Option<f64> {
        find(more, key).and_then(|m| find(m, k).copied().flatten())
    };
    let mut rows: Vec<Val> = Vec::new();
    for (k, s) in stns {
        let Some(sd) = find(tot, k) else {
            continue;
        };
        let Val::Obj(base) = s else {
            unreachable!("rows_of · parse_stations 가 묶음만 준다")
        };
        let mut r = base.clone();
        put(&mut r, "sd", opt_fl(*sd));
        put(&mut r, "d3", cut(more_of("d3", k)));
        put(&mut r, "d24", cut(more_of("d24", k)));
        put(&mut r, "day", cut(more_of("day", k)));
        rows.push(Val::Obj(r));
    }
    // rows.sort(key=lambda r: -(r["sd"] or 0)) — 안정 정렬, NaN 은 없다
    rows.sort_by(|a, b| {
        let ka = -or0(a.get("sd"));
        let kb = -or0(b.get("sd"));
        ka.partial_cmp(&kb).unwrap_or(std::cmp::Ordering::Equal)
    });
    let truthy = |r: &Val, k: &str| r.get(k).is_some_and(Val::truthy);
    let sigun = |r: &Val| match r.get("sigun") {
        Some(Val::Str(s)) => s.clone(),
        _ => unreachable!("rows_of 가 걸렀다"),
    };
    let mut sig: Vec<(String, Vec<(String, Val)>)> = Vec::new();
    for r in &rows {
        if truthy(r, "mt") || r.get("sd") == Some(&Val::Null) {
            continue;
        }
        let sg = sigun(r);
        let replace = match find(&sig, &sg) {
            None => true,
            Some(b) => or0(r.get("sd")) > or0(find(b, "sd")),
        };
        if replace {
            let g = |k: &str| r.get(k).cloned().unwrap_or(Val::Null);
            put(
                &mut sig,
                &sg,
                vec![
                    ("sd".into(), g("sd")),
                    ("d3".into(), g("d3")),
                    ("d24".into(), g("d24")),
                    ("stn".into(), g("name")),
                ],
            );
        }
    }
    for r in &rows {
        if !truthy(r, "mt") && truthy(r, "d24") {
            let sg = sigun(r);
            if let Some(b) = sig.iter_mut().find(|(k, _)| *k == sg).map(|(_, b)| b) {
                // max(b.d24 or 0, r.d24) — 같으면 앞의 것
                let cur = or0(find(b, "d24"));
                let rd = num(r.get("d24").expect("d24"));
                if rd > cur {
                    put(b, "d24", fl(rd));
                } else {
                    let keep = match find(b, "d24") {
                        Some(v) if v.truthy() => v.clone(),
                        _ => pyjson::int(0),
                    };
                    put(b, "d24", keep);
                }
            }
        }
    }
    let mut falling: Vec<String> = pty
        .iter()
        .filter(|(_, [snow, mix, _])| !snow.is_empty() || !mix.is_empty())
        .map(|(s, _)| s.clone())
        .collect();
    falling.sort();
    let active =
        rows.iter().any(|r| or0(r.get("sd")) > 0.0) || !alert.is_empty() || !falling.is_empty();
    let strs = |v: &[String]| Val::List(v.iter().map(|x| pyjson::s(x)).collect());
    let siguns = Val::Obj(
        sig.into_iter()
            .filter(|(_, v)| or0(find(v, "sd")) > 0.0 || or0(find(v, "d24")) > 0.0)
            .map(|(k, v)| (k, Val::Obj(v)))
            .collect(),
    );
    pyjson::obj([
        ("tm", pyjson::opt_s(tm)),
        ("active", Val::Bool(active)),
        ("alert", strs(alert)),
        ("stations", Val::List(rows)),
        ("pty", pty_val(pty)),
        ("pty_tm", pyjson::opt_s(pty_tm)),
        ("falling", strs(&falling)),
        ("siguns", siguns),
    ])
}

async fn values(
    cx: &Ctx<'_>,
    sd: &str,
) -> Result<Result<(Option<String>, Values), KmaError>, Fail> {
    match cx
        .kma
        .fetch_text(
            cx.st,
            P_SD,
            &[("sd", sd.to_string()), ("snow", "2".into())],
            false,
        )
        .await
    {
        Ok(t) => Ok(Ok(parse_values(&t)?)),
        Err(e) => Ok(Err(e)),
    }
}

/// snow.collect
pub async fn collect(cx: &Ctx<'_>) -> Result<(), Fail> {
    let at = cx.at();
    let first = async {
        let stns = stations(cx).await?;
        let (tm, tot) = match values(cx, "tot").await? {
            Ok(v) => v,
            Err(e) => return Err(Fail::Kma(e)),
        };
        if !stns.iter().any(|(k, _)| find(&tot, k).is_some()) {
            return Err(KmaError("경남 적설 지점 값이 하나도 없다".into()).into());
        }
        Ok((stns, tm, tot))
    }
    .await;
    let (stns, tm, tot) = match first {
        Ok(v) => v,
        Err(Fail::Kma(e)) => {
            cx.st.log_collect("snow", false, &at, &e.0)?;
            return Err(Fail::Kma(e));
        }
        Err(e) => return Err(e),
    };
    let alert = alert_snow(cx)?;
    let mut errs: Vec<String> = Vec::new();
    let any_snow = stns
        .iter()
        .any(|(k, _)| find(&tot, k).copied().flatten().unwrap_or(0.0) > 0.0);
    let (mut pty_tm, mut pty_v, mut cells): PtyNow = (None, Vec::new(), String::new());
    if matches!(cx.now.month(), 11 | 12 | 1 | 2 | 3) || any_snow {
        match pty(cx).await? {
            Ok(v) => (pty_tm, pty_v, cells) = v,
            Err(e) => errs.push(format!("강수형태: {}", py::head(&e.0, 60))),
        }
    }
    let mut more: Vec<(String, Values)> = Vec::new();
    let pty_snow = pty_v
        .iter()
        .any(|(_, [snow, mix, _])| !snow.is_empty() || !mix.is_empty());
    if !alert.is_empty() || pty_snow || any_snow {
        for (sd, key) in [("3hr", "d3"), ("24h", "d24"), ("day", "day")] {
            match values(cx, sd).await? {
                Ok((_, v)) => more.push((key.to_string(), v)),
                Err(e) => errs.push(format!("{sd}: {}", py::head(&e.0, 60))),
            }
        }
    }
    let data = build(
        &stns,
        &tot,
        &more,
        &alert,
        tm.as_deref(),
        &pty_v,
        pty_tm.as_deref(),
    );
    let mut data = data;
    if let Some(now_tm) = pty_tm.as_deref() {
        // 앞으로 3시간 강수형태(초단기예측) → 지도 칩 · 지난 판과 견준 바뀜 기록 → '지금 볼 것' 상자(사용자 12-20)
        let (fc, fcg) = match pty_fc(cx).await? {
            Ok((fcs, grids)) => (fc_val(&pty_v, &fcs), grids),
            Err(e) => {
                errs.push(format!("강수형태 예측: {}", py::head(&e.0, 60)));
                (Val::Obj(Vec::new()), Vec::new())
            }
        };
        let cutoff = (cx.now - Duration::hours(2))
            .format("%Y%m%d%H%M")
            .to_string();
        let ch = changes_val(prev_snow(cx)?.as_ref(), now_tm, &pty_v, &cutoff);
        if let Val::Obj(v) = &mut data {
            v.push(("fc".into(), fc));
            // 시각마다 5km 칸 — 화면이 시군 땅에서 차지하는 비율을 센다(사용자 2027-01-01)
            if !fcg.is_empty() {
                v.push(("fcg".into(), Val::Obj(fcg)));
            }
            v.push(("changes".into(), ch));
            if !cells.is_empty() {
                v.push(("ptg".into(), pyjson::s(&cells)));
            }
        }
    }
    let base = match tm.as_deref() {
        Some(t) if !t.is_empty() => t,
        _ => &at,
    };
    cx.st.put_snapshot("snow", base, &at, &data)?;
    let Some(Val::List(rows)) = data.get("stations") else {
        unreachable!("build")
    };
    let n = rows.iter().filter(|r| or0(r.get("sd")) > 0.0).count();
    let mut msg = if n > 0 {
        format!("눈 {n}곳")
    } else {
        "눈 없음".into()
    };
    msg.push_str(&format!(" · {}곳", rows.len()));
    if let Some(Val::List(f)) = data.get("falling")
        && !f.is_empty()
    {
        let names: Vec<String> = f.iter().map(Val::py_str).collect();
        msg.push_str(&format!(" · 지금 눈 {}", names.join("·")));
    }
    if !errs.is_empty() {
        msg.push_str(&format!(" · 일부 실패 {}", errs.join("; ")));
    }
    cx.st.log_collect("snow", true, &at, &msg)?;
    Ok(())
}

// ── 앞으로 바뀔 강수형태 · 바뀐 기록 ──────────────────────────────────────────────────────────
// 지도 시군 이름 위 칩('14시~ 눈')과 '지금 볼 것' 상자가 읽는다. 스냅숏에 fc · changes 로 붙는다(실황을 받은 판만).

/// 한 시군의 강수형태 하나 — 눈 > 비/눈 > 비 > 없음("")
fn kind_of(p: &Pty, sg: &str) -> &'static str {
    match p.iter().find(|(s, _)| s == sg) {
        Some((_, [snow, _, _])) if !snow.is_empty() => "snow",
        Some((_, [_, mix, _])) if !mix.is_empty() => "mix",
        Some((_, [_, _, rain])) if !rain.is_empty() => "rain",
        _ => "",
    }
}

fn rank(k: &str) -> u8 {
    match k {
        "snow" => 3,
        "mix" => 2,
        "rain" => 1,
        _ => 0,
    }
}

fn emds_of<'a>(p: &'a Pty, sg: &str, k: &str) -> &'a [String] {
    let i = match k {
        "snow" => 0,
        "mix" => 1,
        "rain" => 2,
        _ => return &[],
    };
    p.iter()
        .find(|(s, _)| s == sg)
        .map_or(&[], |(_, a)| a[i].as_slice())
}

fn strs3(v: &[String]) -> Val {
    Val::List(v.iter().take(3).map(|e| pyjson::s(e)).collect())
}

/// 스냅숏의 pty({시군: {snow, mix, rain}}) → Pty
fn pty_from_val(v: Option<&Val>) -> Pty {
    let Some(Val::Obj(items)) = v else {
        return Vec::new();
    };
    let list = |o: &Val, k: &str| match o.get(k) {
        Some(Val::List(xs)) => xs
            .iter()
            .filter_map(|x| {
                if let Val::Str(s) = x {
                    Some(s.clone())
                } else {
                    None
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    items
        .iter()
        .map(|(sg, o)| {
            (
                sg.clone(),
                [list(o, "snow"), list(o, "mix"), list(o, "rain")],
            )
        })
        .collect()
}

/// 지난 판 — (실황 시각, 강수형태, 바뀜 기록)
type Prev = (String, Pty, Vec<Val>);

fn prev_snow(cx: &Ctx<'_>) -> Result<Option<Prev>, Fail> {
    let raw: Option<String> = cx
        .st
        .con
        .query_row(
            "SELECT payload FROM snapshot WHERE kind='snow' ORDER BY base_time DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let Some(v) = raw.and_then(|t| pyjson::loads(&t).ok()) else {
        return Ok(None);
    };
    let Some(Val::Str(tm)) = v.get("pty_tm") else {
        return Ok(None);
    };
    let ch = match v.get("changes") {
        Some(Val::List(xs)) => xs.clone(),
        _ => Vec::new(),
    };
    Ok(Some((tm.clone(), pty_from_val(v.get("pty")), ch)))
}

/// 바뀜 기록 — 지난 판의 기록 중 cutoff(2시간 전) 뒤 것 + 이번에 바뀐 시군(눈 · 비/눈이 끼인 바뀜만). 최근 30건
fn changes_val(prev: Option<&Prev>, now_tm: &str, now: &Pty, cutoff: &str) -> Val {
    let mut out: Vec<Val> = Vec::new();
    if let Some((ptm, pp, ch)) = prev {
        out.extend(
            ch.iter()
                .filter(|c| matches!(c.get("tm"), Some(Val::Str(t)) if t.as_str() >= cutoff))
                .cloned(),
        );
        if ptm != now_tm {
            let mut sgs: Vec<&String> = pp.iter().chain(now.iter()).map(|(s, _)| s).collect();
            sgs.sort();
            sgs.dedup();
            for sg in sgs {
                let (a, b) = (kind_of(pp, sg), kind_of(now, sg));
                if a == b || (rank(a) < 2 && rank(b) < 2) {
                    continue;
                }
                let at = if rank(b) >= 2 {
                    emds_of(now, sg, b)
                } else {
                    emds_of(pp, sg, a)
                };
                out.push(pyjson::obj([
                    ("tm", pyjson::s(now_tm)),
                    ("sigun", pyjson::s(sg)),
                    ("from", pyjson::s(a)),
                    ("to", pyjson::s(b)),
                    ("emd", strs3(at)),
                    ("n", pyjson::int(at.len() as i64)),
                ]));
            }
        }
    }
    let skip = out.len().saturating_sub(30);
    Val::List(out.into_iter().skip(skip).collect())
}

/// 앞으로 바뀔 곳 — 시군마다 지금보다 센 눈 · 비/눈이 처음 나오는 시각. fcs = [(정시 "14", 강수형태)] 이른 차례
fn fc_val(now: &Pty, fcs: &[(String, Pty)]) -> Val {
    let mut sgs: Vec<&String> = fcs
        .iter()
        .flat_map(|(_, p)| p.iter().map(|(s, _)| s))
        .collect();
    sgs.sort();
    sgs.dedup();
    let mut out = Vec::new();
    for sg in sgs {
        let cur = rank(kind_of(now, sg));
        if let Some((h, p, k)) = fcs.iter().find_map(|(h, p)| {
            let k = kind_of(p, sg);
            (rank(k) >= 2 && rank(k) > cur).then_some((h, p, k))
        }) {
            let at = emds_of(p, sg, k);
            out.push((
                sg.clone(),
                pyjson::obj([
                    ("k", pyjson::s(k)),
                    ("h", pyjson::s(h)),
                    ("emd", strs3(at)),
                    ("n", pyjson::int(at.len() as i64)),
                ]),
            ));
        }
    }
    Val::Obj(out)
}

/// (정시마다 읍면동 강수형태, 정시마다 5km 칸 글 fc_cells)
type FcHours = (Vec<(String, Pty)>, Vec<(String, Val)>);

/// 초단기예측 강수형태 — 앞으로 1~3시간 정시. 발표분은 10분 칸에서 한 칸 물러선 것(forecast 와 같다), 비었으면 그 앞 발표분
async fn pty_fc(cx: &Ctx<'_>) -> Result<Result<FcHours, KmaError>, Fail> {
    let t: NaiveDateTime = cx
        .now
        .with_second(0)
        .and_then(|t| t.with_nanosecond(0))
        .expect("분");
    let base = t - Duration::minutes(i64::from(t.minute() % 10)) - Duration::minutes(10);
    let (mut out, mut grids) = (Vec::new(), Vec::new());
    for h in 1..=3 {
        let target = (base + Duration::hours(h)).with_minute(0).expect("정시");
        let tmef = target.format("%Y%m%d%H%M").to_string();
        let mut vals = Vec::new();
        for fc in [base, base - Duration::minutes(10)] {
            let q = [
                ("tmef", tmef.clone()),
                ("vars", "PTY".to_string()),
                ("tmfc", fc.format("%Y%m%d%H%M").to_string()),
            ];
            match cx
                .kma
                .fetch_text(cx.st, "/api/typ01/cgi-bin/url/nph-dfs_vsrt_grd", &q, true)
                .await
            {
                Ok(text) => vals = gridstore::parse_grid(&text),
                Err(e) => return Ok(Err(e)),
            }
            if !gridstore::empty(&vals) {
                break;
            }
        }
        if !gridstore::empty(&vals) {
            let h = target.format("%H").to_string();
            let g = fc_cells(&vals);
            if !g.is_empty() {
                grids.push((h.clone(), pyjson::s(&g)));
            }
            out.push((h, pty_by_emd(&vals)?));
        }
    }
    Ok(Ok((out, grids)))
}

#[cfg(test)]
mod tests {
    use super::*;

    type Row<'a> = (&'a str, &'a [&'a str], &'a [&'a str], &'a [&'a str]);

    fn pt(rows: &[Row<'_>]) -> Pty {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        rows.iter()
            .map(|(s, a, b, c)| (s.to_string(), [v(a), v(b), v(c)]))
            .collect()
    }

    /// 실황 강수형태가 빈 격자(전부 -99)면 앞 칸을 묻고, 둘 다 비면 시각을 붙이지 않는다
    #[tokio::test]
    async fn 빈_강수형태는_눈_없음이_아니다() {
        let run = async |new: &'static str, old: &'static str| {
            let b = crate::testkit::Bench::new(move |u| {
                let v = if u.contains("202612261710") { new } else { old };
                Some(format!("{v} ").repeat(149 * 253))
            })
            .await;
            let got = pty(&b.at("202612261720")).await.expect("읽기").expect("답");
            (got, b.asked("odam").len())
        };
        let ((tm, _, _), asked) = run("0", "0").await;
        assert_eq!((tm.as_deref(), asked), (Some("202612261710"), 1), "정상");
        let ((tm, v, _), asked) = run("-99", "3").await;
        assert_eq!((tm.as_deref(), asked), (Some("202612261700"), 2));
        assert!(!v.is_empty(), "앞 칸의 눈");
        let ((tm, v, cells), asked) = run("-99", "-99").await;
        assert_eq!((tm, v.len(), cells.as_str(), asked), (None, 0, "", 2));
    }

    #[test]
    fn 앞으로_바뀔_강수형태() {
        let now = pt(&[
            ("거창", &["북상면"], &[], &[]),
            ("합천", &[], &[], &["가야면"]),
        ]);
        let fcs = vec![
            (
                "14".to_string(),
                pt(&[
                    ("거창", &["북상면"], &[], &[]),
                    ("합천", &[], &["가야면"], &[]),
                ]),
            ),
            (
                "15".to_string(),
                pt(&[
                    ("합천", &["가야면", "야로면"], &[], &[]),
                    ("산청", &[], &["시천면"], &[]),
                ]),
            ),
        ];
        let v = fc_val(&now, &fcs).dumps();
        // 거창은 이미 눈이라 없다 · 합천은 14시 비/눈이 먼저 · 산청은 15시 비/눈
        assert_eq!(
            v,
            r#"{"산청": {"k": "mix", "h": "15", "emd": ["시천면"], "n": 1}, "합천": {"k": "mix", "h": "14", "emd": ["가야면"], "n": 1}}"#
        );
        assert_eq!(fc_val(&now, &[]).dumps(), "{}");
    }

    #[test]
    fn 바뀜_기록() {
        let old = pt(&[
            ("창녕", &[], &[], &["창녕읍"]),
            ("거창", &[], &["위천면"], &[]),
        ]);
        let new = pt(&[
            ("창녕", &[], &["창녕읍", "성산면", "유어면", "대지면"], &[]),
            ("거창", &[], &["위천면"], &[]),
            ("밀양", &[], &[], &["산내면"]),
        ]);
        let keep = pyjson::obj([
            ("tm", pyjson::s("202612201030")),
            ("sigun", pyjson::s("함양")),
        ]);
        let gone = pyjson::obj([
            ("tm", pyjson::s("202612200700")),
            ("sigun", pyjson::s("산청")),
        ]);
        let prev = ("202612201040".to_string(), old.clone(), vec![gone, keep]);
        let v = changes_val(Some(&prev), "202612201050", &new, "202612200850").dumps();
        // 2시간 지난 산청은 빠지고, 창녕 비 → 비/눈이 더해진다(읍면동은 셋까지 · n 은 모두). 거창은 그대로, 밀양은 비만이라 없다
        assert_eq!(
            v,
            r#"[{"tm": "202612201030", "sigun": "함양"}, {"tm": "202612201050", "sigun": "창녕", "from": "rain", "to": "mix", "emd": ["창녕읍", "성산면", "유어면"], "n": 4}]"#
        );
        // 같은 실황 시각을 두 번 받으면 새 기록이 없다
        let same = ("202612201050".to_string(), old, Vec::new());
        assert_eq!(
            changes_val(Some(&same), "202612201050", &new, "202612200850").dumps(),
            "[]"
        );
        assert_eq!(changes_val(None, "202612201050", &new, "x").dumps(), "[]");
        // 비/눈 → 없음(그침)도 남긴다
        let stop = (
            "202612201040".to_string(),
            pt(&[("거창", &[], &["위천면"], &[])]),
            Vec::new(),
        );
        let v = changes_val(Some(&stop), "202612201050", &pt(&[]), "0").dumps();
        assert_eq!(
            v,
            r#"[{"tm": "202612201050", "sigun": "거창", "from": "mix", "to": "", "emd": ["위천면"], "n": 1}]"#
        );
    }

    #[test]
    fn 칸마다_강수형태() {
        // 경남 상자 왼쪽 아래(66, 56) 칸부터 — 눈 · 비/눈 · 비 · 없음 · 결측
        let mut g = vec![0.0; 149 * 253];
        for (i, v) in [3.0, 2.0, 1.0, 0.0, -99.0, 7.0].into_iter().enumerate() {
            g[56 * 149 + 66 + i] = v;
        }
        g[57 * 149 + 66] = 6.0; // 한 줄 위(북)
        let s = pty_cells(&g);
        assert_eq!(s.len(), 43 * 40);
        assert_eq!(&s[..7], "1230010");
        assert_eq!(&s[43..45], "20");
        assert_eq!(pty_cells(&[1.0; 10]), "");
        // 예측은 눈날림을 나눈다 — 눈이 끼인 칸이 없으면 빈 글
        let s = fc_cells(&g);
        assert_eq!((&s[..7], &s[43..45]), ("1230040", "50"));
        assert_eq!(fc_cells(&vec![1.0; 149 * 253]), "");
    }

    #[test]
    fn 스냅숏_강수형태_읽기() {
        let v = pyjson::loads(r#"{"거창": {"snow": ["북상면"], "mix": [], "rain": ["x", 1]}}"#)
            .expect("읽기");
        assert_eq!(
            pty_from_val(Some(&v)),
            pt(&[("거창", &["북상면"], &[], &["x"])])
        );
        assert!(pty_from_val(None).is_empty());
    }

    #[test]
    fn stations_and_values() {
        let t = "# STN LON LAT SP HT AD 이름 FCT LAW\n 289 127.9 35.5 L 520.0 1 산청 지리 0 4886000000\n290 128 35 L 12 1 x 0 1100000000\n";
        let s = parse_stations(t).expect("읽기");
        assert_eq!(s.len(), 1);
        assert_eq!(
            s[0].1.dumps(),
            r#"{"stn": "289", "name": "산청 지리", "sigun": "산청", "lon": 127.9, "lat": 35.5, "ht": 520.0, "mt": true, "sp": "L"}"#
        );
        let (tm, v) = parse_values(
            "#h\n202612031430, 289, 산청, 1, 2, L, 3.5\n,290,x,1,2,L,-1\nx,291,a,b,c,d,nan\n",
        )
        .expect("값");
        assert_eq!(tm.as_deref(), Some("202612031430"));
        assert_eq!(v[0], ("289".into(), Some(3.5)));
        assert_eq!(v[1], ("290".into(), None));
        assert_eq!(v[2], ("291".into(), None));
        assert!(
            parse_values("a,１,b,c,d,e,f").is_err(),
            "전각 숫자는 멈춘다"
        );
    }
}
