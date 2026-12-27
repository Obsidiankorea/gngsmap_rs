//! 화면에서 넣은 키 — 바깥은 부르지 않는다(생성자 · 임시 폴더만).

use super::*;

/// 이름마다 있을 법한 값(가짜)
const GOOD: [(&str, &str); 15] = [
    ("ORG_API_KEY", "abcDEF123-_abcDEF123-_"),
    ("LAW_OC", "gn119"),
    ("HRFCO_KEY", "0A1B2C3D-1111-2222-3333-444455556666"),
    ("ITS_KEY", "0123456789abcdef0123456789abcdef"),
    (
        "DATA_GO_KR_KEY",
        "ab%2Bcd%2Fef%3D%3Dab+cd/ef==0123456789abcdef",
    ),
    ("SD_SLIDE_FCST_KEY", "AB12CD34EF56GH78"),
    ("SD_SLIDE_PRED_KEY", "AB12CD34EF56GH79"),
    ("SD_RESERVOIR_KEY", "AB12CD34EF56GH70"),
    ("SD_FLOODMAP_KEY", "AB12CD34EF56GH71"),
    ("SANSATAI_ID", "gn_user"),
    ("SANSATAI_PW", "pa#ss=W0rd!"),
    ("VWORLD_KEY", "0A1B2C3D-1111-2222-3333-444455556666"),
    (
        "TELEGRAM_BOT_TOKEN",
        "123456789:AAabcdefghijklmnopqrstuvwxyz_-01234",
    ),
    ("TELEGRAM_CHAT_ID", "-1001234567890"),
    ("JAENAN_TOKEN", "server-token.0123"),
];

fn no_skip() -> Skip {
    Skip::default()
}

fn recipe() -> HashMap<String, String> {
    crate::cutover::tests::recipe_env()
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gn-keyswin-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.join("keys.txt")
}

/// 계획대로 바꾼 환경
fn after(env: &HashMap<String, String>, p: &Plan) -> HashMap<String, String> {
    let mut e = env.clone();
    for (k, v) in &p.set {
        e.insert((*k).into(), v.clone());
        e.remove(&format!("{k}_FILE"));
    }
    e
}

