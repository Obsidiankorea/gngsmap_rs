---
title: 운영 수집 고리 — 최종 갈아타기(GN_COLLECT_ALL)
updated: 2026-12-06
tags: [gn-monitor-rs, rust, 수집기, 갈아타기, 기상청]
---

# 운영 수집 고리 — 최종 갈아타기(`GN_COLLECT_ALL=1`, 꺼짐이 기본)

> [!done] 2026-12-06 갈아탔다 — 운영 처방([[CUTOVER]] `run_final`)이 `GN_COLLECT_ALL=1` 로 켠다. '갈아타기 차례'는 그때의 기록이다.

파이썬 판 스케줄러(app/main.py `lifespan` · `run_one` · `_nightly`)가 하던 기상청 수집 · 밤 정리 · 수동 조회 · `/api/rain` 채우기를
**gn-server 안에서** 돌린다. 수집기 코드는 `collect/`(gn-collect 라이브러리)를 서버가 그대로 쓴다.
코드: `server/src/runner.rs`(+ `runner/tests.rs`), 고친 곳: `write.rs`(수동 조회 경로) · `rain.rs`(깊이 · 채우기) · `edit.rs`(주기 다시 걸기 두 줄) · `main.rs`(켜기 한 줄).
목록 · 호출 수의 바탕은 [[COLLECTORS]], 다른 서버 안 일의 스위치는 [[PORTING]].

> [!warning] 운영 DB 에 쓴다 · 진짜 기상청을 부른다
> 켜면 Rust 가 운영 state(`GN_STATE`)의 `gnweather.db` · `cache/` 에 수집 결과를 쓰고, 04:20 에 백업 · **지우기(정리 · VACUUM)** 를 한다.
> 파이썬 판 스케줄러와 **같이 돌지 않게** 켤 때 · 도는 동안 막는다(아래 '문'). Dockerfile · 배포 스크립트에는 넣지 않았다 — 켜는 것은 사람이.

## 스위치 · 문(하나라도 어긋나면 gn-server 가 **뜨지 않는다**)

| 무엇 | 조건 |
|---|---|
| 스위치 | `GN_COLLECT_ALL=1`(글자 `1` 만 — 다른 값은 거절, 없거나 빈 글이면 꺼짐) |
| 쓰기 | `GN_WRITE=1` 과 쓸 수 있는 `GN_STATE`([[PORTING]] '4단계 쓰기' 문 그대로 — `:ro` 면 거절) |
| state | `GN_COLLECT_STATE`(시험 state 변수)가 있으면 거절(헷갈린 배치), state 에 시험 표지 `.gn-collect-trial` 이 있으면 거절 |
| 기상청 주소 | `GN_COLLECT_KMA_BASE` — gn-collect `guard::kma_config` 그대로. 기본은 loopback 만. **진짜 기상청은 `GN_COLLECT_LIVE=1` 과 글자 그대로 `https://apihub-pub.kma.go.kr`(기관 계정) · `https://apihub.kma.go.kr`(일반 계정)** 가운데 하나일 때만(http · 포트 · 경로 · 대문자 · 다른 호스트 거절) |
| 키 | `GN_COLLECT_KMA_KEY` 또는 `GN_COLLECT_KMA_KEY_FILE`(키 **한 덩이**만 든 파일 — `이름=값` 꼴 `api_keys.txt` 는 거절). 키 파일을 스스로 찾지 않는다. 로그 · 상태 파일 · collect_log 에 키를 쓰지 않는다(오류 글은 날것 · URL 인코딩 둘 다 `***`) |
| TLS | `DISABLE_SSL_VERIFICATION` — 파이썬 판 규칙(없으면 검증 끔). 파이썬 판 컨테이너와 같은 값을 준다 |
| 파이썬 판 | `state/runtime.json` 이 90초 안에 쓰였고 `collecting` 이 `false` 가 아니면 거절(깨진 · 칸 없는 새 파일도 거절). 그리고 `collect_log.tried_at` 최댓값이 3분 안인데 이 고리의 상태 파일(`gn-collect-all.json` 의 `at_local`)이 그보다 오래면 거절 — runtime.json 을 안 쓰는 옛 파이썬 판 · 다른 수집기 |
| 둘 | `state/.gn-collect-all.lock` 을 flock — 같은 state 에 고리 둘(다른 컨테이너도) 거절 |
| 주기 설정 | `intervals` · `api_saver` 를 읽지 못하면(파이썬 판도 켤 때 멈출 꼴) 거절 |
| 끊김 알림 | `GN_COLLECT_ALERT=1`(기본 꺼짐) — 특보를 10분 넘게 받지 못하면 텔레그램 한 통, 돌아오면 한 통(`collectwatch.rs`). 받는 곳은 `GN_TG_*` 그대로. 나스에서는 `secret/final.env` 에 이 줄을 넣고 다시 띄운다 |
| 고르기 | `GN_COLLECT_SKIP=a,b`(수집기 이름 · `maint`) — 파이썬 판 SKIP_COLLECT 처럼 주기 · 켤 때 한 번만 뺀다(수동 조회 · rain 채우기는 돈다). 모르는 이름은 거절 |

