//! 예측 분포 이미지 — 파이썬 판 app/collectors/qpf.py(nph-qpf_ana_img, 융합 qpf=B).
//!
//! 가진 것 다음 10분 칸부터 지금까지 한 장씩 훑어 '그림이 올라온 마지막 발표분'을 찾고(해안선 픽셀로 판정),
//! 그 발표분의 프레임을 차례로 받아 경남만 잘라 `cache/qpf/{tmfc}/{ef:03d}.png` 로 둔다. 발표분은 `keep` 개만 남긴다.
//! 그림 다루기(PIL 부분)는 `qpfimg.rs` — 저장 PNG 는 바이트가 아니라 풀어 낸 그림이 파이썬 판과 같다.
//!
//! 범례(설정 `qpf_legend`)는 파이썬 판처럼 **이 프로세스에서** 처음 뽑힐 때 한 번 쓴다(파이썬 판 `_legend_cache` 는
//! 프로세스 메모리 — 한 번 돌고 끝나는 gn-collect 는 돌 때마다 처음이다).

use std::collections::HashSet;

use chrono::{Duration, NaiveDateTime, Timelike};
use rusqlite::{params, types::Value};

use crate::{
    Ctx, Fail,
    kma::KmaError,
    py,
    pyjson::{self, Val},
    qpfimg::{self, Img},
    rain::py_int,
    store::Store,
};

const PATH: &str = "/api/typ03/cgi/dfs/nph-qpf_ana_img";
const KEEP_DEFAULT: i64 = 3;
/// 가진 것이 없을 때 거슬러 훑을 슬롯 수(90분)
const SCAN_BACK: i64 = 9;
/// 프레임이 이보다 많은 설정은 하지 않는다 — 파이썬 판은 그만큼 기상청을 부른다(화면이 고르는 것은 36장까지)
const FRAMES_SANE: i64 = 10_000;

/// qpf.cfg — `db.get_setting("qpf", QPF)`: 저장된 것이 dict 면 기본값 위에 덮는다, 아니면 그것 그대로.
fn cfg(cx: &Ctx<'_>) -> Result<Val, Fail> {
    let mut base = vec![
        ("step".to_string(), pyjson::int(10)),
        ("ahead".to_string(), pyjson::int(360)),
        ("size".to_string(), pyjson::int(1800)),
        ("keep".to_string(), pyjson::int(KEEP_DEFAULT)),
    ];
    Ok(match cx.st.setting("qpf")? {
        None | Some(None) => Val::Obj(base),
        Some(Some(Val::Obj(items))) => {
            for (k, v) in items {
                match base.iter_mut().find(|(b, _)| *b == k) {
                    Some(slot) => slot.1 = v,
                    None => base.push((k, v)),
                }
            }
            Val::Obj(base)
        }
        Some(Some(other)) => other,
    })
}

/// `c[key]` — dict 가 아니면 파이썬 판이 낼 TypeError 글
fn item<'v>(c: &'v Val, key: &str) -> Result<&'v Val, Fail> {
    match c {
        Val::Obj(_) => c.get(key).ok_or_else(|| Fail::Py(py::str_repr(key))),
        Val::List(_) => Err(Fail::Py(
            "list indices must be integers or slices, not str".into(),
        )),
        Val::Str(_) => Err(Fail::Py(
            "string indices must be integers, not 'str'".into(),
        )),
        other => Err(Fail::Py(format!(
            "'{}' object is not subscriptable",
            other.type_name()
        ))),
    }
}

/// qpf.frame_efs — `range(max(10, int(step) // 10 * 10), int(ahead) + 1, step)`
fn frame_efs(c: &Val) -> Result<Vec<i64>, Fail> {
    let step = 10.max(py_int(item(c, "step")?)?.div_euclid(10) * 10);
    let ahead = py_int(item(c, "ahead")?)?;
    let end = ahead
        .checked_add(1)
        .ok_or(Fail::Unsupported("i64 를 넘는 qpf.ahead"))?;
    if end > step && (end - step) / step > FRAMES_SANE {
        return Err(Fail::Unsupported("프레임이 1만 장을 넘는 qpf 설정"));
    }
    Ok((step..end).step_by(step as usize).collect())
}

/// httpx 가 `c["size"]` 를 쓰는 글(primitive_value_to_str)
fn size_text(c: &Val) -> Result<String, Fail> {
    match item(c, "size")? {
        Val::Bool(true) => Ok("true".into()),
        Val::Bool(false) => Ok("false".into()),
        Val::Null => Ok(String::new()),
        Val::Str(s) if !Val::Str(s.clone()).has_lone() => Ok(s.clone()),
        Val::Int(s) => Ok(s.clone()),
        Val::Float(f) => Ok(py::float_repr(*f)),
        _ => Err(Fail::Unsupported(
            "qpf.size 가 목록 · 묶음 · 짝 없는 서로게이트",
        )),
    }
}

