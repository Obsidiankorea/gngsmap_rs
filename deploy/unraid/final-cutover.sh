#!/bin/bash
# 최종 갈아타기 — 파이썬 판(gn-monitor :8000)을 끄고 Rust 판(gn-monitor-rs :8002)이 혼자 수집 · 저장 · 표출(GN_NO_PYTHON=1).
# 차례 · 확인 · 되돌리기 글은 docs/CUTOVER.md. 이 스크립트는 **apply 없이는 아무것도 띄우거나 끄지 않는다**.
#
#   확인    : bash /mnt/user/appdata/gn-monitor-rs/repo/deploy/unraid/final-cutover.sh check     (읽기만 — 바꾸는 것 없음)
#   갈아타기: bash …/final-cutover.sh apply      (묻는다 — YES=1 이면 묻지 않음. 안 뜨면 스스로 되돌린다)
#   되돌리기: bash …/final-cutover.sh rollback   (파이썬 판으로 — 파이썬 판 컨테이너가 남아 있을 때만. 없으면 아무것도 건드리지 않고 멈춘다)
#             새 판이 이상해 **바로 앞 Rust 판**으로 돌리는 것은 이것이 아니라 bash …/deploy.sh --to <해시> 다(docs/CUTOVER.md 5)
#   상태    : bash …/final-cutover.sh status
#   (안에서) : bash …/final-cutover.sh run <이미지> — deploy.sh 가 표지($D/final.on)가 있을 때만 부른다. 단 하나의 docker run 처방
#
# 폴더:
#   $D/secret/final.env  키 · 주소(이름=값, 한 줄에 하나). **사람이 만든다**(root 600). 이 스크립트는 값을 찍지 않고 이름만 센다.
#   $D/final/            갈아타기 기록(prev.env) · DB 백업(backup-<시각>/) · cloudflared 설정 사본
#   $D/keys/             설정 화면에서 넣은 키(컨테이너 사용자 65534 만 읽는다, 700). final.env 를 이긴다 — 화면의 [지우기]가 줄을 지운다
#   $D/final.on          표지 — 있으면 deploy.sh(1분 갱신 updater.sh 포함)가 이 처방으로 띄운다
# 지키는 것:
# - 키 파일(api_keys.txt)은 읽지 않는다. final.env 의 값은 화면 · 로그에 내지 않는다(docker inspect 에는 보인다 — 도커 권한을 좁힌다).
# - check 는 아무것도 바꾸지 않는다. apply · rollback 만 컨테이너 · cloudflared · 예약 작업을 바꾼다.
# - DB 는 지우거나 되돌리지 않는다 — apply 가 파이썬 판을 멈춘 뒤 사본을 뜨고, 되돌리기는 사본 경로만 알려 준다(덮어쓰기는 사람이).
set -euo pipefail
D=${D:-/mnt/user/appdata/gn-monitor-rs}
PY=${PY:-/mnt/user/appdata/gn-monitor}
PY_WIKI=${PY_WIKI:-/mnt/user/appdata/hermes-agent/knowledge/재난}
CF=${CF:-/mnt/user/appdata/cloudflared-gn/config.yml}
CF_NAME=${CF_NAME:-cf-gn}
PY_CRON=${PY_CRON:-/boot/config/plugins/dynamix/gn-monitor.cron}
DOCKER=${DOCKER:-docker}
CHOWN=${CHOWN:-chown}
CURL=${CURL:-curl}
UPDATE_CRON=${UPDATE_CRON:-update_cron}
NAME=gn-monitor-rs
PREV_NAME=gn-monitor-rs-prev
PYNAME=gn-monitor
PORT=${PORT:-8002}
PY_PORT=${PY_PORT:-8000}
UID_=65534
OWNER=${OWNER:-root}
ENVF=$D/secret/final.env
REC=$D/final
MARK=$D/final.on
PUBLIC_URL=${PUBLIC_URL:-https://gisang.day}
# 꼭 있어야 할 키 · 주소 이름(값은 보지 않는다) — 없으면 gn-server 가 뜨지 않는다(nopy.rs · 각 스위치)
NEED=(GN_COLLECT_KMA_KEY GN_KMA_PASS_KEY GN_TIDE_KEY GN_RIVER_KEY GN_ITS_KEY GN_GEOCODE_KEY
      GN_REPORT_URL GN_RHWP_REPORT_URL GN_REPORT_TOKEN GN_API_KEY)
# 재난안전데이터 키 — 하나 이상(없는 것의 자료만 빈다)
SAFETY=(GN_SAFETY_FCST_KEY GN_SAFETY_PRED_KEY GN_SAFETY_RES_KEY)
# 있으면 쓰는 것(없으면 그 기능만 꺼진 채 — 행망 PC 자가 점검 보고 받기 · 법령 감시 OC · 산림청 계정 · 침수흔적도 · TLS 검증)
OPT=(GN_PC_REPORT_KEY GN_TG_TOKEN GN_TG_CHAT GN_LAW_OC GN_SANSATAI_ID GN_SANSATAI_PW GN_SAFETY_FLOOD_KEY DISABLE_SSL_VERIFICATION "${SAFETY[@]}")
# 처방이 정하는 이름 — final.env 에 있으면 헷갈린다(뒤에 오는 -e 가 이긴다)
FIXED=(GN_NO_PYTHON GN_WRITE GN_STATE GN_BIND GN_WIKI GN_AI_WIKI GN_COLLECT_ALL GN_COLLECT_LIVE GN_COLLECT_KMA_BASE GN_KEYS_FILE GN_KEYS_WIN)

say() { echo "[final] $*"; }
warn() { echo "[final] ⚠ $*" >&2; }
die() { echo "[final] ✗ $*" >&2; exit 1; }

# 이름=값 줄이 있나(값은 보지 않는다) — bash 내장으로만 읽어 값이 다른 프로세스 명령줄에 실리지 않게
has_name() {
  local want=$1 line
  [ -r "$ENVF" ] || return 1
  while IFS= read -r line || [ -n "$line" ]; do
    line=${line%$'\r'}
    case "$line" in "$want="?*) return 0 ;; esac
  done < "$ENVF"
  return 1
}

