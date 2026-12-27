---
title: Rust 이관 기록 — 경남 기상 대시보드
updated: 2026-12-06
tags: [gn-monitor-rs, rust, 이관, 기록]
---

# Rust 이관 기록 — 경남 기상 대시보드

> [!info] 이 문서는 **기록**이다. 파이썬 판(`monitoring`)을 Rust 로 한 경로씩 옮기던 때(2026-12-02 ~ 12-06)의 설명을 남긴 것.
> 이관은 끝났고 운영은 Rust 판 혼자다(`GN_NO_PYTHON=1`, [[CUTOVER]]). 이 저장소(gn-monitor-rs)에는 파이썬 코드도, 파이썬 판과 견주던
> 비교 도구(`rust/tools/*.py` — diff · parity_* · pyguard · route_inventory · sync_static)도 없다 — 그것과 커밋 이력은 `monitoring-rs` 저장소에 남는다.
> 아래에서 '파이썬 판 X 그대로'는 **그 동작을 옮겼다**는 뜻으로 읽는다(동작 설명). '비교' 절과 비교 숫자는 뺐다.
> 경로마다 받는 파일은 [[PORTING-DONE]], 수집기는 [[COLLECTORS]] · [[COLLECT-ALL]].

## 끝 모양(end state) — 이뤘다

**A — 통째 교체.** Rust 바이너리 하나(`gn-server`)가 수집 · 저장 · 표출을 다 한다. 파이썬을 부르는 바인딩(PyO3)은 처음부터 끝까지 없었다.

```
브라우저 ──▶ gn-monitor-rs :8002 (axum, GN_NO_PYTHON=1)
              ├─ 문(nopy::gate) — 로그인 · 기계 열쇠 · 관리자 전용
              ├─ 경로 → Rust 처리기(state/gnweather.db · cache 를 읽고 쓴다)
              ├─ 수집 → 서버 안 수집 고리(runner.rs · gn-collect 라이브러리) · 하천 · 조위 · 산사태 · ITS · 지구 좌표(각 스위치)
              └─ 화면 파일 → server/data/static(화면의 원본 — 여기서 바로 고친다)
```

옮기던 동안은 Rust 가 옮긴 경로만 답하고 나머지는 파이썬 판(:8000)으로 그대로 넘겼다(`proxy.rs` — 지금도 `GN_NO_PYTHON` 이 꺼져 있으면
그렇게 돈다: 최종 갈아타기를 되돌렸을 때의 모양). 아래 절마다 붙은 스위치(`GN_WRITE` · `GN_REPORTS` · `GN_TIDE` …)는 그때 하나씩 켜던 것이고,
지금은 [[CUTOVER]] 의 처방(`deploy/unraid/final-cutover.sh` 의 `run_final`)이 다 켠다.

## 단계(지난 일)

1. **껍데기** — 화면 파일 · `/api/*` 를 :8000 으로 넘기기.
2. **읽기 경로** — DB · 격자 읽기만 하는 것부터.
3. **수집기** — [[COLLECTORS]] · [[COLLECT-ALL]].
4. **쓰기 · 로그인 · 설정 · 보고서 창 · AI · 위키**.
5. **갈아타기** — 2026-12-06 파이썬 판을 끄고 Rust 판 혼자(`GN_NO_PYTHON=1`).

## 4단계 쓰기 — 로그인 · 계정 · 화면 저장 · 게시판 · 판단 기록 · 설정 둘(12-03, **스위치 꺼짐이 기본**)

### 스위치

- `GN_WRITE=1`(정확히 이 글) **과** 쓸 수 있는 `GN_STATE`(gnweather.db 가 있고, 쓰기로 열려 쓰기 잠금을 잡을 수 있음)가 같이 있어야 `main` 이
  `write::gate` 미들웨어를 단다. 켰는데 state 가 없거나 · 읽기 전용(`:ro`)이거나면 **뜨지 않는다**.
- 꺼져 있으면(기본) 경로 표는 3단계와 같고 쓰기는 전부 읽기 처리기 · fallback 을 거쳐 :8000 으로 간다. DB 를 쓰기로 여는 곳은
  `Db::open_rw` 하나뿐이고 여는 수를 센다. 시험 `write::tests::switch_off_forwards_every_write_and_never_opens_db_for_writing` 이
  옮긴 18개 + 안 옮긴 쓰기 3개를 보내 **모두 가짜 파이썬 판에 같은 차례 · 같은 본문으로 닿고, 쓰기 연 수 0, state 폴더 바이트가 그대로**인지 본다
  (같은 요청을 켠 서버에 보내면 옮긴 18개는 Rust 가 답한다 — `switch_on_answers_the_same_requests`).
- Dockerfile · `deploy/unraid/*` 에는 넣지 않았다. 운영 Rust 판 state 는 지금도 `:ro` 라 켜도 뜨지 않는다.

### 문(`write::gate`)이 하는 차례 — 파이썬 판 미들웨어 그대로

1. 옮긴 (방법, 경로)가 아니면 그대로 다음(읽기 경로 · 넘기기). 경로에 `%` · 애매한 번호(`007`)면 넘긴다.
2. **아무것도 하기 전에** 넘길 것: `X-GN-Key`(기계 열쇠 — Rust 는 열쇠 파일을 읽지 않는다) · Cookie/Host/Origin/CF-Connecting-IP/X-Forwarded-Proto/Content-Type 머리 둘 이상 ·
   글로 못 읽는 머리 · 따옴표 든 쿠키(starlette `_unquote`) · 127.0.0.1 손님의 X-Forwarded-*(uvicorn 이 믿는다) · 바깥 손님의 loopback Host(proxy 400) ·
   FastAPI `body: dict` 와 같은 값이 장담 안 되는 본문(Content-Type 이 json 아님 · 빈 본문 · dict 아님 · NaN · BOM · 짝 없는 대리 글자 · 16자리 넘는 숫자 ·
   `str(소수)` · `str(묶음)` 처럼 파이썬 표기가 필요한 값 · 파이썬 판이 500 을 낼 값(글 아닌 이름 · 묶음 역할 · 묶음 status · 공백뿐인 시군)) ·
   받는 곳 server/mix · 저장된 설정이 애매함(retention · qpf 가 dict 아님 · 소수) · 이상한 계정 줄(모르는 역할 · 글 아닌 기한).
3. need_login(`auth.decide` 전부): Origin 검사(GET · HEAD · OPTIONS 밖, `null` 아님, `scheme://` 떼고 끝 `/` 떼고 Host 와 소문자 비교) → OPEN → LOCAL(손님 127.0.0.1 · ::1 +
   loopback Host) → 계정 없음 → 쿠키 접속(기한 하루 한 번 늘리기 포함) → 임시 비밀번호 403 → ADMIN_ONLY → WRITE_OK. 401 · 403 은 보안 머리 없이(파이썬 판도 그 바깥).
4. rate_and_headers: LOCAL 밖, `RATE` 표 그대로(누구 = `u:아이디`, 없으면 `ip:손님` — 손님이 사설 주소면 CF-Connecting-IP), 넘으면 429 + Retry-After + 보안 머리. 5000 열쇠 넘으면 다 비움.
5. 처리기 → 2000바이트 넘고 Accept-Encoding 에 gzip 이면 누름 → 보안 머리(setdefault) → `x-gn-by: rust`.

### 그대로 옮긴 것

- 비밀번호 `scrypt$<소금 16바이트 b64>$<해시 32바이트 b64>`(n=2^14, r=8, p=1) — RFC 7914 를 `sha2` 위에 직접(새 암호 상자 없음, RFC · 파이썬 hashlib 값으로 시험).
  쿠키 = `token_urlsafe(32)`, DB 에는 sha256 만. 접속 14일, 남은 기한 13일 밑이면 늘린다, 로그인 때 지난 접속 지움.
- 쿠키 `gn_sess=…; HttpOnly; Max-Age=1209600; Path=/; SameSite=lax[; Secure]`, 로그아웃 `gn_sess=""; expires=<지금 GMT>; Max-Age=0; Path=/; SameSite=lax`.
  https = 손님이 사설 주소(파이썬 `ipaddress.is_private`, 3.13 표)이고 X-Forwarded-Proto 가 https.
- 잘못 넣은 횟수: `아이디.strip().lower()` 마다 15분 10번 → 429(맞는 비밀번호도). 승인 대기 계정은 비밀번호가 맞을 때만 알린다. 로그인 응답의 사용자는 **로그인 시각을 적기 전** 줄.
- 처음 관리자: 프로세스 잠금 + 표 다시 보기, 만든 뒤 로그인(그 아이디가 잠겨 있으면 파이썬 판처럼 500). 계정 신청은 add 다음 따로 승인 대기 표시(두 번 쓰기 — 아래 보안 메모).
- 마지막 관리자 지키기 · 권한/비밀번호/시군이 바뀌면 그 사람 접속 지우기 · 관리자가 남의 비밀번호를 넣으면 임시(must_change).
- 시각: 계정 · 접속 · 게시판 · 화면 저장은 이 컴퓨터 시계(파이썬 판 `datetime.now()`), 판단 기록은 `clock`(GN_NOW).

### 안 옮긴 쓰기(다음 단계)

- (12-06 정리: 아래 '남은 일' 2 표가 까닭 · 필요한 것을 경로마다 적는다)
- 바깥 서비스 · 프로세스: ~~`/api/wiki/note`~~ · ~~`/api/ai/task`~~(12-05 옮김 — 아래 'AI · 위키 읽기') · `/api/ai/ask` · `/api/ai/wiki/reset` · `/api/settings/ai-llm(/start)` · `/api/settings/ai-wiki`(AI) ·
  ~~`/api/ai/alert-test` · `/api/settings/ai-alert`~~(12-06 `GN_AIWATCH=1` 뒤로 — 아래 'AI 기준 근접 알림') ·
  `/api/refresh/{kind}`(기상청 수집) · `/api/settings/slide`(재난안전데이터 바로 받기) · `/api/geocode`(브이월드) · `/api/law/run` · `/api/rhwp/run` · `/api/update/pull|restart` ·
  `/api/server-update` · `/api/snaps`(POST · DELETE) · `/api/storage/cleanup`(파일 · 프로세스) · `PUT /api/origin` · `/api/origin/test`(스케줄러 · 다른 서버).
- 비밀 · 개인정보: `PUT /api/keys`(키 파일). ~~`/api/reply/ask`~~ 12-06 옮김(위키 스위치도). ~~`/api/settings/contacts-pin`~~ 12-05 옮김(`_PIN_FAIL` 은 프로세스마다).
- DB 만 쓰지만 미룸: ~~`/api/settings/map`~~(12-04 옮김 — 아래 '지도 설정') · `/api/settings/intervals` · `saver`(파이썬 판 스케줄러 `reschedule_all` — 수집기를 옮길 때) ·
  `PUT /api/ai/sigunstage`(위키 · aireport 기억) · `PUT /api/districts/geo`(geocode 기억).

### 두 프로그램이 같은 DB 를 쓰면 어긋나는 파이썬 판 기억

| 기억 | 어긋남 |
|---|---|
| `auth._SEEN`(쿠키 → 사용자 60초) | Rust 가 로그아웃 · 멈춤 · 역할 · 비밀번호를 바꿔도 파이썬 판은 최대 60초 옛 사용자로 통과시킨다(멈춘 관리자가 안 옮긴 경로에서 관리자). 비교기 5번이 보인다: P 401 · R→Q 200 |
| `auth._ANY`(계정 있나 10초) | Rust 가 처음 관리자를 만든 뒤 최대 10초 파이썬 판은 '계정 없음 = 누구나 통과'로 본다 |
| `auth._FAIL`(잘못 넣은 횟수) · `main._HITS`(반복 제한) · `main._PIN_FAIL`(연락처 잠금 번호 틀림, 5분 5번) | 프로세스마다 따로 — :8000 을 바로 부를 수 있으면 한도가 둘. Rust 가 넘긴 요청(이상한 본문)은 파이썬 판 쪽에서 센다 |
| `auth._SETUP`(처음 관리자 잠금) | 프로세스 안에서만 — 빈 DB 에 두 판이 동시에 처음 설정을 받으면 관리자가 둘 생길 수 있다 |
| Rust 쪽 | 기억이 없다(매번 DB) — 파이썬 판이 쓴 것은 바로 보인다. 읽기 경로의 `auth::user` 는 기한을 늘리지 않는다 |

### 갈아타기 조건(스위치를 운영에서 켜기 전에)

1. 파이썬 판의 `_SEEN` · `_ANY` 를 끄거나(기억 0초) Rust 가 바꾼 것을 알릴 길(예: 설정 줄 하나의 판 번호를 파이썬 판이 본다)을 먼저 — 아니면 위 60초 · 10초 창을 받아들인다고 적는다.
2. :8000 을 바깥에서 못 부르게(Rust 만 열기) — 잘못 넣은 횟수 · 반복 제한이 한 곳에서 세지게.
3. Rust 컨테이너에 state 를 **쓰기로** 붙이고(`:ro` 빼기), 사용자(지금 65534)가 gnweather.db · `-wal` · `-shm` 을 쓸 수 있게 주인/권한을 맞춘다. 두 컨테이너가 같은 WAL 을 쓰므로
   `/mnt/user`(FUSE) 대신 실제 디스크 경로를 붙이는 것을 확인할 것(공유 메모리 `-shm` mmap).
4. 두 컨테이너 `TZ=Asia/Seoul` 같게(접속 기한 글이 지역 시각). `GN_WRITE=1` 은 사람이 손으로 — 이 커밋은 어디에도 넣지 않았다.
5. 넘기기의 손님 주소: 도커 판 파이썬은 Rust 가 넘긴 요청을 모두 도커 게이트웨이(사설) 주소로 본다(아래 보안 메모 1) — 켜기 전에 정리.

### 보안 메모(파이썬 판 그대로 옮겼다 — 고치는 것은 따로)

1. **넘기기 경로의 손님 주소**: 운영(도커)에서 파이썬 판은 Rust 가 넘긴 요청의 손님을 게이트웨이(172.17.0.1, 사설)로 본다 → 로그인 · 신청 반복 제한이 **모든 익명 손님에게 한 통**
   (20번이면 10분간 아무도 로그인 못 함), 그리고 사설 손님이라 **손님이 보낸 CF-Connecting-IP 를 믿는다** → 그 값을 바꿔 가며 IP 제한을 피할 수 있고, 5000 열쇠를 넘기면 모든 제한이 비워진다.
   X-Forwarded-Proto 도 손님 것을 그대로 믿어 Secure 를 붙인다. Rust 직접 처리는 진짜 손님 주소를 쓴다(Tailscale 100.64/10 은 사설이 아니라 CF 머리를 안 믿는다).
2. 사설 망 안 손님은 누구나 CF-Connecting-IP 를 꾸며 IP 제한을 피한다(파이썬 판 `_who_key` 설계).
3. 잘못 넣은 횟수가 **아이디로만** 묶인다 — 남의 아이디로 10번 틀리면 그 사람이 15분 못 들어온다.
4. 없는 아이디는 scrypt 를 안 돌려 응답이 수십 ms 빠르다 — 아이디가 있는지 시간으로 알 수 있다.
5. 계정 신청은 만들기(켜짐)와 승인 대기 표시가 두 번의 쓰기 — 그 사이에 멈추면 승인 없이 켜진 계정이 남는다.
6. 계정이 없는 서버는 누구나 모든 쓰기(설정 · 처음 화면 · 공지)를 한다(설계). 처음 설정은 프로세스 잠금뿐(위 표).

## 4단계 보고서 창 — 재난상황보고서 서버(jaenan) 붙이기(12-03, **스위치 꺼짐이 기본**)

### 스위치(`server/src/outbound.rs`)

- `GN_REPORTS=1`(정확히 이 글)일 때만 켜진다. 켜면 아래가 **다 있어야** 뜬다(없으면 시작 실패 — 기본값 없음, 키 파일은 읽지 않는다):
  `GN_REPORT_URL`(보고서 서버) · `GN_REPORT_TOKEN` · `GN_PUBLIC_URL`(태풍 브리핑 링크 앞 — 파이썬 판 기본 gisang.day 를 Rust 는 두지 않는다).
  텔레그램은 골라서 `GN_TG_API` · `GN_TG_TOKEN` · `GN_TG_CHAT` 셋이 다 있거나 다 없어야 한다(없으면 목록의 `tg` 거짓 · 보내기 실패 글은 파이썬 판과 같다).
- **이번 판은 loopback 만**: `GN_REPORT_URL` · `GN_TG_API` 가 127.0.0.0/8 · ::1 · localhost 가 아니면 뜨지 않는다(`collect/src/guard.rs` 와 같은 규칙,
  `http://127.0.0.1:포트` 꼴만, 사용자 · 경로 · 쿼리 거절). 진짜 보고서 서버(100.106.116.92) · api.telegram.org 는 지금 부를 수 없다.
- 연결: 리다이렉트 안 따라감(httpx 기본) · 환경 프록시 안 씀 · 연결/읽기마다 시간 제한(파이썬 판 1500/30/4/60초).
- 토큰은 `Debug` 없는 구조체에만, 응답 · 로그 · 오류 글에서 `mask`(파이썬 판 `_mask` 처럼 `***`). reqwest 오류 글(주소에 텔레그램 토큰이 든다)은 쓰지 않고
  httpx 꼴 이름만 낸다(`ConnectError: [Errno 111] Connection refused` · `ReadTimeout: timed out` · `RemoteProtocolError: Server disconnected without sending a response.`).
- **17시 대기 스위치 `GN_REPORTS_TICK=1`**(12-04): 대기 걸기 · 풀기와 1분 스케줄러를 Rust 가. `GN_REPORTS=1` 과 `GN_WRITE=1`(쓸 수 있는 state)이 없으면 **뜨지 않는다**.
  꺼져 있으면 `POST`/`DELETE /api/reports/wait` 는 쓰기 문이 손대지 않고 :8000 으로. `GN_REPORTS_TICK_EVERY`(초, 기본 60 · 0 = 걸 때의 한 바퀴만 — 비교 시험용, 파이썬 판 `--no-collect` 처럼).
- Dockerfile · `deploy/unraid/*` 에 넣지 않았다.

| 경로 | 스위치 | 메모 |
|---|---|---|
| `GET /api/reports/wait` · `wait/file` | 없음(읽기) | state 파일만 |
| `GET /api/reports` | GN_REPORTS | 등록부는 `server/data/reports.json`(파이썬 판 `reports.REG` · `GROUPS` · `KINDS` 를 뽑은 것 — 시험이 id · 이름 · 작업을 app/reports.py 글과, 비교기가 목록 전체를 견준다). 썸네일 유무는 `THUMBS`(시험이 static/img/reports 와 견준다). `ready` · `tg` · `missing` 은 **Rust 의 설정**(켜면 받기 · 보내기도 Rust 가 하므로). 폴더 · 차례 설정이 파이썬 판 500 모양(글 차례로 rank KeyError · place 목록 · 해시 못 하는 차례 값) · NaN 메모 · 시연 샘플 폴더의 글 아닌 파일 이름은 :8000 |
| `GET progress` · `phrases` · `logos` · `logos/img` | GN_REPORTS | 문구 후보 5분 기억(성공만)은 Rust 프로세스 것 — 두 판이 따로 기억한다 |
| `POST run` · `PUT logos/selected` · `POST logos` | GN_REPORTS + GN_WRITE | 쓰기 문에서 Origin · 로그인 · 역할(run 은 도 · 관리자, 로고는 관리자) · 반복 제한(run 20/10분, Rust 프로세스 것) 다음에 부른다. 작성 창 보고서(상황판단회의)는 아래 '상황판단회의'. 옵션 꼴(유니코드 숫자 등 파이썬 판만 읽는 값)이 애매하면 :8000 |
| `POST`/`DELETE wait` · 1분 한 바퀴 | GN_REPORTS + GN_WRITE + GN_REPORTS_TICK | 아래 '17시 대기' |
| `PUT`/`DELETE layout` · `PUT meta/{rid}` | GN_WRITE | DB 설정만. 글은 파이썬 `json.dumps(ensure_ascii=False)` 바이트 그대로(`cpyjson` — 수집기와 같은 파일을 `#[path]` 로) |

그대로 옮긴 것: `_opts`(strptime 정규식 갈래 차례까지 · 400 글), `file_name` 정규식, `disposition`(RFC 5987) · `quote`, 여럿이면 zip(파이썬 zipfile STORED 와 **DOS 시각 빼고 바이트가 같다** — `pyzip.rs`),
`X-Basis`(파이썬 `quote(json.dumps(...))` 바이트), `warn_text`, 태풍 브리핑 `share.save`(state/share/<token_urlsafe(12)>.json, 30일 지우기), 텔레그램 multipart(httpx 이름 값 이스케이프),
`json.loads(바이트)` 오류 글(UTF-8 BOM 떼기 · UnicodeDecodeError 글 — 400 · 502 글에 나간다), `str()` · `repr()`(float 지수 · 따옴표 고르기), 파이썬 판이 500 을 내는 모양(보고서 서버가 목록 JSON · waiting · files 숫자 등)은 500.

### 안 옮긴 것 · 까닭

- 상황판단회의 중 **특보 시군이 있는데 '특보지역현황'을 켠 것** — 위키(우려지역) · 지형 표 · 판정 캐시(`judge._BC`, 파이썬 판 메모리)가 든다.
  묻는 경로가 없다(판정은 `/api/judge` 가 새로 센다 — 같은 값이 아니다) → :8000. '과거사례'는 12-06 위키 스위치 뒤로 옮겼다(아래 '판정 묶음').
- 17시 대기는 옮겼지만 **대기 스위치를 켜는 것**은 갈아타기 조건 뒤 — 아래 '17시 대기'.
- ~~`GET /api/reports/sample/*` · `/t/*` · `POST /api/reports/brief-sample`~~ — 12-05 옮김(아래 '공유 링크 · 샘플 · 잠금 상태', brief-sample 은 GN_REPORTS + GN_WRITE).
- (12-05 위키 스위치 뒤로 옮김 — 아래 'AI · 위키 읽기') AI · 위키 읽기(`/api/ai/rules` · `ladder-list` · `sigunstage` · `/api/settings/ai-wiki` · `/api/wiki/page` · `src`) — 모두 **위키 폴더**에 기댄다. 폴더는 파이썬 판이 DB 설정 `ai_wiki` > 그 프로세스의 `GN_WIKI` > 설치 경로 · 홈으로 고르고(5초 기억),
  판정값(`data/판정값.csv`)도 거기서 읽는다(sigunstage 의 도 단계 문턱 · ladder-list 의 규칙 글). Rust 컨테이너에는 위키가 없고, 파이썬 판의 `GN_WIKI` · 기본 경로를 Rust 가 알 길이 없다(같은 값을 장담 못 함).
  옮기려면: 위키 폴더를 두 컨테이너에 같은 경로로 붙이고 그 경로를 DB 설정 `ai_wiki` 로 못 박기(두 판이 같은 것을 읽게), CSV(`csv.DictReader` · utf-8-sig · `isdigit`) · `aireport._index`(위키 목록) · `wikiedit.src`(지문) 를 옮기기.
  `/api/ai/situation` · `watch` · `report` 는 이 서버 API 를 HTTP 로 다시 부르고(자기 호출) LLM 설정을 본다 — 계산(grid) 묶음과 같이.

### 상황판단회의(작성 창) — 파이썬 판 메모리 값을 얻는 길(12-04)

파이썬 판 `fetch` 의 compose 갈래는 본문 = `items(picked)` + `수위`(`river_rows` — `river.status()`) + `meeting.extras`(특보 시군 → 특보지역현황 · 과거사례 · 조위현황 · 적설현황)이고,
그 값 일부는 **파이썬 판 프로세스 메모리에만** 있다. Rust 가 고른 길(`server/src/meeting.rs`):

| 값 | 어디서 | 같음의 근거 |
|---|---|---|
| 하천 수위 `river._LIVE` | 파이썬 판 `GET /api/river` 에 손님 쿠키 · Host 그대로 묻는다(`proxy::probe`) | 그 처리기는 `river.status()`(+ road)를 JSON 으로 낸다. JSON 은 정수/실수/None/글을 가르고 실수는 repr 그대로 — 같은 순간의 같은 값 |
| 조위 `tide._LIVE` | 조위 스위치가 꺼져 있으면 `GET /api/tide`, **켜져 있으면 Rust 메모리**(`tide::status_for_meeting` — 이 서버 `/api/tide` 와 같은 값) | `return tide.status()` — `spring` 까지 `_LIVE` 그대로. 켜면 아래 '조위 — 상황판단회의' |
| 특보 시군 | DB `snapshot`(alerts) | `queries.alerts()` 와 같은 줄 · `json.loads` 와 같은 값(cpyjson) |
| 적설 | DB `snapshot`(snow) | `snow.latest()` 와 같은 줄 |
| 위키 과거 사례 CSV(과거사례) | 위키 폴더(`GN_AI_WIKI=1`, 설정 `ai_wiki` 빈 값) | 파이썬 판은 부를 때마다 읽는다(기억 없음) — 12-06, 아래 '판정 묶음' |
| 지형 표 · 판정 캐시(특보지역현황) | — | 얻을 길 없음 → 특보 시군이 있고 그 묶음이 켜져 있으면 :8000 |

- 차례: DB → 넘길지 판단 → 조위 묻기(켰을 때만) → **하천 묻기는 맨 끝**. 어느 단계든 파이썬 판이 예외를 낼 모양(stage 가 None 이라 `status()` 가 TypeError · 글자 h ·
  목록 이름 · 숫자 t · NaN · 깨진 스냅숏)이거나 묻기가 200 · dict 가 아니면 **보고서 서버를 부르기 전에** 파이썬 판으로 넘긴다(`reports::call` → None → 쓰기 문이 그 요청을 그대로).
  넘기는 요청은 Rust 반복 제한에 이미 세어졌다 — 파이썬 판도 다시 센다(Rust 쪽 수는 파이썬 판 혼자일 때와 같다).
- 그대로 옮긴 것: `items`(개수 · 길이 자르기, `str()` 표기), `river_rows`(`f"({n})" in name` 첫 줄 · `RIVER_ST.get` 의 1.0 · True 도 '관심' · stale 이면 값 없음 · 최신 관측 basis),
  `alert_siguns`(KINDS 들어간 이름 · 예비특보 · 경남 차례 · 이름 겹침 빼기), `_no_alert` · `NO_PAST`, `tide_lines`(해안 시군 · 태풍/풍랑/호우 · cuts · 대조기 · 최신 관측),
  `snow.meeting_lines`(-(sd or 0) 안정 정렬 — -0.0 과 0 은 같게), `format(x, 'g')` · `'%d'`, httpx `json=` 본문(`separators=(",", ":")`, NaN 이면 파이썬 판 400 → Rust 는 넘김), `extra` 의 `is not False`.
- 시간 차: 파이썬 판도 하천(10분) · 조위 값을 만드는 순간에 읽는다 — Rust 의 묻기와 보고서 서버 부르기 사이에 수집이 끼면 그 사이 값이 바뀔 수 있다(같은 창이 파이썬 판에도 있다).

### 17시 대기 — 걸기 · 풀기 · 1분 한 바퀴(12-04, `server/src/reports/wait.rs`)

- 옮긴 것: `wait_set`(걸 수 없는 보고서 · 옵션 400 · 18:30 전이면 그때까지, 뒤면 지금+10분 · 키 차례 그대로 · `json.dumps(indent=1, ensure_ascii=False)` 바이트),
  `wait_cancel`(풀고 파일 지우기 — 없으면 괜찮음), `wait_state`(파일을 다시 읽어 칸 9개), `POST` 뒤 곧바로 한 바퀴(파이썬 판 `run_in_executor` — 답을 먼저 낸다),
  `wait_tick`(하루 지난 준비됨 · 실패 지우기 → 시간 넘긴 대기는 실패(사유 `HH:MM 까지 …`) → `wait1700=1` 로 묻기 → 발표 전이면 status · checked, 오류면 토큰 가린 200자 →
  나오면 `<id>_<초>.hwp`(여럿이면 zip 을 그 이름으로) · 텔레그램(캡션 그대로, 실패 글 120자) · ready), 한 번에 한 바퀴(`_TICK`), 1분 스케줄러(켠 지 1분 뒤부터, 걸린 것이 있을 때만).
  파이썬 판 `_wload` 처럼 못 읽는 파일 · BOM · 잘린 글은 `{}`(걸기가 덮어쓴다), 묶음 아님은 500(쓰기 전), 값이 묶음 아님은 쓴 뒤 500 — 그 꼴까지 같다. 시각은 이 컴퓨터 시계(GN_NOW 아님).
- **알고 두는 차이**: 한 바퀴 도중 파이썬 판이 예외를 낼 상태 파일(값이 묶음 아님 · since 없음 · 읽지 못하는 시각 · 소수 초 · 시간대 붙은 시각 · 대기 중인 작성 창 보고서 · 옵션이 dict 아님)이면
  파이썬 판은 그 자리까지 하고 멈추지만 Rust 는 **그 바퀴를 통째로 건너뛴다**(경고 로그). Rust 가 쓴 파일에는 생기지 않는 꼴이다. 걸기의 옵션이 애매하면(유니코드 숫자) 쓰기 전에 :8000.
