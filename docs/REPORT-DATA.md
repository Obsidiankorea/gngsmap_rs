---
title: 보고서 서버가 쓸 자료 — 대시보드가 모으고 내는 것(서버 길 계약)
updated: 2026-12-07
tags: [gn-monitor-rs, 재난상황보고서, 보고서, 수집기, 계약]
---

# 보고서 서버가 쓸 자료 — 대시보드가 모으고 내는 것

재난상황보고서(보고서 서버 `jaenan-weather` · 그 Rust 판 · 윈도 앱)가 바깥에서 받던 자료를 **대시보드(gisang.day, 이 저장소)가 모아 두고
기계 열쇠로 내준다.** 사용자 결정(2026-12-07): 같은 자료는 대시보드 수집기에 기대고, 대시보드가 안 모으던 것은 대시보드가 모은다.
수집기 목록은 [[COLLECTORS]], 수집 고리는 [[COLLECT-ALL]], 켜는 처방은 [[CUTOVER]].

> [!important] 요청 때만(사용자 결정 2026-12-07 밤)
> 대시보드는 보고서를 **만들 때 묻는 것에만** 답한다 — 이 계약 때문에 새로 늘 도는 수집이나 더 긴 보관을 두지 않는다.
> `aws-hourly?format=awsh` · `slide-img` 는 이미 받아 둔 것으로 요청 때 짜고, `vworld-tile` · 메모리 밖 `tide` 는 요청 때 한 번 바깥을 부른다.
> 태풍 진로도 바탕(typgis WMS)은 **보고서 쪽이 직접** 부르고, 날씨누리 예보 PDF(rpt_wid)는 **보고서 쪽이 링크만** 건다(대시보드는 관여하지 않는다).

> [!important] 두 길 — 이 문서는 '서버 길'의 계약이다
> 보고서 엔진은 윈도 실행 파일로도 돌아 **기상청에 직접**(제 키로) 물을 수 있다. 그래서 보고서 쪽 자료 길은 둘이고 프로그램 안에서 고른다:
> ① **서버 길** — 이 대시보드(`http://172.17.0.1:8002` · `https://gisang.day`)에 `X-GN-Key` 로, ② **직접 길** — 아래 표의 'KMA 직접 경로'.
> 응답 꼴은 되도록 직접 길과 같게 했다(기상청 원문 바이트 그대로 · 공공데이터포털과 같은 JSON). 새로 묶은 꼴(JSON)은 표의 '응답 꼴' 칸에 적었다.

## 문(인증)

- 머리 `X-GN-Key: <GN_API_KEY>` — 대시보드 환경변수 `GN_API_KEY` 와 같은 값(운영은 `$D/secret/final.env`). `/api/kma/raw` · `/api/kma/pass` · `/api/alerts/raw` 와
  **같은 문**(`raw::admit` — 받는 곳 local + 기계 열쇠 또는 로그인 쿠키). `GN_API_KEY` 가 비면 기계 열쇠로는 아무도 못 들어온다.
