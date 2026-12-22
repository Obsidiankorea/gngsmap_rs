# 행망 PC 확인 — 지도에 스방(경남 AWS)이 안 들어오던 것

가지: 포지오 `gngsmap_rs` 의 `fix/bangjae-login`. **main 에는 아직 없다(배포 전).**

## 무엇이 문제였나
- 행망 PC 자가 점검(2026-12-22 10:41): 스방 수집은 '성공'인데 지점 시간강우(dt096)는 12-20 21시 뒤로 0칸. 보고서는 스방이 된다.
- 확인된 것: 지도 수집기는 빈 답(지점 0곳)을 성공으로 적었다. 또 쿠키 이름에 JSESSIONID 만 있으면 로그인된 것으로 보아, 빈 답이 와도 로그인하지 않았다.
- **추정(행망에서 확인할 것)**: dt096 이 이제 로그인해야 자료를 준다. 2026-12-14 에는 로그인 없이 열려 있었다.

## 1. 추정 확인 — 빌드 없이(PowerShell, 몇 초)
값 · 계정은 밖으로 옮기지 않는다. 줄 수만 본다.
```powershell
$b = "http://112.100.10.186:8080"; $d = Get-Date -Format yyyyMMdd
$l = Invoke-WebRequest "$b/dt090/list3?frDate=$d&toDate=$d&toTime=$(Get-Date -Format HH)" -SessionVariable s -UseBasicParsing
"list3 " + $l.StatusCode + " · " + $l.Content.Length + "자 · 쿠키 " + (($s.Cookies.GetCookies($b) | % Name) -join ",")
$r = Invoke-WebRequest "$b/dt096/list?orgCode=&rtuMbdy=total&toDate=$d&toTime=23" -WebSession $s -UseBasicParsing
"dt096(로그인 전) " + $r.StatusCode + " · " + $r.Content.Length + "자 · 앞 한 글자 " + $r.Content.Substring(0, [Math]::Min(1, $r.Content.Length))
```
- dt096 이 `2자`(`[]`)이거나 `<`(로그인 화면)로 시작하면 추정이 맞다 → 이 가지로 고쳐진다.
- 수만 자가 오면 추정이 틀렸다 → 그 결과를 NAS 쪽에 알린다. `dashboard\\dashboard.log` 의 `[스방]` 줄도 함께.

## 2. 고친 판 확인
**행망 PC 에서 cargo 로 빌드하지 않는다**(PC 가 느려진다). 판은 GitHub 이 만들고 NAS 가 내려 준다.
새 판을 [런처 열기]로 받은 뒤:
- 제목 아래 `스방 받는 중 3/9` → `스방 받음`, 지도에 경남 AWS 점이 나온다
- 20초 넘게 한 걸음에 머물면 `느림 25초째`, 안 되면 `스방 못 받음 — 까닭`(누르면 자세히)
- `http://127.0.0.1:8012/api/bangjae/state` 의 `ok` · `err`

## 행망 PC 에서 일하는 법
- 코드만 고친다. `cargo build · test · clippy · run` 은 하지 않는다. JS 는 `node --check` 까지만.
- `hm/무엇` 가지에 커밋 → 포지오에 push. 빌드 · 시험 · 합치기 · 배포는 NAS 쪽이 한다.
- 꼭 이 PC 에서 돌려야 하면 `CARGO_BUILD_JOBS=1` 로, `cargo check -p <상자>` 하나만.
