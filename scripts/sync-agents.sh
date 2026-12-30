#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Deterministically projects canonical AGENTS.md and .agents/ sources to
# .mcp.json, .cursor/, .vscode/mcp.json, .claude/, and .github/.

set -euo pipefail
export LC_ALL=C

usage() {
  cat <<'EOF'
Usage: sync-agents.sh [--check] [-h|--help]

Options:
  --check     Verify projected multi-agent files match canonical sources without modifying files
  -h, --help  Show this help message
EOF
}

CHECK_ONLY=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    --check)
      CHECK_ONLY=1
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

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TMP_DIR="$(mktemp -d)"
cleanup() {
  rm -rf "${TMP_DIR}"
}
trap cleanup EXIT INT TERM

DRIFT=0

sync_file() {
  local expected="$1"
  local rel_dest="$2"
  local dest="${REPO_ROOT}/${rel_dest}"

  if [ "${CHECK_ONLY}" -eq 1 ]; then
    if [ ! -f "${dest}" ]; then
      echo "drift: missing projected file '${rel_dest}'" >&2
      DRIFT=1
    elif ! cmp -s "${expected}" "${dest}"; then
      echo "drift: out-of-date projected file '${rel_dest}'" >&2
      DRIFT=1
    fi
    return 0
  fi

  mkdir -p "$(dirname "${dest}")"
  if [ ! -f "${dest}" ] || ! cmp -s "${expected}" "${dest}"; then
    cp "${expected}" "${dest}"
    echo "synced: ${rel_dest}"
  fi
}