- **갈아타기 조건(대기 스위치를 켜기 전에)**:
  1. 파이썬 판 스케줄러의 `reportwait` 를 끈다 — `SKIP_COLLECT=reportwait`(12-06 고침 뒤 판 — 걸기의 곧바로 한 바퀴도 끈다). 끄지 않고 켜면 두 프로그램이 같은 파일을
     잠금 없이 읽고 고쳐 쓴다(`_patch` 와 Rust 풀기가 겹치면 푼 것이 되살아나거나, 두 바퀴가 같은 보고서를 두 번 만들고 텔레그램을 두 번 보낸다).
  2. 파이썬 판으로 넘어간 `POST wait`(이상한 머리 · 기계 열쇠 · 받는 곳 server/mix · 애매한 옵션)는 `SKIP_COLLECT=reportwait` 면 곧바로 한 바퀴는 돌지 않지만 대기 파일은 그 판이 쓴다 — 대기 걸기를 :8000 에서 못 받게 하는 것은 남는다.
  3. 위 '4단계 쓰기' · '보고서 창' 갈아타기 조건 전부(state 쓰기 · loopback 문 풀기 · TZ).
  4. 넘어가는 날: 파이썬 판이 걸어 둔 대기는 같은 파일이라 Rust 가 이어서 돈다(옵션 · 시각 꼴이 같다).

### 갈아타기 조건(운영에서 켜기 전에)

1. loopback 문을 푸는 코드 바꿈(이번 판은 일부러 막았다) — 보고서 서버(Tailscale · 내부망)와 `https://api.telegram.org` 를 허락할 목록을 정하고, 그때 `GN_REPORT_URL` 등은 배포 설정에만(Dockerfile 에는 넣지 않는다).
2. `GN_WRITE=1` 의 갈아타기 조건(위 '4단계 쓰기') 전부 + state 의 `share/` 를 Rust 가 쓸 수 있게(태풍 브리핑).
3. 배포 스크립트가 `/api/status` 의 `reports_busy`(파이썬 판 `REP_BUSY`)가 0 이 되기를 기다린다 — Rust 가 만드는 보고서는 거기 세지 않는다. Rust 쪽 수를 status 에 더하거나 배포가 Rust 도 기다리게.
4. 반복 제한 · 문구 기억이 두 프로세스에 따로 — :8000 을 바깥에서 못 부르게.
5. 썸네일 · 등록부 사본(`server/data/reports.json`)은 파이썬 판 `REG` 를 바꿀 때 다시 뽑는다(시험이 어긋남을 잡는다). 상황판단회의 하천 열 차례(`river`)도 그 사본에서 읽는다.
6. 상황판단회의를 Rust 가 만들면 하천 · 조위를 파이썬 판에 묻는다 — :8000 이 살아 있어야 하고(없으면 넘기기도 실패), 갈아타기(5단계) 전에 하천 · 조위 수집기를 Rust 로 옮겨야 묻기를 지울 수 있다.
7. 17시 대기는 위 '17시 대기 — 갈아타기 조건'.

### 보안 메모(파이썬 판 — 고치는 것은 따로)

1. ~~파일 주소 이어 붙이기(토큰이 밖으로)~~ — 고침(monitoring 6c6a481 `reports._file_url`).
2. ~~`_mask` 가 환경변수 토큰을 안 지움~~ — 고침(같은 커밋).
3. `progress` 는 모듈 함수 `httpx.get`(환경 프록시를 믿는다)로 토큰을 보낸다 — HTTP(S)_PROXY 가 있으면 프록시를 거친다. Rust 는 프록시를 쓰지 않는다.
4. `wait_file` 은 상태 파일의 `file` 을 `state/reports/` 뒤에 그대로 붙여 읽는다(`../` · 절대 경로도) — 상태 파일은 파이썬 판이 쓰므로 위험은 낮다. Rust 도 같은 규칙(같은 답).
   `wait_cancel` · `wait_tick` 의 지우기도 같다 — `file` 이 절대 경로면 그 파일을 **지운다**. 대기 스위치를 켜면 Rust 도 같은 규칙(그 파일을 쓰는 것은 Rust 자신뿐이어야 한다 — 위 갈아타기 조건).
5. 상황판단회의의 묻기(`proxy::probe`)는 손님 쿠키를 파이썬 판 `/api/river` · `/api/tide` 에 그대로 싣는다 — 넘기기와 같은 머리(쿠키 · Host · X-Forwarded-For), 본문 · 누르기 머리는 뺀다.
   바깥 손님의 loopback Host 는 넘기기처럼 막는다(묻지 않고 넘긴다 → 넘기기가 400).

## 조위 — Rust 가 따로 모으기(12-04, **스위치 꺼짐이 기본**)

파이썬 판 `app/tide.py` 는 국립해양조사원 조위(공공데이터포털)를 10분마다 받아 **그 프로세스 메모리**(`_LIVE` · `_PRED`)에만 둔다 — DB · 파일에는 없다.
Rust 가 같은 값을 읽을 길이 없으므로 `/api/tide` 를 Rust 가 답하려면 **Rust 가 자기 메모리에 따로 모아야** 한다. 그래서 수집 · 경로를 한 스위치 뒤에 묶었다.

### 스위치(`server/src/tide.rs`)

- `GN_TIDE=1`(정확히 이 글). 꺼져 있으면(기본) `/api/tide` 는 경로 표에 붙지 않아 오늘처럼 :8000 으로, `POST /api/refresh/tide` 도 쓰기 문이 손대지 않는다.
  조위 코드는 하나도 돌지 않는다 — 바깥 요청 0 · 상태 쓰기 0(시험 `tide::tests::switch_off_forwards_and_never_calls_out` — 쓰기 스위치 있고 없고 둘 다, 가짜 API 요청 0 · state 바이트 그대로).
- 켤 때 필요한 것 · loopback 문(`GN_TIDE_URL`, 진짜 주소는 `GN_TIDE_LIVE=1` + 글자 그대로의 주소) · 키(`GN_TIDE_KEY`, 환경변수만) · 주기는 COLLECTORS.md '조위'.
  켰는데 이상하면 **뜨지 않는다**(`tide::tests::refuses_what_could_be_live`). Dockerfile · `deploy/unraid/*` 에 넣지 않았다.
- Rust 는 **파일 · DB 에 아무것도 쓰지 않는다**(파이썬 판 tide 도 메모리뿐 — 같은 파일을 두 프로그램이 쓰는 일이 없다). DB 는 받는 곳 · 주기 설정을 읽기만.

| 경로 | 스위치 | 메모 |
|---|---|---|
| `GET /api/tide` | GN_TIDE | `tide.status()` — `{on, demo, at, err, rows, spring}`. 로그인 · 받는 곳 판단은 다른 옮긴 읽기 경로와 같다(`ported::read`, 유효한 접속 · origin local 일 때만 Rust). 끝없는 수가 든 상태면 파이썬 판처럼 500 |
| `POST /api/refresh/tide` | GN_TIDE + GN_WRITE | 쓰기 문(Origin · 로그인 · 역할 — 도 · 시군도 된다(WRITE_OK `POST /api/refresh/`) · 반복 제한) 다음 Rust 가 모으고 `{"ok": true, "kind": "tide", "result": {"rows", "err"}}`. 쿼리(`force`)가 붙으면 FastAPI 가 읽으므로 :8000. 쓰기 스위치가 꺼져 있으면 :8000 — **파이썬 판 메모리만 새로 받는다**(Rust 것은 다음 주기에) |
| 10분 수집 | GN_TIDE | 켤 때 한 번 + `intervals()["tide"]` 마다, 받는 곳 server · mix 면 건너뜀 |

### 그대로 옮긴 것

`parse`(오류 코드 → `조위 API {code}: {msg}`, 응답 꼴이 이상할 때 파이썬 판이 내는 AttributeError · TypeError · KeyError 글 그대로), `_get`(쿼리 차례 · httpx 인코딩(quote_plus) ·
시간 초과면 한 번 더 · `raise_for_status` 글 — httpx 0.29 의 이유 글 표 · Redirect location 줄), `_daily`(지점마다 어제 ~ 8일 뒤 10분, 통영 −7 ~ +22일 1시간, 하나라도 실패하면 예측을 바꾸지 않고
`예측: …`), `build`(정수 · 실수를 가른다 — `round(v - p, 1)` 은 정수끼리면 정수, `max` 는 같으면 앞의 것, 시설 침수 · 물결 · stale), `spring`(앞뒤 닷새 봉우리 · 이틀 구간 잇기),
`collect`(실패한 지점은 앞 값을 남김, `err` 는 지점마다 100자 · 전부 200자, `_mask`), `status()`. 오류 글: 연결 거부 `All connection attempts failed` · 시간 초과 `ReadTimeout`(str 이 비어 이름) ·
끊김 `Server disconnected without sending a response.` · 본문 도중 끊김 `peer closed connection … (received N bytes, expected M)` · JSON 오류 글(cpyjson) — 파이썬 판 httpx(anyio)로 잰 값.
지점 격자 좌표(`gridproj.hr_xy`)는 위경도가 고정이라 파이썬 판으로 잰 값을 박았다.

### 알고 두는 차이 · 같음을 장담 못 하는 것

- 숫자가 아닌 높이(글 · 참거짓 · 2^53 넘는 정수)는 Rust 가 셈하지 않고 그 지점 · 예측을 오류로 본다(글이 다르다 — 파이썬 판은 셈하는 자리에서 TypeError 를 내거나 그냥 둔다). 실제 API 는 숫자만.
- obsrvnDt 가 12자리 숫자가 아니면 `time data … does not match format` 글로 본다 — 파이썬 strptime 은 한 자리 달 · 날 등을 읽기도 하고, 없는 날(2월 30일)은 다른 글을 낸다.
- 연결 오류 중 거부 아닌 것(이름 풀이 등)도 `All connection attempts failed`, 연결 시간 초과는 `ConnectTimeout`(파이썬 판도 이름이 나가지만 재현 시험은 없음), chunked 본문 끊김은 `(incomplete chunked read)` — loopback 시험에는 없다.
- utf-16/32 JSON · 짝 없는 대리 글자(surrogatepass)는 파이썬 판이 읽는다 — Rust 는 못 읽은 것으로.
- 파이썬 판 httpx 는 환경 프록시(HTTP(S)_PROXY)를 믿는다 — Rust 는 쓰지 않는다.
- Rust 수동 조회와 주기 수집은 한 잠금(파이썬 판 `_locks["tide"]`)을 쓴다. 주기 설정은 바퀴마다 다시 읽는다(파이썬 판은 설정 PUT 때 reschedule — 결과는 같다). 이상한 주기 값이면 600초(파이썬 판은 스케줄러 오류).

### 상황판단회의

- 스위치가 켜져 있으면 Rust 가 만드는 회의 보고서의 조위현황은 **Rust 메모리**(이 서버 `/api/tide` 와 같은 값)를 쓴다. 꺼져 있으면 지금처럼 파이썬 판 `/api/tide` 에 묻는다.
  까닭: 켜면 이 서버의 조위는 Rust 것이고, 갈아타기에서 파이썬 판 조위 수집을 끄면(`SKIP_COLLECT=tide`) 파이썬 판 `/api/tide` 는 빈 `rows` 라 회의에서 조위가 조용히 빠진다.
  파이썬 판으로 넘어간 회의(위키가 드는 것 등)는 파이썬 판 메모리를 쓴다 — 위 '두 판이 따로 모은다'와 같은 어긋남.

### 갈아타기 조건(스위치를 운영에서 켜기 전에 · 파이썬 판 조위를 끄기 전에)

1. 켜기만 하면(파이썬 판 수집도 그대로) 공공데이터포털 조위 호출이 **하루 +954**(두 배). 같은 키면 그 서비스 한도를 나눠 쓴다 — 한도를 확인할 것.
2. 진짜 주소: `GN_TIDE_LIVE=1` · `GN_TIDE_URL`(글자 그대로) · `GN_TIDE_KEY` 를 배포 설정에만(Dockerfile 에는 넣지 않는다). 수동 조회까지 Rust 로 하려면 `GN_WRITE=1` 의 갈아타기 조건(위 '4단계 쓰기')도.
3. 파이썬 판 조위 수집을 끄려면(`SKIP_COLLECT=tide`, 호출을 다시 한 배로) 파이썬 판이 메모리로 쓰는 곳을 먼저 Rust 로 옮기거나 Rust 값을 받게 해야 한다:
   AI 시군 보고(`ai.py` `tide.text(tide.of_sigun)`), 경남 보고(`aireport` `tide.summary()`), 파이썬 판 상황판단회의(넘어간 것), `/api/refresh/tide`(쓰기 스위치 꺼짐일 때), 시연(`snaps.add_scene`).
   그전에 끄면 그 기능들에서 조위가 **조용히 빠진다**(오류 없이 빈 값).
4. 파이썬 판 `/api/refresh/tide` 를 :8000 에서 바로 부를 수 있으면 파이썬 판 메모리만 바뀐다 — :8000 을 바깥에서 못 부르게.
5. 다시 켜면 두 판 모두 메모리가 비고 첫 수집에서 그날 예측 90회를 다시 받는다.

## 하천 · ITS · 산사태 · 저수지 — Rust 가 따로 모으기(12-06, **스위치 꺼짐이 기본**)

파이썬 판 `app/river.py` · `app/its.py` · `app/safety.py`(산사태 예보 · 예측 · 위험저수지 갈래)는 결과를 **그 프로세스 메모리**(`_LIVE` · `_HIST`)에만 둔다.
조위와 같은 꼴로 Rust 가 **자기 메모리에 따로 모은다**. 침수흔적도(flood)는 여기서 받지 않는다 — gn-collect `safety_flood`(COLLECTORS.md) 또는 파이썬 판.

### 스위치(`server/src/live.rs` 공통 · `river.rs` · `its.rs` · `safety.rs`)

| 스위치(정확히 `1`) | 켜면 | 바깥 호출 · 쓰기 |
|---|---|---|
| `GN_RIVER` | `GET /api/river` 를 Rust 가 답한다(아직 못 받았으면 그 자리에서 한 번 — 파이썬 판처럼). 10분 수집(켠 지 20초 뒤 첫 수집). 상황판단회의 하천 수위도 Rust 메모리 | 홍수통제소 호출이 **두 배**(파이썬 판도 그대로 부른다). **쓰기 0** — 제원은 하루 한 번 받아 메모리, 홍수예보 기억(`river_fld`)은 처음 한 번 DB 를 읽고 그다음 메모리 |
| `GN_RIVER_CUTOVER` (+ `GN_WRITE=1`) | DB 설정 `river_fld` 와 `cache/river_info.json` 을 파이썬 판처럼 읽고 쓴다 | 파이썬 판도 쓰는 열쇠 · 파일 — 파이썬 판 하천을 끈 뒤에만(아래) |
| `GN_ITS` (**갈아타기 전용**: `GN_ITS_CUTOVER=1` · `GN_WRITE=1` · `GN_ITS_KEY` · `GN_RIVER=1` 이 없으면 뜨지 않는다) | `/api/river` 의 `road` 를 Rust 가. 15분 수집(첫 수집도 15분 뒤), 경남 호우특보 중에만 부른다 | DB `its_calls` 를 쓴다 — 월 1000건(950에서 멈춤)을 파이썬 판과 **같은 열쇠로** 이어 센다 |
| `GN_SAFETY` (**갈아타기 전용**: `GN_SAFETY_CUTOVER=1` · `GN_WRITE=1` · 키 하나 이상) | `GET /api/safety`, (+ `GN_WRITE=1`) `PUT /api/settings/slide`. 10분 수집(켠 지 40초 뒤) | DB `sd_calls_{fcst,pred,res}` 를 쓴다 — 키마다 하루 1000건(950 멈춤). 설정 `sd_slide` 는 쓰기 문 뒤 |
| `GN_SAFETY_FLOOD` | 침수흔적도를 다른 곳이 받고 있을 때 `keys.flood` 참 · `at.flood` = 파일 수정 시각 | 없음(읽기만) |
| 모두 꺼짐(기본) | 경로 표에 없다 → 오늘처럼 파이썬 판. 상황판단회의는 파이썬 판 `/api/river` 에 묻는다 | 바깥 0 · 쓰기 0(`live::tests::switches_off_forward_and_never_call_out` — 쓰기 스위치 있고 없고, 가짜 API 요청 0 · state 바이트 그대로) |

- 주소: `GN_RIVER_URL` · `GN_ITS_URL` · `GN_SAFETY_URL` — **loopback 만**. 진짜 주소는 `GN_*_LIVE=1` 과 글자 그대로일 때만:
  `https://api.hrfco.go.kr` · `https://openapi.its.go.kr:9443/disasterInfo` · `https://www.safetydata.go.kr/V2/api/`. 켰는데 이상하면 **뜨지 않는다**(`live::tests::switches_are_exact_and_refuse_what_could_be_live`).
- 키(환경변수로만, 키 파일은 읽지 않는다): `GN_RIVER_KEY`(HRFCO_KEY — 주소 길에 들어가 영숫자 `-._~` 만) · `GN_ITS_KEY`(ITS_KEY) ·
  `GN_SAFETY_FCST_KEY` · `GN_SAFETY_PRED_KEY` · `GN_SAFETY_RES_KEY`(SD_SLIDE_FCST_KEY · SD_SLIDE_PRED_KEY · SD_RESERVOIR_KEY). 오류 글 · 로그에서 날것 · URL 인코딩 꼴을 가린다(`live::hide` = 파이썬 판 keymask.hide).
- 시험용: `GN_*_EVERY`(초, `0` = 스스로 안 돎) · `GN_PARITY_KICK=1`(loopback 에서 `POST /api/_kick/{river,its,safety}` 로 수집 한 번 — 진짜 주소와 같이 켜면 뜨지 않는다). Dockerfile · 배포 스크립트에 넣지 않았다.
- **텔레그램** — 12-06 따로 `GN_RIVER_ALERT=1`(+ CUTOVER · 텔레그램) 뒤로 옮겼다(아래 '법령 · rhwp 감시 · 하천 알림 · 산림청 산사태정보시스템').

| 경로 | 스위치 | 메모 |
|---|---|---|
| `GET /api/river` | GN_RIVER | `river.status() \| {"road": …}`. road 는 GN_ITS 면 Rust `its.status()`, 아니면 **파이썬 판 `/api/river` 에 물어 그 road**(손님 쿠키 그대로 — `proxy::probe`). 로그인 · 받는 곳은 `ported::allowed`. 끝없는 수면 파이썬 판처럼 500(보안 머리 없이) |
| `GET /api/safety` | GN_SAFETY | `safety.status()`. 특보 스냅숏 · 호출 수 · sd_slide 가 파이썬 판이 예외를 낼 꼴이면 넘긴다 |
| `PUT /api/settings/slide` | GN_SAFETY + GN_WRITE | 쓰기 문(관리자) → mode 검사(400) → `sd_slide` 저장 → 받을 까닭이 있으면 fcst · pred 를 비우고 수집 → 상태. 저장 뒤 예외가 날 꼴이면 **쓰기 전에** 넘긴다. GN_WRITE 가 없으면 파이썬 판 — 그 응답은 파이썬 판 메모리 상태, Rust 는 다음 주기에 받는다 |

### 그대로 옮긴 것

- 하천: `pick`(경남 · 낙동강 위쪽 · 하굿둑 빼기 · 좌표 없는 곳 빼기) · `_st`(`_dms` · `gridproj.hr_xy` — `gridnum::hr_xy`, 파이썬 식 차례 그대로) · `stage` · `_near` · 추세 미리 받기(지점당 한 번, 8곳) ·
  `_push`(40개) · `_at`(±12분) · `_row`(정수 · 실수 · `round(x, 2)` · stale 은 `clock.now()`) · `fld_state`(소문자 열쇠 · ancdt 차례 · 해제 · 96시간) · 우리 지점 홍수예보 `fld` · `nfld` · `high`.
  제원 파일 유효성(`v == 2` · 24시간 · stations). 오류 글: httpx(상태 · 연결 거부 · 시간 초과는 **빈 글** · 끊김) · JSONDecodeError · KeyError(`'wlobscd'`) · strptime ValueError 글 — 키를 가리고 160자.
- ITS: `hoou`(any — 앞에서 참이면 뒤는 안 본다) · `calls`(이달 `ym`) · 950 멈춤 · 부르기 **전에** 수+1 · 쿼리 차례(quote_plus) · `resultCode != 0` · `parse`(`re.sub(r"^.*\]|호우경보")` · 경남 시군 이름 또는 경남 링크 · endDate · 시작 시각 새것부터, 같으면 들어온 차례) ·
  `link_lines`(표준노드링크 `server/data/geo/gn_links.json.gz`).
- 산사태 · 저수지(파이썬 판과 다른 둘, 2026-12-27): 호우 · 태풍 특보가 풀린 뒤 48시간은 예보 · 예측을 한 시간에 한 번 더 받고(`live::slide_after`), `on`(발령 중)은 내줄 때 발표 시각으로 다시 센다(`safety::still`).
- 산사태 · 저수지: `slide_mode` · `slide_why`(바다 빼고 호우 · 태풍, 가나다) · `_due`(주기 − 1분) · `_pages`(1000행씩, totalCount `int()`, body 가 dict · 글이면 열쇠 · 글자) · `parse_fcst` · `parse_pred` · `parse_res`
  (튜플 비교 · `float()` · `int()` · `// 24` · 72시간 · 오측 안내 글 지우기 · 200자) · 오류 글 `{코드} {errorMsg or resultMsg}` · `오늘 N건 — 내일까지 멈춤`.
- 정답 시험: 파이썬 판 함수를 바로 불러 잰 74사례(`server/src/live/truth.py` → `truth.jsonl` — keymask 9 · strptime 16 · `//` 10 · `_dms` 10 · `_sigun` 7 · stage 8 · pick · rows · fld_state · ITS 이름 7 · parse · fcst · pred · res).

### 알고 두는 차이 · 같음을 장담 못 하는 것

- **두 판이 따로 모은다**(하천) — 같은 순간의 값이 아니다. Rust `/api/river` 와 파이썬 판이 메모리로 쓰는 하천(AI 시군 보고 `ai.py` · 경남 보고 `aireport` · 판단 `terrain` · 넘어간 상황판단회의 · 시연 `snaps`)은 최대 한 주기(10분) 어긋날 수 있다.
- road 를 파이썬 판에 물을 때(GN_ITS 꺼짐) — 파이썬 판 `/api/river` 처리기는 키가 있고 아직 못 받았으면 홍수통제소를 한 번 부른다(상황판단회의 묻기와 같은 곁효과, 손님이 파이썬 판을 바로 부를 때와 같은 호출). 파이썬 판 HRFCO_KEY 를 지웠으면 없다.
- 파이썬 판이 예외를 낼 이상한 응답 꼴(글 아닌 코드 · ymdhm · 주소 · 시각, 묶음 이름, 실수 호출 수, i64 넘는 정수, ASCII 밖 숫자 글)은 Rust 도 그 수집을 실패로 보지만 **오류 글이 다르다**
  (`Rust 판은 다루지 않는 응답 꼴 — …`). 특보 스냅숏 · 호출 수 · 설정이 그런 꼴이면 ITS · 산사태 수집은 아무것도 바꾸지 않고 건너뛴다(파이썬 판도 예외로 끝난다 — 남는 값은 같다), 경로는 넘긴다.
- `float()` · `int()` · strptime 의 유니코드 숫자, 파이썬 `fromisoformat` 이 더 읽는 제원 파일 시각 꼴(Rust 는 다시 받는다), keymask `re.I` 의 유니코드 접기, utf-16/32 JSON, 환경 프록시, ConnectTimeout · chunked 끊김 글 — 조위와 같다.
- 하천 추세 미리 받기에서 관측소 코드에 주소 길에 못 넣는 글자가 있으면 Rust 는 그 수집을 실패로 본다(파이썬 판 httpx 는 인코딩해 부른다). 실제 코드는 숫자.
- 같은 dict 에서 NaN 을 같은 객체로 보는 비교(`now_fld != old`)는 같은 비트를 같게 본다(`live::py_eq`).
- 스케줄러: 파이썬 판 APScheduler(interval · coalesce)와 Rust 고리(시작 시각 + 주기)는 몇 초 어긋날 수 있다. 파이썬 판 `/api/river` 의 그 자리 수집은 잠금 없이 겹칠 수 있고 Rust 는 차례로.
- 산사태: `at.flood` 는 `GN_SAFETY_FLOOD=1` 일 때 파일 수정 시각(마이크로초) — 파이썬 판은 제가 받은 뒤에는 초까지(화면은 날짜만 쓴다). `err.flood` 는 Rust 에 없다.

### 갈아타기 조건(스위치를 운영에서 켜기 전에)

**하천**(GN_RIVER)
1. 켜기만 하면(파이썬 판도 그대로) 홍수통제소 호출이 **두 배** — 10분마다 목록 3 + 홍수예보 1(하루 576), 처음 · 다시 켤 때 높은 곳 추세 최대 8, 제원 하루 3. 홍수통제소 키의 한도는 확인하지 않았다 — 확인할 것.
2. 파이썬 판 하천을 끄는 길은 `SKIP_COLLECT=river`(12-06 고침 뒤 판 — 스케줄 · 첫 요청 · 키 넣기 수집을 끈다, 그 판 `river.status()` 는 `on=true` · 빈 rows) 또는 **HRFCO_KEY 를 그 판 키에서 지우기**(`on=false`). 어느 쪽이든 —
   파이썬 판이 메모리로 쓰는 곳(AI 시군 보고 · 경남 보고 · 판단 · 넘어간 상황판단회의 · 시연)에서 하천이 **조용히 빠지고**, 하천 텔레그램 알림도 멈춘다(Rust 는 옮기지 않았다).
3. 파이썬 판 키를 지운 **뒤에** `GN_RIVER_CUTOVER=1` + `GN_WRITE=1` — `river_fld`(해제를 못 받은 홍수예보 기억)와 제원 파일을 Rust 가 이어 쓴다. 그전에 켜면 두 판이 같은 열쇠를 잠금 없이 고친다.
4. 진짜 주소: `GN_RIVER_LIVE=1` · `GN_RIVER_URL=https://api.hrfco.go.kr` · `GN_RIVER_KEY` 를 배포 설정에만.

**ITS**(GN_ITS — 나란히 켜지 않는다)
1. 차례: ① 파이썬 판 키 파일에서 `ITS_KEY` 를 지우고 파이썬 판을 다시 띄운다(그 판 `its.run` 이 바로 끝난다 — 호출 0) → ② Rust 에 `GN_RIVER=1` · `GN_ITS=1` · `GN_ITS_CUTOVER=1` · `GN_WRITE=1` · `GN_ITS_KEY`(같은 키) ·
   `GN_ITS_LIVE=1` · `GN_ITS_URL=https://openapi.its.go.kr:9443/disasterInfo`. 두 판이 같은 키로 부르면 월 1000건을 둘이 깎는다(its.py 머리말).
2. 호출 수는 DB `its_calls`(`{"ym", "n"}`)를 그대로 이어 센다 — 같은 달이면 파이썬 판이 센 수에서 계속. 되돌릴 때는 Rust 를 끄고 ITS_KEY 를 되살린다.
3. road 는 `/api/river` 에만 나가므로 GN_ITS 는 GN_RIVER 와 같이만 뜬다.

**산사태 · 저수지**(GN_SAFETY — 나란히 켜지 않는다)
1. 차례: ① 파이썬 판 키에서 `SD_SLIDE_FCST_KEY` · `SD_SLIDE_PRED_KEY` · `SD_RESERVOIR_KEY` 를 지운다(침수흔적 `SD_FLOODMAP_KEY` 는 남겨 두면 파이썬 판이 계속 받는다 — 그러면 Rust 에 `GN_SAFETY_FLOOD=1`) →
   ② Rust 에 `GN_SAFETY=1` · `GN_SAFETY_CUTOVER=1` · `GN_WRITE=1` · 키 · `GN_SAFETY_LIVE=1` · `GN_SAFETY_URL=https://www.safetydata.go.kr/V2/api/`.
2. 호출 수 `sd_calls_*`(`{"ymd", "n"}`)를 이어 센다. 같은 키로 두 판이 부르면 하루 한도를 둘이 깎고, 같은 열쇠를 잠금 없이 고쳐 수가 빠진다.
3. 파이썬 판이 메모리로 쓰는 곳이 빈다: 상황판단 `judge`(산사태 예보 · 예측) · `terrain`(저수지) · 시연. 산사태 받기 설정을 Rust 로 하려면 `GN_WRITE=1`(위 '4단계 쓰기' 갈아타기 조건)도.
4. 다시 켜면 메모리가 비고 첫 수집에서 그날 받을 것(산사태는 특보 · '늘 받기' 때만)을 다시 받는다.

## 지도 설정 — `PUT /api/settings/map`(12-04, 쓰기 스위치 `GN_WRITE=1`)

