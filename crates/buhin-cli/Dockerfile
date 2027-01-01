FROM rust:1.100.1-slim-bookworm AS builder

WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY assets ./assets
COPY crates ./crates

RUN cargo build --release --locked -p buhin-cli

FROM debian:bookworm-slim

RUN useradd --system --uid 10001 --create-home --home-dir /data buhin

COPY --from=builder /src/target/release/buhin /usr/local/bin/buhin

ENV BUHIN_HOME=/data
VOLUME ["/data"]
EXPOSE 7341

USER buhin
ENTRYPOINT ["buhin"]
CMD ["serve", "--help"]
