# Contributing

Thank you for contributing to Molock. Full governance details live in [CONTRIBUTING.md](https://github.com/fike/molock/blob/main/CONTRIBUTING.md) in the repository root.

## Engineering Principles

- **Test-Driven Development (TDD)**: Write a failing unit or integration test before implementing a feature or bug fix.
- **Zero-Warning Policy**: All Rust code must pass `rustfmt` and strict `clippy` checks (`-D warnings`).
- **Branch Protocol**: Never commit or push directly to `main`. Create `<type>/<short-description>` branches (`feature/`, `fix/`, `docs/`, `chore/`) and open a Pull Request.
- **Observability**: New server capabilities must emit appropriate OpenTelemetry spans, metrics, and structured logs.

## Public Issues vs Local Task Tracking

- **GitHub Issues & Pull Requests**: The authoritative public tracker for bug reports, feature proposals, and releases.
- **Beads (`bd`)**: AI coding agents working locally in this repository also track execution graphs via `bd ready` / `bd update <id> --claim` / `bd close`. External human contributors can ignore `bd` and work directly with GitHub Issues and PRs.

## Local Verification Commands

Run these checks before opening a Pull Request:

```bash
cargo fmt -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo clippy --all-targets --no-default-features -- -D warnings
cargo test --all-features -- --test-threads=1
make security
```
