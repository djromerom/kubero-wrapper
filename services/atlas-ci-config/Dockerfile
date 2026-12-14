ARG RUST_BUILDER=rust:1-bookworm
FROM ${RUST_BUILDER} AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src src
RUN cargo build --release --locked --bin atlas-ci-config

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 && rm -rf /var/lib/apt/lists/*
COPY --from=build /app/target/release/atlas-ci-config /usr/local/bin/atlas-ci-config
USER 65532:65532
EXPOSE 8081
ENTRYPOINT ["atlas-ci-config"]