- `server/src/mapset.rs` — gridview.put_setting 차례 그대로: `layer`(split · LookupError 글) → 참거짓 12개(`bool()`) → `vsrt_n` → `_CHOICES` 16개(dict 차례, `_TEXT` 는 int() 없이) →
  `acc_date`(`str(v or "")` · valid_date · **지금(clock, GN_NOW) 기준 7일 앞 0시 ~ 지금** 창) → 날짜 지정인데 acc_date 없음 → `aws_off`(300곳 · id 1~80자 · 이름 40 · 시군 10 · org · 같은 id 는 처음 자리 마지막 값) →
  `shows`(_clean_shows — 30개 · 이름 strip 30자 · 화면 1~40 · 종류 · sec 3~900 · b · h/n/d 범위 · sc · 같은 이름) → `overlays`(부분 목록 · 차례 지키며 겹침 빼기) → `json.dumps(ensure_ascii=False)` 바이트로 저장, `{"map": cur}`.
  오류 글의 tuple 표기(`(10, 20, 30, 60)` · `('max', 'mean')`)까지. 표 · 기본값 차례는 시험이 app/gridview.py 글과 견준다(`mapset::tests::tables_match_source`).
- 정답 시험: 파이썬 판 put_setting 으로 잰 53사례(`server/src/mapset/truth.py` → `truth.jsonl`)를 저장 글 바이트 · 오류 글까지(`same_as_python_put_setting`).
- :8000 으로 넘기는 것(아무것도 쓰기 전): **`map` 줄이 없거나 못 읽는 JSON** — 파이썬 판 `get_setting` 이 기본값 **객체 그 자체**(`SETTING_DEFAULT`)를 돌려주고 put_setting 이 그것을 고친다.
  도중에 400 이 나면 파이썬 판 프로세스의 기본값만 바뀐 채 남는다(파이썬 판 버그 — 아래 '나중에'). Rust 가 답하면 그 곁효과가 없으므로 그 경우는 파이썬 판에 맡긴다(처음 저장 한 번이 파이썬 판).
  그 밖: dict 아닌 저장 값 · 소수 든 저장 값 · `int()` 가 TypeError(None · 묶음) · ValueError 글(숫자 아닌 글 — 글에 repr 이 든다)을 낼 값 · 공백 · `+` · 유니코드 숫자 든 글 ·
  `str()` 에 파이썬 repr 이 드는 layer · 이름(소수 · 묶음) · 유니코드 숫자 날짜 · 초단기 번호.
- 비교: 위 '조위' 와 같은 실행 — 줄 없음(처음 저장 · 파이썬 판) → 파이썬 판이 잰 53사례 → 넘기는 것 16 + 본문 6(JSON 아님 · 목록 · NaN · text/plain · 빈 것 · 같은 이름 둘) →
  권한(도 · 시군 403 · 로그인 없음 401 · Origin · 이 컴퓨터 · gzip) → 저장된 줄이 이상함 8가지 × 2. **켬 100/0(Rust 71) · DB 설정 글 94번/0**, 끔 100/0(Rust 0).

## AI · 위키 읽기 — 위키 폴더를 같이 읽기(12-05, **스위치 꺼짐이 기본**)

12-05 사용자 결정: 파이썬 판의 위키 폴더를 Rust 컨테이너에 **읽기 전용**으로 붙여 두 판이 같은 파일을 읽는다.

### 스위치(`server/src/wiki.rs`)

- `GN_AI_WIKI=1`(정확히 이 글)일 때만 아래 경로를 경로 표에 붙인다. 꺼져 있으면 경로 표는 오늘과 같다(fallback 이 :8000 으로).
  켜면 `GN_WIKI` 가 **있어야** 뜬다 — 파이썬 판 `GN_WIKI` 와 같은 글, 같은 폴더를 같은 경로에 붙인 것(정리된 절대 경로만 — 파이썬 `str(Path(..))` 과 같게).
  `GN_WIKI_DEFAULT` = 파이썬 판 `ai.DEFAULT_WIKI`(그 프로세스의 설치 경로 · 홈으로 정해진다, 도커는 `/root/obsidian/재난`) — 없으면 `/api/settings/ai-wiki` 만 :8000.
  Dockerfile · 배포 스크립트에 스위치를 넣지 않았다.
- Rust 는 파이썬 판의 환경변수를 볼 수 없다 — "같은 폴더" 는 **운영자의 약속**(두 배포 스크립트가 같은 호스트 폴더를 `/wiki` 로, `GN_WIKI=/wiki`)이다.
  Rust 가 확인하는 것: DB 설정 `ai_wiki` 가 비어 있음(`str(v or "").strip()` 이 빈 글 — 아니면 파이썬 판은 그 폴더를 읽는다 → :8000).
- 배포(`deploy/unraid/deploy.sh`) — 표지 파일이 있을 때만 위키를 붙인다(스위치는 넣지 않는다. 붙이기만으로는 아무 경로도 바뀌지 않는다):
  - 붙이기: `touch /mnt/user/appdata/gn-monitor-rs/wiki.ro && bash /mnt/user/appdata/gn-monitor-rs/repo/deploy/unraid/deploy.sh`
  - 떼기: `rm -f /mnt/user/appdata/gn-monitor-rs/wiki.ro && bash /mnt/user/appdata/gn-monitor-rs/repo/deploy/unraid/deploy.sh`
  - 붙이면 `-v /mnt/user/appdata/hermes-agent/knowledge/재난:/wiki:ro -e GN_WIKI=/wiki -e GN_WIKI_DEFAULT=/root/obsidian/재난`(폴더가 없으면 경고만).
    표지가 없으면 `docker run` 인자는 앞 판과 글자까지 같다(가짜 docker 로 확인 · `bash -n`). 자동 갱신(updater.sh)이 돌려도 표지가 없으면 바뀌는 것이 없다.
  - Rust 컨테이너는 65534 사용자 — 못 읽는 파일 · 폴더는 넘긴다(권한 오류를 파이썬 판 오류 글로 흉내 내지 않는다: 파이썬 판은 root 라 읽는다).

| 경로 | Rust 가 답하는 때 | 넘기는 때(:8000) |
|---|---|---|
| `GET /api/ai/rules` | 판정값 CSV(`data/판정값.csv`)가 있고 mtime · ctime 이 12초보다 오래됨 | CSV 없음(파이썬 판은 앞에 읽은 값을 5초 동안 내기도 한다) · 막 바뀜(파이썬 판 5초 기억 두 겹) · 64KB 넘음 · NUL · 값이 ASCII 아님(`isdigit` · repr) · 16자리 넘는 수 · 항목 칸 빠진 줄(파이썬 판 500) · 못 읽음 |
| `GET /api/ai/ladder-list` | 위와 같음(규칙 글 — `ladders` 를 빈 줄로 대조한 것) | 위와 같음 |
| `GET /api/ai/sigunstage` | 위 + 특보 스냅숏 · 설정 `sigun_stage_over` 가 분명한 모양 | 이름 · 시군이 글이 아님 · 목록 아닌 groups · 깨진 스냅숏 · 묶음 아닌 참 설정 · 글 아닌 바꾼 시각(파이썬 판 TypeError) · 짝 없는 서로게이트 |
| `GET /api/settings/ai-wiki` | `GN_WIKI_DEFAULT` 가 있음 | 폴더에 바로가기 · `.md` 폴더 · 점으로 시작하는 `.md` · UTF-8 아닌 이름 · 못 여는 폴더(파이썬 `rglob` 판마다의 갈래) · `exists()` 가 조용히 넘기지 않는 오류 |
| `GET /api/wiki/page` · `src` | Rust 가 넘긴 `POST /api/ai/wiki/reset` 이 200 으로 끝난 뒤로 모든 폴더(+ page 는 그 글)의 ctime 이 그 앞(2초 여유) · 이름이 하나 | 비운 적 없음 · 그 뒤 바뀜 · 같은 이름 둘(rglob 차례) · 404 · 422 · UTF-8 아님(page 500, src 는 대체 글자) · 닫는 `---` 없음(page 500) |

### 왜 이렇게 좁나 — 파이썬 판 기억

- `ai.wiki_source` 5초 · `ai.rules` 5초(seen) + (경로, mtime) 열쇠 → CSV 가 바뀐 뒤 12초까지는 넘긴다. **mtime 이 그대로인 채 글만 바뀐 CSV**(손으로 `touch -d` 등)는
  파이썬 판이 계속 옛 값을 낸다 — Rust 는 새 값. 운영 위키는 git · rsync 로 바뀌어 mtime 이 바뀐다고 보고 남긴 구멍.
- `aireport._index`(위키 목록)는 `lru_cache` — **비울 때까지**(`/api/ai/wiki/reset` · `PUT /api/ai/sigunstage` · 폴더 바꾸기 · 다시 켜기) 그대로다.
  `page()` 머리말도 이름마다 기억한다. 그래서 Rust 는 '비운 시각 S 뒤로 폴더가 바뀌지 않았다'(이름이 들고 나면 그 폴더 ctime 이 바뀐다)를 증명으로 쓴다 —
  파이썬 판 기억은 S 뒤에 채워졌으니 지금 폴더와 같다. S 는 Rust 가 넘긴 비우기만 안다(파이썬 판에 바로 보낸 비우기 · 재시작은 모른다 — 더 보수적일 뿐).
  남는 구멍: 비우기 직전에 시작한 목록 만들기(rglob 수 ms)가 비운 뒤에 기억에 들어가고 그 사이 폴더가 바뀐 경우.
  운영에서 Rust 가 위키 글을 답하게 하려면 위키를 맞춘 뒤 비우기를 **:8002 로** 보낸다(`tools/sync_wiki.sh` 의 `$DASH`).
- 설정 `ai_wiki` 를 DB 에 직접 고치면 파이썬 판은 5초 동안 옛 폴더를 쓴다(PUT 은 기억을 비운다) — Rust 는 그 5초를 모른다.
- 파이썬 판 시각 `datetime.now()`(바꾼 단계 24시간 · 할 일) — Rust 는 이 컴퓨터 시계(`GN_NOW` 아님). 분 경계에 걸리면 한 분 차이.
- 운영 파이썬 판은 3.14.3, 비교는 3.13.5(`/work/repos/monitoring/.venv`) — 3.14 를 받을 길(PyPI)이 바깥이라 돌리지 않았다. 판마다 다를 수 있는
  `rglob` 갈래(바로가기 · md 폴더 · 점 파일)는 넘기는 쪽으로 막았다.

### 그대로 옮긴 것

`csv.DictReader`(excel 꼴 — `_csv` 상태 기계, `newline=""` 줄 나누기, 빈 머리 줄 · restkey · restval, 같은 항목은 뒤 것; 파이썬 3.13 으로 잰 616가지와 같음 —
`wiki/csv_cases.json`), `rules` 의 오류 글 차례(빠짐 → 양의 정수 아님 → 겹침이면 전부 기본값), `ladder_list` 정렬(안정), `sigun_stages`(시군 매뉴얼 표 ·
거제 준용 · 예비특보 · 사람이 바꾼 값 24시간), `do_stage`(호우 · 대설 중 높은 쪽 — 같으면 호우), `_snow_siguns`(세부구역 반 이상 · 'OO군' 통째 · `canon_reg` · `sigun_of`),
`wiki_check`(md 수 — `.obsidian` 뺌, 뿌리 경로 조각 포함), `_index`(`.obsidian` · `_install` · `raw` 뺌), `page`(보편 줄바꿈 `read_text` · `split("---", 2)` ·
`re.search(rf"^{k}:\s*(.+)$", re.M)` 의 되짚기까지 · `strip()` 의 \x1c–\x1f), `wikiedit.src`(바이트 sha256 · `\r\n` 만 바꿈 · `no-store`),
`task_key`(`re.sub(r"\[\[|\]\]", "")` 왼쪽부터 + SHA-1 앞 12자 — 새 상자 없이 FIPS 180-4 를 직접, hashlib 값으로 시험), `set_tasks`.

### `PUT /api/ai/task`(쓰기 스위치 `GN_WRITE=1`)

파이썬 판 `set_tasks` 는 DB 설정 `task_done` 하나만 쓰고 다른 기억을 비우지 않는다(보고는 `tasks_done()` 을 매번 읽는다) — 그래서 옮겼다.
400 두 글은 DB 를 읽기 전에. 넘김: 글 아닌 text 중 `str()` 이 파이썬 표기가 필요한 것(소수 · 묶음), 저장 값이 못 읽는 글 · 묶음 아닌 참 값 · 글 아닌 at(파이썬 판 500) · 소수.

### `POST /api/wiki/note`(쓰기 스위치 `GN_WRITE=1` **과** 위키 스위치)

위키에는 쓰지 않는다 — 파이썬 판 `wikiedit.note` 처럼 `state/wiki_requests/<YYYYmmddHHMMSS>_<지문 8>.json` 을 쌓고(claude-dev wiki-queue 가 반영) 폴더 755 · 파일 644 ·
`.tmp` 뒤 바꿔 넣기, 글은 `json.dumps(ensure_ascii=False, indent=1)` 바이트 그대로. 갈래 차례: 빈 글(ASCII 공백만) · 3MB 넘음 400 → (위키 목록이 비운 뒤 그대로일 때만)
지금 글과 같음 `{"same": true}` → 지문 다름 409(지금 글 src 를 담아) → 요청 파일. 누구 = `name or login or "?"`(이 컴퓨터는 `이 컴퓨터`) 앞 20자, 관리자면 `auto`.
넘김: 위키 스위치 꺼짐 · 없는 이름(404 — 파이썬 판 목록 기억) · 같은 이름 둘 · UTF-8 아닌 글(대체 글자) · 목록이 비운 뒤 바뀜 · `str()` 표기가 필요한 값.
파이썬 판 `_LOCK` 은 프로세스 안에서만 — 두 판이 같은 초에 같은 글을 내면 같은 이름 파일을 서로 덮는다(글은 같고 누구 · auto 만 다를 수 있다 — 파이썬 판 둘을 같이 돌려도 같은 구멍).

### 안 옮긴 것 · 까닭

- `/api/ai/situation` · `watch` · `report` · `/api/judge`(+ 2분 미리 계산 `judge.warm` · 5분 알림 `aiwatch.run`): 위키 안의 파이썬 코드 `tools/lookup.py` 를 불러 돌린다 —
  12-06 그 코드를 Rust 로 옮기고 판(sha256)을 못 박았다(아래 '판정 묶음'). 남은 막이는 이 서버 API 자기 호출(30초 기억) · 판정 · 근접 목록 기억 · 하천 · 조위 · 산사태 · 지구 좌표 메모리.
  12-06 파이썬 판 `GN_AI_NOCACHE` 로 situation · watch 를 옮겼다(아래 '상황판단 · 근접 목록'). report · judge · 두 주기 일은 아직.
  emdwin · ante 는 12-06 옮김. 회의 보고서 중 '특보지역현황'은 `judge._BC` 로 :8000('과거사례'는 옮김).
- `/api/ai/ask`(LLM): `claude -p`(CLI, 구독 토큰) · Anthropic API · OpenAI 호환 · 로컬 llama-server 중 고른다. CLI 의 답 · 오류 · 시간을 흉내 낼 가짜를 만들 수 없고
  (진짜 CLI 를 띄우는 것은 이번 규칙 밖) 30회/10분 반복 제한도 파이썬 판 것 — :8000.
- ~~`/api/ai/alert-test` · `/api/settings/ai-alert`~~: 텔레그램 키를 파이썬 판은 키 파일(`config/api_keys.txt`)에서 읽는다 — Rust 는 키 파일을 읽지 않으므로 '키 있음'이 같은지 모른다.
  → 12-06 5분 알림과 함께 `GN_AIWATCH=1` 뒤로 옮겼다(그때 보내는 쪽이 Rust 라 '준비'는 Rust 의 텔레그램 설정이 맞는 답 — 아래 'AI 기준 근접 알림').
- `/api/settings/ai-llm(/start)`: `llm.ping`(그 PC 의 llama-server · 설정 주소) · 프로세스 띄우기.
- `PUT /api/ai/sigunstage` · `PUT /api/settings/ai-wiki` · `POST /api/ai/wiki/reset`: 파이썬 판 위키 · 보고 · 근접 목록 기억을 비운다 — Rust 가 쓰면 파이썬 판에 옛 기억이 남는다.
  ai-wiki 는 그 PC(127.0.0.1)에서만 받는다.

## 판정 묶음 — 위키 `tools/lookup.py` 를 Rust 로 · 읍면동 창 · 회의 과거사례(12-06)

12-06 사용자 물음: "판정 묶음이 위키 폴더의 파이썬 코드를 불러서 못 옮긴다면, 그 코드를 Rust 로 다시 쓰면 되지 않나?" — **된다.**
`tools/lookup.py` 는 44줄짜리 읽기 전용 CSV 거르기다. 옮겼고, 위키가 코드를 고치면 Rust 가 저절로 물러나게 판(sha256)을 못 박았다.
그러나 판정 묶음을 막는 것은 이제 위키 코드가 아니라 **파이썬 판 프로세스의 기억(자기 호출 30초 · 판정 150초 · 근접 목록 120초 · 보고 120초)과 메모리 값(지구 좌표 · 하천 · 조위 · 산사태)** 이다 — 아래 '아직 못 옮긴 것'.

### `wiki::lookup` — 옮긴 판일 때만(`server/src/wiki/lookup.rs`)

- `lookup_sites(vault, sigun, emd, kind)` 그대로: `csv.DictReader`(utf-8-sig · 빈 줄 · restval None · 같은 머리 이름은 뒤 자리 · 빈 첫 줄이면 빈 머리),
  `시군` · `읍면동` 글자 그대로 견줌(정규화 없음), landslide 열 가지, `Counter(유형)` 처음 나온 차례, `omitted_fields`, 상수 글.
- **판 못 박기**: 옮겨 온 판의 사본 `wiki/lookup_ported.py.txt`(위키 것과 바이트가 같다)와 `PORTED` sha256(`19175a5a…`)을 시험이 서로 견준다.
  `Code::check` 가 참일 때만 쓸 수 있다 —
  1. 붙인 위키의 `tools/lookup.py` 바이트가 `PORTED` 중 하나.
  2. 파이썬 판은 불러온 모듈을 **비울 때까지**(`_lookup_load` lru_cache — `POST /api/ai/wiki/reset` · 폴더 바꾸기 · 다시 켜기) 그대로 쓴다 →
     Rust 가 넘긴 비우기가 200 으로 끝난 뒤로 `tools/lookup.py` 와 `tools` 폴더의 ctime 이 그 앞(2초 여유) — 위키 글 읽기와 같은 증명.
  3. `tools` 안에 `lookup.py` 말고 `lookup` 으로 불릴 수 있는 것(패키지 폴더 · `lookup*.so` · `lookup.pyc` · 바로가기)이 없다(파이썬 import 차례).
  - 남는 구멍: 내용만 바꾸고 mtime · 크기를 그대로 둔 `lookup.py` 는 파이썬 판이 `__pycache__` 의 옛 바이트코드를 쓸 수 있다(판정값 CSV 와 같은 꼴의 구멍).
- 넘김(파이썬 판이 예외를 낼 꼴): 머리 줄 없음(TypeError) · 맞는 줄에 필요한 칸이 머리에 없음(KeyError) · 모르는 kind(ValueError) · UTF-8 아님.
  장담 못 함: NUL(파이썬 3.11 부터 읽는다 — 운영 3.14 는 재지 않았다) · 필드 한도(131072) 근처.
- 부르는 경로: 상황판단 `/api/ai/situation` · 근접 목록 `/api/ai/watch`(12-06 — 아래 '상황판단 · 근접 목록'). 위키 우려지역 CSV 를 직접 읽는 경로(현장 회신 · 지구 필지)는 원래 lookup 을 안 쓴다.

### `GET /api/ai/emdwin` · `/api/ai/ante`(스위치 없음 — 격자 읽기, `server/src/gridcalc/emdwin.rs`)

| 경로 | Rust 가 답하는 때 | 넘기는 때 |
|---|---|---|
| `/api/ai/emdwin` | `basis` 가 `aws` 가 아니고(빈 글 · 모르는 글도 격자) `pts` 가 없거나 `0` | `basis=aws`(AWS 면 IDW — 안 옮김) · `pts` 가 0 아님(지구 좌표 `geocode.exact()` 가 파이썬 판 메모리) · 404(정시 격자 없음) · 못 읽는 격자 파일 · 같은 이름 둘 · 깨진 %XX |
| `/api/ai/ante` | 늘(쿼리는 보지 않는다) | 404 · 못 읽는 파일 · 받은 정시가 다 사라짐(파이썬 판 IndexError) |

- `gridview.emd_windows`(1 · 3 · 12 · 24 · 48시간 — 정시 60분 격자를 차례로 더하고 지금 칸 일강수 증분, 15분은 마지막 obs15) · `emd_antecedent`(120시간, 빠짐 3 까지)와
  `_emd_max`(`gridnum::emd_max` — 번호 작은 차례, 결측 칸 빼기), 줄 차례는 파이썬 dict 처음 나온 차례, `round(v, 1)`.

### 상황판단회의 '과거사례'(특보 시군이 있을 때 — 위키 스위치 뒤, `server/src/meeting/past.rs`)

- 전에는 특보 시군이 있으면 '과거사례' 묶음을 켠 회의는 :8000 이었다. 그 묶음은 판정 캐시를 안 쓰고 위키 CSV 둘(`경남 풍수해 사건 이력.csv` · `경남 풍수해 사건×시군 피해.csv`)만
  읽는다(파이썬 판도 기억하지 않는다) → `GN_AI_WIKI=1` 이고 설정 `ai_wiki` 가 빌 때 Rust 가 만든다(`GN_REPORTS` · `GN_WRITE` 는 원래대로).
- 그대로 옮긴 것: A 등급 사건(같은 event_id 는 뒤의 것) · 시군 줄 · 피해액이 참인 것 → (종류 맞음 먼저, 피해액 큰 차례 — 안정 정렬), 첫째 줄 + 둘째 줄,
  `_event_label`, `f"{x:,.1f}"` · `:g`, `1시간 최대 … (지점)` · `24시간` · `산사태 복구` · `특별재난지역`, 끝 줄의 위키 자료 날(피해 CSV mtime, 이 컴퓨터 시간대 — 없으면 `-`),
  종류 = 옵션 `kinds`(없으면 호우) 가운데 KINDS + 특보 이름에 든 KINDS.
- 넘김: '특보지역현황'도 켬(판정 캐시 `judge._BC` — 그대로) · 파이썬 판 500 꼴(이력에 event_id 칸 없음 · 재해유형이 짧은 줄 None · UTF-8 아님 · 짧은 줄 event_id) ·
  `float()` 이 달리 읽을 수 있는 숫자 글(공백 · 지수 · 밑줄 · `+` · nan · 유니코드 숫자 — Rust 는 `-`? 숫자 · 점 하나만) · 8글자인데 ASCII 아닌 사건 날 ·
  CSV 를 읽을 권한 없음(파이썬 판은 root — OSError 를 빈 목록으로 본다) · 위키 스위치 꺼짐 · 다른 폴더 설정.

### 아직 못 옮긴 것 — 막는 것과 필요한 것

| 무엇 | 막는 것(위키 코드가 아니다) | 옮기려면 |
|---|---|---|
| ~~`GET /api/ai/situation`~~ | 12-06 옮김 — 파이썬 판 `GN_AI_NOCACHE=1`(runtime.json `ai_nocache`)일 때만 Rust 가 답한다(아래 '상황판단 · 근접 목록') | 켜기: 파이썬 판 배포 + 스위치(사용자) |
| ~~`GET /api/judge` · `/r/{token}/gauge`~~ | 12-06 옮김 — 상황판단과 같은 조건(파이썬 판 `ai_nocache`), 지구 좌표 · AWS 면은 파이썬 판에 묻는다(아래 '판정 · 현장 링크 판정'). 운영 파이썬 판은 더 배포하지 않으므로(12-06 사용자 결정) 운영에서는 늘 넘긴다 — 갈아타기용 | 갈아타기 때: 같은 절 '갈아타기 때' |
| ~~`GET /api/ai/watch`~~ | 12-06 옮김 — 상황판단과 같은 조건 | 같다 |
| ~~`GET /api/ai/report`~~ | 12-06 옮김 — `ai_nocache` 또는 `GN_AI_REPORT_FRESH=1` 일 때만(아래 'AI 보고'). 운영 파이썬 판(d14669a)에서는 넘김 | 갈아타기 때 fresh 스위치 |
| ~~`GET /api/bivar`~~ | 12-06 옮김(위키 스위치 뒤 — 아래 '두 변수 판단') | 사례(`case=`)는 넘김 |
| `GET /api/districts` · `all` · `geo` | 지구 좌표 `geocode.POS` · `APPROX` · `SRC`(메모리) — 판정 묶음과 상관없다 | 위 geocode 줄 |
| 회의 '특보지역현황'(특보 시군 있음) | `judge._BC` 의 경남 전체 판정(가장 최근) — 묻는 길이 없다(`/api/judge` 를 부르면 새로 센다) | 판정 셈은 12-06 Rust 로 왔다 — 갈아타기 때 Rust 판정(`situation::judge::build`)을 그 자리에서 부른다 |
| ~~주기 일 `aiwatch`(5분)~~ · `judgewarm`(2분) | aiwatch 는 12-06 옮김(`GN_AIWATCH=1`, 아래 'AI 기준 근접 알림' — 막이 ①②③을 그 절에서 푼 대로). judgewarm 은 `GN_AI_NOCACHE=1` 이면 헛일(기억이 없다) — 옮길 것이 없다, 파이썬 판에서 끄기만(`SKIP_COLLECT=judgewarm`) | 갈아타기: 아래 절 |
| `/api/ai/ask` | LLM CLI(`claude -p`) · API — 같은 답을 내는 가짜를 만들 수 없다 | 그대로 :8000 |

## 상황판단 · 근접 목록 — 파이썬 판 시간 기억 끄기(GN_AI_NOCACHE, 12-06)

판정 묶음을 막던 것은 파이썬 판 프로세스의 **시간 기억**이었다(자기 호출 30초 `ai._GET` · 우려지역 `ai._LK` · 판정 60/150초 `judge._C` · `_BC` ·
근접 목록 120초 `aiwatch._SNAP` · 보고 120초 `aireport._TTL`). Rust 가 지금 센 값과 파이썬 판의 2분 전 값이 다를 수 있어 같은 답을 장담 못 했다.
파이썬 판에 운영자가 그 기억을 끄는 스위치를 넣고(monitoring `rs-judge-support` 396b5eb — **배포 · 켜기는 사용자가**), Rust 는 꺼졌다고 적혀 있을 때만 답한다.

### 파이썬 판 고침(`app/ai.py` · `judge.py` · `aiwatch.py` · `aireport.py` · `main.py` · `tests/test_ai_nocache.py`, 시험 375 → 388 통과)

- `GN_AI_NOCACHE=1`(정확히 이 글)이면 위 여섯 기억을 쓰지 않고 요청마다 지금 값으로 센다. `judge._BC` 의 '같이 온 요청끼리 한 번 세기'(이 요청이 온 뒤에 센 값)는 그대로.
  위키 목록(`aireport._index` 등 — 비우기로 맞춤) · 판정값 CSV 5초(mtime) · lookup 모듈(비우기)은 그대로 — Rust 의 기존 증명이 맡는다.
- `state/runtime.json` 에 `ai_nocache`(참 · 거짓)를 더 적는다. 켜면 뜰 때 로그 한 줄.
- **배포하면 운영에서 바뀌는 것**: 스위치 없이(지금 배포) 배포하면 답 · 기억은 전과 같고, runtime.json 에 `"ai_nocache": false` 한 칸이 늘 뿐이다.
  스위치를 켜면: 상황판단 창 · 근접 목록(지도 표식, 화면이 자주 묻는다) · 보고 · 판정이 요청마다 새로 센다 — 파이썬 판 CPU 가 는다
  (근접 목록 한 번 = 경남 개관 + 특보 · 비 있는 시군 최대 8곳 상황판단, 판정(`/api/judge` 경남 전체 시간별)은 수 초~수십 초짜리를 매번).
  2분 미리 계산(`judgewarm`)은 기억이 없으니 헛일이 된다 — 켤 때 `SKIP_COLLECT=judgewarm` 을 같이 둘 것. 기상청 등 바깥 호출은 늘지 않는다(자기 API 만 다시 부른다).

### Rust(`server/src/situation.rs` · `situation/{cond,ladder,num,text,watch}.rs`)

| 경로 | Rust 가 답하는 때(모두) | 넘기는 때 |
|---|---|---|
| `GET /api/ai/situation` | 위키 스위치(`GN_AI_WIKI=1`) · runtime.json 이 90초 안이고 `ai_nocache: true` · 하천 · 조위 · 산사태 스위치(GN_RIVER · GN_TIDE · GN_SAFETY) 꺼짐 · 판정값 CSV 증명(`sure_rules`) · lookup 판 증명(`Code::check`) · `sigun` 하나 · `k` 가 짧은 십진 글 | `base`(시험용 다른 서버) · 애매한 `k`(지수 · 공백 · 음수 · 점으로 끝남) · 같은 이름 둘 · 제어 글자 · 우려지역에 빈 칸(None) · emdwin 404 · 파이썬 판이 예외를 낼 꼴 · 하천 · 조위 · 산사태 값의 애매한 모양 |
| `GET /api/ai/watch` | 위와 같음(쿼리 없음) | 쿼리 있음 · 위와 같음 · 경남 18시군 우려지역 중 하나라도 예외 · 적설 스냅숏 모양이 애매함 |

