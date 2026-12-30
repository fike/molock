# Getting Started

Run Molock in under a minute with Docker, Cargo, or pre-built SLSA-verified binaries, or compile from source for local development.

## Run with Docker (Zero Config)

The official multi-arch **distroless** image (`linux/amd64`, `linux/arm64`, `~73 MiB`, non-root `65532:65532`, no shell or `curl`) bundles default mock routes so you can test immediately:

```bash
docker run --rm -p 8080:8080 ghcr.io/fike/molock:0.4.0
```

To use your own configuration file without shadowing the rest of `/etc/molock/config`, mount a single file and pass `--config`:

```bash
docker run --rm -p 8080:8080 \
  -v "$(pwd)/molock.yaml:/etc/molock/molock.yaml:ro" \
  ghcr.io/fike/molock:0.4.0 --config /etc/molock/molock.yaml
```

## Install with Cargo or Binary Release

Install the latest release from [crates.io](https://crates.io/crates/molock):

```bash
cargo install molock --version 0.4.0
```

Pre-built Linux `x86_64` and `aarch64` (`arm64`) binaries with SLSA Level 3 provenance are available via `install.sh` and attached on [Release Notes](../reference/releases.md).

## Quickstart with OpenAPI & Hot Reload

Generate a runnable Molock configuration directly from an OpenAPI 3.0 or 3.1 specification:

```bash
molock import --openapi ./openapi.yaml --output ./molock.yaml
molock --config ./molock.yaml --hot-reload
```

You can also record live upstream API responses into a redacted replay configuration:

```bash
molock --config ./molock.yaml --record ./recorded.yaml
```

## Verify the Server Is Running

Always distinguish between Molock's built-in admin routes (`/__molock/*`) and your configured mock routes:

```bash
# Built-in unshadowed health check (Admin API)
curl http://localhost:8080/__molock/health

# Native container-friendly probe (no curl or shell needed inside distroless)
molock healthcheck --url http://127.0.0.1:8080/__molock/health --timeout-ms 2000

# Example user-defined mock endpoints from config/molock-config.yaml
curl http://localhost:8080/health
curl http://localhost:8080/users/123
curl -i http://localhost:8080/users/unknown
```

See [Admin API & Test Assertions](../how-to/admin-api.md) for `/__molock/requests/verify`, `/__molock/state/reset`, and Swagger UI.

## Kubernetes Deployment (Helm)

Deploy Molock with the Helm chart located in `deployment/molock`:

```bash
helm install my-molock ./deployment/molock
```

Read the [Helm Chart README](https://github.com/fike/molock/blob/main/deployment/molock/README.md) on GitHub for chart values and Kubernetes observability wiring.

## Build from Source (Contributors)

Requires the latest **stable Rust toolchain**, plus **Docker & Docker Compose v2** if you plan to run the observability stack:

```bash
git clone https://github.com/fike/molock.git
cd molock

cargo build --release
cargo test --all-features -- --test-threads=1
cargo run --features otel -- --config config/molock-config.yaml
```
