---
title: Rust 이관 — 다 옮겼나(경로 · 주기 일 · 모듈 목록)
updated: 2026-12-06
tags: [gn-monitor-rs, rust, 이관, 갈아타기, 목록]
---

# 다 옮겼나 — 파이썬 판 기능 목록과 Rust 의 받는 곳

파이썬 판(`app/`)의 **경로 · 주기 일 · 모듈 전부**를 한 줄씩, 그것을 받는 Rust 파일과 함께 적은 것 — **2026-12-06 갈아탈 때의 목록**이다.
'목록' 절은 그때 monitoring-rs 의 `rust/tools/route_inventory.py`(파이썬 — 이 저장소에는 없다)가 만든 것을 그대로 두었다. 이제 다시 만들지 않는다. 계획 · 경로별 사연은 [[PORTING]], 갈아타는 차례는 [[CUTOVER]].

> [!info] 12-06 사용자 결정 — 파이썬 판과 더 견주지 않는다(비교기 · pyguard 없음). 확인은 cargo build · clippy · fmt · 단위 시험 · loopback 연기 시험뿐.
> 이 목록의 '받음'도 **답했다(404 · 405 · 5xx 가 아니다)**는 뜻이지 파이썬 판과 같은 값이라는 뜻이 아니다.

> [!warning] 그 뒤 바뀐 것 — 시연(스냅숏) 기능을 없앴다: 목록의 `/api/snaps` · `/api/snaps/{}` · `/snap/{}` 줄은 이제 **410**(`main.rs` `demo_gone`),
> Rust 파일 칸의 `mapdemo.rs` 는 없다(지형 조각은 `tiles.rs`, 재현 사례는 `cases.rs`). `demo.rs` 는 `cases.rs` 로 이름을 바꿨다.

## 버린 것 · 바꾼 것(일부러)

| 파이썬 판 | Rust | 까닭 |
|---|---|---|
| 스방(경남 AWS 내부망) — `bangjae.py` · `collectors/bangjae_rain.py` · 주기 일 `bangjae` · `/api/aws/match` | **버림**. `/api/bangjae` · `/api/rain?src=bangjae` 는 DB 에 남은 줄만 읽는다(layers.rs · rain.rs — 새로 쌓이지 않는다). `/api/aws/match` 는 501 | 사용자 결정 12-04 — 언레이드(집)에서 닿지 않는다(파이썬 판도 `SKIP_COLLECT=bangjae`) |
| `reply.public_app`(`/r/` 만 여는 따로 된 서버, `GN_REPLY_PORT` 8010) | 버림 — `/r/*` 는 본 서버(:8002)가 답한다 | 배포(deploy.sh)에서 띄운 적이 없다(시험만 쓴다) |
| `apikeys.py` · `keymask.py` · `/api/keys` · `/api/keydoc/*` | 키는 환경변수 · `final.env`([[CUTOVER]]). 경로는 501 + 글(다른 갈래가 정한다) | 키 파일을 읽지도 쓰지도 않는다 |
| `update.py` · `serverupdate.py` · `/api/update*` · `/api/server-update` | 정한 답(`available: false` · POST 404) — 갱신은 배포 장치(updater.sh · deploy.sh) | 컨테이너가 스스로 받거나 다시 뜨지 않는다 |
| `origin.py`(서버에서 받기 · mix) · 미들웨어 `from_server` | 늘 이 서버(local) — `PUT /api/origin` · `/test` 501 | 갈아탄 뒤에는 받을 다른 서버가 없다 |
| 주기 일 `judgewarm`(2분 미리 셈) · `_shared_loop`(30초 runtime.json · 설정 다시 읽기) | 없음 | Rust 는 요청마다 새로 센다 · 나눌 다른 프로그램이 없다 |
| `NO_COLLECT` · `--no-collect` · `SKIP_COLLECT` | `GN_COLLECT_ALL` 끔 · `GN_COLLECT_SKIP`(수집기 · maint) · 주기 일은 저마다 스위치 | [[COLLECT-ALL]] |
| 시연(`GN_DEMO` · `/snap/*` · `POST`/`DELETE /api/snaps`) | 시연 서버(파이썬 판 gn-demo :8001)로 넘김(`GN_DEMO_UPSTREAM`) | 시연판은 파이썬 판 그대로 둔다 |
| `llm.py`(Claude CLI · 로컬 LLM) | 다른 갈래(AI/LLM) — 지금은 `nopy.rs` 정한 답(끔) | — |

## 시작 · 끝 · 로그 · 건강(파이썬 판 lifespan → Rust main)