- 자기 호출 여섯은 Rust 가 이미 옮겨 비교한 셈을 직접 부른다: `gridcalc::Asked::{emdwin, ante, shrt_sigun}`(404 와 '넘김'을 가른다 — 파이썬 판은 ante · 단기 404 를 빈 값으로 넘어간다) ·
  `forecast::forecast` · `ai::short_emd` · 특보 스냅숏(파이썬 `json.loads` 그대로 — `cpyjson`). 한 읽기 묶음(트랜잭션) 안에서 읽는다.
- 하천 · 조위 · 산림청 산사태는 **파이썬 판에 묻는다**(`GET /api/river` · `/api/tide` · `/api/safety`, 손님 쿠키 그대로 — 회의와 같은 길). 셋 중 하나라도 200 dict 가 아니면 넘긴다.
- 그대로 옮긴 것: `conditions` · `site_groups` · `site_prog`(대피기준 글 읽기 — 아래), `_st` · `_all` · `_part` · `_eta` · `_gap` · `gap_text` · `_riv` · `_fld` · `ladders`(3대 유형 19줄, basis),
  `river_of`(기준 수위 30m 미만 · 저수지 빼기 · (단계, -gap) 최대 · 댐 · 보) · `flood_of`(낙동강 위쪽 빼기 · (-lv, at) 정렬 · 시군 또는 주의 지역) · `judge.slide_of` · `_pred_lv`(2시간 · `fromisoformat`),
  `outlook`(특보 · 예비특보 · 단기예보 · 초단기, 무게 `0.5**(age/3)` 의 `round(…, 2)`) · `outlook_text` · `river_text` · `river.fld_text` · `tide.of_sigun` · `tide.text`(대조기 글) · `do_text` · `brief`,
  `aiwatch._scan`(도 단계 · 대설 5 · 20cm · 70% + 지금 눈 · 관심 시군 8곳 · 시군 지구 기준 70%↑) · `snapshot`(차례 · 시군 묶음 · `stages` · `do`), `aireport.overview` 가운데 근접 목록이 보는 것(시군 줄 세우기 · 관심 시군 고르기 — outlook 은 예외 여부만 본다).
- 파이썬 숫자 그대로(`situation/num.rs`): int · float 를 가른다(`round(x)` 은 int · `round(int, 1)` 은 int · `max(x, 0)` 은 앞의 것 · `sum([])` 은 int 0, 실수 합은 3.12+ 보정 합), 글은 `repr` · `:g` · `:+g` · `.2f`.
- **대피기준 글 읽기(`situation/cond.rs`)**: 파이썬 정규식 `_COND` · `_COND_H` 에는 앞뒤 보기(`(?<![가-힣])` · `(?!\s*\d+\s*h)` · re.I `(?![a-z])`)가 있다 — `regex-automata`(이미 tracing-subscriber 가 쓰던 상자, Cargo.lock 에 새 상자 없음 — 의존 줄 하나)에는 없다.
  앞뒤 보기를 뺀 식으로 가장 왼쪽 맞음을 찾고 손으로 확인해 아니면 그 시작 다음 글자부터 다시 찾는다(한 시작 자리에서 ㎜ 앞 숫자 자리는 하나라 파이썬 되짚기가 다른 갈래로 맞을 길이 없다).
  `\s` 는 파이썬 `isspace` 글자(\x1c–\x1f · 유니코드 19자)를 그대로 적었고 `\d` 는 ASCII 만 — ASCII 아닌 숫자 글자가 든 기준은 넘긴다. re.I `[a-z]` 의 İ ı ſ K 도 적었다.
  정답: 파이썬 판 `ai.conditions` · `site_groups` 를 바로 부른 1553가지(`situation/cond_truth.py` → `cond_cases.json`, 위키 원문 꼴 토막을 섞음) — 어긋남 0.
  음성 대조: 뒤 보기 확인을 끄면 · 앞 보기(한글 뒤 '강우량')를 끄면 둘 다 실패.
- 시각: 상황판단의 '지금'은 emdwin `tm`(격자), 초단기 · 단기예보 · 산림청 2시간 · 근접 목록 `at` 은 `clock::now`(GN_NOW), 도 단계 사람 값 24시간은 이 컴퓨터 시계(파이썬 `datetime.now()`).

### 알고 두는 차이 · 같음을 장담 못 하는 것

- 파이썬 판은 자기 API 여섯을 차례로 부르고 메모리 셋을 그 자리에서 읽는다 — Rust 는 DB · 격자를 한 읽기 묶음에서 읽고 메모리 셋은 먼저 묻는다. 그 사이(수 ms~수십 ms)에 수집기가 쓰면 두 판은 '조금 다른 순간'의 값을 쓴다(다른 옮긴 읽기와 같은 꼴).
- 하천 첫 수집 전(`river._LIVE["at"]` 비고 키가 있음)에는 Rust 가 묻는 `/api/river` 가 파이썬 판의 첫 수집을 부른다(회의와 같은 구멍 — 뜬 뒤 20초 안).
- 운영 파이썬 판은 3.14, 비교는 3.13 — 대피기준 정규식 · `fromisoformat` · `float` 셈은 3.13 으로 쟀다. `0.5 ** x`(전망 무게)는 두 판 모두 이 컴퓨터 libm `pow`.
- 판정값 CSV · 우려지역 CSV 를 mtime 그대로 둔 채 글만 바꾸면 파이썬 판은 옛 값을 쓸 수 있다(위키 읽기 · lookup 과 같은 구멍). `GN_AI_NOCACHE=1` 이면 우려지역은 매번 다시 읽는다.
- 넘기는 갈래는 넓게 잡았다(파이썬 판이 그대로 셀 수 있는 꼴도 넘김): 정수 아닌 하천 단계 · 음수 조위 단계 · 숫자 아닌 기준 칸 · 글 아닌 시각 · 'HH:MM' 이 아닌 콜론 시각 · 홍수예보 발표 시각이 글이 아님 · 경남 18시군 중 하나라도 우려지역 조회 예외(근접 목록).

### 갈아타기 조건(Rust 가 답하게 하려면)

1. 파이썬 판이 이 고침(396b5eb) 뒤 판이고 **배포에 `GN_AI_NOCACHE=1`**(배포 스크립트 — 사용자 결정, CPU 가 는다 · 위 '배포하면'). 같이 `SKIP_COLLECT=judgewarm` 을 권한다.
   runtime.json 에 `"ai_nocache": true` 가 30초마다 적히는지 본다. 없거나 거짓이면 Rust 는 두 경로를 넘긴다(오늘과 같은 답).
2. Rust 에 `GN_AI_WIKI=1` + 위키 붙이기(위 'AI · 위키 읽기' 조건 그대로) · 위키를 맞춘 뒤 비우기를 **:8002 로**(lookup 판 증명).
3. Rust 의 `GN_RIVER` · `GN_TIDE` · `GN_SAFETY` 가 꺼져 있어야 Rust 가 답한다(켜면 두 판의 하천 · 조위 · 산사태 값이 다를 수 있어 넘긴다 — 판정 묶음을 그 갈아타기와 함께 옮길 때 다시 정한다).
4. 텔레그램 · 단계 이력(5분 aiwatch)은 이 두 경로와 따로 — 12-06 `GN_AIWATCH=1` 뒤로 옮겼다(아래 'AI 기준 근접 알림', 갈아타기 전용).

## AI 기준 근접 알림 — 5분 일 · 설정 · 시험 발송(12-06, **스위치 꺼짐이 기본 · 갈아타기 전용** — `server/src/aiwatch.rs`)

12-06 사용자 결정: 운영 파이썬 판은 더 배포하지 않는다(배포된 판 d14669a 는 `SKIP_COLLECT=aiwatch,judgewarm` 를 안다). 그래서 이 일은 '나란히'가 아니라 **갈아타기**로만 켠다 —
파이썬 판 aiwatch 를 끄고 Rust 가 이어 쓴다.

### 스위치

| 환경변수 | 뜻 |
|---|---|
| `GN_AIWATCH=1` | 켬(정확히 이 글). `GN_WRITE=1`(쓸 수 있는 state) · `GN_AI_WIKI=1` 이 없으면 · 시연판이면 **뜨지 않는다**. 꺼져 있으면 이 파일의 어떤 코드도 돌지 않는다(세 경로는 파이썬 판으로) |
| `GN_API_KEY` | 파이썬 판과 같은 기계 열쇠(파이썬 판 `GN_API_KEY` — 환경변수 또는 키 파일 값). 하천 · 조위 · 산사태를 파이썬 판에 물을 때 `X-GN-Key` 로. Rust 스위치(GN_RIVER · GN_TIDE · GN_SAFETY)가 켜진 것은 Rust 메모리를 쓴다 |
| `GN_TG_API` · `GN_TG_TOKEN` · `GN_TG_CHAT` | 텔레그램(위 '법령 · rhwp …' 의 `watch::Tg` — loopback, 진짜는 `GN_TG_LIVE=1` 과 글자 그대로 `https://api.telegram.org`). 없으면 파이썬 판 `ready()` 거짓과 같다(설정 켜기 400 · 시험 400 · 5분 일은 단계 이력만) |
| `GN_AIWATCH_EVERY` | 초(기본 300, 0 = 스스로 안 돎 — 시험용). 첫 차례는 뜬 뒤 한 주기(APScheduler interval). 받는 곳이 server · mix 면 쉰다(파이썬 판 sched.pause) |

시험 문 `GN_PARITY_KICK=1` 이면 loopback 에서 `POST /api/_kick/aiwatch`(진짜 텔레그램과 같이 켜면 뜨지 않는다). Dockerfile · 배포 스크립트에 넣지 않았다.

### 그대로 옮긴 것

- `run`: 훑기 → `_log`(`_diff(ai_stage_state)` → `events.record` → `ai_stage_state`) → `cfg()["on"]`(dict 아닌 참 값은 TypeError — 거기서 끝) → 텔레그램 없음이면 끝 →
  `_diff(ai_alert_state)` → 새것이 있으면 `_msg` 를 보냄 → **보낸 뒤에** `ai_alert_state` → `ai_alert_last {at, sent, seen, err}`. 실패면 `ai_alert_last` 에 가린 오류 글(`[:200]`).
  `at` 은 이 컴퓨터 시각 `%m.%d %H:%M`, 상태의 시각은 `time.time()`(실수), 사건 시각은 `clock.now()`(GN_NOW).
- `_diff`: 30분 붙듦 · 60분 지움, 차례(안 보이는 것 먼저 · 그다음 지금 차례), 모양이 이상한 상태의 파이썬 예외 글(`'int' object is not subscriptable` · `unhashable type` · `list index out of range` · 빼기 TypeError) — 짧은 셈 차례까지.
- `events.record`: 바다 아닌 호우 · 태풍 · 대설 특보 이름(글자 차례) 또는 기준 근접이 있으면 열린 사건을 이어 적거나(특보 이름 합침 — 저장 값이 dict 면 열쇠, 글이면 글자) 새로 연다,
  둘 다 없고 6시간 조용하면 닫는다(그 차례는 단계 이력 없음). 단계 이력은 비상단계 빼고, `pct` 는 `_GAP` 값 그대로(정수 · 실수 형까지).
- `_msg`: 읍면동마다 한 줄 · 단계 센 차례(안정 정렬) · 그림글자 이름은 처음 한 번(세 줄 밖에서 본 것도 센다) · 열 줄 · `… 외 N곳` · `text[:3800]`.
  **파이썬 판 버그 그대로**: 대설 기준(`대설경보 기준` 등)은 `STAGE_RANK` 에 없어 KeyError — 대설이 새로 든 차례는 알림이 가지 않고 `err` 에 `'대설경보 기준'`, 상태를 안 써 다음에 다시 시도(아래 '나중에').
- 설정: `GET` 은 `{"on": False, **저장값, ready, last, every_s: 300}`(차례 그대로), `PUT` 은 `bool(body.get("on"))` · 켜는데 텔레그램 없음 400 · `{"on"}` 쓰기 · 끄면 `ai_alert_state` 를 `{}`.
  `ai_alert` 가 dict 아닌 참 값 · 끝없는 수가 든 `ai_alert_last`(파이썬 판 500)면 넘긴다 — PUT 은 **쓰기 전에**. 시험 발송은 고정 글 한 줄, 실패면 502 + 가린 글.
- 텔레그램 오류 글: 파이썬 판 `aiwatch.send` 는 AsyncClient — `Tg.send` 의 연결 오류 글을 비동기 httpx 꼴(`All connection attempts failed` · 시간 제한은 빈 글)로 고쳤다(법령 · rhwp · 하천 · 산사태 알림도 같은 함수 — 그쪽은 로그만).

### 막이를 푼 법(위 '판정 묶음' 표의 ①②③)

1. **손님 쿠키 없음** — 하천 · 조위 · 산사태는 Rust 스위치가 켜졌으면 Rust 메모리(그 서버의 `/api/river` 등과 같은 값), 아니면 파이썬 판에 `GET` + `X-GN-Key` + `Host: gn-monitor-rs`
   (`proxy::machine_get`). Host 를 늘 이 이름으로 둬 파이썬 판이 '이 컴퓨터'로 통과시키지 않게 했다 — 운영(도커 게이트웨이)과 시험(loopback)이 같은 갈래(계정 없음 · 기계 열쇠)를 지난다.
2. **열쇠 단위 결과** — 근접 목록의 훑기를 `scan` 으로 떼고, 5분 일은 `job`(열쇠 · 상태 · 다섯 칸 · `_GAP` pct · 특보 이름)을, 화면은 `snapshot` 을 쓴다(같은 셈).
3. **장담 못 하는 차례** — 아무것도 쓰지 않고 건너뛴다(로그 `이번 차례를 건너뛴다`). 파이썬 판 기억과 견줄 일이 없으므로 HTTP 경로의 증명 중 판정값 CSV '막 바뀜' · lookup 비우기 시각은 보지 않고
   (판정값은 지금 읽은 값, lookup 은 옮긴 판 sha256 일 때만 — `Code::ported_now`), `ai_wiki` 설정이 있으면 건너뛴다. runtime.json `ai_nocache` 도 보지 않는다(Rust 는 늘 새로 센다 — 파이썬 판 `GN_AI_NOCACHE=1` 과 같은 값).

### 알고 두는 차이 · 같음을 장담 못 하는 것

- 훑기를 장담 못 하는 차례(`ai_wiki` 설정 · 위키 lookup 판이 다름 · 파이썬 판에 못 물음(열쇠 틀림 · 파이썬 판 꺼짐) · 근접 목록이 넘기는 꼴)는 Rust 가 아무것도 쓰지 않는다 —
  파이썬 판은 같은 차례에 적거나(훑기 성공) `ai_alert_last` 에 오류 글을 적는다(알림 켬 · 훑기 실패).
- 하천 · 조위 · 산사태는 Rust 스위치가 켜졌으면 Rust 가 따로 모은 값 — 파이썬 판 메모리와 몇 분 다를 수 있다(갈아탄 뒤에는 그 값이 이 서버의 값이다).
- 사건 `last` 는 `YYYY-MM-DD[T ]HH:MM[:SS[.f]]` · 날짜만 읽는다 — 파이썬 `fromisoformat` 이 읽는 다른 꼴이면 Rust 는 그 차례 단계 이력을 못 적는다(이 일만 쓰는 칸이라 생기지 않는다).
- `ai_alert_state` 가 이상한 꼴일 때의 오류 글은 흔한 것만 파이썬 글 그대로(위), 그 밖은 Rust 글. DB 오류 글도 Rust 글.
- 운영 파이썬 판(배포된 d14669a)은 `GN_AI_NOCACHE` 가 없어 그 판의 훑기는 120초 기억을 쓸 수 있었다 — Rust 는 늘 새로 센다(비교는 `GN_AI_NOCACHE=1` 파이썬 판과).
- 파이썬 판 3.13 으로 쟀다(운영 3.14 — `unhashable type` 글이 판마다 다를 수 있다).

### 갈아타기 조건(켜기 전에)

1. 파이썬 판에 `SKIP_COLLECT=aiwatch,judgewarm`(d14669a 뒤 판 — 배포된 판). 끄지 않고 켜면 두 판이 같은 `event` · `stage_log` 에 두 번 적고 알림이 두 번 간다.
2. Rust 에 `GN_WRITE=1`(위 '4단계 쓰기' 갈아타기 조건) · `GN_AI_WIKI=1`(위키 붙이기) · `GN_AIWATCH=1` · `GN_API_KEY`(파이썬 판과 같은 값 — 하천 · 조위 · 산사태 스위치를 안 켰을 때) — **배포 스크립트를 고치는 일이라 사용자 결정**.
3. 텔레그램을 진짜로: `GN_TG_API=https://api.telegram.org` · `GN_TG_LIVE=1` · `GN_TG_TOKEN` · `GN_TG_CHAT`(같은 봇). 그 뒤 파이썬 판의 시험 발송 · 설정은 Rust 가 답한다(화면 그대로).
4. 켠 뒤 `docker logs gn-monitor-rs | grep 'AI 알림'` — '건너뛴다'가 이어지면 위키 · 열쇠를 본다. `/api/events` 에 새 사건이 같은 시각으로 쌓이는지.

## 판정 · 현장 링크 판정 — `GET /api/judge` · `/r/{token}/gauge`(12-06, 위키 스위치 뒤 · 파이썬 판 `ai_nocache` 일 때만 — `server/src/situation/judge.rs` · `terrain.rs`)

> [!warning] 12-06 사용자 결정 — 운영 파이썬 판은 **더 배포하지 않는다**(운영은 d14669a, `GN_AI_NOCACHE` 가 든 396b5eb 는 배포 안 됨).
> 그래서 운영에서는 runtime.json 에 `ai_nocache` 가 없고, Rust 는 이 두 경로를 **늘 넘긴다**(오늘과 같은 답). 파이썬 판의 판정 기억(`judge._BC` 150초 · `_C` 60초 ·
> 자기 호출 `ai._GET` 30초)이 켜진 채라 Rust 가 지금 센 값과 파이썬 판이 줄 2분 전 값이 같다고 말할 수 없기 때문이다 — 배포된 판이 그 기억을 밖에 보이는 길은 없다.
> 아래 셈은 비교기(396b5eb 판 + `GN_AI_NOCACHE=1`)로 증명했고, **갈아타기(파이썬 판을 끈 뒤)에 Rust 가 혼자 답할 몫**이다 — 그때 바꿀 것은 아래 '갈아타기 때'.

### 문 · 넘김

| 경로 | Rust 가 답하는 때(모두) | 넘기는 때 |
|---|---|---|
| `GET /api/judge` | 상황판단과 같은 문(`situation::prepare` — 위키 스위치 · runtime.json 90초 안 `ai_nocache: true` · 하천 · 조위 · 산사태 스위치 꺼짐 · 판정값 CSV · lookup 판 증명) · 쿼리가 짧은 십진 글(`k` · `add_h` · `add_24` · `min`) · `series` · `fresh` 가 `0` 이나 앞 0 없는 정수 | 위 문 하나라도 못 지남 · 애매한 쿼리(지수 · 부호 · 공백 · `true` · 같은 이름 둘 · 깨진 %XX · 제어 글자) · 아래 물음이 안 됨 · 파이썬 판이 예외를 낼 꼴(아래) |
| `GET /r/{token}/gauge` | 위와 같은 셈(시군 하나 · 시간별 · 격자 기준) · 받는 곳 local · 시연 아님 · 쿼리 없음 | 없는 링크(404 — 파이썬 판이 낸다) · 손님이 로그인하지 않았고 Rust 에 `GN_API_KEY`(기계 열쇠, 환경변수)가 없음 · 위 넘김 |

- 파이썬 판이 예외(500 · 503)를 낼 꼴은 넘긴다: 정시 격자 없음(emdwin 404) · AWS 면 404 · 수위관측소에 좌표(x · y) 없음 · 침수흔적 파일의 점이 둘이 아님 · 지형 표 칸이 수가 아님 ·
  특보 · 예비특보 묶음 꼴이 다름 등. 링크의 시군이 경남 18시군이 아니면 `{}`(파이썬 판과 같음), 그 지구 줄이 없으면 `{}`.

### 파이썬 판 메모리 값 — 배포된 판이 이미 내는 경로로 묻는다(파이썬 판 고칠 것 없음)

| 값 | 파이썬 판 | Rust 가 얻는 길 |
|---|---|---|
| 하천 · 조위 · 산림청 산사태 · 위험저수지(`river._LIVE` · `tide._LIVE` · `safety._LIVE`) | 메모리 | `GET /api/river` · `/api/tide` · `/api/safety`(상황판단과 같은 물음) |
| 지구 자리 강수(`emdwin?pts=1` — 좌표는 `geocode.exact()`, 브이월드 · 지적도 · 화면 좌표) | 메모리 + `_WIN_CACHE` | `GET /api/ai/emdwin?basis=grid&pts=1` · `basis=aws&pts=1` — 판정이 부르는 그 경로 그대로(`_pts` 처럼 200 이 아니면 빈 것) |
| AWS 면 읍면동(`emdwin?basis=aws` — IDW, 기억 열쇠에 관측소 값이 없다) | `_WIN_CACHE` · `_AWS_CACHE` | `GET /api/ai/emdwin?basis=aws` — Rust 는 IDW 를 옮기지 않았다(갈아타기 때) |
| 지구 좌표 목록(`contacts.districts` 의 `pos` · `approx`) | 메모리 `POS` · `APPROX` | `GET /api/districts/geo` — 위키 표(같은 바이트)의 지구가 그 목록에 다 있어야 답한다(그 사이 표가 바뀌면 넘김) |

- 묻기는 손님 쿠키로(판정), 현장 링크는 Rust 의 `GN_API_KEY` 를 `X-GN-Key` 로(파이썬 판 `auth.decide` 의 기계 열쇠 — GET 만 · NO_MACHINE 밖 경로). 열쇠는 로그에 찍지 않는다.
  배포 설정에 넣지 않았다(없으면 현장 링크는 넘긴다 — 오늘과 같다).
- 격자 기준 상황판단 · 직전 5일 · 초단기 · 단기예보 · 특보는 Rust 가 이미 옮긴 셈(상황판단과 같다). AWS 기준 상황판단은 물어 얻은 emdwin 으로 같은 셈.

### 그대로 옮긴 것

- `ai.situation(sigun, base, k, basis, add_h, add_24)` — 상황판단 셈(`situation.rs` `build_sit`)에 기준(`basis`) · '만약에'(앞으로 24시간 매시간 `add_h`, 24시간에 고루 `add_24` — 곱한 뒤 더하고 `round(…, 1)`)를 더했다.
- `judge.rows_of` · `build`: 시군마다 격자 · AWS 상황판단, `contacts.districts`(행정동 칸 먼저 · `대피기준.strip()`), `emd_of`(좌표 칸의 읍면동 mask · 줄인 이름 하나로 맞음), `at_point`(지구 자리 강수로 그 유형 사다리 ·
  지구 대피기준을 다시 대조), `_site_row`(별표 4 밖 유형 — 지구 기준을 긴급대피 줄로), `pack` · `_best`(상태 · pct 차례, 같으면 앞의 것), `site_urgent`, `slide_of` · `slide_site`(`산사태\s*(예보|주의보|경보)\s*발령`) ·
  `soil_site`(`토양\s*함수[^%]{0,30}?(\d+)\s*%` — 게으른 `{0,30}?` 를 그대로), 문턱(`min` — `reach_of`), `series_of`(시간마다 누적 · `round(…, 1)` · 3시간 · 30㎜/h 이어짐 · 라벨 끝 숫자로 야간) ·
  `plane`(`_ACC` 가로 · 세로) · `past_of`(지난 48시간 자취) · `ai.site_area` · `ai.regions` · `ladder_list`, 시군 차트(문턱 50 · 70 · 80 · 90 · 100 · 유형별 n · top · 내림 v) · head(시군 하나일 때) · 줄 세우기(격자 top, 안정 정렬) ·
  slide(`keys.fcst or keys.pred` · why · at.fcst) · `terrain_built` · `computed_at`(약속의 요청 시각 칸).
- 파이썬 숫자: int · float 를 가른다(`v or 0` 의 int 0 · `max(x, 0)` · `round(int, 1)` · `sum` 이 int 로 시작해 실수가 나오면 3.12+ 보정 합).
- `terrain.of`(`server/src/terrain.rs`): 지형 표 · 지난 호우 이력 · 125m 표고 · 하천중심선(water.json 의 이름 있는 하천 — 50m 점, `math.hypot` 은 CPython 식 `py_hypot`) — 저장소 자료의 **사본**(`server/data/geo` · `data/terrain`, 시험이 원본과 바이트 · 뽑은 것을 견준다),
  침수흔적(state `cache/safety_flood.json`, 파일 없음 · JSON 아님 · 빈 고리면 빈 목록 — `ValueError` 를 삼키는 그대로), 수위관측소 같은 하천 20km · 아무 하천 5km, 위쪽 위험저수지 3km · 5m, 꼬리표 차례 · 글(`:.0f` 은 짝수 쪽 반올림).
- `reply.gauge` · `weather` · `rain_card`(`_icon` · 다음 6시간 · 지난 6시간 · 기준선).

### 알고 두는 차이 · 같음을 장담 못 하는 것

- 파이썬 판 `_WIN_CACHE` 열쇠에는 좌표 **수**(`len(cells)`)만 든다 — 좌표만 옮기고 수가 같으면 파이썬 판 지구 자리 강수는 옛 좌표 값이다. Rust 는 그 값을 파이썬 판에서 묻으므로 둘 다 같은 옛 값(지역 여건 · emd_of 는 지금 좌표).
- 파이썬 판은 자기 API 를 시군마다 차례로 부른다 — Rust 는 넷을 먼저 묻고 DB · 격자를 한 읽기 묶음에서 읽는다(상황판단과 같은 '조금 다른 순간').
- 같은 인자로 동시에 온 판정 요청을 파이썬 판은 한 번만 센다(`_one` 자물쇠) — Rust 는 요청마다 센다(답은 같다, CPU 만).
  시군과 상관없는 셈(격자 emdwin · 직전 5일 · 단기예보 시군)은 한 요청(한 읽기 묶음) 안에서 한 번만 센다(`Ctx::once` — 같은 파일 · 같은 DB 순간이라 같다).
  경남 전체 시간별(이 컴퓨터, 지어낸 170지구, 세 번 중 가장 짧은 것): 파이썬 판 2.0초 · Rust release 0.3초(`once` 전에는 시군마다 직전 5일 120시간 · 격자 창을 다시 세어 파이썬 판보다 느렸다).

### 갈아타기 때(파이썬 판을 끈 뒤) Rust 의 몫

| 지금(넘기기 · 묻기) | 갈아탄 뒤 |
|---|---|
| runtime.json `ai_nocache` 문 | 지움 — 기억 없는 Rust 셈이 정답 |
| 하천 · 조위 · 산사태를 파이썬 판에 물음 | Rust 의 `GN_RIVER` · `GN_TIDE` · `GN_SAFETY` 메모리(지금은 켜면 넘긴다) |
| `emdwin?basis=aws` 를 물음 | Rust 가 IDW(가까운 8곳 · 역거리 제곱 · 1km 칸 → 500m · 경남 밖 0 · `np.round(…, 1)` = `rint(x·10)/10`)를 센다 — 동률은 지점 차례(번호 작은 것)로 정한다(위 표 `aws` 줄) |
| `emdwin?pts=1` · `/api/districts/geo` 를 물음 | Rust 지구 좌표(`GN_GEOCODE` 메모리 — `exact()` = 좌표 − 근사)로 `_pt_cells` · `_pt_max`(둘레 8칸) · `_pt_hours`(지난 48시간) |
| 현장 링크가 기계 열쇠로 물음 | 묻지 않는다(열쇠 필요 없음) |
| `terrain._live` 30초 칸 | 요청마다 지금 값 |
| 동시 요청 한 번 세기(`_one`) | 필요하면 열쇠마다 한 번(경남 전체 시간별 — 화면 2분 미리 계산 `judgewarm` 은 없앤다) |

## AI 보고 — `GET /api/ai/report`(12-06, 위키 스위치 뒤 · 운영 파이썬 판에서는 **넘김** — 갈아타기 스위치 `GN_AI_REPORT_FRESH=1` 꺼짐이 기본)

