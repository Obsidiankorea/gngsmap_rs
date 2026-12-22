//! 지점 — 파이썬 판 app/sites.py: 지도 판에서 끈 AWS(off_keys) · 경남 AWS(스방) 지점의 관리기관 · 위치 · 시군.
//!
//! 자료 파일은 server/data/geo(이 저장소가 원본, 바이너리에 넣는다).

use std::{
    collections::{HashMap, HashSet},
    io::Read,
    sync::LazyLock,
};

use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::setting::{self, truthy};

/// 경남 AWS(스방)를 통째로 안 쓰나 — 내부망(스방을 모으는 PC)이 아니면 늘 안 쓴다. 저장된 `gn_off` 는 보지 않는다
/// (서버에서 끈 것이 행망 PC 지도까지 껐다 — 사용자 2026-12-22 '내부망은 무조건, 외부망은 무조건 안'). 시험은 내부망으로 본다
pub fn gn_out() -> bool {
    !cfg!(test) && !gn_collect::bangjae::enabled()
}

/// 지도 판에서 비활성화한 AWS — 파이썬 판 sites.off_keys(_Off).
pub struct Off {
    ids: HashSet<String>,
    all_gn: bool,
}

impl Off {
    /// None 이면 파이썬 판이 오류를 낼 모양(설정이 dict 가 아님 등) — 파이썬 판으로 넘긴다.
    pub fn load(con: &Connection) -> rusqlite::Result<Option<Self>> {
        let map = match setting::get(con, "map")? {
            Some(Value::Object(o)) => o,
            Some(v) if truthy(&v) => return Ok(None),
            _ => Map::new(),
        };
        let mut ids = HashSet::new();
        match map.get("aws_off") {
            Some(Value::Array(a)) => {
                for x in a {
                    let Value::Object(x) = x else { continue };
                    match x.get("id") {
                        Some(v) if !truthy(v) => {}
                        None => {}
                        Some(Value::String(s)) => {
                            ids.insert(s.clone());
                        }
                        Some(Value::Number(n)) if n.is_i64() || n.is_u64() => {
                            ids.insert(n.to_string());
                        }
                        Some(_) => return Ok(None), // str() 이 파이썬과 다를 수 있다
                    }
                }
            }
            // dict · 글자는 돌아도 dict 가 안 나온다(빈 것)
            Some(Value::Object(_) | Value::String(_)) | None => {}
            Some(v) if !truthy(v) => {}
            Some(_) => return Ok(None),
        }
        Ok(Some(Self {
            ids,
            all_gn: gn_out(),
        }))
    }

    pub fn contains(&self, key: &str) -> bool {
        self.one(key) || self.gn_out(key)
    }

    /// 한 곳씩 끈 지점(aws_off)
    pub fn one(&self, key: &str) -> bool {
        self.ids.contains(key)
    }

    /// 내부망 밖이라 못 쓰는 경남 지점
    pub fn gn_out(&self, key: &str) -> bool {
        self.all_gn && key.starts_with("gn:")
    }
}

// ── 경남 AWS(스방) 지점 ────────────────────────────────────────────────

const AWS_JSON: &str = include_str!("../data/geo/aws_sites.json");
const OVERRIDE_JSON: &str = include_str!("../data/geo/bangjae_sites.json");
const GEO_JSON: &str = include_str!("../data/geo/grids.json");
const EMD_TOPO_JSON: &str = include_str!("../data/geo/emd.topo.json");
const MASK_EMD_GZ: &[u8] = include_bytes!("../data/geo/mask_emd.u16.gz");

struct Geo {
    /// 경남 AWS 목록(aws_sites.json 의 sites)
    aws: Vec<Value>,
    /// (시군, 이름 열쇠) → aws 의 차례들
    aws_by_key: HashMap<(String, String), Vec<usize>>,
    /// 장치코드로 바로잡은 것(bangjae_sites.json 의 sites)
    overrides: Map<String, Value>,
    /// 읍면동 번호 → (시군, 이름)
    emd_by_id: HashMap<u64, (String, String)>,
    /// 시군 → 읍면동 → 이름 자리(lx, ly)
    emd_pts: HashMap<String, HashMap<String, (Value, Value)>>,
    /// 500m 격자 경남 bbox — i0 · j0 · w · h
    bbox: [i64; 4],
    /// 읍면동 번호 칸(행 × 열)
    mask: Vec<u16>,
}

