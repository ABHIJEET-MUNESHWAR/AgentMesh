# ---- build stage -------------------------------------------------------------
FROM rust:1.89-slim AS builder

RUN apt-get update \
 && apt-get install -y --no-install-recommends pkg-config \
 && rm -rf /var/lib/apt/lists/*

WORKDIR /app

# Cache dependencies first.
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates ./crates
COPY migrations ./migrations

# Build the release binary with Postgres support.
RUN cargo build --release --locked -p agentmesh-node --features postgres \
 && strip target/release/agentmesh

# ---- runtime stage -----------------------------------------------------------
FROM debian:bookworm-slim AS runtime

RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 10001 --user-group --system --no-create-home agentmesh

COPY --from=builder /app/target/release/agentmesh /usr/local/bin/agentmesh

USER 10001
EXPOSE 8080

ENV AGENTMESH_HOST=0.0.0.0 \
    AGENTMESH_PORT=8080 \
    AGENTMESH_LOG_JSON=true \
    RUST_LOG=info,agentmesh=debug

ENTRYPOINT ["agentmesh"]
CMD ["serve"]
