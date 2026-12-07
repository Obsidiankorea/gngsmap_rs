---
title: 보고서 서버가 쓸 자료 — 대시보드가 모으고 내는 것(서버 길 계약)
updated: 2026-12-07
tags: [gn-monitor-rs, 재난상황보고서, 보고서, 수집기, 계약]
---

# 보고서 서버가 쓸 자료 — 대시보드가 모으고 내는 것

재난상황보고서(보고서 서버 `jaenan-weather` · 그 Rust 판 · 윈도 앱)가 바깥에서 받던 자료를 **대시보드(gisang.day, 이 저장소)가 모아 두고
기계 열쇠로 내준다.** 사용자 결정(2026-12-07): 같은 자료는 대시보드 수집기에 기대고, 대시보드가 안 모으던 것은 대시보드가 모은다.
수집기 목록은 [[COLLECTORS]], 수집 고리는 [[COLLECT-ALL]], 켜는 처방은 [[CUTOVER]].

> [!important] 두 길 — 이 문서는 '서버 길'의 계약이다
> 보고서 엔진은 윈도 실행 파일로도 돌아 **기상청에 직접**(제 키로) 물을 수 있다. 그래서 보고서 쪽 자료 길은 둘이고 프로그램 안에서 고른다:
> ① **서버 길** — 이 대시보드(`http://172.17.0.1:8002` · `https://gisang.day`)에 `X-GN-Key` 로, ② **직접 길** — 아래 표의 'KMA 직접 경로'.
> 응답 꼴은 되도록 직접 길과 같게 했다(기상청 원문 바이트 그대로 · 공공데이터포털과 같은 JSON). 새로 묶은 꼴(JSON)은 표의 '응답 꼴' 칸에 적었다.

## 문(인증)

- 머리 `X-GN-Key: <GN_API_KEY>` — 대시보드 환경변수 `GN_API_KEY` 와 같은 값(운영은 `$D/secret/final.env`). `/api/kma/raw` · `/api/kma/pass` · `/api/alerts/raw` 와
  **같은 문**(`raw::admit` — 받는 곳 local + 기계 열쇠 또는 로그인 쿠키). `GN_API_KEY` 가 비면 기계 열쇠로는 아무도 못 들어온다.
- `GET` 만. 틀린 열쇠 · 없음 → `401`, 다른 방법 → `405`. 대시보드 설정 '받는 곳'이 local 이 아니면 401.
- 오류는 FastAPI 꼴 `{"detail": "까닭"}`. 400 = 인자 꼴이 틀림, 404 = 받아 둔 것이 없음, 503 = 그 수집이 꺼졌거나 아직 받은 것이 없음.

## 자료 표(인벤토리 · 2026-12-07)

보고서 쪽(`server/*.py` · `emergency/*.py` · `kma_*.py` · `weather_report_generator.py` · `daily_temp.py` · `nuri_images.py` · `plugins/_natural_report.py`
· `rust/core` · `rust/reports` · `rust/app`)의 바깥 요청을 모두 훑었다. 보고서 서버 `server/kma_guard.py` 는 이미 `kma.go.kr` 요청을 대시보드로 돌린다
(①특보 disp=0 → `/api/alerts/raw` ②원문 셋 → `/api/kma/raw` ③그 밖의 apihub-pub → `/api/kma/pass`, 대시보드에 못 닿으면 2분 동안 직접).
**apihub-pub 밖(날씨누리 · 해양조사원 · 홍수통제소 · 산림청 · typgis · 브이월드)은 직접 불렀다** — 이번에 메운 것은 주로 그쪽이다.

