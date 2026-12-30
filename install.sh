#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Molock standalone binary installer (POSIX sh; Linux x86_64 & aarch64/arm64).
# Downloads the official GitHub Release archive (x86_64-unknown-linux-gnu or
# aarch64-unknown-linux-gnu), enforces fail-closed SHA-256 verification via
# SHA256SUMS, honors standard POSIX PREFIX and DESTDIR staging conventions,
# and installs or uninstalls `molock` without requiring Rust.
#
# On other platforms (e.g., macOS), use `cargo install molock` or the
# multi-arch Docker image.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/fike/molock/main/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/fike/molock/main/install.sh | sh -s -- --version v0.3.0 --dir /usr/local/bin
#   sh install.sh --uninstall

set -eu

REPO="${MOLOCK_REPO:-fike/molock}"
VERSION="${MOLOCK_VERSION:-latest}"
PREFIX="${PREFIX:-$HOME/.local}"
INSTALL_DIR="${MOLOCK_INSTALL_DIR:-${PREFIX%/}/bin}"
BASE_URL="${MOLOCK_RELEASE_BASE_URL:-}"
UNINSTALL=0

usage() {
  cat <<'EOF'
Usage: install.sh [--version <vX.Y.Z|latest>] [--dir <install-dir>] [--uninstall]

Options:
  -v, --version <TAG>   Release tag to install (default: latest)
  -d, --dir <DIR>       Destination binary directory (overrides PREFIX/bin)
  -r, --repo <O/R>      GitHub repository (default: fike/molock)
      --base-url <URL>  Override release asset base URL (https:// or file://; requires --version)
  -u, --uninstall       Remove installed `molock` binary cleanly and exit
  -h, --help            Show this help message

Environment variables:
  PREFIX                    Base install prefix (default: $HOME/.local; uses $PREFIX/bin)
  DESTDIR                   Optional staging root prepended during installation/removal
  MOLOCK_VERSION            Release tag to install (default: latest)
  MOLOCK_INSTALL_DIR        Explicit binary destination directory (overrides PREFIX/bin)
  MOLOCK_REPO               GitHub repository override (default: fike/molock)
  MOLOCK_RELEASE_BASE_URL   Release asset base URL override (https:// or file://)
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    -v|--version)
      [ "$#" -ge 2 ] || { echo "error: --version requires a value" >&2; exit 2; }
      VERSION="$2"
      shift 2
      ;;
    -d|--dir)
      [ "$#" -ge 2 ] || { echo "error: --dir requires a value" >&2; exit 2; }
      INSTALL_DIR="$2"
      shift 2
      ;;
    -r|--repo)
      [ "$#" -ge 2 ] || { echo "error: --repo requires a value" >&2; exit 2; }
      REPO="$2"
      shift 2
      ;;
    --base-url)
      [ "$#" -ge 2 ] || { echo "error: --base-url requires a value" >&2; exit 2; }
      BASE_URL="$2"
      shift 2
      ;;
    -u|--uninstall)
      UNINSTALL=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown argument '$1'" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [ -n "${DESTDIR:-}" ]; then
  TARGET_BIN_DIR="${DESTDIR%/}/${INSTALL_DIR#/}"
else
  TARGET_BIN_DIR="$INSTALL_DIR"
fi

if [ "$UNINSTALL" -eq 1 ]; then
  TARGET_BIN="${TARGET_BIN_DIR}/molock"
  if [ -e "$TARGET_BIN" ] || [ -L "$TARGET_BIN" ]; then
    rm -f "$TARGET_BIN"
    echo "==> Uninstalled ${TARGET_BIN}"
  else
    echo "Note: molock binary not found at ${TARGET_BIN}" >&2
  fi
  exit 0
fi

need_cmd() {
  if ! command -v "$1" >/dev/null 2>&1; then
    echo "error: required command '$1' not found in PATH" >&2
    exit 1
  fi
}

validate_url() {
  case "$1" in
    https://*|file://*)
      return 0
      ;;
    http://*)
      echo "error: refusing insecure http:// URL '$1'; use https:// or file://" >&2
      exit 1
      ;;
    *)
      echo "error: unsupported URL scheme in '$1'; use https:// or file://" >&2
      exit 1
      ;;
  esac
}

