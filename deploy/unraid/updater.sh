#!/bin/bash
# Rust 판 자동 배포 — 언레이드 예약 작업이 1분마다 돌린다. GitHub main 이 떠 있는 판과 다르면 deploy.sh.
#
#   설치(한 번): bash /mnt/user/appdata/gn-monitor-rs/repo/deploy/unraid/updater.sh --install
#   지우기    : bash …/updater.sh --uninstall
#   기록      : /mnt/user/appdata/gn-monitor-rs/updater.log
#   화면      : 1분마다 운영 state 의 update/status.json 을 다시 쓴다(설정 › 업데이트 › 서버 — /api/server-update 가 읽는다).
#               화면의 [서버 갱신](update/request)은 같은 판이라도 한 번 다시 만들고, [다시 확인](update/check)은 이 바퀴에 지운다.
#
# 받는 곳은 $D/repo 의 origin(deploy.sh 가 REPO 로 받은 것) — 주소는 여기 따로 적지 않는다.
# 같은 판은 한 번만 해 본다(빌드가 깨진 판을 1분마다 다시 만들지 않게) — 다시 하려면 deploy.sh 를 손으로.
# 되돌린 판(스스로 · 손으로 deploy.sh --to)은 코드가 바뀐 다음 push 까지 덮지 않는다 — 되돌린 까닭이 된 판이 updater.tried 에 있다.
# 최종 갈아타기 표지($D/final.on)가 있으면 deploy.sh 가 그 처방으로 띄운다 — 표지는 이 스크립트가 건드리지 않는다.
set -uo pipefail

main() {
  local D=${D:-/mnt/user/appdata/gn-monitor-rs}
  local CRED=${CRED:-/mnt/user/appdata/claude-dev/home/.git-credentials}
  local CRON=${CRON:-/boot/config/plugins/dynamix/gn-monitor-rs.cron}
  local R=$D/repo NAME=gn-monitor-rs
  local U=${U:-/mnt/user/appdata/gn-monitor/state/update}
  export TZ=Asia/Seoul   # 기록 · 화면 시각은 한국 시각(언레이드 시계는 다른 곳일 수 있다)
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
  local new running tried built seen forced=0
  new=$("${G[@]}" rev-parse --short origin/main) || return 1
  running=$(docker inspect --format '{{.Config.Image}}' "$NAME" 2>/dev/null); running=${running#*:}
  tried=$(cat "$D/updater.tried" 2>/dev/null)
  built=$tried; [ "$tried" != "$(cat "$D/build.failed" 2>/dev/null)" ] || built=   # 빌드부터 실패한 판은 켜 본 적이 없다 — 글만 바뀐 push 로도 다시 해 본다
  # 화면의 부탁 — [서버 갱신]은 같은 판이라도 한 번 다시, [다시 확인]은 방금 fetch 로 끝
  if [ -f "$U/request" ]; then rm -f "$U/request"; forced=1; fi
  rm -f "$U/check"
  write_status "$running" "$new" false
  if [ "$forced" = 0 ]; then
    [ "$new" != "$tried" ] && [ "$new" != "$running" ] || return 0
    # 글(docs · README · CLAUDE.md · .claude)만 바뀌었으면 갈아 끼우지 않는다. 떠 있는 판이 이 저장소에 없으면(옮긴 직후) 한 번 다시 만든다.
    # 이미 켜 본 판과도 견준다(되돌려 둔 동안 글만 올려도 그 이상한 판이 다시 뜨지 않게)
    for seen in "$running" "$built"; do
      if [ -n "$seen" ] && "${G[@]}" diff --quiet "$seen" origin/main -- . \
           ':(exclude)docs' ':(exclude).claude' ':(exclude)README.md' ':(exclude)CLAUDE.md' 2>/dev/null; then
        return 0
      fi
    done
  fi

  echo "$new" > "$D/updater.tried"
  echo "$(date '+%F %T') 배포 시작 $running → $new" >> "$D/updater.log"
  write_status "$running" "$new" true
  local rc=0
  if bash "$R/deploy/unraid/deploy.sh" >> "$D/updater.log" 2>&1; then
    echo "$(date '+%F %T') 배포 끝 $new" >> "$D/updater.log"
  else
    echo "$(date '+%F %T') ⚠ 배포 실패 $new" >> "$D/updater.log"
    rc=1
  fi
  running=$(docker inspect --format '{{.Config.Image}}' "$NAME" 2>/dev/null); running=${running#*:}
  write_status "$running" "$new" false
  return $rc
}

# 화면이 읽는 상태(파이썬 판 serverupdate 꼴) — $U/status.json. main 의 G · D · U 를 그대로 쓴다. 폴더가 없으면(운영 state 가 아님) 쓰지 않는다
write_status() {
  local running=$1 new=$2 deploying=$3
  [ -d "$U" ] || return 0
  local behind=0 commits='[]' L="$D/updater.log" n at="" done_at="" ok=null ver="" log=""
  if [ -n "$running" ] && "${G[@]}" cat-file -e "$running^{commit}" 2>/dev/null; then
    behind=$("${G[@]}" rev-list --count "$running..origin/main" 2>/dev/null || echo 0)
    commits=$("${G[@]}" log -n 10 --date=format:'%m-%d %H:%M' --format='%h%x09%ad%x09%s' "$running..origin/main" 2>/dev/null |
      jq -R -s 'split("\n") | map(select(length > 0) | split("\t") | {h: .[0], at: .[1], s: .[2]})') || commits='[]'
  fi
  # 마지막 배포 — 기록의 마지막 '배포 시작'부터 끝까지
  n=$(grep -n ' 배포 시작 ' "$L" 2>/dev/null | tail -1 | cut -d: -f1)
  if [ -n "$n" ]; then
    at=$(sed -n "${n}p" "$L" | cut -c1-19)
    log=$(tail -n +"$n" "$L"); [ ${#log} -gt 3000 ] && log=${log: -3000}
    local end
    end=$(tail -n +"$n" "$L" | grep -E '배포 (끝|실패) ' | tail -1)
    if [ -n "$end" ]; then
      done_at=${end:0:19}; ver=${end##* }
      case "$end" in *'배포 끝 '*) ok=true ;; *) ok=false ;; esac
    fi
  fi
  jq -n --arg checked "$(date '+%F %T')" --arg running "$running" --arg remote "$new" \
     --argjson behind "${behind:-0}" --argjson commits "$commits" --argjson deploying "$deploying" \
     --arg at "$at" --arg done "$done_at" --argjson ok "$ok" --arg ver "$ver" --arg log "$log" \
     '{checked_at: $checked, running: $running, repo: $remote, remote: $remote, behind: $behind, commits: $commits,
       deploying: $deploying, updater: true,
       last: (if $at == "" then null else {at: $at, done: $done, ok: $ok, version: $ver, log: $log} end)}' \
     > "$U/status.json.tmp" && mv -f "$U/status.json.tmp" "$U/status.json"
  chown 65534:65534 "$U/status.json" 2>/dev/null || true
}

# 한 줄로 끝낸다 — 배포 중 git pull 이 이 파일을 바꿔도 bash 가 더 읽지 않게
main "$@"; exit