- `GET` 만. 틀린 열쇠 · 없음 → `401`, 다른 방법 → `405`. 대시보드 설정 '받는 곳'이 local 이 아니면 401.
- 오류는 FastAPI 꼴 `{"detail": "까닭"}`. 400 = 인자 꼴이 틀림, 404 = 받아 둔 것이 없음, 503 = 그 수집이 꺼졌거나 아직 받은 것이 없음.
  502 + 머리 `X-GN-Upstream-Fail: 1` = 요청 때 부른 바깥(브이월드 · 조위 API)이 실패 — 같은 요청을 곧바로 되풀이하지 말 것.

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
| 정시 관측(강수 · 기온) | `emergency/rain`(var=RN) · `kma_data_processor`(var=TA · var 없음) · `weather_report_generator` · `rust/core/obs · rain · rtable` | 긴급 · 기상 · 일일 · 카톡 · 3일 기온 | **있음** — rain 수집기 `obs_hourly`(경남 56지점 — 보고서 `aws_stations.json` 과 같은 56) | **원문 꼴**: `GET /api/report-data/aws-hourly?format=awsh&tm=YYYYMMDDHH00[&var=RN\|TA]`(요청 때 짠다 — 아래). 기간 JSON: `aws-hourly`. 전국 · 다른 요소: `/api/kma/pass?path=/api/typ01/url/awsh.php&…` | `typ01/url/awsh.php?var=RN\|TA&tm=YYYYMMDDHH00&help=0` | `format=awsh` 는 **awsh.php 글 꼴**(보고서 파서가 그대로 읽는다, 경남 56지점만), 기본은 JSON, pass 는 바이트 그대로 |
| 일 최고 · 최저기온(3일) | `daily_temp.py` · `kma_data_processor`(17시 오늘 최고) · `rust/reports/temp_table` | 3일 기온표 · 기상 · 기후 | 수집 안 함 — 대신 받기로 충분(한 번에 전 지점 3일) | `/api/kma/pass?path=/api/typ01/url/sfc_aws_day.php&obs=ta_max…` | `typ01/url/sfc_aws_day.php?tm1&tm2&obs=ta_max|ta_min&stn=0&disp=0&help=0` | 바이트 그대로 |
| 단기 육상 · 중기 육상 · 중기 기온 · 파고 · 통보문 | `kma_data_processor` · `kma_cache.py` · `daily_temp` · `server/climate.py` · `rust/core/short · mid · wave · notice` | 기상 · 일일 · 카톡 · 3일 기온 · 기후 · 회의 | 수집 안 함 — 대신 받기로 충분(발표 단위, 보고서 쪽 `kma_cache` 가 발표까지 기억) | `/api/kma/pass?path=/api/typ01/url/fct_afs_dl.php …`(`fct_afs_dl2` · `fct_afs_wl` · `fct_afs_wc` · `fct_afs_do`), 통보문 `path=/api/typ02/openApi/VilageFcstMsgService/getWthrSituation` | 같은 경로 | 바이트 그대로 |
| 특보 지도 그림(API) | `kma_data_processor` · `rust/reports/alert_img · climate`(`nph-wrn7`) | 특보 · 기상 · 기후 | 대신 받기 | `/api/kma/pass?path=/api/typ03/cgi/wrn/nph-wrn7&…` | `typ03/cgi/wrn/nph-wrn7?…` | 그림 바이트 그대로 |
| 분포도 · QPF · 레이더 · 객관분석 · 위성 | `emergency/vsrt_img · qpf · basemap` · `server/climate.py` · `_natural_report` · `rust/reports/quick · climate` · `rust/core/natural` | 긴급 · 종합 · 움짤 · 풍수해 · 기후 | 일부 — qpf 수집기는 **경남만 잘라** 둔다(범례 없음, 보고서 그림과 다르다). 나머지는 대신 받기 | `/api/kma/pass?path=/api/typ03/cgi/dfs/nph-qpf_ana_img&…`(`nph-dfs_vsrt_ana2` · `nph-dfs_shrt_ana_5d` · `typ03/cgi/rdr/nph-rdr_cmp1_img` · `typ01/cgi-bin/aws/nph-sfc_obs_img` · `typ01/url/sat_file_data_list.php` · `sat_file_img_down.php`) | 같은 경로 | 바이트 그대로 |
| 적설 | `server/climate.py` · `rust/reports/climate` | 대설 | 일부 — snow 수집기 스냅숏(꼴이 다르다) | `/api/kma/pass?path=/api/typ01/url/kma_snow1.php&sd=24h&…`(표) · `sd=day`(강설지역 글) | 같은 경로 | 바이트 그대로 |
| 태풍 목록 · 정보 · 예측 | `server/typhoon.py` · `rust/reports/typhoon · typhoon_brief` | 태풍 | 대신 받기 | `/api/kma/pass?path=/api/typ01/url/typ_lst.php&YY=…` · `typ_data.php` | 같은 경로 | 바이트 그대로 |
| 태풍 진로도 바탕(WMS) | `server/typhoon.py _바탕` · `rust/reports/typhoon` | 태풍 | 없음 — `typgis.kma.go.kr`(apihub 아님) | **없음 — 보고서 쪽이 직접 부른다**(사용자 결정 2026-12-07) | `https://typgis.kma.go.kr/typhoon/typhoon/wms?…` | — |
| 날씨누리 특보 · 예비특보 지도 | `nuri_images.py` · `server/jobs.py` · `kma_data_processor`(이미지2) · `rust/reports/alert_img` · `rust/app/local` | 특보 · 기상 | 없음 → **새로 모음** — `nuri` 수집기(10분, 바뀔 때만, 7일) | `GET /api/report-data/nuri?kind=warn|pre` → `url` 로 그림 | `https://www.weather.go.kr/w/wnuri-fct2021/weather/warning.do` → `…/w/repositary/image/{path}` | 목록은 **새 JSON**(`path` · `alt` 는 날씨누리 것 그대로), 그림은 바이트 그대로. **지난 시각도 된다**(직접 길은 지금 것만) |
| 날씨해설(단기 전망) 그림 | `server/climate.py 해설그림` · `rust/reports/climate` | 기상전망 · 상세 기상전망 | 없음 → **새로 모음** — `nuri` 수집기(kind=cmt, stn=159) | `GET /api/report-data/nuri?kind=cmt[&at=]` | `https://www.weather.go.kr/w/special-report/list.do?stn=159&kind=cmt` → `…/wrn_img/fax_wcmt_{tm}_159_{seq}_1.png` | 위와 같다 |
| 하천 수위(홍수통제소) | `server/river.py` · `rust/reports/nature` | 상황판단회의 | **있음** — 서버 `GN_RIVER`(10분, 메모리) | `GET /api/river`(보고서 서버가 이미 `X-GN-Key` 로 쓴다 — `rows[kind=wl]`) | `https://api.hrfco.go.kr/{HRFCO_KEY}/waterlevel/…` | 대시보드 JSON(보고서가 이미 읽는 꼴) |
| 조위(해양조사원) | `rust/reports/tide.rs`(Rust 판 — 파이썬 판은 대시보드가 본문으로 넘긴 줄을 쓴다) | 상황판단회의 '대조기 고조정보' | **있음** — 서버 `GN_TIDE`(10분, 메모리, 6곳 · 어제~8일 뒤 10분 예측) + 그 밖의 날은 **요청 때 한 번** 받아 넘김(오늘 ±400일) | `GET /api/report-data/tide?obsCode=DT_0062&reqDate=YYYYMMDD` | `https://apis.data.go.kr/1192136/surveyTideLevel/GetSurveyTideLevelApiService?serviceKey&type=json&obsCode&reqDate&min=10&numOfRows=144&pageNo=1` | **공공데이터포털과 같은 JSON** — 보고서는 주소 앞부분만 바꾼다 |
| 산사태 위험도(산림청) | `rust/reports/slide.rs` | 회의 · 풍수해(산사태) | **있음** — 서버 `GN_SANSATAI`(10분) 원본 등급 그림(`raw_<anal>.png`, 하루) | 그림: `GET /api/report-data/slide-img?bbox=…&w=…&h=…`(요청 때 그 상자로 다시 뽑는다 — 아래). 시군 등급 JSON: `/api/sansatai` | `https://sansatai.forest.go.kr/…getRealTimeMapView.do` → `…/rest/maps/HAZARD/image.png?viewBounds=…&prjCoordSys={"epsgCode":3857}` | 투명 PNG(산림청 등급 색 그대로, EPSG:3857) |
| 브이월드 바탕 타일 | `rust/reports/slide.rs`(`Satellite` jpeg · `Hybrid` png, z=10) | 산사태 그림 | **요청 때만** — 대시보드 키(`GN_GEOCODE_KEY`)로 받아 메모리 200장 · 1시간 | `GET /api/report-data/vworld-tile?layer=Satellite&z=10&x=<열>&y=<행>` | `https://api.vworld.kr/req/wmts/1.0.0/{VWORLD_KEY}/{layer}/{z}/{y}/{x}.{ext}` | 브이월드 바이트 그대로 |
| 날씨누리 예보 PDF(rpt_wid) | `rust/app/src/notice.rs`(윈도 앱만) | 앱 공지 | 없음 | **없음 — 보고서 쪽은 링크만 건다**(사용자 결정 2026-12-07, 대시보드가 받지 않는다) | `https://www.weather.go.kr/w/repositary/xml/fct/rpt_wid_…pdf` | — |
| 스방(경남 스마트 방재) | `bangjae_bridge.py` · `emergency/daw_bangjae.py` | 카톡 · 일일 · 긴급(PC) | 없음 — 옮기지 않기로 함(12-04), 내부망 | 없음 | 내부망 `112.100.10.186` | — |
| ASOS 시간자료(공공데이터포털) | `config.py` 상수 `WEATHER_API_BASE_URL` | — | 해당 없음 — 부르는 코드가 없다 | — | — | — |

