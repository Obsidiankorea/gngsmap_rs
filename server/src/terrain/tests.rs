use super::*;

/// 화면 폴더(server/data/static) 파일 — 이 저장소가 원본이다
fn static_file(rel: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("data/static")
            .join(rel),
    )
    .unwrap()
}

/// rivers.json.gz 는 water.json 가운데 이름 있는 하천(파이썬 판 _rivers 가 보는 것)만 — 화면 폴더의 water.json 에서 다시 뽑아 견준다
#[test]
fn rivers_are_named_river_lines_of_water_json() {
    let raw = static_file("water/water.json");
    let w = loads(std::str::from_utf8(&raw).unwrap()).unwrap();
    let want: Vec<Value> = w["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["properties"]["k"] == "river" && truthy(&f["properties"]["n"]))
        .map(|f| json!([f["properties"]["n"], f["geometry"]["coordinates"]]))
        .collect();
    let got = loads(std::str::from_utf8(&gunzip(RIVERS_GZ).unwrap()).unwrap()).unwrap();
    assert_eq!(Value::Array(want), got);
}

#[test]
fn data_loads() {
    assert_eq!(built(), json!("2026-11-13"));
    assert!(TABLE["rows"].as_object().is_some_and(|r| r.len() > 1000));
    assert!(ELEV.is_some());
    assert!(RIVERS.as_ref().is_some_and(|b| b.len() > 10_000));
    assert!(HISTORY.is_some());
}

/// f"{x:.0f}" — 파이썬처럼 같은 거리면 짝수 쪽
#[test]
fn zero_decimals_like_python() {
    for (x, want) in [
        (0.5, "0"),
        (1.5, "2"),
        (2.5, "2"),
        (-0.4, "-0"),
        (10.0, "10"),
        (4.49, "4"),
        (78.6, "79"),
    ] {
        assert_eq!(f0(x), want, "{x}");
    }
}

#[test]
fn inside_even_odd() {
    let sq = vec![vec![(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)]];
    assert!(inside(1.0, 1.0, &sq));
    assert!(!inside(3.0, 1.0, &sq));
    // 구멍 고리
    let holed = vec![
        sq[0].clone(),
        vec![(0.5, 0.5), (1.5, 0.5), (1.5, 1.5), (0.5, 1.5)],
    ];
    assert!(!inside(1.0, 1.0, &holed));
    assert!(inside(0.25, 1.0, &holed));
}

#[test]
fn floods_file_shapes() {
    let dir = std::env::temp_dir().join(format!("gn-terrain-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("safety_flood.json");
    assert!(floods(&dir).unwrap().is_empty(), "파일 없음");
    for (text, ok, n) in [
        ("{not json", true, 0),
        ("[]", true, 0),
        (r#"[{"r": [[]], "yr": 1}]"#, true, 0),
        (
            r#"[{"r": [[[1, 2], [3, 4], [5, 6]]], "yr": "2020", "nm": null}]"#,
            true,
            1,
        ),
        (r#"[{"r": [[[1, 2, 3]]]}]"#, false, 0),
        (r#"{"r": []}"#, false, 0),
        (r#"[{"yr": 1}]"#, false, 0),
    ] {
        std::fs::write(&f, text).unwrap();
        match floods(&dir) {
            Ok(v) => {
                assert!(ok, "{text}");
                assert_eq!(v.len(), n, "{text}");
            }
            Err(()) => assert!(!ok, "{text}"),
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 지형 표에 있는 지구 — 꼬리표 차례 · 글(파이썬 판 terrain.of 로 잰 값)
#[test]
fn flags_from_table_row() {
    let floods = Ok(Vec::new());
    let wl = Some(Vec::new());
    let lv = Live {
        floods: &floods,
        wl: &wl,
        res: Some(&[]),
    };
    // 48120-3.2-002 — el 245.4 · sl 32 · sv 28m · b300 4 · bo 0 · bb 1 (좌표 없음)
    let d = District {
        id: "48120-3.2-002",
        sigun: "없는시군",
        emd: "없음",
        fam: "산사태",
        pos: None,
    };
    let t = of(&d, &lv).unwrap();
    assert_eq!(
        t["flags"],
        json!([{"t": "산사태취약지역(토석류) 28m", "lv": "w"}, {"t": "경사 32° 급경사", "lv": "w"},
               {"t": "건물 4동(300m) · 지하층 1동", "lv": "i"}])
    );
    // 표에 없고 이력도 없으면 null
    let d = District {
        id: "없는지구",
        ..d
    };
    assert_eq!(of(&d, &lv), Some(Value::Null));
}
