# gn-monitor-rs — 경남 기상 대시보드

경남 기상 대시보드(gisang.day)의 서버. Rust 바이너리 하나(`gn-server`, axum)가 기상청 · 공공 API 수집, SQLite 저장, 지도 화면과 API,
상황판단 · 보고서 · 현장 회신까지 다 한다. 언레이드에서 컨테이너 `gn-monitor-rs`(:8002)로 돈다.

> [!note] 이력
> 이 저장소는 2026-12-06 에 `monitoring-rs` 의 `rust/` 폴더만 가져와 **새로 시작**했다(이력은 복사하지 않았다).
> 파이썬 판에서 Rust 로 옮긴 커밋 · 비교 시험 도구 · 파이썬 판 코드는 `monitoring-rs`(그리고 `monitoring`) 저장소의 이력에 남아 있다.

## 구조

| 자리 | 무엇 |
|---|---|
| `Cargo.toml` · `Cargo.lock` | 작업공간(edition 2024) |
| `server/` | `gn-server` — 서버. `server/data/` 는 런타임 자료(지도 · 지점 · 보고서 등록부 · 재현 사례), `server/data/static/` 은 화면(원본 — 여기서 고친다) |
| `collect/` | `gn-collect` — 수집기 라이브러리(서버 수집 고리가 쓴다) + 손으로 한 번 돌리는 CLI |
| `Dockerfile` | 서버 이미지(빌드 문맥 = 저장소 뿌리) |
| `deploy/unraid/` | `deploy.sh`(받기 · 빌드 · 띄우기, `--to <해시>` 앞 판으로 되돌리기) · `updater.sh`(1분 갱신) · `final-cutover.sh`(처방 · 갈아타기) · `test.sh`(가짜 docker 시험) |
| `docs/` | 갈아타기 · 수집기 · 이관 기록 · 저장소 옮기기 |

## 빌드 · 시험

```sh
cargo fmt --check
cargo clippy --all-targets --workspace     # 경고 0
cargo test --workspace
cargo build --release --locked -p gn-server
```

파이썬은 필요 없다. 시험은 바깥 서비스를 부르지 않는다.

## 배포

`main` 에 push 하면 언레이드의 1분 갱신이 새 판을 빌드해 띄운다. 처음 설치 · 저장소 바꾸기는 [docs/MIGRATE-REPO.md](docs/MIGRATE-REPO.md),
운영 처방(환경변수 · 키 파일 · 되돌리기)은 [docs/CUTOVER.md](docs/CUTOVER.md).
