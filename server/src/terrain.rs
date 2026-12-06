//! 우려지역 지구의 '지역 여건' — 파이썬 판 app/terrain.py 의 `of` · `table` 그대로(판정 % 는 바꾸지 않는다).
//!
//! 지형 표(`data/geo/dz_terrain.json`) · 지난 호우 이력(`dz_history.json`) · 125m 표고(`static/terrain/elev.i16.gz`) ·
//! 이름 있는 하천중심선(`static/water/water.json` 가운데 이름 있는 하천만 — `data/terrain/rivers.json.gz`)은 바이너리에 넣는다
//! (rivers.json.gz 가 water.json 과 맞는지는 시험이 본다). 과거 침수흔적은 state `cache/safety_flood.json`(파이썬 판 safety 가 받는 파일)을 요청마다 읽는다.
//! 지금 수위 · 위험저수지 경보(`terrain.live`)는 부르는 쪽이 준 하천 · 산사태 메모리 값(파이썬 판에 물어 얻은 `/api/river` · `/api/safety`)으로 센다.
//!
//! 파이썬 판이 예외(500)를 낼 꼴이나 따라 하기 애매한 꼴이면 None — 부르는 쪽이 넘긴다.

use std::{collections::HashMap, io::Read, path::Path, sync::LazyLock};

use serde_json::{Map, Value, json};

use crate::{
    cpyjson,
    gridnum::{hr_xy, py_hypot, round_n},
    runtime::to_json_val,
    situation::{py_str, truthy},
};

const DZ_TERRAIN: &str = include_str!("../data/geo/dz_terrain.json");
const DZ_HISTORY: &str = include_str!("../data/geo/dz_history.json");
const TERRAIN_JSON: &str = include_str!("../data/static/terrain/terrain.json");
const ELEV_GZ: &[u8] = include_bytes!("../data/static/terrain/elev.i16.gz");
/// water.json 가운데 `k == "river"` 이고 이름(`n`)이 참인 것만 — [[이름, 좌표 선들]] (파이썬 판 _rivers 가 보는 것)
const RIVERS_GZ: &[u8] = include_bytes!("../data/terrain/rivers.json.gz");

/// 파이썬 판 river.STAGES
const STAGES: [&str; 5] = ["정상", "관심", "주의보", "경보", "심각"];

fn gunzip(raw: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::MultiGzDecoder::new(raw)
        .read_to_end(&mut out)
        .ok()?;
    Some(out)
}

/// 파이썬 json.loads 와 같은 수(실수 끝자리까지)로
fn loads(text: &str) -> Option<Value> {
    to_json_val(&cpyjson::loads(text).ok()?)
}

static TABLE: LazyLock<Value> =
    LazyLock::new(|| loads(DZ_TERRAIN).unwrap_or_else(|| json!({"rows": {}})));
static HISTORY: LazyLock<Option<Value>> = LazyLock::new(|| loads(DZ_HISTORY));

struct Elev {
    i0: f64,
    j1: f64,
    s: f64,
    w: i64,
    h: i64,
    a: Vec<i16>,
}

static ELEV: LazyLock<Option<Elev>> = LazyLock::new(|| {
    let m: Value = loads(TERRAIN_JSON)?;
    let raw = gunzip(ELEV_GZ)?;
    let a = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| i16::from_le_bytes(*c))
        .collect();
    Some(Elev {
        i0: m["bbox"]["i0"].as_f64()?,
        j1: m["bbox"]["j1"].as_f64()?,
        s: m["S"].as_f64()?,
        w: m["w"].as_i64()?,
        h: m["h"].as_i64()?,
        a,
    })
});

/// 파이썬 판 _rivers — {(칸 x, 칸 y): [(x, y, 이름)]}, 50m(0.1칸) 간격 점
type Rivers = HashMap<(i64, i64), Vec<(f64, f64, String)>>;

