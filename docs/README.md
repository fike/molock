# Molock Documentation

<!-- SPDX-License-Identifier: Apache-2.0 -->

Welcome to the official documentation for **Molock** — a single-binary, `73.3 MiB` distroless HTTP mock server in Rust delivering `500k+ req/s` with `<10 MiB` RAM, OpenAPI 3.x mocking, chaos fault injection, SSE streaming, native OpenTelemetry, and built-in MCP.

> Looking for the visual overview and comparative benchmarks? Visit the [Molock Landing Page](../).

## Choose Your Path (Diátaxis)

| Quadrant | Start Here | Purpose |
| :--- | :--- | :--- |
| **Tutorials** | [Quickstart](tutorials/quickstart.md) · [OpenAPI & Traffic Recording](tutorials/openapi-and-recording.md) | Step-by-step hands-on guides to run your first mock |
| **How-To Guides** | [MCP & AI Agents](how-to/mcp-and-agents.md) · [Advanced Mocking](how-to/advanced-mocking.md) · [Admin API](how-to/admin-api.md) · [Observability](how-to/observability.md) | Task-focused recipes for testing, chaos, CI, and agents |
| **Reference** | [Configuration Schema](reference/configuration.md) · [CLI Reference](reference/cli.md) · [Benchmarks](reference/benchmarks.md) · [Release Notes](reference/releases.md) | Authoritative specs, flags, numbers, and release artifacts |
| **Explanation** | [Architecture](explanation/architecture.md) · [Roadmap](explanation/roadmap.md) · [ADRs](adr/README.md) | Design trade-offs, security posture, and future direction |

## Security & Supply-Chain Governance

- [Security Threat Model (STRIDE)](security/threat-model.md)
- [Security Assurance Case](security/assurance-case.md)
- [Architecture Decision Records (ADRs 0000–0006)](adr/README.md)
