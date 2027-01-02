---
title: 수집기 — 무엇을 · 얼마나 자주 · 기상청을 몇 번
updated: 2026-12-07
tags: [gn-monitor-rs, rust, 수집기, 기상청]
---

# 수집기 — 무엇을 · 얼마나 자주 · 기상청을 몇 번

이 문서는 **무엇이 · 얼마나 자주 · 기상청을 몇 번 부르고 · 어디에 쓰는지**를 한곳에 모은다.
수집기 코드는 `collect/`(라이브러리 `gn_collect`) — 운영에서는 서버 안 수집 고리([[COLLECT-ALL]], `GN_COLLECT_ALL=1`)가 쓰고,
바이너리 `gn-collect` 는 시험 state 에 손으로 한 번 돌리는 CLI 다(아래 'gn-collect CLI').

> [!info] 이관 때(2026-12) 파이썬 판(`app/collectors/*` · `app/kma.py` · `app/main.py` 스케줄러)을 명세로 옮겼다. 아래 '파이썬 판' · `app/…` 은 그 동작의 출처다.
> 파이썬 판과 나란히 돌린 시험(`gn-collect run` · `trial.sh` · `Dockerfile.collect`)과 차분 시험 도구(monitoring-rs 의 `rust/tools/collect-diff`)는 이 저장소에서 뺐다 — monitoring-rs 이력에 있다.

> [!warning] 기상청 호출 한도는 코드에 없다
> 파이썬 판에는 기상청(API허브 기관키) **호출 수 · 용량을 세는 코드가 없다.** 한도 관리는 주석(`config.INTERVALS` 옆 '하루 N회')과
> 주기 · 절약 모드(`api_saver`)뿐이다. `docs/api/kma-apihub.md` 의 `한도:` 칸도 비어 있다. 같은 키를 여러 PC · 보고서 서버가 나눠 쓴다
> (grid_rain.py 머리말). 호출을 세는 곳은 ITS(`its_calls`, 월 1000건)뿐이고 기상청이 아니다.

## 스케줄러(app/main.py)

- `lifespan` 이 APScheduler 로 `intervals()` 주기마다 `run_one(kind)` 를 건다. `max_instances=1 · coalesce=True`, 수집기마다 `asyncio.Lock`.
- **켜자마자** 모든 수집기를 한 번씩 돌리고(`asyncio.create_task(run_one(kind))`), `alerts.backfill_raw()`(특보 원자료 72시간)를 한 번.
- 끄는 법: `NO_COLLECT=1`(전부) · `SKIP_COLLECT=a,b`(골라 — 12-06 부터 주기 일 이름 maint · reportwait · aiwatch · judgewarm · lawwatch · rhwpwatch · river · safety · sansatai · its 도) · 시연(`GN_DEMO`/`GN_SNAP` → `run_one` 이 거절) · 받는 곳 설정이 server 면 `sched.pause()`, mix 면 스방 · maint 만.
- 주기: `INTERVALS` 위에 설정 `intervals` 를 덮고, 절약 모드(설정 `api_saver` {on, min, alerts})면 `min` 분보다 짧은 것을 `min` 분으로(특보는 `alerts` 참일 때만).
- `run_one` 이 예외를 잡으면 `db.log_collect(kind, False, datetime.now(), str(e))` — **실제 시계**로 적는다(GN_NOW 아님).
- 수동: `POST /api/refresh/{kind}`(qpf 는 force), `/api/rain` 이 보관 깊이를 늘리거나 빈 시각이 있으면 rain/bangjae 를 한 번 더(`filling`).
- 밤 04:20 `_nightly` — `maint.backup` + `maint.cleanup`(obs_* · bangjae_* 보관 기간, fcst_rn1, obs_minute 솎기, snapshot, 격자 · qpf 정리).
- 수집기가 아닌 주기 일(같은 스케줄러): aiwatch(5분, **텔레그램**), judge 미리 계산(2분), 보고서 대기(1분), lawwatch · rhwpwatch(하루), river · safety · sansatai(10분), its(15분). 기상청을 부르지 않는다.

## 기상청 클라이언트(app/kma.py)

| | |
|---|---|
| 호스트 | `config.KMA_HOST = https://apihub-pub.kma.go.kr`(코드에 박혀 있다) |
| 키 | `config.ORG_API_KEY` — 환경변수 또는 키 파일(`GISANG_KEYS` → `~/.gisang/api_keys.txt` → `config/api_keys.txt`). 부를 때마다 `authKey` 로 붙인다 |
| 시간 · 재시도 | `HTTP_TIMEOUT=30`초, `HTTP_RETRY=1`(최대 2번, 사이 0.8초), redirect 따라감, `verify=VERIFY_SSL`(기본 끔) |
| 거부당하면 쉰다(Rust 판만, 2026-12-27) | 401 · 403 · 429, 또는 본문이 인증 · 활용신청 오류면 재시도하지 않는다. 같은 경로가 잇달아 거부당하면 두 번째부터 1 · 2 · 4 · 8 · 15분(그 뒤 15분마다) 묻지 않고 `거부가 이어져 HH:MM까지 묻지 않는다 — {까닭}` 을 적는다. 한 번이라도 받으면 처음부터. 시간 초과 · 5xx 는 세지 않는다(`kma.rs` `Rests`, `/api/kma/pass` 도 같다) |
| 닿지 않으면 매달리지 않는다(Rust 판만, 2026-12-27) | **연결조차 안 된 것**(연결 시간 초과 · 거절)이 자료를 가리지 않고 이어 세 번이면 1분 동안 묻지 않고 바로 실패로 답하고(`기상청에 닿지 않아 HH:MM까지 묻지 않는다 — {까닭}`), 1분마다 하나만 내보내 살핀다. 특보(`wrn_now_data`)는 자리가 따로라 다른 자료에 밀리지 않고 1분마다 묻는다. 답이 무엇이든 오면 푼다. 답이 늦은 것은 세지 않는다. 수집기와 `/api/kma/pass` 가 같은 셈을 나눠 쓴다(`kma.rs` `Reach`) — 끊긴 동안 하루 많아야 2,900번쯤 |
| 오류로 보는 것 | HTTP 4xx/5xx, 그림이 아닌 응답 앞 400바이트(euc-kr)에 `활용신청이 필요한` · `인증키` · `SERVICE_KEY` · `등록되지 않은` · `ERROR CODE`, 빈 본문 |
| 오류 글 | `"{path} 실패: {마지막 예외 글}"` — 키는 `***` 로 가린다. 이 글이 `collect_log.detail`(300자) · `/api/status` 로 나간다. **Rust 판은 까닭을 앞에 적는다**(2026-12-27) — 거부(4xx · 5xx)면 `기상청 답: {보낸 글 160자} — Client error '403 Forbidden' …`, 시간 초과면 빈 글 대신 `연결 시간 초과 …`(닿지 못함) · `응답 시간 초과 …`(닿았는데 답이 없음). 둘을 가리려고 연결 제한만 90%(27초)다 |
| 원문 보관 | `RAW_PATHS`(nph-aws2_min · nph-dfs_vsrt_grd · sfc_aws_day.php)이고 앞 40줄에 숫자 든 자료 줄이 있으면 `kma_raw`(zlib 6)에 둔다. 열쇠 = `raw_key`(authKey · disp=0 · help=0 빼고 이름순). `at` 은 **실제 시계**, 그 분이 :07 이면 30시간 넘은 것을 지운다 |
| 대신 받기 | `/api/kma/pass`(보고서 서버) — typ01/02/03 아래만, 1분 캐시, 동시 3개. 12-06 Rust 판도 스위치 `GN_KMA_PASS=1` 뒤에 같은 규칙(기억은 프로세스마다 — PORTING.md '보고서 서버용 원자료') |

