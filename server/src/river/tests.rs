//! 하천 시험 — 정답은 파이썬 판 app/river.py 함수로 잰 값(`live/truth.py`).

use std::collections::{HashMap, HashSet};

use chrono::NaiveDateTime;

use super::{Station, aged, dms, fld_state, near, pick, row, sigun, stage};
use crate::{
    cpyjson::Val,
    gridnum::hr_xy,
    live::tests::{cases, raised, s},
};

#[test]
fn projection_like_python() {
    // 파이썬 gridproj.hr_xy 로 잰 값(조위 지점 — tide.rs 에 박힌 칸 좌표)
    for (lon, lat, x, y) in [
        (128.57638, 35.1975, 1340.364457783085, 939.4093567273896),
        (128.69916, 34.80138, 1365.204254709116, 853.8884300455209),
        (127.76555, 34.74722, 1197.672141352989, 837.4052523295712),
        (128.06972, 34.92416, 1251.3927352733037, 877.266839061331),
    ] {
        assert_eq!(hr_xy(lon, lat), (x, y), "{lon} {lat}");
    }
}

fn num(v: &Val) -> Option<f64> {
    match v {
        Val::Null => None,
        Val::Float(f) => Some(*f),
        Val::Int(i) => Some(i.parse().unwrap()),
        _ => panic!("{v:?}"),
    }
}

#[test]
fn small_pieces_like_python() {
    let cs = cases("dms");
    assert!(cs.len() >= 10);
    for (i, o) in cs {
        let v = (!matches!(i, Val::Null)).then_some(&i);
        assert_eq!(dms(v), num(&o), "{i:?}");
    }
    for (i, o) in cases("sigun") {
        let Val::List(a) = &i else { panic!() };
        assert_eq!(sigun(s(&a[0]), s(&a[1])), o, "{i:?}");
    }
    for (i, o) in cases("stage") {
        let Val::List(a) = &i else { panic!() };
        let thr: Vec<Option<f64>> = match &a[1] {
            Val::List(l) => l.iter().map(num).collect(),
            _ => panic!(),
        };
        let Val::List(want) = &o else { panic!() };
        let (st, nxt) = stage(num(&a[0]), &thr);
        assert_eq!(Val::Int(st.to_string()), want[0], "{i:?}");
        assert_eq!(nxt, num(&want[1]), "{i:?}");
        assert_eq!(Val::Bool(near(&thr, num(&a[0]))), want[2], "{i:?}");
    }
}

fn rows_of(v: &Val, k: &str) -> Vec<Val> {
    match v.get(k) {
        Some(Val::List(l)) => l
            .iter()
            .filter(|x| matches!(x, Val::Obj(_)))
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

fn picked() -> (Vec<Station>, Val) {
    let (i, o) = cases("pick").remove(0);
    let sts = pick(
        &rows_of(&i, "waterlevel"),
        &rows_of(&i, "dam"),
        &rows_of(&i, "bo"),
    )
    .unwrap();
    (sts, o)
}

#[test]
fn pick_like_python() {
    let (sts, want) = picked();
    assert_eq!(Val::List(sts.iter().map(|s| s.obj.clone()).collect()), want);
    assert_eq!(sts.len(), 8);
    // 파일에서 다시 읽어도 같은 관측소
    for st in &sts {
        let back = Station::of(&crate::cpyjson::loads(&st.obj.dumps()).unwrap()).unwrap();
        assert_eq!(
            (back.id, back.wl, back.thr),
            (st.id.clone(), st.wl, st.thr.clone())
        );
    }
}

#[test]
fn rows_like_python() {
    let (sts, _) = picked();
    let (i, want) = cases("rows").remove(0);
    let mut hist: HashMap<String, Vec<(String, f64)>> = HashMap::new();
    if let Some(Val::Obj(h)) = i.get("hist") {
        for (k, v) in h {
            let Val::List(l) = v else { panic!() };
            hist.insert(
                k.clone(),
                l.iter()
                    .map(|p| match p {
                        Val::List(p) => (s(&p[0]).to_owned(), num(&p[1]).unwrap()),
                        _ => panic!(),
                    })
                    .collect(),
            );
        }
    }
    let live = i.get("live").unwrap();
    let clock = NaiveDateTime::parse_from_str("202612061000", "%Y%m%d%H%M").unwrap();
    let got: Vec<Val> = sts
        .iter()
        .map(|st| row(st, live.get(&st.id), &hist, clock).unwrap())
        .collect();
    assert_eq!(Val::List(got), want);
}

/// 받을 때 새것이던 값도 90분이 지나면 '오래된 값' — 받기가 멈춰도 붙는다
#[test]
fn 내줄_때_다시_오래됨을_정한다() {
    let (sts, _) = picked();
    let st = sts.iter().find(|s| s.wl).unwrap();
    let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M").unwrap();
    let raw =
        crate::cpyjson::loads(r#"{"ymdhm": "202612061000", "wl": "1.5", "fw": "3"}"#).unwrap();
    let r = row(st, Some(&raw), &HashMap::new(), t("202612061005")).unwrap();
    assert_eq!(r.get("stale"), Some(&Val::Bool(false)));
    assert_eq!(aged(&r, t("202612061130")), r, "90분까지는 그대로");
    let old = aged(&r, t("202612061131"));
    assert_eq!(old.get("stale"), Some(&Val::Bool(true)));
    assert_eq!(old.get("v"), r.get("v"), "값은 그대로");
    // 묵은 방류로 '늘어나는 중' 이라 하지 않는다
    let dam = crate::cpyjson::loads(
        r#"{"t": "202612061000", "out": 120.0, "rise": true, "stale": false}"#,
    )
    .unwrap();
    assert_eq!(aged(&dam, t("202612061130")), dam);
    let old = aged(&dam, t("202612061131"));
    assert_eq!(old.get("rise"), Some(&Val::Bool(false)));
    assert_eq!(old.get("out"), dam.get("out"));
    // 받은 값이 없는 곳에는 붙이지 않는다
    let none = row(st, None, &HashMap::new(), t("202612061005")).unwrap();
    assert_eq!(aged(&none, t("202612071005")), none);
}

#[test]
fn fld_state_like_python() {
    let (i, want) = cases("fld_state").remove(0);
    let ids: Vec<String> = match i.get("ids") {
        Some(Val::List(l)) => l.iter().map(|x| s(x).to_owned()).collect(),
        _ => panic!(),
    };
    let ids: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let fld = rows_of(&i, "fld");
    let got = fld_state(
        i.get("state").unwrap(),
        &fld,
        &ids,
        crate::live::tests::now(),
    )
    .unwrap();
    assert!(!raised(&want));
    assert_eq!(got, want);
    // 저장된 기억이 이상하면(파이썬 판 AttributeError · TypeError · KeyError) 그 수집은 실패
    for bad in [
        r#"{"2022680": 5}"#,
        r#"{"zz": {"lv": 1}}"#,
        r#"{"2022680": {"at": 5}}"#,
    ] {
        let st = crate::cpyjson::loads(bad).unwrap();
        assert!(
            fld_state(&st, &fld, &ids, crate::live::tests::now()).is_err(),
            "{bad}"
        );
    }
}
