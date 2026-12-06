use super::*;

#[test]
fn page_is_html() {
    // server/data/static/r.html 을 바이너리에 넣는다
    assert!(
        std::str::from_utf8(PAGE).is_ok_and(|s| s.contains("<html") || s.contains("<!doctype"))
    );
}

/// 파이썬 3.13 `reply.tags` 로 잰 값(tools 밖에서 한 번 — 아래 글 그대로)
const TAGS_PY: &str = r#"[["", []], ["주민 12명 대피 중, 3 세대 통제", ["대피", "통제", "12명", "3 세대"]], ["12\t명", ["12\t명"]], ["12　세대", ["12　세대"]], ["12\u001c가구", ["12\u001c가구"]], ["a12명b", ["12명"]], ["명12", []], ["1 2 명", ["2 명"]], ["123", []], ["구조 지원 대피대피", ["대피", "구조", "지원"]], ["12명12명12명12명", ["12명", "12명", "12명"]], ["5가구5 가구", ["5가구", "5 가구"]], ["0명", ["0명"]], ["12 \n 명", ["12 \n 명"]], ["12세 대", []], ["가구12가구", ["12가구"]], ["1 명", ["1 명"]], ["99명 실종 2명 사망", ["사망", "실종", "99명", "2명"]], ["12명", ["12명"]]]"#;

#[test]
fn tags_like_python() {
    let cases: Vec<(String, Vec<String>)> = serde_json::from_str(TAGS_PY).unwrap();
    assert!(cases.len() > 15);
    for (memo, want) in cases {
        assert_eq!(tags(&memo), Some(want), "{memo:?}");
    }
    // 유니코드 숫자는 넘긴다(파이썬 \d)
    for memo in ["١٢명", "１２명", "①명"] {
        assert_eq!(tags(memo), None, "{memo:?}");
    }
}

#[test]
fn times_like_strptime() {
    assert!(when("2026-12-04 14:37").is_some());
    for bad in [
        "2026-12-04 14:37:00",
        "2026-12-4 14:37",
        "2026-12-04T14:37",
        "2026-02-30 10:00",
        "2026-12-04 24:00",
        "0000-01-01 00:00",
        "",
    ] {
        assert!(when(bad).is_none(), "{bad}");
    }
    assert_eq!(mins("2026-12-03 23:50", "2026-12-04 00:01"), Some(11));
    assert_eq!(mins("2026-12-04 00:01", "2026-12-03 23:50"), Some(-11));
    assert_eq!(
        t_of("2026-12-04 00:01", Some("2026-12-03 23:50")),
        "12.4. 00:01"
    );
    assert_eq!(t_of("2026-12-04 00:01", Some("2026-12-04 23:50")), "00:01");
    assert_eq!(t_of("2026-01-04 00:01", None), "1.4. 00:01");
}

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("gn-reply-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn dict_csv_like_python() {
    let d = tmp("csv");
    let f = d.join("a.csv");
    assert_eq!(dict_csv(&f).unwrap().len(), 0); // 없음 → []
    std::fs::write(
        &f,
        "\u{feff}지역ID,시군,시군\r\nC-1,\"창원시, 가\",진주시\r\n\r\nC-2\nC-3,a,b,c,d\n",
    )
    .unwrap();
    let rows = dict_csv(&f).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(field(&rows[0], "시군"), Some("진주시"));
    assert_eq!(field(&rows[1], "시군"), None);
    assert_eq!(field(&rows[2], "지역ID"), Some("C-3"));
    std::fs::write(&f, [0xffu8, 0xfe]).unwrap();
    assert!(dict_csv(&f).is_none());
    std::fs::write(&f, "a\0b\n").unwrap();
    assert!(dict_csv(&f).is_none());
    std::fs::remove_file(&f).unwrap();
    std::fs::create_dir(&f).unwrap();
    assert_eq!(dict_csv(&f).unwrap().len(), 0); // 폴더 → OSError → []
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn shapes_only_when_sure() {
    use std::io::Write;
    let d = tmp("shapes");
    assert_eq!(shapes_body(&d).unwrap(), EMPTY_FC);
    std::fs::write(d.join("지구필지.geojson"), b"[1]").unwrap();
    assert_eq!(shapes_body(&d).unwrap(), b"[1]");
    let gz = |b: &[u8]| {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(b).unwrap();
        e.finish().unwrap()
    };
    let f = d.join("지구필지.geojson.gz");
    std::fs::write(&f, gz(b"[2]")).unwrap();
    assert_eq!(shapes_body(&d).unwrap(), b"[2]");
    std::fs::write(&f, [gz(b"[2]"), vec![0, 0]].concat()).unwrap();
    assert_eq!(shapes_body(&d).unwrap(), b"[2]");
    for bad in [
        [gz(b"[2]"), gz(b"[3]")].concat(),
        [gz(b"[2]"), b"x".to_vec()].concat(),
        gz(b"[2]")[..10].to_vec(),
        b"plain".to_vec(),
        Vec::new(),
    ] {
        std::fs::write(&f, &bad).unwrap();
        assert!(shapes_body(&d).is_none(), "{bad:?}");
    }
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn page_paths() {
    assert!(matches!(page_of("/r/abc"), Some(("abc", Page::Html))));
    assert!(matches!(page_of("/r/abc/data"), Some(("abc", Page::Data))));
    assert!(matches!(
        page_of("/r/abc/photo/12"),
        Some(("abc", Page::Photo(12)))
    ));
    for p in [
        "/r/",
        "/r/a%62c",
        "/r/abc/gauge",
        "/r/abc/photo/012",
        "/r/abc/photo/x",
        "/r/abc/data/",
        "/t/abc",
    ] {
        assert!(page_of(p).is_none(), "{p}");
    }
}
