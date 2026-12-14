# Isolate Control Plane (`admin_prefix` & `admin_port`) and Bound the Admin Request Journal

<!-- SPDX-License-Identifier: Apache-2.0 -->

*   Status: accepted
*   Date: 2026-12-08

## Context and Problem Statement

CI/CD test suites and AI-assisted testing loops need to inspect captured HTTP traffic, assert that expected requests occurred, and reset stateful counters between test cases. At the same time, exposing control-plane endpoints (`/health`, `/metrics`, `/requests`, `/state/reset`, `/swagger-ui`) on the same listener port or un-namespaced paths as mock endpoints creates collision risks with mocked APIs (e.g., a service mocking `/health` or `/metrics` itself) and exposes control-plane routes to untrusted mock traffic.

## Decision Drivers

- Prevent path collisions between Molock's internal control plane and user-defined mock endpoints.
- Allow physical listener isolation between data-plane mock traffic (`server.port`) and control-plane assertions (`server.admin_port`).
- Bound memory consumption for captured request history in long-running CI jobs (`CWE-400` / `CWE-770`).

## Considered Options

- **Option 1: Keep un-namespaced `/health` and `/metrics` on `server.port` only**: Breaks whenever mocked APIs define `/health` or `/metrics`, and leaves admin routes reachable from mock clients.
- **Option 2: Configurable `server.admin_prefix` (default `/__molock`), optional dedicated `server.admin_port`, and bounded `RequestJournal`**: Separates control-plane namespaces, supports dual-listener isolation with graceful shutdown, and caps retained journal entries and body previews.

## Decision Outcome

Chosen option: **Option 2**, implemented in `src/server/app.rs` (`normalize_admin_prefix`, `configure_admin_routes`) and `src/server/journal.rs` (`RequestJournal`, `MAX_BODY_PREVIEW_BYTES = 4096`) for `v0.3.0`.

### Consequences

- **Good**: Mock servers can freely define `/health` or `/metrics` mock routes when `admin_prefix` (`/__molock`) or `admin_port` is used, and operators can isolate control-plane traffic at the network/container boundary (`docs/security/assurance-case.md`).
- **Good**: `RequestJournal` enforces a bounded ring (`max_journal_entries`, default `1000`) and 4 KiB UTF-8-safe body preview truncation, preventing unbounded RAM growth while supporting `GET/DELETE /__molock/requests`, `POST /__molock/requests/verify`, and `POST /__molock/state/reset`.
- **Bad**: Running a dedicated `admin_port` requires managing and gracefully draining two Actix `Server` instances during startup/shutdown (`src/server/mod.rs`).
