//! 위키 판정값(`data/판정값.csv`) — 파이썬 판 `ai.rules` · `ai.ladder_list` 와 `csv.DictReader`(excel 꼴).
//!
//! 파이썬 판은 CSV 를 (경로, mtime) 열쇠로 기억하고 5초마다 한 번만 본다. Rust 는 매번 읽되, 파이썬 판 기억과 다를 수 있는
//! 때는 넘긴다(`Rules::read` 가 None): 파일이 없음(파이썬 판은 그때 앞에 읽은 값을 5초 동안 내기도 한다) · 막 바뀜(mtime · ctime 이
//! `FRESH` 안) · 64KB 넘음(필드 한도 131072 글자) · NUL · 16자리 넘는 값 · 값이 ASCII 가 아님(isdigit · repr) ·
//! 읽기 오류(권한 — 두 컨테이너의 사용자가 다르다). 자세한 까닭은 PORTING.md 'AI · 위키 읽기'.

use std::{
    path::Path,
    time::{Duration, SystemTime},
};

use crate::py;

/// 파이썬 판 `RULE_DEFAULT` — 차례 그대로(오류 글이 이 차례로 나간다)
pub const DEFAULT: [(&str, i64); 28] = [
    ("비상1단계_호우주의보_시군", 4),
    ("비상2단계_호우경보_시군", 3),
    ("긴급재난문자_1시간", 50),
    ("긴급재난문자_3시간", 90),
    ("긴급재난문자_1시간_단독", 72),
    ("상황전파_1시간", 20),
    ("상황전파_일", 100),
    ("산사태_통제_12시간", 65),
    ("산사태_통제_24시간", 90),
    ("산사태_사전대피_12시간", 80),
    ("산사태_사전대피_24시간", 110),
    ("산사태_사전대피_예보시우량", 50),
    ("산사태_사전대피_야간예보시우량", 30),
    ("산사태_긴급대피_12시간", 150),
    ("산사태_긴급대피_24시간", 210),
    ("하천_통제_시우량", 30),
    ("하천_통제_지속시간", 3),
    ("하천_사전대피_누적", 200),
    ("하천_사전대피_예보시우량", 30),
    ("하천_긴급대피_누적", 200),
    ("하천_긴급대피_시우량", 30),
    ("지하공간_사전대피_15분", 20),
    ("지하공간_사전대피_예보시우량", 55),
    ("지하공간_긴급대피_15분", 30),
    ("지하공간_긴급대피_시우량", 55),
    ("비상1단계_대설주의보_시군", 4),
    ("비상1단계_대설경보_시군", 1),
    ("비상2단계_대설경보_시군", 4),
];

/// 파이썬 판 5초 기억 두 겹(`wiki_source` · `rules` 의 seen) — 이보다 새로 바뀐 CSV 는 파이썬 판이 아직 옛 값을 낼 수 있다
pub const FRESH: Duration = Duration::from_secs(12);
const MAX_BYTES: u64 = 64 * 1024;

/// `rules()` 의 값 — 판정값(파이썬 dict 차례) · 오류 글 · 출처.
#[derive(Debug, Clone, PartialEq)]
pub struct Rules {
    pub v: Vec<(&'static str, i64)>,
    pub err: Vec<String>,
    pub src: &'static str,
}

impl Rules {
    fn defaults() -> Vec<(&'static str, i64)> {
        DEFAULT.to_vec()
    }

    pub fn get(&self, k: &str) -> i64 {
        self.v
            .iter()
            .find(|(n, _)| *n == k)
            .map(|(_, x)| *x)
            .expect("판정값 열쇠는 RULE_DEFAULT 안의 것만 부른다")
    }

    pub fn to_json(&self) -> serde_json::Value {
        let v: serde_json::Map<String, serde_json::Value> = self
            .v
            .iter()
            .map(|(k, x)| ((*k).to_owned(), (*x).into()))
            .collect();
        serde_json::json!({"v": v, "err": self.err, "src": self.src})
    }

