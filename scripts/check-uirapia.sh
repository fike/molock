#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Runs Uirapia AppSec scan (offline-safe SARIF for pre_pr/Kata; --live sync for scheduled runs).

set -euo pipefail

export PATH="${HOME:-}/.local/bin:${PATH}"

if [[ "${1:-}" == "--live" ]]; then
  uirapia advisories sync .
  exec uirapia scan . --require-fresh-advisories --format sarif
fi

exec uirapia scan . --format sarif
