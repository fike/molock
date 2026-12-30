---
name: molock-verify-traffic
description: "Queries and asserts captured HTTP requests in Molock, isolates parallel tests with X-Molock-Session, resets stateful counters, and manages ephemeral dynamic runtime stubs."
license: Apache-2.0
---

# Molock Traffic Verification, Sessions & Dynamic Stubs

Use this skill during integration tests, Playwright/Cypress E2E runs, and parallel AI-agent CI loops to inspect traffic, assert expectations, and override routes at runtime.

## 1. Isolate Parallel Workers (`X-Molock-Session`)

Send an optional `X-Molock-Session` header (1–128 ASCII alphanumeric or `-`, `_`, `.`, `:` characters) on requests under test to partition both `RequestJournal` entries and `stateful: true` counters (`request_count`).

- Always pass the same `session` parameter to verification and reset calls so concurrent workers never interfere.
- Remember the journal is a single bounded ring buffer (`server.max_journal_entries`, default `1000`).

## 2. Dynamic Runtime Stubs

Layer ephemeral route overrides over base YAML without editing disk files:

- List active routes: `GET /__molock/endpoints` or MCP `molock_list_endpoints`
- Create or replace: `PUT /__molock/endpoints/{name}` or MCP `molock_upsert_stub`
- Delete and restore shadowed base route: `DELETE /__molock/endpoints/{name}` or MCP `molock_delete_stub`
- Inline `schema` and `body` only (`schema_file` and `body_file` are rejected with `CWE-22` protection).

## 3. Query & Assert Requests

- Query captured requests: `GET /__molock/requests?session=worker-1&method=POST&path=/orders` or MCP `molock_query_requests` (`limit` 1–200, default `50`).
- Assert call counts and predicates: `POST /__molock/requests/verify` (`200` pass / `409` fail) or MCP `molock_verify_requests` supporting `exact`, `at_least`, `at_most`, `method`, `path`, `path_regex`, `endpoint`, `matched`, `headers`, `body_contains`, and `session`.
- MCP responses automatically redact sensitive headers (`authorization`, `cookie`, `set-cookie`, `x-api-key`, etc.) to `<REDACTED>` and bound output payloads to `256 KiB`.

## 4. Reset State Between Tests

- Reset one session's stateful counters: `POST /__molock/state/reset` with `{"session": "worker-1"}` or MCP `molock_reset_state`.
- Clear one session's journal entries via Admin API: `DELETE /__molock/requests?session=worker-1`.
