FROM rust:1.97.0-bookworm AS build
RUN apt-get update \
    && apt-get install -y --no-install-recommends cmake libsqlite3-dev pkg-config \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY xtask/ xtask/
# Keep debug assertions so Autumn selects the demo profile. Optimize the basin for Fly.
RUN CARGO_PROFILE_DEV_OPT_LEVEL=2 cargo build --locked -p watershed-station -p watershed-confluence \
    && strip target/debug/watershed-station target/debug/watershed-confluence

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl libsqlite3-0 socat \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/debug/watershed-station /src/target/debug/watershed-confluence /usr/local/bin/
WORKDIR /app
ENV AUTUMN_MANIFEST_DIR=/app \
    AUTUMN_SECURITY__TRUSTED_HOSTS__HOSTS=127.0.0.1,localhost \
    AUTUMN_SERVER__HOST=127.0.0.1 \
    AUTUMN_SERVER__PORT=3000 \
    WATERSHED_RUN_DIR=/data/basin
ENTRYPOINT ["/usr/local/bin/watershed-confluence"]
