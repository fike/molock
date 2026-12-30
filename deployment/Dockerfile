# Build stage
FROM rust:1.100-trixie@sha256:d8efef4176c256ac3b3a94cb964ce570e37906df5a818b4e8a0993a886b5932f AS builder

# Install required system dependencies
RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config=1.8.1-4 \
    libssl-dev=3.5.10-1~deb13u1 \
    && rm -rf /var/lib/apt/lists/*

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
    && cargo build --release --features otel \
    && strip /app/target/release/molock

# Runtime stage
FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979

# Install runtime dependencies
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates=20250419+deb13u1 \
    curl=8.14.1-2+deb13u7 \
    && rm -rf /var/lib/apt/lists/*

# Create non-root user
RUN groupadd -r -g 1000 molock && useradd -r -u 1000 -g molock -m -d /app molock

# Create configuration directory
RUN mkdir -p /etc/molock/config && chown -R molock:molock /etc/molock

# Copy binary from builder
COPY --from=builder --chown=molock:molock /app/target/release/molock /usr/local/bin/molock

# Copy configuration
COPY --chown=molock:molock config /etc/molock/config

# Switch to non-root user
USER 1000:1000

# Health check
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
    CMD ["curl", "-f", "http://localhost:8080/__molock/health"]

# Expose port
EXPOSE 8080

# Set environment variables
ENV RUST_LOG=info
ENV MOLOCK_CONFIG_PATH=/etc/molock/config/molock-config.yaml

# Run the application
ENTRYPOINT ["molock"]
CMD ["--config", "/etc/molock/config/molock-config.yaml"]