## 수집기 하나씩

호출 수는 '기상청 HTTP 요청' 기준, 재시도(최대 ×2)는 뺀 값. 하루 수는 주기 그대로 돌 때.

| kind | 주기 | 기상청 경로 | 한 번에 | 하루(평시) | 쓰는 곳 | 곁일 |
|---|---|---|---|---|---|---|
| `alerts` | 60초 | `typ01/url/wrn_now_data.php` fe=f tm= disp=1 help=0 | 1 | 1,440 | `snapshot('alerts', at)` · `alert_raw`(본문이 바뀔 때만, utf-8 로 읽힐 때만) · `collect_log` | 켤 때 `backfill_raw` — 72시간 × 10분 중 빠진 시각(최대 432회, 4개씩 동시) → `alert_raw_bf`. 실패하면 collect_log 를 **두 번**(수집기 + run_one) |
| `rain` | 600초 | `typ01/url/awsh.php` tm help=0 · `typ01/cgi-bin/url/nph-aws2_min` tm2 stn=0 | awsh: 보관 깊이(설정 `rain_depth`, 기본 26 · 최대 200) 안에서 값 없는 정시마다 1 + 습도 메움 ≤6 · 매분 1(minute 이 이미 받았으면 0) | awsh 24~72 + 매분 ≤144. 깊이를 늘린 직후 ≤200 한 번 | `obs_hourly`(경남 56지점 × 정시, INSERT OR REPLACE) · `obs_minute` · `kma_raw`(매분) · `collect_log` | 6시간 안 빈 정시는 다시 묻는다. 그보다 오래된 빈 정시는 '결측'으로 굳힌다. **Rust 판은**(2026-12-27) 깊이를 적어도 48시간으로 보고, 강수 · 기온이 온 곳이 40곳이 안 되는 정시도 6시간 안에는 다시 물으며(온 값만 덮어쓴다), 기온이 온 곳의 절반 넘게 정확히 0.0℃ 면 기온만 결측으로 둔다. 이어 세 번 못 받으면 그 바퀴는 그만 묻는다 |
| `minute` | 60초 | `nph-aws2_min` | 0~2(지금−1분, 비면 −2분). **설정 `map.aws_live` 가 참일 때만** | 0 또는 1,440~2,880 | `obs_minute` · `kma_raw` · `collect_log` | 실패(KmaError)는 run_one 이 적는다(실제 시계) |
| `forecast` | 600초 | `typ01/cgi-bin/url/nph-dfs_vsrt_grd` tmfc tmef vars=RN1 | 6(선행 1~6시간, 이 발표분에 없는 것만) + 빈 격자면 직전 발표분 1씩 더 | 864~1,728 | `fcst_rn1`(읍면동) · 격자 `cache/grid/vsrt/{tmfc}_{tmef}.u16.gz` · `kma_raw` · `collect_log` | vsrt 발표분 3개만 남긴다(gridstore.prune) |
| `qpf` | 60초 | `typ03/cgi/dfs/nph-qpf_ana_img`(PNG 1835×1820) | 훑기: 가진 것 다음 10분 칸부터 지금까지(보통 1~2, 없으면 최대 10) + 새 발표분이면 프레임 36장(설정 qpf: step 10 · ahead 360), 실패 프레임 1번 더 | 훑기 1,440~2,880 + 프레임 5,184 | `cache/qpf/{tmfc}/{ef}.png`(경남 잘라 PIL 로 다시 누름) · `qpf_frame` · `qpf_publish` · 설정 `qpf_legend`(한 번) · `collect_log` | 발표분 3개만 남기고 폴더째 지운다. **가장 무겁다** |
| `short` | 600초 | `typ01/cgi-bin/url/nph-dfs_shrt_grd` tmfc tmef vars=PCP | 새 발표분(하루 8번)마다 대상시각 수(오늘~모레 끝, 50~70) — 다 받은 발표분은 0 | ~480(+ 아직 없음이면 직전 발표분) | `fcst_short`(격자 칸 203) · `fcst_short_run` · 격자 `cache/grid/shrt/` · `collect_log` | 발표분 3개만 남긴다(DB · 파일). DB 는 칸이 있는 발표만 센다 — 받지 못한 발표가 받아 둔 예보를 밀어내지 않게(2026-12-27) |
| `grid` | 600초 | `typ01/url/sfc_grid_nc_down.php`(NetCDF 46~430KB) obs=rn_15m · rn_60m · rn_day · `nph-aws2_min` | NetCDF 3~6 + 정각 메움 ≤4 + 기온(obs=ta, 30분마다) 0~2 + 매분 0~3 | 480~960 + 매분 ≤144 | 격자 `cache/grid/obs15 · obs60 · obsday/` · `obs_minute` · `kma_raw` · `collect_log` | 일강수 00:00 · 00:05 는 받지 않는다. 격자 틀이 바뀌면 저장하지 않고 실패. 정각 메움은 **Rust 판만**(2026-12-27) 지도 누적과 5일 가운데 긴 것까지 최근 것부터, 한 바퀴에 받은 것 4장 · 묻기 6번까지, 6시간 지난 '없음'은 한 시간에 한 번만 — 빈 정각이 없으면 0번, 하루 끊긴 뒤 돌아온 날 한 번 +15번쯤(다섯 날이면 +108번) |
| `odam` | 600초 | `typ01/cgi-bin/url/nph-dfs_odam_grd` tmfc vars=RN1 · `nph-aws2_min` | 1~2 + 매분 0~1 | 144~290 + 매분 ≤144 | 격자 `cache/grid/odam/` · `obs_minute` · `collect_log` | |
| `snow` | 600초 | `typ01/url/stn_snow.php`(하루 1) · `typ01/url/kma_snow1.php` sd=tot(늘) · 3hr · 24h · day(눈 · 대설특보 때) · `nph-dfs_odam_grd` vars=PTY(11~3월 또는 눈) | 1~6 | 144(평시) ~ 1,000 남짓(겨울 · 눈) | `snapshot('snow')` · 설정 `snow_stn` · `collect_log` | 특보 스냅숏(대설)을 읽는다 |
| `prefetch` | 600초 | `typ01/url/sfc_aws_day.php` obs=ws_ins_max disp=0 help=0 | 2 | 288 | `kma_raw` · `collect_log` | 보고서 서버가 `/api/kma/raw` 로 가져간다 |
| `bangjae` | 600초 | 기상청 아님(스방, 내부망) | — | — | `bangjae_rain` · `bangjae_hourly` · `bangjae_temp`(시군 현재기온, 내부망 PC 의 `/api/temp`) · `collect_log` | 경남 AWS 꺼 두면 건너뛴다 |
| `tide` | 600초 | 기상청 아님(공공데이터포털 `apis.data.go.kr/1192136/surveyTideLevel/GetSurveyTideLevelApiService`) | 오늘 6곳 × 1 + 그날 첫 실행에 앞날 예측 6곳 × 10일 + 대조기 30(시간 간격) | 864 + 90 = **954**(시간 초과면 그 요청만 한 번 더) | 메모리 `_LIVE` · `_PRED` 만(파일 · DB 안 씀 — 예외를 내지 않아 run_one 의 collect_log 도 안 생긴다) | 12-04 Rust 서버에 옮김 — 스위치 `GN_TIDE=1`, 아래 '조위' |
| `nuri` | 600초(설정 `intervals` 밖) | 기상청 아님(날씨누리 `www.weather.go.kr` — `warning.do` · `special-report/list.do?stn=159&kind=cmt` · `repositary/image/…`) | 목록 2 + 바뀐 그림만(0~3) | ~290 + 수십 | `nuri_img`(7일 · 300장) · `collect_log` | 12-07 보고서 서버용 — `GN_COLLECT_NURI_BASE` 가 있을 때만, 읽기는 `/api/report-data/nuri` · [[REPORT-DATA]] |

