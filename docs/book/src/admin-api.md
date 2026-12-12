# Admin API & Test Assertions

Molock exposes internal management, request journal, test verification, state reset, and OpenAPI endpoints under `server.admin_prefix` (default: `/__molock`). These routes are never shadowed by user mock rules.

If `server.admin_port` is configured (for example `9091`), Molock also starts an isolated admin HTTP server where the same endpoints are available both under `admin_prefix` and at root (`/`).

## Endpoints Overview

| Method & Path | Purpose |
| :--- | :--- |
| `GET /__molock/health` | Unshadowed server health status (`{"status":"healthy"}`) |
| `GET /__molock/metrics` | Placeholder stub (Prometheus scraping runs on OTel Collector `:8889`; see [#88](https://github.com/fike/molock/issues/88)) |
| `GET /__molock/requests` | Query captured requests (`method`, `path`, `endpoint`, `matched`, `limit`) |
| `DELETE /__molock/requests` | Clear all entries in the in-memory request journal |
| `POST /__molock/requests/verify` | Assert expected call counts and request attributes (`200` pass / `409` fail) |
| `POST /__molock/state/reset` | Reset all stateful counters (`{}`) or one key (`{"key":"..."}`) |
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
