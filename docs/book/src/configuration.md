# Configuration Guide

Molock is highly configurable via YAML files. The default configuration can be found in `config/molock-config.yaml`.

## Server Configuration

The `server` section defines the basic network settings for the mock server.

```yaml
server:
  port: 8080
  workers: 4
  host: "0.0.0.0"
  max_request_size: 10485760  # 10MB
  admin_prefix: "/__molock"
  # admin_port: 9091
  max_journal_entries: 1000  # 0 disables request journaling
```

## Telemetry Configuration

Molock has native support for OpenTelemetry.

```yaml
telemetry:
  enabled: true
  service_name: "molock"
  service_version: "0.1.0"
  endpoint: "http://localhost:4317"
  protocol: "grpc"
  sampling_rate: 1.0
  log_level: "info"
  log_format: "json"
```

## Endpoints

Endpoints are the heart of Molock. Each endpoint consists of a `name`, `method`, `path`, and a list of `responses`.

### Request Matching

Molock matches incoming requests based on:
- **Method**: HTTP method (GET, POST, etc.)
- **Path**: Supports parameters (e.g., `/users/:id`) and regex.
- **Conditions**: Logic applied to headers, query parameters, and body.

### Response Features

- **Status**: The HTTP status code to return.
- **Body**: The response payload, supporting templates (e.g., `{{id}}`).
- **Body File (`body_file`)**: Path to an external static or binary fixture file (mutually exclusive with `body`). Set `template: true` to render UTF-8 file contents with MiniJinja.
- **Headers**: Custom HTTP headers (also supporting templates).
- **Delay**: Fixed (e.g., `50ms`) or random delays.
- **Probability**: Failure injection or random response selection.
- **Stateful Logic**: Simulate retries using state counters (e.g., `request_count`).

### Example: Dynamic Response

```yaml
  - name: "Get User"
    method: GET
    path: "/users/:id"
    responses:
      - status: 200
        delay: 50ms
        body: '{"id": "{{id}}", "name": "John Doe"}'
      - status: 404
        condition: "id == 'unknown'"
        body: '{"error": "User not found"}'
```

## Error Injection and Resilience Testing

Molock is designed to help developers test how their applications handle failures. You can inject errors using probabilistic or stateful rules.

### Probabilistic Failures (Chaos Engineering)

Inject failures randomly to test circuit breakers and error handling logic.

```yaml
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
```

### Stateful Failure Patterns (Retry Testing)

Simulate flaky services that fail initially but succeed upon retry by using `stateful: true` and the `request_count` variable.

```yaml
  - name: "Flaky Service"
    method: GET
    path: "/api/retry"
    stateful: true
    responses:
      - status: 500
        condition: "request_count <= 2"
        body: '{"error": "Temporary Failure", "attempt": {{request_count}}}'
      - status: 200
        condition: "request_count > 2"
        body: '{"status": "Success", "after": "{{request_count}} attempts"}'
```

### Simulating Rate Limits

You can simulate API rate limits (HTTP 429) using stateful counters.

```yaml
  - name: "Rate Limiter"
    method: GET
    path: "/api/limited"
    stateful: true
    responses:
      - status: 200
        condition: "request_count <= 100"
        body: '{"data": "some results"}'
      - status: 429
        condition: "request_count > 100"
        headers:
          Retry-After: "3600"
        body: '{"error": "Rate limit exceeded"}'
```

### Upstream Proxy Fallback & Record/Replay

Forward unmatched traffic (`mode: missing`) or all traffic in scope (`mode: all`) to an upstream service while propagating W3C `traceparent` / `tracestate` headers:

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

Endpoints may also define an endpoint-level `proxy:` block (and omit `responses` when delegating directly). Pass `--record <yaml-file-or-dir>` to capture proxied exchanges into a replayable YAML configuration with redacted sensitive headers and external binary fixtures.

### TCP/HTTP Fault Injection

Simulate client transport and read failures directly from a `Response` using `fault`:

```yaml
  - name: "Truncated Body Fault"
    method: GET
    path: "/api/corrupt"
    responses:
      - status: 200
        fault:
          type: truncated_body   # empty_response | malformed_chunk | truncated_body | slow_drip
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

### Server-Sent Events (SSE) Streaming

Stream incremental `text/event-stream` responses using `sse` (or `stream`) with per-event delays and MiniJinja template rendering on `event`, `id`, and `data`:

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

### OpenAPI 3.x Import & Spec-Driven Mocking

Generate a standalone runnable Molock YAML configuration from an OpenAPI 3.0 or 3.1 specification (converting parameters, request body JSON schemas, and response examples/defaults):

```bash
molock import --openapi ./openapi.yaml --output ./molock-config.yaml
```

Or include one or more OpenAPI 3.x specs directly in your Molock config while overriding individual routes in `endpoints:`:

```yaml
openapi_specs:
  - "./openapi.yaml"
```

### Asynchronous Outbound Webhook Callbacks

Attach zero or more `callbacks` to a `Response` to return an immediate acknowledgement (such as `202 Accepted`) while dispatching templated outbound HTTP requests asynchronously with optional delays and OpenTelemetry trace propagation:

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
            delay: "200ms"
            timeout: "5s"
            headers:
              Content-Type: "application/json"
              X-Idempotency-Key: "{{uuid}}"
            body: '{"event":"payment.completed","order":"{{body.order_id}}"}'
```
