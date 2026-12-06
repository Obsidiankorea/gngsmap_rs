#!/bin/bash
# 언레이드에서 경남 기상 대시보드 Rust 판 올리기·갱신 — 받기(GitHub 비공개 저장소) → 이미지 빌드 → 컨테이너 갈아끼우기.
#
#   bash /mnt/user/appdata/gn-monitor-rs/repo/deploy/unraid/deploy.sh
#
# 빌드 문맥은 저장소 뿌리($D/repo — Dockerfile 이 거기 있다).
# 최종 갈아타기(final-cutover.sh apply) 뒤에는 표지 $D/final.on 이 있어 그 스크립트의 처방(파이썬 판 없이 · state 쓰기)으로 띄운다 — docs/CUTOVER.md.
# 표지가 없으면(갈아타기 전 · rollback 뒤) 옛 모양 그대로: 파이썬 판(gn-monitor :8000) 앞에서 읽기 전용으로 넘긴다.
# 폴더(/mnt/user/appdata/gn-monitor-rs): repo/ 저장소 받은 것(여기서 고치지 않는다 — ff-only)
# ⚠️ 바깥 주소로 연다 — 컨테이너 안에서는 손님이 loopback 이 아니라 Host: localhost 는 400(proxy.rs).
# ⚠️ 저장소가 비공개라 받을 때 claude-dev 의 GitHub 열쇠를 빌린다(같은 서버).
# 저장소를 옮길 때(옛 monitoring-rs → 이 저장소)는 docs/MIGRATE-REPO.md 차례대로.
# 위키(골라서 — 표지가 없을 때만): 표지 파일 $D/wiki.ro 가 있으면 위키 폴더를 /wiki 에 **읽기 전용**으로 붙인다(final.on 이면 처방이 붙인다).
#     붙이기: touch /mnt/user/appdata/gn-monitor-rs/wiki.ro && bash /mnt/user/appdata/gn-monitor-rs/repo/deploy/unraid/deploy.sh
#     떼기  : rm -f /mnt/user/appdata/gn-monitor-rs/wiki.ro && bash /mnt/user/appdata/gn-monitor-rs/repo/deploy/unraid/deploy.sh
set -euo pipefail
# ── 저장소 주소 — 이 한 곳만 고친다 ──────────────────────────────────
# ⚠️ 채울 것: GitHub 에 새 저장소를 만든 뒤 CHANGE-ME 를 그 주인(조직 · 사람) 이름으로 바꾼다(docs/MIGRATE-REPO.md).
REPO=${REPO:-https://github.com/CHANGE-ME/gn-monitor-rs.git}
D=/mnt/user/appdata/gn-monitor-rs
PY=/mnt/user/appdata/gn-monitor
CRED=${CRED:-/mnt/user/appdata/claude-dev/home/.git-credentials}
NAME=gn-monitor-rs
PORT=${PORT:-8002}
# 파이썬 판 deploy.sh 의 WIKI 기본값과 같은 폴더
PY_WIKI=${PY_WIKI:-/mnt/user/appdata/hermes-agent/knowledge/재난}
# 열쇠는 **읽기만** — store 도우미를 그대로 쓰면 인증 뒤 파일을 다시 써서 주인이 root 가 되고 claude-dev(dev)가 못 읽는다(2026-12-03)
HELPER="!f() { test \"\$1\" = get && git credential-store --file='$CRED' get; }; f"
G=(git -c safe.directory='*' -c credential.helper= -c "credential.helper=$HELPER")

die() { echo "[deploy] ✗ $*" >&2; exit 1; }

mkdir -p "$D"
if [ -z "${DEPLOY_PULLED:-}" ]; then
  # pull 은 FETCH_HEAD 를 읽는다 — 1분 갱신(updater.sh)의 fetch 와 겹치면 'Cannot fast-forward to multiple branches' 로 멈춘다. 받고 나서 origin/main 을 붙인다
  if [ -d "$D/repo/.git" ]; then "${G[@]}" -C "$D/repo" fetch -q origin main; "${G[@]}" -C "$D/repo" merge -q --ff-only origin/main
  else
    case "$REPO" in *CHANGE-ME*) die "REPO 주소를 아직 안 채웠다 — deploy.sh 맨 위 REPO(또는 REPO=… 환경변수), docs/MIGRATE-REPO.md";; esac
    "${G[@]}" clone -q "$REPO" "$D/repo"
  fi
  # 옛 저장소(monitoring-rs — 코드가 repo/rust/ 아래, 뿌리의 deploy/ 는 파이썬 판 것)를 받은 폴더면 멈춘다
  if [ -d "$D/repo/rust" ] || [ ! -f "$D/repo/server/src/cutover.rs" ] || [ ! -f "$D/repo/Dockerfile" ]; then
    die "$D/repo 가 이 저장소(gn-monitor-rs)가 아니다 — docs/MIGRATE-REPO.md 대로 다시 받는다"
  fi
  export DEPLOY_PULLED=1
  exec bash "$D/repo/deploy/unraid/deploy.sh" "$@"
fi
V=$(git -c safe.directory='*' -C "$D/repo" rev-parse --short HEAD)
echo "[deploy] 판 $V"
PREV=$(docker inspect --format '{{.Config.Image}}' "$NAME" 2>/dev/null || true)
WIKI_RO=()
if [ -e "$D/wiki.ro" ]; then
  if [ -d "$PY_WIKI" ]; then
    WIKI_RO=(-v "$PY_WIKI:/wiki:ro" -e GN_WIKI=/wiki -e "GN_WIKI_DEFAULT=/root/obsidian/재난")
    echo "[deploy] 위키를 읽기 전용으로 붙인다($PY_WIKI → /wiki:ro, 표지 $D/wiki.ro) — 위키 스위치는 꺼진 채"
  else
    echo "[deploy] ⚠ 표지 $D/wiki.ro 는 있는데 위키 폴더가 없다($PY_WIKI) — 붙이지 않는다"
  fi
fi
docker build -q -t "$NAME:$V" -t "$NAME:latest" --build-arg APP_VERSION="$V" "$D/repo" >/dev/null
run() {
  # 최종 갈아타기 뒤(표지 $D/final.on — final-cutover.sh apply 가 둔다)는 파이썬 판 없이 도는 처방 하나로(그 스크립트의 run_final)
  if [ -e "$D/final.on" ]; then bash "$D/repo/deploy/unraid/final-cutover.sh" run "$1"; return; fi
  docker rm -f "$NAME" >/dev/null 2>&1 || true
  docker run -d --name "$NAME" --restart always --memory 512m -p "$PORT:8002" \
    --add-host host.docker.internal:host-gateway \
    -e GN_UPSTREAM=http://host.docker.internal:8000 \
    -v "$PY/state:/state:ro" ${WIKI_RO[@]+"${WIKI_RO[@]}"} \
    -l net.unraid.docker.webui="http://[IP]:[PORT:8002]/" \
    "$1" >/dev/null
}
run "$NAME:$V"
for i in $(seq 1 20); do
  curl -fsS -o /dev/null -H "Host: $(hostname):$PORT" "http://127.0.0.1:$PORT/login.html" && { echo "[deploy] 떴다 — http://<서버>:$PORT/"; exit 0; }
  sleep 1
done
echo "[deploy] ⚠ 안 떴다 — 로그:"; docker logs --tail 20 "$NAME" || true
if [ -n "$PREV" ]; then echo "[deploy] 되돌린다 → $PREV"; run "$PREV"; fi
exit 1