평시 기상청 하루 호출(파이썬 판 한 대): 특보 1,440 + 강수 ~200 + 매분 0~1,440 + 초단기 ~1,000 + qpf ~7,000 + 단기 ~480 + 격자 ~1,000 + 실황 ~300 + 적설 150~1,000 + prefetch 288 ≈ **1.2만~1.4만 회/일**, qpf 그림(장당 수백 KB)과 NetCDF 가 용량 대부분.

### 알림 · 텔레그램 · 지우기

- 특보 수집이 끊긴 것은 서버의 수집 지킴이(`server/src/collectwatch.rs`, 스위치 `GN_COLLECT_ALERT=1` — **기본 꺼짐**)가 알린다: 5분마다 `collect_log` 를 보고 특보를 10분 넘게
  받지 못하면 한 통, 돌아오면 한 통. 받는 곳은 다른 알림과 같은 `GN_TG_*`.
- 수집기는 **텔레그램을 보내지 않는다.** 알림(aiwatch · rhwpwatch · lawwatch)은 별도 주기 일이고 DB(특보 스냅숏 · 관측)를 읽는다 —
  시험 수집기가 **다른 DB** 에 쓰는 동안은 알림이 따라 생기지 않는다. 같은 DB 에 쓰면 aiwatch 가 그 자료로 알림을 낼 수 있다.
- 수집기가 지우는 것: forecast · short · grid · odam → `gridstore.prune`(제 층만), short → `fcst_short` · `fcst_short_run`(발표분 3개), qpf → `qpf_frame` + 폴더,
  kma_raw → 30시간(분이 :07 일 때). 나머지 정리는 밤 `maint.cleanup`.
- 설정을 쓰는 수집기: qpf(`qpf_legend`), snow(`snow_stn`). `/api/rain` 은 `rain_depth` 를 쓴다(수집기가 아니라 읽기 경로).

## gn-collect CLI(`collect/src/main.rs`)

- `gn-collect <kind>` — 한 번 돌고 끝나는 **CLI**(kind = alerts · rain · minute · forecast · short · prefetch · odam · grid · snow · qpf · alerts_backfill). `maint` · `maint-daily` · `safety_flood` 도 있다.
- 서버 이미지(`Dockerfile`)는 `-p gn-server` 만 만든다 — 이 바이너리는 이미지에 들지 않는다. 서버는 `gn_collect` 라이브러리만 쓴다.
- 켜려면 환경변수가 **전부** 있어야 한다. 없거나 이상하면 아무것도 부르지 않고 끝난다(코드 2). 문지기는 `collect/src/guard.rs`.
  - `GN_COLLECT_STATE` — 쓸 폴더. `GN_STATE` 와 같으면(정규화한 경로로 비교) · `/state` 이면 · 경로에 `gn-monitor` · `gn-monitor-rs` 폴더가 있으면 ·
    `gnweather.db` 가 있는데 표지 파일 `.gn-collect-trial` 이 없으면 거절. 비었거나 없는 폴더면 표지 파일을 만들고 쓴다. live 여도 똑같다.
  - `GN_COLLECT_KMA_BASE` — 기본값 없음. **기본은 loopback(127.0.0.1 · ::1 · localhost)만**.
    진짜 기상청은 `GN_COLLECT_LIVE=1`(글자 `1` 만 — `true` · `yes` 는 거절)일 때, 주소가 **글자 그대로 `https://apihub-pub.kma.go.kr`(기관 계정) · `https://apihub.kma.go.kr`(일반 계정) 가운데 하나**(끝 `/` 하나만 봐 줌)일 때만.
    http · 다른 포트(`:443` 을 적어도) · 대문자 · 경로 · 쿼리 · 사용자 정보 · 다른 기상청 호스트는 거절(시험 `guard::tests::live_opens_only_the_real_kma_with_opt_in`).
  - 키 — `GN_COLLECT_KMA_KEY` 또는 `GN_COLLECT_KMA_KEY_FILE`(키 **한 덩이**만 든 파일) 가운데 하나. `이름=값` 줄 · 여러 줄 · 주석이 든 파일(= `config/api_keys.txt` 를
    잘못 넘긴 것)은 거절한다. 키 파일을 스스로 찾아 읽지 않는다(`~/.gisang` · `config/` 안 봄).
  - redirect 는 허용 주소끼리만 따라간다(loopback, live 면 진짜 기상청 https 기본 포트). 프록시 환경변수는 쓰지 않는다.
  - **TLS — 파이썬 판을 일부러 따른다.** 파이썬 판 `kma.py` 는 `verify=config.VERIFY_SSL` 이고, `VERIFY_SSL = not DISABLE_SSL_VERIFICATION`,
    `DISABLE_SSL_VERIFICATION` 은 환경변수 → 키 파일 차례로 읽고 **없으면 참(= 검증 끔)** 이다(기관 내부망 프록시가 인증서를 갈아 끼워서, config.py 주석).
    gn-collect 도 `DISABLE_SSL_VERIFICATION` 을 같은 규칙(`0 · false · no · off · 빈 글` 이면 검증 켬, 앞뒤 빈칸 · 대소문자 무시, 없으면 끔)으로 읽고
    reqwest(rustls, webpki 루트)의 `danger_accept_invalid_certs` 로 건다. 검증을 끈 채면 길목의 누군가가 키를 볼 수 있다는 위험도 파이썬 판과 같다 — 집 서버(언레이드)에서
    검증이 된다면 운영 키 파일에 `DISABLE_SSL_VERIFICATION=0` 을 두는 것이 낫다(두 판이 같이 바뀐다). loopback(http)에는 상관없다.
- 선택: `GN_NOW`(YYYYMMDDHHMM, 한 번 돌기에서만 — 수집기의 '지금'. 고리는 거절), `GN_COLLECT_HTTP_TIMEOUT`(초, 기본 30).

## 옮긴 것 · 짝 맞춤