> [!warning] 12-06 사용자 결정 — 운영 파이썬 판은 **더 배포하지 않는다**. 운영 판은 monitoring `d14669a` 이고 `GN_AI_NOCACHE`(396b5eb)가 없다
> → 운영 runtime.json 에는 `ai_nocache` 칸이 없고, 파이썬 판의 보고 기억(`aireport._TTL` 120초) · 자기 호출 기억(`ai._GET` 30초)은 늘 켜져 있다.
> 그래서 **지금 운영에서는 Rust 가 이 경로를 하나도 답하지 않는다**(파이썬 판이 2분 전에 센 보고와 Rust 가 지금 센 보고가 다를 수 있어 같은 답을 증명할 수 없다).
> 셈은 다 옮겼고 두 때에만 답한다 — ① 파이썬 판이 `ai_nocache: true` 를 적었다(같음 증명, 상황판단과 같은 길 — 운영에는 없다)
> ② `GN_AI_REPORT_FRESH=1` — **'Rust 가 지금 센 값'** 을 답으로 쓴다(갈아타기 · 5단계용). 그때 답은 기억을 끈 파이썬 판(`GN_AI_NOCACHE=1`)과 같은 입력이면 같다
> (비교기 fresh 모드가 그것을 본다). 기억을 켠 운영 파이썬 판과는 '그 판이 기억한 2분' 만큼 다를 수 있다 — 그 차이는 파이썬 판 기억이 만든 것이다.

### Rust(`server/src/situation/report.rs` · `report/{ov,body,modes,doc}.rs`)

| 무엇 | Rust 가 답하는 때(모두) | 넘기는 때 |
|---|---|---|
| `GET /api/ai/report?sigun=&mode=` | 위 ① 또는 ② · 위키 스위치 · 판정값 CSV · lookup 판 증명(상황판단과 같다) · **위키 목록 전체**(`.obsidian` · `_install` · `raw` 밖 모든 폴더 · `.md`)의 ctime 이 Rust 가 넘긴 비우기보다 앞(2초 여유) · 블록 문단 셋(`^전파` · `^기록` · `^특보제외`)이 위키에 있음 · 하천 · 조위 · 산사태 스위치 꺼짐 · sigun 이 없거나 경남 18시군(짧은 이름) | `base` · 18시군 밖 sigun · 같은 이름 둘 · 같은 stem 의 `.md` 둘 · 바로가기 등 rglob 갈래 · UTF-8 아닌 위키 글 · 파이썬 판이 예외(500)를 낼 꼴 · 하천 · 조위 · 적설 · 할 일 저장 값의 애매한 모양 · LLM 설정 `mode` 가 목록 · 묶음 |

- 파이썬 판 기억 — 보고 하나가 읽는 것과 그 증명:
  - `_TTL`(보고 · 개관 · 시군 상황판단 120초) · `ai._GET`(자기 호출 30초) → 위 ① 또는 ②.
  - `_index` · `page` · `_block` · `_cases` · `_pan_scenes`(비울 때까지) → 위키 목록 전체가 비운 뒤로 그대로(`doc::Doc::load`). 위키 글 읽기(page · src)보다 넓다 — 보고는 글 여럿을 읽는다.
  - `_MISS`(못 찾은 블록 — **프로세스 전체 기억**, 예상 질문 relay · stage 를 누를 때 찬다) → 블록 셋이 다 있으면 비운 뒤로 늘 비어 있다. 하나라도 없으면 누가 그 질문을 눌렀는지에 달려 넘긴다.
  - `llm.mode()` — 설정 `ai_llm` 이 끔 · 방식을 정함이면 그 값, '자동'(기본)이면 그 프로세스의 환경변수 · 키 파일(`configured()`)에 달려 **파이썬 판 `/api/settings/ai-llm` 의 `now` 를 묻는다**(그 처리기는 설정이 local 일 때만 바깥을 부른다 — 자동이면 부르지 않는다).
- 자기 호출 일곱은 Rust 가 이미 옮긴 셈을 직접: 상황판단(`situation::build`) · 개관(`report/ov.rs` — 근접 목록의 개관보다 칸이 많다) · 단기예보 · 특보 · `/api/field/actions`(파이썬 판은 이 컴퓨터 관리자로 부른다 — 사용자와 상관없이 `reply::actions`).
  하천 · 조위 · 산림청 산사태는 상황판단처럼 파이썬 판에 묻는다. 적설은 DB 스냅숏(키 차례를 지키는 `cpyjson` 으로 — 시군 줄 차례가 글에 나온다).
- 그대로 옮긴 것: `_report`(경남) · `_report_sigun` · `_flash_all` · `_flash_sigun` · `_tasks` · `_river_tasks` · `_gaps` · `_emd_line` · `_site_name` · `_ante_note` · `_relay_txt` · `_few` · `_when` · `_next` ·
  `_outlook` · `_calm` · `_quiet` · 목적별 여섯(`_m_meeting` · `_m_dept` · `_m_evac` · `_m_control` · `_m_msg` · `_m_brief`) · `_scope` · `_hdr` · `_hits` · `_analogs` · `_judicial` · `_pan` · `_pan_scenes` ·
  `_checks` · `_record_items` · `_table` · `_rows` · `_history` · `_uosim` · `_cases` · `report`(현장 조치 칸 끼우기) · `ai.apply_tasks`(할 일 · 이어서 볼 일 · 조치 완료) · `ai.rain_state` · `ai.stage_text` ·
  `ai.sigun_stage`(바다 특보를 거르지 않는 보고 쪽 부름 — `wiki/stage.rs` 의 시군 한 줄을 떼어 냄) · `ai.outlook_text` · `river.summary` · `tide.summary` · `snow.text` · `llm.mode`.
- 파이썬 정규식 · 글 함수: `str.splitlines`(\v \f \x1c–\x1e \x85     까지) · `([\d.]+)\s*mm` · `\s*\(\d+\)` · `^적용:\s*\[(.*)\]\s*$`(re.M — `\s*` 가 줄을 넘는 것까지) · `판례 (\d+) ` · `— ([^:]+):` ·
  `^[①-⑬]\s*` 를 손으로(새 상자 없음). `\d` 는 파이썬에서 유니코드 숫자라 ASCII 아닌 숫자 글자가 있으면 넘긴다.
- **위키 목록 차례**: `_cases`(사례 줄 · 참고 칸) · 같은 번호로 시작하는 판례는 `_index` 차례(= `Path.rglob("*.md")`)가 글에 나온다. 파이썬 3.13 rglob 은 뿌리의 글 → 쌓기에서 꺼낸 폴더의 **아이 폴더들의 글**(scandir 차례) →
  마지막 아이부터 내려간다(깊이 먼저가 아니다). 그대로 옮기고 3.13 으로 잰 규칙을 시험(`doc::tests::rglob_order_like_python_313`)이 지킨다. 운영 3.14 는 재지 않았다(같은 `glob._GlobberBase` 이나 확인 못 함).

### 알고 두는 차이 · 같음을 장담 못 하는 것

- 위 '경고' — 운영 파이썬 판(d14669a)과는 같음을 증명할 길이 없다. `GN_AI_REPORT_FRESH=1` 의 답은 '기억 끈 파이썬 판'의 답이다.
- 상황판단과 같은 시간 창(DB · 격자를 한 읽기 묶음에서, 하천 · 조위 · 산사태 · LLM 방식은 그 앞에 묻는다) · 판정값 · 우려지역 CSV 를 mtime 그대로 둔 채 글만 바꾸는 구멍.
- 파이썬 판 `datetime.now()`(사람이 바꾼 단계 · 할 일 24시간)는 이 컴퓨터 시계 — 분 경계에 걸리면 한 분 차이.
- 넘기는 갈래는 넓게 잡았다: `overrides()` · `tasks_done()` 이 try 로 삼키는 이상한 설정 값, 위키 우려지역에 빈 칸(None)이 있는 시군(지구 줄을 만드는 모드), 목록 · 묶음인 `ai_llm.mode`.
- 예상 질문(`POST /api/ai/ask` q=…)은 옮기지 않았다 — 같은 셈이지만 파이썬 판의 반복 제한(30회/10분)과 `_MISS` 를 채우는 쪽이라 넘긴다.

### 갈아타기 조건(Rust 가 답하게 하려면)

1. (지금 운영) 아무것도 켜지 않으면 Rust 는 넘긴다 — 오늘과 같은 답. 파이썬 판을 다시 배포하지 않으므로 ① 의 길은 운영에 없다.
2. 갈아타는 날(파이썬 판을 끄기 직전 · 끈 뒤): Rust 에 `GN_AI_WIKI=1`(+ 위키 붙이기) · `GN_AI_REPORT_FRESH=1`. 위키를 맞춘 뒤 비우기를 **:8002 로**(위키 목록 · lookup 증명의 시각).
   그때부터 보고는 Rust 가 지금 센 값이다 — 파이썬 판이 아직 떠 있으면 그 판의 2분 기억과 다를 수 있다(사람이 볼 차이: 갱신이 더 빠름).
3. 하천 · 조위 · 산사태와 '자동' LLM 방식은 아직 파이썬 판에 묻는다 — 파이썬 판을 끄면 넘김(502)이 된다. 끄기 전에 Rust 의 하천 · 조위 · 산사태 스위치를 켜고(그때는 이 경로가 넘긴다 — 지금 규칙)
   그 값을 Rust 메모리에서 읽도록 바꾸고, LLM 방식은 Rust 의 정의(위 '남은 일 4' — HTTP API 만)로 바꾼다. 그 둘은 이번에 하지 않았다(갈아타기 일).

## 공유 링크 · 샘플 · 잠금 상태 · 연락처 · 첫 주소(12-05, 읽기는 스위치 없음 · 잠금 바꾸기는 GN_WRITE=1 · 브리핑 샘플은 GN_REPORTS + GN_WRITE)

| 경로 | 파이썬 판 | Rust 가 넘기는 것 |
|---|---|---|
| `GET /t/{token}` · `/t/{token}/data.json` | auth.OPEN — 로그인 · 받는 곳 판단 없음(누구나 같은 답). share.path(`^[A-Za-z0-9_-]{12,32}$` · `state/share/<토큰>.json` 이 파일) → t.html(`no-cache, must-revalidate` — no_cache_html) · 자료(`application/json`, `private, max-age=600`) | GET 아님(HEAD 포함) · Range · %XX · 꼴 아님 · 링크 없음(404 글) · 시연판(GN_DEMO · GN_SNAP) · state 없음 |
| `GET /api/reports/sample/{rid}` · `/{n}.png` | spl(`<SNAPS>/_reports/index.json` 의 사례 이름이 참 · `<rid>.*` 첫 파일) → `샘플_<이름><suffix>`(disposition · media · `no-cache`). 쪽 그림은 `view/<rid>-<n>.png` | 404 · index.json 이 dict 아님 · 못 읽는 JSON · 글 아닌 파일 이름 · 분명하지 않은 n(`01` · `+1` · 음수) · %XX. 로그인 · Range 는 `ported::read` |
| `GET /api/settings/contacts-pin` | `{"locked": bool(get_setting("contacts_pin", "")), "file": contacts.csv.exists()}` — 관리자 전용 묶음이지만 GET 은 누구나 | 설정 칸이 글 아님 · 깊은 중첩(RecursionError) |
| `GET /api/contacts?sigun=` | 시군 사용자가 남의 시군이면 403 → `_contacts_pin(x-pin)`(429 · 401) → contacts.of_sigun: `state/contacts.csv`(csv.DictReader, utf-8-sig) + 링크 페이지에서 등록한 지금 담당(`duty_person` ⋈ `duty_link`, until 없음) → `{on, people, check, n}`(`no-store`) | sigun 빠짐(422) · 둘 이상 · 깨진 %XX · x-pin 머리 둘 이상 · 못 읽는 머리 · 잠금 값 애매(500 꼴) · 파이썬 csv 와 같게 읽는다고 장담 못 하는 파일(따옴표 · NUL · 10만 자 넘는 줄 · 첫 줄이 빔 · UTF-8 아님 · 폴더 · 못 읽음) · 글 아닌 담당 칸 |
| `GET /` · `/index.html` | 307 `/map.html`(+ `?쿼리`), 위치는 `quote(url, safe=":/%#?=@[]!$&'()*+,;")` | 로그인 판단은 `ported::read`(유효한 접속만) · ASCII 밖 쿼리 |
| `POST /api/reports/brief-sample`(GN_REPORTS=1 + GN_WRITE=1, 관리자) | share.sample — `state/share/typhoon-brief-sample.json` 다시 쓰기 → `{"ok": true, "share": "<PUBLIC_URL>/t/typhoon-brief-sample"}`(폴더 · 파일을 못 쓰면 500) | GN_REPORTS 꺼짐(파이썬 판 PUBLIC_URL) · 쓰기 문의 넘김 전부 |
| `PUT /api/settings/contacts-pin`(GN_WRITE=1, 관리자) | 잠겨 있으면 `_contacts_pin(old)`(5분에 5번 틀리면 맞는 번호도 429 · 틀리면 401 + 시각 기억) → set_pin(new.strip() 이 있으면 `isdigit` · 4자 이상, 아니면 400) → `json.dumps(sha256("gn-contacts:"+new).hexdigest())` 또는 `""` → GET 과 같은 답 | 쓰기 문의 넘김 전부 + 저장된 잠금 값이 참인데 ASCII 글이 아님(500) · new 가 ASCII 밖 · `str()` 이 repr 인 old/new(소수 · 묶음) |

- t.html 은 `server/data/static/t.html`(20KB, 바이너리에 넣는다 — 화면을 고치면 다시 빌드). 파이썬 판은 부를 때마다 파일을 읽는다.
- SNAPS 는 파이썬 판처럼 `GN_SNAPS`(비어 있지 않으면) 아니면 `<GN_STATE>/snaps` — 언레이드 두 컨테이너 모두 GN_SNAPS 없음. 시연 서버(gn-demo, GN_SNAPS=/snaps)에는 Rust 를 붙이지 않는다.
- FileResponse 의 ETag · Last-Modified · Accept-Ranges 머리는 붙이지 않는다(qpf 그림 · 경계 파일과 같은 약속). If-None-Match 는 FileResponse 가 보지 않는다(starlette 1.10 확인) — 늘 200.
- 잠금 상태는 연락처 파일을 열지 않는다(있는지만). 잠금 번호 해시는 응답에 없다. `/api/contacts` 는 파이썬 판과 같은 파일을 읽어 같은 담당자를 낸다(읽기 전용 state).
- `/api/contacts` 의 csv: 따옴표가 없을 때 파이썬 csv(excel) 는 `,` 로만 가르고 `\r\n` · `\r` · `\n` 을 줄 끝으로 본다 — 그 경우만 Rust 가 읽는다. DictReader 의 restval(짧은 줄의 남은 이름 = None)이 **같은 이름의 앞 칸을 None 으로 덮는 것**까지 따른다(머리에 같은 이름이 둘이면). 파이썬 판 `_C` 기억(파일 mtime 열쇠)은 Rust 에 없다 — 매번 읽는다(같은 답).
- 브리핑 샘플 링크 앞: 파이썬 판은 키 파일의 `PUBLIC_URL`(없으면 `https://gisang.day`), Rust 는 `GN_PUBLIC_URL`(보고서 창 태풍 브리핑과 같은 값) — 두 값을 같게 둘 것(갈아타기 조건 '보고서 창' 1).
- ⚠️ **알고 두는 차이 — 틀린 횟수**: `_PIN_FAIL` 은 파이썬 판 프로세스 메모리이고 `/api/contacts` · `/api/reply/*` 의 틀림도 같이 센다. Rust 는 자기가 답한 `/api/contacts` · PUT · 회신(list · history · ask — 12-06)의 틀림을 한 기억으로 센다(넘긴 요청은 파이썬 판) →
  :8000 을 바깥에서 바로 부를 수 있으면 5분에 5번이 아니라 두 프로세스 몫(갈아타기 조건 '4단계 쓰기' 2 와 같은 일). Rust 가 넘긴 PUT 의 틀림은 파이썬 판이 센다.

## 현장 회신 읽기 — 회신 현황 · 파견 현황판 · 지구 기록 · 현장 조치 · 링크 페이지(12-06, 읽기는 스위치 없음 · 위키가 드는 것은 위키 스위치)

`server/src/reply.rs` — 파이썬 판 app/reply.py `rounds` · `rows` · `board` · `history` · `actions` · `form`(+ `_districts` · `_person` · `tags`)와 main 처리기.

| 경로 | 파이썬 판 문 | 위키 | Rust 가 넘기는 것 |
|---|---|---|---|
| `GET /api/reply/list` | 로그인 → `_contacts_pin(x-pin)`(429 · 401, 틀림 기억) → 시군 사용자는 자기 시군 지구만 | 시군 사용자만 | x-pin 머리 둘 · 애매한 잠금 값 · 아래 자료 꼴 |
| `GET /api/reply/history?rid=` | 로그인 → `_contacts_pin` → 시군 사용자 남의 지구 403 → 없는 지구 404 | 시군 사용자만 | rid 빠짐(422) · 둘 · 깨진 %XX |
| `GET /api/reply/board?hours=` | 로그인 → `pin_ok`(세지 않음 — 맞으면 지구 줄에 마지막 메모) → 시군 사용자는 자기 시군 | 늘 | hours 가 1~168 의 분명한 정수가 아님 |
| `GET /api/field/actions?sigun=&hours=` | 로그인(잠금 없음 — 이름 · 메모 글 없이 낱말만) → `_my_sigun or sigun` | 없음 | 같음 |
| `GET /r/{token}` · `/r/{token}/data?p=` | auth.OPEN(누구나) → `form` — 화면은 r.html(`server/data/static/r.html`, 바이너리에 넣는다) | 늘(지구 카드) | 없는 링크(404) · HEAD · Range · %XX · p 가 `u`+ASCII 밖 · 18자리 넘는 번호 |
| `GET /r/{token}/photo/{id}` | OPEN → 그 지구의 사진 줄 → `state/replies/<이름>` | 없음 | 404 · 이름이 `<번호>.jpg` 아님(파이썬 판은 아무 경로나 연다) · 폴더 |
| `GET /api/districts/shapes` | 로그인 → 위키 `data/지구필지.geojson.gz`(풀기) · 없으면 `.geojson` · 없으면 빈 묶음 | 늘 | gz 가 한 덩이(+ 끝 0)가 아님 · 깨짐 · 빈 파일 · 폴더 · 권한 |

- 자료 꼴: `duty_*` 의 시각이 `YYYY-MM-DD HH:MM` 이 아님(strptime · 자르기) · 글 아닌 칸 · 메모에 ASCII 밖 숫자(`\d` 는 유니코드)면 그 요청은 넘긴다.
- 위키 우려지역 CSV 는 파이썬 판이 부를 때마다 읽는다(기억 없음) — Rust 도 매번(`wiki::rules::csv_records` 로 excel csv). 설정 `ai_wiki` 가 비지 않았으면 넘긴다(위키 읽기와 같은 5초 구멍).
  연락처 파일은 `/api/contacts` 와 같은 읽기(따옴표 없는 꼴만) — 파이썬 판 `_C`(mtime 열쇠) 기억은 Rust 에 없다(같은 약속).
- 잠금 번호 비교는 파이썬 판 `hmac.compare_digest` 처럼 길이가 같으면 같은 시간(`contacts::same_digest` — 12-06, 그 전 Rust 는 `==` 로 견줬다. 연락처 · 잠금 바꾸기도 같은 함수).
- ⚠️ 잠금 번호 틀림은 `/api/contacts` · PUT 과 **같은 Rust 기억**을 센다(파이썬 판도 한 기억) — 넘긴 요청(시군 사용자 + 위키 꺼짐 등)의 틀림은 파이썬 판이 센다(위 '알고 두는 차이 — 틀린 횟수').
- 링크 페이지 쓰기(`GN_WRITE=1` — write.rs 문의 `Route::Reply`): seen · stamp · note · join · leave · 예전 회신(answer) 을 파이썬 판 차례 그대로(400 · 404 · 409 글, 409 면 교대 표시도 되돌림).
  본문은 reply._json(Content-Type 안 봄 · dict 아니면 `{}`). 넘김: 사진(사진 스위치 꺼짐 · photo.rs 가 못 받는 꼴) · 6MB 넘음(413) · 못 읽는 JSON(400) · BOM · NUL · NaN · 짝 없는 대리 글자 · 16자리 넘는 수 ·
  `str()` 이 파이썬 표기인 값 · `id` 가 참거짓 · 소수(파이썬 `1 == True`) · 번호에 ASCII 밖 숫자 · 글 아닌 칸. 파이썬 판 reply 는 duty_* 를 기억하지 않는다(매번 읽는다) — 두 판이 같이 써도 어긋날 기억이 없다.
- 안 옮김: `/api/districts` · `all` · `geo`(geocode 메모리 좌표 `POS` · `APPROX` · `SRC` · terrain) · `/r/{token}/gauge`(판정 — 위키 코드 · 자기 호출).
- 회신 요청 `POST /api/reply/ask`(`GN_WRITE=1` + `GN_AI_WIKI=1`): 문(Origin · 로그인 · WRITE_OK) → 반복 제한 120번/10분(`u:아이디`) → `_contacts_pin` → 시군 사용자 남의 지구 섞임 403(겹친 것까지 센다) →
  지구마다 `INSERT OR IGNORE duty_link`(`token_urlsafe(9)` — getrandom + base64url, 새 상자 없음) · 요청 기록(미리보기 아니면 — who `(by)[:60]` · more `info.strip()[:60] or None`) · 지금 담당(번호 있는 사람), 없으면 연락처 파일 담당1 · 2(`_mobile`) →
  번호마다(single 이면 번호 · 지구마다) 문자 글. 응답 `{nophone, links, people, demo: false}` · `no-store`. **문자를 보내지 않는다** — 이름 · 번호는 잠금 번호 뒤 응답에만.
  넘김(모두 반복 제한을 세기 전 — `ask::ready`, 넘긴 요청은 파이썬 판이 센다): base 가 빔(`request.base_url` — 프록시 머리에 달림) · rids 가 목록 아님 · 글 · 정수 아닌 지구 · `str()` 이 파이썬 표기 ·
  x-pin 둘 · 애매한 잠금 값 · 위키 스위치 꺼짐 · 다른 위키 폴더 · 못 읽는 표 · 글 아닌 칸 · 번호에 ASCII 밖 숫자. 남는 구멍: `ready` 와 쓰기 사이(같은 요청 안, 밀리초)에 표 파일이 바뀌어 넘기게 되면 그 한 번은 두 판이 센다.

## 법령 · rhwp 감시 · 하천 알림 · 산림청 산사태정보시스템(12-06, **스위치 꺼짐이 기본** — `server/src/watch.rs` · `watch/*` · `river/alert.rs`)

파이썬 판 `app/lawwatch.py` · `app/rhwpwatch.py` · `river._notify` · `app/sansatai.py` 를 옮겼다. 모두 **갈아타기 전용**(파이썬 판이 쓰는 DB 열쇠 · 파일을 같이 쓴다) —
`GN_WRITE=1` 이 없으면 뜨지 않고, 켜기 전에 파이썬 판 쪽 같은 일을 끈다(아래 갈아타기 조건). 꺼져 있으면 경로 표에 없고 쓰기 문도 손대지 않는다(바깥 0 · 쓰기 0 — 비교기 off).

### 스위치

| 스위치(정확히 `1`) | 켜면 | 필요한 것(기본값 없음 — 키 파일은 읽지 않는다) |
|---|---|---|
| `GN_LAW` (+ `GN_WRITE=1`) | `GET /api/law` · `POST /api/law/run`(쓰기 문 — 관리자) · 매일 09:10(받는 곳 local 일 때). DB `law_state` · `law_last`, `state/law/proposals/<날짜>-<이름>.md` | `GN_LAW_URL`(loopback — 진짜는 `GN_LAW_LIVE=1` 과 글자 그대로 `https://www.law.go.kr/DRF/lawSearch.do`, 안 되면 파이썬 판처럼 http 로 한 번 더) · `GN_LAW_WATCH`(감시 목록 — 파이썬 판 `config/law_watch.json` 과 같은 파일) · `GN_LAW_OC`(없으면 `on` 거짓 · 400 — 영숫자 `-._~` 만) |
| `GN_RHWP` (+ `GN_WRITE=1`) | `POST /api/rhwp/run`(관리자) · 매일 09:15. DB `rhwp_told`(보낸 뒤에만) | `GN_RHWP_URL`(GitHub 최신 릴리스 — loopback, 진짜는 `GN_RHWP_LIVE=1` 과 글자 그대로) · `GN_RHWP_REPORT_URL`(보고서 서버 `/health` — **loopback 만**, 진짜 보고서 서버를 부르는 길은 없다) |
| `GN_RIVER_ALERT` (+ `GN_RIVER=1` · `GN_RIVER_CUTOVER=1` · 텔레그램) | 하천 수집이 성공한 뒤 DB `ai_alert.on` 이 참이면 새로 알릴 것(주의보 수위 이상으로 오름 · 한 단계 더 · 댐 · 보 방류 늘어남)을 보내고 **보낸 뒤에** `river_alert` 를 쓴다 | 텔레그램 셋 |
| `GN_SANSATAI` (+ `GN_WRITE=1`) | `GET /api/sansatai`(아직 못 받았으면 그 자리에서 한 번) · `GET /api/sansatai/risk.png` · 10분 수집(켠 지 50초 뒤). `cache/sansatai/{raw_*.png, grid_*.u8.gz, sub_*.u8.gz}` · DB `sansatai_risk` · `sansatai_pred` · `collect_log` · `state/sansatai_zones.json` | `GN_SANSATAI_URL`(loopback — 진짜는 `GN_SANSATAI_LIVE=1` 과 글자 그대로 `https://sansatai.forest.go.kr`) · 골라서 `GN_SANSATAI_ID` · `GN_SANSATAI_PW`(둘 다 · 없으면 공개 위험도만) · `GN_SANSATAI_EVERY`(초, 0 = 스스로 안 돎) |
| 텔레그램(골라서, 위 넷이 같이 쓴다) | 파이썬 판 `aiwatch.send`(sendMessage · `text[:3800]` · 15초 · 200 아니면 `텔레그램 {code}` — 로그만) | `GN_TG_API`(loopback — 진짜는 `GN_TG_LIVE=1` 과 글자 그대로 `https://api.telegram.org`) · `GN_TG_TOKEN` · `GN_TG_CHAT` 셋 다. 보고서 창(`GN_REPORTS`)도 같은 이름을 읽는다 — 그쪽은 아직 loopback 만이라 진짜 텔레그램과 `GN_REPORTS=1` 을 같이 켜면 뜨지 않는다 |

- 시험용: `GN_LAW_CRON=0` · `GN_RHWP_CRON=0`(매일 일 끔) · `GN_PARITY_KICK=1` 이면 loopback 에서 `POST /api/_kick/{law,rhwp,sansatai}`(진짜 주소 · 진짜 텔레그램과 같이 켜면 뜨지 않는다). Dockerfile · 배포 스크립트에 넣지 않았다.

### 그대로 옮긴 것

- 법령: `_rows`(어디에 있든 이름 필드를 가진 dict) · 이름이 정확히 같은 줄 · `org in 지자체기관명`(글 · 목록 · dict 열쇠) · `_snap`(시행예정은 법령만, `f"{…}|{…}|{…}"` 정렬) · `_changes`(파이썬 `==` — 1 과 1.0 은 같다, `None` 기억은 '처음') ·
  `_write`(이름 `re.sub(r'[^0-9A-Za-z가-힣]+', '_')` · 원문 링크 `quote` · 같은 날이면 덮어씀) · `_cites`(위키 = DB `ai_wiki`(strip) > `GN_WIKI` > `GN_WIKI_DEFAULT`, `rglob("*.md")` — 숨은 파일 · `.md` 폴더 포함, 바로가기 폴더로는 안 내려감, 경로 조각 차례 정렬, 맨 위 `raw/` 빼기) ·
  오류 글(httpx 동기 — `[Errno 111] Connection refused` · `timed out` · 상태 글, `r.text[:120].strip()`, 검증 실패 `msg[:60]`, OC 가림 뒤 150자) · 잡지 않는 예외(감시 목록 없음 `[Errno 2] …` · 기억이 dict 아님 — **그 앞 조회는 한다** · msg 가 숫자 · 위키 글이 UTF-8 아님) → `law_last = {at, err}`.