/// qpf._slot — 가장 최근 10분 경계
fn slot(now: NaiveDateTime) -> NaiveDateTime {
    let t = now
        .with_second(0)
        .and_then(|t| t.with_nanosecond(0))
        .expect("분");
    t - Duration::minutes(i64::from(t.minute() % 10))
}

fn stamp(t: NaiveDateTime) -> String {
    t.format("%Y%m%d%H%M").to_string()
}

/// `datetime.strptime(s, "%Y%m%d%H%M")` — 12자리 숫자만 받는다(그 밖은 파이썬 판이 어떻게 읽을지 장담 못 함)
fn parse_stamp(s: &str) -> Result<NaiveDateTime, Fail> {
    if s.len() == 12 && s.bytes().all(|b| b.is_ascii_digit()) {
        NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M")
            .map_err(|_| Fail::Unsupported("qpf_frame.tmfc 가 날짜가 아니다"))
    } else {
        Err(Fail::Unsupported("qpf_frame.tmfc 가 12자리 숫자가 아니다"))
    }
}

/// qpf._last_have — `MAX(tmfc)`, 거짓(None · 빈 글 · 0)이면 없음
fn last_have(cx: &Ctx<'_>) -> Result<Option<(String, NaiveDateTime)>, Fail> {
    let v: Value = cx
        .st
        .con
        .query_row("SELECT MAX(tmfc) t FROM qpf_frame", [], |r| r.get(0))?;
    match v {
        Value::Null => Ok(None),
        Value::Text(s) if s.is_empty() => Ok(None),
        Value::Integer(0) => Ok(None),
        Value::Real(0.0) => Ok(None),
        Value::Text(s) => {
            let t = parse_stamp(&s)?;
            Ok(Some((s, t)))
        }
        _ => Err(Fail::Unsupported("qpf_frame.tmfc 가 글이 아니다")),
    }
}

/// 그림 한 장 다루기 — 범례(이 프로세스에서 처음이면)를 챙기고 경남만 자른다.
struct Cropper {
    legend_done: bool,
}

impl Cropper {
    /// qpf._crop — (잘라 낸 그림, 아직 안 올라옴). 저장할 PNG 는 부르는 쪽이 `encode` 한다.
    fn crop(&mut self, cx: &Ctx<'_>, raw: &[u8]) -> Result<(Img, bool), Fail> {
        let im = qpfimg::decode(raw).map_err(Fail::Unsupported)?;
        if !self.legend_done
            && let Some(lg) = im.legend()
        {
            self.legend_done = true;
            cx.st.put_setting("qpf_legend", &lg.to_val())?;
        }
        // PIL 은 빈 그림을 PNG 로 쓰지 못한다 — 훑기에서도 저장(save)까지 하므로 같은 오류로 끝난다
        let cut = im
            .crop()
            .ok_or_else(|| Fail::Py("cannot write empty image".into()))?;
        let notyet = cut.not_yet();
        Ok((cut, notyet))
    }
}

async fn one(cx: &Ctx<'_>, tmfc: &str, ef: i64, size: String) -> Result<Vec<u8>, KmaError> {
    let p = [
        ("eva", "1".to_string()),
        ("tm", tmfc.to_string()),
        ("qpf", "B".into()),
        ("ef", ef.to_string()),
        ("map", "HR".into()),
        ("grid", "2".into()),
        ("legend", "1".into()),
        ("size", size),
        ("zoom_level", "0".into()),
        ("zoom_x", "0000000".into()),
        ("zoom_y", "0000000".into()),
        ("stn", "108".into()),
        ("x1", "470".into()),
        ("y1", "575".into()),
    ];
    Ok(cx.kma.fetch(cx.st, PATH, &p).await?.body)
}