| 자료 | 보고서 쪽 출처(파일) | 쓰는 보고서 | 대시보드 상태 | 서버 길(이 대시보드) | KMA 직접 경로(같은 자료) | 응답 꼴 |
|---|---|---|---|---|---|---|
| 특보 현황(disp=0) | `kma_data_processor` · `weather_report_generator` · `_natural_report` · `rust/core/alerts` | 기상 · 일일 · 카톡 · 특보 · 긴급 · 풍수해 · 회의 | **있음** — alerts 수집기(1분) · `alert_raw` | `GET /api/alerts/raw?tm=YYYYMMDDHHMM` | `typ01/url/wrn_now_data.php?fe=f&tm=…&disp=0&help=0` | 원문과 같은 JSON 행 |
| 특보 현황(disp=1 등) · 특보 구역 · 특보 문안 | 위 + `rust/reports/nature` | 위 | 있음(대신 받기) | `GET /api/kma/pass?path=/api/typ01/url/wrn_now_data.php&…`(`wrn_reg.php` · `wrn_met_data.php` 도) | 같은 경로 | 기상청 바이트 그대로 |
| 매분 관측 | `emergency/rain` · `kma_data_processor` · `rust/core/rtable · temps` | 긴급 · 기상 · 카톡 · 빠른확인 | **있음** — rain · minute · grid · odam(30시간 `kma_raw`) | `GET /api/kma/raw?path=/api/typ01/cgi-bin/url/nph-aws2_min&q=<raw_key 인자>` → 없으면 `/api/kma/pass` | `typ01/cgi-bin/url/nph-aws2_min?tm2=…&stn=0` | 바이트 그대로 |
| 초단기 격자 RN1 | `emergency/forecast` · `watch.py` · `rust/reports/emergency` | 긴급 · 감시 | **있음** — forecast(30시간 `kma_raw`) | 위와 같다(`nph-dfs_vsrt_grd`) | `typ01/cgi-bin/url/nph-dfs_vsrt_grd?tmfc&tmef&vars=RN1` | 바이트 그대로 |
| 일 최대순간풍속 | `_natural_report` · `rust/reports/nature` | 풍수해 | **있음** — prefetch(어제~오늘 · 오늘 두 묶음) | `/api/kma/raw`(`sfc_aws_day.php`, prefetch 와 같은 인자일 때) → `/api/kma/pass` | `typ01/url/sfc_aws_day.php?tm1&tm2&obs=ws_ins_max&stn=0` | 바이트 그대로 |
| 정시 관측(강수 · 기온) | `emergency/rain`(var=RN) · `kma_data_processor`(var=TA) · `weather_report_generator` · `rust/core/obs · rain` | 긴급 · 기상 · 일일 · 카톡 · 3일 기온 | 일부 → **있음** — rain 수집기 `obs_hourly`(경남 56지점 — 보고서 `aws_stations.json` 과 같은 56) | 원문: `/api/kma/pass?path=/api/typ01/url/awsh.php&var=RN&tm=…`. **지난 정시 여럿**: `GET /api/report-data/aws-hourly`(아래) | `typ01/url/awsh.php?var=RN|TA&tm=YYYYMMDDHH00&help=0` | pass 는 바이트 그대로, aws-hourly 는 **새 JSON**(경남 56지점만) |
| 일 최고 · 최저기온(3일) | `daily_temp.py` · `kma_data_processor`(17시 오늘 최고) · `rust/reports/temp_table` | 3일 기온표 · 기상 · 기후 | 수집 안 함 — 대신 받기로 충분(한 번에 전 지점 3일) | `/api/kma/pass?path=/api/typ01/url/sfc_aws_day.php&obs=ta_max…` | `typ01/url/sfc_aws_day.php?tm1&tm2&obs=ta_max|ta_min&stn=0&disp=0&help=0` | 바이트 그대로 |
| 단기 육상 · 중기 육상 · 중기 기온 · 파고 · 통보문 | `kma_data_processor` · `kma_cache.py` · `daily_temp` · `server/climate.py` · `rust/core/short · mid · wave · notice` | 기상 · 일일 · 카톡 · 3일 기온 · 기후 · 회의 | 수집 안 함 — 대신 받기로 충분(발표 단위, 보고서 쪽 `kma_cache` 가 발표까지 기억) | `/api/kma/pass?path=/api/typ01/url/fct_afs_dl.php …`(`fct_afs_dl2` · `fct_afs_wl` · `fct_afs_wc` · `fct_afs_do`), 통보문 `path=/api/typ02/openApi/VilageFcstMsgService/getWthrSituation` | 같은 경로 | 바이트 그대로 |
| 특보 지도 그림(API) | `kma_data_processor` · `rust/reports/alert_img · climate`(`nph-wrn7`) | 특보 · 기상 · 기후 | 대신 받기 | `/api/kma/pass?path=/api/typ03/cgi/wrn/nph-wrn7&…` | `typ03/cgi/wrn/nph-wrn7?…` | 그림 바이트 그대로 |
| 분포도 · QPF · 레이더 · 객관분석 · 위성 | `emergency/vsrt_img · qpf · basemap` · `server/climate.py` · `_natural_report` · `rust/reports/quick · climate` · `rust/core/natural` | 긴급 · 종합 · 움짤 · 풍수해 · 기후 | 일부 — qpf 수집기는 **경남만 잘라** 둔다(범례 없음, 보고서 그림과 다르다). 나머지는 대신 받기 | `/api/kma/pass?path=/api/typ03/cgi/dfs/nph-qpf_ana_img&…`(`nph-dfs_vsrt_ana2` · `nph-dfs_shrt_ana_5d` · `typ03/cgi/rdr/nph-rdr_cmp1_img` · `typ01/cgi-bin/aws/nph-sfc_obs_img` · `typ01/url/sat_file_data_list.php` · `sat_file_img_down.php`) | 같은 경로 | 바이트 그대로 |
| 적설 | `server/climate.py` · `rust/reports/climate` | 대설 | 일부 — snow 수집기 스냅숏(꼴이 다르다) | `/api/kma/pass?path=/api/typ01/url/kma_snow1.php&sd=day&…` | 같은 경로 | 바이트 그대로 |
| 태풍 목록 · 정보 · 예측 | `server/typhoon.py` · `rust/reports/typhoon · typhoon_brief` | 태풍 | 대신 받기 | `/api/kma/pass?path=/api/typ01/url/typ_lst.php&YY=…` · `typ_data.php` | 같은 경로 | 바이트 그대로 |
| 태풍 진로도 바탕(WMS) | `server/typhoon.py _바탕` · `rust/reports/typhoon` | 태풍 | **없음** — `typgis.kma.go.kr`(apihub 아님) | 없음(열린 물음 1) | `https://typgis.kma.go.kr/typhoon/typhoon/wms?…` | — |
| 날씨누리 특보 · 예비특보 지도 | `nuri_images.py` · `server/jobs.py` · `kma_data_processor`(이미지2) · `rust/reports/alert_img` · `rust/app/local` | 특보 · 기상 | 없음 → **새로 모음** — `nuri` 수집기(10분, 바뀔 때만, 7일) | `GET /api/report-data/nuri?kind=warn|pre` → `url` 로 그림 | `https://www.weather.go.kr/w/wnuri-fct2021/weather/warning.do` → `…/w/repositary/image/{path}` | 목록은 **새 JSON**(`path` · `alt` 는 날씨누리 것 그대로), 그림은 바이트 그대로. **지난 시각도 된다**(직접 길은 지금 것만) |
| 날씨해설(단기 전망) 그림 | `server/climate.py 해설그림` · `rust/reports/climate` | 기상전망 · 상세 기상전망 | 없음 → **새로 모음** — `nuri` 수집기(kind=cmt, stn=159) | `GET /api/report-data/nuri?kind=cmt[&at=]` | `https://www.weather.go.kr/w/special-report/list.do?stn=159&kind=cmt` → `…/wrn_img/fax_wcmt_{tm}_159_{seq}_1.png` | 위와 같다 |
| 하천 수위(홍수통제소) | `server/river.py` · `rust/reports/nature` | 상황판단회의 | **있음** — 서버 `GN_RIVER`(10분, 메모리) | `GET /api/river`(보고서 서버가 이미 `X-GN-Key` 로 쓴다 — `rows[kind=wl]`) | `https://api.hrfco.go.kr/{HRFCO_KEY}/waterlevel/…` | 대시보드 JSON(보고서가 이미 읽는 꼴) |
| 조위(해양조사원) | `rust/reports/tide.rs`(Rust 판 — 파이썬 판은 대시보드가 본문으로 넘긴 줄을 쓴다) | 상황판단회의 '대조기 고조정보' | 일부 → **있음** — 서버 `GN_TIDE`(10분, 메모리, 6곳 · 어제~8일 뒤 10분 예측) | `GET /api/report-data/tide?obsCode=DT_0062&reqDate=YYYYMMDD` | `https://apis.data.go.kr/1192136/surveyTideLevel/GetSurveyTideLevelApiService?serviceKey&type=json&obsCode&reqDate&min=10&numOfRows=144&pageNo=1` | **공공데이터포털과 같은 JSON**(예측 `tdlvHgt` 만) |
| 산사태 위험도(산림청) | `rust/reports/slide.rs` | 회의 · 풍수해(산사태) | 일부 — 서버 `GN_SANSATAI`(10분) `/api/sansatai`(시군 등급) · `/api/sansatai/risk.png?raw=1`(원본) | `GET /api/sansatai` · `/api/sansatai/risk.png` | `https://sansatai.forest.go.kr/…getRealTimeMapView.do` → `…/rest/maps/HAZARD/image.png?viewBounds=…` | 대시보드 JSON · 그림 — 보고서 상자와 같은지 확인 못 함(열린 물음 2) |
| 브이월드 바탕 타일 | `rust/reports/slide.rs` | 산사태 그림 | 없음 | 없음(열린 물음 2) | `https://api.vworld.kr/req/wmts/1.0.0/{VWORLD_KEY}/…` | — |
| 날씨누리 예보 PDF(rpt_wid) | `rust/app/src/notice.rs`(윈도 앱만) | 앱 공지 | 없음 | 없음 — 서버 보고서가 쓰지 않는다(열린 물음 3) | `https://www.weather.go.kr/w/repositary/xml/fct/rpt_wid_…pdf` | — |
| 스방(경남 스마트 방재) | `bangjae_bridge.py` · `emergency/daw_bangjae.py` | 카톡 · 일일 · 긴급(PC) | 없음 — 옮기지 않기로 함(12-04), 내부망 | 없음 | 내부망 `112.100.10.186` | — |
| ASOS 시간자료(공공데이터포털) | `config.py` 상수 `WEATHER_API_BASE_URL` | — | 해당 없음 — 부르는 코드가 없다 | — | — | — |

