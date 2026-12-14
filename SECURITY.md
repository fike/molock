# Security Policy

<!-- SPDX-License-Identifier: Apache-2.0 -->

Molock parses untrusted YAML mock configurations, OpenAPI 3.x specifications, JSON Schemas, MiniJinja templates, HTTP request payloads, and proxy responses. Security vulnerabilities in Molock itself—or in its container, Helm, or CI/CD supply chain—are treated as **P0 priorities**.

## Supported Versions

Per [`GOVERNANCE.md`](./GOVERNANCE.md#5-versioning-compatibility-deprecation--msrv-policy):
- **Pre-`1.0` (`0.x`):** Security updates target the latest `minor` release line (`0.3.x`).
- **Post-`1.0` (`1.0.0+`):** Security updates target both the current (`N`) and previous (`N-1`) `minor` release lines.

| Version | Supported |
| :--- | :--- |
| `0.3.x` / `main` | Yes |
| `< 0.3.0` | Security upgrade to `0.3.x` recommended |

## Coordinated Vulnerability Disclosure (CVD)

**Do not open public GitHub issues for suspected security vulnerabilities.**

Please report vulnerabilities privately via **[GitHub Security Advisories (Private Vulnerability Reporting)](https://github.com/fike/molock/security/advisories/new)** on the Molock repository. If GitHub Private Vulnerability Reporting is unavailable, email [fike@maburix.com](mailto:fike@maburix.com) directly or consult our machine-readable [RFC 9116 `security.txt`](https://fike.github.io/molock/.well-known/security.txt). Please include:
1. Affected component (e.g., CLI, HTTP mock server, admin API `/__molock/*`, YAML/OpenAPI config loader, MiniJinja template/condition engine, proxy/recorder, callback executor, or container/Helm manifests).
2. Minimal reproduction steps or payload (configuration snippet, OpenAPI document, or HTTP request sequence).
3. Impact assessment (e.g., crash/DoS, path traversal, SSRF, header/secret leakage in recorded configs or logs, unbounded memory allocation, or authentication/network exposure).

### Response Targets (OpenSSF Aligned)
- **Acknowledgement:** within **48 hours**.
- **Triage & Severity Confirmation:** within **5 business days**.
- **Fix & Coordinated Advisory / CVE Publication:** target **14–30 days** depending on complexity.

### Vulnerability Response & Patch Workflow
1. **Intake & Private Acknowledgement (`<= 48 hours`):** Reports submitted via [GitHub Private Vulnerability Reporting](https://github.com/fike/molock/security/advisories/new) or [fike@maburix.com](mailto:fike@maburix.com) remain confidential within a private GitHub Security Advisory workspace.
2. **Triage & Impact Assessment (`<= 5 business days`):** Maintainers reproduce the issue, identify affected versions and deployment surfaces, classify severity (`CWE` / `CVSS`), and confirm remediation scope.
3. **Private Remediation & Regression Testing:** Fixes and automated regression tests are prepared in the private advisory fork without premature public disclosure.
4. **Coordinated Release, Advisory Publication & Signed Artifacts:** Upon release, Molock publishes patched `crates.io` crates, multi-arch GHCR container images signed with Sigstore Cosign, and release archives with SPDX/CycloneDX SBOMs, SLSA Level 3 provenance, and `SHA256SUMS`, publishes the GitHub Security Advisory / `CVE`, and documents fixes in [`CHANGELOG.md`](./CHANGELOG.md).

### Reporter Credit & Recognition Policy
Molock publicly credits security researchers by name or handle in the published GitHub Security Advisory, [`CHANGELOG.md`](./CHANGELOG.md), and GitHub Release Notes for resolved reports, unless anonymity is requested.

## Security Architecture & Supply-Chain Posture

See [`docs/security/assurance-case.md`](./docs/security/assurance-case.md) and [`docs/security/threat-model.md`](./docs/security/threat-model.md) for Molock's formal Security Assurance Case and STRIDE threat model.

- **Recorder Secret Redaction:** `--record` redacts sensitive headers (`authorization`, `cookie`, `set-cookie`, `x-api-key`, and related auth headers) by default when generating replay configurations.
- **Control Plane Isolation:** Admin endpoints (`/__molock/*`) support an isolated `admin_port` listener and configurable `admin_prefix` so CI/control-plane routes do not need to be exposed on the same port as mock traffic.
- **Bounded Configuration & Supply Chain:** Supply-chain policies are enforced via [`deny.toml`](./deny.toml) (`cargo-deny`), `cargo-audit`, [`.cargo/audit.toml`](./.cargo/audit.toml), Uirapia AppSec (`uirapia scan .`), TruffleHog secret scanning, GitHub CodeQL, OpenSSF Scorecard, and SHA-pinned GitHub Actions workflows.
- **Deployment Hardening:** Non-root container image defaults, pinned release checksums verified by [`install.sh`](./install.sh), GitHub Immutable Releases, and SLSA Level 3 provenance verification ([`.github/workflows/slsa-verify.yml`](./.github/workflows/slsa-verify.yml)).
