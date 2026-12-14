# Use `matchit` Radix-Tree Routing, `ArcSwap` Hot-Reload, and `serde-saphyr` YAML Parsing

<!-- SPDX-License-Identifier: Apache-2.0 -->

*   Status: accepted
*   Date: 2026-12-08

## Context and Problem Statement

In Molock `v0.1.x`–`v0.2.x`, incoming mock route matching scanned configured endpoints linearly, hot-reload handling needed lock-free propagation to worker threads without resetting per-endpoint stateful counters, and YAML configuration parsing relied on `serde_yaml`, which had been archived upstream. As Molock scaled to larger OpenAPI-derived endpoint sets and high-concurrency CI/CD benchmarks, we needed sub-linear route dispatch, lock-free live rule updates, and an actively maintained YAML 1.2 parser.

## Decision Drivers

- Maintain $O(\text{path length})$ route lookup latency without heap allocations on static/parameterized hot paths.
- Support lock-free hot-reload swaps of `RuleEngine` while preserving `StateManager` counters.
- Replace unmaintained `serde_yaml` with an actively maintained, Apache-2.0-compatible YAML crate (`deny.toml`).
- Preserve deterministic endpoint precedence (static > parameterized > wildcard > custom regex constraints).

## Considered Options

- **Option 1: Keep linear scanning + `RwLock<RuleEngine>` + `serde_yaml`**: Simple, but degrades with endpoint count, introduces read-side lock contention, and keeps an unmaintained YAML parser.
- **Option 2: `matchit` radix-tree router + `ArcSwap<RuleEngine>` + `serde-saphyr`**: Zero-lock atomic engine swaps, radix-tree route indexing in `RuleMatcher` (with explicit fallback buckets for `path_regex` and edge patterns), and active YAML parsing/serialization via `serde-saphyr`.

## Decision Outcome

Chosen option: **Option 2 (`matchit` + `ArcSwap<RuleEngine>` + `serde-saphyr`)**, implemented in `src/rules/matcher.rs`, `src/server/app.rs`, and `src/config/loader.rs` (shipped in `v0.3.0`).

### Consequences

- **Good**: Per-HTTP-method `matchit::Router<Vec<usize>>` indexes routes cleanly while deterministic precedence sorting and fallback lists keep `path_regex`, `headers_regex`, and `query_regex` constraints working consistently.
- **Good**: `ArcSwap<RuleEngine>` allows `--hot-reload` to swap compiled rules atomically without taking mutexes across `.await` points, while keeping `StateManager` counters intact across reloads.
- **Good**: Removing `serde_yaml` eliminates an unmaintained supply-chain dependency (`cargo deny check` / `cargo audit`).
- **Bad**: `matchit` syntax constraints require maintaining separate `custom_regex_indices` and fallback buckets for routes whose regex or parameter syntax cannot be directly inserted into the radix tree.