    /// 위키 폴더의 판정값 — 파이썬 판과 같은 값을 장담 못 하면 None.
    pub fn read(wiki: &Path, now: SystemTime, fresh: Duration) -> Option<Self> {
        let p = wiki.join("data").join("판정값.csv");
        let meta = match std::fs::metadata(&p) {
            Ok(m) => m,
            // 파이썬 판 없이(GN_NO_PYTHON) — 기억이 없으니 파이썬 판 ai.rules 의 '없음' 답 그대로(기본값)
            Err(_) if crate::nopy::on() => {
                return Some(Self {
                    v: Self::defaults(),
                    err: vec!["위키에 data/판정값.csv 가 없다".into()],
                    src: "기본값",
                });
            }
            Err(_) => return None, // 없음 → 파이썬 판은 기억에 따라 다르다
        };
        let recent = |t: std::io::Result<SystemTime>| {
            t.ok()
                .is_none_or(|t| now.duration_since(t).is_ok_and(|d| d < fresh) || t > now)
        };
        // 파이썬 판 없이(GN_NO_PYTHON) — 견줄 파이썬 판 기억이 없다: 막 바뀐 판정값도 지금 읽은 값
        if !crate::nopy::on() && (recent(meta.modified()) || recent(ctime(&meta))) {
            return None;
        }
        if meta.is_dir() {
            return Self::from_rows(Err("IsADirectoryError"));
        }
        if !meta.is_file() || meta.len() > MAX_BYTES {
            return None;
        }
        // 못 읽으면 넘긴다 — 권한 오류도(두 컨테이너의 사용자가 다르다: 파이썬 판 root · Rust 65534)
        let bytes = std::fs::read(&p).ok()?;
        if bytes.contains(&0) {
            return None;
        }
        let body = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        let rows = match std::str::from_utf8(body) {
            Ok(t) => Ok(dict_rows(t)),
            Err(_) => Err("UnicodeDecodeError"),
        };
        Self::from_rows(rows)
    }