prune_stale() {
  local rel_dir="$1"
  local suffix="$2"
  shift 2
  local dir="${REPO_ROOT}/${rel_dir}"
  if [ ! -d "${dir}" ]; then
    return 0
  fi

  local expected_list=("$@")
  local entry name base is_expected
  for entry in "${dir}"/*"${suffix}"; do
    [ -e "${entry}" ] || continue
    name="$(basename "${entry}")"
    base="${name%"${suffix}"}"
    is_expected=0
    local exp
    for exp in "${expected_list[@]+"${expected_list[@]}"}"; do
      if [ "${base}" = "${exp}" ]; then
        is_expected=1
        break
      fi
    done
    if [ "${is_expected}" -eq 0 ]; then
      if [ "${CHECK_ONLY}" -eq 1 ]; then
        echo "drift: stale projected file '${rel_dir}/${name}'" >&2
        DRIFT=1
      else
        rm -f "${entry}"
        echo "removed stale: ${rel_dir}/${name}"
      fi
    fi
  done
}

sync_claude_skills_link() {
  local link_path="${REPO_ROOT}/.claude/skills"
  local expected_target="../.agents/skills"

  if [ "${CHECK_ONLY}" -eq 1 ]; then
    if [ -L "${link_path}" ]; then
      local actual_target
      actual_target="$(readlink "${link_path}")"
      if [ "${actual_target}" != "${expected_target}" ]; then
        echo "drift: .claude/skills points to '${actual_target}' (expected '${expected_target}')" >&2
        DRIFT=1
      fi
    elif [ -d "${link_path}" ]; then
      if ! diff -rq "${REPO_ROOT}/.agents/skills" "${link_path}" >/dev/null 2>&1; then
        echo "drift: .claude/skills directory differs from .agents/skills" >&2
        DRIFT=1
      fi
    else
      echo "drift: missing .claude/skills symlink or directory" >&2
      DRIFT=1
    fi
    return 0
  fi

  mkdir -p "${REPO_ROOT}/.claude"
  if [ -L "${link_path}" ]; then
    if [ "$(readlink "${link_path}")" = "${expected_target}" ]; then
      return 0
    fi
    rm -f "${link_path}"
  elif [ -e "${link_path}" ]; then
    rm -rf "${link_path}"
  fi
  ln -s "${expected_target}" "${link_path}"
  echo "synced: .claude/skills -> ${expected_target}"
}

generate_vscode_mcp() {
  local src="$1"
  local out="$2"
  awk '
    /"mcpServers"[[:space:]]*:/ {
      sub(/"mcpServers"[[:space:]]*:/, "\"servers\":")
    }
    /^[[:space:]]*"command"[[:space:]]*:/ {
      indent = $0
      sub(/[^[:space:]].*$/, "", indent)
      print indent "\"type\": \"stdio\","
    }
    { print }
  ' "${src}" > "${out}"
}

AGENTS_MD="${REPO_ROOT}/AGENTS.md"
MCP_SRC="${REPO_ROOT}/.agents/mcp_config.json"

if [ ! -f "${AGENTS_MD}" ]; then
  echo "error: missing canonical AGENTS.md" >&2
  exit 1
fi
if [ ! -f "${MCP_SRC}" ]; then
  echo "error: missing canonical .agents/mcp_config.json" >&2
  exit 1
fi

# 1. MCP configs (.mcp.json, .cursor/mcp.json, .vscode/mcp.json)
sync_file "${MCP_SRC}" ".mcp.json"
sync_file "${MCP_SRC}" ".cursor/mcp.json"

VSCODE_MCP_TMP="${TMP_DIR}/vscode-mcp.json"
generate_vscode_mcp "${MCP_SRC}" "${VSCODE_MCP_TMP}"
sync_file "${VSCODE_MCP_TMP}" ".vscode/mcp.json"

# 2. .claude/skills symlink parity
sync_claude_skills_link

# 3. Subagents (.claude/agents/, .cursor/agents/, .github/agents/)
SUBAGENT_NAMES=()
if [ -d "${REPO_ROOT}/.agents/subagents" ]; then
  while IFS= read -r subagent_file; do
    [ -n "${subagent_file}" ] || continue
    name="$(basename "${subagent_file}" .md)"
    SUBAGENT_NAMES+=("${name}")
    sync_file "${subagent_file}" ".claude/agents/${name}.md"
    sync_file "${subagent_file}" ".cursor/agents/${name}.md"
    sync_file "${subagent_file}" ".github/agents/${name}.agent.md"
  done < <(find "${REPO_ROOT}/.agents/subagents" -maxdepth 1 -type f -name '*.md' | sort)
fi

prune_stale ".claude/agents" ".md" "${SUBAGENT_NAMES[@]+"${SUBAGENT_NAMES[@]}"}"
prune_stale ".cursor/agents" ".md" "${SUBAGENT_NAMES[@]+"${SUBAGENT_NAMES[@]}"}"
prune_stale ".github/agents" ".agent.md" "${SUBAGENT_NAMES[@]+"${SUBAGENT_NAMES[@]}"}"

# 4. Cursor project rule (.cursor/rules/molock.mdc)
CURSOR_RULE_TMP="${TMP_DIR}/molock.mdc"
{
  cat <<'EOF'
---
description: "Molock repository engineering, TDD, branch protocol, and governance rules (synced from AGENTS.md)"
alwaysApply: true
---

EOF
  cat "${AGENTS_MD}"
} > "${CURSOR_RULE_TMP}"
sync_file "${CURSOR_RULE_TMP}" ".cursor/rules/molock.mdc"

# 5. GitHub Copilot repository instructions (.github/copilot-instructions.md)
COPILOT_TMP="${TMP_DIR}/copilot-instructions.md"
{
  cat <<'EOF'
> Generated by `scripts/sync-agents.sh` from `AGENTS.md` — edit `AGENTS.md` and run `./scripts/sync-agents.sh`.

EOF
  cat "${AGENTS_MD}"
} > "${COPILOT_TMP}"
sync_file "${COPILOT_TMP}" ".github/copilot-instructions.md"

if [ "${CHECK_ONLY}" -eq 1 ] && [ "${DRIFT}" -ne 0 ]; then
  echo "error: agent harness drift detected; run './scripts/sync-agents.sh' and commit updated files." >&2
  exit 1
fi
