#!/bin/bash
# deploy.sh · updater.sh · final-cutover.sh · set-kma-key.sh 시험 — PATH 앞에 둔 가짜 docker · curl · sleep 과 임시 폴더 · 임시 git 저장소로만 돈다.
# 진짜 컨테이너 · 이미지 · 운영 state · 바깥은 건드리지 않는다. `cargo test`(cutover.rs)가 부르고, 손으로는 bash deploy/unraid/test.sh
set -uo pipefail
H=$(cd "$(dirname "$0")" && pwd)
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
NAME=gn-monitor-rs
export FAKE=$T/fake
mkdir -p "$T/bin" "$FAKE/c" "$T/py/state" "$T/wiki" "$T/d/secret" "$T/d/final"
: > "$FAKE/images"; : > "$FAKE/calls"; : > "$FAKE/norun"; : > "$FAKE/sick"; : > "$FAKE/nokeys"

# ── 가짜들. 상태: images(꼬리표, 새것부터) · c/<컨테이너>('상태 이미지') · norun(켜기 실패할 꼬리표) · sick(떠도 답 없는 꼬리표) · nokeys(이름표 gn.keys-win 이 없는 앞 판)
cat > "$T/bin/docker" <<'D'
#!/bin/bash
S=$FAKE; say() { echo "$*" >> "$S/calls"; }
last=${!#}; tag=${last##*:}
gone() { echo "Error: No such container: $1" >&2; exit 1; }
case "$1" in
  container|inspect)
    [ "$1" = container ] && shift
    f=; [ "${2:-}" = --format ] && f=$3
    [ -f "$S/c/$last" ] || gone "$last"
    read -r st im < "$S/c/$last"
    f=${f//'{{.State.Status}}'/$st}; echo "${f//'{{.Config.Image}}'/$im}" ;;
  image)
    case "$*" in
      *gn.keys-win*) grep -qx -- "$tag" "$S/nokeys" || echo 1 ;;
      *) grep -qx -- "$tag" "$S/images" ;;
    esac ;;
  images) while read -r t; do f=${4//'{{.Tag}}'/$t}; echo "${f//'{{.CreatedAt}}'/2026-12-27}"; done < "$S/images" ;;
  build)
    say "build"; [ ! -e "$S/nobuild" ] || { echo "빌드 실패" >&2; exit 1; }
    while [ $# -gt 0 ]; do if [ "$1" = -t ]; then t=${2##*:}; { echo "$t"; grep -vx -- "$t" "$S/images"; } > "$S/i"; mv "$S/i" "$S/images"; shift; fi; shift; done ;;
  rm) say "rm $last"; rm -f "$S/c/$last" ;;
  run)
    echo "$*" > "$S/lastrun"
    while [ "$1" != --name ]; do shift; done
    if grep -qx -- "$tag" "$S/norun" || [ -e "$S/once" ]; then rm -f "$S/once"
      say "run $tag 실패"; echo "created $last" > "$S/c/$2"; echo "docker: Error response from daemon: port is already allocated" >&2; exit 125
    fi
    say "run $tag"; echo "running $last" > "$S/c/$2" ;;
  start|stop)
    say "$1 $last"; [ -f "$S/c/$last" ] || gone "$last"
    read -r st im < "$S/c/$last"; [ "$1" = start ] && st=running || st=exited; echo "$st $im" > "$S/c/$last" ;;
  rename) say "rename $2 $3"; mv "$S/c/$2" "$S/c/$3" ;;
  restart) say "restart $last" ;;
  update) [ -f "$S/c/$last" ] ;;
  ps) for c in "$S"/c/*; do read -r st im < "$c"; [ "$st" = running ] || [ "$2" = -a ] && echo "${c##*/}"; done ;;
  exec) read -r st im < "$S/c/$2"; [ "$st" = running ] && ! grep -qx -- "${im##*:}" "$S/sick" ;;
  logs) say "logs"; echo "(가짜 로그)" ;;
  *) echo "가짜 docker 가 모르는 것: $*" >&2; exit 99 ;;