# ── 기상청 API허브 주소 — 계정에 따라 다르다: 기관 계정 apihub-pub, 일반 계정 apihub ──
# 지금 키는 일반 계정 것(2026-12-28). 기관 키로 돌아가면: echo apihub-pub > $D/kma_host 뒤 deploy.sh
# 두 주소를 아는 판(이미지 이름표 gn.kma-hosts=2)에만 고른 주소를 준다 — 그 앞 판은 apihub-pub 말고는 뜨지 않으므로,
# 안 떠서 앞 판으로 되돌릴 때(deploy.sh) 옛 주소를 줘야 되돌리기가 산다.
kma_base() {
  local img=$1 h=apihub
  [ -r "$D/kma_host" ] && { read -r h < "$D/kma_host" || true; h=${h%$'\r'}; }
  case "$h" in apihub | apihub-pub) ;; *) warn "$D/kma_host 는 apihub 나 apihub-pub — apihub 로 간다"; h=apihub ;; esac
  [ "$($DOCKER image inspect -f '{{index .Config.Labels "gn.kma-hosts"}}' "$img" 2>/dev/null || true)" = 2 ] || h=apihub-pub
  echo "https://$h.kma.go.kr"
}

# ── 설정 화면에서 넣은 키($D/keys → /keys) ──
# state 에 두지 않는다(사본을 자주 뜬다). 화면 값이 이기는 길을 아는 판(이미지 이름표 gn.keys-win=1)에만 붙인다 — 앞 판은 오늘처럼 final.env 로만 뜬다.
# 폴더를 못 만들거나 주인을 못 맞추면 붙이지 않고 띄운다(키 저장만 안 될 뿐 서버는 떠야 한다)
keys_dir() {
  [ "$($DOCKER image inspect -f '{{index .Config.Labels "gn.keys-win"}}' "$1" 2>/dev/null || true)" = 1 ] || return 1
  mkdir -p "$D/keys" && chmod 700 "$D/keys" && $CHOWN -R "$UID_:$UID_" "$D/keys" && return 0
  warn "$D/keys 를 준비하지 못했다 — 설정 화면에서 넣은 키 없이 final.env 값으로 띄운다"
  return 1
}

