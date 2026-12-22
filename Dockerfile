# syntax=docker/dockerfile:1.10
#
# VOLT Server container image.
#   docker build -t volt .
#   docker run -p 7070:7070 -v volt-data:/data -v /path/to/media:/media:ro volt
#
# The optional SMG registration secret and TMDB key are passed as BuildKit secrets so
# they never land in an image layer:
#   docker build --secret id=smg_secret,env=VOLT_SMG_REGISTRATION_SECRET \
#     --secret id=tmdb_key,env=VOLT_TMDB_API_KEY .

ARG DEBIAN_RELEASE=trixie

# ---------------------------------------------------------------------------
# Web bundles (player + admin). Architecture independent, so it always runs on
# the build host instead of under emulation.
FROM --platform=$BUILDPLATFORM rust:1-${DEBIAN_RELEASE} AS web
COPY --from=node:22-trixie-slim /usr/local/bin/node /usr/local/bin/node
COPY --from=node:22-trixie-slim /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -s /usr/local/lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
 && ln -s /usr/local/lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx
WORKDIR /src
COPY rust-toolchain.toml ./
# rust-toolchain.toml pins the compiler and the wasm32 target.
RUN rustup toolchain install
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    cargo install wasm-pack --version 0.15.1 --locked
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,id=volt-web-target \
    cargo xtask web build \
 && mkdir /licenses \
 && cp resources/web/THIRD-PARTY-NOTICES.txt /licenses/ \
 && find . -maxdepth 1 -name 'LICENSE*' -exec cp {} /licenses/ \;

# ---------------------------------------------------------------------------
# Server binary, built natively for the target architecture.
FROM rust:1-${DEBIAN_RELEASE} AS server
RUN apt-get update \
 && apt-get install -y --no-install-recommends clang cmake \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY rust-toolchain.toml ./
RUN rustup toolchain install
COPY . .
# The version shown to users and compared by the update check. Empty uses Cargo.toml.
ARG VOLT_RELEASE_VERSION=
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,id=volt-server-target \
    --mount=type=secret,id=smg_secret,env=VOLT_SMG_REGISTRATION_SECRET \
    --mount=type=secret,id=tmdb_key,env=VOLT_TMDB_API_KEY \
    VOLT_RELEASE_VERSION="$VOLT_RELEASE_VERSION" cargo build --release --locked --package volt \
 && install -D -m 0755 target/release/volt /out/volt

# ---------------------------------------------------------------------------
# Pinned, checksum-verified Meilisearch for the target architecture.
FROM python:3-slim-${DEBIAN_RELEASE} AS meilisearch
ARG TARGETARCH
WORKDIR /src
COPY tools/fetch-meilisearch.py tools/
COPY tools/meilisearch/pin.json tools/meilisearch/
RUN case "$TARGETARCH" in \
      amd64) key=linux-x86_64 ;; \
      arm64) key=linux-aarch64 ;; \
      *) echo "Unsupported architecture: $TARGETARCH" >&2; exit 1 ;; \
    esac \
 && python -I tools/fetch-meilisearch.py "$key" /out/tools/meilisearch

# ---------------------------------------------------------------------------
FROM debian:${DEBIAN_RELEASE}-slim AS runtime
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates ffmpeg python3 tini tzdata \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --system --gid 10001 volt \
 && useradd --system --uid 10001 --gid volt --home-dir /data --no-create-home volt \
 && mkdir -p /data /media \
 && chown volt:volt /data

WORKDIR /app
COPY --from=server /out/volt /app/volt
COPY --from=meilisearch /out/tools /app/tools
COPY --from=web /src/resources/web /app/resources/web
COPY --from=web /licenses /app/licenses
COPY resources/media-fixtures /app/resources/media-fixtures

# Metadata uses the same SMG endpoint as the Windows server; set it empty to disable.
ENV VOLT_SMG_BASE_URL=https://smg.scryer.media/ \
    VOLT_DATABASE_PATH=/data/volt.sqlite3 \
    VOLT_SEARCH_DATA_DIR=/data/search/meili \
    VOLT_PLAYBACK_HLS_ROOT_DIR=/data/playback/hls \
    VOLT_SUBTITLE_ARTIFACTS_DIR=/data/artifacts/subtitles \
    VOLT_TRICKPLAY_ARTIFACTS_DIR=/data/artifacts/trickplay \
    VOLT_WEB_ASSET_DIR=/app/resources/web \
    VOLT_MEDIA_FIXTURE_DIR=/app/resources/media-fixtures \
    VOLT_MEDIA_FFMPEG_PATH=/usr/bin/ffmpeg \
    VOLT_MEDIA_FFPROBE_PATH=/usr/bin/ffprobe \
    VOLT_PLUGIN_PYTHON=/usr/bin/python3 \
    VOLT_PACKAGE_KIND=docker

USER volt
VOLUME ["/data"]
EXPOSE 7070
HEALTHCHECK --interval=30s --timeout=5s --start-period=30s --retries=3 \
  CMD ["python3", "-c", "import urllib.request; urllib.request.urlopen('http://127.0.0.1:7070/player/', timeout=4)"]
ENTRYPOINT ["/usr/bin/tini", "--", "/app/volt"]
CMD ["serve", "--listen", "0.0.0.0:7070"]

LABEL org.opencontainers.image.title="VOLT Server" \
      org.opencontainers.image.description="Stream your own movies, TV shows and music at home." \
      org.opencontainers.image.source="https://github.com/VOLT-Media/VOLT-Media-Player" \
      org.opencontainers.image.licenses="MIT OR Apache-2.0"
