#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Builds the Molock static portal (site/ + Diátaxis mdBook at /docs/), applies post-processing,
# and validates assets, SEO tags, and internal links.

set -euo pipefail

export PATH="${HOME:-}/.local/bin:${HOME:-}/.cargo/bin:${PATH}"

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DIST_DIR="${REPO_ROOT}/.site-dist"
STAGE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/molock-mdbook-XXXXXX")"
trap 'rm -rf "${STAGE_DIR}"' EXIT

rm -rf "${DIST_DIR}"
mkdir -p "${DIST_DIR}"

# Copy static landing assets (excluding mdBook config/theme templates)
cp -a "${REPO_ROOT}/site/." "${DIST_DIR}/"
rm -rf "${DIST_DIR}/mdbook"

# Stage mdBook config/theme in a temp dir so site/mdbook stays clean when mdbook-mermaid runs
cp -a "${REPO_ROOT}/site/mdbook/." "${STAGE_DIR}/"
if command -v python3 >/dev/null 2>&1; then
  python3 - "${STAGE_DIR}/book.toml" "${REPO_ROOT}/docs" "${DIST_DIR}/docs" <<'PY'
import pathlib, sys
cfg_path, src_dir, out_dir = pathlib.Path(sys.argv[1]), sys.argv[2], sys.argv[3]
text = cfg_path.read_text(encoding="utf-8")
text = text.replace('src = "../../docs"', f'src = "{src_dir}"')
text = text.replace('build-dir = "../../.site-dist/docs"', f'build-dir = "{out_dir}"')
cfg_path.write_text(text, encoding="utf-8")
PY
else
  sed -i \
    -e "s|src = \"../../docs\"|src = \"${REPO_ROOT}/docs\"|" \
    -e "s|build-dir = \"../../.site-dist/docs\"|build-dir = \"${DIST_DIR}/docs\"|" \
    "${STAGE_DIR}/book.toml"
fi

if command -v mdbook-mermaid >/dev/null 2>&1; then
  mdbook-mermaid install "${STAGE_DIR}"
fi

mdbook build "${STAGE_DIR}"

if command -v python3 >/dev/null 2>&1; then
  python3 "${REPO_ROOT}/scripts/postprocess-site.py" "${DIST_DIR}"
  python3 "${REPO_ROOT}/scripts/validate-site.py" "${DIST_DIR}"
else
  echo "note: python3 not found; skipping postprocess-site.py and validate-site.py" >&2
fi