> [!note] 대신 받기(`/api/kma/pass`)를 계약으로 둔 까닭
> 예보 · 그림 · 태풍 · 적설은 발표 단위로 바뀌고 보고서 한 번에 한두 번 묻는다. 대시보드 쪽 1분 기억 · 동시 3개 · 키 한 곳이면 충분하고,
> 수집기로 미리 받아 두면 아무도 안 보는 그림까지 받게 된다. 지난 시각이 필요하거나(날씨누리) 같은 시각을 여러 번 묻는(정시 관측 기간) 것만 모은다.

## 경로 — 요청 · 응답

### `GET /api/report-data/aws-hourly` — 정시 관측(경남 56지점) · JSON 또는 기상청 awsh.php 글 꼴

| 인자 | 꼴 | 뜻 |
|---|---|---|
| `format` | `json`(기본) · `awsh` | `awsh` = 기상청 `awsh.php` 응답 글 꼴(아래) |
| `tm` | `YYYYMMDDHH00` | 한 정시 — **awsh.php 의 `tm` 과 같은 뜻**. `from` · `to` · `tm1` · `tm2` 와 같이 쓰지 않는다 |
| `from` 또는 `tm1` | `YYYYMMDDHH00`(정시) | 기간 처음(포함) |
| `to` 또는 `tm2` | `YYYYMMDDHH00`(없으면 지금 정시) | 기간 끝(포함), 처음 뒤 744시간(31일) 안 |
| `var` | 없음 · `RN` · `TA`(`format=awsh` 만) | awsh.php 의 `var` — 칸 차례가 바뀐다. 그 밖(`WS` · `WD` · `HM` · `PA` …)은 400(저장하지 않음 → pass) |
| `stn` | `155,255,…`(60개까지) · `0` | 지점 고르기(없거나 `0` 이면 56지점 모두) |