| 파이썬 판 | Rust | 메모 |
|---|---|---|
| `db.init()` · `db.keep_wal()` · `_auth.init()` | 다른 갈래(DB 만들기 · 계정) | 지금 Rust 는 표를 만들지 않는다 — 마지막 파이썬 판이 만든 DB 를 쓴다([[CUTOVER]] 1) |
| `geocode.run()`(켤 때 브이월드) | `geocode::Geo::run`(`GN_GEOCODE=1`) | |
| 시연 켤 때(`snaps.add_*`) | — | 시연 서버 몫 |
| 스케줄러 · 켤 때 한 번씩 수집 · `alerts.backfill_raw` | `runner.rs`(`GN_COLLECT_ALL=1`) | |
| 주기 일 aiwatch · reportwait · lawwatch · rhwpwatch · river · safety · sansatai · its · maint | 각 스위치(아래 '주기 일' 표) | |
| `sched.shutdown(wait=False)` | **SIGTERM · SIGINT** 를 받아 받던 요청을 마치고 끝(`cutover::shutdown_signal`, 12-06 — 전에는 SIGINT 만이라 `docker stop` 이 10초 뒤 죽였다). 돌던 수집은 끊긴다(SQLite 거래는 통째) | |
| 로그(`logging` → 표준 출력) | `tracing` → 표준 출력, 거르기 `RUST_LOG`(기본 info). 색 글자는 터미널일 때만(`cutover::ansi`, `NO_COLOR` 존중) | 키 · 토큰은 각 모듈이 `***` 로 가린다 |
| 건강 확인 — 없음(배포는 `/login.html` · `/api/status` 를 봤다) | **새 경로** `GET`/`HEAD /healthz` → `{ok, by, version, nopy, db, uptime_s}`(DB 를 못 열면 503) · `gn-server healthcheck`(도커 HEALTHCHECK — 이미지에 curl 없음) | 로그인 문은 그대로 — 컨테이너 안(127.0.0.1)은 통과, 바깥은 계정이 있으면 401 |
| `GZipMiddleware(2000)` | `CompressionLayer`(2000 바이트 · 그림 빼고) | |
| `need_login` | `nopy::gate`(파이썬 판 없이) · `write::gate`(쓰기 스위치) | |
| `rate_and_headers`(반복 제한 429 · 보안 머리) | `write.rs`(429) · `ported::stamp`(보안 머리) | |
| `no_cache_html` | `screens.rs` · `share.rs` · `reply.rs`(html 에 `no-cache, must-revalidate`) | |
| 필수 쿼리 빠짐 → FastAPI 422 | 파이썬 판 없이: `cutover::missing_query`(같은 꼴 422 — 전에는 넘길 곳이 없어 503) | 표는 `cutover.rs REQUIRED` |

## 12-06 이 갈래에서 고친 것(남은 몫)

- `/healthz` · `gn-server healthcheck` · Dockerfile `HEALTHCHECK` · SIGTERM 끄기 · 로그 색(`cutover.rs`).
- 보고서 서버 · 텔레그램 진짜 주소: `outbound.rs` 가 loopback 만이라 **갈아탄 뒤 보고서 창 · 17시 대기가 뜰 수 없었다**(파이썬 판 기본 보고서 서버가 Tailscale 주소).
  `GN_REPORT_LIVE=1` 이면 아무 http(s) 주인(경로 · 쿼리 · 사용자 거절), 텔레그램은 `GN_TG_LIVE=1` + 글자 그대로 `https://api.telegram.org`(watch.rs 와 같은 규칙).
  rhwp 감시의 보고서 서버(`GN_RHWP_REPORT_URL`)도 같은 `GN_REPORT_LIVE`.
- `POST /api/reply/ask` 빈 `base`(화면 기본값 — localStorage 가 비면 늘 빈 글): 파이썬 판 없이는 503 이던 것 → `http(s)://<Host>/`(X-Forwarded-Proto https 면 https).
- `GET /api/rain`: 파이썬 판 없이 + 서버 안 수집 꺼짐이면 빈 시각 · 깊이 늘리기 요청이 503 → 있는 그대로 답한다(채우기 없음).
- `GET /api/qpf/legend`: 범례가 없으면 파이썬 판처럼 404 `아직 범례를 뽑지 못했다`(전에는 503).
- 법령 감시 목록: 이미지에 `server/data/law_watch.json`(옛 `config/law_watch.json` 에서 옮긴 것, `GN_LAW_WATCH=/srv/law_watch.json` — 경로만, 스위치 아님). 시험은 읽히는지만 본다.
- 침수흔적도(`flood.rs`, `GN_SAFETY_FLOOD_KEY` — 산사태 스위치와 같이, 7일마다): 산사태 · 저수지 스위치는 이 갈래를 '다른 곳이 받는다'로만 알아
  파이썬 판을 끄면 `cache/safety_flood.json` 이 낡았다. 수집은 gn-collect `safety_flood` 그대로(`Portal::with_state` — 서버 state).
- `nopy::start` 가 `GN_COLLECT_ALL` 꺼짐을 경고로 적는다.
- 시험 `cutover::tests::final_recipe_switches_parse` — 갈아타기 처방(final-cutover.sh `run_final`)의 스위치 · 진짜 주소 + 가짜 키를 각 스위치 생성자가 받아들이나(켜지는 않는다).
  처음 돌렸을 때 처방에 있던 `GN_GEOCODE_CUTOVER`(geocode.rs 가 거절)를 잡았다.
- 배포: `deploy/unraid/final-cutover.sh`(check · apply · rollback · status) · `deploy.sh` 가 표지(`final.on`)를 보면 그 처방으로 띄운다 — [[CUTOVER]].