    /// `{항목: 값}` 을 만든 뒤의 파이썬 판 셈. rows = (항목, 값) 줄들(못 읽었으면 예외 이름).
    /// None = 파이썬 판이 500 을 낼 모양(항목 칸이 빈 줄 — `None.strip()`) · 값이 ASCII 가 아님(`isdigit` · `int` · repr 을
    /// 다 옮기지 않았다) · 16자리 넘는 숫자.
    fn from_rows(rows: Result<Option<Vec<(String, String)>>, &str>) -> Option<Self> {
        let mut v = Self::defaults();
        let mut err = Vec::new();
        let got: Vec<(String, String)> = match rows {
            Ok(Some(rows)) => {
                let mut got: Vec<(String, String)> = Vec::new();
                for (k, x) in rows {
                    match got.iter_mut().find(|(n, _)| *n == k) {
                        Some(slot) => slot.1 = x,
                        None => got.push((k, x)),
                    }
                }
                got
            }
            Ok(None) => return None,
            Err(name) => {
                err.push(format!("data/판정값.csv 를 못 읽었다 ({name})"));
                Vec::new()
            }
        };
        for (k, slot) in v.iter_mut() {
            match got.iter().find(|(n, _)| n == k) {
                None => err.push(format!("{k} 줄이 없다")),
                Some((_, x)) if !x.is_ascii() => return None,
                Some((_, x)) if x.bytes().all(|b| b.is_ascii_digit()) && !x.is_empty() => {
                    match ascii_int(x)? {
                        n if n > 0 => *slot = n,
                        _ => err.push(format!("{k} = {} — 양의 정수가 아니다", py::str_repr(x))),
                    }
                }
                Some((_, x)) => {
                    err.push(format!("{k} = {} — 양의 정수가 아니다", py::str_repr(x)));
                }
            }
        }
        let g = |k: &str| v.iter().find(|(n, _)| *n == k).map_or(0, |(_, x)| *x);
        if g("비상1단계_호우주의보_시군") < 2
            || g("긴급재난문자_1시간_단독") <= g("긴급재난문자_1시간")
            || g("산사태_사전대피_12시간") <= g("산사태_통제_12시간")
            || g("지하공간_긴급대피_15분") <= g("지하공간_사전대피_15분")
            || g("비상2단계_대설경보_시군") < g("비상1단계_대설경보_시군")
        {
            err.push("단계가 겹친다 — 전부 기본값으로".into());
            v = Self::defaults();
        }
        let src = if err.is_empty() {
            "위키"
        } else {
            "위키(일부 기본값)"
        };
        Some(Self { v, err, src })
    }
}

/// ASCII 숫자 글의 `int(s)` — 15자리까지(파이썬 int 는 끝이 없다 — 그 밖은 None 으로 넘긴다).
fn ascii_int(s: &str) -> Option<i64> {
    if s.len() > 15 {
        return None;
    }
    s.parse().ok()
}

#[cfg(unix)]
pub(crate) fn ctime(m: &std::fs::Metadata) -> std::io::Result<SystemTime> {
    use std::os::unix::fs::MetadataExt;
    let secs = u64::try_from(m.ctime()).map_err(std::io::Error::other)?;
    let nanos = u32::try_from(m.ctime_nsec()).map_err(std::io::Error::other)?;
    Ok(SystemTime::UNIX_EPOCH + Duration::new(secs, nanos))
}

#[cfg(not(unix))]
pub(crate) fn ctime(m: &std::fs::Metadata) -> std::io::Result<SystemTime> {
    m.modified()
}

/// `csv.DictReader(f)` 에서 `(r.get("항목", "").strip(), (r.get("값") or "").strip())` 줄들.
/// 항목 칸이 빠진 줄(restval None)이 있으면 None — 파이썬 판은 AttributeError(500).
fn dict_rows(text: &str) -> Option<Vec<(String, String)>> {
    let mut records = csv_records(text).into_iter();
    let Some(fields) = records.next() else {
        return Some(Vec::new());
    };
    let mut out = Vec::new();
    for row in records {
        if row.is_empty() {
            continue;
        }
        // dict(zip(fieldnames, row)) + restkey(None) · restval(None) — 같은 이름은 마지막 값
        let cell = |name: &str| -> Option<Option<&str>> {
            let pos = fields.iter().rposition(|f| f == name)?;
            Some(row.get(pos).map(String::as_str))
        };
        let key = match cell("항목") {
            None => String::new(),
            Some(None) => return None,
            Some(Some(k)) => crate::pyjson::strip(k).to_owned(),
        };
        let val = match cell("값") {
            Some(Some(x)) => crate::pyjson::strip(x).to_owned(),
            _ => String::new(),
        };
        out.push((key, val));
    }
    Some(out)
}

#[derive(Clone, Copy, PartialEq)]
enum St {
    StartRecord,
    StartField,
    InField,
    InQuoted,
    QuoteInQuoted,
    EatCrnl,
}

/// CPython `_csv` 읽기(excel 꼴: `,` · `"` · doublequote · strict 아님) — `open(newline="")` 의 줄 나누기(\r\n · \r · \n) 포함.
/// NUL · 필드 한도는 부르는 쪽이 미리 거른다(넘김).
pub(crate) fn csv_records(text: &str) -> Vec<Vec<String>> {
    let mut lines: Vec<&str> = Vec::new();
    let mut start = 0;
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\n' => {
                lines.push(&text[start..=i]);
                start = i + 1;
            }
            b'\r' => {
                let end = if b.get(i + 1) == Some(&b'\n') {
                    i + 1
                } else {
                    i
                };
                lines.push(&text[start..=end]);
                start = end + 1;
                i = end;
            }
            _ => {}
        }
        i += 1;
    }
    if start < b.len() {
        lines.push(&text[start..]);
    }

    let mut out = Vec::new();
    let mut lines = lines.into_iter();
    loop {
        let mut st = St::StartRecord;
        let mut fields: Vec<String> = Vec::new();
        let mut field = String::new();
        let mut field_len = 0usize;
        loop {
            let Some(line) = lines.next() else {
                // 끝 — 따옴표 안이었거나 글자가 남았으면 그 필드를 넣고 돌려준다
                if field_len != 0 || st == St::InQuoted {
                    fields.push(std::mem::take(&mut field));
                    out.push(fields);
                }
                return out;
            };
            for c in line.chars().map(Some).chain(std::iter::once(None)) {
                let nl = matches!(c, Some('\n' | '\r'));
                let eol = c.is_none();
                let mut save = |st_next: St, fields: &mut Vec<String>, field: &mut String| {
                    fields.push(std::mem::take(field));
                    field_len = 0;
                    st_next
                };
                if st == St::StartRecord {
                    if eol {
                        continue;
                    }
                    if nl {
                        st = St::EatCrnl;
                        continue;
                    }
                    st = St::StartField;
                }
                st = match st {
                    St::StartField => {
                        if nl || eol {
                            save(
                                if eol { St::StartRecord } else { St::EatCrnl },
                                &mut fields,
                                &mut field,
                            )
                        } else if c == Some('"') {
                            St::InQuoted
                        } else if c == Some(',') {
                            save(St::StartField, &mut fields, &mut field)
                        } else {
                            field.extend(c);
                            field_len += 1;
                            St::InField
                        }
                    }
                    St::InField => {
                        if nl || eol {
                            save(
                                if eol { St::StartRecord } else { St::EatCrnl },
                                &mut fields,
                                &mut field,
                            )
                        } else if c == Some(',') {
                            save(St::StartField, &mut fields, &mut field)
                        } else {
                            field.extend(c);
                            field_len += 1;
                            St::InField
                        }
                    }
                    St::InQuoted => {
                        if eol {
                            St::InQuoted
                        } else if c == Some('"') {
                            St::QuoteInQuoted
                        } else {
                            field.extend(c);
                            field_len += 1;
                            St::InQuoted
                        }
                    }
                    St::QuoteInQuoted => {
                        if c == Some('"') {
                            field.push('"');
                            field_len += 1;
                            St::InQuoted
                        } else if c == Some(',') {
                            save(St::StartField, &mut fields, &mut field)
                        } else if nl || eol {
                            save(
                                if eol { St::StartRecord } else { St::EatCrnl },
                                &mut fields,
                                &mut field,
                            )
                        } else {
                            field.extend(c);
                            field_len += 1;
                            St::InField
                        }
                    }
                    St::EatCrnl => {
                        if eol {
                            St::StartRecord
                        } else {
                            // 줄 나누기 뒤라 \r · \n 밖의 글자는 오지 않는다
                            St::EatCrnl
                        }
                    }
                    St::StartRecord => unreachable!("위에서 StartField 로 바꿨다"),
                };
            }
            if st == St::StartRecord {
                out.push(fields);
                break;
            }
        }
    }
}