static RIVERS: LazyLock<Option<Rivers>> = LazyLock::new(|| {
    let raw = gunzip(RIVERS_GZ)?;
    let v = loads(std::str::from_utf8(&raw).ok()?)?;
    let mut b: Rivers = HashMap::new();
    for f in v.as_array()? {
        let name = f.get(0)?.as_str()?;
        for line in f.get(1)?.as_array()? {
            let pts: Vec<(f64, f64)> = line
                .as_array()?
                .iter()
                .map(|p| Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?)))
                .collect::<Option<_>>()?;
            for w in pts.windows(2) {
                let ((x1, y1), (x2, y2)) = (w[0], w[1]);
                let n = ((py_hypot(x2 - x1, y2 - y1) / 0.1) as i64).max(1);
                for k in 0..=n {
                    let x = x1 + (x2 - x1) * k as f64 / n as f64;
                    let y = y1 + (y2 - y1) * k as f64 / n as f64;
                    b.entry((x as i64, y as i64))
                        .or_default()
                        .push((x, y, name.to_owned()));
                }
            }
        }
    }
    Some(b)
});

/// 파이썬 판 `terrain.table().get("rows", {}).get(지역ID)` — 지구 둘레 건물 · 지형 한 줄
pub fn table_row(id: &str) -> Option<&'static serde_json::Map<String, Value>> {
    TABLE.get("rows")?.get(id)?.as_object()
}

/// 파이썬 판 terrain.table().get("built")
pub fn built() -> Value {
    TABLE.get("built").cloned().unwrap_or(Value::Null)
}

/// 파이썬 판 elev_at — 125m 표고(m), bbox 밖이면 None
fn elev_at(lon: f64, lat: f64) -> Option<f64> {
    let m = ELEV.as_ref()?;
    let (gx, gy) = hr_xy(lon, lat);
    let c = ((gx - (m.i0 - 0.5)) * m.s) as i64;
    let r = ((m.j1 + 0.5 - gy) * m.s) as i64;
    if (0..m.w).contains(&c) && (0..m.h).contains(&r) {
        m.a.get((r * m.w + c) as usize).map(|v| f64::from(*v))
    } else {
        None
    }
}

/// 파이썬 판 river_of(x, y, rm) — rm 안 가장 가까운 이름 있는 하천(같은 거리면 이름 차례)
fn river_of(x: f64, y: f64, rm: i64) -> Option<String> {
    let b = RIVERS.as_ref()?;
    let r = rm / 500 + 1;
    let mut best: Option<(f64, &str)> = None;
    for i in -r..=r {
        for j in -r..=r {
            for (px, py, n) in b.get(&(x as i64 + i, y as i64 + j)).into_iter().flatten() {
                let d = py_hypot(px - x, py - y);
                let better = match best {
                    None => true,
                    Some((bd, bn)) => d < bd || (d == bd && n.as_str() < bn),
                };
                if better {
                    best = Some((d, n));
                }
            }
        }
    }
    Some(match best {
        Some((d, n)) if d * 500.0 <= rm as f64 => n.to_owned(),
        _ => String::new(),
    })
}

/// 수(JSON int · float) — bool 이나 그 밖은 None(파이썬 판이 달리 셀 꼴)
fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// 침수흔적 하나 — (bbox, 고리들, yr, nm)
pub struct Flood {
    bbox: (f64, f64, f64, f64),
    rings: Vec<Vec<(f64, f64)>>,
    yr: Value,
    nm: Value,
}

