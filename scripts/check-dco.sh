#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Verify DCO Signed-off-by trailers and reject placeholder commit identities.

set -euo pipefail

if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  echo "note: not inside a git worktree; skipping DCO check."
  exit 0
fi

commits=""
if git rev-parse --verify --quiet origin/main >/dev/null 2>&1; then
  commits=$(git rev-list --no-merges origin/main..HEAD)
fi
if [ -z "${commits}" ]; then
  commits=$(git rev-list --no-merges -n 1 HEAD)
fi

if [ -z "${commits}" ]; then
  echo "No non-merge commits to verify."
  exit 0
fi

failed=0
for sha in ${commits}; do
  subject=$(git log -1 --format='%s' "${sha}")
  author_email=$(git log -1 --format='%ae' "${sha}")
  committer_email=$(git log -1 --format='%ce' "${sha}")
  signoffs=$(git log -1 --format='%(trailers:key=Signed-off-by,valueonly)' "${sha}")

  combined_identities=$(printf '%s\n%s\n%s\n' "${author_email}" "${committer_email}" "${signoffs}")
  if grep -qiE '@(example\.com|molock\.dev)\b' <<< "${combined_identities}"; then
    echo "error: Commit ${sha} (${subject}) uses a forbidden placeholder email domain." >&2
    failed=1
  fi

  if ! grep -qE '^[^<>[:space:]].*<[^<>@[:space:]]+@[^<>@[:space:]]+\.[^<>[:space:]]+>[[:space:]]*$' <<< "${signoffs}"; then
    echo "error: Commit ${sha} (${subject}) is missing a valid 'Signed-off-by: Name <email>' DCO trailer (use 'git commit -s')." >&2
    failed=1
  else
    echo "DCO OK: ${sha} (${subject})"
  fi
done

exit "${failed}"