# ── 단 하나의 docker run 처방 ─────────────────────────────────────────
# 스위치 · 진짜 주소는 여기(비밀 아님), 키 · 보고서 서버 주소 · 기계 열쇠는 final.env. state 는 쓰기로, 위키 · 지형은 읽기 전용.
run_final() {
  local img=$1 wiki=() terrain=() tg=() keys=() kma
  kma=$(kma_base "$img")
  say "기상청 주소 $kma (설정 화면에서 넣은 기상청 키가 있으면 그 키의 주소가 이긴다)"
  # 텔레그램은 골라서(토큰 · 채팅이 둘 다 있을 때만 — 없으면 알림 · 보내기만 꺼진 채)
  if has_name GN_TG_TOKEN && has_name GN_TG_CHAT; then tg=(-e GN_TG_LIVE=1 -e GN_TG_API=https://api.telegram.org -e GN_RIVER_ALERT=1); fi
  [ -d "$PY_WIKI" ] && wiki=(-v "$PY_WIKI:/wiki:ro" -e GN_WIKI=/wiki -e "GN_WIKI_DEFAULT=/root/obsidian/재난")
  [ -d "$PY/terrain" ] && terrain=(-v "$PY/terrain:/terrain:ro" -e GN_TERRAIN=/terrain)
  if keys_dir "$img"; then keys=(-v "$D/keys:/keys" -e GN_KEYS_FILE=/keys/keys.txt -e GN_KEYS_WIN=1); fi
  $DOCKER rm -f "$NAME" >/dev/null 2>&1 || true
  # MALLOC_ARENA_MAX=2: glibc 가 스레드마다 64MB 구역을 새로 잡아 메모리를 붙잡아 두면서 1GiB 에서 OOM 으로 죽던 것을 막는다(2026-12-09 확인: 50분 최고 478MB, OOM 0)
  $DOCKER run -d --name "$NAME" --restart always --memory 1g -p "$PORT:8002" \
    --user "$UID_:$UID_" \
    --add-host host.docker.internal:host-gateway \
    --env-file "$ENVF" \
    -e TZ=Asia/Seoul -e MALLOC_ARENA_MAX=2 -e GN_STATE=/state -e GN_BIND=0.0.0.0:8002 \
    -e GN_UPSTREAM=http://127.0.0.1:9 \
    -e GN_NO_PYTHON=1 -e GN_WRITE=1 -e GN_AI_WIKI=1 \
    -e GN_COLLECT_ALL=1 -e GN_COLLECT_LIVE=1 -e GN_COLLECT_KMA_BASE=$kma \
    -e GN_COLLECT_NURI_BASE=https://www.weather.go.kr \
    -e GN_KMA_PASS=1 -e GN_KMA_PASS_LIVE=1 -e GN_KMA_PASS_URL=$kma \
    -e GN_TIDE=1 -e GN_TIDE_LIVE=1 -e GN_TIDE_URL=https://apis.data.go.kr/1192136/surveyTideLevel/GetSurveyTideLevelApiService \
    -e GN_RIVER=1 -e GN_RIVER_LIVE=1 -e GN_RIVER_URL=https://api.hrfco.go.kr -e GN_RIVER_CUTOVER=1 \
    -e GN_ITS=1 -e GN_ITS_LIVE=1 -e GN_ITS_URL=https://openapi.its.go.kr:9443/disasterInfo -e GN_ITS_CUTOVER=1 \
    -e GN_SAFETY=1 -e GN_SAFETY_LIVE=1 -e GN_SAFETY_URL=https://www.safetydata.go.kr/V2/api/ -e GN_SAFETY_CUTOVER=1 \
    -e GN_GEOCODE=1 -e GN_GEOCODE_LIVE=1 -e GN_GEOCODE_URL=https://api.vworld.kr/req/address \
    -e GN_VWORLD_TILE_LIVE=1 -e GN_VWORLD_TILE_URL=https://api.vworld.kr/req/wmts/1.0.0 \
    -e GN_REPORTS=1 -e GN_REPORTS_TICK=1 -e GN_REPORT_LIVE=1 -e "GN_PUBLIC_URL=$PUBLIC_URL" \
    "${tg[@]+"${tg[@]}"}" \
    -e GN_AIWATCH=1 \
    -e GN_LAW=1 -e GN_LAW_LIVE=1 -e GN_LAW_URL=https://www.law.go.kr/DRF/lawSearch.do \
    -e GN_RHWP=1 -e GN_RHWP_LIVE=1 -e GN_RHWP_URL=https://api.github.com/repos/edwardkim/rhwp/releases/latest \
    -e GN_SANSATAI=1 -e GN_SANSATAI_LIVE=1 -e GN_SANSATAI_URL=https://sansatai.forest.go.kr \
    -v "$PY/state:/state" "${wiki[@]+"${wiki[@]}"}" "${terrain[@]+"${terrain[@]}"}" "${keys[@]+"${keys[@]}"}" \
    -l net.unraid.docker.webui="http://[IP]:[PORT:8002]/" \
    "$img" >/dev/null
}

# ── 확인(읽기만) ────────────────────────────────────────────────────
check() {
  local bad=0 n
  command -v "${DOCKER%% *}" >/dev/null || { warn "docker 가 없다"; return 1; }
  [ -f "$MARK" ] && warn "이미 갈아탔다(표지 $MARK) — 되돌리려면 rollback"
  # 이미지 — deploy.sh 가 만든 것, 이 판(cutover.rs · /healthz)이 들었나
  if $DOCKER image inspect "$NAME:latest" >/dev/null 2>&1; then
    say "이미지 $NAME:latest 있음"
  else
    warn "이미지 $NAME:latest 가 없다 — 먼저 deploy.sh"; bad=1
  fi
  [ -f "$D/repo/server/src/cutover.rs" ] || { warn "저장소($D/repo)에 갈아타기 몫(cutover.rs)이 없다 — main 을 받은 뒤 deploy.sh"; bad=1; }
  # 키 · 주소 파일 — 주인 · 권한 · 이름만
  if [ -f "$ENVF" ]; then
    local mode; mode=$(stat -c '%a %U' "$ENVF")
    [ "$mode" = "600 $OWNER" ] || { warn "$ENVF 의 권한 · 주인이 '$mode' — 600 $OWNER 로"; bad=1; }
    for n in "${NEED[@]}"; do has_name "$n" || { warn "final.env 에 $n 가 없다"; bad=1; }; done
    local any=0; for n in "${SAFETY[@]}"; do has_name "$n" && any=1; done
    [ "$any" = 1 ] || { warn "final.env 에 재난안전데이터 키(${SAFETY[*]})가 하나도 없다"; bad=1; }
    for n in "${OPT[@]}"; do has_name "$n" || say "final.env 에 $n 없음(그 기능은 꺼지거나 기본값)"; done
    for n in "${FIXED[@]}"; do has_name "$n" && { warn "final.env 에 $n 가 있다 — 처방이 정하는 이름이라 빼 둔다"; bad=1; }; done
  else
    warn "$ENVF 가 없다 — docs/CUTOVER.md '키 · 주소 파일'대로 만든다"; bad=1
  fi
  # state
  [ -f "$PY/state/gnweather.db" ] || { warn "$PY/state/gnweather.db 가 없다"; bad=1; }
  [ -e "$PY/state/.gn-collect-trial" ] && { warn "state 에 시험 표지(.gn-collect-trial) — 운영 state 가 아니다"; bad=1; }
  if [ -f "$PY/state/gnweather.db" ]; then
    local need free
    need=$(du -sk "$PY/state/gnweather.db" | cut -f1)
    free=$(df -Pk "$PY/state" | awk 'NR==2{print $4}')
    [ "$free" -gt $((need * 2)) ] || { warn "디스크가 모자라다(DB 사본 ${need}KB 의 두 배 필요, 남은 ${free}KB)"; bad=1; }
  fi
  # 위키 · 지형
  [ -d "$PY_WIKI" ] || { warn "위키 폴더가 없다($PY_WIKI) — GN_AI_WIKI=1 이 GN_WIKI 없이 뜨지 않는다"; bad=1; }
  [ -d "$PY/terrain" ] || say "지형 조각($PY/terrain) 없음 — 확대 지형만 빈다"
  # 파이썬 판 — 떠 있나, 보고서를 기다리나
  if $DOCKER ps --format '{{.Names}}' | grep -qx "$PYNAME"; then
    n=$($CURL -fsS "http://127.0.0.1:$PY_PORT/api/status" 2>/dev/null | grep -o '"reports_busy": *[0-9]*' | grep -o '[0-9]*$' || echo 0)
    say "파이썬 판 떠 있음(보고서 기다림 ${n:-0}) — apply 가 멈춘다(지우지 않는다)"
  else
    say "파이썬 판($PYNAME)이 떠 있지 않다"
  fi
  [ -f "$PY_CRON" ] && say "파이썬 판 예약 작업($PY_CRON) — apply 가 옆으로 치운다"
  # cloudflared
  if [ -f "$CF" ]; then
    local svc; svc=$(awk '/hostname: gisang\.day[[:space:]]*$/{f=1;next} f&&/service:/{print $2; exit}' "$CF")
    say "cloudflared gisang.day → ${svc:-?}"
    case "$svc" in *:"$PORT"|*:"$PY_PORT") ;; *) warn "gisang.day 의 service 를 못 읽었다 — 손으로 본다";; esac
  else
    warn "cloudflared 설정이 없다($CF)"
  fi
  [ "$bad" = 0 ] && say "확인 끝 — 막는 것 없음" || warn "막는 것이 있다 — 위를 고친 뒤 다시 check"
  return "$bad"
}

