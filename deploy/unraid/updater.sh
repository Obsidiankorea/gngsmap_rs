#!/bin/bash
# Rust 판 자동 배포 — 언레이드 예약 작업이 1분마다 돌린다. GitHub main 이 떠 있는 판과 다르면 deploy.sh.
#
#   설치(한 번): bash /mnt/user/appdata/gn-monitor-rs/repo/deploy/unraid/updater.sh --install
#   지우기    : bash …/updater.sh --uninstall
#   기록      : /mnt/user/appdata/gn-monitor-rs/updater.log
#
# 받는 곳은 $D/repo 의 origin(deploy.sh 가 REPO 로 받은 것) — 주소는 여기 따로 적지 않는다.
# 같은 판은 한 번만 해 본다(빌드가 깨진 판을 1분마다 다시 만들지 않게) — 다시 하려면 deploy.sh 를 손으로.
# 최종 갈아타기 표지($D/final.on)가 있으면 deploy.sh 가 그 처방으로 띄운다 — 표지는 이 스크립트가 건드리지 않는다.
set -uo pipefail

main() {
  local D=${D:-/mnt/user/appdata/gn-monitor-rs}
  local CRED=${CRED:-/mnt/user/appdata/claude-dev/home/.git-credentials}
  local CRON=${CRON:-/boot/config/plugins/dynamix/gn-monitor-rs.cron}
  local R=$D/repo NAME=gn-monitor-rs
  # 열쇠는 읽기만(deploy.sh 와 같은 까닭)
  local HELPER="!f() { test \"\$1\" = get && git credential-store --file='$CRED' get; }; f"
  local G=(git -c safe.directory='*' -c credential.helper= -c "credential.helper=$HELPER" -C "$R")

  case "${1:-}" in
    --install)
      echo "* * * * * bash $R/deploy/unraid/updater.sh >/dev/null 2>&1" > "$CRON"
      update_cron
      echo "[updater] 예약함: $(cat "$CRON")"
      return 0 ;;
    --uninstall)
      rm -f "$CRON"; update_cron; echo "[updater] 예약 지움"; return 0 ;;
  esac

  # 옛 저장소(monitoring-rs, 코드가 repo/rust/ 아래)를 받은 폴더면 아무것도 하지 않는다 — docs/MIGRATE-REPO.md
  if [ -d "$R/rust" ] || [ ! -f "$R/server/src/cutover.rs" ]; then
    echo "$(date '+%F %T') $R 가 이 저장소가 아니다 — 배포하지 않는다(docs/MIGRATE-REPO.md)" >> "$D/updater.log"
    return 1
  fi

  exec 9>"$D/updater.lock"
  flock -n 9 || return 0                          # 앞 배포가 아직 돈다

  "${G[@]}" fetch -q origin main || { echo "$(date '+%F %T') GitHub 를 못 읽었다" >> "$D/updater.log"; return 1; }
  local new running tried
  new=$("${G[@]}" rev-parse --short origin/main) || return 1
  running=$(docker inspect --format '{{.Config.Image}}' "$NAME" 2>/dev/null); running=${running#*:}
  tried=$(cat "$D/updater.tried" 2>/dev/null)
  [ "$new" != "$tried" ] && [ "$new" != "$running" ] || return 0
  # 글(docs · README · CLAUDE.md · .claude)만 바뀌었으면 갈아 끼우지 않는다. 떠 있는 판이 이 저장소에 없으면(옮긴 직후) 한 번 다시 만든다
  if [ -n "$running" ] && "${G[@]}" diff --quiet "$running" origin/main -- . \
       ':(exclude)docs' ':(exclude).claude' ':(exclude)README.md' ':(exclude)CLAUDE.md' 2>/dev/null; then
    return 0
  fi

  echo "$new" > "$D/updater.tried"
  echo "$(date '+%F %T') 배포 시작 $running → $new" >> "$D/updater.log"
  if bash "$R/deploy/unraid/deploy.sh" >> "$D/updater.log" 2>&1; then
    echo "$(date '+%F %T') 배포 끝 $new" >> "$D/updater.log"
  else
    echo "$(date '+%F %T') ⚠ 배포 실패 $new" >> "$D/updater.log"
    return 1
  fi
}

# 한 줄로 끝낸다 — 배포 중 git pull 이 이 파일을 바꿔도 bash 가 더 읽지 않게
main "$@"; exit