static GEO: LazyLock<Geo> = LazyLock::new(|| {
    let parse = |s: &str| serde_json::from_str::<Value>(s).unwrap_or_default();
    let aws = parse(AWS_JSON)["sites"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut aws_by_key: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (i, s) in aws.iter().enumerate() {
        let sigun = text(s, "sigun");
        for k in keys(text(s, "name"), sigun) {
            let lst = aws_by_key.entry((sigun.to_owned(), k)).or_default();
            if !lst.iter().any(|&j| aws[j] == *s) {
                lst.push(i);
            }
        }
    }
    let overrides = parse(OVERRIDE_JSON)["sites"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let geo = parse(GEO_JSON);
    let emd_by_id = geo["emd"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let id = e["id"].as_u64()?;
            Some((
                id,
                (text(e, "sigun").to_owned(), text(e, "name").to_owned()),
            ))
        })
        .collect();
    let b = &geo["hr"]["bbox"];
    let bbox = ["i0", "j0", "w", "h"].map(|k| b[k].as_i64().unwrap_or_default());
    let topo = parse(EMD_TOPO_JSON);
    let mut emd_pts: HashMap<String, HashMap<String, (Value, Value)>> = HashMap::new();
    for g in topo["objects"]["emd"]["geometries"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let p = &g["properties"];
        emd_pts
            .entry(text(p, "sigun").to_owned())
            .or_default()
            .insert(
                text(p, "name").to_owned(),
                (p["lx"].clone(), p["ly"].clone()),
            );
    }
    let mut raw = Vec::new();
    let _ = flate2::read::GzDecoder::new(MASK_EMD_GZ).read_to_end(&mut raw);
    let mask = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    Geo {
        aws,
        aws_by_key,
        overrides,
        emd_by_id,
        emd_pts,
        bbox,
        mask,
    }
});

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}

/// 파이썬 `re.sub(r"\s+", "", s)`
fn squeeze(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// 괄호 덩어리 `\([^)]*\)` 를 뗀 것과 그 안의 글자들(파이썬 re.sub · re.findall 과 같은 차례).
fn parens(s: &str) -> (String, Vec<String>) {
    let mut base = String::new();
    let mut inner = Vec::new();
    let mut rest = s;
    while let Some(i) = rest.find('(') {
        base.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find(')') {
            Some(j) => {
                inner.push(after[..j].to_owned());
                rest = &after[j + 1..];
            }
            None => {
                base.push('(');
                rest = after;
            }
        }
    }
    base.push_str(rest);
    (base, inner)
}

/// 짝짓는 열쇠 — 파이썬 판 sites._keys.
fn keys(name: &str, sigun: &str) -> Vec<String> {
    const SUFFIX: [&str; 5] = ["AWS", "aws", "자동기상관측소", "기상관측소", "관측소"];
    let n = squeeze(name);
    let (base, _) = parens(&n);
    let mut out: Vec<String> = Vec::new();
    for t in [n.clone(), base] {
        // `(…|…)$` — 가장 왼쪽에서 맞는 것, 곧 가장 긴 끝말 하나를 뗀다
        let cut = SUFFIX
            .iter()
            .filter(|s| t.ends_with(*s))
            .map(|s| t.len() - s.len())
            .min()
            .map_or_else(|| t.clone(), |i| t[..i].to_owned());
        for mut x in [t.clone(), cut] {
            if x == format!("{sigun}시") || x == format!("{sigun}군") {
                x = sigun.to_owned();
            }
            let tail = match x.strip_prefix(sigun) {
                Some(rest) if rest.chars().count() >= 2 => rest.to_owned(),
                _ => String::new(),
            };
            for y in [x, tail] {
                if !y.is_empty() && !out.contains(&y) {
                    out.push(y);
                }
            }
        }
    }
    out
}

/// 경남 AWS 목록에서 그 지점 — 파이썬 판 sites.aws_site.
pub fn aws_site(name: &str, sigun: &str, kma: bool) -> Option<&'static Value> {
    if name.contains("(가상)") {
        return None;
    }
    let g = &*GEO;
    let mut hit: Vec<&Value> = Vec::new();
    for k in keys(name, sigun) {
        for &i in g
            .aws_by_key
            .get(&(sigun.to_owned(), k))
            .into_iter()
            .flatten()
        {
            if !hit.contains(&&g.aws[i]) {
                hit.push(&g.aws[i]);
            }
        }
    }
    if hit.is_empty() {
        // 스방 새 번호(885x)는 이름에 읍 · 면 · 동을 붙여 온다('고전면' · '금남면' — 경남 AWS 목록은 '고전' · '금남').
        // 그대로 못 찾았을 때만 끝 한 글자를 떼고 다시(두 글자 이상 남을 때)
        let n = squeeze(name);
        let cut = ["읍", "면", "동"]
            .iter()
            .find_map(|s| n.strip_suffix(s))
            .filter(|c| c.chars().count() >= 2);
        return cut.and_then(|c| aws_site(c, sigun, kma));
    }
    let want = if kma { "kma" } else { "gn" };
    let same: Vec<&Value> = hit
        .iter()
        .copied()
        .filter(|s| text(s, "org") == want)
        .collect();
    let cand = if same.is_empty() { hit } else { same };
    let n = squeeze(name);
    Some(
        cand.iter()
            .find(|s| text(s, "name") == n)
            .unwrap_or(&cand[0]),
    )
}

