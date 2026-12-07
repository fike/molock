# Molock — Agent Guide

Molock is a high-performance HTTP mock server for CI/CD and testing, written in
Rust (actix-web, tokio, OpenTelemetry). This file is the **single source of
instructions for every AI coding agent** in this repository. Tool-specific
files (`CLAUDE.md`, `GEMINI.md`, `.aider.conf.yml`) only point here — edit rules
in this file, not in them.

## Commands

Run from the repository root. CI runs the first four; treat `clippy` warnings
as errors (`-D warnings`).

```bash
cargo fmt -- --check                              # format check (fix: cargo fmt --all)
cargo clippy --all-targets --all-features -- -D warnings  # lint (make lint)
cargo test --all-features -- --test-threads=1     # unit + integration tests
cargo build --release                             # release build (make build)

cargo test --all-features --lib                   # unit tests only (fast loop)
make test-coverage                                # coverage with tarpaulin (HTML report)
make lint-pedantic                                # clippy::pedantic code-smell scan
make security                                     # Uirapia AppSec scan (SAST, Secrets, Reachable SCA, IaC)
make dev                                          # run locally with config/molock-config.yaml
make pre-push                                     # fmt + lint + test-full (needs Docker)
```

Features: `otel` (default) and `hot-reload` (pulls in `notify`).

## Project Map

```
src/
├── main.rs, lib.rs   # CLI entry point (clap) and library root
├── config/           # types.rs (config schema), loader.rs (load + validate)
├── rules/            # matcher.rs (matching), executor.rs (responses), state.rs
├── server/           # app.rs (routes), handlers.rs, openapi.rs (utoipa + Swagger UI)
├── telemetry/        # OpenTelemetry tracer, metrics, attributes
└── utils/            # helper utilities
tests/                # integration tests (#[actix_web::test]) + validate_observability.sh
config/               # example and benchmark configs (molock-config.yaml is the default)
deployment/           # Dockerfiles, docker-compose stack, Helm chart (deployment/molock)
docs/                 # docs/book (mdBook), docs/adr, docs/agents (deep dives for agents)
.agents/skills/       # workspace agent skills (SKILL.md + scripts); .claude/skills links here
```

## Boundaries

**Always**
- **Branch Protocol (CRITICAL)**: Never commit or push directly to `main`.
  Always create a branch named `<type>/<short-description>` (`feature/`, `fix/`,
  `docs/`, `chore/`, `refactor/`, `test/`), verify with `git branch --show-current`
  before committing, and merge via Pull Request (`Closes #<GH-ID>`).
- **TDD First**: Write a failing test before implementing a feature or fixing a bug.
- **Verify Locally**: Run `cargo fmt -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`,
  and `cargo test --all-features` before finishing, reporting exact observed results.
- Keep changes minimal and focused; update docs and example config when behavior changes.

**Ask first**
- Adding a new dependency or a new crate feature (justify it; prefer minimal features).
- Breaking changes to `src/config/types.rs` or HTTP/OpenAPI contracts.
- Changing version, release workflows, crates.io publication, or `.github/workflows/`.

**Never**
- Commit or push to `main` (enforced by `no-commit-to-branch` pre-commit hook).
- Skip hooks or checks (`--no-verify`, silencing clippy with `#[allow(...)]`, `#[ignore]` on failing tests).
- Alter test assertions just to pass, or delete tests to inflate coverage.
- Commit secrets (tokens, keys, credentials); local values belong in `.env`.
- Edit generated output (`target/`, `tarpaulin-report.html`, `docs/book/book/`).

## Code Conventions

- `rustfmt` defaults (4 spaces, max width 100, trailing commas); clippy clean (`-D warnings`).
- Naming: `snake_case` functions/modules, `PascalCase` types, `SCREAMING_SNAKE_CASE` constants.
- Errors: `anyhow::Result` + `.context(...)` in application code; `thiserror::Error` for
  library/core domain errors; map cleanly to HTTP responses without leaking internals.
- Async: no blocking I/O in async contexts; handle errors in `tokio::spawn` tasks.
- Shared state: `Arc` for read-only data, `RwLock`/`Mutex`/`DashMap`/`ArcSwap` for shared state.
- Document every public item with `///` comments, including `# Errors` and `# Panics`.

## Testing (TDD)

