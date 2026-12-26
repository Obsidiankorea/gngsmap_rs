# gn-monitor-rs — 경남 기상 대시보드(Rust)

경남 기상 대시보드(gisang.day)의 **유일한 코드**다. Rust 서버 하나(`gn-server`)가 수집 · 저장 · 표출을 다 한다.
2026-12-06 최종 갈아타기 뒤 운영은 이 판 혼자(`GN_NO_PYTHON=1`). 파이썬 판(`monitoring`)과 이관 저장소(`monitoring-rs`)는 더 고치지 않는 옛 기록이다.

- **파이썬은 없다.** 빌드 · 시험 · 배포 어디에도 파이썬을 쓰지 않는다. 파이썬 판과 견주는 비교 시험(parity · pyguard · route_inventory)은 이 저장소에 없다 —
  고치면 Rust 단위 시험으로 지킨다. 코드 주석의 '파이썬 판 X 그대로'는 동작의 출처 설명이다.
- 구조: 뿌리가 Cargo 작업공간 — `server/`(gn-server, axum) · `collect/`(gn-collect 라이브러리 = 서버 수집 고리, 바이너리 = 손으로 한 번 돌리는 CLI).
  `Dockerfile` 은 뿌리(빌드 문맥 = 저장소 뿌리). 런타임 자료는 `server/data/`(바이너리에 넣거나 이미지에 복사).
- **화면은 `server/data/static` 에서 바로 고친다** — 여기가 원본이다(사본 · sync 스크립트 없음). 이미지가 `/srv/static` 으로 복사하고,
  `r.html` · `t.html` 은 바이너리에도 들어간다(고치면 다시 빌드). JS 는 고친 뒤 `node --check` 로 문법만 본다.
- 빌드 · 시험(claude-dev 컨테이너, 사용자 dev): `docker exec claude-dev bash -lc 'cd /work/repos/gn-monitor-rs && cargo fmt --check && cargo clippy --all-targets --workspace && cargo test --workspace'`.
  커밋 전에 셋이 깨끗해야 한다(clippy 경고 0). 새 상자(crate)는 사용자에게 묻고 더한다.
- 배포: `main` 에 push 하면 언레이드 1분 갱신(`deploy/unraid/updater.sh`)이 이미지를 다시 만들어 띄운다 — 표지 `$D/final.on` 이 있으므로
  `deploy/unraid/final-cutover.sh` 의 처방(`run_final`)으로. 처방 · 되돌리기는 [docs/CUTOVER.md](docs/CUTOVER.md), 저장소 옮기기는 [docs/MIGRATE-REPO.md](docs/MIGRATE-REPO.md).
  처방에 스위치를 더하면 `cutover::tests::final_recipe_switches_parse` 가 그 설정 읽기를 본다.
- 시연(스냅숏) 서버는 없앴다(`/api/snaps` · `/snap/*` 는 410). 재현 사례(`?case=` · `/api/demo`)는 실황 기능이라 남는다(`server/data/cases`).
- **PC 대시보드**(보고서 PC 앱 [런처 열기]): `.github/workflows/dashboard-pc.yml` 이 윈도 x64 · M 시리즈 맥(arm64) 묶음(gn-server + static, 인텔 맥은 만들지 않는다)을 공개 배포 저장소 jaenan-report-release 의 고정 프리릴리즈 `dashboard` 에 올린다(비밀값 `RELEASE_TOKEN`). 그래서 서버 코드는 윈도에서도 빌드돼야 한다 — 유닉스 전용은 `#[cfg(unix)]` 로. 받는 곳 gisang.day 모드는 `GN_ORIGIN`+`GN_ORIGIN_KEY`(`server/src/origin.rs` — 수집 · DB 없이 127.0.0.1 에서 서버 자료를 열쇠로 넘김, 읽기만). 스방은 `GN_BANGJAE=1`(행망 PC 에서만 — `collect/src/bangjae.rs`, 파이썬 판 수집기 그대로)로 이 PC 가 모으고, gisang.day 모드에서도 스방 경로(`/api/bangjae` · `/api/rain?src=bangjae`)만 이 PC DB 로 답한다. 언레이드 서버에서는 켜지 않는다(내부망에 안 닿음). **당분간**(2026-12-26, 기상청 호출 한도) '자체 API'로 띄워도 gisang.day 모드로 뜬다 — `server/src/via.rs`(푸는 법은 docs/COLLECT-ALL.md '기상청 호출 수').
- 문서: `docs/` — 옵시디언 스타일(앞머리 · `[[링크]]` · 콜아웃). 이관 기록은 [docs/PORTING.md](docs/PORTING.md) · [docs/PORTING-DONE.md](docs/PORTING-DONE.md),
  수집기는 [docs/COLLECTORS.md](docs/COLLECTORS.md) · [docs/COLLECT-ALL.md](docs/COLLECT-ALL.md), 보고서 서버에 내는 자료(계약 — 보고서를 만들 때 묻는 것에만 답한다, 새 상시 수집 없음)는 [docs/REPORT-DATA.md](docs/REPORT-DATA.md).
- 코드 모양: `.claude/skills` — `idiomatic-rust` · `rust-errors` · `async-rust` · `rust-testing`(출처 rewrite-rs/skills, BSD-3 — `.claude/skills/LICENSE-rewrite-rs`).
- 키 · 토큰은 커밋하지 않고 로그에 찍지 않는다(운영 키는 언레이드 `$D/secret/final.env` 에만). 키 파일을 읽지 않는다. 시험은 바깥 서비스를 부르지 않는다(loopback · 가짜 값).
- 행망(회사) PC 에서는 코드만 고친다 — `cargo build · test · clippy · run` 금지(PC 가 느려진다). `hm/무엇` 가지를 포지오에 올리면 빌드 · 시험 · 배포는 NAS 쪽이 한다. [docs/BANGJAE-CHECK.md](docs/BANGJAE-CHECK.md)
