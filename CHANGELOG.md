# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

<!-- ANCHOR: entries -->
## [0.3.0] - 2026-12-08

### Added
- **OpenAPI 3.x import & direct spec mocking** (`molock import --openapi ... --output ...` and `openapi_specs` includes with `servers` base path extraction, `path_regex`, JSON Schema request validation, and `Prefer: code=...` response selection) (#79).
- **Asynchronous outbound webhook callbacks** (`callbacks`) with delay scheduling, MiniJinja templating, external `body_file` support, and W3C `traceparent`/`tracestate` OpenTelemetry propagation (#80).
- **Chaos fault injection & SSE streaming** (`empty_response`, `malformed_chunk`, `truncated_body`, `slow_drip`, plus incremental `text/event-stream` responses with `sse`) (#78).
- **Upstream reverse proxy & traffic recording** (`proxy` in `missing` or `all` mode, `--record <file>` YAML generator with automatic redaction of sensitive headers to `<REDACTED>`) (#77).
- **Admin request journal & state control API** (`GET/DELETE /__molock/requests`, `POST /__molock/requests/verify`, `POST /__molock/state/reset`) (#76).
- **External `body_file` & binary payloads** allowing static, binary, or templated payloads loaded from disk (#75).
- **Pre-compiled MiniJinja templates** for dynamic response bodies and headers (#74).
- **Pre-compiled conditional expression engine** for deterministic response selection (#73).
- **Namespaced admin API & dedicated `admin_port`** (`admin_prefix` defaulting to `/__molock`) (#71).
- **AppSec CI & local guardrails** integrating Uirapia SAST, Secrets, Reachable SCA, IaC/MCP scanning, and SARIF uploads (#65).

### Changed
- Replaced linear route matching with a **`matchit` radix-tree router** and migrated YAML parsing/serialization from `serde_yaml` to **`serde-saphyr`** (#72).
- Cached OpenTelemetry metric instruments, bounded route label cardinality, and ensured telemetry flush on graceful shutdown (#70).
- Switched Docker builds to native multi-arch CI runners with BuildKit caching on `debian:trixie-slim` (#67).
- Migrated local tooling, Compose stack, and documentation from `docker-compose` v1 to **`docker compose`** v2 CLI conventions.

### Fixed
- Wired `ArcSwap<RuleEngine>` into live `--hot-reload` updates while preserving `StateManager` counters across reloads (#69).
- Returned strict `404`/`400` status codes on rule lookup/validation failures and validated `schema_file` and regex patterns on config load (#68).
- Fixed `--no-default-features` (and `--no-default-features --features hot-reload`) compilation and feature-matrix tests when `otel` is disabled.
- Fixed the `mdbook-mermaid` release asset URL in `.github/workflows/docs.yml` (`v0.17.1` compatible with `mdbook` `0.5.4`).

## [0.2.2] - 2026-05-25

### Changed
- Automated `crates.io` publication in the release workflow and expanded crate documentation.

## [0.2.1] - 2026-05-23

### Fixed
- Added `--clobber` to release asset uploads so existing GitHub Releases can be updated cleanly (#44).

## [0.2.0] - 2026-05-21

### Added
- Helm chart deployment (`deployment/molock`) and OpenTelemetry Collector, Jaeger, Prometheus, and Grafana observability integration.

## [0.1.0] - 2026-02-21

### Added
- Initial release of Molock HTTP mock server with dynamic routing, stateful counters, delays, OpenTelemetry tracing/metrics, and SLSA Level 3 provenance workflows.

[0.3.0]: https://github.com/fike/molock/compare/v0.2.2...v0.3.0
[0.2.2]: https://github.com/fike/molock/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/fike/molock/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/fike/molock/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/fike/molock/releases/tag/v0.1.0
<!-- ANCHOR_END: entries -->
