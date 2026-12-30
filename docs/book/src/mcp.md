# MCP Server & AI Agents

Molock ships a native, zero-dependency **Model Context Protocol (MCP)** JSON-RPC 2.0 server supporting both **stdio** and **Streamable HTTP/SSE** transports.

## Transports

### 1. Stdio (`molock mcp`)

Use stdio mode for local AI coding agents (Claude Code, Cursor, VS Code, etc.):

```bash
# Offline tools only (validate YAML, import OpenAPI, list endpoints from file/inline YAML)
molock mcp

# Offline + live runtime tools proxied to a running Molock Admin API
molock mcp --admin-url http://127.0.0.1:8080/__molock
```

You can also pass the URL via the `MOLOCK_ADMIN_URL` environment variable. Telemetry initialization is skipped in `mcp` mode so `stdout` carries exclusively newline-delimited JSON-RPC 2.0 frames.

Example `.mcp.json` entry:

```json
{
  "mcpServers": {
    "molock": {
      "command": "molock",
      "args": ["mcp", "--admin-url", "http://127.0.0.1:8080/__molock"]
    }
  }
}
```

### 2. Streamable HTTP/SSE (`/__molock/mcp`)

Every running Molock instance exposes an embedded MCP endpoint under `server.admin_prefix` (default: `/__molock/mcp`), and at `/mcp` when `server.admin_port` is configured:

- `POST /__molock/mcp`: executes JSON-RPC 2.0 requests (`200 OK` with `application/json`, or `text/event-stream` `event: message` when `Accept: text/event-stream` is sent without `application/json`; `202 Accepted` for notifications). Emits `Mcp-Session-Id` on `initialize`.
- `GET /__molock/mcp`: returns a lightweight SSE readiness probe when `Accept: text/event-stream` is sent (`405 Method Not Allowed` otherwise).
- `DELETE /__molock/mcp`: closes a stateless session (`204 No Content`).

## Available Tools

| Tool | Mode | Purpose |
| :--- | :--- | :--- |
| `molock_validate_config` | Offline (inline `yaml` or stdio `config_path`) | Validate YAML and compile rules without binding sockets |
| `molock_import_openapi` | Offline (inline `spec` or stdio `openapi_path`/`output_path`) | Convert OpenAPI 3.0/3.1 YAML or JSON into validated Molock YAML |
| `molock_list_endpoints` | Offline or Live | Inspect base and dynamic endpoints ordered by `RuleMatcher` precedence |
| `molock_query_requests` | Live | Query captured requests from `RequestJournal` (optional `session`, `limit` 1–200) |
| `molock_verify_requests` | Live | Assert call counts and request predicates (optional `session`) |
| `molock_reset_state` | Live | Reset stateful counters globally, by `key`, or by `session` |
| `molock_upsert_stub` | Live | Create or replace an ephemeral dynamic stub (no `schema_file`/`body_file`) |
| `molock_delete_stub` | Live | Delete a dynamic stub and restore any shadowed base YAML route |

### Example `tools/call` Requests

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "method": "tools/call",
  "params": {
    "name": "molock_upsert_stub",
    "arguments": {
      "endpoint": {
        "name": "UsersOverride",
        "method": "GET",
        "path": "/users/42",
        "responses": [
          { "status": 200, "body": "{\"id\":\"42\",\"role\":\"admin\"}", "default": true }
        ]
      }
    }
  }
}
```

```json
{
  "jsonrpc": "2.0",
  "id": 2,
  "method": "tools/call",
  "params": {
    "name": "molock_verify_requests",
    "arguments": {
      "method": "GET",
      "path": "/users/42",
      "session": "worker-1",
      "exact": 1
    }
  }
}
```

## Agent Pack (`molock init --agents`)

Molock embeds a distributable Apache-2.0 Agent Pack (`integrations/agent-pack/`) containing four workflow skills (`molock-openapi-mock`, `molock-chaos-and-sse`, `molock-verify-traffic`, `molock-record-replay`), the `molock-mock-architect` specialist subagent, and a least-privilege stdio `mcp.json` snippet:

```bash
# Install idempotently into the current workspace
molock init --agents

# Embed a live Admin API URL into the 'molock' MCP server args
molock init --agents --admin-url http://127.0.0.1:8080/__molock

# Target another directory and overwrite customized Molock entries
molock init --agents --dir /path/to/repo --force
```

`molock init --agents` merges `"molock"` into `.mcp.json` and `.agents/mcp_config.json` without removing existing MCP servers (such as `uirapia` or `sumex`). Without `--force`, modified Molock skill files and customized `"molock"` entries are left untouched.

## Security Boundaries

- **Filesystem prohibition over HTTP (`CWE-22`)**: HTTP MCP rejects `config_path`, `openapi_path`, and `output_path`, and pre-checks inline YAML to reject `openapi_specs`, `schema_file`, and `body_file`. `molock_upsert_stub` rejects external file references on every transport.
- **Sensitive header redaction**: `molock_query_requests` and `molock_verify_requests` (including failure `recent_requests`) redact sensitive headers (`authorization`, `proxy-authorization`, `cookie`, `set-cookie`, `x-api-key`, and headers containing `token`, `secret`, `password`, `credential`, `api-key`, `apikey`, or `auth`) to `"<REDACTED>"`.
- **Bounded payloads**: Requests are capped at `1 MiB` (`413` on HTTP; safe drain + `-32600` on stdio), inline YAML/specs at `512 KiB`, tool outputs at `256 KiB`, and journal query `limit` at `200` (default `50`).
- **Network isolation**: Bind `server.admin_port` to loopback or a private network when running in shared environments, because Molock's control plane does not terminate authentication itself. `molock mcp --admin-url` only permits `http`/`https` URLs without query/fragment, disables HTTP redirects, and percent-encodes stub names.
