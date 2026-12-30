---
name: oss-maintainer
description: >-
  Open Source governance and coordination workflow for Molock. Use this skill
  when triaging or authoring GitHub Issues, writing Architecture Decision Records
  (docs/adr/), preparing releases or changelogs, or verifying OpenSSF/supply-chain
  governance compliance.
---

# OSS Maintainer Skill

This skill defines Molock's unified **GitHub Issue-First** Open Source workflow for both human contributors and AI Code Agents (legacy `.beads/` tracking is retired).

## 1. Open Source Governance Principles

- **Public Source of Truth**: GitHub Issues (`.github/ISSUE_TEMPLATE/`), Pull Requests (`.github/PULL_REQUEST_TEMPLATE.md`), `GOVERNANCE.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `ROADMAP.md`, and ADRs (`docs/adr/`) are the authoritative record for contributors and users.
- **No Corporate Agile Overhead**: Do not introduce sprint rituals, story points, or internal-only PRDs in GitHub Issues. Keep issues focused on engineering problems, technical scope, and verifiable acceptance criteria.

## 2. GitHub Issue Structure & Labels

When creating or triaging issues in `fike/molock`, use `.github/ISSUE_TEMPLATE/` (`bug_report.yml` or `feature_request.yml`) in clear English with:

- **Problem Statement / Motivation**: What bug, bottleneck, or missing capability exists.
- **Technical Scope**: Affected modules (`src/config/`, `src/rules/`, `src/server/`, `src/telemetry/`, `deployment/`, `docs/`) and design constraints.
- **Acceptance Criteria**: Checklist (`- [ ] ...`) of verifiable behaviors and test requirements.

Use standard repository labels:
- `bug`, `enhancement`, `documentation`, `good first issue`, `help wanted`, `question`, `duplicate`, `invalid`, `wontfix`.

*(Never file suspected security vulnerabilities in public issues — follow `SECURITY.md` via GitHub Private Vulnerability Reporting.)*

## 3. Architecture Decision Records (`docs/adr/`)

Create a new ADR under `docs/adr/` whenever a change introduces:
- A new core dependency (`deny.toml` check required) or protocol support (e.g., proxy mode, SSE/gRPC/MCP, template/expression engine).
- Breaking changes to `config/molock-config.yaml` schema or HTTP/OpenAPI contracts.
- Major concurrency, routing, or telemetry architecture trade-offs.

Follow the format in [docs/adr/README.md](../../../docs/adr/README.md).

## 4. Release & PR Hygiene

- Reference GitHub issues in Pull Requests using `Closes #<id>` (or `Refs #<id>` for partial phases).
- Follow [Conventional Commits](https://www.conventionalcommits.org/) (`feat:`, `fix:`, `docs:`, `chore:`, `refactor:`, `test:`) with DCO sign-off (`git commit -s`).
- Ensure `CHANGELOG.md`, `ROADMAP.md`, `docs/`, `site/`, and `config/molock-config.yaml` stay aligned with shipped changes.
- Verify supply-chain hygiene (`cargo deny check`, `cargo audit`, `uirapia scan .`) before tagging or merging releases.