도는 동안: 칸마다 · 수동 조회마다 runtime.json 을 다시 본다 — 파이썬 판 스케줄러가 나타나면 **그동안 쉰다**(로그 `운영 수집 고리 쉼`, 수동 조회는 `ok: false`).
받는 곳 설정이 server · mix 면 수집기는 쉬고(파이썬 판 `sched.pause` · `_mix`), 밤 정리는 local · mix 에서 돈다.

## 파이썬 판과 같게 한 것

- 수집기 10개: rain · forecast · minute · alerts · qpf · short · grid · odam · snow · prefetch. 주기는 `intervals()` — `config.INTERVALS`(alerts · minute · qpf 60초, 나머지 600초) 위에
  설정 `intervals`, 절약 모드 `api_saver`(서버 `conf::intervals` — `/api/settings` 와 같은 셈).
- APScheduler `interval` · `max_instances=1` · `coalesce=True` · `misfire_grace_time=1`: 첫 칸 = 켠 때 + 주기, 칸은 고정 격자, 도는 동안 지난 칸은 건너뜀, 1초 넘게 늦게 깬 칸은 건너뜀.
- 수집기마다 잠금(`_locks`) — 켤 때 한 번 · 주기 · 수동 조회가 겹치면 기다렸다 돈다. 수집기끼리는 한 스레드(`gn-collect-all`)에서 번갈아(나란히 시험 고리와 같은 꼴 · DB 연결 하나).
- 켜자마자 한 번씩 + `alerts.backfill_raw()`(alerts 를 뺐으면 안 함, 실패는 로그만 — 파이썬 판 create_task). 받는 곳이 local 이 아니면 둘 다 안 함.
- 주기 다시 걸기: Rust 의 `PUT /api/settings/intervals` · `saver` 는 곧바로(0.3초 뒤 읽어) 모든 칸을 '지금 + 주기'로(`reschedule_all` — 바뀌지 않아도). DB 를 밖에서 바꾸면 30초 안에(`sync_settings`).
- 실패는 `collect_log` 에 이 컴퓨터 시계(run_one). 밤 04:20 `_nightly` = gn-collect `maint::nightly`(백업 → retention.auto → 정리), 다른 스레드에서(파이썬 판 `to_thread`), 1초 넘게 늦으면 그날 건너뜀.
- `POST /api/refresh/{kind}`(write.rs, 쓰기 문 — 로그인 · WRITE_OK · Origin 그대로): 고리가 켜졌을 때만 Rust 가 답한다. `force` 는 FastAPI bool 로 읽히면 받고 버린다
  (파이썬 판 qpf 도 쓰지 않는다), 아니면 넘긴다. tide 는 그대로 `GN_TIDE` 쪽, 모르는 이름은 넘긴다.
- `/api/rain`(rain.rs): `rain.want_depth`(보관 깊이 `min(200, hours+2)` 로 늘리면 설정 `rain_depth` 를 쓴다) → 답 → 늘렸거나 빈 시각이 있고 rain 이 돌고 있지 않으면 rain 한 번 + `filling: true`.

