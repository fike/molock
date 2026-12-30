# Observability

Molock integrates OpenTelemetry traces, metrics, and structured JSON logs across incoming mock requests, upstream proxy calls, and asynchronous outbound webhook callbacks.

## Core Telemetry Signals

- **Traces**: Creates HTTP server spans following OpenTelemetry HTTP semantic conventions (`http.method`, `http.route`, `http.target`, `http.response.status_code`), plus `molock.fault.type` and `molock.sse.event_count`. Extracts and propagates W3C `traceparent` and `tracestate` headers across `proxy` and `callbacks`.
- **Metrics**: Cached OTLP metric instruments (`http.server.request.count`, `http.server.request.duration`, `http.server.request.errors`, `molock.fault.injections`, `molock.sse.events`, `molock.callbacks.total`) pushed via OTLP to the OTel Collector, which exposes Prometheus metrics on `:8889/metrics` (`deployment/prometheus.yml` scrapes `otel-collector:8889`). Molock's built-in `GET /__molock/metrics` endpoint currently returns a placeholder stub (`# Metrics endpoint - use OpenTelemetry metrics instead`; Prometheus exposition is tracked in [#88](https://github.com/fike/molock/issues/88)).
- **Logs**: Structured JSON logs correlated with active span context (`RUST_LOG`, `telemetry.log_level`, `telemetry.log_format`).

To compile Molock without OpenTelemetry dependencies, disable default features:

```bash
cargo build --no-default-features --features hot-reload
```

## Local Observability Stack

Start the bundled stack (`otel-collector`, `jaeger`, `prometheus`, and `grafana`) using Docker Compose v2:

```bash
docker compose -f deployment/docker-compose.yml up -d
```

| Service | Purpose | Address | Credentials |
| :--- | :--- | :--- | :--- |
| Molock | Mock HTTP server | `http://localhost:8080` | None |
| OTel Collector | OTLP receiver & Prometheus exporter (scraped by Prometheus on `:8889/metrics`) | `4317` (gRPC), `4318` (HTTP), `8889` (`/metrics`) | None |
| Jaeger | Distributed trace inspection | `http://localhost:16686` | None |
| Prometheus | Scraped metrics from OTel Collector `:8889` & PromQL | `http://localhost:9090` | None |
| Grafana | Pre-provisioned Molock dashboards | `http://localhost:3000` | `admin` / `admin` |

## Validating End-to-End Telemetry

Run the validation script against a running OTel Collector, Jaeger, and Prometheus stack (it sends traffic and asserts both Jaeger service discovery and Prometheus metric ingestion):

```bash
docker compose -f deployment/docker-compose.yml up -d otel-collector jaeger prometheus
./tests/validate_observability.sh
docker compose -f deployment/docker-compose.yml down
```
