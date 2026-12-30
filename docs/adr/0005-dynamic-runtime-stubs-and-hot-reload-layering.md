# Dynamic Runtime Stubs (`/__molock/endpoints`) and Hot-Reload Layering

<!-- SPDX-License-Identifier: Apache-2.0 -->

*   Status: accepted
*   Date: 2026-12-30

## Context and Problem Statement

Building on ADR `0003` (control-plane isolation via `admin_prefix` and `admin_port`), E2E test suites, parallel CI jobs, and AI-agent loops need to register, update, and remove per-test mock overrides over HTTP without mutating YAML files on disk or waiting for hot-reload filesystem debouncing.

However, `reload_rules_and_proxy_from_file` previously replaced the entire `ArcSwap<RuleEngine>` directly from disk YAML. Mutating the compiled `RuleEngine` in place would cause any subsequent `--hot-reload` event to silently wipe runtime stubs. In addition, allowing HTTP callers to submit `schema_file` or `body_file` fields would introduce arbitrary local file read risks (`CWE-22`).

## Decision Drivers

- Keep the mock hot path lock-free (`ArcSwap<RuleEngine>` reads, zero locking during request matching/execution).
- Ensure dynamic runtime stubs survive `--hot-reload` disk changes and preserve `StateManager` counters and `ChaosRng` seeds.
- Prevent invalid stub payloads from disrupting active routes.
- Eliminate arbitrary local file reads (`CWE-22`) and unbounded memory growth (`CWE-400`) on HTTP-submitted stubs.

## Considered Options

- **Option 1: Mutate `ArcSwap<RuleEngine>` directly from disk YAML + HTTP handlers**: Rejected because `--hot-reload` wipes dynamic stubs silently.
- **Option 2: Layered `DynamicStubStore` separating base YAML endpoints from dynamic runtime stubs**: Store `base_endpoints: Vec<Endpoint>` and `dynamic_stubs: BTreeMap<String, Endpoint>`, validate HTTP stubs up front (rejecting external file references), compile a complete candidate `RuleEngine` before mutating state, and swap atomically via `ArcSwap<RuleEngine>`.

## Decision Outcome

Chosen option: **Option 2**, implemented in `src/rules/stubs.rs` (`DynamicStubStore`, `validate_dynamic_stub`, `DEFAULT_MAX_DYNAMIC_STUBS = 1000`) and exposed in `src/server/handlers.rs` / `src/server/app.rs` under `{admin_prefix}/endpoints` (and `/endpoints` on `server.admin_port`).

### Consequences

- **Good**: Hot-path request handling remains lock-free via `ArcSwap<RuleEngine>`.
- **Good**: Dynamic stubs override same-specificity base routes (and same-name base entries without duplicate-name errors), survive `--hot-reload`, and deleting an override cleanly restores the latest base YAML route.
- **Good**: `schema_file`, response `body_file`, and callback `body_file` are rejected before `ConfigLoader::validate_endpoint` runs (`CWE-22`), payload sizes are bounded by `server.max_request_size`, and stub counts are capped at `DEFAULT_MAX_DYNAMIC_STUBS` (`1000`).
- **Bad**: Dynamic stubs live in memory only and do not persist across process restarts (intentional for ephemeral CI/E2E runs). Operators should isolate the control plane using `server.admin_port` in shared environments.