- rhwp: `decide`(파이썬 `==` · `x or ""`) · `/health` 는 상태를 보지 않고 본문만(JSON 아님 · 연결 실패는 `""`, dict 아닌 JSON 은 오류) · 릴리스 응답이 dict 가 아니면 시험 버튼 500(파이썬 판도 잡지 않는다). User-Agent 는 httpx 기본(`python-httpx/0.29.0`).
- 하천 알림: `_diff_alerts`(차례 · 저수지 · 낙동강 위쪽 · `:.2f` · `:+g` · 기억 dict 의 자리 그대로) · `ai_alert` 가 dict 아닌 참 값 · 기억 값을 견줄 수 없음(TypeError)이면 보내지도 쓰지도 않는다.
- 산사태정보시스템: 수집 차례(위험도 → 계정 없음 · 로그인 실패면 `collect_log` 하고 끝 → 실황 · 예측(쪽마다 500행, 20쪽) → 발령 → 산악기상 → AWS → 중기(`_clean` — 계정 · 실명 · 도형 · 화면 칸 · 빈 값) → 권역) ·
  `_step`(at · err 200자, dict 자리 그대로) · 분석 시각(`real_time_hazard_\d{10}`) · 그림 주소 · 쿼리(json.dumps 꼴 viewBounds) · `content-type` 이 그림 아니면 오류 ·
  **셈**: `grade_image`(PIL `convert("RGBA")` 와 같게 — EXPAND · 16비트는 위 바이트) · `_cell_pxf`(`gridnum::hr_lonlat`) · `np.gradient` · `a + b*ok + c*orr` · floor · 그림 밖 0 · 그림이 상자보다 작으면 numpy IndexError 글 · `to_cells`(절반 미만 0, 같으면 위험한 쪽) ·
  `sigun_area`(시군 칸 지도를 뒤집어 5×5, `round(n × 0.010000000000000002, 2)`, 경남 = 시군 합을 다시 round) · `_risk_summary`(top 차례) — 시험 그림 하나로 파이썬 판과 **100m · 500m 칸 sha256 · 면적 JSON · 요약 · 오류 글이 같다**(`watch/sansatai/truth.json`).
  `_save_u8`(gzip 6 · `.tmp` 뒤 이름 바꾸기 — 풀어 낸 바이트가 같다, gzip 머리 · 압축 바이트는 다르다) · `_prune`(수정 시각) · `load_cells` · `raw_path` · `_newest_grid` · `cells_png`(RGBA · nearest — **풀어 낸 모드 · 크기 · 픽셀이 같다**, 바이트는 다르다 — 사용자 결정 ①).
  로그인 갈래: `login`(세션 쿠키 → 폼 → 메뉴 JSON 이 목록인가) · `post`(JSON 아니면 로그인 안 했을 때만 한 번 더) · parse_pred · parse_status · parse_mtn · parse_aws(그 줄만 건너뛰는 꼴과 잡지 않는 꼴을 갈라서) · KLES 권역(30일 · 실패 뒤 하루 쉼 — 메모리 ·
  22 시군 탱크 쪽마다 · `_num` · 집합(1 과 1.0 은 하나) · `summarize_zones` · `intro_note` · `diff_zones` · 기록 50 · `json.dumps(indent=1)` · 바뀌면 텔레그램).
- 연결(`watch/sansatai/web.rs`): base_url 잇기 · 리다이렉트 따라가기(최대 20, 303 과 POST 의 301 · 302 는 GET — 본문은 버리고 **Content-Type 은 남는다**, httpx 그대로) · 쿠키는 새 상자 없이 조금만(사용자 결정 ③ — 이름=값 · Path(없으면 요청 경로의 폴더) · Max-Age ≤ 0 지움 · Secure 는 https 만 · Path 가 긴 것 먼저).
  같은 분석 시각 건너뛰기는 파이썬 판 그대로 메모리 + `sub_<anal>.u8.gz` 있음(사용자 결정 ② — 다시 켜면 한 번 더 받는다, 파이썬 판도).

### 알고 두는 차이 · 같음을 장담 못 하는 것

- risk.png · 칸 지도 gzip 은 바이트가 다르다(풀어 낸 것은 같다 — 사용자 결정 ①). raw=1 · risk.png 에 ETag · Last-Modified 가 없다(qpf 그림과 같다). 큰 그림(scale 8 · 100m = 16640×15120)은 줄씩 눌러 써 메모리를 다 잡지 않는다(파이썬 판은 다 잡는다).
- 풀 수 없는 그림의 오류 글은 다르다(파이썬 판 PIL 글에는 메모리 주소가 든다). PIL 경고 크기(89,478,485 픽셀)를 넘는 그림은 Rust 가 풀지 않는다(파이썬 판은 두 배까지 경고만 — 압축 폭탄 막기). APNG · 16비트 + tRNS 같은 드문 꼴은 장담하지 않는다.
- 산사태정보시스템이 **다른 곳으로** 리다이렉트하면 Rust 는 따라가지 않고 오류(파이썬 판은 따라간다). 쿠키의 Domain · Expires 는 보지 않는다. 분석 시각의 `\d` 는 ASCII 숫자만.
- Rust 가 넘긴 risk.png(애매한 쿼리 — `raw=yes` 등)는 파이썬 판이 **가장 새 파일**로 분석 시각을 고른다(그 판 메모리가 비어 있다). 분석 시각이 뒤로 가지 않으면 Rust 메모리와 같다.
- 권역 `checked` 시각은 시간대 없는 흔한 꼴만 읽는다(그 밖은 '때 됨' — 파이썬 판 `fromisoformat` 은 더 읽는다). 법령 위키가 상대 경로(DB `ai_wiki`)면 Rust 는 인용을 찾지 않는다(파이썬 판은 그 프로세스 cwd 기준).
- 감시 목록 파일의 꼴이 이상하면(이름이 글 아님 등) 오류 글이 다르다 — 운영자가 고치는 파일이다. `law_state` 가 dict 아닌 참 값이면 같은 자리에서 멈춘다.
- 시험 버튼과 매일 일이 겹치면 Rust 는 차례로(파이썬 판은 겹칠 수 있다). 매일 일은 이 컴퓨터 시각 09:10 · 09:15(APScheduler cron 과 몇 초 어긋날 수 있다).

### 갈아타기 조건(켜기 전에)

1. **법령**: 파이썬 판 키에서 `LAW_OC` 를 지운다(그 판 `lawwatch.run` 이 바로 끝난다) → Rust 에 `GN_LAW=1` · `GN_WRITE=1` · `GN_LAW_OC` · `GN_LAW_WATCH` · `GN_LAW_LIVE=1` · `GN_LAW_URL=https://www.law.go.kr/DRF/lawSearch.do`.
   법제처는 **등록된 서버 IP** 에서만 답한다 — Rust 컨테이너가 나가는 주소가 같은지(같은 호스트면 같다). 위키는 파이썬 판과 같은 경로로(`GN_WIKI`).
2. **rhwp**: 파이썬 판에는 그 일을 끌 스위치가 없다(아래 todo) — 텔레그램 키를 지우면 알림만 멈추고 GitHub 는 계속 부른다. 진짜 보고서 서버 `/health` 를 부르는 길은 아직 없다(loopback 만).
3. **하천 알림**: 위 '하천' 갈아타기(파이썬 판 HRFCO_KEY 지움 · `GN_RIVER_CUTOVER`) 뒤에 `GN_RIVER_ALERT=1` + 텔레그램. 켜고 끄는 것은 지금처럼 화면의 AI 알림(`ai_alert.on`).
4. **산사태정보시스템**: 파이썬 판 `SKIP_COLLECT=sansatai`(이미 있는 스위치) → Rust `GN_SANSATAI=1` · `GN_WRITE=1` · `GN_SANSATAI_LIVE=1` · `GN_SANSATAI_URL=https://sansatai.forest.go.kr` · 기관 계정.
   그 뒤 파이썬 판 `/api/sansatai`(넘어가지 않는 곳 — 시연 등)는 비고, 파이썬 판이 메모리로 쓰는 곳은 없다(보고서는 `/api/sansatai/history` — DB). 진짜 화면의 응답 꼴은 표본이 없어 가짜 계정 · 가짜 화면으로만 견줬다.
5. 텔레그램을 진짜로: `GN_TG_LIVE=1` · `GN_TG_API=https://api.telegram.org` — 같은 봇이 파이썬 판(aiwatch 등)과 Rust 에서 같이 보내면 알림이 두 번 갈 수 있다(일마다 한쪽만 켤 것).

### 현장 사진 올리기 — 사진 스위치 `GN_REPLY_PHOTO=1` 뒤(12-06, 쓰기 스위치와 같이 — `server/src/reply/photo.rs`)

`POST /r/{token}` · `/note` 의 `photo`(data URL). 꺼져 있으면(기본) 지금처럼 파이썬 판으로 넘긴다. `GN_WRITE` 없이 켜면 뜨지 않는다.
- **받는 꼴(이것만 Rust — 나머지는 아무것도 쓰기 전에 넘겨 거절도 파이썬 판이)**: 글인 photo · 엄격한 base64(표준 글자 · 맞는 `=` · 공백 없음 —
  파이썬 판 `b64decode` 는 엉뚱한 글자를 버리고 읽는다) · 기본(SOF0) 8비트 JPEG, 회색 1×1 또는 YCbCr(성분 번호 1 · 2 · 3, Y 1×1 · 2×1 · 1×2 · 2×2, Cb · Cr 1×1 —
  색차를 줄였으면 가로 · 세로 16 이상), 표지가 SOI 부터 빈틈 없이 · 표(DQT · DHT · DRI)가 libjpeg 가 멈출 꼴이 아님(번호 · 길이 · 부호 넘침 · DC 기호 15 넘음) ·
  쓰는 표가 모두 정의됨 · 훑기 하나(성분 전부 · Ss 0 Se 63 Ah Al 0) · 엔트로피 자료가 **EOI 로 끝나고 그 뒤에 아무것도 없음**(잘린 파일은 넘김 — PIL 'image file is truncated') ·
  RSTn 은 DRI 가 있을 때만 · 가로 · 세로 8192 · 2,400만 칸 이하 · zune-jpeg(엄격 모드)가 풀어 같은 크기.
  덧붙임 중 PIL 이 따로 읽어 결과가 갈릴 수 있는 것은 넘김: Exif(dpi 읽기) · ICC · MPF(MPO) · Photoshop · Adobe(색 변환) · 짧은 JFIF. PNG · 점진 · 산술 · CMYK · 12비트도 넘김(화면은 늘 canvas JPEG).
- 파이썬 판과 같게: 크기(PIL `thumbnail((1600, 1600))` 의 `round_aspect` — 시험이 PIL 13 이 낸 533가지와 견준다) · 방향(돌리지 않음) ·
  메타(PIL `_save`: JFIF APP0 1.01 · 단위 0 · 1×1 과 **마지막 COM 주석** — 빈 COM 이 마지막이면 없음, 그 밖은 버림) · 차례(400 · 404 를 사진보다 먼저, 같은 트랜잭션 —
  쓰기 실패는 되돌리고 넘긴다) · 저장 `state/replies/<기록 번호>.jpg`.
- 갈아타기(파이썬 판을 끈 뒤)에 Rust 가 정할 것: 넘기던 꼴의 답 — 아래 '남은 일' 4.

## 보고서 서버용 원자료 — `/api/alerts/raw` · `/api/kma/raw` · `/api/kma/pass`(12-06, 대신 받기는 **스위치 꺼짐이 기본**)

재난상황보고서 서버(jaenan)가 기상청 대신 이 서버에서 읽는 세 경로. 갈아타기(파이썬 판을 끈 뒤)에 넘길 곳이 없어지므로 **그 전에** 옮겨야 했다(위 '남은 일' 4).
세 처리기 모두 `request.state.user` 를 보지 않는다 — 답은 사람에 따라 다르지 않고, 통과 여부만 같으면 된다.

### 기계 열쇠 — 통과를 증명할 수 있을 때만(`raw::admitted`)

보고서 서버는 `X-GN-Key`(파이썬 판 `GN_API_KEY` — 환경변수, 없으면 키 파일)로 부른다. Rust 는 키 파일을 읽지 않으므로 그 값을 모른다 —
Rust 에 같은 이름의 환경변수를 줘도 '파이썬 판과 같은 값'은 배포가 지키는 약속일 뿐 증명이 아니다. 그래서:

1. 받는 곳(`origin`)이 local 이 아니면 넘긴다(모든 옮긴 경로와 같다).
2. 유효한 접속 쿠키(`auth::may_read`)면 Rust — decide 는 GET · NO_MACHINE 밖 경로에서 열쇠가 맞으면 MACHINE, 틀리면 쿠키로, 둘 다 통과다.
3. 그 밖에 `X-GN-Key` 가 있으면 **파이썬 판에 묻는다**(`raw::machine`): 손님 머리글에서 Cookie 만 뺀 것 · 같은 X-Forwarded-For(넘기기와 같은 붙이기) · 같은 Host 로
   `GET /api/kma/raw?path=` 를 보내 처리기의 404 `{"detail":"보관하지 않는 자료"}` 가 오면 통과다(DB · 바깥을 부르지 않는 갈래).
   decide 는 쿠키를 보기 **전에** OPEN · 시연 · 이 컴퓨터 · 계정 없음 · 기계 열쇠 순으로 통과시키고, 이 세 경로는 OPEN · NO_MACHINE 이 아니라
   물은 요청과 진짜 요청이 그 갈래들에서 같은 답을 받는다 — 물음이 통과면 진짜도 통과다. 남는 구멍: 물은 뒤 답하기 전(수 ms) 파이썬 판 열쇠가 바뀌는 때.
   값: 기계 열쇠 요청마다 파이썬 판에 작은 요청 하나(넘기기보다 가볍다 — 특보 원자료 · 원문 풀기 · 기상청 호출은 Rust 가).
4. 나머지(쿠키 없음 · 401 · 이 컴퓨터 Host 등)는 넘긴다.

### 그대로 옮긴 것

| 경로 | Rust 가 답하는 때 | 넘기는 때 |
|---|---|---|
| `GET /api/alerts/raw?tm=` | 위 문 + `tm` 이 비었거나 열두 자리 ASCII 숫자(틀린 날짜는 400 `tm=YYYYMMDDHHMM`) · 404 `그 시각 특보 수집 기록이 없다` | 다른 꼴의 tm(파이썬 `strptime` 이 한 자리 갈래 · 유니코드 숫자로 읽을 수 있다) · 같은 이름 둘 · 1000년 앞 · 본문이 JSON 목록이 아님 · 줄이 dict 아님 · 짝 없는 서로게이트 · 받은 때가 보이는 ASCII 아님(머리 latin-1) · 채움 조합 글자 |
| `GET /api/kma/raw?path=&q=` | 위 문 + 404 둘(`보관하지 않는 자료` · `받아 둔 원문이 없다`) · 원문 | path 빠짐(422) · 같은 이름 둘 · 본문이 BLOB 아님(TypeError) · zlib 깨짐 · content-type 이 머리에 그대로 못 싣는 꼴 |
| `GET /api/kma/pass?path=…`(`GN_KMA_PASS=1`) | 위 문 + 400 `받아 주지 않는 경로` · 200 · 502(`X-GN-Kma-Fail: 1`) | 스위치 꺼짐 · RAW_PATHS(파이썬 판이 `kma_raw` 에 쓴다) · path 없음/둘 · 경로에 `[A-Za-z0-9/_.-]` 밖 글자 · ASCII 아닌 인자 이름 · 기상청 content-type 이 이상한 꼴(그때는 파이썬 판이 **한 번 더** 묻는다) |

- 원문: `zlib.decompress` 그대로(끝난 뒤 남은 바이트는 버림 · 모자람은 넘김), content-type 은 starlette 규칙(`text/` 인데 charset 이 없으면 `; charset=utf-8`, 비었으면 `text/plain`).
- 대신 받기: `kma.passthrough` · `fetch_resp` 그대로 — authKey(대소문자 무시) · `path` 빼기, `dict(params)`(처음 자리 · 마지막 값) + `authKey` 를 httpx 쿼리 글(quote_plus)로,
  1분 기억(열쇠 = `raw_key` — disp=0 · help=0 빼고 이름순, 200 넘으면 오래된 100 비우기) · 동시 3개(세마포어 안에서 재시도까지) · 30초 시간 제한 · 실패면 0.8초 뒤 한 번 더 ·
  `raise_for_status` 글(httpx 문구 그대로 — `tide::status_text`) · 그림이 아니면 앞 400바이트 euc-kr(수집기 `text.rs`)에서 오류 표지 다섯 · 빈 응답 · 같은 곳 redirect 따라감(최대 20) ·
  502 본문 `{path} 실패: …`[:300].

### 스위치 · 키(`server/src/raw/pass.rs`)

| 환경변수 | 뜻 |
|---|---|
| `GN_KMA_PASS=1` | 켬(정확히 이 글). 없으면 `/api/kma/pass` 는 경로 표에 없다 — 바깥 요청 0 |
| `GN_KMA_PASS_URL` | 기상청 주소, **loopback 만**(`http://127.0.0.1:포트`, 경로 · 쿼리 없이). 기본값 없음 |
| `GN_KMA_PASS_LIVE=1` | 진짜 기상청 — 주소가 글자 그대로 `https://apihub-pub.kma.go.kr` 일 때만 받는다 |
| `GN_KMA_PASS_KEY` | 기상청 키(파이썬 판 ORG_API_KEY). 키 파일은 읽지 않는다. 공백 · 제어 글자가 있으면 뜨지 않는다 |
| `DISABLE_SSL_VERIFICATION` | 파이썬 판과 같은 뜻(기본: 검증 안 함) |

- 키 가리기: 오류 글에서 날것 · URL 인코딩 꼴(quote_plus · `/` 그대로) 모두 `***`(파이썬 판은 날것만 — 인코딩이 다른 키면 그 판 오류 글에 남는다, 알고 두는 차이). 로그에는 경로와 까닭만(URL 에 키가 든다).
- 까닭(2026-12-27, 파이썬 판과 다르다): 거부(4xx · 5xx)면 기상청이 보낸 글을 502 글 앞에 적고, 시간 제한은 빈 글 대신 어디서 멈췄는지 적는다 — 수집기와 같은 함수(`gn_collect::kma::refused` · `timed_out`). 보낸 글이 물은 주소를 되돌려 줄 수 있어 키부터 가리고 태그 · HTML 글자를 걷은 뒤 자른다.
- 쉬기 · 받아 두기(2026-12-27, 파이썬 판과 다르다): 거부당하면 재시도하지 않고 잇달아 거부당한 경로는 쉰다 — 수집기와 같은 `gn_collect::kma::Rests`(COLLECTORS.md '거부당하면 쉰다'), 그동안은 묻지 않고 502.
  받아 둔 예보(`keep.rs`) 가운데 지난 발표만 물은 주소(`tmfc2` 가 6시간 넘게 지난 것)는 스스로 다시 받지 않는다 — 전에는 중기예보에 이 규칙이 빠져 하루 4천 번쯤 헛되이 물었다.
- 시연판 · state 없음 · 주소 · 키 없음이면 켠 채로 뜨지 않는다.

### 호출 수(기상청 한도)

- 파이썬 판과 같은 규칙이라 **Rust 로만 오면** 호출 수는 같다. 기억(1분)은 프로세스마다라, 같은 요청이 1분 안에 두 판에 나뉘어 오면(보고서 서버가 `:8000` 을 직접도 부른다 · 기계 열쇠 물음이 잠깐 실패해 넘김) 두 번이 된다 — 많아야 '보고서 요청 수'만큼, 기상청 키는 같은 키(같은 한도)다.
- 넘기는 RAW_PATHS(보고서용 미리 받기와 같은 자료)는 파이썬 판이 묻는다 — 늘지 않는다. content-type 이 이상한 응답만 두 번(드묾).
- 수집기(`gn-collect`)와 따로 센다 — COLLECTORS.md 의 하루 호출 수에 보고서 요청은 원래 들어 있지 않다(요청이 올 때만).

### 알고 두는 차이 · 같음을 장담 못 하는 것

- 다른 곳으로 가는 redirect: 파이썬 판은 따라간다(httpx) — Rust 는 같은 곳(스킴 · 이름 · 포트)만 따라가고 나머지는 3xx 오류 글(바깥 주소로 새지 않게). 기상청이 그러는 일은 본 적 없다.
- 기상청 응답의 `Content-Encoding`: httpx 는 `Accept-Encoding: gzip, deflate` 를 보내고 풀어 준다 — Rust 는 보내지 않는다(기상청은 안 누른 본문을 준다). 요청 머리는 그 밖에도 다르다(User-Agent 등).
- 오류 표지 앞 400바이트에 채움 조합(A4D4…)이 있으면 파이썬은 한 글자로 합치고 Rust(수집기 `text.rs`)는 U+FFFD — 표지 글이 그 자리에 걸칠 때만 다르다.
- 시간 제한 · 연결 오류 글은 httpx(anyio) 글을 흉내 낸 것(`tide::send` 와 같은 표 — 조위 비교에서 견줌). 시간 제한은 위 '까닭'.

### 갈아타기 조건(대신 받기를 운영에서 켜기 전에)

1. Rust 에 `GN_KMA_PASS=1` · `GN_KMA_PASS_URL=https://apihub-pub.kma.go.kr` · `GN_KMA_PASS_LIVE=1` · `GN_KMA_PASS_KEY`(파이썬 판 ORG_API_KEY 와 같은 키 — 한도를 같이 쓴다) — **배포 스크립트를 고치는 일이라 사용자 결정**.
2. 보고서 서버가 `gisang.day`(Rust 앞)로 부르는가, `:8000` 으로 바로 부르는가를 본다 — 바로 부르면 Rust 는 답할 일이 없다(켜도 무해).
3. 켠 뒤 `docker logs gn-monitor-rs | grep -c '기상청 대신 받기 실패'` 와 파이썬 판 쪽 같은 오류 수를 견준다.
4. alerts/raw · kma/raw 는 스위치가 없다(읽기) — 기계 열쇠 물음 때문에 보고서 요청마다 파이썬 판에 작은 요청이 하나씩 간다.

## 옮긴 경로의 로그인

- Rust 는 **유효한 접속(켜진 계정 · 기한 남음 · 임시 비밀번호 아님)** 일 때만 직접 답한다. 401 · 403 · 기계 열쇠 · 이 컴퓨터 · DB 를 못 읽는 때는 파이썬 판으로 넘긴다.
- 지금 규칙은 **관리자 전용이 아닌 GET** 에만 맞다. 쓰기 경로를 옮길 때는 `auth.py` 의 `decide` 를 더 옮긴다.
- 답이 사람에 따라 다른 경로(prefs.js)는 `ported::read_as` → `auth::user` — 파이썬 판 `decide` 가 **(0, 이 쿠키의 사용자)** 를 줄 것이 확실할 때만
  `User { id, login, role, sigun }` 을 준다. 넘기는 것: GET 아님 · OPEN 경로(사용자 None) · `X-GN-Key` 머리(맞으면 MACHINE) · loopback Host(LOCAL 관리자일 수 있다) ·
  Cookie 머리 둘 이상 · 401 · 임시 비밀번호 · 모르는 역할 · ADMIN_ONLY 중 읽기도 막는 것(keys · auth/users · admin.html)을 관리자 아닌 사람이.
  시험(`auth::tests`)이 관리자 · 도 · 시군 · 임시 · 멈춤 · 기한 지남 · 모르는 역할 · 쿠키 없음 · 관리자 전용 경로를 다 본다.
- 12-03 에 `may_read` 도 조였다: Cookie 머리가 둘 이상이면(starlette 는 첫 머리만 읽는다) · 역할이 admin/do/sigun 이 아니면(파이썬 판 500) 넘긴다.
- 알고 두는 차이: 파이썬 판 `any_user` 10초 기억 — 첫 계정을 CLI(다른 프로세스)로 만든 뒤 10초 안에는 파이썬 판이 '계정 없음'(사용자 None)으로 볼 수 있다.
  `who` 60초 기억은 파이썬 판이 더 통과시키는 쪽이라 Rust 가 넘기면 같은 답이다.
- 알고 두는 차이: Rust 가 답한 요청은 접속 기한을 늘리지 않는다 · 파이썬 판 '받는 곳'(`/api/origin`)이 server · mix 인 경우는 보지 않는다(언레이드는 local 로 본다 — 확인할 것) · 응답에 `x-gn-by: rust` 가 붙는다.

- 받는 곳 설정(`origin`)이 server · mix 면 :8000 으로 넘긴다(파이썬 판 from_server 가 다른 서버로 넘기는 경우) — `ported.rs` 에서 모든 옮긴 경로 공통.
- 세 경로 다 사용자(역할 · 시군)에 따라 답이 달라지지 않는다 — 시군 사용자도 같은 답(파이썬 판 처리기 · 미들웨어 확인).
- '지금'은 `clock.rs`(파이썬 판 clock.py 처럼 `GN_NOW` 를 따른다, 없으면 TZ=Asia/Seoul 시계).

> [!warning] `/state:ro` 의 WAL DB 는 `-wal` · `-shm` 이 있어야 열린다 — 파이썬 판이 연결 하나를 붙든다(`db.keep_wal`, 12-03). 운영판 배포 뒤 `x-gn-by: rust` 로 확인할 것.

## 파이썬 판 메모리 상태 — runtime.json · 설정 다시 읽기 · 지구 좌표(12-06)

파이썬 판 프로세스 메모리 · 스케줄러에 묶여 막혀 있던 것들. 파이썬 판을 조금 고쳐(monitoring `rs-support` d14669a — **배포는 사용자가 손으로**) 받아 온 뒤 옮겼다.

### 파이썬 판 고침(`app/main.py` · `app/snaps.py` · `tests/test_shared_state.py`, 시험 369 → 375 통과)

- `SKIP_COLLECT` 가 주기 일 이름도 받는다 — `maint` · `reportwait` · `aiwatch` · `judgewarm` · `lawwatch` · `rhwpwatch` · `river` · `safety` · `sansatai`(전부터) · `its`.
  끈 일은 '곧바로 한 번'도 건너뛴다: 17시 대기 걸기(`POST /api/reports/wait`)의 바로 한 바퀴, `/api/river` · `/api/sansatai` 첫 요청 수집, 산사태 받기 설정 · 키 넣기의 바로 수집.
  수집기 이름(rain 등)은 전과 같다 — 스케줄 · 켤 때 한 번 · 받는 곳 local 로 돌릴 때만 끈다. **수동 조회(`POST /api/refresh/{kind}`) · `/api/rain` 의 빈 시각 채우기는 끈 수집기도 돈다**(운영이 `SKIP_COLLECT=bangjae` 라 바꾸지 않았다).
- `state/runtime.json`(바뀔 때 + 30초마다, 서버로 떴을 때만): `reports_busy`(보고서 서버를 기다리는 수) · `collecting`(수집 스케줄러가 도는가) · `snaps_job`(굳히기 일 — JSON 으로 못 쓰면 `snaps_job_unknown`) · `demo` · `snap` · `state` · `snaps_dir` · `at`(쓴 시각).
- DB 설정을 밖(Rust)이 바꾸면 맞춘다(`sync_settings`): 수집 주기 · 절약 모드 → `reschedule_all()`, `sigun_stage_over` → `aireport.reset_cache()` + 근접 목록 비우기, `ai_wiki` → `ai.reset_wiki_cache()`.
  30초마다 + `/api/ai/report` · `/api/ai/watch` · `/api/judge` · `/api/ai/situation` 요청마다. 파이썬 판이 스스로 쓴 것은 다시 비우지 않는다(`settings_seen`).
- **배포하면 운영에서 바뀌는 것**: `state/runtime.json` 하나가 생겨 30초마다(그리고 보고서 만들기 앞뒤 · 시연 굳히기 시작 · 끝 · 받는 곳 바꾸기 때) 다시 쓰인다(수백 바이트, `.runtime.<pid>.tmp` 를 거쳐 바꿔 넣기).
  30초마다 DB 설정 두 줄(`sigun_stage_over` · `ai_wiki`)을 읽고 수집 주기를 다시 센다, 판정 · 상황 · 근접 · 보고 요청마다 같은 읽기 한 번. 설정을 이 프로세스만 바꾸는 동안(지금)은 스케줄 · 캐시 · 답이 전과 같다.
  `SKIP_COLLECT=bangjae`(지금 배포)는 전과 같은 일만 끈다. 로그에 'DB 설정이 밖에서 바뀌었다' 는 Rust 가 쓴 때만.

### Rust

