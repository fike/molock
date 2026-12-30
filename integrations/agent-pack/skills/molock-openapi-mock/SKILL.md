---
name: molock-openapi-mock
description: "Imports OpenAPI 3.0/3.1 YAML or JSON specifications into Molock mock configurations, validates YAML offline, inspects compiled route precedence, and exports Draft 2020-12 JSON Schema."
license: Apache-2.0
---

# Molock OpenAPI Mocking & Offline Diagnostics

Use this skill when generating, refactoring, or validating Molock YAML mock configurations from OpenAPI 3.x specs.

## Workflow

1. **Import an OpenAPI 3.0 / 3.1 Spec**:
   - CLI: `molock import --openapi ./openapi.yaml --output ./molock.yaml`
   - MCP (stdio): `molock_import_openapi` with `openapi_path` and optional `output_path`
   - MCP (HTTP or stdio): `molock_import_openapi` with inline `spec`
   - Direct startup inclusion: list spec paths under top-level `openapi_specs:` in YAML when you want Molock to expand routes automatically on startup and `--hot-reload`.

2. **Validate Offline (Zero Sockets Bound)**:
   - CLI (human-readable): `molock validate --config ./molock.yaml`
   - CLI (CI gate JSON): `molock validate --config ./molock.yaml --format json`
   - MCP: `molock_validate_config` (`config_path` on stdio, or inline `yaml` on any transport)
   - Over HTTP MCP, external file references (`openapi_specs`, `schema_file`, `body_file`) are blocked (`CWE-22`); inline `schema` and `body` instead.

3. **Inspect Effective Route Precedence**:
   - CLI: `molock routes --config ./molock.yaml` (or `--format json`)
   - MCP: `molock_list_endpoints` (pass `config_path`/`yaml` for offline inspection, or omit arguments against a live server)
   - Confirm exact static paths rank above parameterized paths (`:id`) and wildcard catch-alls (`/*`), and verify regex/schema constraints match intended traffic.

4. **Export Editor JSON Schema**:
   - CLI: `molock schema --output ./molock-config.schema.json`
   - Reference the exported Draft 2020-12 schema in YAML editors for autocomplete and structural checks.
