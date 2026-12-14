# Contributing to Molock

<!-- SPDX-License-Identifier: Apache-2.0 -->

First off, thank you for considering contributing to Molock! It's people like you who make Molock such a great tool for the high-performance testing community.

By contributing, you agree to abide by our [Code of Conduct](./CODE_OF_CONDUCT.md), [Governance](./GOVERNANCE.md), and development workflow outlined below.

## Project Values

Molock is built on three core pillars:
1.  **Extreme Performance**: Every microsecond counts. We aim for zero-allocation in the hot path.
2.  **Native Observability**: OpenTelemetry is a first-class citizen, not an afterthought.
3.  **Rigorous Quality**: We rely on strict TDD and high test coverage to ensure reliability.

## Environment Setup

To get started with Molock development, you will need:

- **Rust**: Version 1.70 or higher.
- **Docker & Docker Compose**: For running the observability stack (Jaeger, Prometheus, Grafana).
- **Make**: (Optional) For using the provided shortcuts in the `Makefile`.

### Local Stack

You can start the local development environment (OTel collector and dashboards) using:

```bash
docker-compose -f deployment/docker-compose.yml up -d
```

## Development Workflow: TDD Mandate

Molock strictly follows **Test-Driven Development (TDD)**. No feature should be implemented, and no bug should be fixed, without first having a failing test case that demonstrates the need for the change.

### The Red-Green-Refactor Cycle

1.  **Red**: Write a test that fails (e.g., in `tests/integration_test.rs` or a new unit test).
2.  **Green**: Write the minimum amount of code to make the test pass.
3.  **Refactor**: Clean up the code while ensuring the tests remain green.

When testing features that involve observability, ensure you use the `--features otel` flag.

```bash
cargo test --features otel
```

## Quality Standards

We maintain a "Zero Warning" policy. Your Pull Request will not be accepted if it contains lint warnings or fails quality gates.

### Local Verification

Before pushing your changes, run the following commands to ensure everything is in order:

- **Formatting**: Must adhere to standard Rust formatting.
  ```bash
  cargo fmt -- --check
  ```
- **Clippy**: Must pass without any warnings.
  ```bash
  cargo clippy --all-targets --all-features -- -D warnings
  ```
- **Tests**: Run unit and integration tests.
  ```bash
  cargo test --all-features
  ```
- **Test Coverage**: We maintain a minimum of **80% line coverage** (measured with `cargo-llvm-cov`).
  ```bash
  cargo llvm-cov --all-features --summary-only --fail-under-lines 80 -- --test-threads=1
  ```

### Pre-commit Hooks

We use `pre-commit` to automate these checks. To set it up:

1.  **Install pre-commit**: `pip install pre-commit`
2.  **Install the hooks**: `pre-commit install`

The hooks will run formatting, clippy, and `.agents/skills/code-quality/scripts/find_code_smells.sh` (which includes pedantic and nursery lints) on every commit.

### Integration Testing & Observability

Integration tests verify the end-to-end behavior of Molock, including its interaction with the observability stack (OTel collector, Jaeger, Prometheus).

1.  **Start the stack**:
    ```bash
    docker-compose -f deployment/docker-compose.yml up -d
    ```
2.  **Run integration tests**:
    ```bash
    cargo test --features otel --test integration_test
    ```
3.  **Validate Observability**:
    Use the provided script to verify that spans and metrics are correctly reaching the collector:
    ```bash
    ./tests/validate_observability.sh
    ```

### Security and Auditing

- **Uirapia AppSec (`make security`)**: Single-pass SAST, Secrets, Reachable SCA (`OSV.dev` / `EPSS` / `CISA KEV`), Dockerfile/GitHub Actions IaC, and AI agent config scanning (`uirapia scan --diff HEAD` also runs in pre-commit when installed).
- **Supply-Chain & License Audit**: Run `cargo deny check` ([`deny.toml`](./deny.toml)) and `cargo audit` ([`.cargo/audit.toml`](./.cargo/audit.toml)) to verify license compatibility and check for known vulnerabilities.
- **Secrets Detection**: We use Uirapia (`uirapia-secrets`) and `trufflehog` in CI to prevent accidental commits of secrets.
- **SLSA & OpenSSF**: We follow SLSA Level 3 provenance, Sigstore Cosign signing, GitHub CodeQL, and OpenSSF Scorecard guidelines.

## Issue-First Workflow

Molock follows a unified **GitHub Issue-First** workflow for both human contributors and AI Code Agents (legacy `.beads/` tracking has been retired):

