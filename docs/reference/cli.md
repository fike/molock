# CLI & Environment Variables

<!-- SPDX-License-Identifier: Apache-2.0 -->

Complete reference for the `molock` binary CLI, subcommands, and runtime environment variables.

## Top-Level Flags

| Flag | Default | Description |
| :--- | :--- | :--- |
| `-c, --config <PATH>` | `config/molock-config.yaml` | Path to the Molock YAML configuration file (also `MOLOCK_CONFIG_PATH`) |
| `--hot-reload` | `false` | Watch config, `body_file`, `schema_file`, and `openapi_specs` for live atomic reloads |
| `--record <PATH>` | — | Record proxied upstream HTTP exchanges into a redacted replay YAML file |
| `--seed <u64>` | — | Deterministic PRNG seed for probabilistic responses, delay ranges, and random templates |
| `-V, --version` | — | Print Molock version (`molock 0.4.0`) |
| `-h, --help` | — | Show CLI help |

## Subcommands

### `molock import`

Import an OpenAPI 3.0/3.1 YAML or JSON specification into a Molock YAML config file:

```bash
molock import --openapi ./openapi.yaml --output ./molock.yaml
```

### `molock validate`

Validate configuration syntax, regexes, templates, JSON Schemas, and OpenAPI includes offline without binding sockets:

```bash
molock validate --config ./molock.yaml [--format text|json]
```

### `molock routes`

Inspect compiled routes in effective `RuleMatcher` precedence order:

```bash
molock routes --config ./molock.yaml [--format table|json]
```

### `molock schema`

Export the Draft 2020-12 JSON Schema for Molock YAML configuration files (for IDE autocomplete and CI validation):

```bash
molock schema [--output ./molock-config.schema.json]
```

### `molock healthcheck`

Probe a running Molock server health endpoint without requiring `curl` or a shell (used as the distroless Docker `HEALTHCHECK`):

```bash
molock healthcheck [--url http://127.0.0.1:8080/__molock/health] [--timeout-ms 2000]
```

Exits `0` on `2xx` responses and non-zero on non-`2xx`, timeout, connection error, invalid URL, non-`http`/`https` scheme, or `timeout_ms == 0`. Redirects are disabled.

### `molock mcp`

Run the native Model Context Protocol (MCP) JSON-RPC 2.0 server over stdio NDJSON:

```bash
molock mcp [--admin-url http://127.0.0.1:8080/__molock]
```

See [MCP Server & AI Agents](../how-to/mcp-and-agents.md) for the 8 exposed tools and Streamable HTTP/SSE endpoint (`/__molock/mcp`).

### `molock init --agents`

Install the embedded Apache-2.0 Molock Agent Pack (4 skills, `molock-mock-architect` subagent, and idempotent `.mcp.json` / `.agents/mcp_config.json` merge):

```bash
molock init --agents [--force] [--admin-url <URL>] [--dir <PATH>]
```

## Environment Variables

| Variable | Effect |
| :--- | :--- |
| `MOLOCK_CONFIG_PATH` | Overrides default `--config` when `--config` is not passed on the command line |
| `MOLOCK_ENABLE_HOT_RELOAD` | Enables `--hot-reload` when truthy (`true`, `1`, `yes`, `on`) |
| `MOLOCK_ADMIN_URL` | Fallback Admin API base URL for `molock mcp` when `--admin-url` is omitted |
| `RUST_LOG` | Overrides `telemetry.log_level` from YAML (intentionally unset in the official distroless Docker image) |
| `RUST_LOG_FORMAT` | Overrides `telemetry.log_format` (`json` or `pretty`) |
