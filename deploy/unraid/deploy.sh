#!/bin/bash
# 언레이드에서 경남 기상 대시보드 Rust 판 올리기·갱신 — 받기(GitHub 비공개 저장소) → 이미지 빌드 → 컨테이너 갈아끼우기.
#
#   bash /mnt/user/appdata/gn-monitor-rs/repo/deploy/unraid/deploy.sh
#   bash …/deploy.sh --to <해시>     앞 판으로 되돌리기 — 남아 있는 이미지를 받기 · 빌드 없이 바로 켠다(해시 없이 --to 만 치면 남은 것을 보인다).
#                                    안 뜨면 지금 판으로 돌아오고, 1분 갱신은 다음 push 때까지 덮지 않는다(docs/CUTOVER.md '5. 되돌리기')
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
# 저장소 주소(이 한 곳에서만 정한다) — 처음 받을 때만 쓰고, 그 뒤 갱신은 받아 둔 폴더의 origin 을 따른다(updater.sh)
REPO=${REPO:-https://github.com/Obsidiankorea/gngsmap_rs.git}
D=${DEPLOY_D:-/mnt/user/appdata/gn-monitor-rs}  # DEPLOY_D · DEPLOY_PY 는 시험(test.sh)만 바꾼다
PY=${DEPLOY_PY:-/mnt/user/appdata/gn-monitor}
CRED=${CRED:-/mnt/user/appdata/claude-dev/home/.git-credentials}
NAME=gn-monitor-rs
PORT=${PORT:-8002}
# 파이썬 판 deploy.sh 의 WIKI 기본값과 같은 폴더
PY_WIKI=${PY_WIKI:-/mnt/user/appdata/hermes-agent/knowledge/재난}
# 열쇠는 **읽기만** — store 도우미를 그대로 쓰면 인증 뒤 파일을 다시 써서 주인이 root 가 되고 claude-dev(dev)가 못 읽는다(2026-12-03)
HELPER="!f() { test \"\$1\" = get && git credential-store --file='$CRED' get; }; f"
G=(git -c safe.directory='*' -c credential.helper= -c "credential.helper=$HELPER")

die() { echo "[deploy] ✗ $*" >&2; exit 1; }
left() { docker images "$NAME" --format '{{.Tag}}  {{.CreatedAt}}' | grep -v '^latest ' | sed -n '1,15p' || true; }   # 남아 있는 이미지(새것부터 열다섯)

TO=
case "${1:-}" in
  "") ;;
  --to)
    TO=${2:-}; TO=${TO#"$NAME:"}
    [ -n "$TO" ] || { echo "[deploy] 켤 수 있는 판(새것부터) — bash $0 --to <해시>"; left; exit 2; }
    [ "$TO" != latest ] || die "latest 가 아니라 해시로 고른다(latest 는 다음 빌드가 옮겨 간다) — 최신 판으로 가려면 인자 없이"
    docker image inspect "$NAME:$TO" >/dev/null 2>&1 || { left >&2; die "이미지 $NAME:$TO 가 없다 — 위에 남은 것 가운데서 고른다"; } ;;
  *) die "모르는 인자: $1 (없음 = 최신 판 올리기, --to <해시> = 앞 판으로)" ;;
esac

mkdir -p "$D"
# 손으로 되돌리는 동안 1분 갱신이 끼어들지 않게 같은 자물쇠를 잡는다(그냥 배포는 updater.sh 가 이미 잡고 부른다)
if [ -n "$TO" ]; then
  exec 8>"$D/updater.lock"
  flock -w 30 8 || die "지금 자동 갱신이 새 판을 올리는 중이다 — tail -f $D/updater.log 로 끝난 것을 보고 다시 친다"
fi
if [ -z "$TO" ] && [ -z "${DEPLOY_PULLED:-}" ]; then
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
V=${TO:-$(git -c safe.directory='*' -C "$D/repo" rev-parse --short HEAD)}
echo "[deploy] 판 $V"
WIKI_RO=()
if [ -e "$D/wiki.ro" ]; then
  if [ -d "$PY_WIKI" ]; then
    WIKI_RO=(-v "$PY_WIKI:/wiki:ro" -e GN_WIKI=/wiki -e "GN_WIKI_DEFAULT=/root/obsidian/재난")
    echo "[deploy] 위키를 읽기 전용으로 붙인다($PY_WIKI → /wiki:ro, 표지 $D/wiki.ro) — 위키 스위치는 꺼진 채"
  else
    echo "[deploy] ⚠ 표지 $D/wiki.ro 는 있는데 위키 폴더가 없다($PY_WIKI) — 붙이지 않는다"
  fi
fi
[ -n "$TO" ] || docker build -q -t "$NAME:$V" -t "$NAME:latest" --build-arg APP_VERSION="$V" "$D/repo" >/dev/null ||
  { echo "$V" > "$D/build.failed"; die "이미지 만들기 실패($V) — 돌던 판은 그대로다"; }