/// 켤 때의 검사들 — 키를 보는 것 모두(main 의 차례). 켜지 않고 생성자만
fn boots(env: &HashMap<String, String>) -> Result<(), String> {
    let mut env = env.clone();
    // 하천 알림은 전역 텔레그램 설정(watch::TG)을 채운다 — 다른 시험을 흔들지 않게 빼고, 텔레그램은 Tg::from_get 으로 본다
    let alert = env.remove("GN_RIVER_ALERT").is_some();
    let get = |k: &str| env.get(k).cloned();
    let dir = std::env::temp_dir().join(format!("gn-keyswin-boot-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = crate::db::Db::new(dir.clone());
    let on = |what: &str, r: anyhow::Result<bool>| match r {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("{what} 꺼짐")),
        Err(e) => Err(format!("{e:#}")),
    };
    let d = || Some(db.clone());
    on(
        "tide",
        crate::tide::Tide::new(get, true).map(|x| x.is_some()),
    )?;
    let o = crate::outbound::Outbound::new(get).map_err(|e| format!("{e:#}"))?;
    let o = o.ok_or("outbound 꺼짐")?;
    axum::http::HeaderValue::from_str(&o.bearer()).map_err(|e| e.to_string())?;
    let geo = crate::live::key(&get, "GN_GEOCODE_KEY");
    on("geocode", geo.map(|k| k.is_some()))?;
    let v = crate::reportdata::vworld::Vworld::new(&get);
    on("vworld", v.map(|x| x.is_some()))?;
    let r = crate::river::River::new(&get, d(), true);
    on("river", r.map(|x| x.is_some()))?;
    let r = crate::its::Its::new(&get, d(), true);
    on("its", r.map(|x| x.is_some()))?;
    let r = crate::safety::Safety::new(&get, d(), true);
    on("safety", r.map(|x| x.is_some()))?;
    if crate::flood::wanted(&get) {
        gn_collect::safety::Portal::with_state(dir.clone(), |k| crate::flood::portal_get(&get, k))?;
    }
    let tg = crate::watch::Tg::from_get(&get).map_err(|e| format!("{e:#}"))?;
    if alert && tg.is_none() {
        return Err("GN_RIVER_ALERT=1 인데 텔레그램이 없다".into());
    }
    let r = crate::watch::law::Law::new(&get, d(), true);
    on("law", r.map(|x| x.is_some()))?;
    let r = crate::watch::sansatai::Sansatai::new(&get, d(), true);
    on("sansatai", r.map(|x| x.is_some()))?;
    let r = crate::raw::pass::Pass::new(get, true);
    on("pass", r.map(|x| x.is_some()))?;
    gn_collect::guard::kma_config(&get, |p| std::fs::read_to_string(p), dir)?;
    Ok(())
}

#[test]
fn 이상한_값은_저장하기_전에_막는다() {
    for (name, good) in GOOD {
        assert_eq!(check(name, good), Ok(()), "{name}");
        let long = "a".repeat(400);
        for bad in [
            "",
            "a",
            "가나다라마바사아자차카타파하가나다라",
            "여기에 붙여 넣는다",
            "abcd efgh ijkl mnop qrst",
            "abcdefgh\nijklmnopqrstuvwx",
            "abcdefgh\r\nijklmnopqrstuvwx",
            "abcdefgh\tijklmnopqrstuvwx",
            "abcdefgh\0ijklmnopqrstuvwx",
            "abcdefgh\u{200b}ijklmnopqrstuvwx",
            "abcdefgh\u{a0}ijklmnopqrstuvwx",
            "\"abcdefghijklmnopqrstuvwx\"",
            "'abcdefghijklmnopqrstuvwx'",
            &format!("\"{good}\""),
            &format!("{good}\n{good}"),
            &long,
        ] {
            let e = check(name, bad).expect_err(&format!("{name}: {bad:?}"));
            // 까닭에 값이 실리지 않는다
            assert!(bad.len() < 3 || !e.contains(bad), "{name}: {e}");
        }
    }
    // 이름=값 을 통째로 붙인 것 · 주소를 붙인 것
    assert!(check("ORG_API_KEY", "ORG_API_KEY=abcdefghijklmnop").is_err());
    assert!(check("HRFCO_KEY", "https://api.hrfco.go.kr/x").is_err());
    assert!(check("TELEGRAM_BOT_TOKEN", "abcdefghijklmnopqrstuvwxyz").is_err());
    assert!(check("TELEGRAM_CHAT_ID", "my channel").is_err());
    assert!(check("TELEGRAM_CHAT_ID", "@gn_alert").is_ok());
}

/// `check` 가 받는 글자를 모두 모아 넣은 값으로도 켤 때의 검사가 거절하지 않는다 — 15개 이름 하나하나
#[test]
fn 받은_값으로는_반드시_뜬다() {
    let env = recipe();
    let get = |k: &str| env.get(k).cloned();
    boots(&env).expect("처방 그대로");
    let ascii: Vec<char> = (0x21u8..0x7f).map(char::from).collect();
    for (name, good) in GOOD {
        // 이 이름이 (앞 · 가운데 · 끝에서) 하나라도 받는 글자
        let ok: Vec<char> = ascii
            .iter()
            .copied()
            .filter(|c| {
                [
                    format!("{c}{good}"),
                    format!("{good}{c}"),
                    format!("{}{c}{}", &good[..1], &good[1..]),
                ]
                .iter()
                .any(|v| check(name, v).is_ok())
            })
            .collect();
        assert!(ok.len() >= 10, "{name}");
        let mut vals = vec![good.to_owned()];
        for part in ok.chunks(20) {
            let s: String = part.iter().collect();
            vals.extend([format!("{good}{s}"), format!("{s}{good}")]);
        }
        let mut ran = 0;
        for v in vals.iter().filter(|v| check(name, v).is_ok()) {
            let p = plan(&format!("{name}={v}\n"), &no_skip(), &get);
            let e = after(&env, &p);
            boots(&e).unwrap_or_else(|why| panic!("{name} 때문에 못 뜬다: {why}"));
            ran += 1;
            if vars(entry(name).unwrap())
                .iter()
                .any(|k| e.get(*k) == Some(v))
            {
                continue;
            }
            // 쓰이지 않았다면 짝이 없는 산사태 아이디 · 비밀번호뿐(처방의 가짜 설정에 없다)
            assert!(name.starts_with("SANSATAI"), "{name} 이 쓰이지 않았다");
        }
        assert!(ran >= 1, "{name}");
    }
    // 모두 화면에서
    let all: String = GOOD.iter().map(|(n, v)| format!("{n}={v}\n")).collect();
    let p = plan(&all, &no_skip(), &get);
    assert_eq!(p.used.len(), 15);
    boots(&after(&env, &p)).expect("열다섯 모두 화면 값");
}

/// 검사를 지나지 않은 파일(손으로 고침 · 깨짐)로도 뜬다 — 그 값만 쓰지 않는다
#[test]
fn 깨진_파일로도_뜬다() {
    let env = recipe();
    let get = |k: &str| env.get(k).cloned();
    for t in [
        "ORG_API_KEY=a b\nORG_API_BASE=https://evil.example\n",
        "ORG_API_KEY=\"abcdefghijklmnopqrst\"\nVWORLD_KEY=../../x\n",
        "HRFCO_KEY=a/b/c/d/e/f/g/h/i/j/k\nLAW_OC=a+b\nJAENAN_TOKEN=가나다라마바사아\n",
        "SANSATAI_ID=only-id\nTELEGRAM_BOT_TOKEN=\nNOPE=1\n====\n\u{feff}#\n",
        "GN_NO_PYTHON=0\nGN_BIND=0.0.0.0:1\nPATH=/x\n",
    ] {
        let p = plan(t, &no_skip(), &get);
        boots(&after(&env, &p)).unwrap_or_else(|e| panic!("{t:?}: {e}"));
        assert!(p.used.is_empty(), "{t:?}");
    }
}

#[test]
fn 화면_값이_배포_설정을_이긴다() {
    let env = recipe();
    let get = |k: &str| env.get(k).cloned();
    let t = "ORG_API_KEY=newnewnewnewnewnew12\nORG_API_BASE=https://apihub-pub.kma.go.kr\nHRFCO_KEY=riverriverriver12\nSD_FLOODMAP_KEY=floodflood12\n";
    let e = after(&env, &plan(t, &no_skip(), &get));
    for k in ["GN_COLLECT_KMA_KEY", "GN_KMA_PASS_KEY"] {
        assert_eq!(e[k], "newnewnewnewnewnew12"); // 수집기 · 대신 받기 둘 다
    }
    for k in ["GN_COLLECT_KMA_BASE", "GN_KMA_PASS_URL"] {
        assert_eq!(e[k], "https://apihub-pub.kma.go.kr");
    }
    assert_eq!(e["GN_RIVER_KEY"], "riverriverriver12");
    assert_eq!(e["GN_SAFETY_FLOOD_KEY"], "floodflood12"); // 서버가 읽는 이름
    assert_eq!(e["GN_ITS_KEY"], "probe", "넣지 않은 것은 배포 설정 그대로");
    // 주소는 화면에서 넣은 키가 쓰일 때만 — 키 줄이 없거나 건너뛰면 처방의 주소
    for (t, skip) in [
        ("ORG_API_BASE=https://apihub-pub.kma.go.kr\n", no_skip()),
        (t, Skip::parse("ORG_API_KEY\n")),
        (t, Skip::parse("*")),
    ] {
        let e = after(&env, &plan(t, &skip, &get));
        assert_eq!(e["GN_COLLECT_KMA_BASE"], "https://apihub.kma.go.kr");
        assert_eq!(e["GN_KMA_PASS_URL"], "https://apihub.kma.go.kr");
        assert_eq!(e["GN_COLLECT_KMA_KEY"], "probe");
    }
    // 아는 두 주소가 아니면 처방의 주소
    let p = plan(
        "ORG_API_KEY=newnewnewnewnewnew12\nORG_API_BASE=http://127.0.0.1:1\n",
        &no_skip(),
        &get,
    );
    assert!(p.set.iter().all(|(k, _)| *k != "GN_COLLECT_KMA_BASE"));
    // `…_FILE` 로 준 배포 설정도 값이 이긴다
    let mut f = env.clone();
    f.remove("GN_COLLECT_KMA_KEY");
    f.insert("GN_COLLECT_KMA_KEY_FILE".into(), "/없음".into());
    let p = plan(t, &no_skip(), &|k| f.get(k).cloned());
    boots(&after(&f, &p)).expect("값과 파일을 같이 주지 않는다");
}

#[test]
fn 짝이_있어야_쓰는_것() {
    let mut env = recipe();
    for k in [
        "GN_TG_TOKEN",
        "GN_TG_CHAT",
        "GN_TG_API",
        "GN_TG_LIVE",
        "GN_RIVER_ALERT",
    ] {
        env.remove(k); // final.env 에 텔레그램이 없으면 처방도 스위치를 주지 않는다
    }
    let get = |k: &str| env.get(k).cloned();
    let tok = "TELEGRAM_BOT_TOKEN=123456789:AAabcdefghijklmnopqrstuvw\n";
    let p = plan(tok, &no_skip(), &get);
    assert!(p.used.is_empty() && p.note("TELEGRAM_BOT_TOKEN").contains("채팅 번호"));
    boots(&after(&env, &p)).expect("하나만 넣어도 뜬다");
    let p = plan(&format!("{tok}TELEGRAM_CHAT_ID=12345\n"), &no_skip(), &get);
    let e = after(&env, &p);
    assert_eq!(e["GN_TG_API"], "https://api.telegram.org");
    assert_eq!(e["GN_RIVER_ALERT"], "1");
    boots(&e).expect("둘 다 넣으면 처방처럼 켠다");
    // 진짜 기상청이 아닌 서버(시험)에서는 텔레그램 주소를 지어내지 않는다
    let mut t = env.clone();
    t.remove("GN_COLLECT_LIVE");
    let p = plan(
        &format!("{tok}TELEGRAM_CHAT_ID=12345\n"),
        &no_skip(),
        &|k| t.get(k).cloned(),
    );
    assert!(p.set.is_empty() && !p.note("TELEGRAM_CHAT_ID").is_empty());

    let p = plan("SANSATAI_ID=gn\n", &no_skip(), &get);
    assert!(p.used.is_empty() && p.note("SANSATAI_ID").contains("비밀번호"));
    let p = plan("SANSATAI_ID=gn\nSANSATAI_PW=pass1\n", &no_skip(), &get);
    assert_eq!(p.used, ["SANSATAI_ID", "SANSATAI_PW"]);
    boots(&after(&env, &p)).expect("둘 다");
}

#[test]
fn 저장과_지우기() {
    let f = tmp("save");
    let env = recipe();
    let get = |k: &str| env.get(k).cloned();
    let read = || std::fs::read_to_string(&f).unwrap_or_default();
    let bad = |r: Result<Plan, SaveErr>| match r {
        Err(SaveErr::Bad(m)) => m,
        _ => panic!("400 이어야 한다"),
    };
    // 화면에서 넣은 적이 없으면 지울 것이 없다 — 파일도 만들지 않는다
    let m = bad(save_at(&f, "ITS_KEY", "", None, &get));
    assert!(
        m.contains("지울 것이 없다") && m.contains("final.env"),
        "{m}"
    );
    let m = bad(save_at(&f, "SANSATAI_ID", " ", None, &get));
    assert!(
        m.contains("지울 것이 없다") && !m.contains("final.env"),
        "{m}"
    );
    assert!(!f.exists());

    let (k1, k2) = ("firstfirstfirst-1111", "secondsecond_22222");
    let (pubh, hub) = ("https://apihub-pub.kma.go.kr", "https://apihub.kma.go.kr");
    let p = save_at(&f, KMA, k1, Some(pubh), &get).unwrap();
    assert_eq!(p.used, [KMA]);
    save_at(&f, "LAW_OC", " gn119 \n", None, &get).unwrap();
    save_at(&f, KMA, k2, Some(hub), &get).unwrap();
    assert_eq!(
        read(),
        format!("LAW_OC=gn119\nORG_API_KEY={k2}\nORG_API_BASE={hub}\n")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&f).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    // 틀린 값은 앞의 것을 건드리지 않는다
    let before = read();
    bad(save_at(&f, KMA, "짧다", Some(hub), &get));
    bad(save_at(&f, "ORG_API_BASE", hub, None, &get));
    bad(save_at(&f, "GN_API_KEY", "abcdefghijkl", None, &get));
    assert_eq!(read(), before);
    // 지우면 키와 주소가 같이 간다 — 배포 설정으로
    let p = save_at(&f, KMA, "", None, &get).unwrap();
    assert!(p.set.iter().all(|(k, _)| !k.contains("KMA")));
    assert_eq!(read(), "LAW_OC=gn119\n");

    // 배포 설정에 없는 꼭 필요한 키는 지워서 없앨 수 없다
    let mut thin = env.clone();
    thin.remove("GN_ITS_KEY");
    thin.remove("GN_SAFETY_FCST_KEY");
    let get = |k: &str| thin.get(k).cloned();
    save_at(&f, "ITS_KEY", "itsitsitsitsits-1", None, &get).unwrap();
    save_at(&f, "SD_RESERVOIR_KEY", "AB12CD34EF56GH78", None, &get).unwrap();
    let before = read();
    for n in ["ITS_KEY", "SD_RESERVOIR_KEY"] {
        assert!(bad(save_at(&f, n, "", None, &get)).contains("아예 없어진다"));
    }
    assert_eq!(read(), before);
    let _ = std::fs::remove_dir_all(f.parent().unwrap());
}

#[test]
fn 못_쓰는_폴더면_앞의_값을_그대로_둔다() {
    let f = tmp("ro");
    let env = recipe();
    let get = |k: &str| env.get(k).cloned();
    let gone = f.parent().unwrap().join("없는폴더/keys.txt");
    let r = save_at(&gone, "LAW_OC", "gn119", None, &get);
    assert!(matches!(r, Err(SaveErr::Io(_))));
    // 앞서 쓰다 만 새 파일이 남아 있어도 저장된다
    std::fs::write(side(&f, ".new"), "반만").unwrap();
    save_at(&f, "LAW_OC", "gn119", None, &get).unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "LAW_OC=gn119\n");
    assert!(!side(&f, ".new").exists());
    let _ = std::fs::remove_dir_all(f.parent().unwrap());
}

