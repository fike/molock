<!-- SPDX-License-Identifier: Apache-2.0 -->

## Linked Issue

Closes #

## Summary & ADR

- Summarize the change concisely.
- Link any Architecture Decision Record (`docs/adr/XXXX-*.md`) if applicable.

## Verification & Governance Checklist

- [ ] Linked to an open English GitHub Issue (`Closes #<id>` or `Refs #<id>`) per `GOVERNANCE.md`
- [ ] Commits follow Conventional Commits and are signed off with DCO (`git commit -s`)
- [ ] Formatting, Clippy, and tests pass locally (`cargo fmt -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --all-features -- --test-threads=1`)
- [ ] Automated tests added for new functionality and regression tests added for bug fixes (`>= 80%` line coverage via `cargo llvm-cov --all-features --summary-only --fail-under-lines 80 -- --test-threads=1`)
- [ ] Supply-chain & AppSec gates pass (`cargo deny check`, `cargo audit`, `uirapia scan .`)
- [ ] Documentation (`docs/`, `site/`, `README.md`, `CHANGELOG.md`) updated where user-facing behavior changed
