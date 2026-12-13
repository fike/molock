# Project Governance (`GOVERNANCE.md`)

<!-- SPDX-License-Identifier: Apache-2.0 -->

**Molock** is an open-source, high-performance HTTP mock server governed in alignment with **The Apache Way** and **OpenSSF Best Practices**. Even while primarily driven by an initial lead maintainer, the project enforces clear architecture, licensing, verification, and issue-tracking standards so human contributors and AI Code Agents can collaborate predictably.

## 1. Mission & Non-Negotiable Principles

1. **Apache-2.0 Forever:** All source code, configuration schemas, Helm charts, agent skills, and documentation are licensed under the [Apache License, Version 2.0](./LICENSE) with zero proprietary or source-available feature gating.
2. **Deterministic Testing & Extreme Performance:** Changes to request matching, templating, traffic recording, fault injection, and admin APIs must preserve deterministic test behavior and low-overhead hot paths.
3. **Observability as a First-Class Citizen:** Server features emit structured logs, OpenTelemetry traces, and Prometheus-compatible metrics without unbounded telemetry cardinality.
4. **Supply-Chain & Verification Hygiene:** Contributions must preserve clean formatting (`cargo fmt`), strict Clippy checks, automated test coverage (`>= 80%` lines via `cargo llvm-cov`), license/advisory policy ([`deny.toml`](./deny.toml)), and static security scanning (`uirapia scan .`).

## 2. Governance Model & Roles

Molock operates under a **Lead Maintainer model with open ADR stewardship** designed to scale naturally as external contributors join:

- **Users & Reporters:** Anyone opening bug reports, reproduction configs, or feature/ADR proposals in English via [`.github/ISSUE_TEMPLATE/`](./.github/ISSUE_TEMPLATE/).
- **Contributors:** Anyone submitting a DCO-signed Pull Request linked to an English GitHub Issue that passes repository quality and security gates.
- **Committers & Module Stewards** *(merit-based)*: Regular contributors with a sustained track record of high-quality patches, TDD rigor, and thorough code reviews, nominated by existing maintainers via a public GitHub Issue or ADR.
- **Lead Maintainer (`@fike`):** Holds final tie-breaking decision authority on releases, security advisories, and roadmap prioritization when consensus cannot be reached (enforced via [`.github/CODEOWNERS`](./.github/CODEOWNERS)).

### Current Role Roster & Responsibilities

| Role | Assignee | Responsibilities |
| :--- | :--- | :--- |
| **Lead Maintainer, Security Officer & Release Manager** | Fernando Ike (`@fike`) | Final ADR/architecture approval, GitHub Security Advisory & CVE triage, release tagging, `crates.io` / GHCR publishing, and supply-chain policy (`deny.toml`) oversight. |
| **Committers & Module Stewards** | *Open (merit-based)* | Pull request review, issue triage, rule/server/telemetry maintenance, and module stewardship after sustained quality contributions. |
| **Contributors** | Community & AI-assisted authors | Submitting DCO-signed, issue-linked PRs that follow TDD and pass CI and security checks. |
| **Users & Reporters** | Community | Filing bug reports, feature proposals, and private vulnerability disclosures per [`SECURITY.md`](./SECURITY.md). |

### Bus-Factor & Access Continuity Plan (`< 7-Day Continuity Guarantee`)

To ensure issue triage, PR merges, and new releases can resume within **7 days** if a primary maintainer becomes unavailable:
- **Escrowed Administrative Continuity:** GitHub repository administrative recovery credentials (`2FA` hardware key backup) and `crates.io` / GHCR succession instructions are maintained in offline encrypted escrow for designated successor access within 7 days.
- **Keyless OIDC Release Attestation:** Official releases generate SLSA Level 3 provenance and container/artifact signatures using ephemeral GitHub OIDC identities ([`.github/workflows/release.yml`](./.github/workflows/release.yml) and [`.github/workflows/docker-publish.yml`](./.github/workflows/docker-publish.yml)), avoiding long-lived private signing keys tied to a single workstation.
- **Complete Public Technical Documentation:** Architectural decisions are recorded in [`docs/adr/`](./docs/adr/), user documentation is built from [`docs/book/`](./docs/book/), and local/CI verification steps are encoded in [`Makefile`](./Makefile), [`.sumex/pipeline.ts`](./.sumex/pipeline.ts), and [`.github/workflows/`](./.github/workflows/).

## 3. Issue-First Engineering & ADR Workflow

1. **English Public Issues First:** All enhancements, bug fixes, and documentation changes start with an English GitHub Issue using [`.github/ISSUE_TEMPLATE/`](./.github/ISSUE_TEMPLATE/) (except suspected security vulnerabilities, which **must** stay private per [`SECURITY.md`](./SECURITY.md)).
2. **ADRs for Design Decisions:** New core dependencies, breaking configuration schema changes, protocol additions, or major architectural trade-offs require an Architecture Decision Record in [`docs/adr/`](./docs/adr/) following [`docs/adr/README.md`](./docs/adr/README.md).
3. **Explicit Issue Linking:** Commits and Pull Requests must reference their tracking issue (`Closes #<id>` or `Refs #<id>`) using [`.github/PULL_REQUEST_TEMPLATE.md`](./.github/PULL_REQUEST_TEMPLATE.md).

## 4. Contribution Integrity & AI Code Agent Accountability

- **Developer Certificate of Origin (DCO):** Commits should be signed off (`git commit -s`), certifying compliance with the [Developer Certificate of Origin v1.1](https://developercertificate.org/) and Apache-2.0 terms.
- **Human Review & Agentic Attribution:** Contributions authored with AI Code Agents (guided by [`AGENTS.md`](./AGENTS.md)) are held to the exact same verification standard; the submitting developer accepts full responsibility for correctness, test coverage, security, and dependency licensing (`cargo deny check` via [`deny.toml`](./deny.toml)).
- **Mandatory Quality Gates:** PRs must pass formatting (`cargo fmt -- --check`), Clippy checks, unit and integration tests, line coverage (`>= 80%` via `cargo llvm-cov`), dependency/license audits (`cargo audit`, `cargo deny check`), and security scans (`uirapia scan .`, `trufflehog`, CodeQL).

## 5. Release Management & Security Disclosure

- **Versioning & Changelog:** Releases adhere to [Semantic Versioning 2.0.0](https://semver.org/) and record all user-visible changes in [`CHANGELOG.md`](./CHANGELOG.md), [`docs/book/src/releases.md`](./docs/book/src/releases.md), and [`ROADMAP.md`](./ROADMAP.md).
- **Security Policy:** Vulnerability reports and Coordinated Vulnerability Disclosure (CVD) targets are governed by [`SECURITY.md`](./SECURITY.md), [`docs/security/assurance-case.md`](./docs/security/assurance-case.md), and [`docs/security/threat-model.md`](./docs/security/threat-model.md).