esac
D
cat > "$T/bin/curl" <<'D'
#!/bin/bash
read -r st im < "$FAKE/c/gn-monitor-rs" 2>/dev/null || exit 7
[ "$st" = running ] && ! grep -qx -- "${im##*:}" "$FAKE/sick" || exit 7
case "$*" in *http_code*) printf 200 ;; esac
D
printf '#!/bin/bash\n' > "$T/bin/sleep"
chmod +x "$T/bin/"*
export PATH="$T/bin:$PATH"
[ "$(command -v docker)" = "$T/bin/docker" ] || { echo "가짜 docker 가 앞에 있지 않다 — 그만둔다"; exit 1; }

# ── 임시 저장소(origin) + 운영 폴더 꼴
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t GIT_CONFIG_GLOBAL=/dev/null
O=$T/origin; git init -q -b main "$O"; mkdir -p "$O/deploy/unraid" "$O/server/src" "$O/docs"
cp "$H/deploy.sh" "$H/updater.sh" "$H/final-cutover.sh" "$H/set-kma-key.sh" "$O/deploy/unraid/"; touch "$O/Dockerfile"
push() { echo "$RANDOM$RANDOM" >> "$O/$1"; git -C "$O" add -A; git -C "$O" commit -q -m "$1"; git -C "$O" rev-parse --short HEAD; }
CODE=server/src/cutover.rs
export DEPLOY_D=$T/d DEPLOY_PY=$T/py REPO=$O CRED=$T/none PY_WIKI=$T/wiki U=$T/none
export CF=$T/none PY_CRON=$T/none UPDATE_CRON=true CHOWN=true QUIET_WAIT=0 TRIES=2 YES=1; OWNER=$(id -un); export OWNER
F=$T/d/repo/deploy/unraid/final-cutover.sh
{ for k in GN_COLLECT_KMA_KEY GN_KMA_PASS_KEY GN_TIDE_KEY GN_RIVER_KEY GN_ITS_KEY GN_GEOCODE_KEY GN_REPORT_URL GN_RHWP_REPORT_URL GN_REPORT_TOKEN GN_API_KEY GN_SAFETY_FCST_KEY; do echo "$k=x"; done; } > "$T/d/secret/final.env"
chmod 600 "$T/d/secret/final.env"; echo db > "$T/py/state/gnweather.db"
deploy() { D=/엉뚱한/D PY=/엉뚱한/PY bash "$T/d/repo/deploy/unraid/deploy.sh" "$@" > "$T/out" 2>&1; }   # 터미널에 남은 D · PY 를 따라가지 않아야 한다
tick() { D=$T/d bash "$T/d/repo/deploy/unraid/updater.sh" > "$T/out" 2>&1; }                           # 1분 갱신 한 바퀴
final() { D=$T/d PY=$T/py bash "$F" "$@" > "$T/out" 2>&1; }

n=0; bad=0
is() { n=$((n+1)); [ "$2" = "$3" ] && return; bad=$((bad+1)); echo "✗ $1"; echo "   바람: $3"; echo "   나온: $2"; sed 's/^/   | /' "$T/out"; }
has() { n=$((n+1)); grep -qF -- "$2" "$T/out" "$T/d/updater.log" 2>/dev/null && return; bad=$((bad+1)); echo "✗ $1 — 글이 없다: $2"; sed 's/^/   | /' "$T/out"; }
now() { cat "$FAKE/c/$NAME" 2>/dev/null; }
calls() { sed "s/ $NAME\$//" "$FAKE/calls" | paste -sd, -; : > "$FAKE/calls"; }   # 부른 차례(바꾸는 것만), 읽고 비운다

# 0. 갈아타기(apply) — 켜기가 실패하면 앞의 Rust · 파이썬 판으로 스스로 돌아온다
A=$(push $CODE); bash "$H/deploy.sh" > "$T/out" 2>&1; is "처음 올리기 끝값" $? 0; is "처음 올리기 차례" "$(calls)" "build,rm,run $A"
echo "running gn-monitor:py" > "$FAKE/c/gn-monitor"; echo latest > "$FAKE/norun"; final apply; is "갈아타기 켜기 실패 끝값" $? 1
is "갈아타기 켜기 실패 차례" "$(calls)" "stop gn-monitor,rm $NAME-prev,rename $NAME $NAME-prev,stop $NAME-prev,rm,run latest 실패,logs,stop,rm $NAME-final,rename $NAME $NAME-final,rename $NAME-prev,start,start gn-monitor"
is "앞의 Rust 가 다시 떴다" "$(now)" "running $NAME:$A"; is "파이썬 판도" "$(cat "$FAKE/c/gn-monitor")" "running gn-monitor:py"
is "표지는 없다" "$(ls "$T/d/final.on" 2>/dev/null)" ""
: > "$FAKE/norun"; final apply; is "갈아타기 끝값" $? 0; is "갈아탄 뒤" "$(now)" "running $NAME:latest"; calls > /dev/null

