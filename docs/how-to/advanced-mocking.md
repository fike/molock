# Advanced Mocking

Molock supports stateful counters, transport chaos faults, Server-Sent Events (SSE), OpenAPI 3.x import/validation, upstream reverse proxying with traffic recording, and asynchronous webhook callbacks.

## Probabilistic & Stateful Resilience

Test circuit breakers, retries, and rate limits using `probability` or `stateful: true` (optionally scoped by `state_key` such as `"client_ip"`):

```yaml
endpoints:
  - name: "Probabilistic Error"
    method: GET
    path: "/api/unstable"
    responses:
      - status: 200
        probability: 0.9
        body: '{"status": "ok"}'
      - status: 503
        probability: 0.1
        body: '{"error": "Service Unavailable"}'

  - name: "Flaky Service"
    method: GET
    path: "/api/retry"
    stateful: true
    state_key: "client_ip"
    responses:
      - status: 500
        condition: "request_count <= 2"
        body: '{"error": "Temporary Failure", "attempt": {{request_count}}}'
      - status: 200
        default: true
        body: '{"status": "Success", "after": "{{request_count}} attempts"}'
```

Reset stateful counters anytime during tests via `POST /__molock/state/reset`.

### Deterministic Chaos Seed (`--seed`)

Pass `--seed <u64>` when starting Molock to drive probabilistic response selection, randomized delay ranges (response, SSE event, and callback delays), and `random_int` / `random_string` template helpers from a seeded PRNG (`StdRng`):

```bash
molock --config config/molock-config.yaml --seed 42
```

- When `--hot-reload` reloads rules from disk, the active seed and `StateManager` counters are preserved.
- With `server.workers > 1` (default `4`), concurrent requests across worker threads interleave nondeterministically on the shared PRNG. Set `server.workers: 1` when you need strict cross-request sequence reproducibility.
- `{{uuid}}` and generated `X-Request-ID` values continue to use OS-seeded UUID v4 entropy.

## TCP & HTTP Chaos Fault Injection

Simulate low-level transport and read failures on any `Response` using `fault`:

| Mode (`type`) | Behavior |
| :--- | :--- |
| `empty_response` | Drops the TCP connection immediately before sending HTTP status or headers |
| `malformed_chunk` | Sends HTTP chunked framing and resets the socket without `0\r\n\r\n` |
| `truncated_body` | Advertises full `Content-Length` and drops the connection mid-body |
| `slow_drip` | Trickles fixed `chunk_bytes` separated by `chunk_delay` (e.g. `100ms`) |

```yaml
  - name: "Truncated Body Fault"
    method: GET
    path: "/api/corrupt"
    responses:
      - status: 200
        fault:
          type: truncated_body
        body: '{"data":"payload truncated halfway"}'

  - name: "Slow Drip Read Timeout"
    method: GET
    path: "/api/slow"
    responses:
      - status: 200
        fault:
          type: slow_drip
          chunk_bytes: 8
          chunk_delay: "100ms"
        body: "trickled response body"
```

## Server-Sent Events (SSE) Streaming

Stream incremental `text/event-stream` responses using `sse` (or `stream`) with per-event `delay` and MiniJinja templates on `event`, `id`, and `data`:

```yaml
  - name: "LLM Token Stream"
    method: POST
    path: "/events/:topic"
    responses:
      - status: 200
        sse:
          - event: "open"
            id: "1"
            retry: 1500
            data: '{"topic":"{{topic}}"}'
          - data: "token"
            delay: "50ms"
          - event: "close"
            data: "[DONE]"
            delay: "50ms"
```

## OpenAPI 3.x Import & Spec-Driven Mocking

Convert an OpenAPI 3.0 or 3.1 YAML/JSON spec (with `servers` base paths, path parameter `path_regex`, request body JSON Schemas, and documented response codes) into a standalone Molock config:

```bash
molock import --openapi ./openapi.yaml --output ./molock-config.yaml
```

Or include OpenAPI specs directly alongside custom route overrides in `endpoints:`:

```yaml
openapi_specs:
  - "./openapi.yaml"
```

Clients can request alternate documented status codes per call using the `Prefer: code=404` HTTP header.

## Upstream Reverse Proxy & Traffic Recording

Forward unmatched traffic (`mode: missing`) or all traffic in scope (`mode: all`) to an upstream server while propagating W3C `traceparent` and `tracestate` headers:

```yaml
proxy:
  target_url: "https://api.example.com"
  mode: missing            # missing | all
  timeout: "10s"
  preserve_host: false
  strip_headers:
    - "x-internal-token"
  redact_headers:
    - "authorization"
    - "cookie"
    - "set-cookie"
    - "x-api-key"
```

Pass `--record <yaml-file-or-dir>` on startup to save proxied exchanges into a replayable YAML configuration with sensitive header values automatically replaced by `<REDACTED>` and binary payloads externalized to fixtures.

## Asynchronous Outbound Webhook Callbacks

Attach one or more `callbacks` to any `Response` to return immediately (`202 Accepted`) while dispatching templated outbound HTTP requests asynchronously with delay scheduling and OpenTelemetry trace context propagation:

```yaml
  - name: "Async Payment"
    method: POST
    path: "/payments"
    responses:
      - status: 202
        body: '{"status":"accepted"}'
        callbacks:
          - url: "{{body.webhook_url}}"
            method: POST
            template: true
            delay: "200ms"
            timeout: "5s"
            headers:
              Content-Type: "application/json"
              X-Idempotency-Key: "{{uuid}}"
            body: '{"event":"payment.completed","order":"{{body.order_id}}"}'
            # Or reference a payload on disk:
            # body_file: "fixtures/webhook.json"
```