| kind | Rust | 짝 맞춤 |
|---|---|---|
| (공통) 기상청 클라이언트 | `collect/src/kma.rs` | 재시도 · 오류 표지 · 빈 응답 · 원문 보관(kma_raw) · httpx 쿼리 인코딩 · httpx 오류 글(상태 코드 · 시간 초과 · 연결 거부 · 응답 없이 끊김 · 본문 도중 끊김 · 로컬 redirect · 304) |
| (공통) 파이썬 흉내 | `py.rs` · `pyjson.rs` · `text.rs` | `float()` · `repr(float)` · `int()` · `splitlines/split/strip`, `json.loads`(차례 · 오류 글 — CPython 말뭉치 1,992건 같음) · `json.dumps`, euc-kr(KS X 1001 8,836칸을 파이썬 코덱과 견줌) |
| `alerts` | `alerts.rs` | 끝까지 |
| `alerts_backfill`(켤 때 `alerts.backfill_raw`) | `alerts.rs` | 끝까지. 파이썬 판은 `datetime.now()`(실제 시계)를 쓴다 — 시험은 파이썬 쪽 시계를 GN_NOW 로 묶어 견줬다. 16개씩 묶어 4개씩 동시(빈 일꾼이 다음 시각을 집는다 — gather + Semaphore(4) 와 같은 차례), 시각마다 0.5초 쉼. 실패는 건너뛰고 collect_log 에 적지 않는다(파이썬 판도). 요청 차례는 동시성 때문에 **모음(정렬)으로** 견준다 |
| `rain` | `rain.rs` | 끝까지 |
| `minute` | `rain.rs` | 끝까지 |
| `forecast` | `forecast.rs` · `gridstore.rs` | 끝까지(격자 파일은 풀어서 같음) |
| `short` | `shortfc.rs` | 끝까지 |
| `prefetch` | `prefetch.rs` | 끝까지 |
| `nuri`(파이썬 판에 없음 — 보고서 서버용) | `nuri.rs` | 새로 — 보고서 서버 `nuri_images.py` · `climate.py 해설그림` 과 같은 판단, [[REPORT-DATA]] |
| `odam` | `gridrain.rs` | 끝까지(실황 RN1 5km + 같은 시각 관측소 매분 `stations_at`, 격자 파일은 풀어서 같음) |
| `snow` | `snow.rs` | 끝까지 — 스냅숏 · 설정 `snow_stn` 글을 바이트로(dict 차례 · float repr · Infinity). 설정 `snow_stn` · 특보 스냅숏이 파이썬 판이 쓰는 모양이 아니거나(손으로 고친 것) 적설 글에 유니코드 숫자류가 있으면 `Unsupported` 로 멈춘다 |
| `grid`(500m NetCDF) | `gridrain.rs` · `nc.rs` · `gridstore.rs` | 끝까지(격자 파일은 풀어서 같음, 정각 메움 · 누적 구간 설정 · 관측소 매분 · 3일/9일 지우기). NetCDF 는 좁은 HDF5 리더가 읽고, 모르는 꼴은 `Unsupported` — 아래 'grid — NetCDF 리더' |
| `qpf`(PNG) | `qpf.rs` · `qpfimg.rs` | 받아들인 규칙대로(12-04) — 저장 PNG 는 **풀어 낸 그림**이 같다, `qpf_frame.bytes` 는 이 판이 쓴 파일 길이. 나머지는 끝까지 같다. 아래 'qpf — 짝 맞춤 규칙 · 운영에서 볼 것' |
| `tide` | `server/src/tide.rs`(gn-collect 가 아니라 **서버**) | 끝까지 — 스위치 `GN_TIDE=1`(기본 꺼짐), 아래 '조위' |
| `bangjae` | — | **안 옮김** — 아래 |
| 밤 정리 `maint`(`_nightly` 04:20 — 백업 + 지우기) | `collect/src/maint.rs`(`gn-collect maint`) · 시간표 `maintdaily.rs`(`gn-collect maint-daily`) | 끝까지 — **지운다**: 스위치 `GN_COLLECT_MAINT=1` + 표지 있는 시험 state 에서만. 아래 '밤 정리' |
| `safety` 중 침수흔적도(`flood`, 7일마다) | `collect/src/safety.rs`(`gn-collect safety_flood`) | 끝까지 — 결과가 `cache/safety_flood.json` · DB `sd_calls_flood` 뿐. 아래 '침수흔적도' |
| 주기 일 river · its · safety(산사태 · 저수지) · sansatai · lawwatch · rhwpwatch | — | 12-06 모두 **서버** 스위치 뒤로(river · its · safety · `GN_SANSATAI` · `GN_LAW` · `GN_RHWP`) — 아래 '옮기지 않은 주기 일' 표 |

### 옮기지 않은 것 · 제안

- ~~`tide`~~ — 12-04 Rust **서버**에 옮겼다(결과가 프로세스 메모리뿐이라 gn-collect 가 아니라 서버가 모으고 `/api/tide` 로 낸다). 아래 '조위'.
- `bangjae`: 스방(내부망) 로그인 · 계정이 든다 — 키 · 계정 파일을 읽지 않는 이번 시험 규칙으로는 돌릴 수 없다.
  **옮기지 않기로 했다(사용자 결정, 2026-12-04)** — gn-collect 에 bangjae 수집기는 없다.
- 스케줄러: 운영용은 서버 안 **운영 수집 고리**(`GN_COLLECT_ALL=1`, 꺼짐이 기본 —
  주기 설정 · 절약 모드 · backfill · 04:20 maint · 수동 조회 · `/api/rain` 채우기, 파이썬 판이 돌면 뜨지 않음) — [[COLLECT-ALL]].

### 밤 정리(maint) — `gn-collect maint`(12-05, 스위치 꺼짐이 기본)

파이썬 판 `main._nightly`(매일 04:20) = `maint.backup()` → `maint.cfg().get("auto", True)` → `maint.cleanup()`. 결과가 DB · 파일뿐이라 **gn-collect** 에 두었다
(서버가 아니다 — 메모리에 남는 것이 없다). 한 번 돌고 끝나는 명령이다.
시간표는 12-06 `gn-collect maint-daily`(`collect/src/maintdaily.rs`) — 아래 '밤 정리 시간표'.

- **지운다(되돌릴 수 없다).** 켜는 문(`maint::gate`): `GN_COLLECT_MAINT=1`(글자 그대로) **과** `guard::trial_state` 를 지나는 `GN_COLLECT_STATE`(운영 state · `/state` · gn-monitor 폴더 거절)
  **과** 그 폴더에 표지 `.gn-collect-trial` · `gnweather.db` 가 **이미** 있어야 한다(빈 폴더를 만들어 쓰지 않는다). 기상청 주소 · 키는 보지 않는다(부르지 않는다).
  `GN_NOW` 가 있으면 그 시각(파이썬 판은 `datetime.now()` — 시험에서는 같은 시각을 준다). 끝 코드 0 = 됨, 1 = 파이썬 판도 예외를 낼 자리 · Unsupported, 2 = 거절.
- 차례 그대로: ① 백업 — sqlite backup API 로 `backup/.tmp-gnweather-YYYYMMDD.db` → 이름 바꾸기 → `sorted(glob("gnweather-*.db"))[:-2]` 지우기(폴더면 거기서 멈춤). 실패는 적고 넘어간다.
  ② `retention` 설정(`dict.update` 흉내 — 거짓 값은 `{}`, 글 · 수는 파이썬 판 예외 글) · `auto` 참거짓. ③ `int(obs_days)` → `usage()` 가 낼 예외(시각칸 MIN 이 참인 정수 · 실수 → TypeError,
  격자 캐시 `*.u16.gz` 가 깨진 symlink → FileNotFoundError) → obs_hourly · obs_minute · bangjae_hourly · bangjae_rain(`tm <`) · fcst_rn1(`tmfc <`, 한 트랜잭션) →
  매분 솎기(2일, `substr(tm, 16, 1) != '0'`) → `int(log_days)` → snapshot(`fetched_at <`) → 격자 6층(실측 3일 · obs60 정각 9일 · 예측 3발표분 — `unlink(missing_ok)`,
  폴더면 그 자리에서 멈춤) → `qpf._prune(int(qpf.cfg().get("keep", 3)))`(수집기와 같은 함수) → 고아 qpf 폴더 → VACUUM. 파이썬 판이 예외를 내는 자리에서 Rust 도 그 앞까지 한 것만 남기고 멈춘다.
