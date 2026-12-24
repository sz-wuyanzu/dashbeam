# Multi-stage build for lightweight headless DashBeam NAS receiver server.
# Build from repository root:
#   docker build -f infra/nas/Dockerfile -t dashbeam-server:local .

FROM rust:1.91-bookworm AS builder

WORKDIR /src

# Copy only the engine workspace so frontend/src-tauri changes don't bust cache.
COPY engine /src/engine

WORKDIR /src/engine
RUN cargo build --locked --release -p dashbeam-server --bin dashbeam-server

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir -p /data /data/inbox

COPY --from=builder /src/engine/target/release/dashbeam-server /usr/local/bin/dashbeam-server

ENV DASHBEAM_DATA_DIR=/data \
    DASHBEAM_INBOX_DIR=/data/inbox \
    DASHBEAM_HTTP_BIND=0.0.0.0 \
    DASHBEAM_HTTP_PORT=8080 \
    DASHBEAM_DISCOVERABILITY=paired \
    RUST_LOG=info

VOLUME ["/data"]
EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
    CMD curl -fsS http://127.0.0.1:${DASHBEAM_HTTP_PORT:-8080}/healthz || exit 1

ENTRYPOINT ["/usr/local/bin/dashbeam-server"]