## 일부러 다른 것 · 새로 정한 것

| 무엇 | 파이썬 판 | Rust |
|---|---|---|
| 수동 조회 답 `result` | 수집기 반환 dict | `null`(Rust 수집기는 반환값이 없다 — 화면은 `ok` 만 본다: `index.html` 5260 · `11-misc.js` 121) |
| `bangjae`(스방) | 수집 | 없음(사용자 결정 12-04) — 수동 조회는 `ok: false` + 까닭, `/api/rain?src=bangjae` 는 채우지 않는다(`filling` 없음, 빈 시각 그대로) |
| 받는 곳 바꾸기 | `PUT /api/origin` 이 멈춤 · 다시 · 곧바로 한 번 | PUT 은 아직 넘김. 고리는 칸마다 설정을 본다 — local 로 돌아오면 **다음 칸부터**(곧바로 한 번 없음) |
| 파이썬 판이 나타남 | — | 쉰다(위 '문') |
| 상태 | 메모리 · runtime.json `collecting` | `state/gn-collect-all.json`(30초마다 · 실행마다: pid · at · 수집기별 runs/fails/last_* · maint · 쉬는 까닭 · Rust 에서 꺼진 서버 일). `/api/status` · `/api/origin` 의 `collecting` 은 아직 파이썬 판 runtime.json 에서(아래 '남은 것') |
| 한도 · 멈춤 장치 | 없음 | 없음(파이썬 판과 같게 `Meter::off`). 나란히 시험의 하루 한도 · 인증 오류 멈춤은 쓰지 않는다 |
| 끌 때 | `sched.shutdown(wait=False)` | 프로세스와 같이 끝(도는 수집은 끊긴다 — 같은 꼴) |

## 갈아타기 차례(사람이 — 이 커밋은 아무것도 켜지 않았다)

배포된 파이썬 판 d14669a(monitoring rs-support)가 하는 것: `SKIP_COLLECT` 가 수집기 이름과 주기 일 이름(maint · reportwait · aiwatch · judgewarm · lawwatch ·
rhwpwatch · river · safety · sansatai · its)을 받는다 · `state/runtime.json` 을 30초마다(`collecting` = 스케줄러가 돎) · DB 설정을 30초마다 다시 읽음.
`NO_COLLECT=1` 이면 스케줄러를 아예 만들지 않는다(`collecting: false`, 켤 때 한 번 · backfill 도 없음 — 지구 좌표 geocode 만 돈다).

> [!important] SKIP_COLLECT 만으로는 안 된다
> 이름을 다 넣어도 스케줄러는 돈다(`collecting: true`) → Rust 고리가 거절한다. 그리고 파이썬 판 `run_one` 은 NO_COLLECT · SKIP_COLLECT 를 보지 않아
> **넘어간 수동 조회 · `/api/rain` 채우기는 파이썬 판도 수집한다.** 그래서 ① `NO_COLLECT=1` **과** SKIP_COLLECT 전부(곧바로 한 번 — `/api/river` · `/api/sansatai`
> 첫 요청 · 키 넣기 · 산사태 설정 · 대기 걸기 — 를 막는다), 또는 ② 파이썬 판을 끈다(최종).

1. 준비: 이 커밋이 든 Rust 이미지, state 를 **쓰기로** 붙임 · 주인/권한 · 실제 디스크 경로 · 두 컨테이너 `TZ=Asia/Seoul`([[PORTING]] '4단계 쓰기 — 갈아타기 조건' 3 · 4).
   기상청 키를 한 덩이 파일로(컨테이너에 `/run/secrets/kma_key:ro`) — 지금 처방은 `final.env` 의 `GN_COLLECT_KMA_KEY`. TLS 값은 파이썬 판 것을 그대로.
