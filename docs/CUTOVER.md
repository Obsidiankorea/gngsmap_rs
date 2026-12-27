---
title: 최종 갈아타기 — 파이썬 판을 끄고 Rust 판 혼자
updated: 2026-12-27
tags: [gn-monitor-rs, rust, 갈아타기, 배포, 언레이드, 되돌리기]
---

# 최종 갈아타기 — 파이썬 판(gn-monitor)을 끄고 Rust 판(gn-monitor-rs) 혼자

Rust 판이 **파이썬 판 없이**(`GN_NO_PYTHON=1`) 수집 · 저장 · 표출을 다 한다. 넘길 곳이 없으므로 옮기지 않은 것은 정한 답 · 404 · 501 · 503 이다 —
무엇이 남았는지는 [[PORTING-DONE]](갈아탈 때의 목록), 경로별 답은 [[PORTING]] '파이썬 판 없이', 수집 고리는 [[COLLECT-ALL]].

> [!done] 2026-12-06 갈아탔다 — 운영은 이 처방(표지 `$D/final.on`)으로 돈다. 아래 0 · 3 은 그때의 차례, 4 · 5 는 지금도 쓴다.
> 저장소를 monitoring-rs 에서 gn-monitor-rs 로 옮긴 차례는 [[MIGRATE-REPO]].

