# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed
- Expanded project governance (`GOVERNANCE.md`), full Contributor Covenant v2.1 (`CODE_OF_CONDUCT.md`), community support policy (`SUPPORT.md`), release runbook (`RELEASING.md`), citation metadata (`CITATION.cff`), Architecture Decision Records (`docs/adr/0002`–`0004`), and CI/release supply-chain gates (DCO, SPDX, SBOMs, OIDC trusted publishing readiness).

<!-- ANCHOR: entries -->
## 0.3.0 - 2026-12-08

Diff: [Compare v0.2.2...v0.3.0][0.3.0]

### Added
- **OpenAPI 3.x import & direct spec mocking**: added `molock import --openapi ... --output ...` and `openapi_specs` includes with `servers` base path extraction, `path_regex`, JSON Schema request validation, and `Prefer: code=...` response selection (#79).
- **Asynchronous outbound webhook callbacks**: added `callbacks` with delay scheduling, MiniJinja templating, external `body_file` support, and W3C `traceparent`/`tracestate` OpenTelemetry propagation (#80).
- **Chaos fault injection & SSE streaming**: added `empty_response`, `malformed_chunk`, `truncated_body`, and `slow_drip` fault modes, plus incremental `text/event-stream` responses with `sse` (#78).
- **Upstream reverse proxy & traffic recording**: added `proxy` in `missing` or `all` mode and `--record <file>` YAML generator with automatic redaction of sensitive headers to `<REDACTED>` (#77).
- **Admin request journal & state control API**: added `GET/DELETE /__molock/requests`, `POST /__molock/requests/verify`, and `POST /__molock/state/reset` (#76).
- **External `body_file` & binary payloads**: added support for serving static, binary, or templated payloads loaded from disk (#75).
- **Pre-compiled MiniJinja templates**: added template rendering for dynamic response bodies and headers (#74).
- **Pre-compiled conditional expression engine**: added deterministic condition evaluation for response selection (#73).
- **Namespaced admin API & dedicated `admin_port`**: added configurable `admin_prefix` (default `/__molock`) and optional isolated admin listener (#71).
- **AppSec CI & local guardrails**: integrated Uirapia SAST, Secrets, Reachable SCA, IaC/MCP scanning, and SARIF uploads (#65).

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

## 0.2.2 - 2026-05-25

Diff: [Compare v0.2.1...v0.2.2][0.2.2]

### Changed
- Automated `crates.io` publication in the release workflow and expanded crate documentation.

## 0.2.1 - 2026-05-23

Diff: [Compare v0.2.0...v0.2.1][0.2.1]

### Fixed
- Added `--clobber` to release asset uploads so existing GitHub Releases can be updated cleanly (#44).

## 0.2.0 - 2026-05-21

Diff: [Compare v0.1.0...v0.2.0][0.2.0]

### Added
- Helm chart deployment (`deployment/molock`) and OpenTelemetry Collector, Jaeger, Prometheus, and Grafana observability integration.

## 0.1.0 - 2026-02-21

Release: [GitHub Release v0.1.0][0.1.0]

### Added
- Initial release of Molock HTTP mock server with dynamic routing, stateful counters, delays, OpenTelemetry tracing/metrics, and SLSA Level 3 provenance workflows.

[0.3.0]: https://github.com/fike/molock/compare/v0.2.2...v0.3.0
[0.2.2]: https://github.com/fike/molock/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/fike/molock/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/fike/molock/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/fike/molock/releases/tag/v0.1.0
<!-- ANCHOR_END: entries -->

[Unreleased]: https://github.com/fike/molock/compare/v0.3.0...HEAD
