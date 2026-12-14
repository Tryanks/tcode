ARG BINARY_SOURCE=source

FROM --platform=$BUILDPLATFORM mcr.microsoft.com/dotnet/sdk:11.0 AS web
WORKDIR /src
COPY global.json ./
RUN dotnet workload install wasm-tools --skip-manifest-update
COPY . .
RUN dotnet publish src/Web -c Release -o /browser

# Link Fuju with the system compiler for the target architecture.
FROM mcr.microsoft.com/dotnet/sdk:11.0 AS source
WORKDIR /src
RUN apt-get update && apt-get install -y --no-install-recommends build-essential
COPY . .
COPY --from=web /browser /browser
RUN dotnet publish src/Tcode -c Release --self-contained true \
    -p:TcodeWebRoot=/browser/wwwroot -o /out

FROM scratch AS release
ARG TARGETARCH
COPY dist/${TARGETARCH}/Tcode/ /out/

FROM ${BINARY_SOURCE} AS binary

FROM node:24-trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        bash ca-certificates curl git libicu76 libssl3t64 libzstd1 openssh-client \
        procps ripgrep tini tzdata util-linux xz-utils zlib1g \
    && rm -rf /var/lib/apt/lists/* \
    && groupmod --new-name tcode node \
    && usermod --login tcode --home /data/home --shell /bin/bash node
ARG TARGETARCH
ENV HOME=/data/home \
    TCODE_DATA_DIR=/data/tcode \
    SHELL=/bin/bash \
    LANG=C.UTF-8 \
    NPM_CONFIG_PREFIX=/data/agents/${TARGETARCH}/npm \
    NPM_CONFIG_CACHE=/data/agents/npm-cache \
    PATH=/data/agents/bin:/data/bin:/data/agents/${TARGETARCH}/npm/bin:/opt/tcode:$PATH
# Preserve the same lookup order in login shells after /etc/profile resets PATH.
RUN --mount=type=bind,from=binary,source=/out,target=/publish \
    mkdir -p /opt/tcode /projects \
    && cp -a /publish/. /opt/tcode/ \
    && chown -R 0:0 /opt/tcode \
    && chmod -R a+rX,go-w /opt/tcode \
    && chmod 755 /opt/tcode/Tcode \
    && ln -s /opt/tcode/Tcode /usr/local/bin/tcode \
    && printf '%s\n' 'export PATH="/data/agents/bin:/data/bin:$NPM_CONFIG_PREFIX/bin:/opt/tcode:$PATH"' > /etc/profile.d/tcode.sh
LABEL org.opencontainers.image.title="Tcode" \
      org.opencontainers.image.description="Tcode host with native pairing and an integrated HTTPS browser client" \
      org.opencontainers.image.licenses="MIT"
VOLUME ["/data"]
EXPOSE 47420/tcp 47420/udp
HEALTHCHECK --interval=30s --timeout=10s --start-period=10m --start-interval=5s \
    CMD ["/opt/tcode/Tcode", "--container", "status"]
ENTRYPOINT ["/usr/bin/tini", "--", "/opt/tcode/Tcode", "--container"]
CMD ["serve", "--no-web", "--port", "47420"]