`authKey` · `help` 는 받고 버린다. 그래서 보고서 쪽은 `https://apihub-pub.kma.go.kr/api/typ01/url/awsh.php?` 를
`<대시보드>/api/report-data/aws-hourly?format=awsh&` 로 **앞부분만 바꾸면** 나머지 인자(`var` · `tm` · `help` · `authKey`) 그대로 같은 파서로 읽는다.

**`format=awsh` 응답**(`text/plain; charset=euc-kr` — 글은 ASCII 만):

```text
#START7777
# YYMMDDHHMI STN    TA    WD    WS RN_DAY RN_HR1    HM    PA    PS
#        KST  ID     C   deg   m/s     mm     mm     %   hPa   hPa
202612070100   155    3.2  270.0    2.5   12.5    0.5   80.0  -99.0  -99.0
#7777END
```

| `var` | 칸(머리 줄 그대로) | 보고서 파서 |
|---|---|---|
| 없음 | `YYMMDDHHMI STN TA WD WS RN_DAY RN_HR1 HM PA PS` | `rust/core/src/rain.rs rn_day`(p[5]) · `kma_data_processor fetch_rn_day` · 강우/강풍 대조 · `weather_report_generator`(p[5]) |
| `RN` | `YYMMDDHHMI STN RE_SUM RE_QCM RN_DAY RN_DAY_MI RN_HR1` | `emergency/rain.py fetch_rain_snapshot` · `rust/core/src/rtable.rs snapshot`(p[4] · p[6], 7칸 이상) |
| `TA` | `YYMMDDHHMI STN TA HMI AVG QCM MAX MI MIN MI` | `rust/core/src/obs.rs awsh_ta`(앞 두 줄을 무조건 건너뛰고 p[2]) · `_get_kma_weather_data_once`(줄 2 머리, 10칸 DataFrame — **10칸을 넘으면 안 된다**) |

- 앞 세 줄은 늘 `#`(시작 · 머리 · 단위), 끝은 `#7777END`, 줄 끝 `\n`. 시각 칸은 12자리(`YYYYMMDDHHMI`) — 기상청 응답과 같다.
- **결측은 `-99.0` 하나** — 강수 파서는 음수(-9 · -99)를, 기온 파서는 -50 이하를 결측으로 본다. 둘 다 맞는다.
- 줄 차례: 시각 → 지점 번호. 기간이면 정시가 여럿 섞인다(파서는 지점으로 묶으므로 **기간은 시각 칸으로 갈라 읽을 것** — awsh.php 자체는 `tm` 하나만 받는다).
- 분이 00 이 아닌 `tm` → 기상청처럼 **머리줄만(0행)** 200. 대시보드에 그 정시가 하나도 없으면 **404**(보고서는 pass · 직접 길로).
  기간에서 일부 정시만 없으면 200 + 머리 `X-GN-Missing: YYYYMMDDHH00,…`(앞 48개) · `X-GN-Missing-Count: N`.

