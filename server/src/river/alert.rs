//! 하천 텔레그램 알림 — 파이썬 판 river._notify · _diff_alerts 그대로.
//!
//! `GN_RIVER_ALERT=1` 일 때만(+ `GN_RIVER_CUTOVER=1` — DB `river_alert` 를 쓴다, + 텔레그램 설정). 수집이 성공한 뒤 부른다:
//! 텔레그램이 있고 DB 설정 `ai_alert.on` 이 참이면 새로 알릴 것을 보내고, **보낸 뒤에** `river_alert` 를 쓴다(보내다 실패하면 다음에 다시).

use crate::{
    cpyjson::{self, Val},
    db::Db,
    live,
    meeting::fmt_g,
    watch::{Tg, set_key},
};

/// (새로 알릴 줄, 새 기억)
type Diff = (Vec<String>, Vec<(String, Val)>);

const STAGES: [&str; 5] = ["정상", "관심", "주의보", "경보", "심각"];

/// 숫자 값(파이썬 판이 크기를 견줄 수 있는 것)
fn num(v: &Val) -> Option<f64> {
    match v {
        Val::Bool(b) => Some(f64::from(u8::from(*b))),
        Val::Int(s) => s.parse().ok(),
        Val::Float(f) => Some(*f),
        _ => None,
    }
}

/// `f"{x:+g}"`
fn plus_g(x: f64) -> String {
    let g = fmt_g(x);
    if g.starts_with('-') {
        g
    } else {
        format!("+{g}")
    }
}

/// 파이썬 판 _diff_alerts — (새로 알릴 줄, 새 기억). Err 는 파이썬 판 TypeError · KeyError(알림 없이 끝, 아무것도 안 씀).
pub(crate) fn diff(rows: &[Val], state: &[(String, Val)]) -> Result<Diff, String> {
    let mut new = Vec::new();
    let mut st = state.to_vec();
    let get = |s: &Val, k: &str| s.get(k).cloned().ok_or_else(|| format!("'{k}'"));
    for s in rows {
        let k = match get(s, "id")? {
            Val::Str(k) => k,
            _ => return Err("관측소 코드가 글이 아니다".into()),
        };
        let n = get(s, "name")?;
        // 이미 묵어서 온 값 — 알리지도 기억을 지우지도 않는다(값이 돌아왔을 때 같은 알림이 한 번 더 가지 않게)
        if s.get("stale").is_some_and(Val::truthy) {
            continue;
        }
        let slot = |st: &[(String, Val)]| st.iter().find(|(x, _)| *x == k).map(|(_, v)| v.clone());
        if matches!(get(s, "kind")?, Val::Str(ref t) if t == "wl") {
            let up = get(s, "up")?.truthy();
            if up {
                continue;
            }
            let Val::Str(name) = &n else {
                return Err(format!(
                    "argument of type '{}' is not iterable",
                    n.type_name()
                ));
            };
            let stage = s
                .get("stage")
                .map_or(Some(-1.0), num)
                .ok_or("단계가 숫자가 아니다")?;
            if name.contains("저수지") || stage < 0.0 {
                continue;
            }
            let before = match slot(&st) {
                None => 0.0,
                Some(v) => num(&v).ok_or("'>' not supported")?,
            };
            if stage >= 2.0 && stage > before {
                let v = num(&get(s, "v")?).ok_or("수위가 숫자가 아니다")?;
                let d1h = match s.get("d1h") {
                    Some(d) if d.truthy() => format!("(1시간 {}m)", plus_g(num(d).ok_or("d1h")?)),
                    _ => String::new(),
                };
                new.push(format!(
                    "{name} {} 수위 도달 — {v:.2}m{d1h}",
                    STAGES[stage as usize]
                ));
                set_key(&mut st, &k, get(s, "stage")?);
            } else if stage < 1.0 {
                st.retain(|(x, _)| *x != k);
            }
        } else if s.get("rise").is_some_and(Val::truthy) {
            if !slot(&st).is_some_and(|v| v.truthy()) {
                let out = num(&get(s, "out")?).ok_or("방류가 숫자가 아니다")?;
                let d1h = num(&get(s, "d1h")?).ok_or("d1h")?;
                let up = if get(s, "up")?.truthy() {
                    " · 낙동강 위쪽"
                } else {
                    ""
                };
                new.push(format!(
                    "{} 방류 늘어남 — {}㎥/s(1시간 {}){up}",
                    n.py_str(),
                    fmt_g(out),
                    plus_g(d1h)
                ));
                set_key(&mut st, &k, cpyjson::int(1));
            }
        } else {
            st.retain(|(x, _)| *x != k);
        }
    }
    Ok((new, st))
}

