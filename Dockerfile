# 경남 기상 대시보드 Rust 판 — 언레이드 gn-monitor-rs(:8002). 빌드 문맥은 저장소 뿌리(이 파일이 있는 곳)
FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p gn-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tzdata && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/gn-server /usr/local/bin/gn-server
# 화면 파일(server/data/static — 화면은 여기서 바로 고친다). COPY 는 수정 시각을 그대로 둔다(map.html 의 {{V}} 값) · chmod 도 시각은 안 바꾼다
COPY server/data/static /srv/static
RUN chmod -R a+rX /srv/static
# 법령 감시 목록(키 아님). 경로만 정한다 — 법령 감시는 GN_LAW=1 일 때만 돈다
COPY server/data/law_watch.json /srv/law_watch.json
ARG APP_VERSION=dev
# 이 판은 API허브 주소 둘(apihub-pub · apihub)을 다 안다 — final-cutover.sh 의 kma_base 가 본다
LABEL gn.kma-hosts=2
# 이 판은 설정 화면에서 넣은 키가 이기는 길(GN_KEYS_WIN)을 안다 — run_final 이 보고 키 폴더를 붙인다
LABEL gn.keys-win=1
ENV APP_VERSION=$APP_VERSION GN_BIND=0.0.0.0:8002 GN_STATE=/state GN_STATIC=/srv/static GN_LAW_WATCH=/srv/law_watch.json TZ=Asia/Seoul
EXPOSE 8002
# 살아 있나 — 컨테이너 안 127.0.0.1 의 /healthz(이 컴퓨터라 로그인 문을 지난다, 바깥은 부르지 않는다 — cutover.rs)
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 CMD ["gn-server", "healthcheck"]
USER 65534:65534
CMD ["gn-server"]
