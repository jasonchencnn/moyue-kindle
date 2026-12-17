# syntax=docker/dockerfile:1.7
#
# 墨阅云（moyue-cloud）生产镜像。
#
# 构建上下文必须是 server/moyue-cloud，而不是 deploy/：
#   cd server/moyue-cloud
#   docker build -f deploy/Dockerfile -t moyue-cloud:0.1.0 .
# 或在 deploy/ 下执行 `docker compose build`（compose 已设置 context: ..）。
#
# 构建期不需要数据库：src 使用运行时 sqlx::query，迁移由 sqlx::migrate! 编译期嵌入。
# 运行期必须提供 MOYUE_JWT_SECRET、MOYUE_STORAGE_SECRET（各至少 32 字节）
# 以及正确的 MOYUE_PUBLIC_ORIGIN（签名直传/下载 URL 使用它）。

# 需要完全可复现时把 `1` 固定为具体版本（如 `1.98`），并与 Cargo.lock 一起升级。
FROM rust:1-bookworm AS builder

WORKDIR /src

ENV CARGO_TERM_COLOR=never \
    CARGO_NET_RETRY=5

COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY migrations ./migrations

RUN cargo build --release --locked \
    && strip target/release/moyue-cloud

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        sqlite3 \
        tini \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 moyue \
    && useradd --uid 10001 --gid moyue --home-dir /data \
        --no-create-home --shell /usr/sbin/nologin moyue \
    && install -d -o moyue -g moyue -m 0750 /data /data/db /data/objects

COPY --from=builder /src/target/release/moyue-cloud /usr/local/bin/moyue-cloud

# 容器内监听所有接口，才能被 compose 的 127.0.0.1:8080 端口映射接住。
# 路径与 compose 的命名卷一一对应；SQLite 绝对路径需要三个斜杠。
ENV MOYUE_BIND=0.0.0.0:8080 \
    MOYUE_OBJECT_ROOT=/data/objects \
    MOYUE_QUOTA_BYTES=104857600 \
    DATABASE_URL=sqlite:///data/db/moyue-cloud.db?mode=rwc

WORKDIR /data
USER 10001:10001

EXPOSE 8080
STOPSIGNAL SIGTERM

HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
    CMD curl -fsS --max-time 3 http://127.0.0.1:8080/health || exit 1

ENTRYPOINT ["/usr/bin/tini", "--"]
# 与 systemd 的 UMask=0077 对齐，SQLite 与对象文件默认仅属主可读。
CMD ["/bin/sh", "-c", "umask 077; exec /usr/local/bin/moyue-cloud"]