2. 파이썬 판 수집 끄기: gn-monitor 를 `NO_COLLECT=1` + `SKIP_COLLECT=rain,forecast,minute,alerts,qpf,bangjae,short,grid,odam,tide,snow,prefetch,maint,reportwait,aiwatch,judgewarm,lawwatch,rhwpwatch,river,safety,sansatai,its`
   로 다시 띄우거나(넘기는 경로가 남아 있을 때), 끈다(넘기는 경로를 다 옮긴 뒤). 확인: `state/runtime.json` 의 `collecting` 이 `false`(또는 파일이 90초 넘게 낡음).
3. **3분 기다린다**(collect_log 가 조용해야 고리가 뜬다).
4. gn-monitor-rs 에 환경을 더해 다시 띄운다: `GN_WRITE=1` · `GN_COLLECT_ALL=1` · `GN_COLLECT_LIVE=1` · `GN_COLLECT_KMA_BASE=https://apihub-pub.kma.go.kr` ·
   `GN_COLLECT_KMA_KEY_FILE=/run/secrets/kma_key` · `DISABLE_SSL_VERIFICATION=<파이썬 판 값>`. 같은 차례에 서버 안 일도 켜야 파이썬 판이 하던 일이 다 돈다 —
   `GN_TIDE` · `GN_RIVER`(+`GN_RIVER_CUTOVER`) · `GN_ITS`(+`GN_ITS_CUTOVER`) · `GN_SAFETY`(+`GN_SAFETY_CUTOVER`) · `GN_SANSATAI` · `GN_LAW` · `GN_RHWP` · `GN_AIWATCH` ·
   `GN_REPORTS` + `GN_REPORTS_TICK`(각각 주소 · LIVE · 키 — [[PORTING]] 해당 절). 켠 로그의 `파이썬 판 주기 일 가운데 Rust 에서 꺼진 것 — missing=[…]` 이 비었는지 본다
   (judgewarm 은 옮길 것 없음 — 판정은 요청마다 셈, bangjae 는 옮기지 않음).
5. 켠 뒤 볼 것: 로그 `운영 수집 고리 켜짐(GN_COLLECT_ALL=1)` · `state/gn-collect-all.json` 이 30초마다 바뀜 · `collect_log` 의 `tried_at` 이 Rust 시각으로 이어짐 ·
   `수집 실패` 줄(특히 `gn-collect 가 옮기지 않은 경우` — [[COLLECTORS]] 'grid · qpf — 운영에서 볼 것') · 화면 수동 조회 · `/api/rain` 2일 고르기(`filling`).
   다음 날 04:20 뒤 `backup/gnweather-YYYYMMDD.db` 와 로그 `밤 정리:`.
6. 되돌리기: gn-monitor-rs 에서 `GN_COLLECT_ALL` 을 빼고 다시 띄운 뒤 gn-monitor 를 NO_COLLECT · SKIP_COLLECT 없이 다시 띄운다(켤 때 한 번씩 받는다). state 는 같은 꼴로 쓰였으므로 되돌릴 자료가 없다.

## 기상청 호출 수

| 때 | 늘어나는 호출 |
|---|---|
| 평소(파이썬 판 수집 끔) | **0** — 같은 수집기 · 같은 주기 · 같은 설정이므로 파이썬 판 한 대와 같다(하루 ~1.2만~1.4만, [[COLLECTORS]] '수집기 하나씩') |
| 갈아타는 순간 | Rust 를 켤 때 한 번씩: 특보 1 · rain(빈 정시 + 매분 1) · forecast ≤12 · short(받은 발표분은 0) · grid 3~6(+메움 ≤4) · odam 1~2 · snow 1~6 · prefetch 2 · qpf 훑기 1~2(새 발표분이면 +36) · minute 0~2 — 대개 20~70, 파이썬 판을 다시 띄울 때와 같은 양. backfill 은 72시간 안 빠진 10분 칸만(파이썬 판이 방금까지 돌았으면 거의 0, 최대 432) |
| Rust 를 다시 띄울 때마다 | 위와 같다(파이썬 판 재시작과 같음). 넘김 경로만 쓰는 파이썬 판 재시작(NO_COLLECT)은 0 |
| 둘이 같이 돈다면(막아 둠) | 두 배(+1.2만~1.4만/일). 문이 켤 때 막고, 도는 동안 파이썬 판이 나타나면 Rust 가 쉰다 — 겹치는 것은 그때 이미 돌던 Rust 수집 한 번씩 |
| 파이썬 판이 NO_COLLECT 로 남아 넘겨받는 드문 요청 | `/api/rain` 이 넘겨지는 꼴(로그인 없음 → 401 이라 0, 지도 설정 `map` 이 깨짐 · `rain_depth` 가 정수 아님)에서 파이썬 판 rain 한 번. 수동 조회는 force 가 이상할 때만(FastAPI 422 — 0) |
| PC 대시보드를 '자체 API'로 띄울 때마다 | 같은 수집기 전부라 **PC 한 대마다** +1.2만~1.4만/일(같은 키면 한도를 같이 쓴다) — 그래서 당분간 막아 둠(아래) |