> [!warning] 알고 두는 차이(원문 바이트와 같지 않다)
> - **경남 56지점만**(rain 수집기가 받는 것) — 전국이 필요하면 `/api/kma/pass?path=/api/typ01/url/awsh.php&…`.
> - 대시보드가 저장하지 않는 칸은 늘 `-99.0`: `PA` · `PS` · `RE_SUM` · `RE_QCM` · `RN_DAY_MI` · `HMI` · `AVG` · `QCM` · `MAX` · `MIN` · `MI`(보고서 파서는 이 칸을 읽지 않는다).
>   `WD` · `WS` · `HM` 은 오래된 정시에 비어 있을 수 있다(나중에 채우는 칸 — 그때도 `-99.0`).
> - 그 정시에 값이 하나도 없는 지점은 줄을 내지 않는다(기상청이 그 지점을 안 줬는지 · 모두 결측으로 줬는지 가리지 못한다 — 파서에는 둘 다 '값 없음').
> - 머리 · 단위 줄의 칸 이름은 보고서 코드 주석 · 개발 기록에서 옮겼다(실제 응답 바이트와 견주지 못했다 — 파서는 머리 글을 읽지 않는다). 숫자는 소수 한 자리, 칸은 오른쪽 맞춤 공백.
> - 기상청은 정시 직후 몇 분 0행을 준다. 대시보드는 그 정시를 아직 못 받았으면 404 — 보고서 파서에는 둘 다 '자료 없음'(앞 정시로 폴백)이다.

**`format=json`(기본)**:

```json
{"from": "202612070000", "to": "202612070200", "oldest": "202611050000",
 "rows": [{"stn": "155", "tm": "202612070100", "rn_hr1": 0.0, "rn_day": 0.5, "ta": 3.2,
           "ws": 2.5, "wd": 270.0, "hm": 80.0, "quality": "ok"}]}
```

- 출처 DB `obs_hourly`(rain 수집기, 10분마다 · 6시간 안 빈 정시는 다시 묻는다). `rn_hr1` = 그 정시까지 1시간, `rn_day` = 그날 누적(00시 값 = 전날 총량) —
  기상청 `awsh.php` 의 `RN_HR1` · `RN_DAY` 와 같은 값. `quality`: `ok` · `missing`(기상청이 결측) · `fetch_failed`. 값 없으면 `null`.
- 줄은 시각 · 지점 번호 차례. 대시보드가 그 정시를 아직 안 받았으면 그 줄이 없다(보고서 쪽은 빠진 정시만 pass · 직접 길로).
- `oldest` = 남아 있는 가장 오래된 정시 — 보관은 설정 `retention.obs_days`(밤 정리, 이 계약으로 늘리지 않는다). 그보다 오래된 것은 pass · 직접 길.

### `GET /api/report-data/tide` — 조위(공공데이터포털 꼴)

인자는 공공데이터포털 조위 API 와 같다: `obsCode`(DT_0062 마산 · DT_0029 거제도 · DT_0014 통영 · DT_0016 여수 · DT_0056 · DT_0061) · `reqDate`(`YYYYMMDD`).
`serviceKey` · `type` · `numOfRows` · `pageNo` 는 받고 버린다, `min` 은 없거나 `10` 만(그 밖은 400). 보고서 `rust/reports/src/tide.rs` 는
`https://apis.data.go.kr/1192136/surveyTideLevel/GetSurveyTideLevelApiService?serviceKey={DATA_GO_KR_KEY}&type=json` 를
`<대시보드>/api/report-data/tide?serviceKey=x&type=json` 로 **앞부분만 바꾸면** 된다(머리 `X-GN-Key`).

```json
{"header": {"resultCode": "00", "resultMsg": "NORMAL_SERVICE"},
 "body": {"items": {"item": [{"obsvtrNm": "마산", "obsrvnDt": "2026-12-07 00:00", "bscTdlvHgt": null, "tdlvHgt": 151.0}]},
          "numOfRows": 144, "pageNo": 1, "totalCount": 144, "type": "json"}}
```

- 보고서가 읽는 것(모두 맞춘다): `header.resultCode` 가 `"00"`(또는 `"0"`), `body.items.item[].obsrvnDt` 가 `%Y-%m-%d %H:%M`, `tdlvHgt` 가 숫자(아니면 그 점을 버린다).
  보고서가 묻는 것: 네 지점(DT_0062 · DT_0029 · DT_0014 · DT_0016) × 기준일 · 다음 날 — 넷 다 대시보드 조위 지점에 있다.
- 출처 ① 서버 조위 수집(`GN_TIDE`)이 하루 첫 수집 때 받는 지점별 **어제 ~ 8일 뒤 10분 예측**(메모리 사본) — 실측 `bscTdlvHgt` 는 `null`.
  ② 그 밖의 날(지난 보고서 등) · 아직 못 받은 때는 **요청 때 한 번** 대시보드 키로 같은 API 를 불러 넘긴다(저장 안 함, 실측 `bscTdlvHgt` 도 받은 그대로).