# 안 뜨면 되돌릴 앞 판 — 지금 **돌고 있는** 것, 아니면(켜지다 만 것 · 꺼 둔 것) 마지막으로 잘 뜬 판($D/deploy.good). 이제 켤 판은 뺀다
prev() {
  local c
  for c in "$(docker container inspect --format '{{.State.Status}} {{.Config.Image}}' "$NAME" 2>/dev/null | sed -n 's/^running //p')" \
           "$NAME:$(cat "$D/deploy.good" 2>/dev/null)"; do
    [ "$c" != "$NAME:$V" ] && docker image inspect "$c" >/dev/null 2>&1 && { echo "$c"; return 0; }
  done
  return 0
}
good() { echo "${1#*:}" > "$D/deploy.good"; }
run() {
  # 최종 갈아타기 뒤(표지 $D/final.on — final-cutover.sh apply 가 둔다)는 파이썬 판 없이 도는 처방 하나로(그 스크립트의 run_final).
  # 폴더를 넘겨 준다 — 터미널에 남은 D · PY(보고서 서버 문서의 export)로 엉뚱한 state 를 붙이지 않게
  if [ -e "$D/final.on" ]; then D=$D PY=$PY PORT=$PORT bash "$D/repo/deploy/unraid/final-cutover.sh" run "$1"; return; fi
  docker rm -f "$NAME" >/dev/null 2>&1 || true
  docker run -d --name "$NAME" --restart always --memory 512m -p "$PORT:8002" \
    --add-host host.docker.internal:host-gateway \
    -e GN_UPSTREAM=http://host.docker.internal:8000 \
    -v "$PY/state:/state:ro" ${WIKI_RO[@]+"${WIKI_RO[@]}"} \
    -l net.unraid.docker.webui="http://[IP]:[PORT:8002]/" \
    "$1" >/dev/null
}
healthy() {
  local i
  for i in $(seq 1 20); do
    curl -fsS -o /dev/null -H "Host: $(hostname):$PORT" "http://127.0.0.1:$PORT/login.html" && return 0
    sleep 1
  done
  return 1
}
# 앞 판 켜기 — 포트가 덜 풀렸거나 도커가 잠깐 오류면 조금 뒤 두 번 더
back() {
  local i
  for i in 1 2 3; do
    run "$1" && healthy && return 0
    [ "$i" = 3 ] || sleep 5
  done
  return 1
}

PREV=$(prev)
[ -z "$PREV" ] || [ -s "$D/deploy.good" ] || good "$PREV"   # 처음 한 번 — 앞 판의 이름을 남겨 둔다(새 판 · 앞 판이 다 안 켜져도 찾아가게)
# 손으로 되돌린 판을 1분 갱신이 다시 덮지 않게 — 지금 올라와 있는 최신 판은 '해 본 판'으로 적는다(다음 push 부터 다시 올린다)
if [ -n "$TO" ]; then
  git -c safe.directory='*' -C "$D/repo" rev-parse --short origin/main > "$D/updater.tried" ||
    echo "[deploy] ⚠ $D/repo 의 origin/main 을 못 읽었다 — 1분 갱신이 다시 덮을 수 있다(막기: updater.sh --uninstall)" >&2
fi
# ⚠️ run 은 if 안에서 — 켜기(docker run)가 실패해도 set -e 로 끝나지 않고 아래 되돌리기로 간다
if ! run "$NAME:$V"; then
  echo "[deploy] ⚠ 켜기 실패($NAME:$V) — 까닭은 바로 위 docker 글"
elif healthy; then
  good "$NAME:$V"
  echo "[deploy] 떴다 — http://<서버>:$PORT/"
  [ -z "$TO" ] || echo "[deploy] $V 로 바꿨다${PREV:+(전에는 ${PREV#*:})} — 다음 push 때까지 이 판이다. 그 뒤에도 묶어 두려면: bash $D/repo/deploy/unraid/updater.sh --uninstall"
  exit 0
else
  echo "[deploy] ⚠ 안 떴다 — 로그:"; docker logs --tail 20 "$NAME" || true
fi
# 같은 판을 다시 올리다 켜기만 실패한 것이면(되돌릴 앞 판이 없다) 잘 떴던 그 판을 다시 켜 본다
[ -n "$PREV" ] || [ "$(cat "$D/deploy.good" 2>/dev/null)" != "$V" ] || PREV=$NAME:$V
if [ -n "$PREV" ]; then
  echo "[deploy] 되돌린다 → $PREV"
  if back "$PREV"; then good "$PREV"; echo "[deploy] 앞 판으로 되돌렸다($PREV)"
  else echo "[deploy] ✗ 앞 판도 뜨지 않는다 — 지금 서버가 없다. docker logs $NAME · bash $D/repo/deploy/unraid/deploy.sh --to"; fi
else
  echo "[deploy] ✗ 되돌릴 판이 없다 — 남은 이미지: bash $D/repo/deploy/unraid/deploy.sh --to"
fi
exit 1
