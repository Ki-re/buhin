FROM rust:1.100.1-slim-bookworm AS builder

WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates ./crates

RUN cargo build --release --locked -p buhin-server

FROM debian:bookworm-slim

RUN useradd --system --uid 10001 --create-home --home-dir /data buhin

COPY --from=builder /src/target/release/buhin-server /usr/local/bin/buhin-server

ENV BUHIN_SERVER_HOME=/data
VOLUME ["/data"]
EXPOSE 8780

USER buhin
CMD ["buhin-server", "serve", "--bind", "0.0.0.0:8780"]