- 범위: **오늘 ± 400일**. 그 밖은 404(`detail` 에 범위를 적는다). 요청 때 부른 API 가 실패하면 502 + `X-GN-Upstream-Fail: 1`(키는 글에 넣지 않는다).
- 503 = 조위 수집이 꺼짐(`GN_TIDE`), 400 = 모르는 지점 · 날 꼴 · `min` ≠ 10.

### `GET /api/report-data/slide-img` — 산사태 위험도 그림(받아 둔 등급 → 그 상자)

| 인자 | 꼴 | 뜻 |
|---|---|---|
| `bbox` | `왼,아래,오른,위` | 그릴 상자. `srs=4326`(기본)이면 경도 · 위도, `srs=3857` 이면 웹 메르카토르 미터 |
| `w` · `h` | 1~4096(w×h ≤ 8M) | 그림 크기(픽셀) |
| `g` | `1,2,3`(1~5, 쉼표) | 그릴 등급 — `/api/sansatai/risk.png` 의 `g` 와 같다. 없으면 1~5 모두 |
| `srs` | `4326` · `3857` | `bbox` 의 좌표계 |
| `anal` | `YYYYMMDDHH` | 산림청 분석 시각(없으면 가장 새 것). 응답 머리 `x-anal` 에 쓴 분석 시각 |

- 그림은 **웹 메르카토르(EPSG:3857)** — 보고서 `slide.rs` 가 산림청 iServer `HAZARD/image.png?viewBounds=…&prjCoordSys={"epsgCode":3857}` 로 받던 것과 같은 투영.
  픽셀 가운데의 경위도에 가장 가까운 저장 등급 픽셀을 찍는다(최근접). 색은 산림청 등급 색 그대로(1 `255,0,0` · 2 `255,201,0` · 3 `182,255,142` · 4 `48,194,255` · 5 `0,0,255`, 알파 255),
  **고르지 않은 등급 · 산림 아님은 투명**(알파 0) — 보고서의 등급 세기(알파 128 이상 · 색 ±24)가 그대로 맞는다.
- 출처: 산사태 수집(`GN_SANSATAI`, 10분)이 분석마다 받아 두는 원본 등급 그림 `cache/sansatai/raw_<anal>.png`(EPSG:4326, 경도 127.32~129.73 · 위도 34.30~36.11, 0.001°, **하루 보관**).
  새로 받거나 오래 두지 않는다 — 요청 때 그 그림에서 뽑는다(마지막으로 푼 등급 하나만 메모리에).
- **저장 격자가 상자를 다 덮지 못하면 404**(`detail`: "요청 범위(…)가 저장된 산림청 등급 격자(…) 밖으로 나간다 — 그리지 않는다"). 없는 픽셀을 지어내지 않는다.
  그 분석의 원본이 없으면(하루 지남) 404, 산사태 수집이 꺼져 있으면 503.
- 보고서 상자 그대로: `slide.rs` 는 z=10 픽셀로 경남 상자(127.55~129.27°E, 34.47~35.95°N)를 내림 · 올림해 **1253×1320** 을 받는다. 같은 그림을 얻으려면
  `bbox=14198789.500,4091979.872,14390340.693,4293773.627&srs=3857&w=1253&h=1320`(보고서가 이미 셈하는 `vb` 미터 · `mw` · `mh` 를 그대로 넣으면 된다).
  `bbox=127.55,34.47,129.27,35.95` 처럼 경위도로 주면 그 모서리 그대로(1픽셀 안쪽 차이).

### `GET /api/report-data/vworld-tile` — 브이월드 바탕 타일(요청 때만)

| 인자 | 꼴 | 뜻 |
|---|---|---|
| `layer` | `Base` · `white` · `midnight` · `Hybrid` · `Satellite`(글자 그대로) | 브이월드 WMTS 층. 확장자는 층이 정한다 — `Satellite` 는 jpeg, 나머지 png |
| `z` | 0~19 | 확대 |
| `x` | 0 ~ 2^z−1 | **열**(TileCol) |
| `y` | 0 ~ 2^z−1 | **행**(TileRow) |

