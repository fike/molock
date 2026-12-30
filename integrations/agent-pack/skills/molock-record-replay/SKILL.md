---
name: molock-record-replay
description: "Configures Molock upstream reverse proxying, records live HTTP exchanges into redacted replayable YAML configurations with binary fixtures, and transitions suites to deterministic offline replay."
license: Apache-2.0
---

# Molock Record & Replay Proxy Workflows

Use this skill when capturing real upstream HTTP traffic for offline, deterministic CI replay without leaking sensitive headers.

## 1. Configure Upstream Proxy (`proxy:`)

Configure a global fallback (`proxy.mode: missing`) or full passthrough (`proxy.mode: all`) in YAML:

```yaml
proxy:
  target_url: "https://api.example.com"
  mode: missing
  timeout: "10s"
  redact_headers:
    - authorization
    - cookie
    - set-cookie
    - x-api-key
```

Per-endpoint `proxy:` overrides are also supported when only a subset of routes should forward upstream.

## 2. Record Live Traffic

Run Molock with `--record <file-or-dir>` while exercising your test suite:

```bash
molock --config ./molock.yaml --record ./recorded.yaml
```

Molock writes replayable YAML (assigning unique `recorded:<idx>` state keys for multi-response endpoints), stores binary payloads under `<stem>_fixtures/`, and replaces headers listed in `redact_headers` with `<REDACTED>`.

## 3. Review & Sanitize Before Committing

1. Inspect the generated YAML and fixtures for any sensitive payload fields (tokens, emails, secrets) that are not covered by header redaction.
2. Validate the recorded file offline: `molock validate --config ./recorded.yaml`.
3. Inspect compiled precedence: `molock routes --config ./recorded.yaml`.

## 4. Replay Offline in CI

Remove the upstream dependency and run directly from the recorded config (optionally with `--hot-reload` during local test authoring):

```bash
molock --config ./recorded.yaml --hot-reload
```