## 남음 — 누구 몫(12-06 이 갈래 끝, 다른 세 갈래가 옮기는 중)

| 경로 | 빈 state loopback 답 | 몫 |
|---|---|---|
| `/api/bivar` · `/api/grid/emdday` · `/api/grid/testrain` · `/api/grid/geo/{name}` · `PUT /api/settings/map` · `/terrain/t/…` | 503 · 501 | 지도 · 격자 · 사례 · 지형 갈래 |
| `/api/judge` · `/api/ai/situation` · `/api/ai/watch` · `/api/ai/report` | 503(빈 위키 — 판정값 · 지구 표가 없다) | AI · 위키 갈래(실제 위키에서는 답할 수 있다 — 빈 위키로만 봤다) |
| `/api/docs`(· `/api/docs/view` · `/api/keys` · `/api/keydoc`) | 501 | DB · 계정 · 설정 · 키 · 문서 갈래 |

이 갈래(보고서 · 연락처 · 회신 · 현장 · 하천 · 조위 · 산사태 · ITS · 산림청 · 법령 · rhwp · 공유 · 시작/끝 · 로그 · 건강 · 배포)의 '남음'은 0.

## 목록(스크립트가 쓴다 — 손으로 고치지 않는다)

<!-- inventory:begin -->
경로 169 · 받음 115 · 정한 답 46 · **남음 8** · `/healthz` 200 — 갈아탈 때(monitoring-rs) 센 결과

### 경로