- 대시보드가 `https://api.vworld.kr/req/wmts/1.0.0/{키}/{layer}/{z}/{y}/{x}.{ext}` 를 부른다 — 보고서 `slide.rs` 의 `{VWORLD}/{layer}/{Z}/{ty}/{tx}.{ext}` 와 같은 주소 꼴
  (주소는 **행 · 열** 차례, 이 경로 인자는 `x` = 열 · `y` = 행 — 보고서의 `tx` → `x`, `ty` → `y`). 보고서가 쓰는 층은 `Satellite`(jpeg) · `Hybrid`(png), z=10.
- 키는 대시보드의 브이월드 키 `GN_GEOCODE_KEY`(지오코더와 같은 키). 키는 로그 · 오류 글에 넣지 않는다.
- 응답: 브이월드 바이트 · `content-type`(`image/png` · `image/jpeg`) 그대로, `Cache-Control: private, max-age=3600`, 머리 `x-gn-cache: hit|miss`.
- 메모리 기억 200장 · 1시간(꽉 차면 가장 오래된 것부터), 동시 바깥 요청 4개. 디스크에 두지 않는다.
- 브이월드가 실패하거나 그림이 아닌 것(키 오류 글 등)을 주면 502 + `X-GN-Upstream-Fail: 1`(브이월드 글은 넘기지 않는다). 길이 꺼져 있으면 503.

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
| `GET /api/kma/pass?path=/api/typ0N/…&<원래 인자>` | apihub-pub `typ01/02/03` 아래 아무것이나, 대시보드 키로. `authKey` 는 버린다. 같은 요청 1분 기억 · 동시 3개 · 실패면 한 번 더. **예보**(`fct_afs_*` · `VilageFcstMsgService` · `MidFcstInfoService` · `VilageFcstInfoService`)는 다음 발표 + 12분까지 같은 답을 주고(`GN_STATE/kma_keep.sqlite`, 다시 떠도 남는다), 7일 안에 물은 주소는 발표가 지나면 스스로 다시 받아 둔다. **특보**(`wrn_*`)는 3분 · 36시간 안에 물은 주소는 3분마다 다시 받아 둔다(`server/src/raw/keep.rs`, 2026-12-14 · 기간 늘림 2026-12-15). 기상청이 실패하면 `502` + 머리 `X-GN-Kma-Fail: 1`(다시 묻지 말 것), 받지 않는 경로는 400. **기한이 지났는데 다시 받지 못한 답**(2026-12-27)에는 실제로 받은 때를 머리 `X-GN-Got-At: 2026-12-26T18:40`(한국 시각)으로 붙인다. 요청에 `X-GN-Strict: 1` 이 있으면 기한 지난 특보는 주지 않고 502 로 답한다(지난 시각을 물은 특보는 답이 바뀌지 않으니 준다) — 이 머리가 없는 옛 앱에는 전처럼 준다 |
| `GET /api/river` | 하천 수위(보고서 `server/river.py _행고르기` 가 읽는 `rows[kind=wl]`) |
| `GET /api/sansatai` · `/api/sansatai/risk.png` | 산사태 위험도 · 그림 |

## 켜기 · 끄기 · 부담

| 무엇 | 스위치(처방 `run_final`) | 바깥 호출 | 디스크 · 메모리 |
|---|---|---|---|
| `nuri` 수집기(`collect/src/nuri.rs`, 고리 `runner.rs nuri_loop`) | `GN_COLLECT_NURI_BASE=https://www.weather.go.kr`(+ 이미 있는 `GN_COLLECT_ALL=1` · `GN_COLLECT_LIVE=1`). 없으면 돌지 않는다. 기본은 loopback 만, 진짜는 LIVE + 글자 그대로. `GN_COLLECT_SKIP=nuri` 로 뺄 수 있다 | 날씨누리 10분마다 목록 2 + 바뀐 그림만(하루 ~290 + 수십) — 기상청 API허브 한도와 무관, 키 없음. 설정 `intervals` 밖(화면 주기 설정에 없다) | DB `nuri_img` 7일 · 300장까지(장당 수십~수백 KB) |
| `aws-hourly`(JSON · `format=awsh`) | 없음(rain 수집기 자료를 읽기만, 글은 요청 때 짠다) | 0 | 0 |
| `tide` | `GN_TIDE=1`(이미 켜짐) | 메모리 안 날 0. 그 밖의 날은 요청 하나에 조위 API 한 번(대시보드 키 `GN_TIDE_KEY`) | 사본 하나(6지점 × 10일 × 144), 요청 때 받은 것은 두지 않는다 |
| `slide-img` | `GN_SANSATAI=1`(이미 켜짐) | 0(이미 받는 원본 등급 그림) | 마지막으로 푼 등급 하나(2410×1810 바이트) |
| `vworld-tile`(`server/src/reportdata/vworld.rs`) | **새로** `GN_VWORLD_TILE_URL=https://api.vworld.kr/req/wmts/1.0.0` + `GN_VWORLD_TILE_LIVE=1`(키는 이미 있는 `GN_GEOCODE_KEY`). 없으면 503. 기본은 loopback 만, 진짜는 LIVE + 글자 그대로(지오코더와 같은 문). `cutover::tests::final_recipe_switches_parse` 가 본다 | 요청 때만 — 기억에 없는 타일 하나에 브이월드 한 번(보고서 산사태 그림 하나 = 위성 · 지명 z=10 타일 수십 장) | 메모리 200장 · 1시간 |