/// 파이썬 판 floods() — 파일이 없거나 · JSON 이 아니거나 · 빈 고리(min 의 ValueError)면 빈 목록.
/// Err 는 파이썬 판이 그 밖의 예외(500)를 낼 꼴 — 좌표가 있는 지구가 있으면 넘긴다.
pub fn floods(cache: &Path) -> Result<Vec<Flood>, ()> {
    let p = cache.join("safety_flood.json");
    let Ok(raw) = std::fs::read(&p) else {
        return Ok(Vec::new());
    };
    let Ok(text) = std::str::from_utf8(&raw) else {
        return Ok(Vec::new());
    };
    // read_text("utf-8") 는 BOM 을 남긴다 — json.loads 가 BOM 을 거절(ValueError)
    let Ok(v) = cpyjson::loads(text) else {
        return Ok(Vec::new());
    };
    let v = to_json_val(&v).ok_or(())?;
    let list = v.as_array().ok_or(())?;
    let mut out = Vec::new();
    for f in list {
        let rs = f.get("r").ok_or(())?.as_array().ok_or(())?;
        let mut rings = Vec::new();
        for r in rs {
            let pts: Vec<(f64, f64)> = r
                .as_array()
                .ok_or(())?
                .iter()
                .map(|p| {
                    let p = p.as_array().filter(|p| p.len() == 2)?;
                    Some((num(&p[0])?, num(&p[1])?))
                })
                .collect::<Option<_>>()
                .ok_or(())?;
            rings.push(pts);
        }
        let all: Vec<&(f64, f64)> = rings.iter().flatten().collect();
        if all.is_empty() {
            return Ok(Vec::new());
        }
        let fold = |f: fn(f64, f64) -> f64, k: fn(&(f64, f64)) -> f64| {
            all.iter().map(|p| k(p)).reduce(f).unwrap_or(f64::NAN)
        };
        // NaN 이 섞이면 파이썬 min · max 는 차례에 달린다 — 짐작하지 않는다
        if all.iter().any(|p| p.0.is_nan() || p.1.is_nan()) {
            return Err(());
        }
        out.push(Flood {
            bbox: (
                fold(f64::min, |p| p.0),
                fold(f64::min, |p| p.1),
                fold(f64::max, |p| p.0),
                fold(f64::max, |p| p.1),
            ),
            rings,
            yr: f.get("yr").cloned().unwrap_or(Value::Null),
            nm: match f.get("nm") {
                Some(x) if truthy(x) => x.clone(),
                _ => json!(""),
            },
        });
    }
    Ok(out)
}

fn inside(lon: f64, lat: f64, rings: &[Vec<(f64, f64)>]) -> bool {
    let mut c = false;
    for r in rings {
        for (i, &(x1, y1)) in r.iter().enumerate() {
            let (x2, y2) = r[(i + 1) % r.len()];
            if (y1 > lat) != (y2 > lat) && lon < (x2 - x1) * (lat - y1) / (y2 - y1) + x1 {
                c = !c;
            }
        }
    }
    c
}

/// 파이썬 판 flood_at — 안이면 그 흔적, 100m 안이면 near
fn flood_at(floods: &[Flood], lat: f64, lon: f64) -> Option<Value> {
    let (dx, dy) = (0.0011, 0.0009);
    let mut near = None;
    for f in floods {
        let (x0, y0, x1, y1) = f.bbox;
        if !(x0 - dx <= lon && lon <= x1 + dx && y0 - dy <= lat && lat <= y1 + dy) {
            continue;
        }
        if inside(lon, lat, &f.rings) {
            return Some(json!({"in": true, "yr": f.yr, "nm": f.nm}));
        }
        if near.is_none()
            && f.rings
                .iter()
                .flatten()
                .any(|p| py_hypot((p.0 - lon) / dx, (p.1 - lat) / dy) <= 1.0)
        {
            near = Some(json!({"in": false, "yr": f.yr, "nm": f.nm}));
        }
    }
    near
}

/// terrain._live 의 수위관측소 한 곳(기준 수위가 있는 것)
pub struct Wl<'a> {
    raw: &'a Value,
    x: f64,
    y: f64,
}

/// 파이썬 판 _live 의 앞 절반 — river.status()["rows"] 가운데 wl · 위쪽 아님 · 기준 있음 · 저수지 아님.
/// None 이면 파이썬 판이 예외를 낼 꼴(좌표가 있는 지구가 있을 때만 문제가 된다)
pub fn wl_rows(river: &Value) -> Option<Vec<Wl<'_>>> {
    let mut out = Vec::new();
    for s in river.get("rows")?.as_array()? {
        if s.get("kind")? != "wl" || s.get("up").is_some_and(truthy) {
            continue;
        }
        let thr = match s.get("thr") {
            None => continue,
            Some(Value::Array(a)) => a,
            Some(x) if !truthy(x) => continue,
            Some(_) => return None,
        };
        if !thr.iter().any(truthy) || s.get("name")?.as_str()?.contains("저수지") {
            continue;
        }
        out.push(Wl {
            raw: s,
            x: num(s.get("x")?)?,
            y: num(s.get("y")?)?,
        });
    }
    Some(out)
}

