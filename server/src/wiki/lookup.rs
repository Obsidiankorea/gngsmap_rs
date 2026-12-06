//! 위키 `tools/lookup.py`(우려지역 지구 찾기 — 읽기 전용 CSV 거르기)의 Rust 판.
//!
//! 파이썬 판(`ai._lookup_load`)은 위키 폴더 안의 이 파이썬 파일을 **불러 돌린다** — 위키가 바뀌면 코드도 바뀐다.
//! 그래서 Rust 는 옮겨 온 판(`lookup_ported.py`, 바이트가 같은 사본)의 sha256 을 들고 있다가, 붙인 위키의 `tools/lookup.py` 가
//! 그 판일 때만 답한다(`Code::check`). 아니면 그 요청은 파이썬 판으로 넘긴다 — 위키가 코드를 고치면 Rust 는 저절로 물러난다.
//!
//! 파이썬 판은 불러온 모듈을 **비울 때까지**(`lru_cache` — `POST /api/ai/wiki/reset` · 폴더 바꾸기 · 다시 켜기) 그대로 쓴다.
//! 그러니 지금 파일이 옮긴 판이어도 파이썬 판이 그 앞 판을 들고 있을 수 있다 — Rust 가 넘긴 비우기가 200 으로 끝난 뒤로
//! `tools/lookup.py` 와 `tools` 폴더가 바뀌지 않았을 때만(위키 글 읽기와 같은 증명) 답한다.
//! 같은 폴더에 `lookup` 패키지 · 확장 모듈(`lookup*.so`) 같은 것이 있으면 파이썬 import 가 그쪽을 먼저 집을 수 있어 넘긴다.

use std::{
    path::Path,
    time::{Duration, SystemTime},
};

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::rules::{csv_records, ctime};

/// 옮겨 온 `tools/lookup.py` 판(sha256) — 위키 것이 이 가운데 하나일 때만 Rust 가 답한다.
/// 판을 더할 때: 새 판을 `lookup_ported.py` 로 바꾸고 Rust 를 그 판에 맞춘 뒤 정답(`lookup_truth.py`)을 다시 잰다.
pub const PORTED: [&str; 1] = ["19175a5a886546e357abc73ee0909c5cec720af9ca623299e6b1a96b29b71fc8"];

/// 파이썬 판 `PUBLIC_FIELDS` — 차례 그대로
pub const PUBLIC_FIELDS: [&str; 10] = [
    "지역ID",
    "유형",
    "원문구분",
    "시군",
    "지구명",
    "읍면동",
    "리",
    "인원",
    "대피기준",
    "대피장소",
];

const LANDSLIDE: [&str; 10] = [
    "산사태",
    "산사태취약지구",
    "산지부 복개시설",
    "급경사지(붕괴위험)",
    "급경사지(위험사면)",
    "자연재해위험개선지구(붕괴)",
    "소규모시설(농로)",
    "태양광(경사지)",
    "태양광(산지)",
    "시특법시설(붕괴우려)",
];

const LIMITATIONS: [&str; 5] = [
    "A missing record is not proof of safety or absence of hazard.",
    "No coordinates; station or grid rainfall is not proven site rainfall.",
    "Threshold text is not parsed into automatic AND/OR rules.",
    "Forecast, observed and antecedent rainfall must not be substituted.",
    "Counts are source rows, not deduplicated facilities or current evacuees.",
];

pub const SOURCE: &str = "data/인명피해 우려지역.csv";
pub const SOURCE_BASIS: &str = "2026-05 supplied plan; current validity not independently verified";

/// 파이썬 `_csv` 필드 한도(131072 글자) — 이만큼이면 넘긴다(한 글자 차이의 갈래는 짐작하지 않는다)
const FIELD_LIMIT: usize = 131_072;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    All,
    Landslide,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::All => "all",
            Kind::Landslide => "landslide",
        }
    }
}

/// 지구 한 줄 — PUBLIC_FIELDS 차례의 값(짧은 줄의 빈 칸은 None — 파이썬 DictReader restval)
pub type Site = [Option<String>; 10];

/// `lookup_sites` 의 값 — 상수 칸은 `to_json` 이 채운다.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub sigun: String,
    pub emd: Option<String>,
    pub kind: Kind,
    /// Counter(유형) — 처음 나온 차례
    pub types: Vec<(Option<String>, usize)>,
    pub omitted: Vec<String>,
    pub sites: Vec<Site>,
}

