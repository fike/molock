---
name: core-engineering
description: "Specialized engineering workflows for Molock. Use this skill for TDD, XP (Extreme Programming) enforcement, code style compliance, maintenance scripts, and preparing pull requests."
---

# Core Engineering Skill

This skill provides the procedural workflows and specialized tools for developing and maintaining the Molock project.

## Task Tracking Before Coding

Before editing code, check and claim your task in Beads (`bd`):
```bash
bd ready
bd update <bd-id> --claim
```
Always work on a dedicated branch (`<type>/<short-description>`), never on `main`.

## Development Workflows

### Makefile Commands
Use the following `make` commands to manage the lifecycle:
- `make build`: Build the project.
- `make test`: Run unit and integration tests.
- `make lint`: Run clippy (`-D warnings`) and formatting checks.
- `make test-coverage`: Run tarpaulin and verify >=80% coverage.
- `make pre-push`: Run the full validation pipeline (includes Docker observability validation).

### Commit Message Convention
Follow Conventional Commits:
- `feat(scope): ...`
- `fix(scope): ...`
- `docs(scope): ...`
- `test(scope): ...`
- `chore(scope): ...`

## Extreme Programming (XP) & TDD Enforcement
Test-Driven Development (TDD) and XP principles are mandatory in this repository.
1. **Red**: Write a failing test first.
2. **Green**: Implement minimal code to pass.
3. **Refactor**: Clean up while keeping tests green.
4. **Simple Design (YAGNI)**: Never implement features you "might" need later.
5. **Continuous Integration**: Validate locally before any commit (`cargo fmt -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --all-features`).

For detailed steps and legacy code handling, see [tdd-guide.md](./references/tdd-guide.md).
For rules on avoiding over-engineering and applying XP principles, see [xp-practices.md](./references/xp-practices.md).

## Maintenance Scripts
Execute these via the shell as needed:
- [add_license_headers.sh](./scripts/add_license_headers.sh): Ensures all Rust files have SPDX Apache-2.0 headers.
- [find_untested_functions.sh](./scripts/find_untested_functions.sh): Identifies functions lacking unit tests.

## Quality Standards
- **Security**: Follow the checklists in [security.md](./references/security.md).
- **Contributions**: Adhere to the PR guidelines in [contributing.md](./references/contributing.md).
- **Line Length**: Max 100 characters.
- **Indentation**: 4 spaces.
