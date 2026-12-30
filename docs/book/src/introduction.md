# Introduction

Molock is a high-performance HTTP mock server written in Rust with Actix-web, designed for CI/CD pipelines, contract testing, and chaos engineering. It combines YAML-based and OpenAPI-driven mocking with native OpenTelemetry traces, metrics, and structured logs.

## Core Pillars

Molock is built around three engineering principles:

- **High Throughput Routing**: Built on Actix-web and a `matchit` radix-tree router with pre-compiled MiniJinja templates and conditions. On lightweight health/user endpoints it reaches over `500k req/s` with `<10 MiB` RAM under concurrency (see [Benchmarking](https://github.com/fike/molock/blob/main/BENCHMARKING.md) for hardware and payload methodology).
- **Native Observability**: OpenTelemetry is integrated out of the box with OTLP traces, cached metrics, structured JSON logs, and W3C `traceparent` propagation across reverse proxies and async webhooks.
- **Supply Chain & Test Rigor**: Built with strict Test-Driven Development (TDD), `>80%` CI coverage enforcement, automated AppSec scanning, and [SLSA Level 3 provenance](releases.md) on release artifacts.

## Architecture

Incoming HTTP traffic splits between unshadowed internal admin endpoints (`/__molock/*`) and the mock rule pipeline (`matchit` routing, regex/JSON Schema matching, response templates, transport fault injection, SSE streaming, reverse proxy with `--record`, and asynchronous callbacks):

```mermaid
flowchart TD
    Client["HTTP Client"] --> Server["Actix-web HTTP Server"]
    Server -->|"/__molock/*"| Admin["Admin API & Request Journal"]
    Server -->|"Mock Traffic"| Router["matchit Radix Router"]
    Router --> Match{"Rule, Regex & Schema Match?"}
    Match -->|"Yes"| Exec["Response Executor"]
    Exec --> Mode{"Response Mode"}
    Mode -->|"Body / body_file"| Render["MiniJinja Template or Raw Bytes"]
    Mode -->|"sse"| SSE["SSE Stream"]
    Mode -->|"fault"| Fault["TCP/HTTP Fault Injection"]
    Render --> Resp["HTTP Response"]
    SSE --> Resp
    Fault --> Resp
    Exec -.->|"callbacks"| Hook["Async Webhook Dispatcher"]
    Match -->|"No + proxy enabled"| Proxy["Upstream Proxy & --record YAML"]
    Match -->|"No match"| NotFound["404 / 400 Error"]
    Proxy --> Resp
    Server -.->|"OTLP gRPC/HTTP"| OTel["OTel Collector / Jaeger / Prometheus"]
```
