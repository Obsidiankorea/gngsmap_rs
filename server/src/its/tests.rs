//! ITS 시험 — 정답은 파이썬 판 app/its.py 로 잰 값(`live/truth.py`).

use chrono::NaiveDateTime;

use super::{LINKS, LINKS_GZ, clean_name, link_lines, parse};
use crate::{
    cpyjson::Val,
    live::tests::{cases, s},
    py,
};

#[test]
fn links_file_loads() {
    // server/data/geo/gn_links.json.gz — 이 저장소가 원본이다
    assert!(LINKS_GZ.starts_with(&[0x1f, 0x8b]));
    assert_eq!(LINKS.len(), 155_745);
    let ids: Vec<Val> = ["1400102000", "없는 번호"]
        .iter()
        .map(|x| Val::Str((*x).into()))
        .collect();
    let Val::List(lines) = link_lines(&ids) else {
        panic!()
    };
    assert_eq!(lines.len(), 1);
}

#[test]
fn name_like_python() {
    let cs = cases("its_name");
    assert!(cs.len() >= 7);
    for (i, o) in cs {
        assert_eq!(py::strip(&clean_name(s(&i))), s(&o), "{i:?}");
    }
}

#[test]
fn parse_like_python() {
    let (i, want) = cases("its_parse").remove(0);
    let now =
        NaiveDateTime::parse_from_str(s(i.get("now").unwrap()), "%Y-%m-%dT%H:%M:%S%.f").unwrap();
    assert_eq!(Val::List(parse(i.get("j").unwrap(), now).unwrap()), want);
    // 파이썬 판이 예외를 내는 꼴 — body 가 dict 아님 · items 가 수
    for bad in [r#"{"body": [1]}"#, r#"{"body": {"items": 5}}"#, r#"[]"#] {
        assert!(
            parse(&crate::cpyjson::loads(bad).unwrap(), now).is_err(),
            "{bad}"
        );
    }
}
