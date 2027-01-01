FROM rust:1.100.1-slim-bookworm AS builder

WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY assets ./assets
COPY crates ./crates

RUN cargo build --release --locked -p buhin-cli

FROM debian:bookworm-slim

# Registries are reached over https with the certificates of the system.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

RUN useradd --system --uid 10001 --create-home --home-dir /data buhin

COPY --from=builder /src/target/release/buhin /usr/local/bin/buhin

ENV BUHIN_HOME=/data
VOLUME ["/data"]
EXPOSE 7341

USER buhin
# The signal that `buhin serve` finishes its requests on.
STOPSIGNAL SIGINT
ENTRYPOINT ["buhin"]
CMD ["serve", "--help"]
