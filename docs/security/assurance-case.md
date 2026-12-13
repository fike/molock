# Security Assurance Case & Requirements

<!-- SPDX-License-Identifier: Apache-2.0 -->

This document defines Molock's **Security Assurance Case**, summarizing what operators and test suites can and cannot expect from Molock, mapping system trust boundaries, and explaining how configuration validation, bounds, and release provenance mitigate common weakness classes. It complements the [Molock Threat Model (STRIDE)](./threat-model.md).

## 1. Security Requirements & User Expectations

### What Users Can Expect
1. **Fail-Closed Startup Validation:** Invalid server settings (`admin_prefix`, `admin_port == 0`, `admin_port == port`), zero telemetry/proxy/callback timeouts, and invalid YAML/OpenAPI configs fail cleanly before traffic is served.
2. **Bounded Request & Journal Memory:** Request bodies adhere to `server.max_request_size` (default `10 MiB`), and Admin API journals cap retained entries via `max_journal_entries` (default `1000`) to prevent unbounded RAM growth in long-running CI jobs.
3. **Control-Plane / Data-Plane Isolation Option:** Operators can isolate `/__molock/*` control-plane routes onto a separate `server.admin_port` so mock HTTP clients cannot reach admin routes on the primary mock port.
4. **Default Header Redaction in Recording Mode:** `--record` automatically redacts `authorization`, `cookie`, `set-cookie`, and `x-api-key` headers unless explicitly overridden.
5. **Verifiable Supply Chain & Provenance:** Official binaries (`install.sh`), crates, and container images ship with `SHA256SUMS`, keyless Sigstore Cosign signatures, and SLSA Level 3 provenance verifiable via `.github/workflows/slsa-verify.yml`.

### What Users Cannot Expect (Scope Limits)
- **Production Internet Gateway Termination:** Molock is designed as a deterministic CI/CD, chaos-engineering, and local integration mock server; it does not replace an edge WAF, TLS-terminating API gateway, or multi-tenant authentication proxy for hostile internet traffic without explicit network isolation.
- **Operator-Configured Proxy & Callback URLs:** `proxy.target_url` and async `callbacks` execute outbound HTTP requests as specified in the user's mock configuration; operators running untrusted third-party YAML specs must isolate Molock's network namespace.

## 2. Trust Boundaries & Data Flow

```mermaid
flowchart LR
  B1["Test Runner & HTTP Clients"] -->|"Boundary 1: Size Limits & Template Eval"| Data["Mock Router (Actix-web server.port)"]
  B2["Config YAML / OpenAPI & --watch Files"] -->|"Boundary 2: Schema Validation & Safe Defaults"| Data
  Data -->|"Boundary 3: Header Redaction & Timeouts"| Up["Optional Proxy / Async Callbacks"]
  Ctrl["CI Assertions (/__molock/*)"] -->|"Boundary 4: Isolated admin_port & Journal Caps"| Admin["Admin Plane & Telemetry (OTel / Prometheus)"]
```

| Boundary | Untrusted Crossing | Enforced Controls |
| :--- | :--- | :--- |
| **B1 — Mock HTTP Listener (`server.port`)** | Arbitrary HTTP methods, headers, paths, and request payloads | `server.max_request_size` payload ceiling; strict matcher evaluation; isolation away from `admin_port` when configured. |
| **B2 — YAML / OpenAPI Config & Hot-Reload** | Malformed configuration fields, zero timeouts, colliding ports | `ConfigLoader` rejects invalid `admin_prefix`, conflicting/zero `admin_port`, zero `timeout` / `export_timeout_millis`, and malformed YAML/OpenAPI specs on load. |
| **B3 — Proxy Recording & Callbacks** | Sensitive upstream credentials in captured traffic, hanging upstreams | Default `redact_headers` (`authorization`, `cookie`, `set-cookie`, `x-api-key`); bounded proxy/callback timeouts (`ProxyConfig::parse_timeout`). |
| **B4 — Control Plane & Supply Chain** | Journal exhaustion, telemetry cardinality explosion, artifact tampering | `max_journal_entries` ring limit (`1000`), `deny.toml` + `cargo-audit`, `uirapia scan .`, TruffleHog, CodeQL, Cosign, and SLSA Level 3 provenance. |

## 3. Application of Secure Design Principles

| Principle | How Molock Implements It |
| :--- | :--- |
| **Separation of Privilege** | Optional `server.admin_port` and configurable `server.admin_prefix` physically separate mock data traffic from Admin API mutations and journal inspection. |
| **Fail-Safe Defaults** | Sensitive auth headers are redacted by default in `--record`, request/journal sizes are bounded by default, and invalid startup configs fail immediately with clear errors. |
| **Least Privilege** | Container defaults avoid root execution, OIDC release workflows scope permissions per job with 40-char SHA pins, and dependencies undergo automated `cargo deny check` + `cargo audit`. |
| **Open Design & Assurance** | All source code, mock matching rules, ADRs (`docs/adr/`), CI gates (`cargo llvm-cov >= 80%`), and release verification workflows are public under Apache-2.0. |

## 4. Mitigation of Common Weaknesses (`CWE`)

| Weakness Class (`CWE`) | Architectural & Code Mitigation | Verification Evidence |
| :--- | :--- | :--- |
| **Exposure of Sensitive Information (`CWE-200`, `CWE-532`)** | `default_redact_headers` strips auth/cookie/API-key headers during `--record`; CI runs `trufflehog` and `uirapia scan .`. | `src/config/loader.rs` proxy/redaction unit tests + CI security gates. |
| **Improper Control of Resource Consumption (`CWE-400`, `CWE-770`)** | Bounded `max_request_size` (`10 MiB`), bounded `max_journal_entries` (`1000`), and non-zero timeout enforcement on proxy, callbacks, and OTel exports. | `test_invalid_telemetry_*`, proxy/callback timeout unit tests, integration tests. |
| **Missing Authorization / Exposed Control Plane (`CWE-284`)** | Dedicated `admin_port` listener separation and custom `admin_prefix` path isolation verified before Actix server startup. | `test_invalid_admin_prefix_rejected` and `test_invalid_admin_port_rejected`. |
| **Untrusted Artifact Distribution (`CWE-494`)** | Checksum verification (`SHA256SUMS`) in `install.sh`, keyless Sigstore Cosign signing, and SLSA Level 3 provenance verification. | `.github/workflows/release.yml` and `.github/workflows/slsa-verify.yml`. |