> [!note] 대신 받기(`/api/kma/pass`)를 계약으로 둔 까닭
> 예보 · 그림 · 태풍 · 적설은 발표 단위로 바뀌고 보고서 한 번에 한두 번 묻는다. 대시보드 쪽 1분 기억 · 동시 3개 · 키 한 곳이면 충분하고,
> 수집기로 미리 받아 두면 아무도 안 보는 그림까지 받게 된다. 지난 시각이 필요하거나(날씨누리) 같은 시각을 여러 번 묻는(정시 관측 기간) 것만 모은다.

## 경로 — 요청 · 응답

### `GET /api/report-data/aws-hourly` — 정시 관측 기간(경남 56지점)

| 인자 | 꼴 | 뜻 |
|---|---|---|
| `from` | `YYYYMMDDHH00`(필수, 정시) | 처음 정시(포함) |
| `to` | `YYYYMMDDHH00`(없으면 지금 정시) | 끝 정시(포함), `from` 뒤 744시간(31일) 안 |
| `stn` | `155,255,…`(60개까지) | 지점 고르기(없으면 56지점 모두) |

```json
{"from": "202612070000", "to": "202612070200", "oldest": "202611050000",
 "rows": [{"stn": "155", "tm": "202612070100", "rn_hr1": 0.0, "rn_day": 0.5, "ta": 3.2,
           "ws": 2.5, "wd": 270.0, "hm": 80.0, "quality": "ok"}]}
```