/// 경남 AWS(관리기관 경상남도) 지점 — 파이썬 판 sites.gn_sites. stn 은 'G<차례>'. 칸이 빠진 지점이 있으면 빈 목록(파이썬 판과 같게).
pub fn gn_sites() -> &'static [Value] {
    static SITES: LazyLock<Vec<Value>> = LazyLock::new(|| {
        let need = |s: &Value, k: &str| s.get(k).cloned();
        GEO.aws
            .iter()
            .filter(|s| s["org"] == "gn")
            .enumerate()
            .map(|(i, s)| {
                let ht = s.get("ht").filter(|v| truthy(v)).cloned().unwrap_or(json!(0));
                Some(json!({"stn": format!("G{i}"), "name": need(s, "name")?, "sigun": need(s, "sigun")?,
                    "x": need(s, "x")?, "y": need(s, "y")?, "ht": ht, "org": "gn",
                    "addr": s.get("addr").cloned().unwrap_or(json!("")),
                    "place": s.get("place").cloned().unwrap_or(json!(""))}))
            })
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default()
    });
    &SITES
}

/// 관리기관 — 'kma' | 'gn'. 파이썬 판 sites.org_of.
pub fn org_of(name: &str, sigun: &str, kma: bool) -> String {
    if kma {
        return "kma".into();
    }
    aws_site(name, sigun, false).map_or_else(|| "gn".into(), |s| text(s, "org").to_owned())
}

/// 비활성 지점 열쇠 — 파이썬 판 sites.off_key.
pub fn off_key(stn: &str, name: &str, sigun: &str, org: &str) -> String {
    if org == "kma" {
        return stn.to_owned();
    }
    let a = aws_site(name, sigun, false).map_or(name, |a| text(a, "name"));
    format!("gn:{sigun}:{a}")
}

/// 스방이 준 시군을 바로잡은 것 — 파이썬 판 sites.sigun_of.
pub fn sigun_of(stn: &str, sigun: &str) -> String {
    match GEO.overrides.get(stn).map(|o| &o["sigun"]) {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => sigun.to_owned(),
    }
}

/// 500m 칸(열, 행)이 든 그 시군 읍면동 — 파이썬 판 sites._emd_at.
fn emd_at(x: f64, y: f64, sigun: &str) -> Option<String> {
    let g = &*GEO;
    let [i0, j0, w, h] = g.bbox;
    let c = x.round_ties_even() as i64 - i0;
    let r = y.round_ties_even() as i64 - j0;
    if !(0..h).contains(&r) || !(0..w).contains(&c) {
        return None;
    }
    let id = *g.mask.get((r * w + c) as usize)?;
    match g.emd_by_id.get(&u64::from(id)) {
        Some((sg, name)) if sg == sigun => Some(name.clone()),
        _ => None,
    }
}

/// 지점 이름 → 그 시군 읍면동 — 파이썬 판 sites.emd_of.
fn emd_of(name: &str, sigun: &str) -> Option<&'static str> {
    let pts = GEO.emd_pts.get(sigun)?;
    if pts.is_empty() || name.is_empty() {
        return None;
    }
    let (base, inner) = parens(name);
    for tok in std::iter::once(base).chain(inner) {
        let t = squeeze(&tok);
        if t.is_empty() || t == "가상" {
            continue;
        }
        if let Some((k, _)) = pts.get_key_value(&t) {
            return Some(k);
        }
        for suf in ["읍", "면", "동"] {
            if let Some((k, _)) = pts.get_key_value(&format!("{t}{suf}")) {
                return Some(k);
            }
        }
        let mut hit = pts.keys().filter(|e| e.starts_with(&t));
        if let (Some(one), None) = (hit.next(), hit.next()) {
            return Some(one);
        }
    }
    None
}