경로 코드는 `server/src/reportdata.rs` 와 `reportdata/{awsh,slide,vworld}.rs`(시험 `reportdata/tests.rs` · 각 파일 안 — 가짜 자료 · loopback 가짜 날씨누리 · 조위 · 브이월드,
awsh 글은 보고서 파서를 옮겨 적은 읽기로 되읽는다).

## 보고서 쪽이 할 일(이 저장소 밖 — 참고)

1. 자료 길 고르기(서버 길 / 직접 길)는 보고서 프로그램 안 설정. 서버 길이면 위 '서버 길' 칸, 직접 길이면 'KMA 직접 경로' 칸.
2. 서버 길에서 대시보드가 503 · 연결 실패면 지금처럼 잠깐(2분) 직접 길로(키가 있을 때만) — `kma_guard` 규칙 그대로. 502 + `X-GN-Upstream-Fail` 도 같은 요청을 되풀이하지 말 것.
3. 날씨누리: `nuri_images.download` · 해설그림 → `GET /api/report-data/nuri` → `url` 로 받기. 과거 시각 보고서(`tm=`)는 `at=tm` 으로 그 시각 지도를 얻는다.
4. 조위(Rust 판 `rust/reports/tide.rs`): `URL` 앞부분만 `<대시보드>/api/report-data/tide?serviceKey=x&type=json` 로(나머지 인자 그대로), 머리 `X-GN-Key`.
5. 정시 관측(`awsh.php` 부르는 곳 — `emergency/rain.py` · `kma_data_processor`(TA · 강수 · 대조) · `weather_report_generator` · `rust/core/{obs,rain,rtable}.rs`):
   `https://apihub-pub.kma.go.kr/api/typ01/url/awsh.php?` → `<대시보드>/api/report-data/aws-hourly?format=awsh&`. 경남 56지점 밖이 필요한 곳이면 pass.
   404 면 그 정시를 대시보드가 갖고 있지 않다 → pass · 직접 길.
6. 산사태(`rust/reports/src/slide.rs`): 위험도 그림 `hz_url` → `<대시보드>/api/report-data/slide-img?srs=3857&bbox={bl},{bb},{br},{bt}&w={mw}&h={mh}`(산림청 분석 시각은 `x-anal` 머리 —
   `getRealTimeMapView.do` 의 `anlssDtm` 대신). 바탕 `tiles()` 의 `{VWORLD}/{layer}/{Z}/{ty}/{tx}.{ext}` → `<대시보드>/api/report-data/vworld-tile?layer={layer}&z={Z}&x={tx}&y={ty}`.
7. 태풍 진로도 바탕(typgis WMS)은 지금처럼 보고서가 직접, 날씨누리 예보 PDF(rpt_wid)는 링크만 — 서버 길이 없다.

## 열린 물음

1. **산사태 분석 시각** — 보고서는 지금 `getRealTimeMapView.do` 의 `anlssDtm`('YYYY-MM-DD HH:MM:SS')을 제목에 쓴다. 서버 길이면 `slide-img` 의 `x-anal`(`YYYYMMDDHH`)뿐이다.
   `/api/sansatai` 의 `risk.anal` 도 같은 값 — 분 · 초까지 필요하면 말해 달라.
2. **awsh 머리 줄 글자** — 실제 apihub 응답 바이트와 견주지 못했다(이 판은 바깥을 부르지 않는다). 파서는 머리 글을 읽지 않으므로 지금은 문제 없지만, 보고서 쪽에서
   `help=1` 꼴 · 다른 `var`(WS 등)가 필요해지면 pass 로 가야 한다.
3. **조위 요청 때 받기 범위(오늘 ± 400일)** — 공공데이터포털이 실제로 주는 범위보다 넓거나 좁을 수 있다. 밖이면 404 로 범위를 알린다.