- 출처 DB `obs_hourly`(rain 수집기, 10분마다 · 6시간 안 빈 정시는 다시 묻는다). `rn_hr1` = 그 정시까지 1시간, `rn_day` = 그날 누적(00시 값 = 전날 총량) —
  기상청 `awsh.php` 의 `RN_HR1` · `RN_DAY` 와 같은 값. `quality`: `ok` · `missing`(기상청이 결측) · `fetch_failed`. 값 없으면 `null`.
- 줄은 시각 · 지점 번호 차례. 대시보드가 그 정시를 아직 안 받았으면 그 줄이 없다(보고서 쪽은 빠진 정시만 pass · 직접 길로).
- `oldest` = 남아 있는 가장 오래된 정시 — 보관은 설정 `retention.obs_days`(밤 정리). 그보다 오래된 것은 pass · 직접 길.
- 직접 길과 꼴이 다르다(전국 텍스트 → 경남 JSON). 같은 꼴이 필요하면 `/api/kma/pass?path=/api/typ01/url/awsh.php&var=RN&tm=…`(바이트 그대로).

### `GET /api/report-data/tide` — 조위 예측(공공데이터포털 꼴)

인자는 공공데이터포털 조위 API 와 같다: `obsCode`(DT_0062 마산 · DT_0029 거제도 · DT_0014 통영 · DT_0016 여수 · DT_0056 · DT_0061) · `reqDate`(`YYYYMMDD`).
`serviceKey` · `type` · `min` · `numOfRows` · `pageNo` 는 받고 버린다(늘 10분 · 하루치) — 보고서 쪽은 **주소 앞부분만 바꾸면** 같은 코드로 읽는다.