# 1. 정상 — 갈아탄 처방으로
B=$(push $CODE); tick; is "갱신 끝값" $? 0; is "갱신 차례" "$(calls)" "build,rm,run $B"; is "떠 있는 판" "$(now)" "running $NAME:$B"
is "처방의 state 는 운영 폴더" "$(grep -o -- "-v [^ ]*:/state" "$FAKE/lastrun")" "-v $T/py/state:/state"
tick; is "바뀐 것이 없으면 아무것도 안 한다" "$(calls)" ""

# 2. 켜기 실패 — docker run 이 실패해도 앞 판으로
C=$(push $CODE); echo "$C" > "$FAKE/norun"; tick; is "켜기 실패 끝값" $? 1
is "켜기 실패 차례" "$(calls)" "build,rm,run $C 실패,rm,run $B"; is "앞 판이 떠 있다" "$(now)" "running $NAME:$B"
has "켜기 실패를 적는다" "켜기 실패($NAME:$C)"; has "되돌렸다고 적는다" "앞 판으로 되돌렸다($NAME:$B)"
tick; is "되돌린 판을 1분 뒤 다시 덮지 않는다" "$(calls)" ""

# 3. 떴는데 건강하지 않음
E=$(push $CODE); echo "$E" > "$FAKE/sick"; tick; is "답 없음 끝값" $? 1
is "답 없음 차례" "$(calls)" "build,rm,run $E,logs,rm,run $B"; is "앞 판이 떠 있다(답 없음)" "$(now)" "running $NAME:$B"
push docs/a.md > /dev/null; tick; is "글만 올려도 그 판을 다시 올리지 않는다" "$(calls)" ""

# 4. 켜지다 만 새 판이 남은 채 손으로 다시 — 되돌릴 판은 마지막으로 잘 뜬 판이다
echo "created $NAME:$C" > "$FAKE/c/$NAME"; : > "$FAKE/norun"; G_=$(push $CODE); echo "$G_" > "$FAKE/sick"; deploy
is "켜지다 만 판이 아니라 잘 뜬 판으로" "$(calls)" "build,rm,run $G_,logs,rm,run $B"; is "되돌린 뒤" "$(now)" "running $NAME:$B"
F_=$(push $CODE); printf '%s\n' "$F_" "$B" > "$FAKE/norun"; tick; has "서버가 없다고 적는다" "지금 서버가 없다"; : > "$FAKE/norun"; calls > /dev/null

# 5. 손으로 되돌리기(--to) — 받기 · 빌드 없이, 1분 갱신이 덮지 않게
: > "$FAKE/sick"; I=$(push $CODE); tick; calls > /dev/null; is "새 판" "$(now)" "running $NAME:$I"
deploy --to; is "--to 만 치면 목록" $? 2; has "목록에 앞 판" "$B  "
deploy --to 0000000; is "없는 이미지" $? 1; is "목록 · 없는 이미지는 아무것도 안 바꾼다" "$(calls)" ""
push docs/b.md > /dev/null; git -C "$T/d/repo" fetch -q origin main
deploy --to "$B"; is "되돌리기 끝값" $? 0; is "되돌리기 차례" "$(calls)" "rm,run $B"; is "되돌린 판" "$(now)" "running $NAME:$B"
is "되돌린 판의 state 도 운영 폴더" "$(grep -o -- "-v [^ ]*:/state" "$FAKE/lastrun")" "-v $T/py/state:/state"
tick; is "1분 뒤에도 그대로" "$(calls)" ""
push docs/c.md > /dev/null; tick; is "글만 올려도 그대로" "$(calls)" ""
echo "$I" > "$FAKE/sick"; deploy --to "$I"; is "되돌릴 판이 답이 없으면" $? 1; is "지금 판으로 돌아온다" "$(calls)" "rm,run $I,logs,rm,run $B"
J=$(push $CODE); tick; is "코드가 바뀐 push 는 다시 올린다" "$(now)" "running $NAME:$J"; calls > /dev/null

