# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

<!-- ANCHOR: entries -->
## 0.4.1 - 2026-12-30

Diff: [Compare v0.4.0...v0.4.1][0.4.1]

### Added
- **Technical Dossier landing page & Diátaxis documentation portal (`site/`, `docs/`)**: replaced the standalone `docs/book/` landing experience with a unified static portal featuring self-hosted OFL WOFF2 fonts, synchronized light/dark themes, native `<dialog>` zoom lightbox, accessible responsive navigation/tabs/tables, legacy URL redirects, and updated Diátaxis guides (#168, #93).

### Fixed
- **GitHub Immutable Releases workflow compatibility**: refactored `.github/workflows/release.yml` (`build` → `prepare-release` → `provenance` with `upload-assets: false` → `publish-release` draft-upload-publish with `sha256sum -c` → `publish-crate` with `--locked`), resolving the `HTTP 422: Cannot upload assets to an immutable release` failure that blocked `v0.4.0` release asset uploads and `crates.io` publication (#172).
- **WCAG 2.1/2.2 AA accessibility & Mermaid theme fixes**: fixed tab ARIA roles and arrow-key navigation, `320px`/`390px` mobile reflow, focusable scrollable code blocks, dark-mode Mermaid and syntax-highlighting contrast, touch targets, mobile popover `aria-expanded` sync, landmarks, `404.html` metadata, and `mermaid-init.js` null-listener errors (#170).

## 0.4.0 - 2026-12-30

Diff: [Compare v0.3.0...v0.4.0][0.4.0]

### Added
- **Native MCP server (`molock mcp` / `/__molock/mcp`)**: added a zero-dependency JSON-RPC 2.0 Model Context Protocol server over stdio NDJSON and Streamable HTTP/SSE exposing 8 bounded tools (`molock_validate_config`, `molock_import_openapi`, `molock_list_endpoints`, `molock_query_requests`, `molock_verify_requests`, `molock_reset_state`, `molock_upsert_stub`, `molock_delete_stub`) with `CWE-22` path guards, `<REDACTED>` sensitive header redaction, and `256 KiB` output caps (#148, #92, ADR `0006`).
- **Distributable Agent Pack (`molock init --agents`)**: bundled Apache-2.0 skills (`molock-openapi-mock`, `molock-chaos-and-sse`, `molock-verify-traffic`, `molock-record-replay`) and `molock-mock-architect` subagent in `integrations/agent-pack/` with idempotent `.mcp.json` / `.agents/mcp_config.json` merging (#149, #92).
- **Dynamic runtime stub CRUD API**: added `POST`/`PUT`/`DELETE /__molock/endpoints` backed by lock-free `ArcSwap<RuleEngine>` layering that survives `--hot-reload` (#143, #89, ADR `0005`).
- **Session isolation & deterministic chaos seed**: added `X-Molock-Session` scoping for `RequestJournal` and `StateManager` counters, plus `--seed <u64>` PRNG seeding for reproducible probabilistic faults, delays, and random templates (#146, #89).
- **Native CORS support**: added optional `server.cors` configuration handling preflight `OPTIONS` requests and response headers without blocking custom non-preflight `OPTIONS` routes (#145, #89).
- **CLI diagnostics & editor schema**: added `molock validate` (`text`/`json` dry-run CI gate), `molock routes` (compiled precedence table/JSON), and `molock schema` (Draft 2020-12 JSON Schema export) (#126).
- **Native container `healthcheck` subcommand**: added `molock healthcheck [--url <URL>] [--timeout-ms <MS>]` reusing `reqwest` with `http`/`https` validation and redirects disabled (#164).
- **Native Linux `aarch64` (`arm64`) release tarballs**: extended `.github/workflows/release.yml` and `install.sh` to build, verify, and publish both `x86_64` and `aarch64` binaries with combined `SHA256SUMS`, Cosign Rekor v2 failover, and multi-subject SLSA Level 3 provenance (#147, #89).
- **Multi-agent harness sync & Uirapia `v0.4.0` pack**: added pure-Bash `scripts/sync-agents.sh` (`--check` CI gate) projecting `AGENTS.md` and `.agents/` across `.claude/`, `.cursor/`, `.vscode/mcp.json`, and `.github/`, and upgraded the local Uirapia AppSec skills pack to `v0.4.0` (#150, #92).
- **Open-source governance & security documentation**: added `GOVERNANCE.md`, full Contributor Covenant v2.1 `CODE_OF_CONDUCT.md`, `SUPPORT.md`, `RELEASING.md`, `CITATION.cff`, STRIDE threat model, Security Assurance Case, RFC 9116 `security.txt`, ADRs `0002`–`0006`, DCO/SPDX checks, and CycloneDX/SPDX release SBOMs (#94, #105, #110).

### Changed
- **Distroless runtime image & smaller binary (`−57.2%`)**: migrated `deployment/Dockerfile` and `deployment/Dockerfile.simple` from `debian:trixie-slim` + `curl` (`171.4 MiB`) to `gcr.io/distroless/cc-debian13:nonroot` (`73.3 MiB`, no shell/`curl`, K8s `--user 1000:1000 --read-only` compatible) using `molock healthcheck`, dropped hardcoded `ENV RUST_LOG=info` so YAML `telemetry.log_level` is respected, trimmed unused `actix-web` features (`compress-*`, `ws`, `−162` lines in `Cargo.lock`), and enabled `panic = "abort"` and `strip = "symbols"` (`23.0 MiB` stripped binary) (#164).
- **Single `INFO` access log per request (`+37%–42%` throughput)**: demoted `Processing request`, `Executing endpoint`, `Adding delay to response`, `Request successful`, and `Redirection` to `debug!` and added `method` to `Request completed`, cutting `log_level=info` JSON output from 4 events (`2,151 B`) to 1 self-contained event (`601–612 B`) (#160).
- **Hybrid CI with Sumex `v0.2.0` & `cargo-llvm-cov`**: migrated PR CI to `.sumex/pipeline.ts` alongside thin GitHub-hosted OIDC/Pages/Security workflows and SHA-pinned Actions (#98, #128).
- **Comparative benchmarks & Mermaid diagrams**: refreshed `README.md` and `BENCHMARKING.md` with apples-to-apples Docker HTTP/1.1 keep-alive benchmarks (vs. MockServer, Hoverfly, WireMock, Stoplight Prism, Mockoon CLI) and Mermaid `xychart-beta` charts (#162), and added native `<dialog>` click-to-zoom lightbox support in the User Guide (#85, #86).

### Fixed
- **Config & rule engine correctness**: fixed `Delay::Range` YAML/JSON deserialization, `#[serde(default)]` on top-level `Config`, `probability` + `default: true` fallthrough, duplicate endpoint index isolation, URL-decoded `query_regex`, escaped path literals, and `NaN` `sampling_rate` rejection (#121).
- **Runtime correlation, hot-reload & async I/O**: unified `X-Request-ID` across responses/logs/journal, kept `--hot-reload` alive on watcher errors, watched referenced `body_file`/`schema_file`/`openapi_specs` and reloaded `proxy` atomically, replaced per-request `StateManager` scans with amortized bounded cleanup, moved `TrafficRecorder` writes off async workers, enforced `server.max_request_size` via `PayloadConfig`, isolated recorded `state_key` collisions, and drained `admin_port` and in-flight callbacks on shutdown (#87, #88, #122).
- **Observability & OpenAPI parity**: enabled console tracing when `telemetry.enabled: false`, bounded OTel direct span route cardinality, wired `export_batch_size`/`export_timeout_millis`/histogram views, fixed Grafana dashboard PromQL/UIDs, removed the hardcoded `:8889` startup probe, dynamically rewrote OpenAPI paths for custom `admin_prefix`, vendored Swagger UI assets for hermetic offline builds, and updated `/__molock/metrics` documentation (#88, #123, #124, #125, #129).
- **Dockerfile build fix**: copied `integrations/` into the builder stage before compiling `src/mcp/agent_pack.rs` (#162).

### Security
- Replaced `chrono` with `time` to resolve `RUSTSEC-2026-0543` (#141).
- Disabled unused `actix-web` `cookies` feature (#109).
- Hardened HTTP MCP JSON parsing with bounded `web::Json<JsonRpcRequest>` extractor and fixed CodeQL non-HTTPS telemetry URL alert (#107, #157).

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

[0.4.1]: https://github.com/fike/molock/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/fike/molock/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/fike/molock/compare/v0.2.2...v0.3.0
[0.2.2]: https://github.com/fike/molock/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/fike/molock/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/fike/molock/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/fike/molock/releases/tag/v0.1.0
<!-- ANCHOR_END: entries -->

[Unreleased]: https://github.com/fike/molock/compare/v0.4.1...HEAD
