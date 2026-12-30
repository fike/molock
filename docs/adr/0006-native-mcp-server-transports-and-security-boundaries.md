# Native MCP Server Transports and Security Boundaries

<!-- SPDX-License-Identifier: Apache-2.0 -->

*   Status: accepted
*   Date: 2026-12-30

## Context and Problem Statement

External AI coding agents need a standard, structured interface to validate Molock configurations, import OpenAPI 3.x specs, inspect effective route precedence, query and verify captured traffic, reset stateful counters, and manage dynamic runtime stubs. Adding Model Context Protocol (MCP) support aligns Molock with the agent-native parity established across `fike/sumex` and `fike/uirapia`.

At the same time, Molock prioritizes a lean dependency tree, low attack surface, hermetic builds, and strict supply-chain compliance (`deny.toml`, `uirapia scan .`). Exposing MCP over HTTP also introduces clear security boundaries: arbitrary local file access (`CWE-22`), unbounded JSON-RPC frames or tool responses (`CWE-400`), SSRF/redirect risks in `--admin-url` proxying, and leakage of sensitive HTTP headers stored in `RequestJournal`.

## Decision Drivers

- Avoid adding heavyweight or fast-moving external MCP SDK dependencies when the required JSON-RPC 2.0 surface is compact and self-contained.
- Support both offline/local agent workflows (`stdio`) and live in-server control planes (`Streamable HTTP/SSE`) with identical tool semantics.
- Enforce `CWE-22` filesystem isolation on HTTP transports (both top-level path arguments and inline YAML references such as `openapi_specs`, `schema_file`, and `body_file`).
- Prevent secret leakage by redacting sensitive headers in MCP query/verify outputs without altering raw `RequestJournal` storage used by non-MCP callers.
- Keep all MCP payloads strictly bounded and independent of optional `otel` / `hot-reload` Cargo features.

## Considered Options

- **Option 1: Depend on an external Rust MCP SDK crate**: Rejected for now because it increases dependency churn, binary size, and supply-chain audit scope for a small JSON-RPC 2.0 tool surface (`initialize`, `ping`, `tools/list`, `tools/call`).
- **Option 2: Stdio transport only**: Rejected because remote/containerized CI sidecars (`services:` / Kubernetes) benefit from hitting `{admin_prefix}/mcp` directly without spawning a subprocess.
- **Option 3: Zero-dependency native JSON-RPC 2.0 module (`src/mcp/`) with dual transports (`stdio` + `Streamable HTTP/SSE`)**: Reuse existing crates (`serde`, `serde_json`, `serde_saphyr`, `tokio::io`, `actix-web`, `reqwest`, `uuid`, `utoipa`) and expose identical 8 tools across both transports with transport-aware security guards.

## Decision Outcome

Chosen option: **Option 3**, implemented in `src/mcp/{mod,tools,stdio,http}.rs`:

- **Transports**:
  - `molock mcp [--admin-url <url>]` (`MOLOCK_ADMIN_URL` fallback) runs bounded NDJSON JSON-RPC 2.0 over `stdin`/`stdout`. Telemetry is not initialized in `mcp` mode so `stdout` carries exclusively JSON-RPC frames. When `--admin-url` is provided, live runtime tools proxy to the target Molock Admin API.
  - `{admin_prefix}/mcp` (and `/mcp` on `server.admin_port`) serves Streamable HTTP/SSE (`POST` JSON or `text/event-stream`, `202` for notifications, `GET` SSE readiness probe, `DELETE` `204`) directly against `AppState`.
- **Exposed Tools (8)**: `molock_validate_config`, `molock_import_openapi`, `molock_list_endpoints`, `molock_query_requests`, `molock_verify_requests`, `molock_reset_state`, `molock_upsert_stub`, and `molock_delete_stub`.
- **Security Boundaries**:
  - **`CWE-22` (HTTP)**: `config_path`, `openapi_path`, and `output_path` are rejected over HTTP. Inline YAML passed to `molock_validate_config` / `molock_list_endpoints` is pre-parsed to reject `openapi_specs`, `schema_file`, and `body_file` before `ConfigLoader` touches disk. `molock_upsert_stub` always runs `validate_dynamic_stub` across both transports.
  - **Bounded Payloads**: `MAX_MCP_REQUEST_BYTES = 1 MiB` (stdio frame reader drains oversized lines safely; HTTP returns `413`), `MAX_MCP_INLINE_YAML_BYTES = 512 KiB`, `MAX_MCP_TOOL_RESULT_BYTES = 256 KiB` (trailing journal entries dropped before UTF-8-safe truncation), and `limit` clamped to `200` (default `50`).
  - **Header Redaction**: `molock_query_requests` and `molock_verify_requests` (including failure `recent_requests`) redact sensitive headers (`authorization`, `proxy-authorization`, `cookie`, `set-cookie`, `x-api-key`, and substring matches such as `token`, `secret`, `password`, `credential`, `api-key`, `apikey`, `auth`) to `"<REDACTED>"`.
  - **Proxy Hardening**: `--admin-url` accepts only `http`/`https` URLs with a host and no query/fragment; `AdminHttpClient` disables redirects, enforces a 15-second timeout, and percent-encodes dynamic stub names as single path segments.
  - **Session Scoping**: `molock_query_requests`, `molock_verify_requests`, and `molock_reset_state` accept and validate optional `session` identifiers matching `X-Molock-Session`.

### Consequences

- **Good**: Zero new crates in `Cargo.toml` / `deny.toml` and complete feature-matrix independence.
- **Good**: Both local stdio agents and networked CI sidecars share one consistent tool schema and dispatcher.
- **Good**: Redaction, payload bounds, and `CWE-22` restrictions are enforced centrally in `src/mcp/`.
- **Bad**: MCP HTTP does not include built-in authentication; operators exposing Molock outside loopback should bind `server.admin_port` to an isolated network interface or place it behind an authenticated proxy.
- **Bad**: Long-lived server-initiated SSE push streams (beyond request/response SSE framing and readiness probes) are not implemented yet because `capabilities.tools.listChanged` is `false`.