// ── 도움말 '판정 기준'(ai.ladder_list) ────────────────────────────────

const FAMILY: [&str; 5] = ["산사태", "하천", "지하공간", "침수·해안", "야외·기타"];

/// `ladders(빈 줄, False, [])` 의 (유형, 단계, 규칙 글) — 값은 보지 않는다.
fn ladder_rules(r: &Rules) -> Vec<(&'static str, &'static str, String)> {
    let l = |k: &str| r.get(&format!("산사태_{k}"));
    let h = |k: &str| r.get(&format!("하천_{k}"));
    let u = |k: &str| r.get(&format!("지하공간_{k}"));
    let acc = |stage: &'static str| -> Vec<(&'static str, &'static str, String)> {
        [12, 24]
            .iter()
            .map(|hr| {
                (
                    "산사태",
                    stage,
                    format!("{hr}시간 {}㎜↑(실황)", l(&format!("{stage}_{hr}시간"))),
                )
            })
            .collect()
    };
    let mut out = Vec::new();
    out.extend(acc("통제"));
    out.push((
        "산사태",
        "통제",
        "산림청 산사태 예측정보 주의보↑(시군)".into(),
    ));
    out.extend(acc("사전대피"));
    out.push((
        "산사태",
        "사전대피",
        format!("시간당 {}㎜↑ 예보", l("사전대피_예보시우량")),
    ));
    out.push((
        "산사태",
        "사전대피",
        format!(
            "취약시간대(21~06시) 시간당 {}㎜↑ 예보",
            l("사전대피_야간예보시우량")
        ),
    ));
    out.push((
        "산사태",
        "사전대피",
        "산림청 산사태 예측정보 예비경보↑(시군 · 주의보면 근접)".into(),
    ));
    out.extend(acc("긴급대피"));
    out.push((
        "산사태",
        "긴급대피",
        "산림청 산사태 예측정보 경보(시군)".into(),
    ));
    out.push((
        "하천",
        "통제",
        format!(
            "{}㎜/h↑ {}시간 이상 지속 예보",
            h("통제_시우량"),
            h("통제_지속시간")
        ),
    ));
    out.push((
        "하천",
        "사전대피",
        format!(
            "누적 {}㎜↑ + {}㎜/h↑ 예보",
            h("사전대피_누적"),
            h("사전대피_예보시우량")
        ),
    ));
    out.push((
        "하천",
        "긴급대피",
        format!(
            "누적 {}㎜↑ + {}㎜/h↑ 실제",
            h("긴급대피_누적"),
            h("긴급대피_시우량")
        ),
    ));
    for (stage, rule) in [
        ("긴급대피", "호우경보 · 태풍경보 발령"),
        ("통제", "홍수주의보 수준 하천수위(주의보 수위↑, 홍수통제소)"),
        ("긴급대피", "홍수경보 수준 하천수위(경보 수위↑, 홍수통제소)"),
        ("통제", "홍수주의보 발령(홍수통제소)"),
        ("긴급대피", "홍수경보 발령(홍수통제소)"),
    ] {
        out.push(("하천", stage, rule.into()));
    }
    out.push(("지하공간", "통제", "(지하차도) 호우특보 발령".into()));
    out.push((
        "지하공간",
        "사전대피",
        format!(
            "15분 {}㎜↑ + 시간당 {}㎜↑ 예보",
            u("사전대피_15분"),
            u("사전대피_예보시우량")
        ),
    ));
    out.push((
        "지하공간",
        "긴급대피",
        format!(
            "15분 {}㎜↑ + 시간당 {}㎜↑ 실제",
            u("긴급대피_15분"),
            u("긴급대피_시우량")
        ),
    ));
    out
}

