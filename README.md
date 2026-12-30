# Molock - High-Performance Mock Server

Molock is a production-ready mock server designed for high-throughput environments, CI/CD pipelines, and resilience testing. Built in Rust with Actix-web, it provides configurable and observable mock endpoints with native OpenTelemetry integration.

[![SLSA 3](https://img.shields.io/badge/SLSA-3-brightgreen)](https://slsa.dev/spec/v1.0/levels)
[![License](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](LICENSE)

- **Docs & User Guide:** [https://fike.github.io/molock/](https://fike.github.io/molock/)

## 🏛️ Core Pillars

Molock is built on three foundational pillars:

1. 🚀 **Extreme Performance**: Leveraging Rust and Actix-web for low-overhead hot paths and high concurrency (>10k req/s).
2. 🔭 **Native Observability**: OpenTelemetry is a first-class citizen, providing out-of-the-box traces, metrics, and logs.
3. 🛡️ **Rigorous Quality**: Developed using strict Test-Driven Development (TDD) with >=80% line coverage and SLSA Level 3 supply chain security.

## 🏗️ Architecture

Molock follows a modular architecture designed for speed and extensibility:

```mermaid
graph TD
    Client[HTTP Client] --> Server[Actix-web Server]
    Server --> Engine[Rule Engine]
    Engine --> Matcher{Request Matcher}
    Matcher -->|Match| Exec[Executor]
    Matcher -->|No Match| ProxyOr404[Proxy Fallback or 404]
    Exec --> Template[Template / SSE / Faults]
    Template --> Response[HTTP Response]
    Exec -.-> Callbacks[Async Callbacks]

    Server -.-> Telemetry[Tracing/Metrics/Logs]
    Telemetry -.-> Collector[OTel Collector]
```

## ✨ Features (`v0.3.x`)

- **High Performance**: Built on Actix-web and Tokio for speed and stability under high concurrency.
- **Dynamic Rules & Templating**: Match requests by Method, Path (`:id`, `*`), Headers/Query/Path regex, JSON Schema validation, and conditional expressions with MiniJinja templates and `body_file` fixtures.
- **OpenAPI 3.0 / 3.1 Import**: Generate Molock YAML via `molock import --openapi ... --output ...` or load specs directly at startup with `openapi_specs`.
- **Upstream Proxy & Traffic Recording**: Forward unmatched or all requests (`proxy:`) and record live traffic with `--record <path>` into redacted, offline-replayable YAML configs.
- **Failure, Latency & Transport Fault Injection**: Fixed/range delays, probability-based errors, and TCP/transport faults (`empty_response`, `malformed_chunk`, `truncated_body`, `slow_drip`).
- **Server-Sent Events (SSE) & Async Callbacks**: Stream SSE payloads (`sse:`) and dispatch delayed outbound webhook callbacks (`callbacks:`) with W3C `traceparent` propagation.
- **Stateful Logic & Admin API**: Per-client/header state counters, bounded Request Journal, CI call-count assertions (`/__molock/requests/verify`), state reset (`/__molock/state/reset`), custom `admin_prefix`, optional dedicated `admin_port`, and vendored Swagger UI (`/__molock/swagger-ui/`).
- **Hot Reload**: Automatic configuration reloading without server restart (`--hot-reload`).
- **Multi-architecture Docker & Helm Ready**: Multi-arch container images (`amd64` and `arm64`) and Helm chart (`deployment/molock`) for Kubernetes.

## 🚀 Quick Start

### Prerequisites

- Rust **1.85+** (latest stable toolchain, when building from source)
- Docker & Docker Compose v2 (optional, for container runs or the local observability stack)

### Installation

**Standalone binary installer (Linux `x86_64` & `aarch64`/`arm64`, SHA-256 verified):**

```bash
curl -fsSL https://raw.githubusercontent.com/fike/molock/main/install.sh | sh
```

*(On macOS or other platforms, use `cargo install molock` or the multi-arch Docker image below.)*

**Install via Cargo:**

```bash
cargo install molock
```

**Build from source:**

```bash
git clone https://github.com/fike/molock.git
cd molock

make build
make run
```

### Kubernetes Deployment (Helm)

If you have a Kubernetes cluster, you can deploy Molock using the provided Helm chart:

```bash
helm install my-molock ./deployment/molock
```

The chart uses `ghcr.io/fike/molock` by default. See [deployment/molock/README.md](deployment/molock/README.md) for chart parameters.

### Docker Usage

Run the official multi-architecture image (`linux/amd64` and `linux/arm64`) directly:

```bash
docker pull ghcr.io/fike/molock:latest
docker run --rm -p 8080:8080 ghcr.io/fike/molock:latest
```

To use your own configuration file without shadowing the rest of `/etc/molock/config`, mount a single file and pass `--config`:

```bash
docker run --rm -p 8080:8080 \
  -v "$(pwd)/molock.yaml:/etc/molock/molock.yaml:ro" \
  ghcr.io/fike/molock:latest --config /etc/molock/molock.yaml
```

### Immediate Usage

Test the built-in Admin API and default example configuration with `curl`:

```bash
# Built-in unshadowed Admin API health check
curl http://localhost:8080/__molock/health

# Example user-defined mock endpoints (from config/molock-config.yaml)
curl http://localhost:8080/health
curl http://localhost:8080/users/123
curl http://localhost:8080/users/unknown
```

Generate a configuration from an OpenAPI 3.x spec or record live upstream responses:

```bash
# Import an OpenAPI 3.0/3.1 spec into Molock YAML
molock import --openapi ./openapi.yaml --output ./molock.yaml

# Run with hot reload or record proxied traffic to a redacted replay YAML
molock --config ./molock.yaml --hot-reload
molock --config ./molock.yaml --record ./recorded.yaml
```

Verify recorded calls in CI tests via the Admin API:

```bash
curl -X POST http://localhost:8080/__molock/requests/verify \
  -H "Content-Type: application/json" \
  -d '{"method":"GET","path":"/users/123","exact":1}'
```

## ⚙️ Configuration

Molock uses YAML for configuration. A minimal valid example:

```yaml
server:
  port: 8080
  workers: 4
  admin_prefix: "/__molock"

telemetry:
  enabled: false

endpoints:
  - name: "Get User"
    method: GET
    path: "/users/:id"
    responses:
      - status: 200
        delay: 50ms
        body: '{"id": "{{id}}", "name": "John Doe"}'
        headers:
          Content-Type: application/json
      - status: 404
        condition: "id == 'unknown'"
        body: '{"error": "not found"}'
        headers:
          Content-Type: application/json
```

See [config/molock-config.yaml](config/molock-config.yaml) for a comprehensive reference covering templating, stateful logic, SSE, fault injection, callbacks, `openapi_specs`, upstream proxy, and OpenTelemetry settings.

## 🔭 Observability

Molock integrates deeply with the OpenTelemetry ecosystem:

- **Traces**: Full request lifecycle spans exported via OTLP (gRPC or HTTP/protobuf).
- **Metrics**: OpenTelemetry metrics exported to OTLP/Prometheus for throughput, latency, error rates, faults, and SSE events.
- **Logs**: Structured JSON or pretty logging with trace context correlation.

### Local Monitoring Stack

Start the provided stack to visualize performance:

```bash
docker compose -f deployment/docker-compose.yml up -d
```

- **Jaeger**: [http://localhost:16686](http://localhost:16686)
- **Prometheus**: [http://localhost:9090](http://localhost:9090)
- **Grafana**: [http://localhost:3000](http://localhost:3000) (Includes pre-built Molock dashboards)

## 📊 Performance Benchmark

Apples-to-apples Docker comparison (`--network=host --cpus=4 --memory=2g`, HTTP/1.1 keep-alive, `c=100`, `GET /users/123`, `0` errors / `0` reconnects):

| Server (Stack / Version) | Req/sec (`c=100`) | P99 Latency | Post-Load RAM | Image Size | Cold-Start |
| :--- | ---: | ---: | ---: | ---: | ---: |
| **Molock** (`journal=0`, Rust distroless) | **516,497** | **0.279ms** | **8.0 MiB** | 73.3 MiB | 137.7ms* |
| **Molock** (`journal=1000`, default) | **432,620** | **0.415ms** | **9.4 MiB** | 73.3 MiB | **129.2ms** |
| MockServer (`latest`, Java ZGC) | 331,383 | 0.551ms | 1016.0 MiB | 478.6 MiB | 700ms |
| Hoverfly (`v1.12.18`, Go) | 202,674 | 2.603ms | 22.6 MiB | **41.6 MiB** | 165ms |
| WireMock (`3.13.3`, Java) | 53,270 | 78.000ms | 522.8 MiB | 442.8 MiB | 640ms |
| Stoplight Prism (`5.15.10`, Node)** | 14,427 | 7.893ms | 145.0 MiB | 273.4 MiB | 865ms |
| Mockoon CLI (`9.12.0`, Node) | 2,743 | 73.702ms | 625.9 MiB | 455.3 MiB | 612ms |

*\*Native `molock` process startup is ~7.5 ms median; Docker cold-start is dominated by container spawn overhead (`~130–180 ms`, with occasional daemon jitter up to `~360 ms`).*
*\*\*Prism `5.15.10` crashes with its default multiprocess mode on Node; benchmarked with `--multiprocess=false`.*

```mermaid
xychart-beta
    title "Throughput (c=100, GET /users/123, req/s)"
    x-axis ["Molock j=0", "Molock j=1000", "MockServer", "Hoverfly", "WireMock", "Prism", "Mockoon"]
    y-axis "req/s" 0 --> 550000
    bar [516497, 432620, 331383, 202674, 53270, 14427, 2743]
```

```mermaid
xychart-beta
    title "Post-Load Memory Footprint (MiB, lower is better)"
    x-axis ["Molock j=0", "Molock j=1000", "Hoverfly", "Prism", "WireMock", "Mockoon", "MockServer"]
    y-axis "MiB" 0 --> 1100
    bar [8.0, 9.4, 22.6, 145.0, 522.8, 625.9, 1016.0]
```

For full methodology, `c=32` / `c=100` tables, `p99`, image size & efficiency charts, internal 4-profile breakdown, and Criterion microbenchmarks, see [BENCHMARKING.md](BENCHMARKING.md).

## 🛠️ Development

### Building and Testing

```bash
make build          # Build release binary
make test           # Run unit and integration tests
make test-coverage  # Generate coverage report (requires cargo-llvm-cov)
make lint           # Run clippy checks
```

### Contributing

We follow strict TDD principles. Please read [CONTRIBUTING.md](CONTRIBUTING.md) for our workflow, quality standards, and branch protocol.

### Technical Documentation

- **ADRs**: See [docs/adr/](docs/adr/) for architectural decisions.
- **API Docs**: API documentation is available on [docs.rs/molock](https://docs.rs/molock).
- **User Guide**: Detailed documentation and tutorials are available at [https://fike.github.io/molock/](https://fike.github.io/molock/).

## ⚖️ License

Molock is licensed under the Apache License, Version 2.0. See [LICENSE](LICENSE) for details.

---
*Molock Team - 2026*