/// 위치 — 파이썬 판 sites.position. 바깥 None 은 '여기서 못 만든다'(장치코드로 위치를 바로잡은 지점 — 투영 계산은 옮기지 않았다).
pub fn position(stn: &str, name: &str, sigun: &str) -> Option<Value> {
    if let Some(Value::Object(o)) = GEO.overrides.get(stn) {
        let has = |a: &str, b: &str| o.contains_key(a) && o.contains_key(b);
        if has("x", "y") || has("lon", "lat") {
            return None;
        }
    }
    if let Some(s) = aws_site(name, sigun, false) {
        let (x, y) = (s["x"].as_f64()?, s["y"].as_f64()?);
        return Some(json!({"x": s["x"], "y": s["y"], "est": false,
                           "emd": emd_at(x, y, sigun), "src": "aws"}));
    }
    let Some(e) = emd_of(name, sigun) else {
        return Some(Value::Null);
    };
    let (x, y) = &GEO.emd_pts[sigun][e];
    Some(json!({"x": x, "y": y, "est": true, "emd": e, "src": "emd"}))
}

#[cfg(test)]
mod hadong_tests {
    use super::{aws_site, text};

    #[test]
    fn 스방이_면을_붙여_와도_경남_지점을_찾는다() {
        for (n, want) in [("고전면", "고전"), ("금남면", "금남")] {
            let s = aws_site(n, "하동", false).unwrap_or_else(|| panic!("{n}"));
            assert_eq!((text(s, "name"), text(s, "org")), (want, "gn"), "{n}");
        }
        // 그대로 맞는 이름은 그대로, 없는 이름은 여전히 없다
        assert_eq!(
            text(aws_site("고전", "하동", false).unwrap(), "name"),
            "고전"
        );
        assert!(aws_site("없는면", "하동", false).is_none());
        assert!(aws_site("면", "하동", false).is_none());
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{
        AWS_JSON, EMD_TOPO_JSON, GEO, GEO_JSON, MASK_EMD_GZ, OVERRIDE_JSON, emd_of, keys, off_key,
        org_of, parens, position, sigun_of,
    };

    #[test]
    fn geo_files_parse() {
        // server/data/geo — 이 저장소가 원본이다
        for (name, text) in [
            ("aws_sites.json", AWS_JSON),
            ("bangjae_sites.json", OVERRIDE_JSON),
            ("grids.json", GEO_JSON),
            ("emd.topo.json", EMD_TOPO_JSON),
        ] {
            assert!(serde_json::from_str::<Value>(text).is_ok(), "{name}");
        }
        assert!(MASK_EMD_GZ.starts_with(&[0x1f, 0x8b]));
        let [_, _, w, h] = GEO.bbox;
        assert_eq!(GEO.mask.len() as i64, w * h);
        assert!(GEO.aws.len() > 200);
    }

    #[test]
    fn match_rules() {
        assert_eq!(
            parens("덕산(시천면)x(y"),
            ("덕산x(y".into(), vec!["시천면".into()])
        );
        assert_eq!(
            keys("거창 북상 AWS", "거창"),
            ["거창북상AWS", "북상AWS", "거창북상", "북상"]
        );
        assert_eq!(keys("김해시", "김해"), ["김해"]);
        assert_eq!(keys("거창읍", "거창"), ["거창읍"]);
        assert_eq!(sigun_of("8857", "사천"), "산청");
        assert_eq!(sigun_of("1", "사천"), "사천");
        assert_eq!(emd_of("덕산(시천면)", "산청"), Some("시천면"));
        assert_eq!(emd_of("시천", "산청"), Some("시천면"));
        assert_eq!(emd_of("회원", "창원"), None);
        assert_eq!(org_of("x", "창원", true), "kma");
        assert_eq!(off_key("155", "x", "창원", "kma"), "155");
        assert_eq!(position("1", "없는곳", "창원"), Some(Value::Null));
        // 파이썬 판 sites.position 으로 잰 값
        assert_eq!(
            position("1", "시천", "산청"),
            Some(json!({"x": 1204.84, "y": 945.45, "est": false, "emd": "시천면", "src": "aws"}))
        );
    }
}
