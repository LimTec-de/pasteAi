FROM rust:1.100.1-trixie AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src/ src/
RUN cargo test --release --locked && cargo build --release --locked

FROM debian:13.8-slim
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build /app/target/release/pasteai-server /usr/local/bin/pasteai-server
USER 65532:65532
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/pasteai-server"]
