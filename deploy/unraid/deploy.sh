#!/bin/bash
# 언레이드에서 경남 기상 대시보드 Rust 판 올리기·갱신 — 받기(GitHub 비공개 저장소) → 이미지 빌드 → 컨테이너 갈아끼우기.
#
#   bash /mnt/user/appdata/gn-monitor-rs/repo/rust/deploy/unraid/deploy.sh
#
# 파이썬 판(gn-monitor :8000)은 건드리지 않는다. 안 옮긴 경로는 그쪽으로 넘긴다(rust/PORTING.md).
# 최종 갈아타기(final-cutover.sh apply) 뒤에는 표지 $D/final.on 이 있어 그 스크립트의 처방(파이썬 판 없이 · state 쓰기)으로 띄운다 — rust/CUTOVER.md.
# 폴더(/mnt/user/appdata/gn-monitor-rs): repo/ 저장소 받은 것(여기서 고치지 않는다 — ff-only)
# 파이썬 판 state/ 는 **읽기 전용**으로 붙인다 — 수집 · 쓰기는 아직 파이썬 판이 한다.
# ⚠️ 바깥 주소로 연다 — 컨테이너 안에서는 손님이 loopback 이 아니라 Host: localhost 는 400(proxy.rs).
# ⚠️ 저장소가 비공개라 받을 때 claude-dev 의 GitHub 열쇠를 빌린다(같은 서버).
# 위키(골라서 — 기본은 안 붙인다): 표지 파일 $D/wiki.ro 가 있을 때만 파이썬 판과 같은 위키 폴더를 /wiki 에 **읽기 전용**으로 붙이고
#   GN_WIKI=/wiki(파이썬 판 deploy.sh 와 같은 글) · GN_WIKI_DEFAULT 를 넣는다. 위키 스위치(GN_AI_WIKI=1)는 넣지 않는다 — 붙이기만으로는
#   아무 경로도 바뀌지 않는다(rust/PORTING.md 'AI · 위키 읽기').
#     붙이기: touch /mnt/user/appdata/gn-monitor-rs/wiki.ro && bash /mnt/user/appdata/gn-monitor-rs/repo/rust/deploy/unraid/deploy.sh
#     떼기  : rm -f /mnt/user/appdata/gn-monitor-rs/wiki.ro && bash /mnt/user/appdata/gn-monitor-rs/repo/rust/deploy/unraid/deploy.sh
set -euo pipefail
D=/mnt/user/appdata/gn-monitor-rs
PY=/mnt/user/appdata/gn-monitor
REPO=https://github.com/Obsidiankorea/monitoring-rs.git
CRED=${CRED:-/mnt/user/appdata/claude-dev/home/.git-credentials}
NAME=gn-monitor-rs
PORT=${PORT:-8002}
# 파이썬 판 deploy.sh 의 WIKI 기본값과 같은 폴더(그 판은 폴더가 있으면 GN_WIKI=/wiki 로 붙인다)
PY_WIKI=${PY_WIKI:-/mnt/user/appdata/hermes-agent/knowledge/재난}
# 열쇠는 **읽기만** — store 도우미를 그대로 쓰면 인증 뒤 파일을 다시 써서 주인이 root 가 되고 claude-dev(dev)가 못 읽는다(2026-12-03)
HELPER="!f() { test \"\$1\" = get && git credential-store --file='$CRED' get; }; f"
G=(git -c safe.directory='*' -c credential.helper= -c "credential.helper=$HELPER")

mkdir -p "$D"
if [ -z "${DEPLOY_PULLED:-}" ]; then
  # pull 은 FETCH_HEAD 를 읽는다 — 1분 갱신(updater.sh)의 fetch 와 겹치면 'Cannot fast-forward to multiple branches' 로 멈춘다. 받고 나서 origin/main 을 붙인다
  if [ -d "$D/repo/.git" ]; then "${G[@]}" -C "$D/repo" fetch -q origin main; "${G[@]}" -C "$D/repo" merge -q --ff-only origin/main
  else "${G[@]}" clone -q "$REPO" "$D/repo"; fi
  export DEPLOY_PULLED=1
  exec bash "$D/repo/rust/deploy/unraid/deploy.sh" "$@"
fi
V=$(git -c safe.directory='*' -C "$D/repo" rev-parse --short HEAD)
echo "[deploy] 판 $V"
PREV=$(docker inspect --format '{{.Config.Image}}' "$NAME" 2>/dev/null || true)
WIKI_RO=()
if [ -e "$D/wiki.ro" ]; then
  if [ -d "$PY_WIKI" ]; then
    # 파이썬 판 DEFAULT_WIKI(도커: 홈 /root 의 obsidian/재난) — /api/settings/ai-wiki 의 default 칸
    WIKI_RO=(-v "$PY_WIKI:/wiki:ro" -e GN_WIKI=/wiki -e "GN_WIKI_DEFAULT=/root/obsidian/재난")
    echo "[deploy] 위키를 읽기 전용으로 붙인다($PY_WIKI → /wiki:ro, 표지 $D/wiki.ro) — 위키 스위치는 꺼진 채"
  else
    echo "[deploy] ⚠ 표지 $D/wiki.ro 는 있는데 위키 폴더가 없다($PY_WIKI) — 붙이지 않는다"
  fi
fi
docker build -q -t "$NAME:$V" -t "$NAME:latest" --build-arg APP_VERSION="$V" "$D/repo/rust" >/dev/null
run() {
  # 최종 갈아타기 뒤(표지 $D/final.on — final-cutover.sh apply 가 둔다)는 파이썬 판 없이 도는 처방 하나로(그 스크립트의 run_final)
  if [ -e "$D/final.on" ]; then bash "$D/repo/rust/deploy/unraid/final-cutover.sh" run "$1"; return; fi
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
