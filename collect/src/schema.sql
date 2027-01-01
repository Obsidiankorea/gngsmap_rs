
PRAGMA journal_mode=WAL;

-- 정시 관측. 기간 누적·다우지점 산출의 유일한 출처.
CREATE TABLE IF NOT EXISTS obs_hourly (
  stn        TEXT NOT NULL,
  tm         TEXT NOT NULL,           -- 'YYYY-MM-DD HH:00' KST 정시
  rn_hr1     REAL,                    -- 그 시각까지 1시간 강수량. NULL 허용
  rn_day     REAL,                    -- 당일 누적(00시 값 = 전날 총량)
  ta         REAL,
  quality    TEXT NOT NULL,           -- 'ok' | 'missing' | 'fetch_failed'
  fetched_at TEXT NOT NULL,
  PRIMARY KEY (stn, tm)
);
CREATE INDEX IF NOT EXISTS idx_obs_tm ON obs_hourly(tm);

-- 정시 이후 구간 보강(매분자료). 정시 자료를 덮어쓰지 않는다.
CREATE TABLE IF NOT EXISTS obs_minute (
  stn TEXT NOT NULL, tm TEXT NOT NULL,   -- 'YYYY-MM-DD HH:MM'
  rn_60m REAL, rn_day REAL,
  quality TEXT NOT NULL, fetched_at TEXT NOT NULL,
  PRIMARY KEY (stn, tm)
);
CREATE INDEX IF NOT EXISTS idx_min_tm ON obs_minute(tm);

-- 초단기예측 RN1. 발표(tmfc)와 대상(tmef)이 둘 다 키다.
-- ⚠️ RN1은 선행 1시간 누적이라 같은 tmfc 안에서 tmef가 달라도 값이 겹칠 수 있다.
--    구간마다 한 번씩만 저장한다.
CREATE TABLE IF NOT EXISTS fcst_rn1 (
  tmfc TEXT NOT NULL,                  -- 'YYYYMMDDHHMM'
  tmef TEXT NOT NULL,
  sigun TEXT NOT NULL,
  emd   TEXT NOT NULL,
  rn1   REAL NOT NULL,
  fetched_at TEXT NOT NULL,
  PRIMARY KEY (tmfc, tmef, sigun, emd)
);
CREATE INDEX IF NOT EXISTS idx_fcst ON fcst_rn1(tmfc, tmef);

-- 단기예보 격자(nph-dfs_shrt_grd). 권역·시군 예보 판의 출처.
-- 격자 칸(x, y)마다 한 줄 — 권역을 어떻게 묶든 읽을 때 다시 모을 수 있게 칸째로 둔다.
-- var: 지금은 'PCP'(1시간 강수량)만 받는다. 요소가 늘어도 표를 안 바꾸게 칸을 둔다. val NULL = 결측.
CREATE TABLE IF NOT EXISTS fcst_short (
  tmfc TEXT NOT NULL,                  -- 'YYYYMMDDHH' 발표
  tmef TEXT NOT NULL,                  -- 'YYYYMMDDHH' 대상
  var  TEXT NOT NULL,
  x INTEGER NOT NULL, y INTEGER NOT NULL,
  val REAL,
  fetched_at TEXT NOT NULL,
  PRIMARY KEY (tmfc, var, tmef, x, y)
);
-- 발표분을 끝까지 다 받았는가. 덜 받은 발표분은 다음 주기에 이어 받는다.
-- 단기예보 일 최저(TMN, 06시 칸) · 최고(TMX, 15시 칸) 기온 — 오늘 · 내일. 새 발표가 덮어쓴다(지난 것은 마지막 발표 값이 남는다)
CREATE TABLE IF NOT EXISTS fcst_temp (
  tmef TEXT NOT NULL,                  -- 'YYYYMMDDHH'
  var  TEXT NOT NULL,                  -- 'TMN' | 'TMX'
  x INTEGER NOT NULL, y INTEGER NOT NULL,
  val  REAL NOT NULL,                  -- ℃
  tmfc TEXT NOT NULL,                  -- 'YYYYMMDDHH' 발표
  fetched_at TEXT NOT NULL,
  PRIMARY KEY (tmef, var, x, y)
);
CREATE TABLE IF NOT EXISTS fcst_short_run (
  tmfc TEXT PRIMARY KEY,
  complete INTEGER NOT NULL,
  fetched_at TEXT NOT NULL
);

