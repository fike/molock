# Contributing

Thank you for contributing to Molock. Full governance, security, support, release, and contribution policies live in [GOVERNANCE.md](https://github.com/fike/molock/blob/main/GOVERNANCE.md), [SECURITY.md](https://github.com/fike/molock/blob/main/SECURITY.md), [CODE_OF_CONDUCT.md](https://github.com/fike/molock/blob/main/CODE_OF_CONDUCT.md), [SUPPORT.md](https://github.com/fike/molock/blob/main/SUPPORT.md), [RELEASING.md](https://github.com/fike/molock/blob/main/RELEASING.md), and [CONTRIBUTING.md](https://github.com/fike/molock/blob/main/CONTRIBUTING.md) in the repository root.

## Engineering Principles

- **Test-Driven Development (TDD)**: Write a failing unit or integration test before implementing a feature or bug fix.
- **Zero-Warning Policy**: All Rust code must pass `rustfmt` and strict `clippy` checks (`-D warnings`).
- **Branch Protocol**: Never commit or push directly to `main`. Create `<type>/<short-description>` branches (`feature/`, `fix/`, `docs/`, `chore/`) and open a Pull Request.
- **Observability**: New server capabilities must emit appropriate OpenTelemetry spans, metrics, and structured logs.

## GitHub Issue-First Workflow

- **GitHub Issues & Pull Requests**: Molock uses a unified **GitHub Issue-First** workflow for both human contributors and AI Code Agents (`.github/ISSUE_TEMPLATE/` and `.github/PULL_REQUEST_TEMPLATE.md`). Link pull requests to their tracking issue (`Closes #<id>` or `Refs #<id>`) and sign off commits with DCO (`git commit -s`).

## Local Verification Commands

Run these checks before opening a Pull Request:

```bash
cargo fmt -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo clippy --all-targets --no-default-features -- -D warnings
cargo test --all-features -- --test-threads=1
cargo llvm-cov --all-features --summary-only --fail-under-lines 80 -- --test-threads=1
cargo deny check
make security
```
