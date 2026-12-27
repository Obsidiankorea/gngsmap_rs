---
title: 저장소 옮기기 — monitoring-rs → gn-monitor-rs(언레이드 1분 갱신 · 배포)
updated: 2026-12-06
tags: [gn-monitor-rs, 배포, 언레이드, 갱신, 저장소]
---

# 저장소 옮기기 — monitoring-rs → gn-monitor-rs

언레이드의 1분 갱신(`updater.sh`)과 배포(`deploy.sh`)가 지금은 **옛 저장소**(`monitoring-rs`, 코드가 `repo/rust/…` 아래)를 받는다.
이 문서는 그것을 **이 저장소**(`gn-monitor-rs`, 코드가 저장소 뿌리)로 바꾸는 차례다. 언레이드 터미널(root)에서 사람이 한다.

`D=/mnt/user/appdata/gn-monitor-rs` — 아래 명령은 모두 이 변수를 쓴다(`export D=/mnt/user/appdata/gn-monitor-rs`).

> [!important] 깨지면 안 되는 것 — 이 차례는 아래 어느 것도 건드리지 않는다
> - **떠 있는 컨테이너 `gn-monitor-rs`** — 저장소 폴더를 바꿔도 멈추지 않는다. 다시 만드는 것은 7(손 배포) · 9(1분 갱신)뿐이고, 그때도 같은 처방이다.
> - **표지 `$D/final.on`** — 있으면 deploy.sh 가 파이썬 판 없는 처방(`final-cutover.sh run_final`)으로 띄운다. 지우거나 옮기지 않는다.
> - `$D/secret/final.env`(키) · `$D/final/`(되돌리기 기록 `prev.env` · DB 사본) · `$D/wiki.ro` · 운영 state `/mnt/user/appdata/gn-monitor/state`.
> - 되돌리기용으로 세워 둔 컨테이너 `gn-monitor-rs-prev` · `gn-monitor`(파이썬 판) — `final-cutover.sh rollback` 이 그것을 되살린다. 지우지 않는다.
> 모두 저장소 폴더(`$D/repo`) **밖**에 있다. 바뀌는 것은 `$D/repo` 와 예약 작업 파일 `/boot/config/plugins/dynamix/gn-monitor-rs.cron` 둘뿐이다.

## 0. 먼저(개발 PC — claude-dev)

1. GitHub 에 **비공개** 저장소를 만든다. 이름은 `gn-monitor-rs` 를 권한다. 주소를 아래에서 `<새 주소>` 라 부른다
   (주소: `https://github.com/Obsidiankorea/gngsmap_rs.git` — 빈 저장소, 비공개).
2. `deploy/unraid/deploy.sh` 맨 위의 **`REPO=` 한 줄**은 이미 위 주소로 채워져 있다(다른 곳에 만들었으면 여기만 고친다). 저장소 주소는 이 한 곳에만 있다
   (updater.sh 는 `$D/repo` 의 `origin` 을 쓴다). 커밋한다.
3. 올린다:
   ```sh
   cd /work/repos/gn-monitor-rs
   git remote add origin <새 주소>
   git push -u origin main
   ```
4. 언레이드가 빌리는 GitHub 열쇠(`/mnt/user/appdata/claude-dev/home/.git-credentials`)가 **새 저장소도 읽을 수 있는지** 확인한다
   (같은 계정 · 같은 조직이면 보통 된다. 토큰 권한이 저장소별이면 새 저장소를 더한다).

## 1. 언레이드 — 지금 모양 적어 두기(읽기만)

```sh
export D=/mnt/user/appdata/gn-monitor-rs
docker inspect --format '{{.Config.Image}} {{.State.Status}}' gn-monitor-rs   # 떠 있는 판 — 예: gn-monitor-rs:94414c6 running
ls -l $D/final.on $D/secret/final.env                                          # 둘 다 있어야 한다
cat /boot/config/plugins/dynamix/gn-monitor-rs.cron                            # …/repo/rust/deploy/unraid/updater.sh …
git -C $D/repo remote get-url origin                                           # 옛 monitoring-rs
```

## 2. 새 저장소를 읽을 수 있나(바꾸는 것 없음)

```sh
CRED=/mnt/user/appdata/claude-dev/home/.git-credentials
HELPER="!f() { test \"\$1\" = get && git credential-store --file='$CRED' get; }; f"
git -c credential.helper= -c "credential.helper=$HELPER" ls-remote <새 주소> main
```

해시 한 줄이 나와야 한다. 401 · 403 · 'not found' 면 0-4 로 돌아간다. **여기서 막히면 아래로 가지 않는다**(옛 모양이 그대로 돈다).

## 3. 1분 갱신 멈추기

```sh
bash $D/repo/rust/deploy/unraid/updater.sh --uninstall      # 옛 경로 — 예약 파일을 지우고 update_cron
flock $D/updater.lock true                                  # 돌던 배포가 있으면 끝날 때까지 기다린다(바로 돌아오면 없음)
test ! -e /boot/config/plugins/dynamix/gn-monitor-rs.cron && echo 예약 없음
```

이제부터 9 까지는 자동 배포가 없다. 컨테이너는 그대로 떠 있다.

## 4. 옛 저장소 폴더를 옆으로(지우지 않는다)

```sh
mv $D/repo $D/repo.monitoring-rs
```

## 5. 새 저장소 받기

```sh
git -c credential.helper= -c "credential.helper=$HELPER" clone -q <새 주소> $D/repo
ls $D/repo                       # Cargo.toml · Dockerfile · server · collect · deploy · docs — rust/ 폴더가 없어야 한다
git -C $D/repo log --oneline -3
```