fetch_asset() {
  asset_url="$1"
  dest_path="$2"
  validate_url "$asset_url"
  case "$asset_url" in
    file://*)
      local_path="${asset_url#file://}"
      if [ ! -f "$local_path" ]; then
        return 1
      fi
      cp -f "$local_path" "$dest_path"
      ;;
    https://*)
      curl -fsSL --proto '=https' --tlsv1.2 --retry 3 -o "$dest_path" "$asset_url"
      ;;
  esac
}

compute_sha256() {
  target_file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$target_file" | awk '{ print tolower($1) }'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$target_file" | awk '{ print tolower($1) }'
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 "$target_file" | awk '{ print tolower($NF) }'
  else
    echo "error: none of sha256sum, shasum, or openssl found to verify SHA-256 checksum" >&2
    exit 1
  fi
}

need_cmd tar
need_cmd uname
need_cmd mktemp
need_cmd awk
need_cmd tr

if [ -z "$BASE_URL" ]; then
  need_cmd curl
fi

if ! command -v sha256sum >/dev/null 2>&1 \
  && ! command -v shasum >/dev/null 2>&1 \
  && ! command -v openssl >/dev/null 2>&1; then
  echo "error: sha256sum, shasum, or openssl is required for mandatory SHA-256 verification" >&2
  exit 1
fi

case "$REPO" in
  */*)
    REPO_OWNER="${REPO%%/*}"
    REPO_NAME="${REPO#*/}"
    case "$REPO_OWNER" in ""|*/*) echo "error: invalid --repo '$REPO' (expected owner/repo)" >&2; exit 2 ;; esac
    case "$REPO_NAME" in ""|*/*) echo "error: invalid --repo '$REPO' (expected owner/repo)" >&2; exit 2 ;; esac
    ;;
  *)
    echo "error: invalid --repo '$REPO' (expected owner/repo)" >&2
    exit 2
    ;;
esac

OS_RAW="$(uname -s)"
ARCH_RAW="$(uname -m)"

case "${OS_RAW}:${ARCH_RAW}" in
  Linux:x86_64|Linux:amd64)
    TARGET="x86_64-unknown-linux-gnu"
    ;;
  Linux:aarch64|Linux:arm64)
    TARGET="aarch64-unknown-linux-gnu"
    ;;
  *)
    echo "error: pre-built release binaries are published for Linux x86_64 (x86_64-unknown-linux-gnu) and Linux aarch64/arm64 (aarch64-unknown-linux-gnu); detected '${OS_RAW}/${ARCH_RAW}'." >&2
    echo "hint: install from source with 'cargo install molock' or run the multi-arch Docker image 'ghcr.io/fike/molock:latest'." >&2
    exit 1
    ;;
esac

if [ -n "$BASE_URL" ]; then
  validate_url "$BASE_URL"
  if [ "$VERSION" = "latest" ]; then
    echo "error: --base-url requires an explicit --version (cannot resolve 'latest' from custom base URL)" >&2
    exit 2
  fi
  case "$VERSION" in
    v*) ;;
    *) VERSION="v${VERSION}" ;;
  esac
  EFFECTIVE_BASE_URL="${BASE_URL%/}"
else
  if [ "$VERSION" = "latest" ]; then
    EFFECTIVE_URL="$(curl -fsSLI --proto '=https' --tlsv1.2 -o /dev/null -w '%{url_effective}' "https://github.com/${REPO}/releases/latest")"
    VERSION="${EFFECTIVE_URL##*/}"
    case "$VERSION" in
      v[0-9]*) ;;
      *)
        echo "error: failed to resolve latest release tag from GitHub (got '$VERSION')" >&2
        exit 1
        ;;
    esac
  else
    case "$VERSION" in
      v*) ;;
      *) VERSION="v${VERSION}" ;;
    esac
  fi
  EFFECTIVE_BASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"
fi

case "$VERSION" in
  v[0-9]*) ;;
  *)
    echo "error: invalid release version tag '$VERSION' (expected vX.Y.Z)" >&2
    exit 2
    ;;
esac

STAGE_NAME="molock-${VERSION}-${TARGET}"
ARCHIVE="${STAGE_NAME}.tar.gz"