| 방법 | 경로 | 파이썬 판 | Rust 파일 | loopback 답 | 판정 |
|---|---|---|---|---|---|
| GET | `/api/rain` | main.py:375 | cutover.rs · main.rs | 200 | 받음 |
| GET | `/api/forecast` | main.py:395 | main.rs | 200 | 받음 |
| GET | `/api/short` | main.py:401 | main.rs | 200 | 받음 |
| GET | `/api/minute` | main.py:407 | main.rs | 200 | 받음 |
| GET | `/api/alerts` | main.py:413 | main.rs · situation.rs | 200 | 받음 |
| GET | `/api/qpf` | main.py:418 | main.rs | 200 | 받음 |
| GET | `/api/qpf/legend` | main.py:423 | main.rs | 404 | 정한 답 — 빈 state — 범례 아직 없음 404 |
| GET | `/api/qpf/{tmfc}/{ef}.png` | main.py:432 | nopy.rs | 503 | 정한 답 — 빈 state — 없는 그림 404 |
| GET | `/api/grid/meta` | main.py:442 | main.rs | 200 | 받음 |
| GET | `/api/grid/flow` | main.py:448 | main.rs | 200 | 받음 |
| GET | `/api/bivar` | main.py:469 | main.rs | 404 | **남음** — 정시 60분 격자가 아직 없다 |
| GET | `/api/grid/cases` | main.py:480 | main.rs | 200 | 받음 |
| GET | `/api/grid/case/{slug}` | main.py:486 | main.rs | 404 | 정한 답 — 가짜 사례 이름 — 404 |
| GET | `/api/grid/sigun` | main.py:498 | cutover.rs · main.rs | 404 | 정한 답 — 빈 state — 격자 없음 404 |
| GET | `/api/grid/stations` | main.py:509 | cutover.rs · main.rs | 404 | 정한 답 — 빈 state — 격자 없음 404 |
| GET | `/api/grid/acctable` | main.py:521 | main.rs | 404 | 정한 답 — 빈 state — 격자 없음 404 |
| GET | `/api/grid/emd` | main.py:535 | cutover.rs · main.rs | 404 | 정한 답 — 빈 state — 격자 없음 404 |
| GET | `/api/grid/emdday` | main.py:545 | cutover.rs | 404 | **남음** — 단기 오늘·내일만: obs60 |
| GET | `/api/grid/testrain` | main.py:554 | none | 200 | 받음 |
| GET | `/api/grid/geo/{name}` | main.py:568 | main.rs | 404 | **남음** — 없는 파일 |
| GET | `/api/grid/{layer}` | main.py:582 | main.rs · nopy.rs | 404 | 정한 답 — 빈 state — 없는 격자 404 |
| PUT | `/api/settings/map` | main.py:622 | write.rs | 503 | **남음** — 이 요청은 Rust 판이 답하지 못했다(파이썬 판 없이 도는 중 — GN_NO_PYTHON) |
| GET | `/api/server-update` | main.py:631 | auth.rs · ops.rs | 200 | 받음 |
| POST | `/api/server-update` | main.py:638 | auth.rs · ops.rs | 404 | 정한 답 — 배포 장치(updater.sh)가 갱신 — 404 + 글 |
| GET | `/api/ai/shrt_emd` | main.py:653 | cutover.rs · main.rs | 200 | 받음 |
| GET | `/api/ai/decisions` | main.py:659 | main.rs · write.rs | 200 | 받음 |
| POST | `/api/ai/decisions` | main.py:669 | main.rs · write.rs | 400 | 받음 |
| GET | `/api/events` | main.py:687 | main.rs | 200 | 받음 |
| GET | `/api/events/{eid}` | main.py:693 | main.rs | 503 | 정한 답 — 빈 state — 없는 사건 404 |
| DELETE | `/api/ai/decisions/{did}` | main.py:702 | write.rs | 200 | 받음 |
| GET | `/api/contacts` | main.py:746 | cutover.rs · main.rs · write.rs | 200 | 받음 |
| POST | `/api/reply/ask` | main.py:758 | write.rs | 200 | 받음 |
| GET | `/api/reply/list` | main.py:785 | main.rs | 200 | 받음 |
| GET | `/api/reply/board` | main.py:798 | main.rs | 200 | 받음 |
| GET | `/api/reply/history` | main.py:810 | cutover.rs · main.rs | 404 | 정한 답 — 가짜 지구 — 현장 기록 없음 404 |
| GET | `/api/field/actions` | main.py:824 | main.rs | 200 | 받음 |
| GET | `/api/wiki/page` | main.py:837 | cutover.rs · wiki.rs | 404 | 정한 답 — 빈 위키 — 없는 문서 404 |
| GET | `/api/wiki/src` | main.py:849 | cutover.rs · wiki.rs | 404 | 정한 답 — 빈 위키 — 없는 문서 404 |
| POST | `/api/wiki/note` | main.py:859 | write.rs | 400 | 받음 |
| GET | `/api/districts` | main.py:878 | cutover.rs · main.rs | 200 | 받음 |
| GET | `/api/districts/all` | main.py:898 | nopy.rs | 200 | 받음 |
| GET | `/api/districts/geo` | main.py:915 | auth.rs · main.rs · nopy.rs · situation/judge.rs | 200 | 받음 |
| PUT | `/api/districts/geo` | main.py:932 | auth.rs · main.rs · nopy.rs · situation/judge.rs | 404 | 정한 답 — 빈 본문 — 그런 지구 없음 404 |
| GET | `/api/districts/shapes` | main.py:949 | main.rs | 200 | 받음 |
| GET | `/api/geocode` | main.py:962 | main.rs · write.rs | 200 | 받음 |
| POST | `/api/geocode` | main.py:968 | main.rs · write.rs | 200 | 받음 |
| GET | `/api/settings/contacts-pin` | main.py:975 | main.rs · write.rs | 200 | 받음 |
| PUT | `/api/settings/contacts-pin` | main.py:981 | main.rs · write.rs | 200 | 받음 |
| GET | `/api/judge` | main.py:1008 | wiki.rs | 503 | **남음** — 이 요청은 Rust 판이 답하지 못했다(파이썬 판 없이 도는 중 — GN_NO_PYTHON) |
| GET | `/api/ai/situation` | main.py:1028 | cutover.rs · wiki.rs | 503 | **남음** — 이 요청은 Rust 판이 답하지 못했다(파이썬 판 없이 도는 중 — GN_NO_PYTHON) |
| GET | `/api/ai/emdwin` | main.py:1043 | main.rs | 404 | 정한 답 — 빈 state — 격자 없음 404 |
| GET | `/api/law` | main.py:1054 | main.rs | 200 | 받음 |
| POST | `/api/law/run` | main.py:1060 | write.rs | 200 | 받음 |
| POST | `/api/rhwp/run` | main.py:1068 | write.rs | 200 | 받음 |
| GET | `/api/heat` | main.py:1074 | main.rs | 200 | 받음 |
| GET | `/api/cold` | main.py:1080 | main.rs | 200 | 받음 |
| GET | `/api/snow` | main.py:1086 | main.rs | 200 | 받음 |
| GET | `/api/tide` | main.py:1092 | aiwatch.rs · main.rs · mapdemo.rs · reports.rs · situation.rs · situation/report.rs | 200 | 받음 |
| GET | `/api/river` | main.py:1098 | aiwatch.rs · main.rs · mapdemo.rs · reports.rs · river.rs · situation.rs · situation/report.rs | 200 | 받음 |
| GET | `/api/safety` | main.py:1106 | aiwatch.rs · main.rs · mapdemo.rs · situation.rs · situation/report.rs | 200 | 받음 |
| PUT | `/api/settings/slide` | main.py:1112 | write.rs | 400 | 받음 |
| GET | `/api/slide/vuln` | main.py:1126 | main.rs | 200 | 받음 |
| GET | `/api/safety/flood` | main.py:1133 | main.rs | 200 | 받음 |
| GET | `/api/sansatai` | main.py:1139 | main.rs | 200 | 받음 |
| GET | `/api/sansatai/risk.png` | main.py:1147 | main.rs | 404 | 정한 답 — 빈 state — 위험도 그림 아직 없음 404 |
| GET | `/api/sansatai/history` | main.py:1169 | cutover.rs · main.rs | 200 | 받음 |
| GET | `/api/keys` | main.py:1179 | auth.rs · ops.rs | 200 | 받음 |
| GET | `/api/keydoc/{slug}` | main.py:1185 | ops.rs | 404 | 정한 답 — 가짜 이름 — 없는 키 설명 404 |
| PUT | `/api/keys` | main.py:1196 | auth.rs · ops.rs | 400 | 받음 |
| GET | `/api/ai/sigunstage` | main.py:1214 | wiki.rs · write.rs | 200 | 받음 |
| PUT | `/api/ai/sigunstage` | main.py:1221 | wiki.rs · write.rs | 400 | 받음 |
| PUT | `/api/ai/task` | main.py:1236 | auth.rs · write.rs | 400 | 받음 |
| GET | `/api/ai/watch` | main.py:1250 | wiki.rs | 503 | **남음** — 이 요청은 Rust 판이 답하지 못했다(파이썬 판 없이 도는 중 — GN_NO_PYTHON) |
| GET | `/api/ai/ante` | main.py:1261 | main.rs | 404 | 정한 답 — 빈 state — 격자 없음 404 |
| GET | `/api/ai/report` | main.py:1274 | wiki.rs | 503 | **남음** — 이 요청은 Rust 판이 답하지 못했다(파이썬 판 없이 도는 중 — GN_NO_PYTHON) |
| POST | `/api/ai/wiki/reset` | main.py:1292 | wiki.rs | 200 | 받음 |
| GET | `/api/settings/ai-wiki` | main.py:1301 | nopy.rs · wiki.rs | 200 | 받음 |
| PUT | `/api/settings/ai-wiki` | main.py:1308 | nopy.rs · wiki.rs | 200 | 받음 |
| GET | `/api/ai/ladder-list` | main.py:1323 | wiki.rs | 200 | 받음 |
| GET | `/api/ai/rules` | main.py:1330 | wiki.rs | 200 | 받음 |
| GET | `/api/settings/ai-llm` | main.py:1337 | nopy.rs · situation/report.rs | 200 | 받음 |
| PUT | `/api/settings/ai-llm` | main.py:1344 | nopy.rs · situation/report.rs | 200 | 받음 |
| POST | `/api/settings/ai-llm/start` | main.py:1357 | nopy.rs | 200 | 받음 |
| GET | `/api/settings/ai-alert` | main.py:1368 | main.rs · write.rs | 200 | 받음 |
| PUT | `/api/settings/ai-alert` | main.py:1373 | main.rs · write.rs | 200 | 받음 |
| GET | `/api/reports` | main.py:1385 | main.rs | 200 | 받음 |
| GET | `/api/reports/progress` | main.py:1392 | main.rs | 200 | 받음 |
| POST | `/api/reports/run` | main.py:1402 | write.rs | 400 | 받음 |
| PUT | `/api/reports/layout` | main.py:1461 | write.rs | 400 | 받음 |
| DELETE | `/api/reports/layout` | main.py:1471 | write.rs | 200 | 받음 |
| PUT | `/api/reports/meta/{rid}` | main.py:1479 | reports.rs · write.rs | 400 | 받음 |
| POST | `/api/reports/brief-sample` | main.py:1490 | write.rs | 200 | 받음 |
| GET | `/api/reports/sample/{rid}` | main.py:1497 | main.rs · samples.rs | 503 | 정한 답 — 가짜 rid — 없는 샘플 404(파이썬 판과 같은 답) |
| GET | `/api/reports/sample/{rid}/{n}.png` | main.py:1508 | samples.rs | 503 | 정한 답 — 가짜 rid — 없는 샘플 404 |
| GET | `/t/{token}` | main.py:1517 | auth.rs · main.rs · screens.rs · share.rs | 503 | 정한 답 — 가짜 토큰 — 없는 공유 링크 404 |
| GET | `/t/{token}/data.json` | main.py:1526 | auth.rs · main.rs · screens.rs · share.rs | 503 | 정한 답 — 가짜 토큰 — 없는 공유 링크 404 |
| GET | `/api/reports/phrases` | main.py:1562 | main.rs | 502 | 정한 답 — 보고서 서버(닫힌 주소)에 닿지 못함 — 502 |
| GET | `/api/reports/wait` | main.py:1574 | cutover.rs · main.rs · nopy.rs · write.rs | 200 | 받음 |
| POST | `/api/reports/wait` | main.py:1581 | cutover.rs · main.rs · nopy.rs · write.rs | 400 | 받음 |
| DELETE | `/api/reports/wait` | main.py:1596 | cutover.rs · main.rs · nopy.rs · write.rs | 200 | 받음 |
| GET | `/api/reports/wait/file` | main.py:1602 | cutover.rs · main.rs | 404 | 정한 답 — 빈 state — 걸린 것 없음 404 |
| GET | `/api/reports/logos` | main.py:1618 | main.rs · write.rs | 502 | 정한 답 — 보고서 서버(닫힌 주소)에 닿지 못함 — 502 |
| PUT | `/api/reports/logos/selected` | main.py:1629 | write.rs | 502 | 정한 답 — 보고서 서버(닫힌 주소)에 닿지 못함 — 502 |
| POST | `/api/reports/logos` | main.py:1641 | main.rs · write.rs | 400 | 받음 |
| GET | `/api/reports/logos/img` | main.py:1657 | cutover.rs · main.rs | 404 | 정한 답 — 보고서 서버(닫힌 주소)에 닿지 못함 |
| POST | `/api/ai/alert-test` | main.py:1679 | write.rs | 502 | 정한 답 — 텔레그램(닫힌 주소)에 닿지 못함 — 502 |
| POST | `/api/ai/ask` | main.py:1691 | llm.rs · nopy.rs · write.rs | 400 | 받음 |
| GET | `/api/aws/match` | main.py:1709 | nopy.rs | 501 | 정한 답 — 내부망 AWS 짝짓기 점검(스방) — 버림, 501 |
| GET | `/api/bangjae` | main.py:1715 | main.rs | 200 | 받음 |
| GET | `/api/storage` | main.py:1721 | auth.rs · nopy.rs | 200 | 받음 |
| POST | `/api/storage/cleanup` | main.py:1727 | ops.rs | 200 | 받음 |
| PUT | `/api/settings/retention` | main.py:1733 | write.rs | 200 | 받음 |
| GET | `/api/demo` | main.py:1741 | main.rs | 200 | 받음 |
| GET | `/api/demo/{slug}` | main.py:1746 | main.rs | 404 | 정한 답 — 가짜 시연 이름 — 404 |
| GET | `/api/update` | main.py:1760 | auth.rs · nopy.rs | 200 | 받음 |
| POST | `/api/update/pull` | main.py:1766 | nopy.rs | 404 | 정한 답 — PC 갱신(git) 없음 — 404 + 글 |
| POST | `/api/update/restart` | main.py:1772 | nopy.rs | 404 | 정한 답 — 스스로 다시 뜨지 않음 — 404 + 글 |
| GET | `/api/admin/mem` | main.py:1789 | nopy.rs | 200 | 받음 |
| GET | `/api/status` | main.py:1800 | auth.rs · main.rs · screens.rs | 200 | 받음 |
| GET | `/api/settings` | main.py:1820 | auth.rs · main.rs | 200 | 받음 |
| PUT | `/api/settings/qpf` | main.py:1829 | write.rs | 200 | 받음 |
| PUT | `/api/settings/intervals` | main.py:1847 | write.rs | 200 | 받음 |
| GET | `/api/settings/saver` | main.py:1859 | auth.rs · main.rs · write.rs | 200 | 받음 |
| PUT | `/api/settings/saver` | main.py:1864 | auth.rs · main.rs · write.rs | 200 | 받음 |
| POST | `/api/refresh/{kind}` | main.py:1882 | nopy.rs · write.rs | 200 | 받음 |
| GET | `/api/alerts/raw` | main.py:1896 | main.rs | 404 | 정한 답 — 빈 state — 특보 수집 기록 없음 404 |
| GET | `/api/kma/raw` | main.py:1915 | cutover.rs · main.rs | 404 | 정한 답 — 가짜 path — 보관하지 않는 자료 404 |
| GET | `/api/kma/pass` | main.py:1928 | cutover.rs · main.rs | 400 | 받음 |
| GET | `/api/clock.js` | main.py:1945 | main.rs | 200 | 받음 |
| GET | `/api/snaps` | main.py:1957 | auth.rs · main.rs · mapdemo.rs | 200 | 받음 |
| POST | `/api/snaps` | main.py:1964 | auth.rs · main.rs · mapdemo.rs | 200 | 받음 |
| DELETE | `/api/snaps/{name}` | main.py:1985 | mapdemo.rs | 404 | 정한 답 — 시연 굳히기는 시연 서버(GN_DEMO_UPSTREAM) — 없으면 501 |
| GET | `/snap/{name}` | main.py:2029 | mapdemo.rs · nopy.rs · screens.rs | 404 | 정한 답 — 시연 화면은 시연 서버(GN_DEMO_UPSTREAM) — 없으면 501 |
| GET | `/api/origin` | main.py:2075 | auth.rs · main.rs · ops.rs | 200 | 받음 |
| PUT | `/api/origin` | main.py:2080 | auth.rs · main.rs · ops.rs | 200 | 받음 |
| POST | `/api/origin/test` | main.py:2107 | nopy.rs | 501 | 정한 답 — 다른 서버에서 받기 없음 — 501 |
| GET | `/` | main.py:2143 | live.rs · main.rs · mapdemo.rs · nopy.rs · outbound.rs · proxy.rs · raw/pass.rs · screens.rs · situation/report/doc.rs · watch.rs · watch/law.rs · watch/rhwp.rs · watch/sansatai/web.rs · wiki.rs | 307 | 받음 |
| GET | `/index.html` | main.py:2144 | main.rs | 307 | 받음 |
| GET | `/map.html` | main.py:2154 | main.rs · pages.rs | 200 | 받음 |
| GET | `/terrain/t/{layer}/{z}/{x}/{y}.png` | main.py:2170 | mapdemo.rs · screens.rs | 200 | 받음 |
| POST | `/api/auth/login` | main.py:2262 | auth.rs · write.rs | 401 | 받음 |
| POST | `/api/auth/logout` | main.py:2277 | write.rs | 200 | 받음 |
| GET | `/api/prefs.js` | main.py:2306 | auth.rs · main.rs | 200 | 받음 |
| GET | `/api/posts` | main.py:2333 | auth.rs · main.rs · write.rs | 200 | 받음 |
| GET | `/api/docs` | main.py:2340 | ops.rs | 200 | 받음 |
| GET | `/api/docs/view` | main.py:2347 | cutover.rs · ops.rs | 404 | 정한 답 — 가짜 이름 — 없는 문서 404 |
| GET | `/api/posts/popup` | main.py:2357 | main.rs | 200 | 받음 |
| POST | `/api/posts` | main.py:2364 | auth.rs · main.rs · write.rs | 400 | 받음 |
| PUT | `/api/posts/{pid}` | main.py:2381 | write.rs | 400 | 받음 |
| PUT | `/api/prefs` | main.py:2393 | write.rs | 400 | 받음 |
| PUT | `/api/prefs/default` | main.py:2403 | write.rs | 200 | 받음 |
| GET | `/api/auth/me` | main.py:2410 | auth.rs · write.rs | 200 | 받음 |
| POST | `/api/auth/password` | main.py:2422 | write.rs | 400 | 받음 |
| POST | `/api/auth/signup` | main.py:2434 | auth.rs · write.rs | 403 | 받음 |
| POST | `/api/auth/setup` | main.py:2449 | auth.rs · write.rs | 400 | 받음 |
| GET | `/api/auth/users` | main.py:2466 | auth.rs · write.rs | 200 | 받음 |
| POST | `/api/auth/users` | main.py:2471 | auth.rs · write.rs | 400 | 받음 |
| DELETE | `/api/auth/users/{uid}` | main.py:2483 | write.rs | 404 | 정한 답 — 빈 state — 없는 계정 404 |
| PUT | `/api/auth/users/{uid}` | main.py:2493 | write.rs | 404 | 정한 답 — 빈 state — 없는 계정 404 |
| GET | `/r/{token}` | reply.py:539 | auth.rs · main.rs · reply.rs · reply/post.rs · screens.rs · situation/judge/gauge.rs · write.rs | 503 | 정한 답 — 가짜 토큰 — 없는 현장 링크 404 |
| GET | `/r/{token}/data` | reply.py:545 | auth.rs · main.rs · reply.rs · reply/post.rs · screens.rs · situation/judge/gauge.rs · write.rs | 503 | 정한 답 — 가짜 토큰 — 없는 현장 링크 404 |
| GET | `/r/{token}/gauge` | reply.py:550 | auth.rs · nopy.rs · reply.rs · reply/post.rs · screens.rs · situation/judge/gauge.rs · wiki.rs · write.rs | 503 | 정한 답 — 가짜 토큰 — 없는 현장 링크 404 |
| POST | `/r/{token}` | reply.py:555 | auth.rs · main.rs · reply.rs · reply/post.rs · screens.rs · situation/judge/gauge.rs · write.rs | 400 | 받음 |
| POST | `/r/{token}/seen` | reply.py:560 | auth.rs · reply.rs · reply/post.rs · screens.rs · situation/judge/gauge.rs · write.rs | 404 | 정한 답 — 가짜 토큰 — 없는 현장 링크 404 |
| POST | `/r/{token}/stamp` | reply.py:565 | auth.rs · reply.rs · reply/post.rs · screens.rs · situation/judge/gauge.rs · write.rs | 400 | 받음 |
| POST | `/r/{token}/note` | reply.py:570 | auth.rs · reply.rs · reply/post.rs · screens.rs · situation/judge/gauge.rs · write.rs | 400 | 받음 |
| POST | `/r/{token}/join` | reply.py:575 | auth.rs · reply.rs · reply/post.rs · screens.rs · situation/judge/gauge.rs · write.rs | 400 | 받음 |
| POST | `/r/{token}/leave` | reply.py:580 | auth.rs · reply.rs · reply/post.rs · screens.rs · situation/judge/gauge.rs · write.rs | 404 | 정한 답 — 가짜 토큰 — 없는 현장 링크 404 |
| GET | `/r/{token}/photo/{log_id}` | reply.py:585 | auth.rs · main.rs · reply.rs · reply/post.rs · screens.rs · situation/judge/gauge.rs · write.rs | 503 | 정한 답 — 가짜 토큰 — 없는 사진 404 |