/// 파이썬 판 _notify — 수집이 성공한 뒤. 실패는 로그만.
pub(crate) async fn notify(db: &Db, tg: &Tg, rows: Vec<Val>) {
    let db2 = db.clone();
    let read = tokio::task::spawn_blocking(move || -> anyhow::Result<(bool, Option<Val>)> {
        let con = db2.open()?;
        // {"on": False, **(get_setting("ai_alert", {}) or {})}["on"]
        let on = match live::setting_val(&con, "ai_alert")? {
            Some(v @ Val::Obj(_)) => v.get("on").is_some_and(Val::truthy),
            Some(v) if v.truthy() => {
                anyhow::bail!("ai_alert 가 dict 가 아니다(파이썬 판 TypeError)")
            }
            _ => false,
        };
        Ok((
            on,
            if on {
                live::setting_val(&con, "river_alert")?
            } else {
                None
            },
        ))
    })
    .await;
    let (on, state) = match read {
        Ok(Ok(x)) => x,
        Ok(Err(e)) => {
            tracing::warn!(err = %e, "하천 알림 실패");
            return;
        }
        Err(_) => return,
    };
    if !on {
        return;
    }
    let state = match state {
        Some(Val::Obj(o)) => o,
        Some(v) if v.truthy() => {
            tracing::warn!("하천 알림 실패 — river_alert 가 dict 가 아니다");
            return;
        }
        _ => Vec::new(),
    };
    let (new, st) = match diff(&rows, &state) {
        Ok(x) => x,
        Err(e) => {
            tracing::warn!(err = %e, "하천 알림 실패");
            return;
        }
    };
    if !new.is_empty() {
        let text = format!(
            "🌊 하천 · 댐 (홍수통제소 원시값)\n{}\n공식 판단은 홍수통제소 발표로.",
            new.iter()
                .map(|x| format!("· {x}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        if let Err(e) = tg.send(&text).await {
            tracing::warn!(err = %crate::py::head(&tg.mask(&e), 100), "하천 알림 실패");
            return;
        }
    }
    let db2 = db.clone();
    let put = tokio::task::spawn_blocking(move || {
        live::put_setting(&db2.open_rw()?, "river_alert", &Val::Obj(st))
    })
    .await;
    if !matches!(put, Ok(Ok(()))) {
        tracing::warn!("하천 알림 — river_alert 를 쓰지 못했다");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(t: &str) -> Vec<Val> {
        match cpyjson::loads(t).unwrap() {
            Val::List(l) => l,
            _ => unreachable!(),
        }
    }

    #[test]
    fn diff_like_python() {
        // 파이썬 판 river._diff_alerts 로 잰 값
        let r = rows(
            r#"[{"id": "1", "name": "가교", "kind": "wl", "up": false, "stage": 3, "v": 4.125, "d1h": 0.5},
                {"id": "2", "name": "나교", "kind": "wl", "up": false, "stage": 2, "v": 2.0, "d1h": -0.25},
                {"id": "3", "name": "다저수지", "kind": "wl", "up": false, "stage": 4, "v": 9.0},
                {"id": "4", "name": "라교", "kind": "wl", "up": false, "stage": 0, "v": 1.0},
                {"id": "5", "name": "마댐", "kind": "dam", "up": true, "rise": true, "out": 1234.5, "d1h": 300.0},
                {"id": "6", "name": "바보", "kind": "bo", "up": false, "rise": false},
                {"id": "7", "name": "사교", "kind": "wl", "up": false, "stage": 2, "v": 3.0, "d1h": 0.0}]"#,
        );
        let st = match cpyjson::loads(r#"{"4": 2, "2": 2, "6": 1, "9": 1}"#).unwrap() {
            Val::Obj(o) => o,
            _ => unreachable!(),
        };
        let (new, st) = diff(&r, &st).unwrap();
        assert_eq!(
            new,
            vec![
                "가교 경보 수위 도달 — 4.12m(1시간 +0.5m)",
                "마댐 방류 늘어남 — 1234.5㎥/s(1시간 +300) · 낙동강 위쪽",
                "사교 주의보 수위 도달 — 3.00m",
            ]
        );
        assert_eq!(
            Val::Obj(st).dumps(),
            r#"{"2": 2, "9": 1, "1": 3, "5": 1, "7": 2}"#
        );
    }

    /// 묵어서 온 값은 새로 알리지도, 보낸 기억을 지우지도 않는다
    #[test]
    fn 묵은_값은_건너뛴다() {
        let row = |stale: bool, rise: bool| {
            rows(&format!(
                r#"[{{"id": "5", "name": "마댐", "kind": "dam", "up": false, "rise": {rise}, "stale": {stale}, "out": 1234.5, "d1h": 300.0}}]"#
            ))
        };
        let (new, sent) = diff(&row(false, true), &[]).unwrap();
        assert_eq!(new.len(), 1);
        assert!(diff(&row(true, true), &[]).unwrap().0.is_empty());
        let (new, kept) = diff(&row(true, false), &sent).unwrap();
        assert!(new.is_empty());
        assert_eq!(kept, sent, "기억 그대로");
        let (new, _) = diff(&row(false, true), &kept).unwrap();
        assert!(
            new.is_empty(),
            "값이 돌아와도 같은 알림이 한 번 더 가지 않는다"
        );
    }
}