TMP_DIR="$(mktemp -d)"
cleanup() {
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM

ARCHIVE_PATH="${TMP_DIR}/${ARCHIVE}"
SUMS_PATH="${TMP_DIR}/SHA256SUMS"

echo "==> Downloading ${ARCHIVE} (${TARGET})..."
if ! fetch_asset "${EFFECTIVE_BASE_URL}/${ARCHIVE}" "$ARCHIVE_PATH"; then
  echo "error: failed to download release archive ${EFFECTIVE_BASE_URL}/${ARCHIVE}" >&2
  exit 1
fi

if ! fetch_asset "${EFFECTIVE_BASE_URL}/SHA256SUMS" "$SUMS_PATH"; then
  if ! fetch_asset "${EFFECTIVE_BASE_URL}/SHA256SUMS.txt" "$SUMS_PATH"; then
    if ! fetch_asset "${EFFECTIVE_BASE_URL}/${ARCHIVE}.sha256" "$SUMS_PATH"; then
      echo "error: fail-closed abort — checksum manifest (SHA256SUMS, SHA256SUMS.txt, or ${ARCHIVE}.sha256) not found at ${EFFECTIVE_BASE_URL}" >&2
      exit 1
    fi
  fi
fi

EXPECTED_SHA="$(awk -v f="$ARCHIVE" '($2 == f || $2 == ("*" f) || $2 == ("./" f)) { print tolower($1); exit }' "$SUMS_PATH")"
if [ -z "$EXPECTED_SHA" ]; then
  # Single-file .sha256 files sometimes omit the filename
  LINE_COUNT="$(wc -l < "$SUMS_PATH" | tr -d ' ')"
  if [ "$LINE_COUNT" -le 1 ]; then
    CANDIDATE_SHA="$(awk 'NF == 1 { print tolower($1); exit }' "$SUMS_PATH")"
    if [ -n "$CANDIDATE_SHA" ]; then
      EXPECTED_SHA="$CANDIDATE_SHA"
    fi
  fi
fi

if [ -z "$EXPECTED_SHA" ]; then
  echo "error: checksum entry for '${ARCHIVE}' not found in SHA256SUMS manifest" >&2
  exit 1
fi

case "$EXPECTED_SHA" in
  *[!0-9a-f]*)
    echo "error: invalid SHA-256 digest format in manifest: '${EXPECTED_SHA}'" >&2
    exit 1
    ;;
esac
if [ "${#EXPECTED_SHA}" -ne 64 ]; then
  echo "error: invalid SHA-256 digest length in manifest: '${EXPECTED_SHA}'" >&2
  exit 1
fi

ACTUAL_SHA="$(compute_sha256 "$ARCHIVE_PATH")"
if [ "$EXPECTED_SHA" != "$ACTUAL_SHA" ]; then
  echo "error: SHA-256 verification failed for ${ARCHIVE}!" >&2
  echo "  expected: ${EXPECTED_SHA}" >&2
  echo "  actual:   ${ACTUAL_SHA}" >&2
  exit 1
fi
echo "==> Verified SHA-256: ${ACTUAL_SHA}"

EXTRACT_DIR="${TMP_DIR}/extract"
mkdir -p "$EXTRACT_DIR"
tar -xzf "$ARCHIVE_PATH" -C "$EXTRACT_DIR"

if [ -f "${EXTRACT_DIR}/${STAGE_NAME}/molock" ]; then
  BIN_SRC="${EXTRACT_DIR}/${STAGE_NAME}/molock"
elif [ -f "${EXTRACT_DIR}/molock" ]; then
  BIN_SRC="${EXTRACT_DIR}/molock"
else
  echo "error: 'molock' binary not found in ${ARCHIVE}" >&2
  exit 1
fi

mkdir -p "$TARGET_BIN_DIR"
cp "$BIN_SRC" "${TARGET_BIN_DIR}/molock"
chmod 755 "${TARGET_BIN_DIR}/molock"

INSTALLED_LABEL="$("${TARGET_BIN_DIR}/molock" --version 2>/dev/null || echo "molock ${VERSION}")"
echo "==> Installed ${INSTALLED_LABEL} to ${TARGET_BIN_DIR}/molock"

if [ -z "${DESTDIR:-}" ]; then
  case ":${PATH:-}:" in
    *":${INSTALL_DIR}:"*) ;;
    *)
      echo ""
      echo "Note: '${INSTALL_DIR}' is not in your PATH. Add it with:"
      echo "  export PATH=\"${INSTALL_DIR}:\$PATH\""
      ;;
  esac
fi
