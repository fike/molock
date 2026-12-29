#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Validates GitHub Actions workflows, Helm chart templates, and repository scripts.

set -euo pipefail

export PATH="${HOME:-}/.local/bin:${PATH}"

sh -n install.sh

if command -v actionlint >/dev/null 2>&1; then
  actionlint .github/workflows/*.yml
else
  echo "note: actionlint not installed in this environment; skipping." >&2
fi

if command -v helm >/dev/null 2>&1; then
  helm lint deployment/molock
else
  echo "note: helm not installed in this environment; skipping." >&2
fi

if command -v shellcheck >/dev/null 2>&1; then
  shellcheck install.sh scripts/*.sh
else
  echo "note: shellcheck not installed in this environment; skipping." >&2
fi