> [!important] 당분간 서버 경유(2026-12-26, 사용자) — 기상청 API 호출 한도를 넘겼다
> PC 앱이 '자체 API'로 띄운 대시보드(`GN_COLLECT_LIVE=1` · `GN_KEYS_FILE` · 127.0.0.1)는 수집하지 않고 gisang.day 자료를 보여 준다 — `server/src/via.rs`, 모양은 `GN_ORIGIN` 과 같다(스방은 그대로 이 PC 가 모음).
> 열쇠(`GN_SERVER_KEY`)가 없으면 까닭을 적고 뜨지 않는다. 언레이드 서버는 걸리지 않는다. 앱이 `GN_SELF_OK=1` 을 붙여 띄우면 막지 않는다(2026-12-27 — 서버가 죽었을 때 내 키로 직접 받기). 그렇게 뜬 동안은 1분마다 서버를 살펴 5번 이어서 살아 있으면 기상청을 그만 부른다(`via.rs` `watch`). **풀 때**: `via.rs` 의 `ON` 을 false, `data/static/js/11-misc.js` 의 `VIA_NOTE` 를 빈 글로. 보고서 앱 쪽 스위치는 jaenan_rs `core/src/source.rs` `VIA_SERVER`.

## 남은 것 · 확인 못 한 것

- **진짜 기상청 · 운영 DB 로는 돌려 보지 않았다.** 확인은 단위 시험 8개(문 · runtime.json · 3분 조용함 · force · 칸 · 주기 · 수동 조회 한 번 · 깊이)와
  loopback 가짜 기상청 짧은 손 시험(켤 때 한 번 · backfill · 30초 칸 · 수동 조회 · `/api/rain` 채우기 · 주기 PUT 다시 걸기 · 거절 셋 · 파이썬 판이 나타나면 쉼 · 다시 켜기)뿐.
  가짜 응답이라 수집기 몇은 '실패'로 끝났다(모양 — 수집기 자체는 이관 때 차분 시험에서 견줬다, monitoring-rs 기록).
- 04:20 밤 정리는 시간표 함수(gn-collect maintdaily — APScheduler 로 잰 227가지)와 `maint::nightly`(maint_diff)를 다시 쓴 것뿐 — 이 고리 안에서 04:20 을 지나 본 적은 없다.
  큰 운영 DB 에서 VACUUM 동안 수집기 쓰기는 10초 기다린 뒤 실패로 적힐 수 있다(파이썬 판도 같은 꼴).
- Docker 이미지 · 컨테이너 안 flock(FUSE `/mnt/user` 에서 안 될 수 있다 — 실제 디스크 경로를 붙인다) · uid 65534 권한은 보지 않았다.
- 긴 비교(파이썬 판과 나란히)는 하지 않았다(사용자 결정 — 파이썬 판을 더 배포하지 않는다).
- `/api/status` · `/api/origin` 의 `collecting` · `reports_busy` 는 파이썬 판 runtime.json 을 읽는다 — 파이썬 판이 없으면 넘기고 실패한다. 갈아탄 뒤에는
  이 고리의 상태(`gn-collect-all.json`)로 답하게 바꿀 것(넘기기 정리 일과 같이). `PUT /api/origin` · `POST /api/origin/test` 도 아직 넘긴다.