- **New features / Bug fixes**: Red (failing test) → Green (minimal code) → Refactor.
- **Untested legacy code**: Add characterization tests before modifying it.
- Unit tests live in `#[cfg(test)]` inside the same file; integration tests in `tests/`.
- Coverage: ≥ 80% lines per module, target ≥ 90% for new code (`make test-coverage`).
- Scan gaps with `.agents/skills/core-engineering/scripts/find_untested_functions.sh`.

## Workspace Skills

Skills live in `.agents/skills/` (symlinked at `.claude/skills`):
- `core-engineering`: TDD/XP enforcement, SPDX license headers, untested function scan.
- `code-quality`: Safe refactoring, Rust idioms, `clippy::pedantic` smell scan.
- `incident-response`: Structured OODA-loop debugging and log signal inspection.
- `oss-maintainer`: GitHub Issues triage, ADRs (`docs/adr/`), releases, and Beads coordination.
- `uirapia-scan-guard`, `uirapia-smart-triage`, `uirapia-safe-remediate`, `uirapia-audit-agentic-config`: AppSec pre-commit diff guard, reachable SCA triage, safe remediation, and MCP/skills auditing (backed by `.mcp.json` / `uirapia mcp`).

## Common Tasks

- **New rule type**: `src/config/types.rs` → `src/rules/matcher.rs` → `src/rules/executor.rs` → tests → `config/molock-config.yaml`.
- **Config schema change**: `src/config/types.rs` + validation in `src/config/loader.rs` → example config.
- **New endpoint**: `src/server/handlers.rs` → `src/server/app.rs` → `src/server/openapi.rs` → tests.
- **Telemetry change**: `src/telemetry/` → verify with `docs/agents/observability.md`.

## Deeper Docs

- Observability stack: [docs/agents/observability.md](docs/agents/observability.md)
- TDD protocol: [.agents/skills/core-engineering/references/tdd-guide.md](.agents/skills/core-engineering/references/tdd-guide.md)
- Security practices: [.agents/skills/core-engineering/references/security.md](.agents/skills/core-engineering/references/security.md)
- Contributing guide: [.agents/skills/core-engineering/references/contributing.md](.agents/skills/core-engineering/references/contributing.md)
- Rust idioms: [.agents/skills/code-quality/references/rust-idioms.md](.agents/skills/code-quality/references/rust-idioms.md)
- Architecture decisions: [docs/adr/](docs/adr/)

## Open Source Governance & Beads (`bd`)

- **Public Truth**: **GitHub Issues**, **Pull Requests**, and **ADRs** (`docs/adr/`) are the
  authoritative public contract for human contributors and releases.
- **AI Agent Self-Management**: AI Code Agents use **Beads (`bd`)** locally to coordinate
  task execution, technical dependency graphs, and durable cross-session insights.

<!-- BEGIN BEADS INTEGRATION v:1 profile:minimal hash:7510c1e2 -->
## Beads Issue Tracker

This project uses **bd (beads)** for issue tracking. Run `bd prime` to see full workflow context and commands.

### Quick Reference

```bash
bd ready              # Find available work
bd show <id>          # View issue details
bd update <id> --claim  # Claim work
bd close <id>         # Complete work
```

### Rules

- Use `bd` for ALL task tracking — do NOT use TodoWrite, TaskCreate, or markdown TODO lists
- Run `bd prime` for detailed command reference and session close protocol
- Use `bd remember` for persistent knowledge — do NOT use MEMORY.md files

**Architecture in one line:** issues live in a local Dolt DB; sync uses `refs/dolt/data` on your git remote; `.beads/issues.jsonl` is a passive export. See https://github.com/gastownhall/beads/blob/main/docs/SYNC_CONCEPTS.md for details and anti-patterns.

## Session Completion

**When ending a work session**, you MUST complete ALL steps below. Push your **feature/fix branch** (never `main`) and open/update a Pull Request when code changes were made.

**MANDATORY WORKFLOW:**

1. **File issues for remaining work** - Create issues in `bd` (and GitHub Issues for public scope)
2. **Run quality gates** (if code changed) - Tests, linters, builds
3. **Update issue status** - Close finished work, update in-progress items
4. **PUSH FEATURE BRANCH TO REMOTE** - Never push to `main`:
   ```bash
   git branch --show-current   # MUST NOT be main
   git push -u origin HEAD
   git status
   ```
5. **Clean up** - Clear stashes, prune remote branches
6. **Verify** - All changes committed AND pushed to the feature branch
7. **Hand off** - Provide context for next session
<!-- END BEADS INTEGRATION -->
