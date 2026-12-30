# Release Notes & Versions

All official Molock releases ship with GitHub Release tarballs, SLSA Level 3 build provenance, signed multi-arch Docker images (`linux/amd64`, `linux/arm64`), and Rust crates on `crates.io`.

## Released Versions

| Version | Release Date | Artifacts |
| :--- | :---: | :--- |
| **[v0.4.1](https://github.com/fike/molock/releases/tag/v0.4.1)** *(Latest)* | 2026-12-30 | [GitHub Release](https://github.com/fike/molock/releases/tag/v0.4.1) · [crates.io](https://crates.io/crates/molock/0.4.1) · [docs.rs](https://docs.rs/molock/0.4.1) · `ghcr.io/fike/molock:0.4.1` |
| **[v0.4.0](https://github.com/fike/molock/releases/tag/v0.4.0)** | 2026-12-30 | [GitHub Release](https://github.com/fike/molock/releases/tag/v0.4.0) · `ghcr.io/fike/molock:0.4.0` (container only; GitHub assets and crate superseded by `v0.4.1` due to Immutable Releases upload bug) |
| **[v0.3.0](https://github.com/fike/molock/releases/tag/v0.3.0)** | 2026-12-08 | [GitHub Release](https://github.com/fike/molock/releases/tag/v0.3.0) · [crates.io](https://crates.io/crates/molock/0.3.0) · [docs.rs](https://docs.rs/molock/0.3.0) · `ghcr.io/fike/molock:0.3.0` |
| **[v0.2.2](https://github.com/fike/molock/releases/tag/v0.2.2)** | 2026-05-25 | [GitHub Release](https://github.com/fike/molock/releases/tag/v0.2.2) · [crates.io](https://crates.io/crates/molock/0.2.2) · [docs.rs](https://docs.rs/molock/0.2.2) · `ghcr.io/fike/molock:0.2.2` |
| **[v0.2.1](https://github.com/fike/molock/releases/tag/v0.2.1)** | 2026-05-23 | [GitHub Release](https://github.com/fike/molock/releases/tag/v0.2.1) · `ghcr.io/fike/molock:0.2.1` (GitHub asset patch; no crate publish) |
| **[v0.2.0](https://github.com/fike/molock/releases/tag/v0.2.0)** | 2026-05-21 | [GitHub Release](https://github.com/fike/molock/releases/tag/v0.2.0) · [crates.io](https://crates.io/crates/molock/0.2.0) · [docs.rs](https://docs.rs/molock/0.2.0) · `ghcr.io/fike/molock:0.2.0` |
| **[v0.1.0](https://github.com/fike/molock/releases/tag/v0.1.0)** | 2026-02-21 | [GitHub Release](https://github.com/fike/molock/releases/tag/v0.1.0) · [crates.io](https://crates.io/crates/molock/0.1.0) · [docs.rs](https://docs.rs/molock/0.1.0) · `ghcr.io/fike/molock:0.1.0` |

## Verify SLSA Level 3 Release Binaries

`v0.4.0+` releases publish both `x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu` tarballs verified against a multi-subject `multiple.intoto.jsonl` provenance file:

```bash
ARCH=x86_64  # or aarch64
curl -LO "https://github.com/fike/molock/releases/download/v0.4.1/molock-v0.4.1-${ARCH}-unknown-linux-gnu.tar.gz"
curl -LO "https://github.com/fike/molock/releases/download/v0.4.1/multiple.intoto.jsonl"
slsa-verifier verify-artifact "molock-v0.4.1-${ARCH}-unknown-linux-gnu.tar.gz" \
  --provenance-path multiple.intoto.jsonl \
  --source-uri github.com/fike/molock \
  --tag-name v0.4.1
```

## Detailed Release Notes

{{#include ../../CHANGELOG.md:entries}}