impl Found {
    /// 한 칸 — PUBLIC_FIELDS 이름으로
    pub fn field<'a>(site: &'a Site, name: &str) -> Option<&'a str> {
        let i = PUBLIC_FIELDS.iter().position(|f| *f == name)?;
        site[i].as_deref()
    }

    /// 빈 칸(None)이 있는 지구가 있는가 — 쓰는 쪽(상황판단)이 파이썬 None 셈을 옮기지 않았으면 넘긴다
    pub fn has_none(&self) -> bool {
        self.sites.iter().any(|s| s.iter().any(Option::is_none))
    }

    /// 파이썬 판이 돌려주는 dict 를 `json.dumps` 한 것과 같은 값. 유형 None 과 글 "null" 이 같이 있으면
    /// 파이썬 판은 같은 열쇠 둘을 쓴다 — 그 꼴은 None(넘김).
    pub fn to_json(&self) -> Option<Value> {
        let mut types = Map::new();
        for (k, n) in &self.types {
            let key = k.clone().unwrap_or_else(|| "null".to_owned());
            if types.insert(key, json!(n)).is_some() {
                return None;
            }
        }
        let sites: Vec<Value> = self
            .sites
            .iter()
            .map(|s| {
                Value::Object(
                    PUBLIC_FIELDS
                        .iter()
                        .zip(s)
                        .map(|(k, v)| ((*k).to_owned(), json!(v)))
                        .collect(),
                )
            })
            .collect();
        Some(json!({
            "source": SOURCE, "source_basis": SOURCE_BASIS,
            "sigun": self.sigun, "emd": self.emd, "kind": self.kind.name(), "match_mode": "exact_source_spelling",
            "count": self.sites.len(), "types": types, "assessment": "not_evaluated",
            "limitations": LIMITATIONS, "omitted_fields": self.omitted, "sites": sites,
        }))
    }
}

/// 파이썬 판이 예외를 낼 꼴(그 요청은 파이썬 판이 답한다) 또는 같은 답을 장담 못 하는 꼴.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    /// 머리 줄이 없음(빈 파일 — TypeError) · 필요한 칸이 머리에 없음(KeyError) · 모르는 kind(ValueError)
    Raises,
    /// UTF-8 아님 · NUL · 필드 한도
    Unsure,
}

/// `lookup_sites(vault, sigun, emd, kind)` — CSV 바이트로. 파일 열기는 부르는 쪽(`Code::read`)이.
pub fn lookup_sites(raw: &[u8], sigun: &str, emd: Option<&str>, kind: Kind) -> Result<Found, Pass> {
    // open(encoding="utf-8-sig", newline="") — 앞 BOM 하나를 떼고 UTF-8 로(못 읽으면 UnicodeDecodeError)
    let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    let text = std::str::from_utf8(raw).map_err(|_| Pass::Unsure)?;
    if text.contains('\0') {
        return Err(Pass::Unsure);
    }
    let records = csv_records(text);
    if records
        .iter()
        .flatten()
        .any(|f| f.chars().count() >= FIELD_LIMIT)
    {
        return Err(Pass::Unsure);
    }
    let mut records = records.into_iter();
    // reader.fieldnames — 첫 줄(빈 줄이면 빈 목록). 줄이 하나도 없으면 None → `for name in None` TypeError
    let fields = records.next().ok_or(Pass::Raises)?;
    let omitted: Vec<String> = fields
        .iter()
        .filter(|f| !PUBLIC_FIELDS.contains(&f.as_str()))
        .cloned()
        .collect();
    // dict(zip(fieldnames, row)) + restval None — 같은 이름은 마지막 자리, 그 자리가 줄 밖이면 None. 없는 이름은 KeyError.
    let pos = |name: &str| fields.iter().rposition(|f| f == name);
    let cell = |row: &[String], name: &str| -> Result<Option<String>, Pass> {
        let p = pos(name).ok_or(Pass::Raises)?;
        Ok(row.get(p).cloned())
    };
    let mut sites: Vec<Site> = Vec::new();
    for row in records.filter(|r| !r.is_empty()) {
        if cell(&row, "시군")?.as_deref() != Some(sigun) {
            continue;
        }
        if let Some(e) = emd
            && cell(&row, "읍면동")?.as_deref() != Some(e)
        {
            continue;
        }
        let mut site: Site = Default::default();
        for (slot, name) in site.iter_mut().zip(PUBLIC_FIELDS) {
            *slot = cell(&row, name)?;
        }
        sites.push(site);
    }
    if kind == Kind::Landslide {
        sites.retain(|s| {
            Found::field(s, "유형").is_some_and(|t| LANDSLIDE.contains(&t)) // None in set → 거짓
        });
    }
    let mut types: Vec<(Option<String>, usize)> = Vec::new();
    for s in &sites {
        let t = s[1].clone();
        match types.iter_mut().find(|(k, _)| *k == t) {
            Some((_, n)) => *n += 1,
            None => types.push((t, 1)),
        }
    }
    Ok(Found {
        sigun: sigun.to_owned(),
        emd: emd.map(str::to_owned),
        kind,
        types,
        omitted,
        sites,
    })
}