# 5-2. 같은 판을 다시 올리다 켜기만 한 번 실패 — 잘 떴던 그 판을 다시 켠다. --to latest 는 받지 않는다. 빌드부터 실패한 판은 글만 올려도 다시
calls > /dev/null; touch "$FAKE/once"; deploy; is "같은 판 켜기 한 번 실패" "$(calls)" "build,rm,run $J 실패,rm,run $J"; is "다시 떠 있다" "$(now)" "running $NAME:$J"
deploy --to latest; is "latest 는 안 받는다" $? 1; is "latest 는 아무것도 안 바꾼다" "$(calls)" ""
touch "$FAKE/nobuild"; push $CODE > /dev/null; tick; is "빌드 실패는 떠 있는 판을 안 건드린다" "$(calls)" "build"; is "그대로 떠 있다(빌드 실패)" "$(now)" "running $NAME:$J"
tick; is "같은 판은 다시 안 한다" "$(calls)" ""
rm "$FAKE/nobuild"; J=$(push docs/d.md); tick; is "글만 올려도 다시 만든다" "$(calls | sed 's/,rmi .*//')" "build,rm,run $J"
# 5-3. deploy.good 이 없던 나스(처음 한 번) — 새 판 · 앞 판이 다 안 켜져도 앞 판의 이름은 남는다
rm "$T/d/deploy.good"; L=$(push $CODE); printf '%s\n' "$L" "$J" > "$FAKE/norun"; tick; is "앞 판 이름을 남긴다" "$(cat "$T/d/deploy.good")" "$J"
: > "$FAKE/norun"; J=$(push $CODE); tick; is "다시 올라간다" "$(now)" "running $NAME:$J"; calls > /dev/null

# 5-4. 설정 화면에서 넣은 키($D/keys) — 아는 판에만 붙이고, 폴더를 준비하지 못해도 서버는 뜬다
KEYS="-v $T/d/keys:/keys -e GN_KEYS_FILE=/keys/keys.txt -e GN_KEYS_WIN=1"
keyed() { grep -o -- "-v [^ ]*:/keys -e GN_KEYS_FILE=[^ ]* -e GN_KEYS_WIN=1" "$FAKE/lastrun"; }
is "키 폴더를 붙인다" "$(keyed)" "$KEYS"; is "키 폴더는 주인만" "$(stat -c %a "$T/d/keys")" 700
is "state 에는 두지 않는다" "$(ls -A "$T/py/state" | grep -c key)" 0
echo "$B" > "$FAKE/nokeys"; deploy --to "$B"; is "모르는 앞 판으로 되돌리기" $? 0; is "앞 판에는 아무것도 붙이지 않는다" "$(grep -c GN_KEYS "$FAKE/lastrun")" 0
M=$(push $CODE); printf '%s\n' "$M" > "$FAKE/sick"; tick; is "새 판이 안 떠 앞 판으로" "$(now)" "running $NAME:$B"; is "그때도 붙이지 않는다" "$(grep -c GN_KEYS "$FAKE/lastrun")" 0; : > "$FAKE/sick"
J=$(push $CODE); CHOWN=false tick; is "키 폴더를 못 맞춰도 뜬다" "$(now)" "running $NAME:$J"; is "그때는 붙이지 않는다" "$(grep -c GN_KEYS "$FAKE/lastrun")" 0; has "까닭을 적는다" "keys 를 준비하지 못했다"
deploy; is "다시 올리면 붙는다" "$(keyed)" "$KEYS"; calls > /dev/null