/// qpf._download — (저장, 아직 안 올라옴, 실패)
async fn download(
    cx: &Ctx<'_>,
    cr: &mut Cropper,
    tmfc: &str,
    efs: &[i64],
    c: &Val,
    at: &str,
) -> Result<(usize, usize, Vec<String>), Fail> {
    let outdir = cx.st.cache.join("qpf").join(tmfc);
    std::fs::create_dir_all(&outdir).map_err(|e| Fail::Io(e.to_string()))?;
    let have: HashSet<i64> = {
        let mut stmt = cx.st.con.prepare("SELECT ef FROM qpf_frame WHERE tmfc=?")?;
        let rows = stmt.query_map([tmfc], |r| r.get::<_, Value>(0))?;
        let mut set = HashSet::new();
        for v in rows {
            match v? {
                Value::Integer(n) => {
                    set.insert(n);
                }
                // 파이썬 `10.0 in {10}` 은 참 — 정수 값인 실수만 같은 것으로 친다
                Value::Real(f) if f.fract() == 0.0 && f.abs() < 9e15 => {
                    set.insert(f as i64);
                }
                _ => {}
            }
        }
        set
    };

    let (mut saved, mut blanks, mut failed) = (0, 0, Vec::new());
    for &ef in efs {
        if have.contains(&ef) {
            continue;
        }
        for attempt in 0..2 {
            match one(cx, tmfc, ef, size_text(c)?).await {
                Ok(raw) => {
                    let (cut, notyet) = cr.crop(cx, &raw)?;
                    if notyet {
                        blanks += 1;
                        break; // 아직 안 올라왔다. 다음 주기에 다시 받는다
                    }
                    let png = cut.encode().map_err(|e| Fail::Io(e.to_string()))?;
                    let name = format!("{ef:03}.png");
                    std::fs::write(outdir.join(&name), &png)
                        .map_err(|e| Fail::Io(e.to_string()))?;
                    cx.st.con.execute(
                        "INSERT OR REPLACE INTO qpf_frame(tmfc, ef, path, bytes, fetched_at) VALUES(?,?,?,?,?)",
                        params![tmfc, ef, format!("qpf/{tmfc}/{name}"), png.len() as i64, at],
                    )?;
                    saved += 1;
                    break;
                }
                Err(e) => {
                    // 한꺼번에 던지면 중간이 통째로 실패한다 — 한 번 더
                    if attempt > 0 {
                        failed.push(format!("ef={ef}: {e}"));
                    } else {
                        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                    }
                }
            }
        }
    }
    Ok((saved, blanks, failed))
}

/// 폴더 이름으로 써도 파이썬 판과 같은 곳을 가리키는가
fn plain_name(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\0'])
}