> [!tip] 새 판이 이상해 급히 되돌릴 때는 [[#5. 되돌리기]] 의 두 줄

> [!warning] 사람이 한다
> 이 문서와 `deploy/unraid/final-cutover.sh` 는 **apply 를 치기 전에는 아무것도 띄우거나 끄지 않는다**. 운영 DB 에 쓰고(수집 · 밤 정리 · 계정),
> 진짜 기상청 · 공공 API · 보고서 서버 · 텔레그램을 부른다.

## 0. 갈아타기 전에 정할 것 · 있어야 할 것

1. **남은 것** — [[PORTING-DONE]] 목록의 '남음'이 받아들일 만한가(12-06: 다른 갈래 — 지도 · 격자 · 사례 · AI · 문서 — 가 옮기는 중인 11개).
   받아들이지 못하면 그 갈래가 합쳐질 때까지 기다린다.
2. **DB 만들기 · 고치기** — Rust 는 아직 표를 만들거나 고치지 않는다(다른 갈래). 운영 DB 는 마지막 파이썬 판이 만든 것이라 그대로 된다.
3. **main 에 합친 판**이 언레이드 이미지로 있다 — `bash /mnt/user/appdata/gn-monitor-rs/repo/deploy/unraid/deploy.sh`(읽기 전용 Rust 로 먼저 떠 있어도 된다).
4. **키 · 주소 파일** `$D/secret/final.env`(아래) — root 600.
5. **위키** 폴더(`/mnt/user/appdata/hermes-agent/knowledge/재난`)를 사용자 65534 가 읽을 수 있다(`ls -ld` 에서 다른 사람 r · x).
6. 사람이 볼 수 있는 때 — 발표 · 관제가 없는 낮. 보고서를 기다리는 요청이 있으면 apply 가 끝날 때까지(최대 20분) 기다린다.

## 1. 키 · 주소 파일 — `$D/secret/final.env`

`D=/mnt/user/appdata/gn-monitor-rs`. 한 줄에 `이름=값`(따옴표 없이). 값은 파이썬 판 키 파일(`/mnt/user/appdata/gn-monitor/config/api_keys.txt`)의 같은 뜻 줄에서
**사람이** 옮겨 적는다 — 스크립트 · 에이전트는 키 파일을 읽지 않는다. `mkdir -p $D/secret && chmod 700 $D/secret && touch $D/secret/final.env && chmod 600 $D/secret/final.env`.

| final.env 이름 | 파이썬 판 키 이름 | 꼭? |
|---|---|---|
| `GN_COLLECT_KMA_KEY` · `GN_KMA_PASS_KEY` | `ORG_API_KEY`(같은 값 둘) | 꼭 |
| `GN_TIDE_KEY` | `DATA_GO_KR_KEY` | 꼭 |
| `GN_RIVER_KEY` | `HRFCO_KEY` | 꼭 |
| `GN_ITS_KEY` | `ITS_KEY` | 꼭 |
| `GN_GEOCODE_KEY` | `VWORLD_KEY` | 꼭 |
| `GN_SAFETY_FCST_KEY` · `GN_SAFETY_PRED_KEY` · `GN_SAFETY_RES_KEY` | `SD_SLIDE_FCST_KEY` · `SD_SLIDE_PRED_KEY` · `SD_RESERVOIR_KEY` | 하나 이상 |
| `GN_SAFETY_FLOOD_KEY` | `SD_FLOODMAP_KEY` | 있으면(침수흔적도 — 없으면 낡은 파일 그대로) |
| `GN_REPORT_URL` · `GN_RHWP_REPORT_URL` | `JAENAN_URL`(같은 값 둘 — 없으면 파이썬 판 기본 `http://100.106.116.92:8765`) | 꼭 |
| `GN_REPORT_TOKEN` | `JAENAN_TOKEN` | 꼭 |
| `GN_TG_TOKEN` · `GN_TG_CHAT` | `TELEGRAM_BOT_TOKEN` · `TELEGRAM_CHAT_ID` | 꼭(AI 알림 · 하천 알림 · 보고서 보내기) |
| `GN_PC_REPORT_KEY` | (새 값 — 행망 PC api_keys.txt 의 같은 이름 줄과 같게) | 있으면(행망 PC 자가 점검 보고 `POST /api/pc/report` 받기 — 없으면 보고를 모두 401) |
| `GN_API_KEY` | `GN_API_KEY`(기계 열쇠 — 보고서 서버 · Hermes 가 `X-GN-Key`) | 꼭 |
| `GN_LAW_OC` | `LAW_OC` | 있으면(법령 감시) |
| `GN_SANSATAI_ID` · `GN_SANSATAI_PW` | `SANSATAI_ID` · `SANSATAI_PW` | 있으면(둘 다 — 없으면 공개 위험도만) |
| `DISABLE_SSL_VERIFICATION` | 같은 이름(파이썬 판 컨테이너 환경 · 키 파일) | 파이썬 판과 같은 값 |

스위치 · 진짜 주소(`GN_NO_PYTHON` · `GN_WRITE` · `GN_*_LIVE` · `GN_*_URL` …)는 **넣지 않는다** — 처방(아래 2)이 정한다. `check` 가 이름만 세고(값은 보지 않는다) 넣어선 안 될 이름을 막는다.

> [!note] `--env-file` 의 값은 `docker inspect gn-monitor-rs` 에 보인다 — 도커를 쓸 수 있는 사람은 키를 볼 수 있다(파이썬 판의 키 파일 붙이기와 같은 범위).

### 1-2. 설정 화면에서 바꾸기 — `$D/keys/`

보통은 이 파일을 고치지 않고 **대시보드 설정 › 시스템 › API 키**의 [저장]으로 바꾼다(관리자, gisang.day 에서 — 서버 자료를 받아 보는 PC 화면에서는 저장되지 않는다).

- 저장한 값은 `$D/keys/keys.txt`(폴더 700 · 파일 600, 컨테이너 사용자 65534)에 `화면 이름=값` 으로 남고 **final.env 를 이긴다**(처방의 `GN_KEYS_WIN=1` · `GN_KEYS_FILE=/keys/keys.txt`). 저장하면 서버가 스스로 끝나고 도커가 다시 띄워 10초쯤 뒤부터 새 값으로 돈다. 만들고 있는 보고서가 있으면 끝난 뒤에(20분까지).
- [지우기] = 화면 값을 없애 final.env 값으로 돌아가기. final.env 에 돌아갈 값이 없는 꼭 필요한 키는 지워지지 않는다.
- **기상청 키는 주소도 같이 정해진다** — 저장할 때 새 키로 두 주소(기관용 `apihub-pub` · 일반 `apihub`)에 특보 자료를 한 번씩 물어 받아 주는 쪽을 `ORG_API_BASE` 줄에 적는다. 둘 다 거부하면 저장하지 않고, 둘 다 닿지 않으면 쓰던 주소로 저장하고 알린다. 이 주소는 화면에서 넣은 기상청 키가 쓰일 때만 `$D/kma_host` 를 이긴다.
- 꼴이 틀린 값은 저장되지 않는다. 그래도 화면 값 때문에 못 뜨면 그 값을 빼고(`keys.txt.skip`) final.env 값으로 뜨고, 화면의 그 키 줄에 까닭이 보인다. 까닭 없이 세 번 이어 죽어도(`keys.txt.boot`) 화면 값을 모두 빼고 켜 본다.
- 앞 판(이미지 이름표 `gn.keys-win=1` 이 없는 것)으로 되돌리면 처방이 이 폴더를 붙이지 않는다 — final.env 키로 뜬다. 파일은 그대로 있어 새 판이 오면 다시 쓰인다.
- 화면을 못 쓸 때: `bash $D/repo/deploy/unraid/set-kma-key.sh` — 기상청 키를 final.env 에 넣고, 이겨 버릴 `keys.txt` 의 기상청 줄을 지우고, 다시 올린다.
- 모두 손으로 물리려면 `rm $D/keys/keys.txt*` 뒤 `docker restart gn-monitor-rs`.

## 2. 단 하나의 docker run 처방(Python-free Rust 컨테이너)

`final-cutover.sh` 의 `run_final` 이 원본이다(apply 와, 갈아탄 뒤의 deploy.sh · 1분 갱신 updater.sh 가 모두 이것을 쓴다 — 표지 `$D/final.on`). 기상청 주소는 계정에 따라 고른다 — 일반 계정 `apihub`(기본, 2026-12-28), 기관 계정이면 `echo apihub-pub > $D/kma_host` 뒤 deploy.sh. 키와 주소가 어긋나면 기상청이 받아 주지 않는다. 이름표 `gn.kma-hosts=2` 가 없는 앞 판에는 늘 `apihub-pub` 을 준다. 키 폴더(`-v $D/keys:/keys` 와 `GN_KEYS_*`)는 이름표 `gn.keys-win=1` 이 있는 판에만 붙는다(1-2).
풀어 쓰면:

```sh
docker run -d --name gn-monitor-rs --restart always --memory 1g -p 8002:8002 \
  --user 65534:65534 \
  --add-host host.docker.internal:host-gateway \
  --env-file /mnt/user/appdata/gn-monitor-rs/secret/final.env \
  -e TZ=Asia/Seoul -e GN_STATE=/state -e GN_BIND=0.0.0.0:8002 -e GN_UPSTREAM=http://127.0.0.1:9 \
  -e GN_NO_PYTHON=1 -e GN_WRITE=1 -e GN_AI_WIKI=1 \
  -e GN_COLLECT_ALL=1 -e GN_COLLECT_LIVE=1 -e GN_COLLECT_KMA_BASE=https://apihub.kma.go.kr \
  -e GN_COLLECT_NURI_BASE=https://www.weather.go.kr \
  -e GN_KMA_PASS=1 -e GN_KMA_PASS_LIVE=1 -e GN_KMA_PASS_URL=https://apihub.kma.go.kr \
  -e GN_TIDE=1 -e GN_TIDE_LIVE=1 -e GN_TIDE_URL=https://apis.data.go.kr/1192136/surveyTideLevel/GetSurveyTideLevelApiService \
  -e GN_RIVER=1 -e GN_RIVER_LIVE=1 -e GN_RIVER_URL=https://api.hrfco.go.kr -e GN_RIVER_CUTOVER=1 -e GN_RIVER_ALERT=1 \
  -e GN_ITS=1 -e GN_ITS_LIVE=1 -e GN_ITS_URL=https://openapi.its.go.kr:9443/disasterInfo -e GN_ITS_CUTOVER=1 \
  -e GN_SAFETY=1 -e GN_SAFETY_LIVE=1 -e GN_SAFETY_URL=https://www.safetydata.go.kr/V2/api/ -e GN_SAFETY_CUTOVER=1 \
  -e GN_GEOCODE=1 -e GN_GEOCODE_LIVE=1 -e GN_GEOCODE_URL=https://api.vworld.kr/req/address \
  -e GN_VWORLD_TILE_LIVE=1 -e GN_VWORLD_TILE_URL=https://api.vworld.kr/req/wmts/1.0.0 \
  -e GN_REPORTS=1 -e GN_REPORTS_TICK=1 -e GN_REPORT_LIVE=1 -e GN_PUBLIC_URL=https://gisang.day \
  -e GN_TG_LIVE=1 -e GN_TG_API=https://api.telegram.org \
  -e GN_AIWATCH=1 \
  -e GN_LAW=1 -e GN_LAW_LIVE=1 -e GN_LAW_URL=https://www.law.go.kr/DRF/lawSearch.do \
  -e GN_RHWP=1 -e GN_RHWP_LIVE=1 -e GN_RHWP_URL=https://api.github.com/repos/edwardkim/rhwp/releases/latest \
  -e GN_SANSATAI=1 -e GN_SANSATAI_LIVE=1 -e GN_SANSATAI_URL=https://sansatai.forest.go.kr \
  -v /mnt/user/appdata/gn-monitor/state:/state \
  -v /mnt/user/appdata/hermes-agent/knowledge/재난:/wiki:ro -e GN_WIKI=/wiki -e GN_WIKI_DEFAULT=/root/obsidian/재난 \
  -v /mnt/user/appdata/gn-monitor/terrain:/terrain:ro -e GN_TERRAIN=/terrain \
  -v /mnt/user/appdata/gn-monitor-rs/keys:/keys -e GN_KEYS_FILE=/keys/keys.txt -e GN_KEYS_WIN=1 \
  gn-monitor-rs:latest
```

- `--user 65534:65534` 는 이미지 USER 와 같다 — state 주인은 apply 3 이 맞춘다. state 는 **쓰기**(`:ro` 아님), 위키 · 지형은 읽기 전용.
  `--env-file` 에는 키 · 보고서 서버 주소 · 기계 열쇠만. `GN_TERRAIN` 은 지형 갈래가 쓴다(지금 판은 읽지 않는다 — 붙여 두어도 해가 없다).
- 이미지가 정하는 것: `GN_STATIC=/srv/static`(화면 파일) · `GN_LAW_WATCH=/srv/law_watch.json`(법령 감시 목록 — `server/data/law_watch.json`) · `HEALTHCHECK gn-server healthcheck` · `USER 65534`.
- 보고서 서버 · 텔레그램의 진짜 주소는 12-06 에 연 길이다(`GN_REPORT_LIVE` · 보고서 창의 `GN_TG_LIVE` — [[PORTING-DONE]] '고친 것').
- 꺼 둔 것: `GN_REPLY_PHOTO`(파이썬 판 없이는 필요 없다) · `GN_AI_REPORT_FRESH`(같다).

## 3. 차례 — `final-cutover.sh`

```sh
S=/mnt/user/appdata/gn-monitor-rs/repo/deploy/unraid/final-cutover.sh
bash $S check      # 읽기만. '막는 것 없음' 이 나올 때까지 고친다
bash $S apply      # '갈아타기' 를 쳐야 간다
bash $S status
```

`apply` 가 하는 일(차례대로 — 하나라도 실패하면 멈춘다):

1. `check` 를 다시 돈다. 표지(`$D/final.on`)가 이미 있으면 멈춘다.
2. 기록 `$D/final/prev.env`(앞의 Rust 이미지 · 파이썬 판이 떠 있었나 · 바꾼 것 표시).
3. 파이썬 판: 보고서를 기다리는 요청이 0 이 될 때까지(최대 20분) → `docker update --restart no gn-monitor` → `docker stop gn-monitor`(**지우지 않는다**) →
   예약 작업 `/boot/config/plugins/dynamix/gn-monitor.cron` 을 `$D/final/` 로 치우고 `update_cron`.
4. DB 사본 `$D/final/backup-<시각>/`(gnweather.db · -wal · -shm — 파이썬 판을 멈춘 뒤라 한 벌로 맞다).
5. `chown -R 65534:65534 /mnt/user/appdata/gn-monitor/state`(되돌린 파이썬 판은 root 라 그대로 쓴다).
6. 앞의 Rust(읽기 전용 · 넘기기)를 `gn-monitor-rs-prev` 로 이름을 바꿔 멈춰 둔다.
7. 표지 `$D/final.on` → 처방(위 2)으로 띄운다 → 2분 안에 `docker exec gn-monitor-rs gn-server healthcheck` 가 0 이고 `/login.html` 이 200 이어야 한다.
   **아니면(켜기 자체가 실패해도) 스스로 되돌린다**(파이썬 판으로 — 로그 30줄을 찍고).
8. cloudflared(`/mnt/user/appdata/cloudflared-gn/config.yml`)의 `gisang.day` 가 아직 `:8000` 이면 사본을 뜨고 `:8002` 로 바꿔 `docker restart cf-gn`
   (읽기 갈아타기를 이미 했으면 그대로 — [[PORTING]] '남은 일' 1). (`demo.gisang.day`(:8001) 시연 서버는 그 뒤 없앴다.)

## 4. 켠 뒤 볼 것

| 언제 | 무엇 | 기대 |
|---|---|---|
| 바로 | `docker ps --filter name=gn-monitor-rs` | `(healthy)` |
| 바로 | `docker logs gn-monitor-rs 2>&1 \| head -40` | '파이썬 판 없이(GN_NO_PYTHON=1)' · 스위치 켜짐 줄들 · '권장 … 꺼짐' 경고가 **없다** · 키 글자가 없다 |
| 바로 | `docker exec gn-monitor-rs gn-server healthcheck; echo $?` | 0 |
| 바로 | 바깥(LTE)에서 `https://gisang.day/map.html` | 로그인 → 지도. `/api/alerts` 응답에 `x-gn-by: rust` |
| 5분 | `/api/status` · 설정 › 수집 상태 | 수집기마다 최근 성공 시각이 갱신된다(alerts · minute · qpf 1분, 나머지 10분) |
| 10분 | 지도 하천 · 산사태 · 조위 · 지하차도 칸 | 값이 찬다(`/api/river` · `/api/safety` · `/api/tide`) |
| 10분 | 상황판단 창 · 판정 · AI 보고 | 답한다(위키가 붙었다) — 연락처는 잠금 번호 뒤 |
| 첫 보고서 | 보고서 창 · '만들기' 한 번 · 17시 대기 걸기/풀기 | 보고서 서버에 닿는다(502 면 `GN_REPORT_URL` · 컨테이너에서 그 주소로 가는 길) |
| 하루 | 04:20 밤 정리 · 백업 로그 | `docker logs gn-monitor-rs 2>&1 \| grep -i 정리` |
| 하루 | `docker logs gn-monitor-rs 2>&1 \| grep -c '답하지 못했다'` | 화면이 부르는 경로는 0 — 있으면 [[PORTING-DONE]] '남음'과 견준다 |

## 5. 되돌리기

새 판이 떴는데 화면이나 수집이 이상할 때 **바로 앞 Rust 판으로** 돌린다. 나스에 남아 있는 이미지를 켜므로 받기 · 빌드가 없고 몇 초면 된다.

```sh
bash /mnt/user/appdata/gn-monitor-rs/repo/deploy/unraid/deploy.sh --to           # 남아 있는 판(새것부터) — 보기만
bash /mnt/user/appdata/gn-monitor-rs/repo/deploy/unraid/deploy.sh --to <해시>    # 그 판으로 켠다
docker ps --filter name=gn-monitor-rs                                            # 이미지 해시가 고른 것인지 · (healthy)
```

- 위 2 의 처방 그대로 켠다(표지 `$D/final.on`). 고른 판이 뜨지 않으면 지금 판으로 스스로 돌아온다. DB 는 그대로 쓴다(되돌리지 않는다).
- **1분 갱신은 덮지 않는다** — 코드가 바뀐 다음 push 때 그 새 판을 올린다(글만 바뀐 push 는 건너뛴다). 그 뒤에도 묶어 두려면 `updater.sh --uninstall`, 풀 때 `--install`.
  설정 › 업데이트 › 서버의 [서버 갱신]은 최신 판을 다시 올리므로 되돌려 둔 동안 누르지 않는다.
- 다시 최신 판으로: `bash …/deploy.sh`(해시 없이).
- 배포하다 켜지지 않거나 답이 없으면 deploy.sh 가 스스로 앞 판으로 돌린다 — 그때 돌고 있던 것, 돌고 있지 않았으면 마지막으로 잘 뜬 판(`$D/deploy.good`). 기록은 `$D/updater.log`.
- 목록에 없는 더 옛 판은 `main` 에서 그 커밋을 되돌려(`git revert`) 올린다.

> [!warning] 파이썬 판으로 돌리는 `final-cutover.sh rollback` 은 이제 쓰지 않는다
> 파이썬 판 컨테이너(`gn-monitor`)가 없다(2026-12-27 에 확인). 쳐도 **아무것도 건드리지 않고** 멈추고 위 명령을 알려 준다(컨테이너가 남아 있을 때만 옛 차례대로 되돌린다).
> 표지 `$D/final.on` 을 지우지 않는다 — 지우면 다음 배포가 파이썬 판에 넘기는 옛 처방으로 뜬다.

## 6. 며칠 뒤 정리(사람이)

- `docker rm gn-monitor-rs-prev gn-monitor-rs-final` · 파이썬 판 컨테이너 `gn-monitor`(이미지는 되돌릴 때를 위해 한동안 둔다).
- 파이썬 판 상태 페이지 · 1분 갱신(옛 monitoring 저장소의 `deploy/unraid/updater.sh`)은 치운 채로. Rust 1분 갱신(이 저장소 `deploy/unraid/updater.sh --install`)은 그대로 쓴다 — 표지가 있어 같은 처방으로 갈아 끼운다.
- 1분 갱신이 새 판을 띄우는 동안(몇 초) gisang.day 가 멈춘다. 보고서를 기다리는 요청은 Rust 판 deploy.sh 가 아직 기다리지 않는다(파이썬 판 deploy.sh 는 기다렸다 — 나중 일).

## 확인한 것 · 못 한 것(12-06)

- `final-cutover.sh`: `bash -n`, 가짜 docker · curl 로 check(파일 없음 · 이름 빠짐 · 권한) · apply(cloudflared · 예약 작업 · 기록) · status · rollback · **안 뜨면 스스로 되돌리기**를 돌려 봤다.
  진짜 언레이드 · 진짜 도커에서는 돌리지 않았다. 12-27 부터 이 시험은 `deploy/unraid/test.sh`(deploy.sh · updater.sh 의 켜기 실패 · 답 없음 · `--to` 까지)로 남아 있고 `cargo test` 가 부른다.
- gn-server: `/healthz`(GET · HEAD) · `gn-server healthcheck`(0 · 1) · SIGTERM 으로 끝남 · 로그에 색 글자 없음 — loopback 연기 시험. 처방의 진짜 주소 · 키로는 띄우지 않았다.
