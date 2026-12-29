#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Runs `cargo audit` online or fail-closed offline inside Pool B Kata sandboxes.

set -euo pipefail

CARGO_HOME_DIR="${CARGO_HOME:-${HOME:-}/.cargo}"
ADVISORY_DB="${SUMEX_ADVISORY_DB_DIR:-${CARGO_HOME_DIR}/advisory-db}"
OFFLINE_MODE=0

case "${CARGO_NET_OFFLINE:-}" in
  [Tt][Rr][Uu][Ee]|1) OFFLINE_MODE=1 ;;
esac

CONFIG_TOML="${CARGO_HOME_DIR}/config.toml"
if [[ "${OFFLINE_MODE}" -eq 0 && -f "${CONFIG_TOML}" ]]; then
  if awk '
    BEGIN { in_net = 0; seen = 0; offline = 0 }
    {
      line = $0; sub(/\r$/, "", line); sub(/^[[:space:]]+/, "", line)
      if (line == "" || line ~ /^#/) next
      if (line ~ /^\[/) { seen = 1; in_net = (line ~ /^\[[[:space:]]*net[[:space:]]*\][[:space:]]*(#.*)?$/) ? 1 : 0; next }
      if (in_net) {
        if (line ~ /^offline[[:space:]]*=[[:space:]]*true[[:space:]]*(#.*)?$/) offline = 1
        else if (line ~ /^offline[[:space:]]*=[[:space:]]*false[[:space:]]*(#.*)?$/) offline = 0
      } else if (!seen) {
        if (line ~ /^net\.offline[[:space:]]*=[[:space:]]*true[[:space:]]*(#.*)?$/) offline = 1
        else if (line ~ /^net\.offline[[:space:]]*=[[:space:]]*false[[:space:]]*(#.*)?$/) offline = 0
      }
    }
    END { exit (offline ? 0 : 1) }
  ' "${CONFIG_TOML}"; then
    OFFLINE_MODE=1
  fi
fi

if [[ "${OFFLINE_MODE}" -eq 0 && -d "${ADVISORY_DB}/.git" ]]; then
  if ! git -C "${ADVISORY_DB}" remote get-url origin >/dev/null 2>&1; then
    OFFLINE_MODE=1
  fi
fi

if [[ "${OFFLINE_MODE}" -eq 1 ]]; then
  if [[ ! -d "${ADVISORY_DB}" ]]; then
    echo "error: offline cargo audit requires advisory-db at '${ADVISORY_DB}'" >&2
    exit 1
  fi
  exec cargo audit --no-fetch --db "${ADVISORY_DB}"
fi

exec cargo audit