```json
{"header": {"resultCode": "00", "resultMsg": "NORMAL_SERVICE"},
 "body": {"items": {"item": [{"obsvtrNm": "마산", "obsrvnDt": "2026-12-07 00:00", "bscTdlvHgt": null, "tdlvHgt": 151.0}]},
          "numOfRows": 144, "pageNo": 1, "totalCount": 144, "type": "json"}}
```

- 출처: 서버 조위 수집(`GN_TIDE`)이 하루 첫 수집 때 받는 지점별 **어제 ~ 8일 뒤 10분 예측**(메모리 사본). 실측 `bscTdlvHgt` 는 `null` — 보고서는 예측으로 센다.
- 503 = 조위 수집이 꺼짐 · 켠 뒤 아직 못 받음, 404 = 그날이 받아 둔 범위 밖, 400 = 모르는 지점 · 날 꼴.

### `GET /api/report-data/nuri` — 날씨누리 그림 목록

| 인자 | 꼴 | 뜻 |
|---|---|---|
| `kind` | `warn`(특보 발효현황) · `pre`(예비특보) · `cmt`(날씨해설 단기 전망, 부산청 159) | 없으면 셋 다(이 차례) |
| `at` | `YYYYMMDDHHMM`(없으면 지금) | 이 시각에 **대시보드가 갖고 있던** 것 |
| `hours` | `0`~`168`(기본 0) | 0 = 종류마다 `at` 이전 가장 새 것 한 장, N = `at` 앞 N시간 안에 받은 것 모두(새것부터) |

```json
{"at": "202612071200",
 "images": [{"kind": "warn", "name": "KTKO50_202612071100_108_109.png", "path": "wrn/img/KTKO50_202612071100_108_109.png",
             "alt": "특보 발효현황", "issued": "202612071100", "at": "202612071105", "bytes": 81234,
             "url": "/api/report-data/nuri/img?name=KTKO50_202612071100_108_109.png"}]}
```

- `path` 는 날씨누리 `…/w/repositary/image/` 아래 경로 그대로(`nuri_images.list_images()` 의 `path` 와 같다), `alt` 는 그 `<img alt>`.
  `issued` = 파일 이름의 발표 시각, `at` = 대시보드가 처음 받은 시각(둘 다 `YYYYMMDDHHMM`).
- 그림 이름이 바뀔 때만 한 장 더 받는다 — 특보가 그대로면 `at` 이 옛 시각인 것이 정상이다. 수집 실패는 collect_log `nuri` · 상태 파일 `kinds.nuri`.

### `GET /api/report-data/nuri/img?name=<파일 이름>` — 그림 그대로

날씨누리에서 받은 바이트 · content-type 그대로(`Cache-Control: private, max-age=86400` — 이름이 같으면 내용도 같다). 이름은 영숫자 `_ . -` 만, 없으면 404.

### 이미 있던 경로(보고서 서버가 쓰는 꼴 그대로)

| 경로 | 꼴 |
|---|---|
| `GET /api/alerts/raw?tm=YYYYMMDDHHMM` | `wrn_now_data` disp=0 원문 행(JSON). 그 시각 수집이 없으면 404 → 직접 길 |
| `GET /api/kma/raw?path=<경로>&q=<raw_key 인자>` | `nph-aws2_min` · `nph-dfs_vsrt_grd` · `sfc_aws_day.php` 원문(30시간). 열쇠 = 인자에서 `authKey` · `disp=0` · `help=0` 빼고 이름순 `k=v&…` |
| `GET /api/kma/pass?path=/api/typ0N/…&<원래 인자>` | apihub-pub `typ01/02/03` 아래 아무것이나, 대시보드 키로. `authKey` 는 버린다. 같은 요청 1분 기억 · 동시 3개 · 실패면 한 번 더. 기상청이 실패하면 `502` + 머리 `X-GN-Kma-Fail: 1`(다시 묻지 말 것), 받지 않는 경로는 400 |
| `GET /api/river` | 하천 수위(보고서 `server/river.py _행고르기` 가 읽는 `rows[kind=wl]`) |
| `GET /api/sansatai` · `/api/sansatai/risk.png` | 산사태 위험도 · 그림 |