- **멈추는 꼴(Unsupported — 그 단계에서 아무것도 지우기 전)**: 목록 꼴 retention(파이썬 판은 짝 목록이면 덮는다) · ASCII 밖 글자가 든 일수 글(유니코드 숫자) · 10만 일 넘는 보관 일수 ·
  UTF-8 아닌 파일 이름(백업 · 격자 · qpf 폴더) · 고아 qpf 폴더가 symlink 이거나 안에 폴더가 있음(파이썬 판은 폴더 차례(scandir)에 따라 다른 것을 남기고 멈춘다).
- 내지 않는 것: 지운 줄 수 · 되찾은 바이트(파이썬 판 반환값 — 로그와 수동 정리 `POST /api/storage/cleanup` 에만 쓰인다. 그 경로는 안 옮김).

#### 밤 정리 시간표 — `gn-collect maint-daily`(12-06, 같은 문 — 스위치 꺼짐이 기본)

- 파이썬 판 `sched.add_job(_nightly, "cron", hour=4, minute=20, max_instances=1, coalesce=True)`(`AsyncIOScheduler(timezone="Asia/Seoul")`, APScheduler 3.11.3) 그대로:
  다음 시각 = 지금을 초 단위로 올린 뒤 그 이상인 첫 04:20:00(04:20:00.000 에 켜면 곧바로, 04:20:00.3 이면 다음 날) · 1초 **넘게** 늦게 깨면 그 차례는 건너뜀(`misfire_grace_time` 기본 1) ·
  도는 동안 지난 차례는 없음(`max_instances=1` · `coalesce`) · 벽시계 기준(잘게 자고 깰 때마다 다시 본다 — 시계를 뒤로 돌리면 더 잔다).
  한 차례는 `maint::nightly` 그대로이고 그때의 벽시계 시각으로 돈다(파이썬 판 `datetime.now()`).
- 문: `maint::gate` 그대로(`GN_COLLECT_MAINT=1` + 표지 · DB 가 **이미** 있는 시험 state) — **운영 state 에서는 뜨지 않는다**. 차례마다 문을 다시 보고, 닫혔으면 지우지 않고 끝(코드 1).
  `GN_NOW` 가 있으면 거절(하루 시간표는 벽시계로만). 지역 시각을 쓰므로 컨테이너에 `TZ=Asia/Seoul`(서울은 일광 절약 시간이 없다).
- **넘겨받으려면(운영)**: 파이썬 판 `maint` 일은 `SKIP_COLLECT=maint` 로 끈다(12-06 monitoring rs-support — 그 판을 배포한 뒤). 그리고 운영 state 에서 지우기를
  허락하는 사용자 결정(지금 문은 시험 state 만). 둘 다 돌면 같은 DB 를 같은 분에 백업 · VACUUM 한다.

### 옮기지 않은 주기 일(12-05 판단 — 멈추고 적어 둠)

파이썬 판 스케줄러의 나머지 주기 일. aiwatch 는 12-06 서버 스위치 `GN_AIWATCH`(갈아타기 전용 — PORTING.md 'AI 기준 근접 알림'), judge 미리 계산은 옮길 것 없음(`GN_AI_NOCACHE` 면 헛일), bangjae 는 옮기지 않기로 함(12-04). 공통: 아래는 모두 **결과가 파이썬 판 메모리**(`_LIVE`)거나
**바깥 계정 · 위키 · 텔레그램**에 기대어, 지금 규칙(키는 환경변수만 · 진짜 주소 금지 · 운영 state 안 씀 · 같은 값 장담)으로는 '같다'를 보일 수 없다.

| 일 | 어디에 두어야 하나 | 멈춘 까닭 | 옮기려면 |
|---|---|---|---|
| ~~`river`(10분, 홍수통제소)~~ → 12-06 서버 스위치 `GN_RIVER` | 서버 — `server/src/river.rs` | (12-05 까닭: `road` 가 ITS 메모리, `river_fld` · `river_info.json` 을 두 판이 씀, 알림은 aiwatch) | 옮김 — road 는 GN_ITS 또는 파이썬 판에 묻기, 쓰기는 `GN_RIVER_CUTOVER` 뒤, 알림은 안 옮김. 아래 '하천 · ITS · 산사태' |
| ~~`its`(15분, 국가교통정보센터)~~ → 12-06 서버 스위치 `GN_ITS`(갈아타기 전용) | 서버 — `server/src/its.rs` | (12-05 까닭: 월 1000건 한도 · `its_calls` 를 두 판이 씀) | 옮김 — 나란히 켜지 못하게 CUTOVER · GN_WRITE · GN_RIVER 가 없으면 뜨지 않는다. 아래 |
| ~~`safety`(10분, 재난안전데이터 — 산사태 예보 · 예측 · 위험저수지)~~ → 12-06 서버 스위치 `GN_SAFETY`(갈아타기 전용) | 서버 — `server/src/safety.rs` | (12-05 까닭: 하루 1000건 · `sd_calls_*` 를 두 판이 씀 · 설정 PUT 이 메모리를 다시 받음) | 옮김 — CUTOVER · GN_WRITE 가 없으면 뜨지 않는다, `PUT /api/settings/slide` 는 GN_WRITE 뒤. 아래 |
| ~~`sansatai`(10분, 산림청)~~ → 12-06 서버 스위치 `GN_SANSATAI`(갈아타기 전용) | 서버 — `server/src/watch/sansatai.rs`(`/api/sansatai` 가 그 메모리를 낸다) | (12-05 까닭: 기관 계정 · PIL 그림 · numpy 기하) | 옮김 — 사용자 결정 셋(픽셀 · 메모리+파일 · 쿠키 조금), 계정 갈래는 가짜 계정으로 견줌. PORTING.md '법령 · rhwp 감시 · 하천 알림 · 산림청 산사태정보시스템' |
| ~~`lawwatch`(매일 09:10, 법제처)~~ → 12-06 서버 스위치 `GN_LAW` | 서버 — `server/src/watch/law.rs` | (12-05 까닭: 위키 · 텔레그램) | 옮김 — 위키는 파이썬 판과 같은 경로(`GN_WIKI`), 텔레그램은 `GN_TG_*` |
| ~~`rhwpwatch`(매일 09:15)~~ → 12-06 서버 스위치 `GN_RHWP` | 서버 — `server/src/watch/rhwp.rs` | (12-05 까닭: GitHub · 보고서 서버 · 텔레그램) | 옮김 — 보고서 서버는 loopback 만 |

### 하천 · ITS · 산사태 · 저수지 — 서버 안 수집(`server/src/live.rs` · `river.rs` · `its.rs` · `safety.rs`, 12-06, 스위치 꺼짐이 기본)

조위와 같은 꼴 — 결과가 파이썬 판 메모리뿐이라 Rust 서버가 자기 메모리에 모은다. 스위치 · 경로 · 비교 · 갈아타기 조건은 PORTING.md '하천 · ITS · 산사태 · 저수지'.

