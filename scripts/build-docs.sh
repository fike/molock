#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Builds mdBook user guide and applies HTML accessibility/performance post-processing.

set -euo pipefail

export PATH="${HOME:-}/.local/bin:${HOME:-}/.cargo/bin:${PATH}"

mdbook build docs/book

if command -v python3 >/dev/null 2>&1; then
  python3 docs/book/scripts/postprocess_book.py docs/book/book
else
  echo "note: python3 not found; skipping postprocess_book.py" >&2
fi