1. **Start with an English GitHub Issue**: Open or claim an issue using [`.github/ISSUE_TEMPLATE/`](./.github/ISSUE_TEMPLATE/) before starting non-trivial work. *(Never report suspected security vulnerabilities in public issues — follow [`SECURITY.md`](./SECURITY.md).)*
2. **ADRs for Design Decisions**: New core dependencies, configuration schema changes, protocol additions, or major architectural trade-offs require an ADR under [`docs/adr/`](./docs/adr/).
3. **Link Issues in Pull Requests**: Use [`.github/PULL_REQUEST_TEMPLATE.md`](./.github/PULL_REQUEST_TEMPLATE.md) and reference the tracking issue (`Closes #<id>` or `Refs #<id>`).

## Coding Conventions

### Error Handling

We follow a strict separation between application and library errors:
- **Application Logic**: Use `anyhow` for high-level error context and propagation.
- **Library/Core Logic**: Use `thiserror` to define structured, domain-specific error types.

Always provide meaningful context when propagating errors:
```rust
use anyhow::Context;
let config = ConfigLoader::from_file(&path).with_context(|| "Failed to load configuration")?;
```

### Observability (OpenTelemetry)

Every new feature or endpoint must be observable.
- **Spans**: Wrap significant operations in `tracing::span!`.
- **Logs**: Use `tracing` macros (`info!`, `warn!`, `error!`, `debug!`) for structured logging.
- **Metrics**: Register and update relevant metrics (e.g., request counters, latency histograms) in `src/telemetry/metrics.rs`.

### Performance

- **Zero-Allocation**: Avoid unnecessary heap allocations in the hot path (request matching and response generation).
- **Async/Await**: Use non-blocking I/O and avoid holding mutexes across `.await` points.

## Session Completion

When ending a work session, you MUST:
1.  **File GitHub Issues** for any remaining work.
2.  **Run quality gates** (tests, linter, coverage, `cargo deny check`, `uirapia scan .`).
3.  **Update PR / GitHub Issue status** (`Closes #<id>` or `Refs #<id>`).
4.  **Push to remote**: Ensure your feature branch is pushed and up to date with `origin`.

## Branch and Commit Protocol

> [!CAUTION]
> **No Direct Commits to `main`**: Direct commits or pushes to the `main` branch are strictly prohibited and will be blocked by branch protection rules. All changes must go through a feature branch and a Pull Request.

- **Feature Branches**: Use descriptive names like `feature/your-feature-name` or `fix/issue-description`.
- **Conventional Commits & DCO**: We follow the [Conventional Commits](https://www.conventionalcommits.org/) specification for our commit messages (e.g., `feat: add regex matching`, `fix: resolve memory leak in tracer`) with [Developer Certificate of Origin (DCO) v1.1](https://developercertificate.org/) sign-off (`git commit -s`).
- **Commit Identity, Signing & Agent Authorship Policy**: Molock separates commit attribution across three explicit roles so DCO accountability and cryptographic provenance stay intact:
  1. **Humans & AI Code Agents Acting in a Contributor Workspace:** AI agents have no legal standing under the DCO v1.1, so `Author`, `Committer`, and `Signed-off-by` **must** belong to the responsible human contributor's verified GitHub email (optionally adding an informational `Assisted-by:` trailer). Enable local SSH or GPG commit signing (`commit.gpgsign = true`) so commits appear `Verified`.
  2. **Automated CI/CD Bots (GitHub Apps):** Automation accounts use the official GitHub App bot address (`<bot-user-id>+<app-slug>[bot]@users.noreply.github.com`) and should prefer GitHub's GraphQL/REST commit APIs where feasible so commits receive native GitHub `Verified` signatures without storing signing private keys inside CI clusters.
  3. **No Fictional or Placeholder Addresses:** Unverified or fictional email domains (for example, `ci@molock.dev` or `example.com`) are not permitted in commit headers or DCO trailers.

## Pull Request Process

1.  Ensure all tests pass and there are no clippy warnings.
2.  Update the documentation (including ADRs if architectural choices were made).
3.  Link your PR to the relevant issue (`Closes #<id>` or `Refs #<id>`) via [`.github/PULL_REQUEST_TEMPLATE.md`](./.github/PULL_REQUEST_TEMPLATE.md).
4.  Merging a PR with `Closes #<id>` automatically closes the linked GitHub Issue.

## Security

If you discover a security vulnerability, please do **not** open a public issue. Instead, follow the Coordinated Vulnerability Disclosure instructions in [`SECURITY.md`](./SECURITY.md) via GitHub Private Vulnerability Reporting.

---
*Molock Team - 2026*