| 일 | 스위치 | 주기(파이썬 판 그대로) | 연결 | 나란히 켜면 늘어나는 호출 | 쓰는 것 |
|---|---|---|---|---|---|
| 하천 | `GN_RIVER=1` | 켠 지 20초 뒤 · 10분 | 30초, 수집마다 새 연결 | 홍수통제소 **두 배**: 목록 3 + 홍수예보 1 / 10분(하루 576) + 제원 3 / 하루 + 처음 높은 곳 추세 ≤ 8 | 없음(메모리). `GN_RIVER_CUTOVER=1`(+GN_WRITE) 이면 DB `river_fld` · `cache/river_info.json` |
| ITS | `GN_ITS=1` + `GN_ITS_CUTOVER=1` + `GN_WRITE=1` + `GN_RIVER=1` | 15분(첫 수집도 15분 뒤), 경남 호우특보 중에만 | 30초 | **나란히 켜지 않는다**(월 1000건 — 파이썬 판 ITS_KEY 를 먼저 지운다) | DB `its_calls`(부르기 전에 +1) |
| 산사태 · 저수지 | `GN_SAFETY=1` + `GN_SAFETY_CUTOVER=1` + `GN_WRITE=1` | 켠 지 40초 뒤 · 10분(산사태 예보 9분 · 예측 · 저수지 29분이 지나야), 산사태는 호우 · 태풍 특보(바다 빼고)나 '늘 받기' 때만 | 60초 | **나란히 켜지 않는다**(키마다 하루 1000건 — 파이썬 판 SD_SLIDE_FCST_KEY · SD_SLIDE_PRED_KEY · SD_RESERVOIR_KEY 를 먼저 지운다) | DB `sd_calls_{fcst,pred,res}`(쪽마다 +1), `PUT /api/settings/slide` 면 `sd_slide` |

- 받는 곳이 server · mix 면 바퀴마다 건너뛴다(파이썬 판 sched.pause). 시연판이면 뜨지 않는다. TLS 검증은 `DISABLE_SSL_VERIFICATION` 을 파이썬 판처럼(없으면 끔), 리다이렉트 안 따라감, 환경 프록시 안 씀.
- 하천 알림(텔레그램 · DB `river_alert`)과 침수흔적도(flood)는 여기 없다 — 하천 알림은 서버 `GN_RIVER_ALERT`, 침수흔적도는 위 gn-collect.

### 침수흔적도 — `gn-collect safety_flood`(12-05)

파이썬 판 `safety.run()` 을 **막 켠 프로세스**로 한 번 돈 것 중 `flood` 갈래(키 `SD_FLOODMAP_KEY` 만 있을 때와 같다). 결과가 파일 · DB 뿐이라 gn-collect 에 두었다.
KINDS 에는 넣지 않았다(기상청 문지기와 따로 켠다).

- 켜는 문(`safety::Portal::from_env`): `GN_COLLECT_STATE`(guard::trial_state — 빈 폴더면 표지를 만든다, 다른 수집기와 같다) · `GN_COLLECT_SD_BASE` — **loopback 만**
  (`http://127.0.0.1:포트/V2/api/` 꼴), 진짜 포털은 `GN_COLLECT_LIVE=1` 과 글자 그대로 `https://www.safetydata.go.kr/V2/api/` 일 때만 · 키 `GN_COLLECT_SD_FLOODMAP_KEY`(환경변수만,
  키 파일은 읽지 않는다 — 오류 글에서 날것 · URL 인코딩 두 꼴 다 가린다) · `GN_NOW` 고를 수 있음. 시간 60초(httpx timeout=60), 리다이렉트 안 따라감, 프록시 안 씀, TLS 는 `DISABLE_SSL_VERIFICATION` 을 파이썬 판처럼.
- 차례: `slide_why()` 가 예외를 낼지(설정 sd_slide 가 참인 dict 아님 → AttributeError, mode 가 on 이 아니면 특보 스냅숏 — 꼴이 깨끗하지 않으면 Unsupported) →
  `_due`(파일 수정 시각 `fromtimestamp` + 7일 − 1분, 없으면 받는다) → 쪽마다 [`sd_calls_flood` 오늘 수 ≥ 950 이면 멈춤 → 수+1 을 DB 에 → GET(serviceKey · returnType · numOfRows=1000 · pageNo)
  → 2xx 아니면 실패 → `json.loads` → header.resultCode 가 "00" → `out += body or []`(dict · 글이면 열쇠 · 글자가 붙어 뒤에서 실패) → `int(totalCount or 0)`] → `parse_flood`
  (`re.findall(r"\(([^()]+)\)")` · `str.split()` · `float()` · `_ll` 메르카토르 → `round(…, 5)` · 겹친 점 빼기 · 3점 넘는 고리 · 칸 꼴) → `json.dumps(ensure_ascii=False, separators=(",", ":"))`.
  실패하면 파일은 그대로(호출 수만 올라 있다) — 파이썬 판도 오류 글은 메모리에만 둔다(collect_log 없음).
- 멈추는 꼴(Unsupported): 호출 수가 실수 · totalCount · GEOM 에 ASCII 밖 글자 · inf/nan 좌표 · UTF-16/32 응답 · 짝 없는 서로게이트 · 깨끗하지 않은 특보 스냅숏.
- ⚠️ 파이썬 판 보안 메모(안 고침 — monitoring 에서): `safety.run` 의 오류 글은 날 키만 `***` 로 바꾼다. httpx 의 HTTP 오류 글에는 **URL 인코딩된 키**가 든 주소가 실리고
  (키에 `+ / =` 가 있으면 글이 달라 가려지지 않는다), 그 글이 `/api/safety` 의 `err` 로 나간다. 시험에서 가짜 키 `…%2B%2F%3Dabc` 로 확인했다. gn-collect 는 두 꼴 다 가린다.

### 조위 — 서버 안 수집(`server/src/tide.rs`, 12-04, 스위치 꺼짐이 기본)

- 스위치 `GN_TIDE=1`(정확히 이 글). 꺼져 있으면 `/api/tide` 는 경로 표에 없고(파이썬 판으로) 조위 코드는 하나도 돌지 않는다 — 바깥 요청 0 · 상태 쓰기 0
  (`tide::tests::switch_off_forwards_and_never_calls_out`).
- 켤 때 필요한 것(기본값 없음): `GN_TIDE_URL` — **loopback 만**(`http://127.0.0.1:포트/경로`, 쿼리 · 사용자 거절, `127.0.0.1.nip.io` 같은 이름 거절).
  진짜 주소는 `GN_TIDE_LIVE=1` **과** 글자 그대로 `https://apis.data.go.kr/1192136/surveyTideLevel/GetSurveyTideLevelApiService` 일 때만(guard.rs 의 `GN_COLLECT_LIVE` 와 같은 결).
  `GN_TIDE_KEY`(파이썬 판 DATA_GO_KR_KEY) — 환경변수로만, 키 파일은 읽지 않는다. 응답 · 로그 · 오류 글에서 가린다(날 키와 주소에 실린 인코딩된 키 둘 다).
  `GN_STATE`(받는 곳 · 주기 설정을 **읽기만**).
- 주기: 파이썬 판처럼 켤 때 한 번 + `intervals()["tide"]`(기본 600 · 절약 모드 반영) — DB 설정을 바퀴마다 다시 읽는다(파이썬 판은 설정을 바꿀 때 reschedule).
  받는 곳이 server · mix 면 건너뛴다(파이썬 판 sched.pause). `GN_TIDE_EVERY=0` 은 시험용(스스로 안 돌고 수동 조회만 — 파이썬 판 `--no-collect`).
