#!/bin/bash
# 기상청 API허브 키 바꾸기(나스에서) — 새 키를 물어 final.env 의 두 줄(GN_COLLECT_KMA_KEY · GN_KMA_PASS_KEY)에 넣고 지도 서버를 다시 올린다.
#
#   bash /mnt/user/appdata/gn-monitor-rs/repo/deploy/unraid/set-kma-key.sh
#
# 보통은 대시보드 설정 › 시스템 › API 키의 [저장]으로 바꾼다(주소도 알아서 고른다). 이것은 그 화면을 못 쓸 때.
# - 넣는 키는 화면에 보이지 않고, 끝 네 글자만 알려 준다. 앞 설정은 secret/final.env.prev 에 남는다.
# - 화면에서 넣은 키($D/keys/keys.txt)는 final.env 를 이긴다 — 방금 넣은 것이 쓰이게 거기서 기상청 줄(ORG_API_KEY · ORG_API_BASE)을 지운다.
# - 키와 주소는 짝이다: 일반 계정 키는 apihub, 기관 계정 키는 apihub-pub($D/kma_host). 계정 종류를 묻는다.
set -euo pipefail
D=${D:-/mnt/user/appdata/gn-monitor-rs}
F=$D/secret/final.env
W=$D/keys/keys.txt
[ -f "$F" ] || { echo "설정 파일이 없습니다: $F"; exit 1; }
read -rsp "새 기상청 키를 붙여 넣고 Enter (화면에는 보이지 않습니다): " K; echo
K=$(printf %s "$K" | tr -d '[:space:]')
[[ $K =~ ^[A-Za-z0-9_-]{16,64}$ ]] || { echo "키 꼴이 아닙니다(글자 수 ${#K}). 아무것도 바꾸지 않았습니다."; exit 1; }
now=apihub; [ -r "$D/kma_host" ] && { read -r now < "$D/kma_host" || true; now=${now%$'\r'}; }
[ "$now" = apihub-pub ] && word=기관 || word=일반
read -rp "키의 계정 종류 — 1 일반 · 2 기관 · 그냥 Enter 는 지금대로($word): " A || A=
case "${A//[[:space:]]/}" in
  "") H= ;;
  1) H=apihub; word=일반 ;;
  2) H=apihub-pub; word=기관 ;;
  *) echo "1 이나 2 로 고릅니다. 아무것도 바꾸지 않았습니다."; exit 1 ;;
esac
umask 077
T=$(mktemp "$D/secret/.new.XXXXXX"); trap 'rm -f "$T"' EXIT
K="$K" awk 'BEGIN{k=ENVIRON["K"]}
  /^GN_COLLECT_KMA_KEY=/{if(!a)print "GN_COLLECT_KMA_KEY=" k; a=1; next}
  /^GN_KMA_PASS_KEY=/{if(!b)print "GN_KMA_PASS_KEY=" k; b=1; next}
  {print}
  END{if(!a)print "GN_COLLECT_KMA_KEY=" k; if(!b)print "GN_KMA_PASS_KEY=" k}' "$F" > "$T"
# 두 이름 말고는 한 줄도 달라지지 않아야 한다
rest() { grep -vE '^(GN_COLLECT_KMA_KEY|GN_KMA_PASS_KEY)=' "$1" || true; }
[ "$(rest "$T")" = "$(rest "$F")" ] && [ "$(grep -cE '^(GN_COLLECT_KMA_KEY|GN_KMA_PASS_KEY)=.' "$T")" = 2 ] ||
  { echo "새 설정이 이상합니다. 아무것도 바꾸지 않았습니다."; exit 1; }
# 화면에서 넣은 키가 있으면 기상청 줄만 뺀다 — 제자리에 다시 써서 주인(컨테이너 사용자)과 권한을 그대로 둔다. final.env 보다 먼저 —
# 여기서 막혔는데 final.env 만 바뀌면 넣은 키가 쓰이지 않는다
if [ -f "$W" ] && grep -qE '^[[:space:]]*ORG_API_(KEY|BASE)[[:space:]]*=' "$W"; then
  L=$(grep -vE '^[[:space:]]*ORG_API_(KEY|BASE)[[:space:]]*=' "$W" || true)
  if [ -n "$L" ]; then printf '%s\n' "$L"; fi > "$W" || { echo "화면에서 넣은 키를 지우지 못했습니다: $W"; exit 1; }
  echo "설정 화면에서 넣었던 기상청 키는 지웠습니다 — 지금 넣은 키를 씁니다."
fi
cp -p "$F" "$F.prev"
chmod 600 "$T"; mv "$T" "$F"
[ -z "$H" ] || { echo "$H" > "$D/kma_host"; chmod 644 "$D/kma_host"; }
echo "넣었습니다 — 끝 네 글자 …${K: -4}, $word 계정 주소. 지도 서버를 다시 올립니다."
DEPLOY_D=$D bash "$D/repo/deploy/unraid/deploy.sh"
