# Release Notes & Versions

All official Molock releases ship with GitHub Release tarballs, SLSA Level 3 build provenance, signed multi-arch Docker images (`linux/amd64`, `linux/arm64`), and Rust crates on `crates.io`.

## Released Versions

| Version | Release Date | Highlights | Artifacts |
| :--- | :---: | :--- | :--- |
| **[v0.3.0](https://github.com/fike/molock/releases/tag/v0.3.0)** *(Latest)* | 2026-12-08 | OpenAPI 3.x import/validation, async webhook callbacks, chaos fault injection & SSE streaming, proxy & `--record`, admin request journal/verify/state reset, MiniJinja templates, `body_file`, `matchit` router, `admin_prefix` / `admin_port` | [GitHub Release](https://github.com/fike/molock/releases/tag/v0.3.0) · [crates.io](https://crates.io/crates/molock/0.3.0) · [docs.rs](https://docs.rs/molock/0.3.0) · `ghcr.io/fike/molock:0.3.0` |
| **[v0.2.2](https://github.com/fike/molock/releases/tag/v0.2.2)** | 2026-05-25 | Automated `crates.io` publication workflow and expanded crate documentation | [GitHub Release](https://github.com/fike/molock/releases/tag/v0.2.2) · [crates.io](https://crates.io/crates/molock/0.2.2) · [docs.rs](https://docs.rs/molock/0.2.2) · `ghcr.io/fike/molock:0.2.2` |
| **[v0.2.1](https://github.com/fike/molock/releases/tag/v0.2.1)** | 2026-05-23 | Fixed GitHub Release asset upload idempotency (`--clobber`) | [GitHub Release](https://github.com/fike/molock/releases/tag/v0.2.1) · `ghcr.io/fike/molock:0.2.1` |
| **[v0.2.0](https://github.com/fike/molock/releases/tag/v0.2.0)** | 2026-05-21 | Helm chart (`deployment/molock`) and full OpenTelemetry Collector + Jaeger + Prometheus + Grafana stack | [GitHub Release](https://github.com/fike/molock/releases/tag/v0.2.0) · [crates.io](https://crates.io/crates/molock/0.2.0) · [docs.rs](https://docs.rs/molock/0.2.0) · `ghcr.io/fike/molock:0.2.0` |
| **[v0.1.0](https://github.com/fike/molock/releases/tag/v0.1.0)** | 2026-02-21 | Initial release with dynamic routing, stateful counters, delays, OTel tracing/metrics, and SLSA provenance | [GitHub Release](https://github.com/fike/molock/releases/tag/v0.1.0) · [crates.io](https://crates.io/crates/molock/0.1.0) · [docs.rs](https://docs.rs/molock/0.1.0) · `ghcr.io/fike/molock:0.1.0` |

## Installing a Specific Version

Install via Cargo:

```bash
cargo install molock --version 0.3.0
```

Pull the signed multi-arch container image from GHCR:

```bash
docker pull ghcr.io/fike/molock:0.3.0
```

Download and verify the pre-built Linux `x86_64` binary with SLSA Level 3 provenance:

```bash
curl -LO https://github.com/fike/molock/releases/download/v0.3.0/molock-v0.3.0-x86_64-unknown-linux-gnu.tar.gz
curl -LO https://github.com/fike/molock/releases/download/v0.3.0/molock-v0.3.0-x86_64-unknown-linux-gnu.tar.gz.intoto.jsonl
slsa-verifier verify-artifact molock-v0.3.0-x86_64-unknown-linux-gnu.tar.gz \
  --provenance-path molock-v0.3.0-x86_64-unknown-linux-gnu.tar.gz.intoto.jsonl \
  --source-uri github.com/fike/molock \
  --tag-name v0.3.0
```

## Detailed Release Notes

{{#include ../../../CHANGELOG.md:entries}}