/// qpf._prune — 오래된 발표분 정리(`[keep:]`, 파이썬 자르기 규칙). 밤 정리(maint.rs)도 부른다.
pub(crate) fn prune(st: &Store, keep: i64) -> Result<(), Fail> {
    let tx = st.con.unchecked_transaction()?;
    let all: Vec<Value> = {
        let mut stmt = tx.prepare("SELECT DISTINCT tmfc FROM qpf_frame ORDER BY tmfc DESC")?;
        stmt.query_map([], |r| r.get::<_, Value>(0))?
            .collect::<Result<_, _>>()?
    };
    let n = all.len() as i64;
    let from = if keep >= 0 {
        keep.min(n)
    } else {
        (n + keep).max(0)
    };
    let olds = &all[from as usize..];
    // 파이썬 판이 도중에 멈출 꼴(글이 아닌 tmfc · 폴더 속 폴더)은 아무것도 지우기 전에 멈춘다
    let mut names = Vec::new();
    for old in olds {
        let Value::Text(s) = old else {
            return Err(Fail::Unsupported("qpf_frame.tmfc 가 글이 아니다"));
        };
        if !plain_name(s) {
            return Err(Fail::Unsupported(
                "qpf_frame.tmfc 가 폴더 이름으로 이상하다",
            ));
        }
        let d = st.cache.join("qpf").join(s);
        if d.exists() {
            let rd = std::fs::read_dir(&d)
                .map_err(|_| Fail::Unsupported("qpf 캐시 자리에 폴더가 아닌 것이 있다"))?;
            for e in rd {
                let e = e.map_err(|e| Fail::Io(e.to_string()))?;
                if e.path().is_dir() {
                    return Err(Fail::Unsupported("qpf 캐시 폴더 안에 폴더가 있다"));
                }
            }
        }
        names.push(s.clone());
    }
    for s in names {
        tx.execute("DELETE FROM qpf_frame WHERE tmfc=?", [&s])?;
        let d = st.cache.join("qpf").join(&s);
        if d.exists() {
            for e in std::fs::read_dir(&d).map_err(|e| Fail::Io(e.to_string()))? {
                let e = e.map_err(|e| Fail::Io(e.to_string()))?;
                std::fs::remove_file(e.path()).map_err(|e| Fail::Io(e.to_string()))?;
            }
            std::fs::remove_dir(&d).map_err(|e| Fail::Io(e.to_string()))?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// 파이썬 `round(x, 1)` — 정확한 10진 값에서 짝수 쪽으로 반올림(Rust 의 `{:.1}` 도 같다)
fn round1(x: f64) -> f64 {
    format!("{x:.1}").parse().expect("수")
}

/// qpf.collect
pub async fn collect(cx: &Ctx<'_>) -> Result<(), Fail> {
    let at = cx.at();
    let c = cfg(cx)?;
    let efs = frame_efs(&c)?;
    let cur = slot(cx.now);

    let last = last_have(cx)?;
    let floor = cur - Duration::minutes(10 * SCAN_BACK);
    let start = match &last {
        Some((_, t)) => *t + Duration::minutes(10),
        None => floor,
    };
    // 가진 것이 낡았다고 그 자리에서부터 걷지 않는다 — 건너뛴 구간은 쓸 데가 없다
    let start = start.max(floor);

    let mut cr = Cropper { legend_done: false };
    let (mut newest, mut probes) = (None::<String>, 0u32);
    let mut t = start;
    while t <= cur {
        let tmfc = stamp(t);
        probes += 1;
        let ef0 = *efs
            .first()
            .ok_or_else(|| Fail::Py("list index out of range".into()))?;
        match one(cx, &tmfc, ef0, size_text(&c)?).await {
            Err(e) => {
                cx.st
                    .log_collect("qpf", false, &at, &format!("확인 실패: {e}"))?;
                return Ok(());
            }
            Ok(raw) => {
                if cr.crop(cx, &raw)?.1 {
                    break;
                }
            }
        }
        newest = Some(tmfc);
        t += Duration::minutes(10);
    }

    let newest = match (newest, &last) {
        (Some(n), _) => n,
        (None, Some((l, _))) => {
            let have: i64 =
                cx.st
                    .con
                    .query_row("SELECT COUNT(*) n FROM qpf_frame WHERE tmfc=?", [l], |r| {
                        r.get(0)
                    })?;
            if have >= efs.len() as i64 {
                println!("qpf 새 발표 없음(확인 {probes}회)");
                return Ok(());
            }
            l.clone() // 받다 만 것이 있으면 마저 받는다
        }
        (None, None) => {
            cx.st
                .log_collect("qpf", false, &at, "받을 수 있는 발표분이 없다")?;
            return Ok(());
        }
    };

    let micros = (cx.now - parse_stamp(&newest)?)
        .num_microseconds()
        .ok_or(Fail::Unsupported("지연이 너무 크다"))?;
    let lag = micros as f64 / 1e6 / 60.0;
    let (saved, _blanks, failed) = download(cx, &mut cr, &newest, &efs, &c, &at).await?;
    let keep = py_int(c.get("keep").unwrap_or(&pyjson::int(KEEP_DEFAULT)))?;
    prune(cx.st, keep)?;

    if saved > 0 {
        cx.st.con.execute(
            "INSERT OR IGNORE INTO qpf_publish(tmfc, detected_at, delay_min) VALUES(?,?,?)",
            params![newest, at, round1(lag)],
        )?;
    }
    let mut detail = format!(
        "발표 {} · {saved}/{}장 · 지금-{lag:.0}분",
        &newest[8..12],
        efs.len()
    );
    if !failed.is_empty() {
        detail.push_str(&format!(" · 실패 {}", failed.len()));
    }
    cx.st
        .log_collect("qpf", saved > 0 || last.is_some(), &at, &detail)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn efs_like_python() {
        let c = |step: i64, ahead: i64| {
            Val::Obj(vec![
                ("step".into(), pyjson::int(step)),
                ("ahead".into(), pyjson::int(ahead)),
            ])
        };
        assert_eq!(frame_efs(&c(10, 360)).expect("efs").len(), 36);
        assert_eq!(frame_efs(&c(25, 60)).expect("efs"), vec![20, 40, 60]);
        assert_eq!(frame_efs(&c(-15, 30)).expect("efs"), vec![10, 20, 30]);
        assert!(frame_efs(&c(10, 5)).expect("efs").is_empty());
        assert!(
            matches!(item(&Val::Null, "step"), Err(Fail::Py(m)) if m == "'NoneType' object is not subscriptable")
        );
    }

    #[test]
    fn rounding_like_python() {
        // 파이썬 round(x, 1) · f"{x:.0f}" 로 잰 값
        assert_eq!(round1(0.25), 0.2);
        assert_eq!(round1(0.35), 0.3);
        assert_eq!(round1(2.675), 2.7);
        assert_eq!(round1(23.0), 23.0);
        assert_eq!(format!("{:.0}", 2.5), "2");
        assert_eq!(format!("{:.0}", 3.5), "4");
        assert_eq!(format!("{:.0}", 0.5), "0");
    }

    #[test]
    fn slot_floors_to_ten() {
        let t = NaiveDateTime::parse_from_str("202612031437", "%Y%m%d%H%M").expect("시각");
        assert_eq!(stamp(slot(t)), "202612031430");
    }
}
