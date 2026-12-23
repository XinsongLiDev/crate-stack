# CrateStack 测试镜像：从零编译、交叉编译并运行真实服务。
#
# 阶段划分（便于逐段构建与观察进度）：
#   web       —— Node 构建管理前端产物，供 cratestack-api 的 build.rs 内嵌；
#   toolchain —— 安装 rust-toolchain.toml 固定的 1.99.0 与 6 个交叉目标；
#   source    —— 仅拷贝源码与前端产物（源码变更只影响此阶段之后）；
#   build     —— 本机 release 编译 cratestack-server；
#   cross     —— 按 tools/build.py 的 6 个目标交叉编译；
#   runtime   —— 最小 Debian 运行镜像。
#
# 构建期使用中科大镜像（static.rust-lang.org 在测试网络里约 100 KB/s，
# 镜像可达 5 MB/s）；运行期镜像不继承任何镜像源配置。
ARG RUSTUP_DIST_SERVER=https://mirrors.ustc.edu.cn/rust-static
ARG RUSTUP_UPDATE_ROOT=https://mirrors.ustc.edu.cn/rust-static/rustup

FROM node:22-bookworm-slim AS web
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build

FROM rust:1.86 AS toolchain
ARG RUSTUP_DIST_SERVER
ARG RUSTUP_UPDATE_ROOT
ENV CARGO_TERM_COLOR=never \
    CARGO_NET_RETRY=5 \
    RUSTUP_MAX_RETRIES=5 \
    RUSTUP_DIST_SERVER=${RUSTUP_DIST_SERVER} \
    RUSTUP_UPDATE_ROOT=${RUSTUP_UPDATE_ROOT}
# 构建期 crate 源走中科大 sparse 索引（runtime 阶段不继承）。
RUN mkdir -p /usr/local/cargo \
    && printf '%s\n' \
        '[source.crates-io]' \
        'replace-with = "ustc"' \
        '' \
        '[source.ustc]' \
        'registry = "sparse+https://mirrors.ustc.edu.cn/crates.io-index/"' \
        '' \
        '[net]' \
        'retry = 5' \
        > /usr/local/cargo/config.toml
RUN rustup toolchain install 1.99.0 --profile minimal -c rustfmt -c clippy \
    && rustup target add --toolchain 1.99.0 \
        x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu \
        x86_64-unknown-linux-musl aarch64-unknown-linux-musl \
        x86_64-pc-windows-gnu aarch64-pc-windows-gnullvm

FROM toolchain AS source
WORKDIR /src
COPY . /src
COPY --from=web /src/web/dist /src/web/dist
# 解包交叉工具链（归档已在构建上下文内，不访问网络）。
RUN python3 tools/bootstrap.py

FROM source AS build
RUN cargo build --locked --release -p cratestack-server

# 预编译全部测试目标：E2E 阶段直接 cargo test，不再重复编译。
FROM build AS verify
RUN cargo test --locked --workspace --no-run

FROM build AS cross
# 打包脚本依赖 zip（Windows 发行包）与 git（写 VERSION 提交号）。
RUN apt-get update \
    && apt-get install -y --no-install-recommends zip git \
    && rm -rf /var/lib/apt/lists/*
RUN python3 tools/build.py --all

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl tzdata \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=build /src/target/release/cratestack-server /app/cratestack-server
COPY config/ /app/config/
COPY migrations/ /app/migrations/
COPY docker/entrypoint.sh /app/entrypoint.sh
RUN chmod +x /app/cratestack-server /app/entrypoint.sh && mkdir -p /app/data
ENV CRATESTACK_CONFIG_FILE=/app/config/default.toml
EXPOSE 8080
ENTRYPOINT ["/app/entrypoint.sh"]