/// 파이썬 판 live(d) — 가장 가까운 수위관측소 단계(같은 하천 20km · 아무 하천 5km), 위쪽 위험저수지 경보(3km)
fn live(pos: (f64, f64), el: Option<f64>, wl: &[Wl], res: &[Value]) -> Option<Map<String, Value>> {
    let (gx, gy) = hr_xy(pos.1, pos.0);
    let mut out = Map::new();
    let mut near: Vec<(f64, &Wl)> = wl
        .iter()
        .map(|s| (py_hypot(s.x - gx, s.y - gy) * 500.0, s))
        .collect();
    near.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    if near.iter().any(|(d, _)| d.is_nan()) {
        return None;
    }
    let rn = river_of(round_n(gx, 2), round_n(gy, 2), 2000)?;
    let mut same = None;
    if !rn.is_empty() {
        for (dm, s) in &near {
            if *dm <= 20000.0 && river_of(round_n(s.x, 2), round_n(s.y, 2), 300)? == rn {
                same = Some((*dm, *s));
                break;
            }
        }
    }
    let best = same.or_else(|| {
        near.iter()
            .find(|(dm, _)| *dm <= 5000.0)
            .map(|(d, s)| (*d, *s))
    });
    if let Some((dm, s)) = best {
        let st = match s.raw.get("stage") {
            None => -1,
            Some(Value::Number(n)) if !n.is_f64() => n.as_i64()?,
            Some(_) => return None,
        };
        let stn = usize::try_from(st)
            .ok()
            .and_then(|i| STAGES.get(i))
            .copied()
            .unwrap_or("값 없음");
        let nx = (st >= 0).then(|| STAGES[usize::try_from((st + 1).min(4)).unwrap_or(4)]);
        out.insert(
            "wl".into(),
            json!({"n": s.raw.get("name")?, "d": dm.round_ties_even() as i64, "st": st, "stn": stn,
                   "v": s.raw.get("v").cloned().unwrap_or(Value::Null), "gap": s.raw.get("gap").cloned().unwrap_or(Value::Null),
                   "nx": nx, "stale": s.raw.get("stale").is_some_and(truthy),
                   "rn": river_of(round_n(s.x, 2), round_n(s.y, 2), 300)?, "same": same.is_some()}),
        );
    }
    for r in res {
        let (lon, lat) = (num(r.get("lon")?)?, num(r.get("lat")?)?);
        let dm = py_hypot((lon - pos.1) * 91000.0, (lat - pos.0) * 111000.0);
        if dm > 3000.0 {
            continue;
        }
        let er = elev_at(lon, lat);
        let (Some(er), Some(el)) = (er, el) else {
            continue;
        };
        if er - el < 5.0 {
            continue;
        }
        out.insert(
            "rs".into(),
            json!({"n": r.get("name")?, "d": dm.round_ties_even() as i64, "on": r.get("on")?, "lvn": r.get("lvn")?,
                   "at": r.get("at")?, "dh": (er - el).round_ties_even() as i64}),
        );
        break;
    }
    Some(out)
}

/// 파이썬 판 history(sigun, emd)
fn history(sigun: &str, emd: &str) -> Option<Option<Value>> {
    let Some(h) = HISTORY.as_ref() else {
        return Some(None);
    };
    let e = h.get("emd")?.get(format!("{sigun}|{emd}")).cloned();
    let s = h.get("sigun")?.get(sigun).cloned();
    let (e, s) = (e.unwrap_or(Value::Null), s.unwrap_or(Value::Null));
    Some((truthy(&e) || truthy(&s)).then(|| json!({"e": e, "s": s, "span": h.get("span")})))
}

