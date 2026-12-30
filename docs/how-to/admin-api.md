# Admin API & Test Assertions

Molock exposes internal management, request journal, test verification, state reset, and OpenAPI endpoints under `server.admin_prefix` (default: `/__molock`). These routes are never shadowed by user mock rules.

If `server.admin_port` is configured (for example `9091`), Molock also starts an isolated admin HTTP server where the same endpoints are available both under `admin_prefix` and at root (`/`).

## Endpoints Overview

| Method & Path | Purpose |
| :--- | :--- |
| `GET /__molock/health` | Unshadowed server health status (`{"status":"healthy"}`) |
| `GET /__molock/metrics` | Metrics notice (Prometheus scraping runs on OTel Collector `:8889/metrics`) |
| `GET /__molock/requests` | Query captured requests (`method`, `path`, `endpoint`, `matched`, `limit`, `session` / `X-Molock-Session`) |
| `DELETE /__molock/requests` | Clear entries globally, or for one session (`?session=...` / `X-Molock-Session`) |
| `POST /__molock/requests/verify` | Assert expected call counts and request attributes (`200` pass / `409` fail; supports `session` / `X-Molock-Session`) |
| `POST /__molock/state/reset` | Reset stateful counters globally (`{}`), by `key`, or by `session` / `X-Molock-Session` |
| `GET /__molock/endpoints` | List active base and dynamic endpoints in effective precedence order |
| `POST /__molock/endpoints` | Register a new dynamic runtime stub (`201` created / `409` duplicate) |
| `PUT /__molock/endpoints/{name}` | Create (`201`) or replace (`200`) a dynamic runtime stub |
| `DELETE /__molock/endpoints/{name}` | Delete a dynamic stub and restore any shadowed base route |
| `POST / GET / DELETE /__molock/mcp` | Native Streamable HTTP/SSE MCP server endpoint ([MCP Server & AI Agents](mcp-and-agents.md)) |
| `GET /__molock/api-docs/openapi.json` | Generated OpenAPI 3.0 spec for the Molock API |
| `GET /__molock/swagger-ui/` | Interactive Swagger UI |

## Request Journal & Verification (`CI Assertions`)

Configure `server.max_journal_entries` (default `1000`; set `0` to disable recording). Test suites can inspect recorded requests or execute strict call-count assertions after exercising the system under test:

```bash
# Query recent matched requests to /retry
curl "http://localhost:8080/__molock/requests?path=/retry&matched=true"

# Verify exact call count, headers, and body substring
curl -X POST http://localhost:8080/__molock/requests/verify \
  -H "Content-Type: application/json" \
  -d '{
    "method": "POST",
    "path_regex": "^/orders/[0-9]+$",
    "headers": {"content-type": "application/json"},
    "body_contains": "\"amount\":",
    "exact": 1
  }'
```

`POST /__molock/requests/verify` accepts `exact`, `at_least`, and `at_most` bounds alongside filters (`method`, `path`, `path_regex`, `endpoint`, `matched`, `headers`, `body_contains`). It returns `200 OK` with `"verified": true` when satisfied, or `409 Conflict` with matched count details when the assertion fails.

Clear the journal between test cases:

```bash
curl -X DELETE http://localhost:8080/__molock/requests
```

## Reset Stateful Mock Counters

Reset all `stateful: true` counters globally or reset a single resolved `state_key` value (the bare client IP when `state_key: "client_ip"`, or the configured header's value) without restarting Molock:

```bash
# Reset all stateful counters
curl -X POST http://localhost:8080/__molock/state/reset \
  -H "Content-Type: application/json" \
  -d '{}'

# Reset one state key (bare client IP when state_key is "client_ip")
curl -X POST http://localhost:8080/__molock/state/reset \
  -H "Content-Type: application/json" \
  -d '{"key": "127.0.0.1"}'
```

## Session Isolation (`X-Molock-Session`)

Parallel test workers and AI-agent loops sharing a single Molock instance can pass the optional `X-Molock-Session` header (1–128 ASCII alphanumeric or `-`, `_`, `.`, `:` characters) to isolate both stateful counters and request journal entries:

- `GET /__molock/requests`, `DELETE /__molock/requests`, `POST /__molock/requests/verify`, and `POST /__molock/state/reset` accept either the `X-Molock-Session` header or the `session` query/body field.
- When omitted, `DELETE /__molock/requests` and `POST /__molock/state/reset` clear/reset globally (preserving backward compatibility).
- Invalid session identifiers passed to Admin endpoints return `400 Bad Request` without modifying any stored state or journal entries.
- Verification failure diffs (`recent_requests` on `409 Conflict`) are scoped to the requested session.
- **Eviction & Observability note**: The journal uses a single bounded `VecDeque` capped by `server.max_journal_entries` (default `1000`), so a noisy session can evict older entries from other sessions. Session IDs are never emitted as OpenTelemetry metric labels.

## Dynamic Runtime Stubs (`/__molock/endpoints`)

Register, replace, or delete ephemeral route overrides over HTTP without editing YAML on disk or waiting for hot-reload debouncing (capped at `1000` concurrent dynamic stubs; payloads bounded by `server.max_request_size`):

```bash
# List effective base + dynamic routes in precedence order
curl http://localhost:8080/__molock/endpoints

# Register a dynamic stub (201 Created; 409 Conflict if name already exists dynamically)
curl -X POST http://localhost:8080/__molock/endpoints \
  -H "Content-Type: application/json" \
  -d '{
    "name": "TempOverride",
    "method": "GET",
    "path": "/users/42",
    "responses": [{ "status": 503, "body": "{\"error\":\"maintenance\"}", "default": true }]
  }'

# Upsert (create or replace) by name
curl -X PUT http://localhost:8080/__molock/endpoints/TempOverride \
  -H "Content-Type: application/json" \
  -d '{
    "name": "TempOverride",
    "method": "GET",
    "path": "/users/42",
    "responses": [{ "status": 200, "body": "{\"id\":\"42\",\"ok\":true}", "default": true }]
  }'

# Remove dynamic stub (restores any shadowed base YAML endpoint)
curl -X DELETE http://localhost:8080/__molock/endpoints/TempOverride
```

- **Hot-reload layering**: Dynamic stubs are stored separately from YAML base endpoints (`DynamicStubStore`). Disk reloads preserve dynamic stubs, `StateManager` counters, and the active `--seed`.
- **Security boundary (`CWE-22`)**: HTTP-submitted stubs reject `schema_file`, response `body_file`, and callback `body_file` with `400 Bad Request` (use inline `schema` and `body`). Configure `server.admin_port` to isolate control-plane mutations from mock data-plane clients.