- 연결: 연결 · 읽기마다 20초(httpx timeout=20), 시간 초과면 그 요청만 한 번 더, 리다이렉트 안 따라감, 환경 프록시 안 씀, TLS 검증은 `DISABLE_SSL_VERIFICATION` 을 파이썬 판처럼(없으면 끔).
- **둘 다 돌면 늘어나는 호출**: 파이썬 판 수집은 그대로이므로 공공데이터포털 조위 API 가 **하루 +954회**(오늘 864 + 앞날 예측 90, 시간 초과 재시도 별도) — 파이썬 판 혼자일 때의 두 배.
  같은 키라면 그 서비스의 하루 한도를 둘이 나눠 쓴다. Rust 를 다시 켤 때마다 그날 예측 90회가 한 번 더 나간다(파이썬 판도 다시 켤 때 같다).
- 갈아타기 조건 · 알고 두는 차이는 PORTING.md '조위'.

### grid — NetCDF 리더 · 운영에서 볼 것

파이썬 판은 h5py(libhdf5)로 읽는다. Rust 판은 **새 크레이트 없이**(flate2 만) 기상청 파일의 꼴만 읽는 좁은 리더 `collect/src/nc.rs` 를 쓴다
(`hdf5` 크레이트는 libhdf5 C 라이브러리가 들어 Dockerfile 에 시스템 라이브러리를 더해야 한다).

- 읽는 것: 위 꼴 + 속성이 머리 안(compact) · 정수(1·2·4·8바이트, 빅/리틀) · IEEE f4/f8 속성과 자료 · 필터 없음/shuffle 만/deflate 만 · 빈 chunk(정해진 채움 값).
  메타데이터 체크섬(lookup3)을 다 확인하고, 파일이 superblock 의 끝 주소보다 짧으면 멈춘다.
- 값: `float(첫 값)` 으로 FRAME 7개를 파이썬 판 차례대로 보고(없으면 nan), 크기 → `data_scale`(없으면 1.0) → 원값 −9000 이하 NaN, 나머지 원값/scale.
  틀 · 크기 오류 글은 파이썬 판 KmaError 와 같다(`격자 틀이 바뀌었다(grid_size=0.6000000238418579, 실측 0.5) …` · `격자 크기가 (2049, 2048) …`).
- **멈추는 꼴**(`gn-collect 가 옮기지 않은 경우: …`, 그 칸부터 아무것도 쓰지 않는다): superblock v1~v3 · 객체 머리 v1 · 공유 메시지 · dense 링크 ·
  깊이 있는 속성 B-tree(속성 ~29개 넘음) · 간접 블록이 겹친 heap · huge/tiny heap 객체 · contiguous/compact 배치 · layout v4(새 chunk 색인) ·
  shuffle · deflate 밖의 필터(fletcher32 · szip …) · chunk 마다 필터 건너뜀 · 채움 값이 정해지지 않은 빈 chunk · 숫자 아닌 FRAME/`data_scale` 속성 ·
  `data` 가 없음 · 모르는 머리 메시지 · 체크섬 틀림 · 잘림. 이 가운데 잘림 · 서명만 HDF 는 파이썬 판도 (h5py OSError 로) 멈추고, 나머지는 h5py 가 읽는다.
- 누적 구간(gridview.acc_window · span_hours): 설정 `map` 의 acc_hours(`int()` 흉내 · 오류 글) · acc_from(today · yesterday · date) · acc_date
  (`strptime` 정규식 되짚기 그대로 — `2026123` 은 12월 3일, `20261305` 는 실패). dict 가 아닌 설정은 파이썬 판 AttributeError 글. ASCII 가 아닌 숫자로 쓴
  acc_date(파이썬 `isdigit` · `\d` 는 받는다)는 `Unsupported`.
- 일강수 건너뛰기 `SKIP_DAY = ("0000", "0005")`: 칸이 10분(:x0)이라 00:05 는 나오지 않는다 — 00:00 만 실제로 건너뛴다(파이썬 판 그대로).

> [!todo] 운영(실제 기상청)에서 눈으로 볼 것 — 실측은 비 없는 표본 한 장뿐
> 1. collect_log 의 grid 줄에 `gn-collect 가 옮기지 않은 경우` 가 없는지. 있으면 그 원문 한 장을 남겨(키 없이) `grid_nc.py` 꼴로 더한다 —
>    특히 **비 오는 날**(chunk 압축 크기가 커진다) · 일강수 · rn_15m 파일, 전역 속성 수가 바뀐 파일.
> 2. 같은 시각 `cache/grid/obs15 · obs60 · obsday/*.u16.gz` 를 두 판에서 풀어 바이트가 같은지.
> 3. 정각 메움이 파이썬 판과 같은 정각을 묻는지(요청 수), 일강수 00:00 을 건너뛰는지.

### qpf — 짝 맞춤 규칙 · 운영에서 볼 것

> [!note] 받아들인 규칙(사용자 결정, 12-04)
> 파이썬 판은 PIL 로 열어 잘라 `save(format="PNG", optimize=True)` 한다. 그 바이트(deflate · 행 필터 · 팔레트 비트 줄이기)는 Pillow 에 달려
> 같게 못 만든다. 그래서 ① 저장한 PNG 는 **PIL 로 다시 열어** 모드 · 크기 · 픽셀(팔레트 그림이면 번호) · 팔레트 · `convert("RGBA")` 가 같으면 같다,
> ② `qpf_frame.bytes` 는 파이썬 판과 견주지 않고 **이 판이 쓴 파일 길이와 같은지**만 본다, ③ 나머지 — 요청 차례 · 훑기 · '아직 안 올라옴' 판정 ·
> `qpf_frame` 다른 칸 · `qpf_publish` · 설정 `qpf_legend` 글 · collect_log · 오래된 발표분 지우기 — 는 끝까지 같다,
> ④ PIL 이 어떻게 읽을지 그대로 따라 할 수 없는 응답은 추측하지 않고 `Unsupported`(collect_log 에 `gn-collect 가 옮기지 않은 경우: …`).

- 그림 풀기: png 크레이트(0.18)로 원 바이트를 풀고, PIL 의 모드 표(`_MODES`)대로 옮긴다 — 1비트 회색 → `1`, 2 · 4비트 회색 → `L`(×0x55 · ×0x11),
  8비트 회색 → `L`, RGB(16비트는 위 바이트) → `RGB`, 팔레트(1 · 2 · 4 · 8비트) → `P`, 8비트 LA → `LA`, 16비트 LA → `RGBA`(PIL 이 그렇게 연다),
  RGBA(16비트는 위 바이트) → `RGBA`. 비월(Adam7)도 푼다. `convert("RGB")` 은 알파 · 투명을 버리고 팔레트 · 회색을 RGB 로.
- 다시 쓰기: 같은 모드로 쓴다(팔레트는 8비트 · PLTE 그대로, `1` 은 1비트). tRNS 는 **PIL 이 info 에서 다시 쓰는 글**로 만든다 —
  팔레트는 `_simple_palette`(0 하나 · 나머지 ff)면 `ff…00`, 아니면 바이트를 팔레트 길이까지, 회색 · RGB 는 원문 2 · 6바이트(8비트 그림에 16비트 값이
  와도 PIL 처럼 그대로), `1` 은 0 아니면 `00 ff`. 그래서 PIL 로 열면 info 의 transparency 가 파이썬 판 파일과 같다.
