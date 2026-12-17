# syntax=docker/dockerfile:1

# Pinned by digest, with the tag beside it. The pin is moved by hand, with a release.
FROM rust:1-alpine@sha256:18f976945a72e7862f00f6aa3b3c96e4abb0db4316dbb098498b0eb1b936c915 AS build
# Node and npm build the web UI here and go no further: the image below has neither.
RUN apk add --no-cache musl-dev nodejs npm
WORKDIR /src

# What the web UI is built with, as package-lock.json pins it.
COPY ui/package.json ui/package-lock.json ui/.npmrc ./ui/
RUN --mount=type=cache,target=/root/.npm,id=finstats-npm npm --prefix ui ci --no-audit --no-fund

# Dependencies first, so editing finstats itself doesn't rebuild the world. The two cache mounts make
# even that incremental between builds on one machine: the crates, FinUI's and FinMotion's repositories and the target directory
# survive, so a changed source file recompiles finstats and relinks instead of building everything
# again, which takes minutes off every local rebuild and every run of the QA image check. They are BuildKit
# caches and change nothing about the image: the binary is copied out of the cache onto a real layer,
# and a builder without them (a cold CI runner) simply builds as before.
COPY Cargo.toml Cargo.lock ./
RUN --mount=type=cache,target=/usr/local/cargo/registry,id=finstats-registry \
    --mount=type=cache,target=/usr/local/cargo/git,id=finstats-git \
    --mount=type=cache,target=/src/target,id=finstats-target \
    mkdir -p src web && echo 'fn main() {}' > src/main.rs \
    && cargo build --release --locked \
    && rm -rf src target/release/deps/finstats-* target/release/finstats

COPY src ./src
COPY build.rs ./
COPY web ./web
COPY ui ./ui
# The typeface the shareable cards are drawn in (the web UI's own is woff2, which the renderer cannot read).
COPY fonts ./fonts
# Compiled into the binary: the in-app patch notes, and the licences: finstats' own and
# the notice generated for every crate it is built on.
COPY CHANGELOG.md LICENSE THIRD-PARTY.json ./
# The Patch notes in every other language, compiled in beside CHANGELOG.md.
COPY changelog ./changelog
# The web UI first, with FinUI and FinMotion from where the step above had cargo put them: the binary holds it.
RUN --mount=type=cache,target=/usr/local/cargo/registry,id=finstats-registry \
    --mount=type=cache,target=/usr/local/cargo/git,id=finstats-git \
    npm --prefix ui run build
# The copied sources are older than the dependency step's placeholder `main.rs`, so on a warm target cache cargo could
# take the placeholder for up to date: `touch` makes finstats itself build, and the version check refuses an image
# whose binary is not this finstats.
RUN --mount=type=cache,target=/usr/local/cargo/registry,id=finstats-registry \
    --mount=type=cache,target=/usr/local/cargo/git,id=finstats-git \
    --mount=type=cache,target=/src/target,id=finstats-target \
    touch src/main.rs && cargo build --release --locked && cp target/release/finstats /finstats \
    && /finstats --version | grep -qx "FinStats $(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"

FROM alpine:3.24@sha256:f59abe656b692d901e184be3445e084786602108599d2a51d229c0f5a48c71bf AS image
# Ties the published image to its source; the release workflow adds version, revision and date.
LABEL org.opencontainers.image.title="finstats" \
      org.opencontainers.image.description="Lightweight playback statistics for Jellyfin" \
      org.opencontainers.image.source="https://github.com/finstats/finstats" \
      org.opencontainers.image.licenses="GPL-3.0-only"
# ca-certificates: the certificate authorities FinStats trusts when it reaches Jellyfin, a service or a destination.
# tzdata: "plays per day" and the hour-of-day heatmap follow the TZ variable.
# su-exec: the entrypoint drops from root to the finstats user with it.
# apk upgrade: Alpine fixes a CVE in its repositories before a new base image carries it (zlib 1.4-r0 against
# CVE-2026-4738, while alpine:3.22.8 still shipped 1.3.2-r1), so the image takes every fix there is when it is built.
RUN apk upgrade --no-cache \
    && apk add --no-cache ca-certificates tzdata su-exec \
    && addgroup -g 1000 finstats && adduser -D -u 1000 -G finstats finstats \
    && mkdir /data && chown finstats:finstats /data
COPY --from=build /finstats /usr/local/bin/finstats
COPY docker-entrypoint.sh /usr/local/bin/docker-entrypoint.sh

# No USER line on purpose: the entrypoint starts as root only to make /data writable (Docker creates a
# missing bind-mount folder as root), then runs finstats as PUID:PGID, 1000:1000 unless told otherwise.
ENV FINSTATS_DATA_DIR=/data \
    FINSTATS_BIND=0.0.0.0:8080
VOLUME /data
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s \
    CMD wget -qO /dev/null http://127.0.0.1:8080/api/status || exit 1
ENTRYPOINT ["docker-entrypoint.sh"]
