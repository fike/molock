# Molock Roadmap

This document outlines the shipped capabilities and upcoming enhancements for Molock, focusing on closing the gap with industry-standard mock servers while maintaining extreme performance, deterministic testing ergonomics, and native OpenTelemetry observability.

## Shipped Features (through v0.4.0)

See [CHANGELOG.md](CHANGELOG.md) for detailed release notes.

### Agent-Native MCP, Dynamic Stubs & Distroless Runtime (v0.4.0)
- [x] **Native MCP Server ([#148](https://github.com/fike/molock/issues/148), [#92](https://github.com/fike/molock/issues/92))**: Zero-dependency JSON-RPC 2.0 server (`molock mcp` stdio + `/__molock/mcp` Streamable HTTP/SSE) with 8 bounded tools, `CWE-22` guards, and header redaction.
- [x] **Agent Pack & Harness Sync ([#149](https://github.com/fike/molock/issues/149), [#150](https://github.com/fike/molock/issues/150))**: Embedded Apache-2.0 Agent Pack (`molock init --agents`), pure-Bash `scripts/sync-agents.sh --check` projection, and Uirapia `v0.4.0` AppSec skills pack.
- [x] **Session Isolation, Dynamic Stubs, Seed & CORS ([#89](https://github.com/fike/molock/issues/89), [#141](https://github.com/fike/molock/issues/141), [#143](https://github.com/fike/molock/issues/143), [#145](https://github.com/fike/molock/issues/145), [#146](https://github.com/fike/molock/issues/146), [#147](https://github.com/fike/molock/issues/147))**: `X-Molock-Session` isolation, `POST`/`PUT`/`DELETE /__molock/endpoints` with `ArcSwap` hot-reload layering, `--seed <u64>`, `server.cors`, `chrono` → `time` (`RUSTSEC-2026-0543`), and native Linux `aarch64` release tarballs + `install.sh`.
- [x] **CLI Diagnostics & Performance ([#126](https://github.com/fike/molock/issues/126), [#160](https://github.com/fike/molock/issues/160), [#162](https://github.com/fike/molock/issues/162), [#164](https://github.com/fike/molock/issues/164))**: `molock validate`, `molock routes`, `molock schema`, `molock healthcheck`, single `INFO` completion log per request (`−72%` log bytes), `gcr.io/distroless/cc-debian13:nonroot` runtime image (`73.3 MiB`, `−57.2%`), and comparative Docker benchmarks with Mermaid charts.

### Advanced Request Matching & Validation
- [x] **Regex Matching**: Regular expressions in path definitions (`path_regex`), headers (`headers_regex`), and query parameters (`query_regex`).
- [x] **JSON Schema Validation**: Validate incoming request bodies against inline `schema` or external `schema_file` definitions before matching a rule.

### Proxying and Forwarding
- [x] **Proxy/Fallback Mode**: Transparently forward requests to an upstream backend service when no mock rules match (`proxy.mode: missing` or `all`).
- [x] **Record and Playback**: Act as a recording proxy (`--record <file>`) and automatically generate replayable mock YAML configurations with automatic sensitive-header redaction.

### Response Enhancements
- [x] **External Body Files**: Load static, binary, or templated response payloads from external files (`body_file`, with optional `template: true`) to keep configurations clean when dealing with large payloads.
- [x] **Templates, SSE & Webhooks**: Pre-compiled MiniJinja templates and conditions, incremental `text/event-stream` responses (`sse`), OpenAPI 3.x import/mocking (`molock import` / `openapi_specs`), and asynchronous outbound webhook `callbacks`.

### Network-Level Chaos Engineering
- [x] **TCP Fault Injection**: Low-level connection disruptions via `fault.type`, including abruptly closing the connection (`empty_response`), malformed chunked framing (`malformed_chunk`), truncated payloads (`truncated_body`), and trickled chunks (`slow_drip`).

### Control Plane & Routing
- [x] **Admin Journal & State API**: Request journal inspection and CI verification (`GET`/`DELETE /__molock/requests`, `POST /__molock/requests/verify`), stateful counter reset (`POST /__molock/state/reset`), configurable `admin_prefix`, and isolated `admin_port`.

---

## Upcoming Roadmap

### Reliability, Runtime Parity & CI Hygiene ([#87](https://github.com/fike/molock/issues/87))
- [x] **Payload Size Enforcement**: Apply `server.max_request_size` via `web::PayloadConfig` on mock routes instead of the Actix 256 KiB default.
- [x] **Recorded State Key Isolation**: Resolve `TrafficRecorder` multi-response `state_key` collisions (`recorded:<idx>`) and scope `StateManager` counters per endpoint.
- [x] **Graceful Admin Shutdown**: Track and drain the dedicated `admin_port` listener on `SIGINT`/`SIGTERM`.
- [x] **CI & Makefile Fixes**: Fail CI cleanly on `cargo clippy` warnings and fix `docker-compose.yml` filename references in `Makefile`.

### Core Hardening, Runtime Parity & DX Fixes ([#121](https://github.com/fike/molock/issues/121)–[#125](https://github.com/fike/molock/issues/125))
- [x] **Rule Engine & Config Correctness ([#121](https://github.com/fike/molock/issues/121))**: Fix `Delay::Range` YAML/JSON deserialization, `#[serde(default)]` on top-level `Config`, `probability` + `default: true` fallthrough, duplicate endpoint name isolation, URL-decoded `query_regex`, escaped path pattern literals, and `NaN` `sampling_rate` rejection.
- [x] **Runtime Correlation, Hot-Reload & Async I/O ([#122](https://github.com/fike/molock/issues/122))**: Unify `X-Request-ID` across responses, logs, and `RequestJournal`, keep `--hot-reload` alive on transient watcher errors, replace per-request `StateManager` full-map scans with amortized bounded cleanup, move `TrafficRecorder` writes off async workers, preserve multi-value proxy headers, and drain in-flight callbacks on shutdown.
- [x] **Console Logging & Grafana Dashboard Parity ([#123](https://github.com/fike/molock/issues/123))**: Enable console `tracing` output when `telemetry.enabled: false`, fix all four PromQL panels and datasource UID wiring in `deployment/dashboards/molock-overview.json`, and remove the hardcoded `:8889` OTLP HTTP startup probe.
- [x] **OpenAPI/Swagger UI, CLI Help & Docs Parity ([#124](https://github.com/fike/molock/issues/124))**: Rewrite OpenAPI paths dynamically for custom `admin_prefix`, document top-level CLI flags in `molock --help`, refresh `README.md` to `v0.3.x`, and align `install.sh` / Helm README metadata.
- [x] **Hermetic Builds, IaC Hardening & Test Rigor ([#125](https://github.com/fike/molock/issues/125))**: Remove unused dependencies (`utoipa-actix-web`, `opentelemetry-semantic-conventions`), make `utoipa-swagger-ui` builds hermetic, resolve Helm/Dockerfile `trivy` and `hadolint` findings, replace tautological tests, kill `StateManager` mutation gaps, and align `docs.yml`, `.sumex/pipeline.ts`, `Makefile`, `slsa-verify.yml`, and `shellcheck`.

### Observability Parity & Hot-Reload Completeness ([#88](https://github.com/fike/molock/issues/88))
- [x] **Bounded Telemetry Cardinality & Batch Wiring**: Use bounded matched route patterns on direct OTel spans, drop high-cardinality SSE count metric labels, and wire `export_batch_size`, `export_timeout_millis`, and histogram bucket views.
- [x] **Prometheus Metrics Endpoint**: Replace the `GET /__molock/metrics` placeholder stub with live Prometheus exposition (or align collector scrape configuration and docs).
- [x] **Complete Hot-Reload & Deployment Env Parity**: Watch referenced `body_file`, `schema_file`, and `openapi_specs` files, reload global `proxy` config atomically via `ArcSwap`, and honor documented container/Helm environment variables (`RUST_LOG`, `MOLOCK_CONFIG_PATH`, `MOLOCK_ENABLE_HOT_RELOAD`).

### Agentic Testing, Dynamic Stubs & Distribution ([#89](https://github.com/fike/molock/issues/89))
- [x] **Session / Tenant Isolation**: Namespace `RequestJournal` and `StateManager` counters by an optional `X-Molock-Session` header for parallel test workers and AI-agent CI loops.
- [x] **Dynamic Runtime Stub Admin API**: Manage live route overrides over HTTP (`POST`/`PUT`/`DELETE /__molock/endpoints`) backed by lock-free `ArcSwap<RuleEngine>`.
- [x] **Deterministic Chaos Seed**: Support `--seed <u64>` for reproducible probabilistic faults, delays, and randomized template outputs.
- [x] **Native CORS Support**: Add optional `server.cors` configuration for browser preflight (`OPTIONS`) and frontend E2E test suites.
- [x] **Distribution & Dependency Follow-ups**: Ship native Linux `aarch64` (`arm64`) release tarballs in `.github/workflows/release.yml` and evaluate migrating `chrono` (`RUSTSEC-2026-0543`) to `jiff` or `time`.

### CI Diagnostics, Stateful Workflows & Contract Validation
High-leverage capabilities that close core gaps with industry mock servers while preserving Molock's lean, deterministic, single-binary Rust architecture:
- [x] **CLI Diagnostics & Editor Schema ([#126](https://github.com/fike/molock/issues/126))**: Add `molock validate --config <file>` (`text`/`json` dry-run CI gate), `molock routes` (compiled precedence inspection), and `molock schema` (YAML JSON Schema export for IDE autocomplete).
- [ ] **Near-Miss Matching Diagnostics**: Explain unmatched `404` responses (and record near-miss diffs in `RequestJournal`) by highlighting the closest candidate rules and the exact predicate (`method`, `path_regex`, `headers_regex`, `query_regex`, or JSON Schema) that failed.
- [ ] **Cross-Endpoint Stateful Scenarios (FSM) & Lightweight In-Memory CRUD**: Support named scenario state transitions shared across endpoints (e.g., `POST /login` transitioning `logged_out` → `logged_in` for `GET /me`) and optional bounded in-memory CRUD buckets for multi-step integration tests.
- [ ] **Proxy Contract Drift Validation**: Validate both inbound requests and live upstream proxy responses against `openapi_specs`, surfacing contract violations in response headers, `RequestJournal`, and OpenTelemetry metrics.
- [ ] **Practical Template Helpers (Crypto, Encoding & Seeded Faker)**: Add deterministic MiniJinja filters (`hmac_sha256`, `sha256`, `base64`, `url_encode`) for signing realistic webhook `callbacks` (e.g., Stripe/GitHub) plus seeded synthetic data generators (`faker.*` and OpenAPI `format` synthesis).
- [ ] **Realistic Latency Distributions & Bandwidth Shaping**: Complement fixed/uniform delays with `lognormal` / `normal` latency distributions (for realistic `p95`/`p99` tails) and optional response bandwidth throttling (`bytes/s`).
- [ ] **Migration Importers, GraphQL & Ecosystem Integrations**: Extend `molock import` to **HAR**, **Postman Collections**, and **WireMock JSON** mappings; add lightweight **GraphQL** HTTP operation/variable matching; offer an optional lightweight live traffic inspector (`/__molock/ui`); and publish official **Testcontainers** integration helpers.

### Supply-Chain Audit Hygiene ([#48](https://github.com/fike/molock/issues/48))
- [ ] **Clear Upstream Advisory Ignores**: Remove `h2` (`RUSTSEC-2026-0258`) and `cookie` (`RUSTSEC-2026-0594`) suppressions from `.cargo/audit.toml` and `.uirapia-baseline.json` once `actix-web` upgrades past `h2` 0.3 and `cookie` 0.16.

### Agent-Native MCP Server, Agent Pack & Harness Sync ([#92](https://github.com/fike/molock/issues/92))
- [x] **Native MCP Server (`molock mcp` / `/__molock/mcp`)**: Expose bounded JSON-RPC 2.0 MCP tools (`molock_validate_config`, `molock_import_openapi`, `molock_list_endpoints`, `molock_query_requests`, `molock_verify_requests`, `molock_reset_state`, and dynamic stub control built on [#89](https://github.com/fike/molock/issues/89)) over stdio and/or Streamable HTTP/SSE.
- [x] **Distributable Agent Pack (`molock init --agents`)**: Package Apache-2.0 Molock skills (`molock-openapi-mock`, `molock-chaos-and-sse`, `molock-verify-traffic`, `molock-record-replay`) and `molock-mock-architect` subagent in `integrations/agent-pack/` with idempotent MCP config merge (`--force` override).
- [x] **Multi-Agent Harness Sync**: Add a `sync-agents` (`--check` CI gate) script projecting `.agents/` and `AGENTS.md` to `.claude/`, `.cursor/`, `.vscode/mcp.json`, and `.github/{agents,copilot-instructions.md}`, and upgrade the local Uirapia AppSec pack to `v0.4.0` parity.

### OSS Governance, Edition 2024, Hybrid CI & Diátaxis Portal ([#93](https://github.com/fike/molock/issues/93))
- [ ] **Rust Edition 2024 & Safety Lints**: Migrate `Cargo.toml` to `edition = "2024"` with explicit `rust-version` (MSRV), `unsafe_code = "forbid"`, and strict Clippy safety lints.
- [x] **OpenSSF Scorecard, Supply-Chain Governance & Issue-First**: Add `GOVERNANCE.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `NOTICE`, `deny.toml`, `.github/dependabot.yml`, `scorecard.yml`, `codeql.yml`, YAML Issue Forms, PR template, and 40-char SHA-pinned GitHub Actions while retiring `.beads/` tracking. *(Isolated `fuzz/` harness remains tracked under `#93`.)*
- [x] **Coverage & Sumex Hybrid CI**: Migrate CI coverage from `cargo-tarpaulin` to `cargo-llvm-cov` and adopt hybrid `.sumex/pipeline.ts` inner-loop execution alongside thin GitHub OIDC attestation workflows.
- [ ] **Distribution & Diátaxis Portal**: Add `cargo-binstall` metadata and static `site/` + `/docs/` Diátaxis documentation portal parity *(POSIX `install.sh` with `SHA256SUMS` shipped in `v0.4.0`)*.

### Long-Term Exploration
- [ ] **Inbound TLS / mTLS**: Native HTTPS termination (including ephemeral self-signed certs for local/browser E2E) and mutual TLS client certificate verification for mock listeners.
- [ ] **gRPC & Protobuf Mocking**: First-class gRPC unary/streaming mock routing and reflection from `.proto` descriptors.
- [ ] **WebSockets Support**: Full-duplex WebSocket frame mocking, conditional replies, and connection fault injection.

## Scope Guardrails (Non-Goals)

To keep Molock a fast, predictable, auditable single-binary mock server for CI/CD, chaos engineering, and AI-agent testing loops, the following are intentionally **out of scope** for the core binary:
- Heavyweight message-broker protocol emulators (Kafka, AMQP/RabbitMQ, MQTT).
- Non-API infrastructure protocol servers (SMTP mail catchers, FTP virtual filesystems).
- Embedded LLM runtimes or mandatory cloud/SaaS control-plane dependencies.