/// 붙인 위키의 `tools/lookup.py` 가 옮긴 판이고 파이썬 판이 그 판을 불러 쓰고 있다고 말할 수 있는가.
pub struct Code;

impl Code {
    /// `reset` = Rust 가 넘긴 비우기가 200 으로 끝난 시각, `margin` = 시각 여유. 위키 뿌리 `root`.
    pub fn check(root: &Path, reset: Option<SystemTime>, margin: Duration) -> bool {
        // 파이썬 판 없이(GN_NO_PYTHON) — Rust 판이 원본이다(위키 lookup.py 판 · 비우기 증명이 필요 없다)
        if crate::nopy::on() {
            return true;
        }
        let Some(reset) = reset else {
            return false;
        };
        let tools = root.join("tools");
        let src = tools.join("lookup.py");
        let settled = |p: &Path| {
            std::fs::symlink_metadata(p)
                .ok()
                .filter(|m| !m.file_type().is_symlink())
                .and_then(|m| ctime(&m).ok())
                .is_some_and(|t| t + margin < reset)
        };
        // 위키 뿌리 · tools 가 바로가기면 파이썬 판과 같은 파일을 보는지 짐작하지 않는다
        if !settled(&tools) || !settled(&src) || !Self::alone(&tools) {
            return false;
        }
        let Ok(b) = std::fs::read(&src) else {
            return false;
        };
        let sha: String = Sha256::digest(&b)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect();
        PORTED.contains(&sha.as_str())
    }

    /// 비우기 시각 증명 없이 — 위키의 `lookup.py` 가 옮긴 판이고 `tools` 가 홀로인가(5분 알림처럼 파이썬 판 기억과 견줄 일이 없는 곳).
    pub fn ported_now(root: &Path) -> bool {
        Self::check(
            root,
            Some(SystemTime::now() + Duration::from_secs(1)),
            Duration::ZERO,
        )
    }

    /// `tools` 안에 `lookup.py` 말고 `lookup` 으로 불릴 수 있는 것(패키지 폴더 · 확장 모듈 · 바이트코드 · 바로가기)이 없다
    fn alone(tools: &Path) -> bool {
        let Ok(rd) = std::fs::read_dir(tools) else {
            return false;
        };
        for ent in rd {
            let Ok(ent) = ent else { return false };
            let name = ent.file_name();
            let Some(name) = name.to_str() else {
                return false;
            };
            let lookupish = name == "lookup" || name.starts_with("lookup.");
            if lookupish && name != "lookup.py" {
                return false;
            }
            if name == "lookup.py" && !ent.file_type().is_ok_and(|t| t.is_file()) {
                return false;
            }
        }
        true
    }

