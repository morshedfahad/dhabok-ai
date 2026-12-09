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
 && cp target/release/dhabok-api /dhabok-api \
 && cp "$(gcc -print-file-name=libgcc_s.so.1)" /libgcc_s.so.1

# The C library from Debian's current security update, unpacked with its
# package record so scanners see the version. Distroless rebuilds lag
# Debian's security fixes by days; this closes that gap (a no-op once they
# match: the candidate is never older than what distroless ships).
FROM debian:trixie-slim AS libc
WORKDIR /tmp/libc
RUN apt-get update \
 && apt-get install -y --no-install-recommends --reinstall --download-only libc6 \
 && mv /var/cache/apt/archives/libc6_*.deb . \
 && mkdir -p /out/var/lib/dpkg/status.d \
 && dpkg-deb -x libc6_*.deb /out \
 && dpkg-deb -f libc6_*.deb > /out/var/lib/dpkg/status.d/libc6 \
 && dpkg-deb -e libc6_*.deb control \
 && cp control/md5sums /out/var/lib/dpkg/status.d/libc6.md5sums \
 && rm -rf /var/lib/apt/lists/*

# Distroless without OpenSSL: no shell, no package manager, no TLS library
# (the API uses rustls, built in). Its only extra need, libgcc_s, is copied
# from the build stage. Runs as the "nonroot" user (65532).
FROM gcr.io/distroless/base-nossl-debian13:nonroot AS runtime
COPY --from=libc /out/ /
COPY --from=build /libgcc_s.so.1 /usr/lib/libgcc_s.so.1
COPY --from=build /dhabok-api /usr/local/bin/dhabok-api
USER nonroot:nonroot
EXPOSE 8080
ENV API_BIND_ADDR=0.0.0.0:8080 \
    LOG_FORMAT=json
HEALTHCHECK --interval=10s --timeout=4s --start-period=10s --retries=3 \
  CMD ["/usr/local/bin/dhabok-api", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/dhabok-api"]
CMD ["serve"]