- 범례: 파이썬 판 `_legend_cache` 는 **프로세스 메모리**다. 서버로 오래 돌면 켠 뒤 처음 한 번 `qpf_legend` 를 쓰고, gn-collect 는 한 번 돌고 끝나니
  **돌 때마다 처음 뽑힌 범례를 다시 쓴다**(같은 그림이면 같은 글). 시험 장치는 파이썬 판도 사례마다 새 프로세스라 둘이 같다.
- 지우기(`_prune`): 파이썬 자르기 규칙 `[keep:]` 그대로(0 이면 방금 받은 것까지 지운다, 음수는 뒤에서). 지우기 전에, 파이썬 판이 도중에 멈출 꼴
  (글이 아닌 tmfc · 빈/`.`/`..`/`/` 든 tmfc · 폴더 속 폴더 · 폴더 자리에 파일)이 있으면 아무것도 지우지 않고 `Unsupported`.
- 설정 `qpf`: `int()` 는 rain_depth 와 같은 흉내(글 · 실수 · 참거짓 · 오류 글), dict 가 아니면 파이썬 판 TypeError 글, 프레임 1만 장 넘으면 `Unsupported`.
  `size` 는 httpx 가 쓰는 글(true · false · 빈 글 · repr(float)) — 목록 · 묶음이면 `Unsupported`.

`Unsupported` 로 멈추는 응답(파이썬 판은 다르게 하거나 PIL 오류 글 — 메모리 주소가 든 `cannot identify image file <_io.BytesIO object at 0x…>` 등 — 을 남긴다):
PNG 가 아닌 것(글 · HTML · JPEG · GIF — **JPEG 는 PIL 이 열어 계속한다**), 잘린 · CRC 틀린 PNG, 16비트 회색(`I;16`), 알파 그림의 tRNS, 짧은 tRNS ·
빈 tRNS, PLTE 없는/이상한 팔레트, 팔레트 밖 번호, APNG, 목록 밖 덩이(iCCP · zTXt · iTXt · eXIf · bKGD · sBIT 등 — 받는 것은 IHDR · PLTE · tRNS · IDAT ·
IEND · gAMA · sRGB · pHYs · cHRM · tEXt 뿐), IDAT 뒤의 PLTE · tRNS, 떨어진 IDAT, info 이름과 겹치는 tEXt 열쇠(transparency · icc_profile …),
8,900만 픽셀 넘는 그림. 빈 자르기(가로 ≤ 660 또는 세로 ≤ 560)는 파이썬 판과 같은 글 `cannot write empty image` 로 끝난다.

> [!todo] 운영(실제 기상청)에서 눈으로 볼 것 — 합성 그림으로만 견줬다
> 1. **collect_log 의 qpf 줄**에 `gn-collect 가 옮기지 않은 경우` 가 없는지. 있으면 실제 그림 꼴(모드 · 덩이)이 위 목록 밖이다 — 그 원문 한 장을 남겨
>    시험 사례로 넣는다. 특히 실제 그림의 **모드(P 일 것) · 비트 · 덩이 목록**(iCCP · zTXt · bKGD 가 있으면 지금은 멈춘다).
> 2. 같은 발표분 · 같은 ef 의 `cache/qpf/{tmfc}/{ef}.png` 를 두 판에서 열어 본다 — 자른 자리(경남 박스 950×800) · 색 · 투명이 같은지.
> 3. 설정 `qpf_legend` 글이 두 판에서 같은지(24색, 약한 것부터). 화면 범례가 원본 그림 오른쪽 띠와 같은 색인지.
> 4. 발표 직후 몇 분 — '아직 안 올라옴'(240 회색 한 장) 판정이 같아 **흰 그림을 저장하지 않는지**, `qpf_publish.delay_min` · 최신 tmfc 가 같은지.
>    비가 없는 시각(해안선만 있는 그림)도 저장해야 한다.
> 5. `qpf_frame.bytes`(이 판 파일 길이)가 파이썬 판과 크기 차수가 같은지 — 너무 크면 화면(`/api/qpf/{tmfc}/{ef}.png`)이 느려진다.
> 6. 발표분 3개만 남는지(폴더 · 줄), 한 주기 걸린 시간(36장 + 훑기).

### 알고 두는 차이 · 옮기지 않은 경우

- `put_kma_raw` 의 zlib · `gridstore.save` 의 gzip 바이트는 다르다(gzip 머리 시각 · 압축기). 푼 내용은 같다 — 읽는 쪽(파이썬 판 · Rust 서버)은 풀어 쓴다.
- 오류 글: 위에 적은 httpx 오류 꼴 밖(TLS · DNS · 프록시 · redirect 20번 넘김 등)은 글이 다를 수 있다. DB 오류(`sqlite3.OperationalError`) 글도 rusqlite 글이다.
- euc-kr: KS X 1001:1998 부록 3 '채움 조합'(A4D4 로 시작하는 8바이트)이 **맞는 꼴**이면 파이썬은 한 글자로 합치고 Rust 는 오류 글자로 둔다(기상청 글에서 본 적 없다).
- `float()` 는 유니코드 숫자(전각 · 아랍 숫자)를 받지 않는다(파이썬은 받는다). `repr(str)` 의 '출력 가능' 판단은 근사.
- 파이썬 판이 저장하다 멈출 입력(짝 없는 서로게이트가 특보 칸에 남음) · 깊이 1000 넘는 JSON · i64 넘는 `rain_depth` · 1만 시간 넘는 `rain_depth` 는
  **쓰지 않고 멈춘다**(`gn-collect 가 옮기지 않은 경우: …` 로 collect_log 에 적는다). 마지막 것은 파이썬 판이라면 그 수만큼 기상청을 부른다.
- 허용 주소(loopback, live 면 진짜 기상청 https) 밖으로의 redirect 는 따라가지 않는다(파이썬 판은 따라간다) — 시험 수집기를 바깥에 못 나가게 막은 것.
- 키 가리기: 파이썬 판은 날것 키만 `***` 로 바꾼다. gn-collect 는 URL 인코딩된 꼴도 가린다(키에 `-._~` 밖 글자가 있을 때만 글이 다르다).
- 동시성: 한 번 돌기에는 파이썬 판 `_locks` · 스케줄러가 없다 — 같은 state 에 gn-collect 를 둘 띄우지 않는다(서버 수집 고리는 한 프로세스 안에서 수집기마다 하나씩).
- snow: 파이썬 판이 TypeError · AttributeError 로 멈출 설정 · 특보 스냅숏 모양은 `Unsupported`(글이 다르다). 파이썬 판이 통과시킬 수 있는 모양
  (예: 신적설 값과 상관없는 지점 묶음에 sigun 이 없음)도 보수적으로 멈춘다.
- grid: h5py 가 멈추는 파일(잘림 · 서명만 HDF)은 둘 다 멈추지만 collect_log 글이 다르다(파이썬 판은 h5py OSError 글). 파이썬 판이 읽는 꼴을
  gn-collect 가 멈추면(위 '멈추는 꼴') 그 뒤 층 · 메움 · 관측소는 받지 않는다.
- alerts_backfill: alert_raw 의 첫 시각을 못 읽으면 파이썬 판은 조용히(create_task 예외) 끝나고 gn-collect 는 `err` 로 끝난다 — 둘 다 아무것도 쓰지 않는다.