fn ladder_src(rule: &str) -> &'static str {
    if rule.contains("홍수통제소") {
        "하천 수위 · 홍수예보(홍수통제소)"
    } else if rule.contains("산림청") {
        "산림청 산사태 예측정보(시군 단위 · 호우 · 태풍 특보 때 받는다)"
    } else if rule.contains("발령") {
        "기상특보"
    } else if rule.contains("예보") {
        "초단기 · 단기예보"
    } else {
        "실황(AWS · 격자)"
    }
}

/// `{"rows": ai.ladder_list()}`
pub fn ladder_list(r: &Rules) -> serde_json::Value {
    let mut rows = ladder_rules(r);
    let rank = |s: &str| match s {
        "통제" => 0,
        "사전대피" => 1,
        "긴급대피" => 2,
        _ => 9,
    };
    let fam = |f: &str| FAMILY.iter().position(|x| *x == f).unwrap_or(9);
    rows.sort_by_key(|(f, s, _)| (fam(f), rank(s))); // 안정 정렬 — 파이썬 sorted 와 같다
    let rows: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|(f, s, rule)| {
            serde_json::json!({"fam": f, "stage": s, "src": ladder_src(&rule), "rule": rule})
        })
        .collect();
    serde_json::json!({ "rows": rows })
}

#[cfg(test)]
mod tests {
    use super::{Rules, csv_records, dict_rows};