> [!note] 받은 폴더의 `origin` 이 곧 1분 갱신이 보는 곳이다. 열쇠는 clone 에만 쓰고 저장하지 않는다(위 `HELPER` 는 읽기만 — deploy.sh 와 같은 법).

## 6. 확인(읽기만)

```sh
bash $D/repo/deploy/unraid/final-cutover.sh status     # '표지 있음 — 갈아탄 상태' · gn-monitor-rs running · gn-monitor-rs-prev · gn-monitor exited
```

`check` 는 표지가 있으면 '이미 갈아탔다'를 경고하고 0 이 아닌 값으로 끝난다 — 지금은 `status` 만 본다.

## 7. 한 번 손으로 배포(권함)

```sh
bash $D/repo/deploy/unraid/deploy.sh
```

- 새 저장소 뿌리를 빌드 문맥으로 이미지를 만들고(`gn-monitor-rs:<새 해시>`), 표지 `final.on` 이 있으므로 `final-cutover.sh run` 처방으로 컨테이너를 갈아 끼운다
  (몇 초 동안 gisang.day 가 끊긴다). 20초 안에 `/login.html` 이 안 뜨면 **앞 이미지로 스스로 되돌린다**(같은 처방).
- 확인: `docker ps --filter name=gn-monitor-rs`(healthy) · `docker logs gn-monitor-rs 2>&1 | head -30`('파이썬 판 없이(GN_NO_PYTHON=1)') · 바깥에서 `https://gisang.day/map.html`.
- 이 걸음을 건너뛰면 9 의 첫 1분 갱신이 같은 일을 한다(떠 있는 판의 해시가 새 저장소에 없으므로 한 번 다시 만든다).

## 8. (참고) 무엇이 달라졌나

| | 옛 저장소(monitoring-rs) | 새 저장소(gn-monitor-rs) |
|---|---|---|
| 코드 자리 | `$D/repo/rust/…` | `$D/repo/…`(뿌리) |
| 빌드 문맥 | `docker build $D/repo/rust` | `docker build $D/repo` |
| 스크립트 | `$D/repo/rust/deploy/unraid/*.sh` | `$D/repo/deploy/unraid/*.sh` |
| 1분 갱신이 다시 만드는 때 | `rust/` 아래가 바뀌면 | `docs/` · `.claude/` · `README.md` · `CLAUDE.md` 밖이 바뀌면 |
| 없어진 것 | — | `trial.sh` · `Dockerfile.collect`(나란히 시험), 시연 서버 연결(`GN_DEMO_UPSTREAM`) |

deploy.sh · updater.sh 는 `$D/repo` 에 `rust/` 폴더가 있으면(옛 저장소면) **아무것도 하지 않고 멈춘다** — 4 · 5 를 빼먹어도 옛 저장소의 파이썬 판 deploy.sh 를 잘못 부르지 않는다.

## 9. 1분 갱신 다시 걸기

```sh
bash $D/repo/deploy/unraid/updater.sh --install
cat /boot/config/plugins/dynamix/gn-monitor-rs.cron       # * * * * * bash /mnt/user/appdata/gn-monitor-rs/repo/deploy/unraid/updater.sh … (rust/ 가 없어야 한다)
tail -f $D/updater.log                                    # 7 을 했으면 조용하다. 안 했으면 1~2분 안에 '배포 시작 … → …' · '배포 끝'
```

시험: 개발 PC 에서 `docs/` 밖의 작은 고침을 push → 1~2분 뒤 `updater.log` 에 '배포 끝 <해시>' · `docker inspect --format '{{.Config.Image}}' gn-monitor-rs` 가 그 해시.

## 10. 며칠 뒤 정리

```sh
rm -rf $D/repo.monitoring-rs
```

GitHub 의 옛 저장소(monitoring-rs)는 이력 보관용으로 남긴다(보관 처리 권함). 새 일은 이 저장소에서만 한다.

## 옮기기를 되돌리려면(5 ~ 9 사이 어디서든)

```sh
bash $D/repo/deploy/unraid/updater.sh --uninstall 2>/dev/null || rm -f /boot/config/plugins/dynamix/gn-monitor-rs.cron
mv $D/repo $D/repo.gn-monitor-rs && mv $D/repo.monitoring-rs $D/repo
bash $D/repo/rust/deploy/unraid/updater.sh --install
```

컨테이너는 그대로 떠 있다. 다음 1분 갱신이 옛 저장소 main 을 다시 빌드한다(떠 있는 해시가 옛 저장소에 없으면).

## 최종 갈아타기 되돌리기(파이썬 판으로)는 그대로 된다

> [!warning] 2026-12-27 부터는 안 된다 — 파이썬 판 컨테이너가 없다. 앞 Rust 판으로 돌리는 것은 [[CUTOVER]] '5. 되돌리기'(`deploy.sh --to <해시>`). 아래는 옮길 때의 기록이다.

`bash $D/repo/deploy/unraid/final-cutover.sh rollback` — 표지를 지우고, 새 컨테이너를 `gn-monitor-rs-final` 로 남기고, `gn-monitor-rs-prev`(읽기 전용 Rust) ·
`gn-monitor`(파이썬 판) · cloudflared · 파이썬 판 예약 작업을 되살린다([[CUTOVER]] '5. 되돌리기'). 스크립트의 처방 · 되돌리기 몫은 옛 저장소와 같고
경로만 바뀌었다. 되돌린 뒤의 deploy.sh(표지 없음)는 옛 모양 — 파이썬 판(:8000) 앞에서 state 를 읽기 전용으로 붙이고 넘기는 Rust — 로 띄운다.