## 켜기 · 끄기 · 부담

| 무엇 | 스위치(처방 `run_final`) | 바깥 호출 | 디스크 · 메모리 |
|---|---|---|---|
| `nuri` 수집기(`collect/src/nuri.rs`, 고리 `runner.rs nuri_loop`) | `GN_COLLECT_NURI_BASE=https://www.weather.go.kr`(+ 이미 있는 `GN_COLLECT_ALL=1` · `GN_COLLECT_LIVE=1`). 없으면 돌지 않는다. 기본은 loopback 만, 진짜는 LIVE + 글자 그대로. `GN_COLLECT_SKIP=nuri` 로 뺄 수 있다 | 날씨누리 10분마다 목록 2 + 바뀐 그림만(하루 ~290 + 수십) — 기상청 API허브 한도와 무관, 키 없음. 설정 `intervals` 밖(화면 주기 설정에 없다) | DB `nuri_img` 7일 · 300장까지(장당 수십~수백 KB) |
| `aws-hourly` | 없음(rain 수집기 자료를 읽기만) | 0 | 0 |
| `tide` | `GN_TIDE=1`(이미 켜짐) | 0(이미 받는 예측) | 사본 하나(6지점 × 10일 × 144) |

경로 코드는 `server/src/reportdata.rs`(시험 `reportdata/tests.rs` — 가짜 자료 · loopback 가짜 날씨누리).

## 보고서 쪽이 할 일(이 저장소 밖 — 참고)

1. 자료 길 고르기(서버 길 / 직접 길)는 보고서 프로그램 안 설정. 서버 길이면 위 '서버 길' 칸, 직접 길이면 'KMA 직접 경로' 칸.
2. 서버 길에서 대시보드가 503 · 연결 실패면 지금처럼 잠깐(2분) 직접 길로(키가 있을 때만) — `kma_guard` 규칙 그대로.
3. 날씨누리: `nuri_images.download` · 해설그림 → `GET /api/report-data/nuri` → `url` 로 받기. 과거 시각 보고서(`tm=`)는 `at=tm` 으로 그 시각 지도를 얻는다.
4. 조위(Rust 판 `rust/reports/tide.rs`): 주소 앞부분만 `…/api/report-data/tide?` 로(`obsCode` · `reqDate` 그대로), 머리 `X-GN-Key`.
5. 정시 관측 기간: 긴급보고서 '며칠 강수'처럼 지난 정시 여럿이면 `aws-hourly` 한 번 — 경남 56지점만이므로 전국이 필요하면 pass.

## 열린 물음(사용자 결정 필요)

1. **태풍 진로도 바탕(typgis WMS)** — 기상청 지도 서버라 apihub 가 아니다. 대시보드가 대신 받을지(바탕은 거의 안 바뀌어 보고서 쪽 파일 기억으로도 충분), 지금처럼 직접 둘지.
2. **산사태 그림** — 대시보드 `/api/sansatai/risk.png?raw=1` 의 영역이 보고서 `slide.rs` 의 경남 상자(127.55~129.27°E, 34.47~35.95°N)와 같은지 보지 못했다. 같으면 그대로 쓰고,
   다르면 `report-data` 에 보고서 상자 그림을 더한다. 브이월드 바탕 타일(키 `VWORLD_KEY`)도 대시보드가 대신 받을지.
3. **윈도 앱 공지용 날씨누리 PDF(rpt_wid)** — 앱(PC)만 쓰므로 서버 길에 넣지 않았다.
4. **정시 관측의 원문 꼴** — `aws-hourly` 는 JSON(경남 56지점)이다. 보고서 파서를 바꾸지 않으려면 pass(바이트 그대로, 1분 기억)를 쓰면 되지만 지난 정시마다 기상청 호출이 하나씩 든다.
   `awsh.php` 원문도 보관할지(지금 `kma_raw` 는 30시간 · 셋만)는 디스크와 맞바꿈이라 묻는다.
