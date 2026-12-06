//! 경남 도메인 표 — 파이썬 판 app/domain/regions.py 의 ORDER · REP_STN · ZONES · stations · grids.

use std::{collections::HashMap, sync::LazyLock};

use serde_json::Value;

/// 관제순 — 표 · 목록은 늘 이 순서.
pub const ORDER: [&str; 18] = [
    "창원", "진주", "통영", "사천", "김해", "밀양", "거제", "양산", "의령", "함안", "창녕", "고성",
    "남해", "하동", "산청", "함양", "거창", "합천",
];

/// 시군 대표지점
const REP_STN: [(&str, &str); 18] = [
    ("창원", "155"),
    ("진주", "192"),
    ("통영", "162"),
    ("사천", "917"),
    ("김해", "253"),
    ("밀양", "288"),
    ("거제", "294"),
    ("양산", "257"),
    ("의령", "263"),
    ("함안", "920"),
    ("창녕", "919"),
    ("고성", "918"),
    ("남해", "295"),
    ("하동", "932"),
    ("산청", "289"),
    ("함양", "264"),
    ("거창", "284"),
    ("합천", "285"),
];

/// 단기예보 권역 — (이름, 시군, 띠, 위 권역)
pub const ZONES: [(&str, &[&str], &str, Option<&str>); 7] = [
    (
        "경남서부내륙",
        &["함양", "거창", "합천", "진주", "하동", "산청"],
        "서부내륙",
        None,
    ),
    (
        "북서내륙",
        &["함양", "거창", "합천"],
        "서부내륙",
        Some("경남서부내륙"),
    ),
    (
        "남서내륙",
        &["진주", "하동", "산청"],
        "서부내륙",
        Some("경남서부내륙"),
    ),
    (
        "경남중부내륙",
        &["밀양", "의령", "함안", "창녕"],
        "중동부내륙",
        None,
    ),
    ("경남동부내륙", &["김해", "양산"], "중동부내륙", None),
    ("창원", &["창원"], "남해안", None),
    (
        "경남서부남해안",
        &["통영", "사천", "거제", "고성", "남해"],
        "남해안",
        None,
    ),
];

/// 파이썬의 `REP_STN.get(sigun) == stn`
pub fn is_rep(sigun: &str, stn: &str) -> bool {
    REP_STN.iter().any(|(s, r)| *s == sigun && *r == stn)
}

/// `ORDER.index(sigun) if sigun in ORDER else 99`
pub fn order_index(sigun: &str) -> usize {
    ORDER.iter().position(|s| *s == sigun).unwrap_or(99)
}

pub struct Station {
    pub stn: String,
    pub name: String,
    pub sigun: String,
}

/// 경남 AWS 56지점 — data/aws_stations.json 순서 그대로(파이썬 판 STN_NAME 의 차례).
pub static STATIONS: LazyLock<Vec<Station>> = LazyLock::new(|| {
    let v: Value = serde_json::from_str(crate::minute::STATIONS_JSON).unwrap_or_default();
    let text = |s: &Value, k: &str| s[k].as_str().unwrap_or_default().to_owned();
    v["stations"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| Station {
            stn: text(s, "stn"),
            name: text(s, "name"),
            sigun: text(s, "sigun"),
        })
        .collect()
});

pub fn is_kma(stn: &str) -> bool {
    STATIONS.iter().any(|s| s.stn == stn)
}

/// data/gyeongnam_grids.json 의 사본(시험이 원본과 견준다)
const GRIDS_JSON: &str = include_str!("../data/gyeongnam_grids.json");

/// 시군 → 그 시군 단기예보 격자 칸(x, y) — 겹친 칸은 처음 것만(파이썬 dict.fromkeys)
pub static SIGUN_XY: LazyLock<HashMap<String, Vec<(i64, i64)>>> = LazyLock::new(|| {
    let v: Value = serde_json::from_str(GRIDS_JSON).unwrap_or_default();
    v["sigun_grids"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(s, items)| {
            let mut xy: Vec<(i64, i64)> = Vec::new();
            for it in items.as_array().into_iter().flatten() {
                let c = (
                    it["xy"][0].as_i64().unwrap_or_default(),
                    it["xy"][1].as_i64().unwrap_or_default(),
                );
                if !xy.contains(&c) {
                    xy.push(c);
                }
            }
            (s.clone(), xy)
        })
        .collect()
});

/// 시군 → (격자 칸, 읍면동) 전부, 파일 차례 그대로 — 파이썬 판 queries.short_emd 의 xy 표(한 칸을 여러 읍면동이 함께 쓴다)
pub type Cells = Vec<((i64, i64), String)>;

pub static SIGUN_EMD: LazyLock<HashMap<String, Cells>> = LazyLock::new(|| {
    let v: Value = serde_json::from_str(GRIDS_JSON).unwrap_or_default();
    v["sigun_grids"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(s, items)| {
            let cells = items
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|it| {
                    let xy = (it["xy"][0].as_i64()?, it["xy"][1].as_i64()?);
                    Some((xy, it["emd"].as_str()?.to_owned()))
                })
                .collect();
            (s.clone(), cells)
        })
        .collect()
});

#[cfg(test)]
mod tests {
    use super::{GRIDS_JSON, SIGUN_EMD, SIGUN_XY, STATIONS};

    #[test]
    fn grids_parse() {
        // server/data/gyeongnam_grids.json — 이 저장소가 원본이다
        let parse = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
        assert_eq!(SIGUN_XY["창원"].len(), 23);
        assert_eq!(SIGUN_XY.len(), 18);
        // 칸 · 읍면동이 모두 읽혔나(빠진 줄 없이)
        let src = parse(GRIDS_JSON);
        for (sg, cells) in SIGUN_EMD.iter() {
            assert_eq!(
                cells.len(),
                src["sigun_grids"][sg].as_array().unwrap().len(),
                "{sg}"
            );
        }
        assert_eq!(STATIONS.len(), 56);
    }
}