- `runtime.rs` — `GET /api/status`(collect_log · POLL_DEFAULT · `conf::intervals` · qpf.cfg · publish + runtime 의 reports_busy) · `/api/origin`(origin.cfg + collecting) · `/api/snaps`(state/snaps/*/meta.json + job).
  읽기라 스위치 없음(다른 읽기처럼 유효한 접속일 때만, 받는 곳 local 일 때만). 넘기는 것: runtime.json 이 없음(이 고침 전 파이썬 판 — 지금 운영) · 90초보다 낡음 · 시연 ·
  `GN_REPORTS=1`(Rust 가 기다리는 보고서 수는 그 파일에 없다 — status) · 굳히기 일을 모름 · 시연 폴더가 기본이 아님 · meta.json 이 폴더 · 바로가기 · dict 아님 · NaN · 글 아닌 now(snaps).
- `PUT /api/settings/intervals` · `/api/settings/saver`(`GN_WRITE=1`) — `edit.rs`. 저장된 것과 합치고 `int()` 가 오류(500) · 애매한 값이면 넘긴다. **쓴 뒤 답을 미리 셈**(되돌리는 쓰기 — `trial`)해 파이썬 판이 쓰고 나서 500 을 낼 꼴(절약 모드 + 글 주기 등)이면 쓰지 않고 넘긴다.
- `PUT /api/ai/sigunstage`(`GN_WRITE=1` + `GN_AI_WIKI=1`) — `wiki::stage_plan` · `stage::put_text`(ai.set_override: 시군 · 단계 400 글, 24시간 지난 · 모르는 열쇠를 버린 묶음에 넣기 · 빼기, 바꾼 시각은 이 컴퓨터 시계). 답은 GET 과 같은 `sigun_stages`(쓴 뒤 — 되돌리는 쓰기로 미리).
- `geocode.rs`(`GN_GEOCODE=1` + `GN_AI_WIKI=1` + `GN_STATE`, 기본 꺼짐) — 아래.

### 지구 좌표(GN_GEOCODE)

- 파이썬 판 geocode.run 그대로: 위키 `data/지구좌표.csv`(지적도) · `지구좌표_수동.csv`(위키 수동) · DB `dz_pos`(화면에서 넣은 것) 위에, 남은 지구 · 근사(…중심)만 브이월드에 지번 → 도로명, 실패마다 1.5 · 3 · 6 · 12초 쉬고 4번, 동시 2.
  결과(POS · 근사 · 출처 · 못 찾은 이유)는 **Rust 메모리에만** — 약관(저장 금지). 켤 때 한 번 · `POST /api/geocode` · 파이썬 판이 화면 좌표를 지웠을 때(DB `dz_pos` 에서 빠짐을 보고) 다시 받는다.
- 주소 `GN_GEOCODE_URL` 은 loopback 만. 진짜 주소는 `GN_GEOCODE_LIVE=1` 과 글자 그대로의 `https://api.vworld.kr/req/address` 일 때만(`live::conf`). 키는 `GN_GEOCODE_KEY`(환경변수만, 없으면 '키 없음' — 파이썬 판과 같은 글).
- 답: `GET /api/geocode`(status) · `/api/districts?sigun=`(contacts.districts) · `/api/districts/geo`(관리 목록 — 출처 · 메모). `/api/districts/all` 은 지형 · 수위 · 저수지 메모리(terrain.of)가 들어 넘긴다.
- 화면 좌표 고치기(`PUT /api/districts/geo`)는 파이썬 판 — Rust 는 다음 요청 때 `dz_pos` 의 차이를 set_manual 처럼(넣음: 좌표 · '직접 입력' · 근사 · 못 찾음 지움, 뺌: 지우고 다시 받기) 얹는다.
- 파이썬 판이 예외로 멈출 꼴(글 아닌 이유 · `float(None)` · 열 없는 CSV · 숫자 아닌 dz_pos 좌표) · 따라 하기 애매한 꼴(밑줄 · nan 좌표 글 · utf-16 응답)이면 `unsure` — 그 뒤로 넘긴다(다시 받기로 풀린다).

### 알고 두는 차이 · 같음을 장담 못 하는 것

- Rust 가 주기 · 절약 모드를 쓰면 파이썬 판 스케줄러는 **30초 안에**(또는 판정 · 보고 요청 때) 다시 걸린다 — 파이썬 판 혼자는 곧바로. 그 사이 한 번 옛 주기로 부를 수 있다(기상청 호출 수). 답은 같다.
- Rust 가 단계를 쓰면 파이썬 판 보고 기억은 다음 보고 · 근접 · 판정 요청 때 비워진다(같은 답), aiwatch 텔레그램 바퀴(5분)는 30초 안에.
- runtime.json 은 바뀐 뒤 쓰기까지 짧은 틈이 있다(보고서 걸기 · 끝 직후 몇 ms). 파이썬 판이 죽으면 90초 동안 낡은 값을 낼 수 있다(그 뒤 넘김 — 넘기면 502).
- 지구 좌표는 두 판이 각자 받는다 — 브이월드 답이 그 사이 바뀌면 다르다. 화면에서 dz_pos 에 없던 지구의 좌표를 '지우면' 파이썬 판은 메모리에서 빼고 다시 받지만 DB 글이 그대로라 Rust 는 모른다(끝 결과는 같다 — 다시 받은 좌표).
  dz_pos 가 바뀐 것은 Rust 가 다음 지구 좌표 요청 때 본다.
- 안 옮긴 것: `POST /api/refresh/{kind}`(수집기를 돈다 — 수집 단계와 같이), `PUT /api/settings/ai-wiki`(그 PC 손님만 — 운영은 늘 403, 넘겨도 같다), `POST`/`DELETE /api/snaps` · `/snap/*`(시연 묶음), `/api/districts/all`, `PUT /api/districts/geo`.

### 갈아타기 조건(켜기 전에)

1. 파이썬 판이 이 고침 뒤 판인가 — `state/runtime.json` 이 있고 30초마다 바뀌는가. 없으면 Rust 는 status · origin · snaps 를 넘긴다(안전 — 답이 오늘과 같다).
2. `GN_GEOCODE=1` 은 사용자 결정: 브이월드 호출이 두 배(켤 때 — 좌표 CSV 에 없는 지구 · 근사 수만큼), `GN_GEOCODE_KEY` 를 Rust 배포 설정에(키 파일은 읽지 않는다), 진짜 주소는 `GN_GEOCODE_LIVE=1`.
3. 주기 · 절약 · 단계 쓰기는 `GN_WRITE=1`(위 '4단계 쓰기' 조건 그대로) — 파이썬 판이 이 고침 뒤 판이어야 스케줄 · 보고 기억이 따라온다(옛 판이면 다시 켤 때까지 옛 주기).

## 두 변수 판단 — `GET /api/bivar`(12-06, 위키 스위치 `GN_AI_WIKI=1` 뒤 — `server/src/gridcalc/bivar.rs`)

- 파이썬 판 `bivar.build`(실황): 누적 구간(지도 설정 — acc 와 같은 `acc_window` · `_acc_keys`) 정시 격자 + 가장 최근 초단기 +1 ~ +6(5km → 500m, 결측 0) →
  시각마다 9색 RGBA · 빗금 RGB · 1시간 L(0.5㎜, 255 막힘) 그림, 칸 수(3×3×4), 시군 줄(`round` · `round(,1)` · 넘은 끊는 값 수), 읍면동 그림 · 판정값(`v` — 근거 글은 판정값 CSV 를
  `csv.DictReader` 로, 항목 칸 없음 → 빈 것 · 짧은 줄 · 같은 항목은 뒤의 것). 그림은 **풀어 낸 모드 · 크기 · 픽셀이 같다**(PNG 바이트는 다르다 — qpf 에서 받아들인 규칙을 사용자가 이 경로에도).
  Rust 는 앞으로 6시각 창만 들고 차례로 읽는다(파이썬 판은 구간 전부를 메모리에 — 192시간이면 수백 MB).
- **파이썬 판 기억 `_CACHE`**: 열쇠가 (시각들 · 초단기 발표 · 끊는 값 7개)뿐이라 같은 열쇠 동안 늦게 온 정시 격자 · 바뀐 판정값 CSV(근거 글 · 다른 판정값)는 옛 답에 안 든다.
  Rust 는 열쇠가 생길 수 있었던 가장 이른 때(마지막 정시 · 쓴 초단기 격자의 mtime, 여유 2초)보다 뒤에 바뀐(mtime · ctime) 구간 정시 격자 · 판정값 CSV 가 있으면 넘긴다.
  고쳐 쓴 격자(만든 때보다 2초 넘게 늦은 mtime — 파일 시스템이 만든 때를 알려 줄 때만)도 넘긴다. 내용만 같은 이름으로 바꿔 끼우는 것은 acc 와 같은 약속(수집기는 고쳐 쓰지 않는다 — tmp + rename).
- 넘김: 위키 스위치 꺼짐 · 설정 `ai_wiki` 있음 · 판정값을 장담 못 함(`Rules::read` — 없음 · 12초 안에 바뀜 등) · `case`(빈 글이 아니면 — 사례 격자를 옮기지 않았다) · 같은 쿼리 둘 · 404 · 못 읽는 격자(파이썬 판 500) · 위의 기억 구멍.

## 화면 파일 — Rust 가 직접 낸다(12-06, 스위치 없음 — `server/src/screens.rs`)

운영 파이썬 판은 더 배포하지 않는다(사용자 결정) — 화면 고침이 Rust 배포로 나가게 화면 파일을 Rust 가 낸다.

- **이미지**: Dockerfile 이 `/srv/static` 에 복사(`GN_STATIC=/srv/static`, COPY 는 수정 시각을 그대로 — `{{V}}`). 로컬은 `GN_STATIC` 없으면 상자의 `data/static`, `GN_STATIC=`(빈 값)이면 꺼짐 — 전부 넘긴다.
- **같게 한 것**: starlette StaticFiles · FileResponse(content-type 은 파이썬 mimetypes 기본 표 — 표에 없는 확장자는 넘김, etag `md5("{st_mtime}-{size}")` · last-modified · accept-ranges ·
  If-None-Match / If-Modified-Since → 304(etag 만)), `map_page`(js · css · map.html 의 가장 늦은 mtime_ns 16진 끝 10자를 `{{V}}` 에, etag 없음 · 조건 요청 안 봄 —
  HEAD 는 FastAPI 가 안 받아 StaticFiles 의 날 파일), no_cache_html(`no-cache, must-revalidate`), 보안 머리, GZip(2000 바이트 이상 · 그림 빼고 `Vary` — gzip 을 안 받아도).
- **로그인 — 같음을 장담할 때만**: OPEN(`/login.html` · `/css/pages.css`)은 쿠키 없이. 나머지는 유효한 접속 쿠키(`auth::may_read`), `/admin.html` 은 관리자 쿠키의 GET(`auth::user`).
  HEAD + `X-GN-Key` · 쿠키 없음(303 → `/login.html?next=`) · 401 · 403 · 이 컴퓨터 · 계정 없는 서버 · 임시 비밀번호 · Range · 없는 파일 · 폴더 · 이상한 경로(`%` · 점 마디) ·
  파이썬 판 경로(`/api/` · `/t/` · `/r/` · `/snap/` · `/terrain/t/`)는 넘긴다.
- **알고 두는 차이**: etag · last-modified · `{{V}}` 값은 파일 수정 시각이라 두 판(다른 이미지)에서 다르다 — 본문 · 다음 요청은 같다(브라우저는 한 번 새로 받는다).
  If-Modified-Since 의 요일이 날짜와 안 맞으면 Rust 는 200(파이썬 parsedate 는 304). gzip 바이트(압축 수준 같은 9, 결과는 기억해 둔다)는 달라도 되는 것.

## 남은 일(12-06 — 무엇이 아직 파이썬 판인가 · 왜 · 무엇이 있어야 옮기나)

> [!info] 같은 날 하천 · ITS · 산사태 · 저수지(`/api/river` · `/api/safety` · `PUT /api/settings/slide` — 스위치 뒤)와 현장 회신 · 현장 링크(`/api/reply/*` · `/api/field/actions` · `/r/*`) · 지구 필지(`/api/districts/shapes`)를 옮겨 합쳤다.
> 아직 파이썬 판: `/api/districts` · `/all` · `/geo`(지오코딩 좌표가 파이썬 판 메모리) · ~~`/r/{token}/gauge`(판정)~~(12-06 판정과 함께 — 운영 파이썬 판에 `ai_nocache` 가 없어 늘 넘김) · 현장 사진 올리기(12-06 사진 스위치 뒤로 — 위 '현장 사진 올리기') · 하천 텔레그램 알림. 스방(`bangjae`)은 옮기지 않는다(사용자 결정 12-04).
> 같은 날 법령 · rhwp 감시 · 하천 텔레그램 알림 · 산림청 산사태정보시스템(`/api/law*` · `/api/rhwp/run` · `/api/sansatai` · `risk.png` — 스위치 뒤, 갈아타기 전용)을 옮겼다.
> 이어서 파이썬 판을 조금 고쳐(SKIP_COLLECT 주기 일 · runtime.json · 설정 다시 읽기) status · origin · snaps · 주기 · 절약 · 단계 쓰기 · 지구 좌표(`GN_GEOCODE`)를 옮겼다(위 '파이썬 판 메모리 상태'). `/api/districts/all` 은 아직 파이썬 판.

### 2. 안 옮긴 경로 · 일 — 까닭과 필요한 것

| 무엇 | 왜 지금 같은 값을 장담 못 하나 | 옮기려면 — 사용자 결정 / 파이썬 판 고침(monitoring) |
|---|---|---|
| ~~`GET /api/status`~~ | 12-06 옮김 — 파이썬 판이 `state/runtime.json` 에 적는다(위 '파이썬 판 메모리 상태'). mix 면 넘긴다. 배포(deploy.sh)는 지금처럼 `:8000` 을 읽는다 | `GN_REPORTS=1` 이면 넘긴다 — Rust 가 기다리는 보고서 수를 더하는 것은 보고서 창 갈아타기 때 |
| ~~`GET /api/origin`~~ · `PUT /api/origin` · `POST /api/origin/test` | GET 은 12-06 옮김(collecting 은 runtime.json). PUT 은 그 스케줄러를 멈추고 · 다시 돌리고 · 곧바로 수집, test 는 다른 서버를 부른다 | PUT · test 는 수집 스케줄러가 Rust 로 온 뒤(아래 '주기 일'). 그전에는 넘긴다 |
| ~~`GET /api/snaps`~~ · `POST`/`DELETE /api/snaps` · `/snap/{name}` | GET 은 12-06 옮김(job 은 runtime.json). POST 는 파이썬 판 모듈 여럿으로 시연을 굳히는 뒤 일 · `/snap` 은 시연 서버를 다시 띄움(exec) | 만들기는 시연 묶음 통째(큰 일 — 시연 서버는 Rust 를 안 붙인다) |
| `GET`/`POST /api/geocode` · `/api/districts` · `/geo` | 12-06 `GN_GEOCODE=1` 뒤로 옮김 — Rust 가 브이월드를 따로 부른다(호출 두 배, 위 '지구 좌표') | 켜기는 사용자 결정(키를 Rust 에 · 호출 두 배). `/api/districts/all`(지형 · 수위 메모리) · 좌표 고치기 PUT 은 넘긴다 |
| `GET /api/admin/mem` · `/api/server-update`(GET · POST) · `/api/update*` · `/api/storage`(+cleanup) | 파이썬 프로세스의 메모리 · 판(`APP_VERSION`) · 파일 나이 · 갱신 부탁 · 지우기(쓰는 중인 state 전체) | 갈아타기(5단계)에서 Rust 판 것을 새로 정한다(옮길 대상이 아니라 바꿀 대상) |
| ~~`PUT /api/settings/intervals` · `PUT /api/settings/saver`~~ · `POST /api/refresh/{kind}` | intervals · saver 는 12-06 옮김(`GN_WRITE=1`) — 파이썬 판이 설정을 30초 안에 다시 읽어 스케줄러를 맞춘다. refresh 는 수집기를 그 자리에서 돈다(조위만 `GN_TIDE`) | refresh 는 수집을 Rust 가 맡은 뒤 |
| ~~`PUT /api/ai/sigunstage`~~ | 12-06 옮김(`GN_WRITE=1` + `GN_AI_WIKI=1`) — 파이썬 판이 `sigun_stage_over` 가 바뀐 것을 보고 보고 기억 · 근접 목록을 스스로 비운다(보고 · 근접 · 판정 · 상황 요청마다 · 30초마다) | — |
| `PUT /api/settings/ai-wiki` | 파이썬 판 `set_wiki` — 폴더 확인 · 설정 쓰기 · 위키 기억 전부 비우기, 그리고 손님이 127.0.0.1 일 때만. 기억 비우기는 12-06 부터 파이썬 판이 `ai_wiki` 를 다시 읽어 스스로 한다 | Rust 가 쓸 수는 있게 됐지만 운영(도커)에서는 손님이 늘 바깥이라 403 — 넘겨도 같은 답이라 옮기지 않았다 |
| `POST /api/ai/wiki/reset` · `/api/ai/ask` · `/api/settings/ai-llm(/start)` · `/api/settings/ai-alert` · `/api/ai/alert-test` | 위 'AI · 위키 읽기 — 안 옮긴 것' 그대로(기억 비우기 · LLM CLI · 텔레그램 키가 키 파일) | 텔레그램 · LLM 키를 Rust 에 환경변수로 줄지(사용자 결정) |
| ~~`GET /api/judge`~~ · ~~`/api/ai/situation`~~ · ~~`/api/ai/watch`~~ · ~~`/api/ai/report`~~(12-06 — 아래 'AI 보고') · `/api/bivar` · ~~`/r/{token}/gauge`~~ + 주기 일 `aiwatch`(5분, 텔레그램) · `judgewarm`(2분) | 12-06: lookup 을 Rust 로 · 파이썬 판 시간 기억을 끄는 `GN_AI_NOCACHE`(monitoring rs-judge-support) → situation · watch 옮김(아래 '상황판단 · 근접 목록'). judge · gauge 는 12-06 옮김(갈아타기용 — 아래 '판정 · 현장 링크 판정'), 남은 막이: report 는 aireport 1148줄, 두 주기 일은 DB 쓰기 · 텔레그램, bivar 는 PIL PNG 바이트 | 위 '판정 묶음 — 아직 못 옮긴 것' 표 |
| ~~`GET /api/law` · `POST /api/law/run` · `POST /api/rhwp/run` + 주기 일 `lawwatch` · `rhwpwatch`~~ | 12-06 옮김 — 스위치 `GN_LAW` · `GN_RHWP`(+ `GN_WRITE`), 키는 환경변수 | 남은 것: 파이썬 판 rhwpwatch 를 끌 스위치(아래 todo) · 진짜 보고서 서버 `/health` 를 부를 길(사용자 결정) |
| ~~`GET /api/sansatai` · `/api/sansatai/risk.png` + 주기 일 `sansatai`~~ | 12-06 옮김 — 스위치 `GN_SANSATAI`(+ `GN_WRITE`, 갈아타기 전용 · 파이썬 판은 `SKIP_COLLECT=sansatai`). 결정 셋(픽셀 · 메모리+파일 · 쿠키 조금)과 가짜 계정으로 | 남은 것: 진짜 화면 응답 꼴 표본(기관 계정) |
| ~~`GET /api/grid/emdday` · `testrain` · 사례 · 합성 · `aws`/`aws60` 층~~ | 12-06 `GN_NO_PYTHON=1` 뒤로 옮김(아래 '지도 사례 · 합성 · 시연') | — |
| `/api/keys`(GET · PUT) · `/api/aws/match` · `/api/docs*` · `/api/keydoc/{slug}` · `/terrain/t/*`(지형 조각 — config.TERRAIN) · `/snap/{name}` | 위 표 '(안 옮김 — …)' 줄 그대로. `/map.html` · 화면 파일은 12-06 옮김('화면 파일') | 같다 |

### 3. 주기 일(파이썬 판 스케줄러) — 누가 돌리나

| 일 | Rust | 넘겨받는 데 필요한 것 |
|---|---|---|
| 수집기 alerts · rain · minute · forecast · short · prefetch · odam · grid · snow · qpf · alerts_backfill | `gn-collect`(시험 state 에서만, 나란히 시험 고리 `run`) · 12-06 **운영 수집 고리** — 서버 스위치 `GN_COLLECT_ALL=1`(최종 갈아타기 전용, 꺼짐이 기본 — 주기 설정 · 절약 모드 · 켤 때 한 번 · backfill · 04:20 maint · 수동 조회 · `/api/rain` 채우기, [[COLLECT-ALL]]) | 운영 state 에 쓰기 허락(사용자 결정) · `SKIP_COLLECT` 로 파이썬 판 그 수집기 끄기 · 주기 설정 · 절약 모드 · 수동 조회(위 표) · 수집 컨테이너 배포 |
| tide | 서버 스위치 `GN_TIDE=1`(따로 모음 — 호출 두 배) | 위 '조위' 갈아타기 조건 |
| maint(04:20) | `gn-collect maint` · `maint-daily`(12-06 — 시험 state 에서만) | 파이썬 판 `SKIP_COLLECT=maint`(12-06 — 이 고침 뒤 판) + 운영 state 에서 지우기 허락(사용자 결정) |
| reportwait(1분) | 서버 스위치 `GN_REPORTS_TICK=1` | 파이썬 판 `SKIP_COLLECT=reportwait`(12-06 — 걸기의 곧바로 한 바퀴도 끈다). 넘어간 `POST wait` 가 파일을 쓰는 것은 남는다(위 '17시 대기') |
| aiwatch(5분) · judgewarm(2분) | aiwatch: 서버 스위치 `GN_AIWATCH=1`(12-06, 갈아타기 전용). judgewarm: 옮길 것 없음 | 위 판정 묶음 표. 끌 이름 `SKIP_COLLECT=aiwatch,judgewarm`(12-06). `GN_AI_NOCACHE=1` 이면 judgewarm 은 헛일 |
| lawwatch · rhwpwatch | 서버 스위치 `GN_LAW` · `GN_RHWP`(12-06) | 파이썬 판 쪽: lawwatch 는 LAW_OC 를 지우면 멈춤, rhwpwatch 는 끌 스위치 없음(아래 todo) · 끄는 이름 `SKIP_COLLECT=lawwatch,rhwpwatch`(12-06) |
| river · safety(산사태 · 저수지) · its | 서버 스위치 `GN_RIVER` · `GN_SAFETY` · `GN_ITS`(12-06) · safety 침수흔적은 `gn-collect safety_flood` | 위 '하천 · ITS · 산사태 · 저수지' 갈아타기 조건. 파이썬 판 쪽은 `SKIP_COLLECT=river,safety,its`(12-06 — 첫 요청 · 키 넣기 · 산사태 설정의 바로 수집도) 또는 키 빼기 |
| sansatai | 서버 스위치 `GN_SANSATAI`(12-06) | 파이썬 판 `SKIP_COLLECT=sansatai` |
| bangjae | 옮기지 않음(사용자 결정 12-04) | — |

> [!done] 12-06 — `SKIP_COLLECT` 가 `maint` · `reportwait` · `aiwatch` · `judgewarm` · `lawwatch` · `rhwpwatch` · `river` · `safety` · `its` 도 이름으로 끈다(monitoring rs-support d14669a — 배포는 사용자가).
> 이름이 없으면 전과 같다. Rust 쪽 것을 켜는 날 파이썬 판 것을 하나씩 끈다.



### 4. 갈아타기(5단계 — 파이썬 판을 끈 뒤) 때 Rust 의 몫 — 지울 넘기기 · 새로 정할 답(12-06 제안, 사용자 결정)

지금 Rust 의 넘기기는 대부분 '파이썬 판과 같은 답을 장담 못 한다'는 까닭이다. 파이썬 판이 꺼지면 넘길 곳이 없으므로, 갈아타는 날 아래처럼 **Rust 의 답을 정의**하고 넘기기를 지운다.
비교기는 그날부터 파이썬 판이 아니라 이 정의를 시험한다.

> [!done] 12-06 — 이 표의 제안을 `GN_NO_PYTHON=1` 뒤에 Rust 의 답으로 정했다(아래 '파이썬 판 없이' — 경로별 답 · 갈아타기 조건).

**그냥 지워도 되는 넘기기(파이썬 판 기억 · 시간 구멍 때문에만 있는 것 — Rust 는 매번 새로 셈하므로 답이 더 맞다)**

| 넘기기 | 있는 곳 | 갈아탄 뒤 |
|---|---|---|
| `/api/bivar` 기억 구멍(마지막 정시보다 늦게 온 정시 · 바뀐 판정값 CSV) | `gridcalc/bivar.rs` | 지움 — 늘 새로 셈 |
| acctable '지금' 칸 1시간 격자가 일강수보다 늦게 생김(`_ACC_CACHE`) | `gridcalc.rs` | 지움 |
| 판정값 CSV 가 막 바뀜(`rules::FRESH` 12초) · 위키 글 · lookup.py ctime 증명(비우기 뒤 2초) | `wiki/*.rs` | 지움 — 판 못 박기(`PORTED` sha256)도 지우고 Rust 판을 원본으로 |
| `/api/reports/wait` 잘린 글 · `runtime.json` 낡음(90초) · 없음 | `reports.rs` · `runtime.rs` | 지움 — 상태는 Rust 것(17시 대기 · 수집 상태를 Rust 가 직접 안다) |
| 잠금 번호 틀림 기억 나눔(넘긴 요청은 파이썬 판이 셈) | `contacts.rs` | 지움 — 하나의 기억 |
| `/api/rain` 깊이 늘리기 · 빈 시각 채우기(파이썬 판이 요청 때 쓴다) | `rain.rs` | 수집기(gn-collect)로 — 요청은 읽기만 |
| 위키 `ai_wiki` 설정이 비지 않음 · 다른 위키 폴더 | `wiki.rs` | Rust 가 그 설정을 읽어 그 폴더를 쓴다(붙인 폴더 안일 때) |
| 지도 · 설정 값의 파이썬 표기(repr · `int()` 오류 글)가 드는 꼴 | `mapset.rs` · `edit.rs` · `conf.rs` | 400 + Rust 오류 글(화면은 detail 만 띄운다) |

**Rust 가 새로 정할 답(파이썬 판 동작을 그대로 옮길 수 없거나 옮길 까닭이 없는 것)**

| 경로 · 일 | 지금 | 제안 |
|---|---|---|
| 현장 사진 — 넘기던 꼴(PNG · 점진 · Exif · ICC · CMYK · 느슨한 base64 · 큰 그림 · 작은 색차 줄임) | 파이썬 판 PIL | 점진 · PNG · Exif 는 image 로 받고(Exif 방향은 지금처럼 **돌리지 않음**, 메타는 지금 규칙), 그 밖은 400 `사진을 읽지 못했습니다`. 한도는 6MB 본문 · 2,400만 칸 그대로 |
| ~~`/api/bivar?case=` · `/api/grid/*?case=` · 사례 흐름~~ | 12-06 옮김(`GN_NO_PYTHON`) | 사례 격자를 바이너리에 넣고 같은 셈 — 아래 '지도 사례 · 합성 · 시연' |
| ~~`/api/grid/emdday`~~ | 12-06 옮김(`GN_NO_PYTHON`) | 매번 셈 — 'siguns' 는 sigun 을 주었을 때만 목록(파이썬 판 기억 없는 첫 답과 같다) |
| ~~`/api/grid/*?test=1` · `testrain`~~ | 12-06 옮김(`GN_NO_PYTHON`) | Rust 합성 격자(끝자리는 Rust 셈) |
| `aws` · `aws60` 면 · `basis=aws` | IDW 이웃 고르기 동률이 numpy argpartition 에 달림 | 동률은 지점 차례(번호 작은 것)로 정한다 |
| `/api/judge` · `/r/{token}/gauge`(12-06 옮김) | 파이썬 판 `ai_nocache` 일 때만 Rust(운영 파이썬 판에는 없다 — 늘 넘김) · 지구 자리 강수 · AWS 면 · 지구 좌표 · 하천 · 조위 · 산사태는 파이썬 판에 묻는다 | 위 '판정 · 현장 링크 판정 — 갈아타기 때' 표 그대로(문 지움 · Rust IDW · `GN_GEOCODE` 좌표 · Rust 하천 · 조위 · 산사태 · 30초 칸 없음) |
| `/api/districts/all` | 지형 · 하천 · 저수지 메모리(`terrain.live`) + 지구 좌표 | 지구 좌표(GN_GEOCODE) 위에 지형 꼬리표를 Rust 가(terrain 옮기기 — 따로 일). 그전에는 `tf` · `tg` 없이 내는 것은 화면 카드가 비므로 하지 않는다 |
| `PUT /api/districts/geo` | 파이썬 판 메모리 + DB `dz_pos` | Rust `geocode` 메모리 + DB(같은 표). 지우면 다시 받기(GN_GEOCODE 의 run) |
| `POST /api/refresh/{kind}` | 그 자리에서 파이썬 판 수집기 | 12-06 옮김 — `GN_COLLECT_ALL=1` 일 때 그 수집기를 서버 안 고리로 한 번(같은 잠금 — 주기 실행과 겹치면 기다림, `result` 는 null). 조위는 지금처럼(`GN_TIDE`). [[COLLECT-ALL]] |
| ~~`POST /api/snaps` · `DELETE /api/snaps/{name}` · `/snap/{name}`~~ | 12-06 옮김 — 2026-12 에 시연 기능을 없애 지금은 410 | 아래 '지도 사례 · 합성' |
| `/api/admin/mem` | 파이썬 객체 크기 | Rust 프로세스 RSS · 기억 표 크기(새 JSON — 화면 관리 창만 쓴다) |
| `/api/server-update` · `/api/update*` · `/api/storage(/cleanup)` | 파이썬 판 판 · git pull · 다시 띄우기 · state 크기 | update 는 배포(updater.sh)가 하므로 404, server-update 는 Rust 판 커밋 · 빌드 시각, storage 는 같은 셈(폴더 크기)을 Rust 가 · cleanup 은 maint 와 같은 문 |
| `/api/alerts/raw` · `/api/kma/raw` · `/api/kma/pass` | 12-06 옮김 — 기계 열쇠는 파이썬 판에 물어 증명(아래 '보고서 서버용 원자료'), 대신 받기는 `GN_KMA_PASS` 뒤 | 물음(`raw::machine`)을 Rust 의 `GN_API_KEY`(환경변수, `hmac.compare_digest` 처럼 일정 시간 견주기 · GET 만 · NO_MACHINE 은 403)로 바꾼다. 대신 받기의 RAW_PATHS 넘김은 `kma_raw` 쓰기(쓰기 스위치)로, 채움 조합 글자(넘김)는 Rust 가 만든다(파이썬 코덱 표 — `ksx_truth.py` 에 8바이트 꼴이 있다) |
| `/api/keys` · `/api/keydoc` · `/api/docs*` · `PUT /api/settings/ai-wiki` · `ai-llm` · `ai-alert` · `/api/ai/ask` | 키 파일 · docs 폴더 · LLM CLI | 키는 환경변수(사용자 결정), docs 는 이미지에 넣어 읽기만, LLM 은 HTTP API 만 |

## 파이썬 판 없이 — `GN_NO_PYTHON=1`(12-06, **꺼짐이 기본** · 갈아타기 전용 — `server/src/nopy.rs`)

> [!info] 12-06 사용자 결정 — 운영 파이썬 판은 더 배포하지 않는다. 이 스위치는 위 '남은 일' 4 의 제안을 그대로 Rust 의 답으로 정한 것이다.
> 비교기(파이썬 판과 견주기)는 돌리지 않았다 — cargo build · clippy · fmt · 단위 시험 · loopback 연기 시험(아래)만.

> [!tip] 12-06 — 파이썬 판 경로 · 주기 일 · 모듈 전부와 Rust 의 받는 곳은 [[PORTING-DONE]](이관 때 monitoring-rs 의 도구로 센 목록),
> 최종 갈아타기 차례 · 단 하나의 docker run 처방 · 되돌리기는 [[CUTOVER]](`deploy/unraid/final-cutover.sh check|apply|rollback`).
> 같이 더한 것: `/healthz` · SIGTERM · 빠진 쿼리 422 · `GN_REPORT_LIVE` · `GN_TG_LIVE`(보고서 창) · 침수흔적도(`GN_SAFETY_FLOOD_KEY`).

### 스위치 · 같이 켜야 할 것(없으면 **뜨지 않는다**)

- 반드시: `GN_NO_PYTHON=1` · 쓸 수 있는 `GN_STATE` + `GN_WRITE=1` · `GN_AI_WIKI=1`(+ `GN_WIKI`) · `GN_TIDE=1` · `GN_RIVER=1` · `GN_ITS=1` · `GN_SAFETY=1` · `GN_GEOCODE=1`
  (각자의 `_URL` · `_KEY` · `_LIVE` · ITS · 산사태는 `_CUTOVER=1` — 위 절들 그대로).
- 권장(꺼져 있으면 그 경로는 503 — 켤 때 로그에 하나씩 적는다): `GN_REPORTS=1`(+ `GN_REPORTS_TICK=1`) · `GN_AIWATCH=1` · `GN_LAW` · `GN_RHWP` · `GN_SANSATAI` · `GN_KMA_PASS` · `GN_REPLY_PHOTO` 는 필요 없음(아래).
- `GN_API_KEY` — 기계 열쇠(보고서 서버가 `X-GN-Key` 로 부른다). Rust 가 일정 시간 견주기로 직접 판단한다.

### 무엇이 바뀌나

- **문**(`nopy::gate`, 가장 바깥) — 모든 요청에 파이썬 판 need_login(auth.decide 전부 — Origin · OPEN · LOCAL · 계정 없음 · 기계 열쇠(NO_MACHINE · GET 만) · 쿠키(기한 늘리기) · 임시 비밀번호 · ADMIN_ONLY · WRITE_OK).
  401(JSON · 화면 GET 은 303 `/login.html?next=`) · 403 을 Rust 가 낸다. 통과한 이 컴퓨터 · 기계 열쇠 · 계정 없는 서버는 안쪽 머리(`x-gn-nopy`, 프로세스마다 다른 값 — 손님이 보낸 것은 지움)로 옮긴 읽기에 알린다.
- **넘기기 없음** — `proxy::send` 는 `nopy::refuse`(아래 표), `probe` · `machine_get` 은 묻지 않는다. 받는 곳(origin) server/mix 는 보지 않는다(늘 local). Range 는 무시하고 200.
- **증명 문을 지움**(Rust 가 지금 센 값이 답): runtime.json(`ai_nocache` · 90초 · status/origin/snaps — reports_busy 0 · collecting 참 · job null) · `GN_AI_REPORT_FRESH` · 판정값 막 바뀜(12초) ·
  lookup.py 판 · 비우기 증명 · 위키 목록 기억 · `ai_wiki` 설정(무시 — 폴더는 `GN_WIKI` 하나) · bivar 기억 구멍 · acctable h1 늦음. 하천 · 조위 · 산사태 · 도로는 Rust 메모리(`nopy::mem`), 지구 좌표는 `GN_GEOCODE` 메모리.
- **새로 옮긴 셈**: AWS 면 IDW(`gridcalc/emdwin.rs` `idw_surface` — 1km 칸 가운데에서 가까운 8곳 · 1/max(d², 0.25) · 500m 로 늘림 · 경남 밖 0 · `rint(x·10)/10`, **같은 거리는 지점 차례**) →
  `emdwin?basis=aws` · `pts=1`(`_pt_cells` · 둘레 8칸 최대 · 48시간 자취) · 층 `aws` · `aws60`(+ sigun · emd · meta 의 aws 층) · 판정의 AWS 기준 · 지구 자리. `/api/districts/all`(지형 꼬리표 `terrain::of` + `_dz_tg`) ·
  `PUT /api/districts/geo`(DB `dz_pos` 쓰고 메모리에 얹음 — 지우면 다시 받기) · 현장 사진 느슨한 꼴(점진 · CMYK · Exif · ICC JPEG · PNG · 느슨한 base64 → 같은 줄이기 · 부호기, 그 밖 400 `사진을 읽지 못했습니다`, `GN_REPLY_PHOTO` 없이도).
  LookupError 꼴(없는 격자 · 정시 없음 · 위키에 없는 문서)은 404 + 글, 판정값 CSV 가 없으면 기본값(`src: 기본값`).

### 경로별 답(넘기던 것)

| 답 | 경로 |
|---|---|
| Rust 가 셈(증명 없이) | `/api/ai/situation` · `/api/ai/watch` · `/api/judge` · `/r/{t}/gauge` · `/api/ai/report` · `/api/bivar` · `/api/grid/acctable` · `/api/ai/rules` · `ladder-list` · `sigunstage` · `/api/wiki/page` · `src` · `GET /api/settings/ai-wiki` · `/api/status` · `/api/origin` · `GET /api/snaps` · `/api/alerts/raw` · `/api/kma/raw`(기계 열쇠) · `emdwin?basis=aws` · `pts=1` · `/api/grid/aws` · `aws60` · `/api/districts/all` · `PUT /api/districts/geo` |
| 정한 답 200 | `GET /api/server-update` · `/api/update`(`available: false` + 까닭) · `/api/admin/mem`(Rust RSS — 관리자 · 계정 없는 서버) · `/api/storage`(maint.usage 같은 셈) · `POST /api/ai/wiki/reset`(wiki_check · `_MISS` 비우기 — 위키 목록 기억이 없다) |
| Rust 가 셈 · 부름(12-06 AI 갈래 — 아래 'AI 답변(LLM)') | `POST /api/ai/ask`(예상 질문 q · 자유 질문 text) · `GET`/`PUT /api/settings/ai-llm` · `POST /api/settings/ai-llm/start` · `PUT /api/settings/ai-wiki`(127.0.0.1 만 — `GN_WIKI` 폴더 · 빈 값이면 200, 다른 폴더는 400) · 회의 '특보지역현황'(특보 시군 있음 — Rust 판정을 그 자리에서) · `POST /api/wiki/note` 없는 이름 404 |
| 404 + 글 | `POST /api/server-update` · `/api/update/pull` · `/restart`(배포 장치가 한다) |
| 403 | `PUT /api/settings/ai-wiki` 를 이 PC(127.0.0.1) 밖에서(파이썬 판 그대로) |
| 501 + 글 | `POST /api/storage/cleanup`(밤 정리가 한다) · `/api/keys` · `/api/keydoc/*`(키는 환경변수) · `/api/docs*` · `/api/aws/match` · `PUT /api/origin` · `/api/origin/test` · `/api/grid/emdday` · `testrain` · `POST`/`DELETE /api/snaps` · `/snap/*`(`GN_DEMO_UPSTREAM` 이 없을 때 — 있으면 그리로) |
| 503 + 글 | `POST /api/refresh/{kind}`(조위 밖 — 수집기가 주기대로) · 그 밖 Rust 처리기가 답하지 못한 요청(권장 스위치 꺼짐 · AI 예상 질문 · 자유 질문 맥락을 셀 격자 · 위키가 없음 · 사례 격자 `case=` · 합성 `test=1` · 계정 없는 서버의 사람별 경로 · 따라 하기 애매해 막던 꼴 — 쓰기 문의 이상한 본문 등) |
| 405 · 404 | 파이썬 판 경로 표에 있는데 방법이 다름(HEAD 포함) · 표에 없는 `/api/*`(JSON) · 그 밖(글) |

`/map.html` · 화면 파일은 Rust 화면 일(`screens.rs`)이, `/terrain/t/*` 는 `tiles.rs` 가(아래 '지도 사례 · 합성'). 시연 경로(`/api/snaps*` · `/snap/*`)는 410 — 시연 기능은 없앴다.

### 지도 사례 · 합성(12-06 — `GN_NO_PYTHON=1` 일 때만, 꺼져 있으면 전과 같이 넘긴다)

> [!warning] 2026-12 — 시연(스냅숏) 서버 · 굳히기 · 지우기(`mapdemo.rs`, `GN_DEMO` · `GN_SNAP` · `GN_DEMO_UPSTREAM`)는 없앴다.
> `/api/snaps` · `/api/snaps/{이름}` · `/snap/{이름}` 은 410 + 까닭 글. 재현 사례(`case=` · `/api/demo`)는 실황 화면 기능이라 남겼다. 옛 설명은 monitoring-rs 이력에.

> [!info] 사용자 결정(12-06) — 파이썬 판과 견주지 않는다. cargo build · clippy · fmt · 단위 시험 · loopback 연기 시험만.

- **재현 사례 `case=`**(`gridcalc/case.rs`) — gridcase.frame · stations · acc_rows · emd(case) · bivar._case · 흐름. 사례 격자 60장(1.5MB)은
  `server/data/cases/map/<사례>/obs60` 을 바이너리에(`gridcalc/case_files.rs` — 사례를 더하면 다시 만든다, 시험이 폴더와 바이트로 견준다).
  층 `/api/grid/{obs60|acc}?case=`(X-Grid-Case) · `sigun` · `stations`(기상청 지점만) · `emd`(hours 장 합) · `acctable` · `/api/bivar?case=`(위키 스위치 뒤, `fc` 거짓 · now_i = peak). 모르는 사례 · 시각 · 층은 404 + 글.
- **합성 `test=1`**(`gridcalc/synth.rs`) — synth(덩어리 6개 · 북동쪽 흐름 · 한 조각 결측, 5km 는 `dfs_xy` 를 옮김) · frame(test) · acc · aws(IDW) · aws60 ·
  stations(지점 비율 0.7~1.3) · acctable · flow(grid · aws) · `testrain`(기상청 지점 + 시군마다 가상 셋, 위치는 `sites::position`) · `emdday`(실황 · 합성). 끝자리는 Rust `exp` · `cos`.
- **AWS 흐름** `/api/grid/flow?src=aws`(실황) — 정시마다 AWS 1시간 면(관측소 값이 있는 정시만) + 실시간 감시의 '지금' 칸 → 초단기.
- **`emdday`** — 파이썬 판 `_DAYC` 기억 없이 매번 센다. 'siguns' 는 sigun 을 주었을 때만 목록.
- **지형 조각** `/terrain/t/{relief|low|bldg}/{z}/{x}/{y}.png`(`tiles.rs`) — `GN_TERRAIN` 폴더(파이썬 판 config.TERRAIN), 없거나 파일이 없으면 투명 1px, 하루 캐시. 정수 아님 422 · 모르는 층 404.
- 그 밖: 없는 경계 파일 · 사례 404, `/api/demo/meeting_phrases`(server/data/cases/meeting_phrases.json), 표에 없는 사례 404.
- 확인(loopback, 빈 state + 지어낸 격자): 사례 층 · 시군 · 관측소 · 읍면동 · 누적 표 · bivar 사례, 합성 층 전부(머리 X-Grid-Test) · 흐름 둘 · emdday · testrain.

> [!done] 12-06 — 키 · 문서 · 손 정리 · 서버 갱신 · `PUT /api/origin` · 계정 없는 서버의 사람별 읽기는 이제 Rust 가 한다 — 위 표의 그 줄 대신 아래 'DB · 키 · 문서 · 관리'.

### 갈아타기 조건(켜기 전에)

1. 위 '같이 켜야 할 것'의 키 · URL 을 Rust 배포 설정(환경변수)에 — 또는 키 파일 하나를 `GN_KEYS_FILE` 로(아래 'DB · 키 · 문서 · 관리', 환경변수가 이긴다). 파이썬 판(:8000)을 끈다(같은 state 를 두 판이 쓰지 않게).
2. state 를 **쓰기로** 붙이고(`:ro` 빼기) 주인 · 권한을 맞춘다(위 '4단계 쓰기' 갈아타기 조건 3). 표는 켤 때 Rust 가 만들고 빠진 칸을 붙인다(`schema.rs` — 아래). 빈 state 에서도 뜬다.
3. 수집(gn-collect 또는 서버 안 수집 — 다른 갈래) · 밤 정리(`maint`)가 돈다. 없으면 자료가 멈춘다(이 스위치는 수집하지 않는다).
4. 화면 파일을 Rust 가 낸다(다른 갈래). cloudflared → `:8002`. 되돌리기 = 이 스위치를 빼고 파이썬 판을 다시 띄운다(같은 state).

### 확인한 것 · 못 한 것

- loopback 연기 시험(빈 state + 지어낸 격자 · 관측 · 위키 두 줄, 바깥 주소는 닫힌 127.0.0.1:9): 계정 없음 · 처음 관리자 · 손님(401 · 303 next 인코딩) · 관리자 · 기계 열쇠(GET 200 · NO_MACHINE 403 · 쓰기 403 · 틀린 열쇠 401) ·
  이 컴퓨터 · 꾸민 `x-gn-nopy`(401) · 다른 Origin 쓰기(403) · 정한 답 전부 · 상황판단 · 판정 · 근접 · AWS 면 · 지구 좌표 넣기 → 판정 · districts/all 에 듦. 단위 시험: IDW(한 곳 · 같은 거리 · 가까운 쪽) · 둘레 최대 · 경로 표 · quote · 사진 느슨한 꼴.
- **못 한 것**: 파이썬 판과의 값 비교(IDW 합 · AWS 층 · districts/all 꼬리표 · storage) — 사용자 결정으로 하지 않았다. 실제 위키 · 실제 state 로 띄워 보지 않았다. AI 보고는 빈 위키라 503 까지만 봤다.
  ~~사람별 읽기(`prefs.js` 등)는 계정 없는 서버에서 503~~(12-06 고침 — 아래). 보고서 창 · 17시 대기 · AI 알림은 각 스위치 그대로(이 갈래에서 바꾸지 않았다).

### DB · 키 · 문서 · 관리 — 파이썬 판 없이 Rust 가 하는 것(12-06, `schema.rs` · `keys.rs` · `docs.rs` · `ops.rs`)

| 무엇 | Rust 판 |
|---|---|
| DB 만들기 · 고치기(db.init) | 켤 때 한 번 — `GN_NO_PYTHON=1` 또는 `GN_DB_INIT=1`(그 밖에는 하지 않는다). state · cache 폴더 · DB 파일을 만들고 수집기와 같은 `gn_collect::store::init`(`journal_size_limit` · `schema.sql` = db.py `SCHEMA` · `_ADDED_COLUMNS` 의 빠진 칸만 `ADD COLUMN`). `CREATE … IF NOT EXISTS` 뿐이라 파이썬 판 DB 에 몇 번 돌아도 같고, 돈 뒤 표 · 칸이 줄었으면 멈춘다. 만든 표 수 · 붙인 칸을 로그에. 쓰기 연결도 `journal_size_limit` 을 건다(db.connect 처럼) |
| `GET`/`PUT /api/keys` · `GET /api/keydoc/{slug}` | 목록은 파이썬 판 EDITABLE 에서 `JAENAN_URL`(Rust 는 `GN_REPORT_URL` 배포 설정) · `GN_SERVER_KEY`(받는 곳 mix 없음)를 뺀 15개, 이름마다 Rust 환경변수(`HRFCO_KEY` → `GN_RIVER_KEY`, `ORG_API_KEY` → `GN_COLLECT_KMA_KEY` · `GN_KMA_PASS_KEY` …). 키 파일 `GN_KEYS_FILE`(선택, 파이썬 판 꼴 `이름=값`): 켤 때(런타임 전) 비어 있는 환경변수에 넣는다 — 배포 설정(그 변수 또는 `…_FILE`)이 이긴다. `env` = 배포 설정이 준 것. PUT 은 그 파일에 제자리 쓰기(새 파일이면 0600) — **다시 켤 때 반영**(`restart: true`), 파일을 고르지 않았으면 503. 운영 처방은 `GN_KEYS_WIN=1` 을 같이 줘 반대로 돈다(12-28, `keys/win.rs`) — 화면 값이 배포 설정을 이기고, 저장하면 스스로 다시 켜지고, 기상청 키는 받아 주는 주소까지 같이 적는다([[CUTOVER]] 1-2). 값은 응답 · 로그에 없다(끝 네 글자 — 8글자 넘고 `_PW` 아닐 때). 문서 머리말 · keydoc 은 `GN_DOCS/api/<slug>.md` |
| `GET /api/docs` · `/api/docs/view` | mdview 그대로(머리말 · 제목 · 목록 두 단 · 표 · 코드 · 콜아웃 · 굵게 · 기울임 · 링크 · 위키링크), `GN_DOCS` 폴더. 없으면 빈 목록 · 404 |
| `POST /api/storage/cleanup?days=` | maint.cleanup 그대로 — `gn_collect::maint::cleanup_now`(밤 정리와 같은 지우기 · 격자 · qpf · 고아 폴더 · VACUUM, 백업 없음) + 앞뒤 `maint.usage` → `{removed, orphan_dirs, freed_bytes, before, after, usage}`. days 가 정수가 아니면 422 |
| `GET`/`POST /api/server-update` | serverupdate 그대로 — `state/update/status.json`(예약 작업이 적는다)을 읽고, 누르면 `request` · `check` 파일을 둔다. status.json 이 없으면 `available: false` · POST 404. 그 파일을 적는 예약 작업은 지금 파이썬 판 `deploy/unraid/updater.sh` 뿐 — Rust 판 updater.sh 는 적지 않는다(배포 일, 사용자 결정) |
| `PUT /api/origin` · `GET /api/origin` | 쓰기는 `local` 만(주소는 바꿔 둘 수 있다, check_url 그대로) — `server` · `mix` 는 400. 읽기는 늘 `mode: local`(파이썬 판 때 고른 값이 남아 있어도) |
| `/api/prefs.js` · 사람별 읽기 | 이 컴퓨터는 `view:local`(me 없음), 기계 열쇠 · 계정 없는 서버는 처음 화면만(파이썬 판 `_view_key`). 계정 없는 서버의 사람별 읽기(연락처 · 회신 현황 · 현장 조치)는 아이디 없는 관리자로(파이썬 판 사용자 None — 시군 제한 없음) |

**일부러 뺀 것**: `GET /api/update` · `POST /api/update/pull` · `/restart`(이 PC 의 git 받기 · 다시 띄우기 — Rust 판은 배포 장치가 갈아 끼운다) ·
`POST /api/origin/test` · 받는 곳 `server` · `mix`(행망 PC 가 서버에서 받고 스방만 수집하는 모드 — Rust 판은 서버이고 스방 수집은 옮기지 않았다) ·
`GET /api/aws/match`(스방 지점 짝짓기 내부망 점검 — 스방을 옮기지 않았다, 사용자 결정 12-04). 셋 다 501 + 글.

확인(12-06): 단위 시험(빈 폴더에서 만들기 · 두 번째는 바꿀 것 없음 · 옛 DB 에 칸 붙이고 줄 · 모르는 표 그대로 · 키 파일 읽기 · 제자리 쓰기 · 가리기 · 문서 변환 · 정리 · 갱신 파일 · 받는 곳) +
loopback 연기 시험(빈 state 로 `GN_NO_PYTHON=1` 띄움 → 표 26개 만듦 → 처음 관리자 200 → 쿠키로 keys · keydoc · docs · cleanup · server-update · origin · prefs.js, 키 파일의 키가 환경변수로 들어가 산사태 스위치가 뜸).

## AI 답변(LLM) · 예상 질문 · 회의 특보지역현황 — 파이썬 판 없이(12-06, `GN_NO_PYTHON=1` 뒤 · **LLM 부르기는 `GN_LLM=1`, 기본 꺼짐**)

파이썬 판과 견주지 않았다(12-06 사용자 결정) — build · clippy · fmt · 단위 시험 · loopback 연기 시험만.

- `server/src/llm.rs`(app/llm.py) — 설정 `ai_llm`(같은 칸 · 같은 글 꼴) · 방식 auto/off/claude-api/claude-cli/local/openai · `llm.mode()` · `configured()`(**환경변수만**: `GN_AI` › `ANTHROPIC_API_KEY` › `CLAUDE_CODE_OAUTH_TOKEN` — 키 파일 · `config/claude/*.txt` 는 읽지 않는다).
  - claude CLI: `GN_CLAUDE_BIN`(없으면 PATH · `~/.local/bin/claude`) · 모델 `GN_AI_MODEL` · 같은 인자(`-p --output-format text --no-session-persistence --append-system-prompt … --disallowedTools …`) · 질문은 stdin · cwd 는 state · 150초(`GN_LLM_TIMEOUT`) 넘으면 죽인다 ·
    실패 글 끝 300자 · 로그인 낱말이면 '로그인이 없거나 만료' 글. 장기 토큰 환경변수가 있으면 `ANTHROPIC_API_KEY` 를 자식에서 뺀다. 없으면 'claude 명령이 없다 — … GN_CLAUDE_BIN' 으로 답한다.
  - Anthropic API(`GN_ANTHROPIC_URL` — 기본 api.anthropic.com, `max_tokens` 4000 · `output_config.effort` low · 오류 글 401/403/429/연결/그 밖, 연결 · 408/409/429/5xx 는 두 번까지 다시) · OpenAI 호환(`GN_AI_URL`) ·
    로컬 llama-server(설정 주소, `<think>` · 감싼 코드 블록 벗김, 연결 실패 · 내가 띄운 서버의 5xx 면 `GN_LLAMA_DIR` 의 llama-server 를 띄우고 60초 기다려 한 번 더, 로그 `state/llama-server.log`).
  - **`GN_LLM=1` 이 없으면** 어느 방식도 부르지 · 띄우지 않는다: 자유 질문은 'GN_LLM=1 이 꺼져 있다' 칸(source 는 방식), ping 은 `{up:false, err:"GN_LLM 꺼짐"}`, 켜기는 `start_err`. 설정 GET 에 `exec`(스위치) 칸을 더했다.
  - 반복 제한 — `/api/ai/ask` 10분에 30번(로그인 아이디 · 없으면 손님 주소, 사설 손님이면 CF-Connecting-IP), 이 컴퓨터는 세지 않는다(파이썬 판 RATE).
- `situation/report/ask.rs`(aireport.answer · ask_free 맥락) — 예상 질문 13가지(경남 7 · 시군 6)를 보고와 같은 R(개관 · 시군 상황판단 · 위키 글)로. `block()` 이 못 찾은 문단은 `_MISS`(프로세스 기억 — 보고 '참고' 끝 경고, 위키 비우기가 지움).
  자유 질문 맥락 = 종합 보고 칸 + (시군이면) `ai.brief(top=8)` · 지구 지역 여건(districts/all 의 lv w 꼬리표 25) · 판단 기록 12 → SYSTEM_HEAD + `deploy/hermes/gn-situation/SKILL.md`(빌드에 넣음, `GN_AI_SKILL` 파일이 있으면 그것).
  `base` 는 400(이 서버 자료로만), 경남 18시군 밖 sigun 은 400, 셀 수 없으면 503.
- 회의 '특보지역현황'(특보 시군 있음, `meeting/district.rs`) — 우려지구 수(유형 가족 차례) · 지구 둘레 건물(지형 표 `b100 · b300 · bo`, 천 단위 쉼표) · 지금 판정 단계별 수. 파이썬 판 `judge._BC`(2분 미리 계산) 대신
  `situation::judge_meeting_all` 이 기본 인자 경남 전체 판정을 그 자리에서 센다(못 세면 '판정 캐시 없음' 줄). 그래서 **judgewarm 은 옮기지 않는다**(Rust 는 판정을 기억하지 않는다).
- 위키 — `PUT /api/settings/ai-wiki`(위 표), 고치기 요청의 없는 이름 404 · 같은 이름 둘은 앞의 것 · UTF-8 아닌 글은 대체 글자(파이썬 `decode("utf-8","replace")`), 보고의 위키 목록 증명(`before_reset`)도 지웠다(전에는 위키가 있으면 AI 보고가 503 이었다).
- 법령 감시(`lawwatch`) — 남은 것 없음(`GN_LAW`, 위 '법령 · rhwp 감시'). `lawgokr.py` 는 app/ 에 없다.
- 시험: `llm::tests`(가짜 claude 대본 — 인자 · stdin · 로그인 오류 · 시간 넘김 죽이기, loopback 가짜 Messages · chat 서버, 설정 글 꼴, 반복 제한, `<think>` · 코드 블록) · `report::ask::tests` · `meeting::district::tests`.
  loopback 연기(가짜 위키 · 빈 state · 바깥 주소는 닫힌 127.0.0.1:9): 예상 질문 book · msg 200, relay · 자유 질문 503(격자 없음), 모르는 시군 400, 설정 PUT/GET · local 켜기 `start_err`, 끔 · GN_LLM 꺼짐 답, ai-wiki 200/400, 고치기 404.
- **못 한 것**: 격자가 있는 state 로 자유 질문 맥락 · 회의 특보지역현황을 끝까지 돌려 보지 않았다(빈 state). 진짜 claude · API 는 부르지 않았다(규칙).

## 지킬 것

- 옮기는 커밋과 고치는 커밋을 섞지 않는다 — 파이썬 판의 버그도 일단 그대로 옮기고, 고칠 것은 아래 '나중에'에 적는다.
- 키 · 토큰은 커밋하지 않는다(`~/.gisang/api_keys.txt`, `config/api_keys.txt`).
- `cargo fmt` · `cargo clippy` · `cargo test` 가 깨끗해야 커밋한다.

## 나중에(옮긴 뒤 고칠 것)

- `/api/events/{eid}` 는 `Path<String>` 을 바로 받아 깨진 %XX(`/api/events/%FF`)면 axum 이 400 을 낸다(파이썬 판으로 넘기지 않는다 — 그 판은 정수 아님 422 일 것, 확인 안 함). grid · demo 처럼 `Result<Path, PathRejection>` 으로 받아 넘길 것(12-03 발견, 안 고침).
- `proxy::loopback_host` 는 괄호 없는 `::1`(Host: ::1)을 loopback 으로 보지 않는다(파이썬 판 `_hostname` 은 본다). 파이썬 판이 Rust 를 127.0.0.1 로 보는 배치에서만 뜻이 있다 — 고칠 때 `auth::hostname` 을 같이 쓸 것.
- 쓰기 문: 저장된 비밀번호 해시는 표준 base64 만 읽는다(파이썬 판 `b64decode` 는 엉뚱한 글자를 버리고 읽는다 — hash_pw 가 만든 값만 있으면 같다). 잘못 넣은 횟수의 열쇠는 Rust `to_lowercase`(파이썬 `lower()` 와 드문 글자에서 다를 수 있다).
- 조위 `/api/tide` 가 끝없는 수로 500 을 낼 때 보안 머리를 붙인다(파이썬 판은 안 붙인다) — `live::respond` 로 바꿀 것(12-06 하천 비교에서 같은 꼴을 잡음, 조위는 안 고침).
- aiwatch `_msg`(파이썬 판 버그, Rust 도 그대로): 대설 기준 단계(`대설경보 기준` · `대설주의보 기준`)가 `STAGE_RANK` · `STAGE_EMO` 에 없어 대설이 새로 든 차례는 알림이 KeyError 로 가지 않는다(다음 차례에 다시 실패). 12-06 발견, 안 고침.
- `/api/grid/acctable` · `flow` · `acc`: 파이썬 판처럼 셈한 것을 (파일 이름 · 수정 시각) 열쇠로 조금 기억하면 두 번째부터 빨라진다(지금은 매번 25~30ms).

- 파이썬 판 버그(12-04 발견, 안 고침 — monitoring 에서): `gridview.put_setting` 은 `map` 줄이 없을 때 `SETTING_DEFAULT` 를 그대로 고친다 — 도중에 400 이 나도 파이썬 판 프로세스의
  기본값(지도 meta 의 setting 등)이 저장하지 않은 값으로 바뀐 채 남는다. `dict(SETTING_DEFAULT)` 로 복사해 쓰면 된다. Rust 는 그 경우를 파이썬 판에 넘긴다(위 '지도 설정').
- `/api/minute`: 지도 설정(map)을 읽는 `Off` 를 `sites.rs` 로 옮기면서, 파이썬 판이 오류를 낼 모양(맵이 dict 아님 등)이면 :8000 으로 넘기고 `gn_off` 를 파이썬 참거짓으로 본다(전에는 true 만). 비교는 다시 하지 않았다.
