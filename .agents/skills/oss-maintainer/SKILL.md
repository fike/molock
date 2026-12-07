---
name: oss-maintainer
description: >-
  Open Source governance and coordination workflow for Molock. Use this skill
  when triaging or authoring GitHub Issues, writing Architecture Decision Records
  (docs/adr/), preparing releases or changelogs, or syncing GitHub Issues with
  the local Beads (bd) task graph for AI coding agents.
---

# OSS Maintainer Skill

This skill defines Molock's Open Source project workflow, separating public
community collaboration on GitHub from internal AI agent task coordination
via **Beads (`bd`)**.

## 1. Open Source Governance Principles

- **Public Source of Truth**: GitHub Issues, Pull Requests, `ROADMAP.md`, and
  ADRs (`docs/adr/`) are the authoritative record for contributors and users.
- **No Corporate Agile Overhead**: Do not introduce sprint rituals, story points,
  or internal-only PRDs in GitHub Issues. Keep issues focused on engineering
  problems, technical scope, and verifiable acceptance criteria.

## 2. GitHub Issue Structure & Labels

When creating or triaging issues in `fike/molock`, write in clear English using:

- **Problem Statement / Motivation**: What bug, bottleneck, or missing capability exists.
- **Technical Scope**: Affected modules (`src/config/`, `src/rules/`, `src/server/`, `src/telemetry/`) and design constraints.
- **Acceptance Criteria**: Checklist (`- [ ] ...`) of verifiable behaviors and test requirements.

Use standard repository labels:
- `bug`, `enhancement`, `documentation`, `good first issue`, `help wanted`, `question`, `duplicate`, `invalid`, `wontfix`.

## 3. Architecture Decision Records (`docs/adr/`)

Create a new ADR under `docs/adr/` whenever a change introduces:
- A new core dependency or protocol support (e.g., proxy mode, SSE/gRPC, template/expression engine).
- Breaking changes to `config/molock-config.yaml` schema or HTTP/OpenAPI contracts.
- Major concurrency, routing, or telemetry architecture trade-offs.

Follow the format in [docs/adr/README.md](../../../docs/adr/README.md).

## 4. AI Agent Self-Management via Beads (`bd`)

While **GitHub Issues** are the public contract, AI Code Agents use **Beads (`bd`)**
locally to manage execution order, technical blockers, and cross-session memory:

```bash
# Discover unblocked work or inspect blockers
bd ready
bd blocked
bd show <bd-id>

# Mirror a GitHub Issue into Beads when needed
bd create --title="[GH#<id>] <Short Title>" \
  --description="GitHub Issue: https://github.com/fike/molock/issues/<id>" \
  --type=bug|feature|task --priority=2

# Wire technical prerequisites (issue depends on prerequisite)
bd dep add <bd-id> <prerequisite-bd-id>

# Claim before coding, record durable findings, and close when PR is ready
bd update <bd-id> --claim
bd remember "<concise architectural insight or root cause>"
bd close <bd-id> --reason="Resolved in PR #<pr-number>"
```

> **Note**: Never run `bd edit` (it opens an interactive editor and blocks agents).
> Always pass `--title`, `--description`, `--notes`, or `--design` inline.

## 5. Release & PR Hygiene

- Reference GitHub issues in Pull Requests using `Closes #<id>`.
- Follow [Conventional Commits](https://www.conventionalcommits.org/) (`feat:`, `fix:`, `docs:`, `chore:`, `refactor:`, `test:`).
- Ensure `CHANGELOG.md` / release notes and `config/molock-config.yaml` stay aligned with shipped changes.