### 주기 일

| 주기 일 | Rust |
|---|---|
| rain | runner.rs(GN_COLLECT_ALL) · collect/src/rain.rs |
| forecast | runner.rs(GN_COLLECT_ALL) · collect/src/forecast.rs |
| minute | runner.rs(GN_COLLECT_ALL) · collect/src/rain.rs |
| alerts | runner.rs(GN_COLLECT_ALL) · collect/src/alerts.rs(+ backfill) |
| qpf | runner.rs(GN_COLLECT_ALL) · collect/src/qpf.rs |
| bangjae | 버림 — 사용자 결정 12-04(내부망 스방, 언레이드에서 닿지 않음) |
| short | runner.rs(GN_COLLECT_ALL) · collect/src/shortfc.rs |
| grid | runner.rs(GN_COLLECT_ALL) · collect/src/gridrain.rs |
| odam | runner.rs(GN_COLLECT_ALL) · collect/src/gridrain.rs |
| tide | tide.rs(GN_TIDE) |
| snow | runner.rs(GN_COLLECT_ALL) · collect/src/snow.rs |
| prefetch | runner.rs(GN_COLLECT_ALL) · collect/src/prefetch.rs |
| aiwatch | aiwatch.rs(GN_AIWATCH) |
| judgewarm | 필요 없음 — Rust 는 요청마다 새로 센다(시간 기억 없음) |
| reportwait | reports/wait.rs(GN_REPORTS_TICK) |
| lawwatch | watch/law.rs(GN_LAW) |
| rhwpwatch | watch/rhwp.rs(GN_RHWP) |
| river | river.rs(GN_RIVER) · river/alert.rs |
| safety | safety.rs(GN_SAFETY) · flood.rs(침수흔적도, GN_SAFETY_FLOOD_KEY) |
| sansatai | watch/sansatai.rs(GN_SANSATAI) |
| its | its.rs(GN_ITS) |
| maint | runner.rs(GN_COLLECT_ALL 04:20) · collect/src/maint.rs · maintdaily.rs |
| geocode(켤 때) | geocode.rs(GN_GEOCODE) |
| shared_loop(30초 runtime.json) | 필요 없음 — 파이썬 판과 나누던 파일(파이썬 판 없이는 Rust 가 직접 안다) |

