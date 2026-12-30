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
make test-coverage                                # coverage with cargo-llvm-cov (>= 80% lines)
make lint-pedantic                                # clippy::pedantic code-smell scan
make security                                     # Uirapia AppSec scan (SAST, Secrets, Reachable SCA, IaC)
cargo deny check                                  # license, advisory & source supply-chain check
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
docs/                 # Diátaxis mdBook (tutorials, how-to, reference, explanation, security, adr)
site/                 # Technical Dossier landing page, assets, theme, and .well-known/security.txt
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
- Edit generated output (`target/`, `coverage/`, `.site-dist/`).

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
- `oss-maintainer`: GitHub Issue-First workflow, ADRs (`docs/adr/`), governance, and releases.
- `uirapia-scan-guard`, `uirapia-smart-triage`, `uirapia-safe-remediate`, `uirapia-audit-agentic-config`, `uirapia-supply-chain-sbom`, `uirapia-custom-rule-author` (+ read-only subagent `.agents/subagents/uirapia-appsec-reviewer.md`): Uirapia `v0.4.0` AppSec pre-commit diff guard, SSVC v2.1 / reachable SCA triage, safe remediation, MCP/skills/IaC/Sumex auditing, CycloneDX/OpenVEX/OCI supply-chain audits, and declarative YAML custom rule authoring (backed by `.mcp.json` / `uirapia mcp`).

After editing `AGENTS.md` or `.agents/`, run `./scripts/sync-agents.sh` to regenerate projected multi-agent adapters (enforced in CI via `./scripts/sync-agents.sh --check`).

## Common Tasks

- **New rule type**: `src/config/types.rs` → `src/rules/matcher.rs` → `src/rules/executor.rs` → tests → `config/molock-config.yaml`.
- **Config schema change**: `src/config/types.rs` + validation in `src/config/loader.rs` → example config.
- **New endpoint**: `src/server/handlers.rs` → `src/server/app.rs` → `src/server/openapi.rs` → tests.
- **Telemetry change**: `src/telemetry/` → verify with `docs/agents/observability.md`.

## Deeper Docs

- Observability stack: [docs/agents/observability.md](docs/agents/observability.md)
- TDD protocol: [.agents/skills/core-engineering/references/tdd-guide.md](.agents/skills/core-engineering/references/tdd-guide.md)
- Security practices: [.agents/skills/core-engineering/references/security-practices.md](.agents/skills/core-engineering/references/security-practices.md)
- Contributing guide: [.agents/skills/core-engineering/references/contributing.md](.agents/skills/core-engineering/references/contributing.md)
- Rust idioms: [.agents/skills/code-quality/references/rust-idioms.md](.agents/skills/code-quality/references/rust-idioms.md)
- Architecture decisions: [docs/adr/](docs/adr/)

## Open Source Governance & GitHub Issue-First Workflow

- **Authoritative Truth**: **GitHub Issues** (`.github/ISSUE_TEMPLATE/`), **Pull Requests** (`.github/PULL_REQUEST_TEMPLATE.md`), **`GOVERNANCE.md`**, **`SECURITY.md`**, **`ROADMAP.md`**, and **ADRs** (`docs/adr/`) are the single source of truth for both human contributors and AI Code Agents. Legacy `.beads/` (`bd`) tracking is retired.
- **Issue-First Rule**: Always link work to an English GitHub Issue (`Closes #<id>` or `Refs #<id>`). Never report suspected security vulnerabilities in public issues — follow [`SECURITY.md`](SECURITY.md).
- **Supply Chain & Hybrid CI**: Follow [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md), keep dependencies compliant with [`deny.toml`](deny.toml), and keep **Sumex `v0.2.0`** ([`.sumex/pipeline.ts`](.sumex/pipeline.ts)) as the primary PR CI execution plane (mirroring `fike/sumex`) alongside the thin GitHub-hosted OIDC/Pages/Security workflows (`codeql.yml`, `scorecard.yml`, `release.yml`, `slsa-verify.yml`, `docker-publish.yml`, `docs.yml`).
- **Atomic Commits & DCO**: Use Conventional Commits with DCO sign-off (`git commit -s`).

## Session Completion

**When ending a work session**, you MUST complete ALL steps below. Push your **feature/fix branch** (never `main`) and open/update a Pull Request when changes were made.

**MANDATORY WORKFLOW:**

1. **File GitHub Issues for remaining work** — Track follow-up scope in GitHub Issues (`.github/ISSUE_TEMPLATE/`)
2. **Run quality gates** — Formatting, Clippy, tests, coverage (`cargo llvm-cov`), `cargo deny check`, `uirapia scan .`, and `./scripts/build-docs.sh` (when docs or site changed)
3. **Link Issue in PR** — Reference the tracking GitHub Issue (`Closes #<id>` or `Refs #<id>`)
4. **PUSH FEATURE BRANCH TO REMOTE** — Never push to `main`:
   ```bash
   git branch --show-current   # MUST NOT be main
   git push -u origin HEAD
   git status
   ```
5. **Clean up** — Clear stashes and untracked scratch files
6. **Verify** — All changes committed AND pushed to the feature branch
7. **Hand off** — Report exact observed verification results and next steps
