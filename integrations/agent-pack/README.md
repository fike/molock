<!-- SPDX-License-Identifier: Apache-2.0 -->
# Molock Agent Pack

Distributable Apache-2.0 skills, specialist subagent, and MCP server configuration for operating **Molock** from AI coding agents.

## Included Assets

| File | Purpose |
| :--- | :--- |
| `skills/molock-openapi-mock/SKILL.md` | Import OpenAPI 3.0/3.1 specs, validate YAML offline, inspect route precedence, and export JSON Schema |
| `skills/molock-chaos-and-sse/SKILL.md` | Configure deterministic `--seed` chaos delays, TCP transport faults, SSE streams, and webhook callbacks |
| `skills/molock-verify-traffic/SKILL.md` | Query/verify captured requests, isolate parallel sessions with `X-Molock-Session`, and manage dynamic stubs |
| `skills/molock-record-replay/SKILL.md` | Proxy upstream APIs, record redacted traffic with `--record`, and replay fixtures offline |
| `agents/molock-mock-architect.md` | Specialist subagent guiding deterministic mock architecture and CI verification |
| `mcp.json` | Least-privilege stdio MCP configuration invoking `molock mcp` |

## Installation

Install the embedded Agent Pack idempotently into your workspace:

```bash
molock init --agents
```

Options:

- `--admin-url <url>`: embed `--admin-url <url>` in the installed `molock` MCP server entry to enable live runtime tools against a running Molock Admin API (or set `MOLOCK_ADMIN_URL` in your environment).
- `--dir <path>`: target workspace directory (defaults to the current working directory).
- `--force`: overwrite modified Molock skill/agent files and replace an existing `molock` entry inside `.mcp.json` and `.agents/mcp_config.json` without removing other MCP servers (such as `uirapia` or `sumex`).

## Security Notes

- The bundled `mcp.json` invokes the local `molock` binary directly over stdio (no remote package fetchers, no shell wrappers, no embedded secrets).
- Sensitive headers (`authorization`, `cookie`, `set-cookie`, `x-api-key`, etc.) are automatically redacted to `<REDACTED>` by Molock's MCP journal and verification tools.
- Over HTTP MCP (`/__molock/mcp`), local filesystem paths and external `schema_file`/`body_file` references are rejected (`CWE-22`).
