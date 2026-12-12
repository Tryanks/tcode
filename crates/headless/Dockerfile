# syntax=docker/dockerfile:1
# Build from the repository root:
#   docker build -f crates/headless/Dockerfile -t tcode-headless .
# Releases use --build-arg BINARY_SOURCE=release and the same Linux binary as
# the downloadable archives, staged in dist/<amd64|arm64>/tcode-headless.
ARG BINARY_SOURCE=source

FROM --platform=$BUILDPLATFORM rust:1-trixie AS markup
WORKDIR /src
COPY . .
RUN rustup target add wasm32-unknown-unknown \
    && cargo build --locked --release -p tcode-fuju-markup --target wasm32-unknown-unknown

FROM --platform=$BUILDPLATFORM mcr.microsoft.com/dotnet/sdk:11.0 AS web
RUN apt-get update && apt-get install -y --no-install-recommends python3 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
COPY --from=markup /src/target/wasm32-unknown-unknown/release/tcode_fuju_markup.wasm /src/tcode-markup.wasm
RUN dotnet workload install wasm-tools && TcodeMarkupFile=/src/tcode-markup.wasm crates/web/build.sh

FROM rust:1-trixie AS source
RUN apt-get update \
    && apt-get install -y --no-install-recommends clang cmake libssl-dev libzstd-dev pkg-config \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
COPY --from=web /src/target/fuju-web/wwwroot target/fuju-web/wwwroot
ARG TARGETARCH
ENV CARGO_TARGET_DIR=/build/target
RUN --mount=type=cache,id=tcode-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=tcode-target-${TARGETARCH},target=/build/target,sharing=locked \
    cargo build -p tcode-headless --features web --release --locked \
    && cp /build/target/release/tcode-headless /tcode-headless

FROM scratch AS release
ARG TARGETARCH
COPY --chmod=755 dist/${TARGETARCH}/tcode-headless /tcode-headless

FROM ${BINARY_SOURCE} AS binary

FROM node:24-trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        bash ca-certificates curl git libssl3t64 libzstd1 openssh-client \
        procps ripgrep tini tzdata util-linux xz-utils \
    && rm -rf /var/lib/apt/lists/* \
    && groupmod --new-name tcode node \
    && usermod --login tcode --home /data/home --shell /bin/bash node
COPY crates/headless/container/agents.json crates/headless/container/install-agents.mjs /opt/tcode/
# One global npm prefix per CPU architecture holds the selected npm CLIs and
# every other global install. /data/agents/bin links the CLIs kept elsewhere
# (Cursor's, Grok's current build); $HOME/.local/bin stays off PATH, so an
# unselected Cursor is not on it.
ARG TARGETARCH
ENV HOME=/data/home \
    TCODE_DATA_DIR=/data/tcode \
    SHELL=/bin/bash \
    LANG=C.UTF-8 \
    NPM_CONFIG_PREFIX=/data/agents/${TARGETARCH}/npm \
    NPM_CONFIG_CACHE=/data/agents/npm-cache \
    PATH=/data/agents/bin:/data/bin:/data/agents/${TARGETARCH}/npm/bin:$PATH
LABEL org.opencontainers.image.title="tcode-headless" \
      org.opencontainers.image.description="Tcode headless machine with the browser app, for NAS and homelab hosts" \
      org.opencontainers.image.licenses="MIT"
COPY --from=binary /tcode-headless /usr/local/bin/tcode-headless
COPY --chmod=755 crates/headless/container/entrypoint.sh /opt/tcode/entrypoint.sh
COPY crates/headless/container/profile.sh /etc/profile.d/tcode.sh
WORKDIR /projects
VOLUME ["/data"]
EXPOSE 47420/tcp 47420/udp
# A first start installs the selected CLIs before the listener opens.
HEALTHCHECK --interval=30s --timeout=5s --start-period=10m --start-interval=5s \
    CMD curl -fsS -o /dev/null http://127.0.0.1:47420/auth/state || exit 1
ENTRYPOINT ["/usr/bin/tini", "--", "/opt/tcode/entrypoint.sh"]
CMD ["serve", "--browser-listen", "0.0.0.0:47420"]