wait_reports() {
  local i n
  for i in $(seq 1 240); do
    n=$($CURL -fsS "http://127.0.0.1:$PY_PORT/api/status" 2>/dev/null | grep -o '"reports_busy": *[0-9]*' | grep -o '[0-9]*$' || echo 0)
    [ "${n:-0}" -gt 0 ] || return 0
    [ "$i" = 1 ] && say "보고서 $n개를 기다리는 중(최대 20분)"
    sleep 5
  done
  warn "보고서가 20분 넘게 남았다 — 그대로 간다"
}

healthy() {
  local i
  for i in $(seq 1 "${TRIES:-60}"); do
    if $DOCKER exec "$NAME" gn-server healthcheck >/dev/null 2>&1 \
       && [ "$($CURL -s -o /dev/null -w '%{http_code}' -H 'Host: gisang.day' "http://127.0.0.1:$PORT/login.html")" = 200 ]; then
      return 0
    fi
    sleep 2
  done
  return 1
}

apply() {
  check || die "check 가 막았다"
  [ -f "$MARK" ] && die "이미 갈아탔다 — 다시 하려면 rollback 뒤"
  if [ "${YES:-}" != 1 ]; then
    read -r -p "[final] 파이썬 판을 멈추고 Rust 판이 혼자 돌게 한다. 계속하려면 '갈아타기' 를 친다: " ans
    [ "$ans" = 갈아타기 ] || die "그만둔다"
  fi
  mkdir -p "$REC"; chmod 700 "$REC"
  local ts; ts=$(date +%Y%m%d-%H%M%S)
  {
    echo "AT=$ts"
    echo "PREV_IMAGE=$($DOCKER inspect --format '{{.Config.Image}}' "$NAME" 2>/dev/null || true)"
    echo "PY_RUNNING=$($DOCKER ps --format '{{.Names}}' | grep -qx "$PYNAME" && echo 1 || echo 0)"
    echo "PY_CRON_MOVED=0"
    echo "CF_CHANGED=0"
  } > "$REC/prev.env"
  # 1. 파이썬 판 — 보고서를 기다린 뒤 멈추고, 다시 켜지지 않게(언레이드가 켤 때 · 예약 갱신)
  wait_reports
  $DOCKER update --restart no "$PYNAME" >/dev/null 2>&1 || true
  $DOCKER stop "$PYNAME" >/dev/null 2>&1 || true
  if [ -f "$PY_CRON" ]; then
    mv "$PY_CRON" "$REC/gn-monitor.cron.off"; $UPDATE_CRON || true
    sed -i 's/^PY_CRON_MOVED=0/PY_CRON_MOVED=1/' "$REC/prev.env"
  fi
  say "파이썬 판 멈춤(지우지 않았다 — rollback 이 다시 켠다)"
  # 2. DB 사본 — 파이썬 판이 멈춘 뒤라 한 벌로 맞다
  mkdir -p "$REC/backup-$ts"
  cp -p "$PY/state/gnweather.db" "$REC/backup-$ts/"
  for s in -wal -shm; do [ -f "$PY/state/gnweather.db$s" ] && cp -p "$PY/state/gnweather.db$s" "$REC/backup-$ts/"; done
  say "DB 사본 → $REC/backup-$ts"
  # 2b. Rust 수집 고리는 켤 때 최근 3분 안에 남의 수집 기록이 있으면 거절한다(runner.rs QUIET_MIN) — 파이썬 판이 멈춘 뒤 그만큼 기다린다.
  #     그동안 앞의 Rust(읽기 전용)가 화면 · 읽기를 계속 낸다. 기다림을 줄이려면 QUIET_WAIT=초
  say "파이썬 판의 마지막 수집 기록이 3분 지나도록 ${QUIET_WAIT:-200}초 기다린다(그동안 읽기 화면은 앞의 Rust 가 낸다)"
  sleep "${QUIET_WAIT:-200}"
  # 3. state 를 Rust 사용자(65534)에게 — 파이썬 판(root)은 되돌린 뒤에도 그대로 쓴다
  $CHOWN -R "$UID_:$UID_" "$PY/state"
  # 4. 앞의 Rust(읽기 전용 · 넘기기)는 이름을 바꿔 멈춰 둔다
  if $DOCKER inspect "$NAME" >/dev/null 2>&1; then
    $DOCKER rm -f "$PREV_NAME" >/dev/null 2>&1 || true
    $DOCKER rename "$NAME" "$PREV_NAME"
    $DOCKER update --restart no "$PREV_NAME" >/dev/null 2>&1 || true
    $DOCKER stop "$PREV_NAME" >/dev/null 2>&1 || true
  fi
  # 5. 표지 + 처방으로 띄우기
  touch "$MARK"
  # ⚠️ if 안에서 — 켜기(docker run)가 실패해도 set -e 로 끝나지 않고 되돌리기로 간다
  if ! run_final "$NAME:latest" || ! healthy; then
    warn "안 떴다 — 로그:"; $DOCKER logs --tail 30 "$NAME" 2>&1 | sed 's/^/    /' >&2 || true
    rollback
    die "되돌렸다"
  fi
  say "Rust 판 떴다(/healthz · /login.html)"
  # 6. cloudflared — gisang.day 가 아직 파이썬 판이면 Rust 로(읽기 갈아타기를 했으면 이미 :$PORT)
  if [ -f "$CF" ] && awk '/hostname: gisang\.day[[:space:]]*$/{f=1;next} f&&/service:/{print; exit}' "$CF" | grep -q ":$PY_PORT"; then
    cp -p "$CF" "$REC/config.yml.bak-$ts"
    sed -i "/hostname: gisang\.day[[:space:]]*\$/,/service:/ s#localhost:$PY_PORT#localhost:$PORT#" "$CF"
    sed -i "s/^CF_CHANGED=0/CF_CHANGED=1\nCF_BAK=config.yml.bak-$ts/" "$REC/prev.env"
    $DOCKER restart "$CF_NAME" >/dev/null
    say "cloudflared gisang.day → :$PORT (사본 $REC/config.yml.bak-$ts)"
  fi
  say "끝 — docs/CUTOVER.md '켠 뒤 볼 것' 을 차례로 본다. 되돌리기: $0 rollback"
}

# 사람이 치는 rollback 앞의 문 — 돌아갈 파이썬 판이 없으면 지금 잘 도는 판을 멈추기 전에 그만둔다(아무것도 바꾸지 않는다)
python_left() {
  $DOCKER container inspect "$PYNAME" >/dev/null 2>&1 && return 0
  warn "파이썬 판 컨테이너($PYNAME)가 없다 — 돌아갈 곳이 없어 아무것도 건드리지 않았다"
  warn "바로 앞 Rust 판으로 돌리려면(해시는 첫 줄이 보여 주는 것 가운데서):"
  warn "  bash $D/repo/deploy/unraid/deploy.sh --to"
  warn "  bash $D/repo/deploy/unraid/deploy.sh --to <해시>"
  exit 1
}

rollback() {
  [ -f "$REC/prev.env" ] || die "기록($REC/prev.env)이 없다 — apply 를 하지 않았다"
  # shellcheck disable=SC1091
  . "$REC/prev.env"
  rm -f "$MARK"
  if $DOCKER inspect "$NAME" >/dev/null 2>&1; then
    $DOCKER update --restart no "$NAME" >/dev/null 2>&1 || true
    $DOCKER stop "$NAME" >/dev/null 2>&1 || true
    $DOCKER rm -f "$NAME-final" >/dev/null 2>&1 || true
    $DOCKER rename "$NAME" "$NAME-final"           # 로그를 볼 수 있게 남긴다
  fi
  if $DOCKER inspect "$PREV_NAME" >/dev/null 2>&1; then
    $DOCKER rename "$PREV_NAME" "$NAME"
    $DOCKER update --restart always "$NAME" >/dev/null
    $DOCKER start "$NAME" >/dev/null
    say "앞의 Rust(읽기 전용) 다시 켬"
  fi
  if [ "${CF_CHANGED:-0}" = 1 ] && [ -f "$REC/${CF_BAK:-}" ]; then
    cp -p "$REC/$CF_BAK" "$CF"
    $DOCKER restart "$CF_NAME" >/dev/null
    say "cloudflared 설정 되돌림"
  fi
  if [ "${PY_CRON_MOVED:-0}" = 1 ] && [ -f "$REC/gn-monitor.cron.off" ]; then
    mv "$REC/gn-monitor.cron.off" "$PY_CRON"; $UPDATE_CRON || true
  fi
  $DOCKER update --restart always "$PYNAME" >/dev/null 2>&1 || true
  $DOCKER start "$PYNAME" >/dev/null 2>&1 && say "파이썬 판 다시 켬" || warn "파이썬 판을 켜지 못했다 — 옛 monitoring 저장소의 deploy/unraid/deploy.sh"
  say "되돌렸다. DB 는 그대로다(Rust 가 쓴 것 포함). 망가졌을 때만 사본으로: $REC/backup-${AT:-?}/ (파이썬 판을 멈춘 뒤 cp)"
  mv "$REC/prev.env" "$REC/prev.env.done-$(date +%Y%m%d-%H%M%S)"
}

status() {
  [ -f "$MARK" ] && say "표지 있음 — 갈아탄 상태" || say "표지 없음 — 갈아타지 않음"
  $DOCKER ps -a --format '{{.Names}}\t{{.Status}}\t{{.Image}}' | grep -E "^($NAME|$PREV_NAME|$PYNAME|$NAME-final)\b" || true
  [ -f "$REC/prev.env" ] && grep -E '^(AT|PREV_IMAGE|PY_RUNNING|CF_CHANGED)=' "$REC/prev.env" || true
}

case "${1:-}" in
  check) check ;;
  apply) apply ;;
  rollback) python_left; rollback ;;
  status) status ;;
  run)
    [ -f "$MARK" ] || die "표지($MARK)가 없다 — run 은 갈아탄 뒤 deploy.sh 만 쓴다"
    [ -n "${2:-}" ] || die "이미지 이름"
    run_final "$2" ;;
  *) sed -n '2,21p' "$0"; exit 2 ;;
esac
