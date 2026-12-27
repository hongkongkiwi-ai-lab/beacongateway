# syntax=docker/dockerfile:1
FROM node:22-bookworm-slim AS node-base
FROM ghcr.io/astral-sh/uv:latest AS uv-bin

FROM rust:1.88-bookworm AS build
WORKDIR /src
RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config cmake libssl-dev libdbus-1-dev \
    && rm -rf /var/lib/apt/lists/*
ENV CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
COPY . .
RUN mkdir -p apps/desktop/src-tauri/src \
    && [ -f apps/desktop/src-tauri/src/main.rs ] || printf 'fn main() {}\n' > apps/desktop/src-tauri/src/main.rs \
    && [ -f apps/desktop/src-tauri/src/lib.rs ] || printf 'pub fn run() {}\n' > apps/desktop/src-tauri/src/lib.rs
# Concurrent platform builds must not unpack crates or write artifacts together.
ARG TARGETARCH
RUN --mount=type=cache,id=beacongw-registry-${TARGETARCH},target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=beacongw-target-${TARGETARCH},target=/src/target,sharing=locked \
    cargo build --locked --release -p beacongw-server -p beacongw-cli \
    && mkdir -p /out \
    && cp target/release/beacongw-server target/release/beacongw /out/

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        git \
        libdbus-1-3 \
        libssl3 \
        python3 \
        tini \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 beacongw \
    && useradd --uid 10001 --gid 10001 --create-home --home-dir /home/beacongw --shell /bin/sh beacongw \
    && mkdir -p /data \
    && chown 10001:10001 /data

# Node.js 22 (node/npm/npx) and uv/uvx for stdio MCP servers
COPY --from=node-base /usr/local/bin/node /usr/local/bin/node
COPY --from=node-base /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -sf /usr/local/lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
    && ln -sf /usr/local/lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx
COPY --from=uv-bin /uv /uvx /usr/local/bin/

COPY --from=build /out/beacongw-server /out/beacongw /usr/local/bin/
RUN ln -sf /usr/local/bin/beacongw /usr/local/bin/beacongw-cli
COPY docker-entrypoint.sh /usr/local/bin/docker-entrypoint.sh
RUN chmod 0755 /usr/local/bin/docker-entrypoint.sh

USER 10001:10001
WORKDIR /data
ENV BEACONGW_DATA_DIR=/data \
    RUST_LOG=info \
    HOME=/home/beacongw \
    XDG_CACHE_HOME=/data/.cache \
    NPM_CONFIG_CACHE=/data/.cache/npm \
    UV_CACHE_DIR=/data/.cache/uv

EXPOSE 45818 45820
VOLUME ["/data"]

HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
    CMD curl -fss "http://127.0.0.1:${BEACONGW_PORT:-45818}/health" >/dev/null || exit 1

ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/docker-entrypoint.sh"]
CMD []