-- 스방(경남 스마트 통합 방재시스템) 시군별 **평균** 강수량.
-- ⚠️ 기상청 대표지점 값(obs_hourly)과 **뜻이 다르다** — 관측망이 달라 값도 다르다.
--    그래서 같은 표에 섞지 않고 따로 쌓는다. 화면에서도 출처를 밝혀야 한다.
-- 스방이 주는 건 '기간 누적'이라 기간(fr~to, hour)을 같이 남긴다.
CREATE TABLE IF NOT EXISTS bangjae_rain (
  tm         TEXT NOT NULL,           -- 'YYYY-MM-DD HH:MM' **자료가 담고 있는** 시각
  sigun      TEXT NOT NULL,           -- '창원시' 꼴(스방 표기 그대로)
  mm         REAL NOT NULL,           -- 그 기간 시군 평균 강수량
  daw_name   TEXT,                    -- 그 시군 다우지점 이름(비 안 오면 NULL)
  daw_mm     REAL,                    -- 다우지점 강수량
  fr         TEXT NOT NULL,           -- 기간 시작 'YYYYMMDD'
  to_date    TEXT NOT NULL,           -- 기간 끝
  hour       INTEGER NOT NULL,        -- 조회에 쓴 toTime(0~23)
  fetched_at TEXT NOT NULL,
  PRIMARY KEY (tm, sigun)
);
CREATE INDEX IF NOT EXISTS idx_bj_tm ON bangjae_rain(tm);

-- 자료 스냅샷(특보처럼 통째로 저장하는 것). payload는 정규화된 JSON.
-- 스방 지점별 **시간강우량**(dt096). 기상청 obs_hourly 와 나란히 놓고 쓴다.
-- ⚠️ tm 은 **스방 시각 그대로**다. 스방의 'H시'는 H:00~H:59(앞으로 한 시간),
--    기상청의 'H시'는 (H-1):00~H:00(뒤로 한 시간)이라 **한 칸 어긋난다.**
--    맞춰 끼우는 일은 읽을 때(queries) 한다 — 여기서 미리 밀어 두면
--    나중에 원본이 뭐였는지 알 수 없게 된다.
CREATE TABLE IF NOT EXISTS bangjae_hourly (
  tm         TEXT NOT NULL,           -- 'YYYY-MM-DD HH:00' (스방 시각)
  stn        TEXT NOT NULL,           -- 스방 장치코드 lnk_id. 기상청 지점은 그 지점번호가 그대로 온다
  name       TEXT NOT NULL,
  sigun      TEXT NOT NULL,           -- 관제순 짧은 이름('창원')으로 맞춰 넣는다
  mm         REAL,                    -- 결측은 NULL. 무강수 0.0 과 다르다
  fetched_at TEXT NOT NULL,
  PRIMARY KEY (tm, stn)
);
CREATE INDEX IF NOT EXISTS idx_bjh_tm ON bangjae_hourly(tm);

-- 스방 시군 현재기온(dt091/list1) — 내부망 PC 의 기온 층(/api/temp)이 기상청 AWS 대신 쓴다. 시군마다 정시에 한 값
CREATE TABLE IF NOT EXISTS bangjae_temp (
  tm         TEXT NOT NULL,           -- 'YYYY-MM-DD HH:00' (조회한 정시)
  sigun      TEXT NOT NULL,           -- 관제순 짧은 이름('창원')
  ta         REAL NOT NULL,           -- ℃
  fetched_at TEXT NOT NULL,
  PRIMARY KEY (tm, sigun)
);

