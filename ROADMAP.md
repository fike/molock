# Molock Roadmap

This document outlines the shipped capabilities and upcoming enhancements for Molock, focusing on closing the gap with industry-standard mock servers while maintaining extreme performance, deterministic testing ergonomics, and native OpenTelemetry observability.

## Shipped Features (through v0.3.0)

See [CHANGELOG.md](CHANGELOG.md) for detailed release notes.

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
- [ ] **Payload Size Enforcement**: Apply `server.max_request_size` via `web::PayloadConfig` on mock routes instead of the Actix 256 KiB default.
- [ ] **Recorded State Key Isolation**: Resolve `TrafficRecorder` multi-response `state_key` collisions (`recorded:<idx>`) and scope `StateManager` counters per endpoint.
- [ ] **Graceful Admin Shutdown**: Track and drain the dedicated `admin_port` listener on `SIGINT`/`SIGTERM`.
- [ ] **CI & Makefile Fixes**: Fail CI cleanly on `cargo clippy` warnings and fix `docker-compose.yml` filename references in `Makefile`.

### Observability Parity & Hot-Reload Completeness ([#88](https://github.com/fike/molock/issues/88))
- [ ] **Bounded Telemetry Cardinality & Batch Wiring**: Use bounded matched route patterns on direct OTel spans, drop high-cardinality SSE count metric labels, and wire `export_batch_size`, `export_timeout_millis`, and histogram bucket views.
- [ ] **Prometheus Metrics Endpoint**: Replace the `GET /__molock/metrics` placeholder stub with live Prometheus exposition (or align collector scrape configuration and docs).
- [ ] **Complete Hot-Reload & Deployment Env Parity**: Watch referenced `body_file`, `schema_file`, and `openapi_specs` files, reload global `proxy` config atomically via `ArcSwap`, and honor documented container/Helm environment variables (`RUST_LOG`, `MOLOCK_CONFIG_PATH`, `MOLOCK_ENABLE_HOT_RELOAD`).

### Agentic Testing, Dynamic Stubs & Distribution ([#89](https://github.com/fike/molock/issues/89))
- [ ] **Session / Tenant Isolation**: Namespace `RequestJournal` and `StateManager` counters by an optional `X-Molock-Session` header for parallel test workers and AI-agent CI loops.
- [ ] **Dynamic Runtime Stub Admin API**: Manage live route overrides over HTTP (`POST`/`PUT`/`DELETE /__molock/endpoints`) backed by lock-free `ArcSwap<RuleEngine>`.
- [ ] **Deterministic Chaos Seed**: Support `--seed <u64>` for reproducible probabilistic faults, delays, and randomized template outputs.
- [ ] **Native CORS Support**: Add optional `server.cors` configuration for browser preflight (`OPTIONS`) and frontend E2E test suites.
- [ ] **Distribution & Dependency Follow-ups**: Ship native Linux `aarch64` (`arm64`) release tarballs in `.github/workflows/release.yml` and evaluate migrating `chrono` (`RUSTSEC-2026-0543`) to `jiff` or `time`.

### Supply-Chain Audit Hygiene ([#48](https://github.com/fike/molock/issues/48))
- [ ] **Clear Upstream Advisory Ignores**: Remove `h2` (`RUSTSEC-2026-0258`) and `cookie` (`RUSTSEC-2026-0594`) suppressions from `.cargo/audit.toml` and `.uirapia-baseline.json` once `actix-web` upgrades past `h2` 0.3 and `cookie` 0.16.

### Agent-Native MCP Server, Agent Pack & Harness Sync ([#92](https://github.com/fike/molock/issues/92))
- [ ] **Native MCP Server (`molock mcp` / `/__molock/mcp`)**: Expose bounded JSON-RPC 2.0 MCP tools (`molock_validate_config`, `molock_import_openapi`, `molock_list_endpoints`, `molock_query_requests`, `molock_verify_requests`, `molock_reset_state`, and dynamic stub control built on [#89](https://github.com/fike/molock/issues/89)) over stdio and/or Streamable HTTP/SSE.
- [ ] **Distributable Agent Pack (`molock init --agents`)**: Package Apache-2.0 Molock skills (`molock-openapi-mock`, `molock-chaos-and-sse`, `molock-verify-traffic`, `molock-record-replay`) and `molock-mock-architect` subagent in `integrations/agent-pack/` with idempotent MCP config merge (`--force` override).
- [ ] **Multi-Agent Harness Sync**: Add a `sync-agents` (`--check` CI gate) script projecting `.agents/` and `AGENTS.md` to `.claude/`, `.cursor/`, `.vscode/mcp.json`, and `.github/`, and upgrade the local Uirapia AppSec pack to `v0.2.1` parity.

### OSS Governance, Edition 2024, Hybrid CI & Diátaxis Portal ([#93](https://github.com/fike/molock/issues/93))
- [ ] **Rust Edition 2024 & Safety Lints**: Migrate `Cargo.toml` to `edition = "2024"` with explicit `rust-version` (MSRV), `unsafe_code = "forbid"`, and strict Clippy safety lints.
- [ ] **OpenSSF Scorecard, Supply-Chain Governance & Issue-First**: Add `GOVERNANCE.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `NOTICE`, `deny.toml`, `.github/dependabot.yml`, `scorecard.yml`, `codeql.yml`, isolated `fuzz/` harness, YAML Issue Forms, PR template, and 40-char SHA-pinned GitHub Actions while retiring `.beads/` tracking.
- [ ] **Coverage & Sumex Hybrid CI**: Migrate CI coverage from `cargo-tarpaulin` to `cargo-llvm-cov` and adopt hybrid `.sumex/pipeline.ts` inner-loop execution alongside thin GitHub OIDC attestation workflows.
- [ ] **Distribution & Diátaxis Portal**: Add POSIX `install.sh` (`SHA256SUMS` + Cosign Rekor v2), `cargo-binstall` metadata, and static `site/` + `/docs/` Diátaxis documentation portal parity.

### Long-Term Exploration
- [ ] **Inbound TLS / mTLS**: Native HTTPS termination and mutual TLS client certificate verification for mock listeners.
- [ ] **gRPC & Protobuf Mocking**: First-class gRPC unary/streaming mock routing and reflection from `.proto` descriptors.
- [ ] **WebSockets Support**: Full-duplex WebSocket frame mocking, conditional replies, and connection fault injection.
