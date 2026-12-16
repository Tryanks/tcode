ARG BINARY_SOURCE=source
FROM --platform=$BUILDPLATFORM mcr.microsoft.com/dotnet/sdk:11.0 AS source
WORKDIR /src
COPY . .
ARG TARGETARCH
RUN dotnet publish src/Traverse -c Release -a "$TARGETARCH" --self-contained true -o /out

FROM scratch AS release
ARG TARGETARCH
COPY dist/${TARGETARCH}/Traverse/ /out/

FROM ${BINARY_SOURCE} AS binary

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl libicu76 libssl3t64 zlib1g \
    && rm -rf /var/lib/apt/lists/* \
    && install -o nobody -g nogroup -d /var/lib/tcode-traverse
LABEL org.opencontainers.image.title="tcode-traverse" \
      org.opencontainers.image.description="Tcode Traverse instance with relay, pkarr store and manifest" \
      org.opencontainers.image.licenses="MIT"
RUN --mount=type=bind,from=binary,source=/out,target=/publish \
    mkdir -p /opt/traverse \
    && cp -a /publish/. /opt/traverse/ \
    && chown -R 0:0 /opt/traverse \
    && chmod -R a+rX,go-w /opt/traverse \
    && chmod 755 /opt/traverse/tcode-traverse /opt/traverse/iroh-relay
USER nobody
VOLUME ["/var/lib/tcode-traverse"]
EXPOSE 80/tcp 443/tcp 7842/udp
ENTRYPOINT ["/opt/traverse/tcode-traverse"]
CMD ["--config", "/etc/tcode-traverse/traverse.toml"]