# 5-5. set-kma-key.sh — 방금 넣은 키가 화면에서 넣은 것을 이긴다. 값은 글에 나오지 않는다
E=$T/d/secret/final.env; W=$T/d/keys/keys.txt; K1=NEWKEY_abcdefgh-1234; K2=NEWKEY_ijklmnop-5678
setkey() { printf "$1" | D=$T/d bash "$T/d/repo/deploy/unraid/set-kma-key.sh" > "$T/out" 2>&1; }
printf '# 머리\nLAW_OC=gn119\nORG_API_KEY=SCREENKEY_12345678\nORG_API_BASE=https://apihub.kma.go.kr\nITS_KEY=its\n' > "$W"; chmod 600 "$W"; ino=$(stat -c '%i %a %u' "$W"); old=$(grep -v KMA "$E")
setkey "$K1\n\n"; is "키 바꾸기 끝값" $? 0
is "두 줄에 넣었다" "$(grep -c "^GN_\(COLLECT_KMA\|KMA_PASS\)_KEY=$K1\$" "$E")" 2; is "나머지 줄은 그대로" "$(grep -v KMA "$E")" "$old"
is "화면에서 넣은 기상청 줄만 지웠다" "$(paste -sd, "$W")" "# 머리,LAW_OC=gn119,ITS_KEY=its"; is "그 파일의 자리 · 권한 · 주인은 그대로" "$(stat -c '%i %a %u' "$W")" "$ino"
is "주소는 지금대로" "$(cat "$T/d/kma_host" 2>/dev/null)" ""; is "final.env 는 주인만" "$(stat -c %a "$E")" 600; is "앞 설정이 남는다" "$(grep -c "KMA.*=x" "$E.prev")" 2
is "키가 글에 없다" "$(grep -c "$K1\|SCREENKEY" "$T/out")" 0; has "끝 네 글자" "…1234"; is "다시 올렸다" "$(calls)" "build,rm,run $J"
setkey " $K2 \n2\n"; is "기관 계정으로" "$(cat "$T/d/kma_host")" apihub-pub; is "빈칸은 떼고" "$(grep -c "=$K2\$" "$E")" 2; is "지울 것이 없으면 그대로" "$(paste -sd, "$W")" "# 머리,LAW_OC=gn119,ITS_KEY=its"
setkey "$K1\n1\n"; is "일반 계정으로" "$(cat "$T/d/kma_host")" apihub; echo "ORG_API_KEY=SCREENKEY_12345678" > "$W"; setkey "$K2\n\n"; is "기상청 줄뿐이면 빈 파일" "$(wc -c < "$W" | tr -d ' ')" 0
rm "$W"; setkey "$K1\n\n"; is "화면에서 넣은 것이 없어도" $? 0; calls > /dev/null; cp "$E" "$T/e"; echo "ORG_API_KEY=SCREENKEY_12345678" > "$W"
for x in "\n" "짧다\n\n" "\"$K2\"\n\n" "ORG_API_KEY=$K2\n\n" "$K2\n3\n"; do setkey "$x"; is "틀린 값 — 끝값($x)" $? 1; done
is "틀린 값은 아무것도 안 바꾼다" "$(cmp "$E" "$T/e" && cat "$W")$(calls)" "ORG_API_KEY=SCREENKEY_12345678"; rm "$W" "$T/d/kma_host"

# 6. rollback(파이썬 판으로) — 파이썬 판이 없으면 아무것도 건드리지 않는다
rm "$FAKE/c/gn-monitor"; cp "$T/d/final/prev.env" "$T/prev"; final rollback; is "파이썬 판 없는 rollback" $? 1
is "아무것도 안 바꾼다" "$(calls)" ""; is "그대로 떠 있다" "$(now)" "running $NAME:$J"
is "표지 · 기록도 그대로" "$(ls "$T/d/final.on") $(cmp "$T/d/final/prev.env" "$T/prev" && echo 같음)" "$T/d/final.on 같음"
has "앞 Rust 판으로 돌리는 명령을 알려 준다" "deploy.sh --to <해시>"
echo "exited gn-monitor:py" > "$FAKE/c/gn-monitor"; final rollback; is "파이썬 판 있는 rollback" $? 0
is "파이썬 판이 떴다" "$(cat "$FAKE/c/gn-monitor")" "running gn-monitor:py"

[ "$bad" = 0 ] && { echo "모두 맞음 — $n 가지"; exit 0; }
echo "$bad / $n 가지 틀림"; exit 1
