# OpenAPI Import & Traffic Recording

<!-- SPDX-License-Identifier: Apache-2.0 -->

This tutorial shows how to bootstrap deterministic mocks from an existing OpenAPI 3.0/3.1 contract or by recording live upstream traffic with automatic secret redaction.

## 1. Import an OpenAPI 3.x Spec

Generate a standalone Molock YAML configuration from any OpenAPI 3.0 or 3.1 YAML/JSON file:

```bash
molock import --openapi ./openapi.yaml --output ./molock.yaml
```

Validate the generated file offline and inspect the compiled radix-tree route precedence before starting the server:

```bash
molock validate --config ./molock.yaml --format json
molock routes --config ./molock.yaml
```

## 2. Run with Hot Reload and Deterministic Seed

Start Molock with live configuration reloads and a reproducible PRNG seed for probabilistic responses and delay ranges:

```bash
molock --config ./molock.yaml --hot-reload --seed 42
```

You can also mount OpenAPI documents directly via `openapi_specs` in your YAML configuration so spec edits reload automatically without regenerating files. See [Configuration & Routing](../reference/configuration.md) for schema details.

## 3. Record Live Upstream Traffic

Proxy unmatched traffic to a staging upstream and capture redacted replayable YAML rules:

```bash
molock --config ./molock.yaml --record ./recorded.yaml
```

Sensitive headers (`authorization`, `cookie`, `set-cookie`, `x-api-key`, and related credentials) are automatically replaced with `<REDACTED>` before writing to disk.

## Next Steps

- Layer live test overrides with [Dynamic Stubs & Admin API](../how-to/admin-api.md).
- Simulate TCP disconnects and SSE streams with [Advanced Mocking, Chaos & SSE](../how-to/advanced-mocking.md).
- Connect coding agents via [MCP Server & AI Agents](../how-to/mcp-and-agents.md).
