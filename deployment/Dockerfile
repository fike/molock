# Build stage
FROM rust:1.101-trixie@sha256:5acc77a1b13f4770295cabb9bec92ad15fea1f773af2e468a26af954b2fb31be AS builder

WORKDIR /app

# Copy manifests and pre-compile dependencies for layer caching
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src benches \
    && echo "pub fn _dummy() {}" > src/lib.rs \
    && echo "fn main() {}" > src/main.rs \
    && echo "fn main() {}" > benches/matcher_bench.rs \
    && cargo build --release --features otel \
    && rm -rf src benches target/release/.fingerprint/molock-* target/release/deps/molock* target/release/deps/libmolock* target/release/molock

# Copy source code, configs, and tests, then build and strip binary
COPY src ./src
COPY benches ./benches
COPY config ./config
COPY tests ./tests
COPY integrations ./integrations
RUN touch src/lib.rs src/main.rs \
    && cargo build --release --features otel

# Runtime stage (distroless glibc + libgcc + ca-certificates, no shell/curl)
FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd

# Copy stripped binary and default configuration (world-readable for any non-root UID, e.g. 65532 or K8s 1000)
COPY --from=builder --chown=65532:65532 --chmod=0555 /app/target/release/molock /usr/local/bin/molock
COPY --chown=65532:65532 config /etc/molock/config

# Non-root distroless user (65532:65532)
USER 65532:65532

# Built-in health check (no curl or shell required)
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
    CMD ["/usr/local/bin/molock", "healthcheck"]

# Expose port
EXPOSE 8080

# Set environment variables
# Leave RUST_LOG unset so telemetry.log_level from YAML config is respected
ENV MOLOCK_CONFIG_PATH=/etc/molock/config/molock-config.yaml

# Run the application
ENTRYPOINT ["/usr/local/bin/molock"]
CMD ["--config", "/etc/molock/config/molock-config.yaml"]
