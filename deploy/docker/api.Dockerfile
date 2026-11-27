# syntax=docker/dockerfile:1.7
# Dhabok AI API image: multi-stage build, distroless non-root runtime.
# Build from the repository root:
#   docker build -f deploy/docker/api.Dockerfile -t dhabok-api .

FROM rust:1.100.0-slim-trixie AS build
WORKDIR /src

COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY apps/api apps/api
COPY crates crates
COPY migrations migrations

# BuildKit cache mounts keep the registry and compiled dependencies between builds.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p dhabok-api \
 && cp target/release/dhabok-api /dhabok-api

# Distroless: no shell, no package manager. Runs as the "nonroot" user (65532).
FROM gcr.io/distroless/cc-debian13:nonroot AS runtime
COPY --from=build /dhabok-api /usr/local/bin/dhabok-api
USER nonroot:nonroot
EXPOSE 8080
ENV API_BIND_ADDR=0.0.0.0:8080 \
    LOG_FORMAT=json
HEALTHCHECK --interval=10s --timeout=4s --start-period=10s --retries=3 \
  CMD ["/usr/local/bin/dhabok-api", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/dhabok-api"]
CMD ["serve"]
