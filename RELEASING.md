# Release Runbook (`RELEASING.md`)

<!-- SPDX-License-Identifier: Apache-2.0 -->

This runbook defines the end-to-end release procedure for **Molock**, ensuring consistent versioning, supply-chain attestation (SLSA Level 3, Sigstore Cosign, SPDX/CycloneDX SBOMs), and reproducible artifact publication across GitHub Releases, `crates.io`, GHCR, Helm, and the User Guide.

All releases follow [Semantic Versioning 2.0.0](https://semver.org/) and the compatibility policy in [`GOVERNANCE.md`](./GOVERNANCE.md#5-versioning-compatibility-deprecation--msrv-policy).

## 1. Pre-Flight Quality & Supply-Chain Gates

Before tagging a release on `main` (via a merged release-prep PR):

1. **Verify Quality & Security Gates Locally:**
   ```bash
   cargo fmt -- --check
   cargo clippy --all-targets --all-features -- -D warnings
   cargo test --all-features -- --test-threads=1
   cargo llvm-cov --all-features --summary-only --fail-under-lines 80 -- --test-threads=1
   cargo deny check
   cargo audit
   uirapia scan .
   actionlint
   shellcheck install.sh
   ./scripts/build-docs.sh
   ```
2. **Verify Main Branch CI:** Confirm all required status checks and OpenSSF Scorecard / CodeQL runs are green on `main`.

## 2. Version Synchronization Checklist

Update all version references in a release-preparation Pull Request (`chore/release-vX.Y.Z`) before tagging:

- [ ] [`Cargo.toml`](./Cargo.toml) (`package.version`) and refresh [`Cargo.lock`](./Cargo.lock) (`cargo check --locked`)
- [ ] [`CITATION.cff`](./CITATION.cff) (`version` and `date-released`)
- [ ] [`deployment/molock/Chart.yaml`](./deployment/molock/Chart.yaml) (`appVersion` and chart `version` when Helm manifests changed)
- [ ] [`CHANGELOG.md`](./CHANGELOG.md): promote items from `## [Unreleased]` into `## X.Y.Z - YYYY-MM-DD` inside `<!-- ANCHOR: entries -->`, add the compare link at the bottom, and reset `## [Unreleased]`
- [ ] [`docs/reference/releases.md`](./docs/reference/releases.md): add `vX.Y.Z` to the Released Versions table and update SLSA verification example if needed
- [ ] [`site/index.html`](./site/index.html) & [`site/404.html`](./site/404.html): update version badge, install commands, and latest release row
- [ ] [`ROADMAP.md`](./ROADMAP.md) & [`SECURITY.md`](./SECURITY.md): mark shipped milestones and update Supported Versions if a new `minor` line was released

## 3. Creating & Pushing the Signed Tag

Once the release-preparation PR is merged to `main`:

```bash
git checkout main
git pull --ff-only origin main
git tag -s "vX.Y.Z" -m "Release vX.Y.Z"
git push origin "vX.Y.Z"
```

> [!NOTE]
> Tags matching `v*` are protected by the **Protect release tags** Repository Ruleset against deletion, updates, and force-pushes, and GitHub **Immutable Releases** locks published release assets once finalized.

## 4. Automated Release Pipelines

Pushing `vX.Y.Z` triggers the automated release workflows:

| Workflow | Trigger | Published Outputs |
| :--- | :--- | :--- |
| [`.github/workflows/release.yml`](./.github/workflows/release.yml) | Tag `v*` or `workflow_dispatch` (`tag`) | Builds `x86_64`/`aarch64` tarballs, verifies `Cargo.toml` matches tag and `--version` smoke test, generates SPDX/CycloneDX SBOMs and `SHA256SUMS`, attests SLSA Build Level 3 provenance via `actions/attest-build-provenance`, signs `SHA256SUMS` with Cosign (`SHA256SUMS.sigstore.json`), publishes draft → upload → publish atomically for GitHub Immutable Releases, and publishes idempotently to `crates.io` (`cargo publish --locked`) |
| [`.github/workflows/docker-publish.yml`](./.github/workflows/docker-publish.yml) | Tag `v*.*.*` | Multi-arch OCI images (`linux/amd64`, `linux/arm64`) at `ghcr.io/fike/molock` with BuildKit `provenance: mode=max`, `sbom: true`, and keyless Cosign signatures |
| [`.github/workflows/slsa-verify.yml`](./.github/workflows/slsa-verify.yml) | After `Release` succeeds or `workflow_dispatch` | Verifies `SHA256SUMS` checksums, Cosign bundle (`cosign verify-blob`), and GitHub Build Provenance Attestations (`gh attestation verify`) for both release tarballs |
| [`.github/workflows/docs.yml`](./.github/workflows/docs.yml) | PR / push to `main` or tag `v*` touching `site/**`, `docs/**`, `CHANGELOG.md`, `BENCHMARKING.md`, or `ROADMAP.md` | Validates and publishes the Technical Dossier portal and Diátaxis documentation to GitHub Pages |

## 5. Post-Release Verification

1. Confirm the GitHub Release contains both release tarballs (`x86_64` and `aarch64`), `.spdx.json`, `.cdx.json`, `SHA256SUMS`, and `SHA256SUMS.sigstore.json`, and that `SLSA Verify` passed (to re-run for an existing unpublished tag, trigger `gh workflow run release.yml -f tag=vX.Y.Z`).
2. Verify `cargo install molock --version X.Y.Z` or the [`install.sh`](./install.sh) SHA-256 installation path against the new release.
3. Verify `ghcr.io/fike/molock:X.Y.Z` signature and attestations:
   ```bash
   cosign verify ghcr.io/fike/molock:X.Y.Z \
     --certificate-identity-regexp="https://github.com/fike/molock/.*" \
     --certificate-oidc-issuer="https://token.actions.githubusercontent.com"
   ```
4. Confirm [https://docs.rs/molock](https://docs.rs/molock) and [https://fike.github.io/molock/releases.html](https://fike.github.io/molock/releases.html) updated cleanly.

## 6. Rollback & Emergency Yank Procedure

Because published Git tags and GitHub Immutable Releases cannot be mutated in place:

- **Broken Crate (`crates.io`):** Run `cargo yank --version X.Y.Z` to stop new Cargo resolutions of the defective release, then publish a forward patch release (`vX.Y.(Z+1)`).
- **Broken Binary / Container / Security Regression:** Do not delete or rewrite `vX.Y.Z` tags. Ship a hotfix PR (or private Security Advisory patch per [`SECURITY.md`](./SECURITY.md)) and cut `vX.Y.(Z+1)`, documenting the regression and yank notice in [`CHANGELOG.md`](./CHANGELOG.md) and the `vX.Y.Z` release notes.