    #[test]
    fn csv_like_python() {
        // 파이썬 3.13 list(csv.reader(io.StringIO(t, newline=""))) 로 잰 값
        let cases: [(&str, &[&[&str]]); 9] = [
            ("a,b\r\nc,d\n", &[&["a", "b"], &["c", "d"]]),
            ("a,\"b,c\"\n", &[&["a", "b,c"]]),
            ("\"x\"\"y\",z", &[&["x\"y", "z"]]),
            ("a,\"b\"c,d\n", &[&["a", "bc", "d"]]),
            ("\"un", &[&["un"]]),
            ("\"q\nr\"\rs\n", &[&["q\nr"], &["s"]]),
            ("\n\na\n", &[&[], &[], &["a"]]),
            ("a,\n,\n", &[&["a", ""], &["", ""]]),
            ("x\ry", &[&["x"], &["y"]]),
        ];
        for (t, want) in cases {
            let got = csv_records(t);
            let want: Vec<Vec<String>> = want
                .iter()
                .map(|r| r.iter().map(|s| (*s).to_owned()).collect())
                .collect();
            assert_eq!(got, want, "{t:?}");
        }
    }

    /// 파이썬 3.13 `list(csv.reader(io.StringIO(t, newline="")))` 로 잰 616가지(고른 16 + 무작위 600, 씨 20261205 —
    /// 글자 a · b · 가 · , · " · 공백 · \r · \n · \r\n)
    #[test]
    fn csv_corpus_from_python() {
        let cases: Vec<(String, Vec<Vec<String>>)> =
            serde_json::from_str(include_str!("csv_cases.json")).unwrap();
        assert_eq!(cases.len(), 616);
        for (t, want) in cases {
            assert_eq!(csv_records(&t), want, "{t:?}");
        }
    }

    #[test]
    fn rows_and_errors() {
        let t = "항목,값,설명\n비상1단계_호우주의보_시군, 5 ,x\n긴급재난문자_1시간,abc\n긴급재난문자_3시간\n";
        let r = Rules::from_rows(Ok(dict_rows(t))).unwrap();
        assert_eq!(r.get("비상1단계_호우주의보_시군"), 5);
        assert_eq!(r.err[0], "비상2단계_호우경보_시군 줄이 없다");
        assert!(
            r.err
                .contains(&"긴급재난문자_1시간 = 'abc' — 양의 정수가 아니다".to_owned())
        );
        assert!(
            r.err
                .contains(&"긴급재난문자_3시간 = '' — 양의 정수가 아니다".to_owned())
        );
        assert_eq!(r.src, "위키(일부 기본값)");
        // 단계가 겹치면 전부 기본값
        let r = Rules::from_rows(Ok(dict_rows("항목,값\n비상1단계_호우주의보_시군,1\n"))).unwrap();
        assert_eq!(r.err.last().unwrap(), "단계가 겹친다 — 전부 기본값으로");
        assert_eq!(r.get("비상1단계_호우주의보_시군"), 4);
        // 항목 칸이 빠진 줄 → 파이썬 판 500
        assert_eq!(Rules::from_rows(Ok(dict_rows("값,항목\n3\n"))), None);
        // 비 ASCII 값 · 16자리 숫자 → 넘김
        assert_eq!(
            Rules::from_rows(Ok(dict_rows("항목,값\n상황전파_일,٣\n"))),
            None
        );
        assert_eq!(
            Rules::from_rows(Ok(dict_rows("항목,값\n상황전파_일,1234567890123456\n"))),
            None
        );
        assert!(
            Rules::from_rows(Ok(dict_rows("항목,값\n상황전파_일,0\n")))
                .unwrap()
                .err
                .contains(&"상황전파_일 = '0' — 양의 정수가 아니다".to_owned())
        );
        let r = Rules::from_rows(Err("UnicodeDecodeError")).unwrap();
        assert_eq!(
            r.err[0],
            "data/판정값.csv 를 못 읽었다 (UnicodeDecodeError)"
        );
        assert_eq!(r.err.len(), 29);
    }
}