    /// 우려지역 CSV 바이트 — 없거나 못 읽으면 None(파이썬 판은 FileNotFoundError → 503 등, 넘김)
    pub fn read_csv(root: &Path) -> Option<Vec<u8>> {
        std::fs::read(root.join("data").join("인명피해 우려지역.csv")).ok()
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    fn kind(s: &str) -> Option<Kind> {
        match s {
            "all" => Some(Kind::All),
            "landslide" => Some(Kind::Landslide),
            _ => None,
        }
    }

    /// 옮겨 온 판의 사본이 PORTED 의 sha 와 같다 — 사본을 바꾸고 판을 안 고치면(또는 그 반대) 여기서 걸린다
    #[test]
    fn ported_copy_matches_hash() {
        let b = include_bytes!("lookup_ported.py.txt");
        let sha: String = Sha256::digest(b)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect();
        assert_eq!(PORTED, [sha.as_str()]);
        // 옮긴 상수가 사본 글과 같다(손으로 옮긴 글자 실수를 잡는다)
        let src = std::str::from_utf8(b).unwrap();
        for s in LIMITATIONS
            .iter()
            .chain(&LANDSLIDE)
            .chain(&PUBLIC_FIELDS)
            .chain(&[SOURCE, SOURCE_BASIS])
        {
            assert!(src.contains(&format!("'{s}'")), "{s}");
        }
    }

    /// 파이썬 3.13 으로 옮긴 판을 바로 불러 잰 값(lookup_truth.py — 지어낸 CSV 28 · 물음 12)과 같다.
    /// 파이썬 판이 예외를 내면 Rust 는 넘긴다. 파이썬 판이 답했는데 Rust 가 넘기는 것은 `Unsure`(NUL — 파이썬 3.11 부터 읽는다,
    /// 운영 3.14 는 재지 않았다)뿐이다.
    #[test]
    fn same_as_python() {
        let mut s = String::new();
        flate2::read::GzDecoder::new(&include_bytes!("lookup_cases.json.gz")[..])
            .read_to_string(&mut s)
            .unwrap();
        let d: Value = serde_json::from_str(&s).unwrap();
        let cases = d["cases"].as_array().unwrap();
        assert!(cases.len() >= 300, "{}", cases.len());
        let (mut same, mut raised, mut unsure) = (0, 0, 0);
        for c in cases {
            let name = c[0].as_str().unwrap();
            let raw: Vec<u8> = d["csv"][name]
                .as_str()
                .unwrap()
                .chars()
                .map(|ch| u8::try_from(u32::from(ch)).unwrap())
                .collect();
            let (sg, emd, k, want) = (
                c[1].as_str().unwrap(),
                c[2].as_str(),
                c[3].as_str().unwrap(),
                &c[4],
            );
            let got = kind(k)
                .ok_or(Pass::Raises)
                .and_then(|k| lookup_sites(&raw, sg, emd, k));
            let label = format!("{name} · {sg:?} · {emd:?} · {k}");
            match (want.get("raise"), got) {
                (Some(_), Err(_)) => raised += 1,
                (Some(e), Ok(v)) => panic!("{label}: 파이썬 판은 {e}, Rust 는 {:?}", v.to_json()),
                (None, Ok(v)) => {
                    assert_eq!(v.to_json().as_ref(), Some(want), "{label}");
                    same += 1;
                }
                (None, Err(Pass::Unsure)) if name == "NUL" => unsure += 1,
                (None, Err(p)) => panic!("{label}: 파이썬 판은 답했는데 Rust 는 {p:?}"),
            }
        }
        assert_eq!((same, raised, unsure), (226, 88, 11));
    }

    #[test]
    fn field_limit_and_nul_pass() {
        let big = format!("시군,유형\n산청군,{}\n", "a".repeat(FIELD_LIMIT));
        assert_eq!(
            lookup_sites(big.as_bytes(), "산청군", None, Kind::All),
            Err(Pass::Unsure)
        );
        let ok = format!("시군,유형\n산청군,{}\n", "a".repeat(FIELD_LIMIT - 1));
        assert!(lookup_sites(ok.as_bytes(), "x", None, Kind::All).is_ok());
        assert_eq!(
            lookup_sites(b"a,b\n\0,1\n", "x", None, Kind::All),
            Err(Pass::Unsure)
        );
    }

    #[test]
    fn code_check() {
        let dir = std::env::temp_dir().join(format!("gn-lookup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("tools")).unwrap();
        std::fs::write(
            dir.join("tools/lookup.py"),
            include_bytes!("lookup_ported.py.txt"),
        )
        .unwrap();
        std::fs::write(dir.join("tools/test_lookup.py"), b"x").unwrap();
        let m = Duration::from_millis(1);
        let later = SystemTime::now() + Duration::from_secs(5);
        assert!(!Code::check(&dir, None, m), "비운 적 없음");
        assert!(
            !Code::check(&dir, Some(SystemTime::UNIX_EPOCH), m),
            "비운 뒤 바뀜"
        );
        assert!(Code::check(&dir, Some(later), m));
        // 다른 판
        std::fs::write(
            dir.join("tools/lookup.py"),
            b"def lookup_sites(*a): return {}\n",
        )
        .unwrap();
        assert!(!Code::check(&dir, Some(later), m));
        std::fs::write(
            dir.join("tools/lookup.py"),
            include_bytes!("lookup_ported.py.txt"),
        )
        .unwrap();
        assert!(Code::check(&dir, Some(later), m));
        // 먼저 불릴 수 있는 것
        for shadow in [
            "lookup.cpython-313-x86_64-linux-gnu.so",
            "lookup.pyc",
            "lookup",
        ] {
            std::fs::write(dir.join("tools").join(shadow), b"").unwrap();
            assert!(!Code::check(&dir, Some(later), m), "{shadow}");
            std::fs::remove_file(dir.join("tools").join(shadow)).unwrap();
        }
        std::fs::create_dir(dir.join("tools/lookup")).unwrap();
        assert!(!Code::check(&dir, Some(later), m), "패키지 폴더");
        std::fs::remove_dir(dir.join("tools/lookup")).unwrap();
        assert!(Code::check(&dir, Some(later), m));
        std::fs::remove_file(dir.join("tools/lookup.py")).unwrap();
        assert!(!Code::check(&dir, Some(later), m), "없음");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
