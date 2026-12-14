# Adopt MiniJinja Templating, Reverse Proxy Redaction, Chaos Faults, and OpenAPI 3.x Mocking

<!-- SPDX-License-Identifier: Apache-2.0 -->

*   Status: accepted
*   Date: 2026-12-08

## Context and Problem Statement

For `v0.3.0`, Molock needed dynamic response rendering, conditional response selection, JSON Schema request validation, reverse-proxy fallback with record-and-replay YAML generation, OpenAPI 3.x import/mocking, Server-Sent Events (`sse`), TCP/HTTP fault injection, and asynchronous outbound webhook `callbacks`—all without introducing unbounded runtime overhead, arbitrary code execution primitives, or leaked credentials in recorded configs.

## Decision Drivers

- Pre-compile templates and boolean condition expressions at configuration load time for predictable latency and fail-closed startup validation.
- Validate request bodies against JSON Schema Draft specifications before matching a rule.
- Redact sensitive credentials by default when recording upstream traffic (`--record`).
- Keep dependencies Apache-2.0/MIT/BSD compliant (`deny.toml`) and free of `unsafe` runtime scripting engines.

## Considered Options

- **Option 1: Ad-hoc string substitution + custom YAML/JSON generators**: Brittle, lacks conditionals/loops/filters, and cannot safely parse complex OpenAPI 3.x `$ref` schemas.
- **Option 2: Pre-compiled `minijinja` templates + dedicated `CompiledCondition` parser + `jsonschema` validator + `reqwest` proxy/callback engine + `OpenApiImporter`**: Uses battle-tested, sandboxed crates with load-time syntax compilation and explicit fail-closed defaults.

## Decision Outcome

Chosen option: **Option 2**, implemented across `src/rules/template.rs`, `src/rules/condition.rs`, `src/rules/mod.rs`, `src/server/proxy.rs`, `src/server/callback.rs`, and `src/config/openapi_import.rs`.

### Consequences

- **Good**: Invalid MiniJinja syntax, invalid `CompiledCondition` expressions, invalid `jsonschema` definitions, and invalid `body_file` / `openapi_specs` paths fail at load time before traffic is served.
- **Good**: `TrafficRecorder` (`--record`) automatically redacts sensitive headers (`authorization`, `cookie`, `set-cookie`, `x-api-key`, and related auth headers) to `<REDACTED>` by default, mitigating `CWE-200` / `CWE-532`.
- **Good**: Fault injection (`empty_response`, `malformed_chunk`, `truncated_body`, `slow_drip`), incremental `sse` streams, and W3C `traceparent`-propagating async `callbacks` share deterministic, observable execution paths.
- **Bad**: Adds `minijinja`, `jsonschema`, and `reqwest` to the dependency graph (`deny.toml`), and requires explicit operator network isolation when configuring untrusted outbound `proxy.target_url` or `callbacks` URLs (`docs/security/threat-model.md`).