-- 기상청 원문 보관(app/kma.py RAW_PATHS) — 매분 관측 · 초단기 격자를 받은 그대로(zlib), 30시간.
-- 재난상황보고서 서버가 같은 요청을 기상청 대신 여기서 받는다(/api/kma/raw). key = 경로 + 정리한 인자(raw_key)
CREATE TABLE IF NOT EXISTS kma_raw (
  key TEXT PRIMARY KEY, at TEXT NOT NULL, ctype TEXT NOT NULL DEFAULT '', body BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_kma_raw_at ON kma_raw(at);
-- 특보 원자료 채워 넣기(collectors/alerts.backfill_raw) — 1분마다 두기 전 시각을 10분 간격으로. 그 시각에만 답한다(사이 분은 기상청)
CREATE TABLE IF NOT EXISTS alert_raw_bf (at TEXT PRIMARY KEY, body TEXT NOT NULL);

-- 날씨누리(www.weather.go.kr) 그림(collect/src/nuri.rs) — 특보 · 예비특보 지도와 날씨해설(단기 전망) 그림.
-- 날씨누리는 지금 것만 주므로 바뀔 때마다 한 장씩 쌓아 지난 시각도 낸다(/api/report-data/nuri). 7일 · 300장까지만 둔다.
CREATE TABLE IF NOT EXISTS nuri_img (
  name   TEXT PRIMARY KEY,              -- 파일 이름(KTKO50_…png · fax_wcmt_…png) — 날씨누리에서 바뀌지 않는다
  kind   TEXT NOT NULL,                 -- 'warn'(특보) · 'pre'(예비특보) · 'cmt'(날씨해설 단기 전망)
  path   TEXT NOT NULL,                 -- 날씨누리 /w/repositary/image/ 아래 경로
  alt    TEXT NOT NULL DEFAULT '',
  issued TEXT NOT NULL DEFAULT '',      -- 파일 이름의 발표 시각 'YYYYMMDDHHMM'(못 읽으면 빈 글)
  at     TEXT NOT NULL,                 -- 처음 받은 때 'YYYYMMDDHHMM'
  ctype  TEXT NOT NULL,
  body   BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_nuri_kind_at ON nuri_img(kind, at);

-- 공지 · 요청 게시판(app/posts.py) — kind notice 공지(관리자) · request 요청(누구나). 지우지 않고 gone 으로 숨긴다
CREATE TABLE IF NOT EXISTS post (
  id INTEGER PRIMARY KEY, kind TEXT NOT NULL, title TEXT NOT NULL, body TEXT NOT NULL DEFAULT '',
  author TEXT NOT NULL DEFAULT '', created TEXT NOT NULL, updated TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'open', reply TEXT NOT NULL DEFAULT '', popup INTEGER NOT NULL DEFAULT 0, gone INTEGER NOT NULL DEFAULT 0
);

-- 특보 원자료(wrn_now_data JSON 행 목록) — 바뀔 때만 한 줄. 재난상황보고서 서버가 기상청 대신 읽는다(/api/alerts/raw)
CREATE TABLE IF NOT EXISTS alert_raw (
  at   TEXT PRIMARY KEY,                -- 'YYYY-MM-DD HH:MM' 이 내용을 처음 받은 때
  body TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS snapshot (
  kind       TEXT NOT NULL,            -- 'alerts'
  base_time  TEXT NOT NULL,
  fetched_at TEXT NOT NULL,
  payload    TEXT NOT NULL,
  PRIMARY KEY (kind, base_time)
);

-- 수집 이력. 화면의 '수집 14:20'과 실패 표시가 여기서 나온다.
CREATE TABLE IF NOT EXISTS collect_log (
  kind       TEXT PRIMARY KEY,         -- 'rain' | 'forecast' | 'alerts' | 'qpf'
  ok_at      TEXT,                     -- 마지막 성공
  tried_at   TEXT,                     -- 마지막 시도
  ok         INTEGER NOT NULL DEFAULT 0,
  detail     TEXT
);

-- 상황판단 모드의 판단 기록 — 누른 결정을 그 시각 수치와 함께(판례가 묻는 '정보를 안 시점 · 한 조치'). 서버 공유
CREATE TABLE IF NOT EXISTS decision (
  id     INTEGER PRIMARY KEY AUTOINCREMENT,
  at     TEXT NOT NULL,                -- 누른 시각
  sigun  TEXT NOT NULL,
  emd    TEXT,
  fam    TEXT,                         -- 산사태 · 하천 · 지하공간
  stage  TEXT,                         -- 통제 · 사전대피 · 긴급대피
  act    TEXT NOT NULL,                -- 통제 지시 · 사전대피 권고 · 대피명령 요청 · 보류 · 메모
  pct    INTEGER,                      -- 그때 기준 도달률
  eta    TEXT,                         -- 그때 도달 예상 시각
  note   TEXT
);

-- 호우 사건 묶음(app/events.py) — 시작~끝 · 걸린 특보. end 가 비면 진행 중, last 는 마지막으로 특보나 기준 근접이 있던 때
CREATE TABLE IF NOT EXISTS event (
  id     INTEGER PRIMARY KEY AUTOINCREMENT,
  start  TEXT NOT NULL,
  end    TEXT,
  last   TEXT NOT NULL,
  alerts TEXT NOT NULL DEFAULT '[]'
);

-- 단계가 바뀐 이력 — 처음 그 단계에 이르렀거나(near) 충족으로 오른(met) 때만 한 줄
CREATE TABLE IF NOT EXISTS stage_log (
  id     INTEGER PRIMARY KEY AUTOINCREMENT,
  event  INTEGER NOT NULL,
  at     TEXT NOT NULL,
  sigun  TEXT NOT NULL,
  emd    TEXT,
  fam    TEXT,
  stage  TEXT,
  st     TEXT NOT NULL,                -- near · met
  rule   TEXT,
  pct    INTEGER
);
CREATE INDEX IF NOT EXISTS idx_stage_log_event ON stage_log(event);

-- 설정. 벽면 화면이라 브라우저가 아니라 서버에 둔다 — 어느 화면에서 바꿔도 같이 간다.
CREATE TABLE IF NOT EXISTS setting (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

-- 발표 감지 이력. 실제 지연을 쌓아 두면 감시 구간을 추측이 아니라 실측으로 잡을 수 있다.
CREATE TABLE IF NOT EXISTS qpf_publish (
  tmfc TEXT PRIMARY KEY,
  detected_at TEXT NOT NULL,
  delay_min REAL NOT NULL
);

-- 예측 분포 이미지. 파일은 data/cache 에 두고 여기에는 목록만.
CREATE TABLE IF NOT EXISTS qpf_frame (
  tmfc TEXT NOT NULL, ef INTEGER NOT NULL,
  path TEXT NOT NULL, bytes INTEGER NOT NULL, fetched_at TEXT NOT NULL,
  PRIMARY KEY (tmfc, ef)
);

-- 현장 회신(app/reply.py). 지구마다 변하지 않는 링크(token) 하나 — 담당자가 바뀌어도 링크는 그대로 넘겨받는다.
CREATE TABLE IF NOT EXISTS duty_link (
  rid TEXT PRIMARY KEY, token TEXT NOT NULL UNIQUE,
  sigun TEXT NOT NULL, name TEXT NOT NULL, addr TEXT NOT NULL    -- '창원시' · 지구 이름 · 시군 읍면동 리
);
-- 링크 페이지에서 스스로 등록한 담당자. until 이 비어 있으면 지금 담당(지구마다 둘까지), 채워지면 지난 담당.
CREATE TABLE IF NOT EXISTS duty_person (
  id INTEGER PRIMARY KEY, rid TEXT NOT NULL,
  rank TEXT NOT NULL, name TEXT NOT NULL, tel TEXT NOT NULL,
  since TEXT NOT NULL, until TEXT
);
CREATE INDEX IF NOT EXISTS idx_duty_person ON duty_person(rid, until);
-- 진행 기록(지우지 않고 쌓는다) — kind: ask 상황실 요청 · reply 현장 회신 · on 담당 등록 · off 담당에서 빠짐
CREATE TABLE IF NOT EXISTS duty_log (
  id INTEGER PRIMARY KEY, rid TEXT NOT NULL, at TEXT NOT NULL, kind TEXT NOT NULL,
  who TEXT NOT NULL, action TEXT, more TEXT, memo TEXT NOT NULL, photo TEXT
);
CREATE INDEX IF NOT EXISTS idx_duty_log ON duty_log(rid, id);
-- 산림청 산사태정보시스템(app/sansatai.py). 실황 · 예측 — 읍면동 묶음 한 줄(sta = 산림청 묶음 번호). 지우지 않고 쌓는다(하루 수십 줄, 비 올 때만)
CREATE TABLE IF NOT EXISTS sansatai_pred (
  anal TEXT NOT NULL, kind TEXT NOT NULL, sigun TEXT NOT NULL, gu TEXT, sta TEXT NOT NULL,
  lv INTEGER NOT NULL, emd TEXT, emd_cd TEXT, fetched_at TEXT,
  PRIMARY KEY (anal, kind, sta)
);
CREATE INDEX IF NOT EXISTS idx_sst_pred_sg ON sansatai_pred(sigun, anal);
-- 강우반영 산사태위험도 — 분석 시각마다 경남 · 시군 등급별 500m 칸 수(JSON [1등급, … 5등급])
CREATE TABLE IF NOT EXISTS sansatai_risk (
  anal TEXT PRIMARY KEY, gn TEXT NOT NULL, sigun TEXT NOT NULL, fetched_at TEXT
);
-- 로그인(app/auth.py) — 비밀번호는 scrypt 해시, 접속은 쿠키의 sha256 만
CREATE TABLE IF NOT EXISTS app_user (
  id INTEGER PRIMARY KEY, login TEXT UNIQUE NOT NULL, name TEXT NOT NULL DEFAULT '',
  role TEXT NOT NULL CHECK (role IN ('admin','do','sigun')), sigun TEXT,
  pw TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1, created TEXT, last_login TEXT
);
CREATE TABLE IF NOT EXISTS app_session (
  token_hash TEXT PRIMARY KEY, user_id INTEGER NOT NULL, created TEXT, expires TEXT, ip TEXT
);
