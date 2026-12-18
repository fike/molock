#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Verify that tracked source, workflow, pipeline, script, and governance files
# carry an Apache-2.0 SPDX identifier within their first 5 lines.

set -euo pipefail

collect_files() {
  if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    git ls-files -- \
      'src/*.rs' 'src/**/*.rs' 'tests/*.rs' 'benches/*.rs' \
      '.github/workflows/*.yml' '.sumex/*.ts' 'scripts/*.sh' 'install.sh' \
      'GOVERNANCE.md' 'SECURITY.md' 'CODE_OF_CONDUCT.md' \
      'CONTRIBUTING.md' 'SUPPORT.md' 'RELEASING.md' | sort -u
  else
    {
      find src tests benches -type f -name '*.rs' 2>/dev/null || true
      find .github/workflows -maxdepth 1 -type f -name '*.yml' 2>/dev/null || true
      find .sumex -maxdepth 1 -type f -name '*.ts' 2>/dev/null || true
      find scripts -maxdepth 1 -type f -name '*.sh' 2>/dev/null || true
      for f in install.sh GOVERNANCE.md SECURITY.md CODE_OF_CONDUCT.md CONTRIBUTING.md SUPPORT.md RELEASING.md; do
        if [ -f "${f}" ]; then
          printf '%s\n' "${f}"
        fi
      done
    } | sort -u
  fi
}

checked=0
missing=0
while IFS= read -r file; do
  if [ -z "${file}" ]; then
    continue
  fi
  checked=$((checked + 1))
  header=$(head -n 5 "${file}")
  if ! grep -qF "SPDX-License-Identifier: Apache-2.0" <<< "${header}"; then
    if [ -n "${GITHUB_ACTIONS:-}" ]; then
      echo "::error file=${file}::Missing 'SPDX-License-Identifier: Apache-2.0' in first 5 lines."
    else
      echo "Missing 'SPDX-License-Identifier: Apache-2.0' in first 5 lines: ${file}" >&2
    fi
    missing=1
  fi
done < <(collect_files)

if [ "${checked}" -eq 0 ]; then
  echo "No files matched for SPDX header verification." >&2
  exit 1
fi

exit "${missing}"
