---
name: molock-chaos-and-sse
description: "Configures deterministic Molock chaos engineering (seeded probabilities, fixed/range delays, TCP transport faults), Server-Sent Events (SSE) streams, and async webhook callbacks."
license: Apache-2.0
---

# Molock Chaos, Fault Injection, SSE & Callbacks

Use this skill when building resilience tests, retry verification suites, streaming endpoints, or webhook integrations in Molock.

## 1. Reproducible Chaos with `--seed`

Start Molock with `--seed <u64>` so probabilistic responses, delay ranges, and random template helpers produce deterministic sequences:

```bash
molock --config ./molock.yaml --seed 42
```

## 2. Delays & Probabilistic Responses

- Fixed delay: `delay: "150ms"`
- Uniform range delay: `delay: "50ms-250ms"`
- Probabilistic failure with deterministic fallback:
  - Assign `probability: 0.2` (0.0–1.0) on the transient error response.
  - Always include a `default: true` response so unmatched draws return a predictable baseline.

## 3. TCP Transport Fault Injection (`fault.type`)

Configure `fault:` on a response to test HTTP client timeouts, retries, and framing recovery:

- `empty_response`: abruptly resets the connection with no HTTP payload.
- `malformed_chunk`: emits partial chunk data and resets the connection (`Connection: close`).
- `truncated_body`: declares a larger `Content-Length` than bytes delivered, then terminates with EOF.
- `slow_drip`: trickles body bytes using `chunk_bytes` and `chunk_delay` (e.g., `chunk_bytes: 8`, `chunk_delay: "100ms"`).

## 4. Server-Sent Events (`sse:`)

Define incremental `text/event-stream` responses using `sse:` events (`event`, `data`, `id`, `retry`, and optional `delay`). Validate the YAML with `molock validate` before running tests.

## 5. Asynchronous Outbound Webhook Callbacks (`callbacks:`)

Trigger delayed outbound HTTP calls after matching a request (`url`, `method`, `delay`, `timeout`, `headers`, `body`). Molock propagates W3C `traceparent` headers and drains in-flight callbacks during graceful shutdown. Avoid embedding real credentials in callback headers.