/// 지구 하나 — 부르는 쪽이 준 것
pub struct District<'a> {
    pub id: &'a str,
    pub sigun: &'a str,
    pub emd: &'a str,
    pub fam: &'a str,
    /// (위도, 경도)
    pub pos: Option<(f64, f64)>,
}

/// 메모리 · 파일 값(요청 하나 동안 같은 것)
pub struct Live<'a> {
    pub floods: &'a Result<Vec<Flood>, ()>,
    pub wl: &'a Option<Vec<Wl<'a>>>,
    pub res: Option<&'a [Value]>,
}

/// f"{x}" — 글 · 수 · None 만
fn s_(v: Option<&Value>) -> Option<String> {
    py_str(v.unwrap_or(&Value::Null))
}

/// f"{x:.0f}"
fn f0(x: f64) -> String {
    format!("{x:.0}")
}

/// 파이썬 판 terrain.of — 지형 사실 + 꼬리표, 아무것도 없으면 null. 바깥 None 은 넘김.
pub fn of(d: &District, lv: &Live) -> Option<Value> {
    let mut t: Map<String, Value> = match TABLE.get("rows")?.get(d.id) {
        Some(Value::Object(m)) => m.clone(),
        Some(_) => return None,
        None => Map::new(),
    };
    let fl = match d.pos {
        Some((lat, lon)) => flood_at(lv.floods.as_ref().ok()?, lat, lon),
        None => None,
    };
    if let Some(f) = &fl {
        t.insert("fl".into(), f.clone());
    }
    if let Some(pos) = d.pos {
        let el = match t.get("el") {
            None | Some(Value::Null) => None,
            Some(x) => Some(num(x)?),
        };
        let wl = lv.wl.as_ref()?;
        for (k, v) in live(pos, el, wl, lv.res?)? {
            t.insert(k, v);
        }
    }
    if let Some(hx) = history(d.sigun, d.emd)? {
        t.insert("hx".into(), hx);
    }
    if t.is_empty() {
        return Some(Value::Null);
    }
    let mut flags: Vec<Value> = Vec::new();
    let mut push = |lvl: &str, s: String| flags.push(json!({"t": s, "lv": lvl}));
    let get = |k: &str| t.get(k).filter(|v| !v.is_null());
    let el = match get("el") {
        None => None,
        Some(x) => Some(num(x)?),
    };
    if let Some(f) = &fl {
        let yr = match f.get("yr") {
            None | Some(Value::Null) => String::new(),
            Some(x) if !truthy(x) => String::new(),
            Some(x) => py_str(x)?,
        };
        if yr.chars().any(|c| !c.is_ascii() && c.is_numeric()) {
            return None;
        }
        let yr: String = yr.chars().filter(char::is_ascii_digit).take(4).collect();
        let on = f["in"] == json!(true);
        push(
            if on { "w" } else { "i" },
            format!(
                "침수흔적{}{}",
                if yr.is_empty() {
                    String::new()
                } else {
                    format!(" {yr}")
                },
                if on { "" } else { " 100m 안" }
            ),
        );
    }
    if let Some(cz) = get("cz").filter(|v| truthy(v)) {
        let cd = num(cz.get("d")?)?;
        if cd <= 300.0 {
            let nm = match cz.get("n") {
                Some(n) if truthy(n) => format!(" {}", py_str(n)?),
                _ => String::new(),
            };
            if cd == 0.0 {
                push("w", format!("붕괴위험지역{nm}"));
            } else {
                push("i", format!("붕괴위험지역{nm} {}m", s_(cz.get("d"))?));
            }
        }
    }
    if let Some(sv) = get("sv").filter(|v| truthy(v)) {
        let sd = num(sv.get("d")?)?;
        if sd <= 300.0 {
            let n = num(sv.get("n")?)?;
            let more = if n > 1.0 {
                format!(" · 300m 안 {}곳", s_(sv.get("n"))?)
            } else {
                String::new()
            };
            push(
                if sd <= 100.0 { "w" } else { "i" },
                format!(
                    "산사태취약지역({}) {}m{more}",
                    s_(sv.get("ty"))?,
                    s_(sv.get("d"))?
                ),
            );
        }
    }
    if let Some(e) = el
        && e <= 10.0
    {
        push("w", format!("저지대 {}m", f0(e)));
    }
    let fam = d.fam;
    if let Some(rv) = get("rv").filter(|v| truthy(v))
        && num(rv.get("d")?)? <= 200.0
    {
        let dh = num(rv.get("dh")?)?;
        if dh <= 5.0 {
            let n = match rv.get("n") {
                Some(n) if truthy(n) => py_str(n)?,
                _ => "하천".into(),
            };
            // max(rv['dh'], 0) — 같으면 앞의 것
            let m = if 0.0 > dh { 0.0 } else { dh };
            push(
                if fam == "하천" { "i" } else { "w" },
                format!("{n} {}m · {}m 위", s_(rv.get("d"))?, f0(m)),
            );
        }
    }
    if let Some(lk) = get("lk").filter(|v| truthy(v))
        && num(lk.get("d")?)? <= 1000.0
    {
        let (ld, dh) = (num(lk.get("d")?)?, num(lk.get("dh")?)?);
        if dh >= 5.0 {
            let n = match lk.get("n") {
                Some(n) if truthy(n) => py_str(n)?,
                _ => "저수지".into(),
            };
            push(
                if ld <= 300.0 && dh >= 10.0 { "w" } else { "i" },
                format!("{n} 아래 {}m · {}m 낮음", s_(lk.get("d"))?, f0(dh)),
            );
        }
    }
    if let Some(cs) = get("cs") {
        let cs = num(cs)?;
        if cs <= 500.0 && el.is_some_and(|e| e <= 5.0) {
            push("w", "해안 저지대".into());
        }
    }
    // t.get("sl50", t.get("sl")) — sl50 칸이 있으면(None 이라도) 그것
    let sl = match t.get("sl50") {
        Some(v) => v,
        None => t.get("sl").unwrap_or(&Value::Null),
    };
    if fam == "산사태" && !sl.is_null() {
        let x = num(sl)?;
        let tail = if x >= 30.0 {
            " 급경사"
        } else if x < 20.0 {
            " 완만"
        } else {
            ""
        };
        push(
            if x >= 30.0 { "w" } else { "i" },
            format!("경사 {}°{tail}", py_str(sl)?),
        );
    }
    if let Some(wl) = get("wl").filter(|v| truthy(v)) {
        let st = wl.get("st")?.as_i64()?;
        if st >= 0 {
            let gap = wl.get("gap").filter(|g| !g.is_null());
            let tail = match gap {
                Some(g) if st < 4 => format!(" · {}까지 {}m", s_(wl.get("nx"))?, py_str(g)?),
                _ => String::new(),
            };
            push(
                if st >= 1 { "w" } else { "i" },
                format!("수위 {} {}{tail}", s_(wl.get("n"))?, s_(wl.get("stn"))?),
            );
        }
    }
    if let Some(rs) = get("rs").filter(|v| truthy(v)) {
        let on = truthy(rs.get("on")?);
        push(
            if on { "w" } else { "i" },
            format!(
                "위험저수지 {} {}{} · 위쪽 {}m",
                s_(rs.get("n"))?,
                s_(rs.get("lvn"))?,
                if on { " 발령" } else { " 해제" },
                s_(rs.get("d"))?
            ),
        );
    }
    if let Some(b) = get("b300").filter(|v| truthy(v)) {
        let mut s = format!("건물 {}동(300m)", py_str(b)?);
        if let Some(bo) = get("bo").filter(|v| truthy(v)) {
            s += &format!(" · 오래된 약한 구조 {}동", py_str(bo)?);
        }
        if let Some(bb) = get("bb").filter(|v| truthy(v)) {
            s += &format!(" · 지하층 {}동", py_str(bb)?);
        }
        push("i", s);
    }
    t.insert("flags".into(), Value::Array(flags));
    Some(Value::Object(t))
}

#[cfg(test)]
mod tests;