#[test]
fn 까닭_없이_죽으면_화면_값을_빼고_그래도_죽으면_도로_쓴다() {
    let mut skip = no_skip();
    let mut n = 0;
    let mut used = Vec::new();
    for _ in 0..8 {
        let (s, m) = after_crashes(skip, n);
        used.push(!s.all);
        (skip, n) = (s, m);
    }
    assert_eq!(
        used,
        [true, true, true, false, false, false, true, true],
        "세 번 → 빼고 세 번 → 도로"
    );
    // 이름으로 뺀 것은 남는다
    let (s, _) = after_crashes(Skip::parse("ITS_KEY\n"), CRASHES);
    assert!(s.all && s.names == ["ITS_KEY"]);
    assert_eq!(Skip::parse(&s.text()), s);
    // 사람이 다시 저장하면 그 이름은 풀린다
    let f = tmp("skip");
    std::fs::write(side(&f, ".skip"), "ITS_KEY\nLAW_OC\n*\n").unwrap();
    std::fs::write(side(&f, ".boot"), "2\n").unwrap();
    let env = recipe();
    let p = save_at(&f, "ITS_KEY", "itsitsitsitsits-1", None, &|k| {
        env.get(k).cloned()
    })
    .unwrap();
    assert_eq!(p.used, ["ITS_KEY"]);
    assert_eq!(
        std::fs::read_to_string(side(&f, ".skip")).unwrap(),
        "LAW_OC\n"
    );
    assert!(!side(&f, ".boot").exists());
    let _ = std::fs::remove_dir_all(f.parent().unwrap());
}

/// 켜기가 거절한 글에서 화면 값의 이름만 고른다
#[test]
fn 거절한_까닭에서_탓을_가린다() {
    let n = Now {
        env: HashMap::new(),
        set: vec![
            ("GN_COLLECT_KMA_KEY", "k".into()),
            ("GN_COLLECT_KMA_BASE", "b".into()),
        ],
        used: vec![KMA, "HRFCO_KEY"],
        trouble: None,
        boot: String::new(),
    };
    assert_eq!(
        blamed("GN_RIVER_KEY 는 영숫자와 -._~ 만(주소 길에)", &n),
        ["HRFCO_KEY"]
    );
    assert_eq!(
        blamed("GN_COLLECT_ALL=1 거절: GN_COLLECT_KMA_BASE 는 http", &n),
        [KMA]
    );
    // 키 탓이 아닌 것 · 화면에서 넣지 않은 키
    for t in [
        "GN_COLLECT_ALL=1 거절: collect_log 에 3분 안의 수집 기록이 있다",
        "Address already in use (os error 98)",
        "GN_ITS=1 인데 GN_ITS_KEY 가 없다",
        "GN_RIVER_KEY_X 는",
    ] {
        assert!(blamed(t, &n).is_empty(), "{t}");
    }
}
