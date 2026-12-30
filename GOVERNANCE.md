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

- **Users & Reporters:** Anyone opening bug reports, reproduction configs, usage questions, or feature/ADR proposals in English via [`.github/ISSUE_TEMPLATE/`](./.github/ISSUE_TEMPLATE/).
- **Contributors:** Anyone submitting a DCO-signed Pull Request linked to an English GitHub Issue that passes repository quality and security gates.
- **Committers & Module Stewards** *(merit-based)*: Regular contributors with a sustained track record of high-quality patches, TDD rigor, and thorough code reviews, nominated by existing maintainers via a public GitHub Issue or ADR.
- **Lead Maintainer (`@fike`):** Holds final tie-breaking decision authority on releases, security advisories, and roadmap prioritization when consensus cannot be reached (enforced via [`.github/CODEOWNERS`](./.github/CODEOWNERS)).

### Current Role Roster & Responsibilities

| Role | Assignee | Responsibilities |
| :--- | :--- | :--- |
| **Lead Maintainer, Security Officer & Release Manager** | Fernando Ike (`@fike`) | Final ADR/architecture approval, GitHub Security Advisory & CVE triage, release tagging, `crates.io` / GHCR publishing, and supply-chain policy (`deny.toml`) oversight. |
| **Committers & Module Stewards** | *Open (merit-based)* | Pull request review, issue triage, rule/server/telemetry maintenance, and module stewardship after sustained quality contributions. |
| **Contributors** | Community & AI-assisted authors | Submitting DCO-signed, issue-linked PRs that follow TDD and pass CI and security checks. |
| **Users & Reporters** | Community | Filing bug reports, feature proposals, usage questions, and private vulnerability disclosures per [`SECURITY.md`](./SECURITY.md). |

### Decision-Making & Consensus

Molock makes decisions transparently in public GitHub Issues and Pull Requests using **asynchronous consensus** without rigid fixed-hour voting clocks:

- **Routine Changes:** Bug fixes, documentation updates, dependency hygiene, and non-breaking enhancements are approved once CI gates pass and a Maintainer completes review.
- **Architectural, Breaking & Governance Changes:** Major architectural shifts, ADRs under [`docs/adr/`](./docs/adr/), breaking schema/API changes, maintainer nominations, and updates to this `GOVERNANCE.md` are discussed openly in a linked GitHub Issue or Pull Request until consensus is reached.
- **Technical Vetoes (`-1`):** Any Committer or Maintainer may block a proposal only with a concrete technical justification grounded in the principles of [Section 1](#1-mission--non-negotiable-principles) (e.g., determinism, hot-path performance, bounded telemetry, security, or Apache-2.0 supply-chain compliance). A veto without technical rationale or an alternative path forward is non-blocking.
- **Tie-Breaking:** When discussion does not reach consensus, tie-breaking authority rests with the **Lead Maintainer** while the project has fewer than three active Maintainers, transitioning to a **simple majority vote of active Maintainers** once three or more Maintainers are active.

### Maintainer Lifecycle, Promotion & Emeritus Status

- **Promotion to Committer / Module Steward:** Active contributors who demonstrate sustained, non-trivial merged Pull Requests, constructive code reviews, consistent TDD/DCO compliance, and respectful collaboration per [`CODE_OF_CONDUCT.md`](./CODE_OF_CONDUCT.md) may be nominated by an existing Maintainer in a public GitHub Issue.
- **Promotion to Maintainer:** Committers with proven stewardship across releases, architectural design ([`docs/adr/`](./docs/adr/)), and security triage may be promoted to Maintainer by consensus of active Maintainers.
- **Annual Activity Review & `Emeritus` Status:** Active Maintainers conduct an **annual review** of maintainer and committer activity (rather than applying an automatic clock). Members who step back or remain inactive over the review period are notified in advance and transitioned to **`Emeritus`** status. To uphold the principle of least privilege, repository write/admin permissions are revoked upon moving to `Emeritus`, while full public attribution is preserved. An `Emeritus` member may request reactivation at any time through an Issue reviewed by active Maintainers.
- **Involuntary Removal:** Maintainers or Committers may be removed immediately by consensus of the remaining Maintainers (or Lead Maintainer) for severe violations of [`CODE_OF_CONDUCT.md`](./CODE_OF_CONDUCT.md), willful circumvention of security/supply-chain controls, or compromised account security.

### Bus-Factor & Access Continuity Plan (`< 7-Day Continuity Guarantee`)

To ensure issue triage, PR merges, and new releases can resume within **7 days** if a primary maintainer becomes unavailable:
- **Escrowed Administrative Continuity:** GitHub repository administrative recovery credentials (`2FA` hardware key backup) and `crates.io` / GHCR succession instructions are maintained in offline encrypted escrow for designated successor access within 7 days.
- **Keyless OIDC Release Attestation:** Official releases generate SLSA Level 3 provenance and container/artifact signatures using ephemeral GitHub OIDC identities ([`.github/workflows/release.yml`](./.github/workflows/release.yml) and [`.github/workflows/docker-publish.yml`](./.github/workflows/docker-publish.yml)), avoiding long-lived private signing keys tied to a single workstation.
- **Complete Public Technical Documentation:** Architectural decisions are recorded in [`docs/adr/`](./docs/adr/), user documentation is built from [`docs/`](./docs/) and [`site/`](./site/), and local/CI verification steps are encoded in [`Makefile`](./Makefile), [`.sumex/pipeline.ts`](./.sumex/pipeline.ts), and [`.github/workflows/`](.github/workflows/).

## 3. Issue-First Engineering & ADR Workflow

1. **English Public Issues First:** All enhancements, bug fixes, and documentation changes start with an English GitHub Issue using [`.github/ISSUE_TEMPLATE/`](./.github/ISSUE_TEMPLATE/) (except suspected security vulnerabilities, which **must** stay private per [`SECURITY.md`](./SECURITY.md)).
2. **ADRs for Design Decisions:** New core dependencies, breaking configuration schema changes, protocol additions, or major architectural trade-offs require an Architecture Decision Record in [`docs/adr/`](./docs/adr/) following [`docs/adr/README.md`](./docs/adr/README.md).
3. **Explicit Issue Linking:** Commits and Pull Requests must reference their tracking issue (`Closes #<id>` or `Refs #<id>`) using [`.github/PULL_REQUEST_TEMPLATE.md`](./.github/PULL_REQUEST_TEMPLATE.md).

## 4. Contribution Integrity, AI Accountability & Anti-Slop Policy

- **Developer Certificate of Origin (DCO):** All commits must be signed off (`git commit -s`), certifying compliance with the [Developer Certificate of Origin v1.1](https://developercertificate.org/) and Apache-2.0 terms.
- **Commit Identity & AI Code Agent Attribution:** Molock enforces the three explicit identity roles documented in [`CONTRIBUTING.md`](./CONTRIBUTING.md#branch-and-commit-protocol). AI Code Agents (guided by [`AGENTS.md`](./AGENTS.md)) have no legal standing under the DCO v1.1, so the submitting human contributor accepts full responsibility for correctness, TDD coverage, security, and dependency licensing (`cargo deny check` via [`deny.toml`](./deny.toml)).
- **Anti-Slop Policy:** Maintainers reserve the right to close without review automated or low-effort AI-generated Pull Requests ("AI slop") where the submitter cannot explain the implementation, bypassed TDD/regression tests, introduced hallucinated APIs, or ignored Issue-First and PR template requirements.
- **Mandatory Quality Gates:** PRs must pass DCO sign-off and SPDX header checks, formatting (`cargo fmt -- --check`), Clippy checks, unit and integration tests, line coverage (`>= 80%` via `cargo llvm-cov`), dependency/license audits (`cargo audit`, `cargo deny check`), and security scans (`uirapia scan .`, `trufflehog`, CodeQL).

## 5. Versioning, Compatibility, Deprecation & MSRV Policy

Molock adheres to [Semantic Versioning 2.0.0](https://semver.org/):

- **Pre-`1.0` (`0.x` series):**
  - Security and bug-fix patches target only the **latest `minor` release line** (currently `0.3.x`).
  - `minor` releases (`0.y.0`) may introduce breaking changes to YAML configuration schemas, CLI flags, or Admin API routes when documented with clear migration notes in [`CHANGELOG.md`](./CHANGELOG.md) and an accompanying ADR.
- **Post-`1.0` (`1.0.0+` series):**
  - Security fixes are maintained for both the **current (`N`)** and **previous (`N-1`)** `minor` release lines.
  - Breaking changes to `config/molock-config.yaml` schema, CLI flags, Admin API endpoints (`/__molock/*`), or public Rust library APIs require a documented ADR in [`docs/adr/`](./docs/adr/) and at least **one `minor` release deprecation period** with warnings before removal in the next `major` release.
- **Minimum Supported Rust Version (MSRV):** MSRV is declared via `rust-version` in [`Cargo.toml`](./Cargo.toml) (to be pinned as part of [#93](https://github.com/fike/molock/issues/93)). Any MSRV bump is treated as a **`minor` release change** (never introduced in a `patch` release) and is recorded in [`CHANGELOG.md`](./CHANGELOG.md).

## 6. Support & Community Channels

- GitHub Discussions is intentionally disabled to keep project history consolidated.
- Usage guidance, support scope, and question intake are governed by [`SUPPORT.md`](./SUPPORT.md), the [Molock Documentation Portal](https://fike.github.io/molock/) ([`site/`](./site/) & [`docs/`](./docs/)), and the [`Question / Usage Help`](./.github/ISSUE_TEMPLATE/question.yml) Issue Form.
- Community conduct across all issues, PRs, and repository interactions is governed by [`CODE_OF_CONDUCT.md`](./CODE_OF_CONDUCT.md).

## 7. Trademark & Naming Policy

In accordance with Section 6 of the [Apache License, Version 2.0](./LICENSE), the license grants permission for source and binary redistribution but does **not** grant trademark rights to the **Molock** name or project branding:

- **Permitted Nominative Use:** Forks, packages, integrations, and articles may state factual compatibility or origin (e.g., *"compatible with Molock"*, *"built for Molock"*, or *"forked from fike/molock"*).
- **Prohibited Endorsement Claims:** Modified builds or third-party services must not redistribute altered binaries, containers, or hosted offerings under the standalone **Molock** name or official branding in a way that implies endorsement by or origin from the upstream Molock project.

## 8. Release Management & Security Disclosure

- **Release Runbook & Changelog:** Release steps, version synchronization, SLSA/Cosign signing, SBOM publishing, and crate/container release procedures are defined in [`RELEASING.md`](./RELEASING.md) and recorded in [`CHANGELOG.md`](./CHANGELOG.md), [`docs/reference/releases.md`](./docs/reference/releases.md), and [`ROADMAP.md`](./ROADMAP.md).
- **Security Policy:** Vulnerability reports and Coordinated Vulnerability Disclosure (CVD) targets are governed by [`SECURITY.md`](./SECURITY.md), [`docs/security/assurance-case.md`](./docs/security/assurance-case.md), and [`docs/security/threat-model.md`](./docs/security/threat-model.md).
- **Contributor Workflow:** Day-to-day setup, TDD expectations, and Pull Request checklists live in [`CONTRIBUTING.md`](./CONTRIBUTING.md).
