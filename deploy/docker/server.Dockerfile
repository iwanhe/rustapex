# syntax=docker/dockerfile:1.7
# RustAPEX server image: one static-ish binary (`rustapex`) on a distroless base.
# Build context: repository root.

FROM rust:1.100-bookworm AS build
WORKDIR /src
COPY rust-toolchain.toml Cargo.toml Cargo.lock ./
COPY crates crates
COPY migrations migrations
COPY schema schema
COPY examples examples
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p rustapex-cli \
 && cp target/release/rustapex /usr/local/bin/rustapex \
 && mkdir -p /out/var/lib/rustapex/files

FROM gcr.io/distroless/cc-debian12:nonroot
LABEL org.opencontainers.image.title="rustapex" \
      org.opencontainers.image.description="RustAPEX runtime server and CLI" \
      org.opencontainers.image.source="https://github.com/iwanhe/rustapex" \
      org.opencontainers.image.licenses="Apache-2.0"
COPY --from=build /usr/local/bin/rustapex /usr/local/bin/rustapex
COPY examples /opt/rustapex/examples
# Uploaded files with the default local storage (E06-015); mount a volume here, or use S3.
COPY --from=build --chown=65532:65532 /out/var/lib/rustapex /var/lib/rustapex
ENV RUSTAPEX_BIND=0.0.0.0:8080 \
    RUSTAPEX_LOG_FORMAT=json \
    RUSTAPEX_STORAGE_PATH=/var/lib/rustapex/files
EXPOSE 8080
USER nonroot
HEALTHCHECK --interval=10s --timeout=3s --start-period=10s --retries=5 \
  CMD ["/usr/local/bin/rustapex", "doctor", "--url", "http://127.0.0.1:8080", "--health-only"]
ENTRYPOINT ["/usr/local/bin/rustapex"]
CMD ["server", "--migrate"]