### 모듈

| 모듈(app/) | Rust |
|---|---|
| `__init__.py` | — |
| `ai.py` | ai.rs · situation.rs · wiki/* |
| `aireport.py` | situation/report.rs · report/* |
| `aiwatch.py` | aiwatch.rs |
| `apikeys.py` | 버림 — 키는 환경변수(키 파일을 읽지도 쓰지도 않는다) |
| `auth.py` | auth.rs · write.rs · account.rs · scrypt.rs |
| `bangjae.py` | 버림 — 사용자 결정 12-04(`/api/bangjae` 는 DB 에 남은 줄만 읽는다 — layers.rs) |
| `bivar.py` | gridcalc/bivar.rs |
| `clock.py` | clock.rs |
| `cold.py` | obs.rs |
| `collectors/__init__.py` | collect/src/lib.rs |
| `collectors/alerts.py` | collect/src/alerts.rs |
| `collectors/bangjae_rain.py` | 버림 — 사용자 결정 12-04 |
| `collectors/forecast.py` | collect/src/forecast.rs |
| `collectors/grid_rain.py` | collect/src/gridrain.rs |
| `collectors/prefetch.py` | collect/src/prefetch.rs |
| `collectors/qpf.py` | collect/src/qpf.rs · qpfimg.rs |
| `collectors/rain.py` | collect/src/rain.rs |
| `collectors/shortfc.py` | collect/src/shortfc.rs |
| `config.py` | 환경변수(GN_*) — 각 모듈의 from_env |
| `contacts.py` | contacts.rs |
| `db.py` | db.rs · collect/src/store.rs · schema.sql |
| `demo.py` | demo.rs |
| `domain/__init__.py` | — |
| `domain/gridproj.py` | gridnum.rs · grid.rs |
| `domain/regions.py` | regions.rs |
| `events.py` | events.rs |
| `geocode.py` | geocode.rs |
| `gridcase.py` | grid.rs(사례) — 다른 갈래 |
| `gridstore.py` | grid.rs · collect/src/gridstore.rs |
| `gridview.py` | gridcalc.rs · mapset.rs |
| `heat.py` | obs.rs |
| `its.py` | its.rs |
| `judge.py` | situation/judge.rs |
| `keymask.py` | 버림 — 키를 화면에 내지 않는다(키는 환경변수) |
| `kma.py` | collect/src/kma.rs · raw.rs |
| `lawwatch.py` | watch/law.rs |
| `llm.py` | 다른 갈래(AI/LLM) — 지금은 nopy.rs 정한 답 |
| `main.py` | main.rs · 경로마다 아래 표 |
| `maint.py` | collect/src/maint.rs · nopy.rs(storage) |
| `mdview.py` | 다른 갈래(docs) — 지금은 501 |
| `meeting.py` | meeting.rs · meeting/past.rs |
| `memstat.py` | nopy.rs(`/api/admin/mem` — Rust RSS) |
| `origin.py` | runtime.rs(늘 local) |
| `posts.py` | layers.rs · write.rs |
| `queries.py` | alerts.rs · rain.rs · forecast.rs · short.rs · minute.rs · qpf.rs |
| `reply.py` | reply.rs · reply/* |
| `reports.py` | reports.rs · reports/wait.rs · outbound.rs · samples.rs |
| `rhwpwatch.py` | watch/rhwp.rs |
| `river.py` | river.rs · river/alert.rs |
| `safety.py` | safety.rs · flood.rs · layers.rs(flood · slide_vuln) |
| `sansatai.py` | watch/sansatai.rs |
| `serverupdate.py` | nopy.rs(정한 답 — 배포 장치가 갱신) |
| `share.py` | share.rs |
| `sites.py` | sites.rs |
| `snaps.py` | runtime.rs(GET) · 시연 서버(GN_DEMO_UPSTREAM) |
| `snow.py` | layers.rs · collect/src/snow.rs |
| `terrain.py` | terrain.rs |
| `tide.py` | tide.rs |
| `update.py` | nopy.rs(정한 답 — 404 · available false) |
| `wikiedit.py` | wiki.rs |
<!-- inventory:end -->
