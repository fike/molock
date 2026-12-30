// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

//! Embedded Apache-2.0 Molock Agent Pack assets and idempotent workspace installer.

use crate::mcp::normalize_admin_url;
use anyhow::Context;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// Canonical MCP snippet shipped under `integrations/agent-pack/mcp.json`.
pub const MCP_SNIPPET_JSON: &str = include_str!("../../integrations/agent-pack/mcp.json");

/// Workspace-relative MCP configuration files updated by `molock init --agents`.
pub const MCP_CONFIG_PATHS: &[&str] = &[".mcp.json", ".agents/mcp_config.json"];

/// Single compile-time embedded file belonging to the distributable Molock Agent Pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentPackAsset {
    /// Destination path relative to the target workspace root.
    pub relative_path: &'static str,
    /// Full UTF-8 contents of the embedded asset.
    pub content: &'static str,
}

/// All distributable Markdown assets installed into `.agents/` by `molock init --agents`.
pub const AGENT_PACK_ASSETS: &[AgentPackAsset] = &[
    AgentPackAsset {
        relative_path: ".agents/skills/molock-openapi-mock/SKILL.md",
        content: include_str!("../../integrations/agent-pack/skills/molock-openapi-mock/SKILL.md"),
    },
    AgentPackAsset {
        relative_path: ".agents/skills/molock-chaos-and-sse/SKILL.md",
        content: include_str!("../../integrations/agent-pack/skills/molock-chaos-and-sse/SKILL.md"),
    },
    AgentPackAsset {
        relative_path: ".agents/skills/molock-verify-traffic/SKILL.md",
        content: include_str!(
            "../../integrations/agent-pack/skills/molock-verify-traffic/SKILL.md"
        ),
    },
    AgentPackAsset {
        relative_path: ".agents/skills/molock-record-replay/SKILL.md",
        content: include_str!("../../integrations/agent-pack/skills/molock-record-replay/SKILL.md"),
    },
    AgentPackAsset {
        relative_path: ".agents/agents/molock-mock-architect.md",
        content: include_str!("../../integrations/agent-pack/agents/molock-mock-architect.md"),
    },
];

/// Options controlling [`install_agent_pack`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstallOptions {
    /// Overwrite modified Molock asset files and replace an existing `molock` MCP server entry.
    pub force: bool,
    /// Optional Molock Admin API base URL embedded into the `molock` MCP server `args`.
    pub admin_url: Option<String>,
}

/// Outcome recorded for each file processed by [`install_agent_pack`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAction {
    /// File did not exist and was newly created.
    Created,
    /// Existing file was updated (either merged with a missing `molock` key or overwritten with `--force`).
    Updated,
    /// Existing file already matched the expected content.
    Unchanged,
    /// Existing customized file or `molock` MCP entry was preserved because `--force` was not set.
    SkippedExisting,
}

impl FileAction {
    /// Returns a concise human-readable status label for CLI reporting.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
            Self::Unchanged => "unchanged",
            Self::SkippedExisting => "skipped (exists; use --force to overwrite)",
        }
    }
}

/// Per-file installation result returned inside [`InstallReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStatus {
    /// Destination path relative to [`InstallReport::target_dir`].
    pub path: String,
    /// Action taken on this file.
    pub action: FileAction,
}

/// Summary of all files inspected or written by [`install_agent_pack`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallReport {
    /// Target workspace directory where the Agent Pack was installed.
    pub target_dir: PathBuf,
    /// Status recorded for every asset and MCP configuration file.
    pub files: Vec<FileStatus>,
}

/// Builds the canonical `"molock"` entry to insert under `"mcpServers"`.
///
/// When `admin_url` is supplied, validates it via [`normalize_admin_url`] and appends
/// `["--admin-url", "<normalized-url>"]` to the command arguments.
///
/// # Errors
///
/// Returns an error if the embedded `mcp.json` snippet is invalid or if `admin_url` fails
/// [`normalize_admin_url`] validation.
pub fn molock_mcp_server_entry(admin_url: Option<&str>) -> anyhow::Result<Value> {
    let snippet: Value = serde_json::from_str(MCP_SNIPPET_JSON)
        .with_context(|| "Failed to parse embedded integrations/agent-pack/mcp.json")?;
    let mut entry = snippet
        .get("mcpServers")
        .and_then(|servers| servers.get("molock"))
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Embedded mcp.json is missing 'mcpServers.molock'"))?;

    if let Some(raw_url) = admin_url {
        let normalized = normalize_admin_url(raw_url)?;
        let obj = entry
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("Embedded 'mcpServers.molock' must be a JSON object"))?;
        obj.insert(
            "args".to_string(),
            json!(["mcp", "--admin-url", normalized.as_str()]),
        );
    }

    Ok(entry)
}

/// Installs the embedded Apache-2.0 Molock Agent Pack idempotently into `root`.
///
/// Creates `.agents/skills/*/SKILL.md`, `.agents/agents/molock-mock-architect.md`, and merges
/// the `molock` MCP server entry into `.mcp.json` and `.agents/mcp_config.json` without removing
/// other configured MCP servers (such as `uirapia` or `sumex`). Existing customized Molock files
/// or `molock` MCP entries are skipped unless [`InstallOptions::force`] is `true`.
///
/// # Errors
///
/// Returns an error if `options.admin_url` is invalid, if an existing MCP JSON file cannot be
/// parsed as a JSON object with an object `mcpServers` field, or if a filesystem write fails.
pub fn install_agent_pack(root: &Path, options: &InstallOptions) -> anyhow::Result<InstallReport> {
    let molock_entry = molock_mcp_server_entry(options.admin_url.as_deref())?;
    let mut files = Vec::with_capacity(AGENT_PACK_ASSETS.len() + MCP_CONFIG_PATHS.len());

    for asset in AGENT_PACK_ASSETS {
        let dest = root.join(asset.relative_path);
        let action = write_asset_idempotent(&dest, asset.content, options.force)?;
        files.push(FileStatus {
            path: asset.relative_path.to_string(),
            action,
        });
    }

    for rel_path in MCP_CONFIG_PATHS {
        let dest = root.join(rel_path);
        let action = merge_mcp_config(&dest, &molock_entry, options.force)?;
        files.push(FileStatus {
            path: (*rel_path).to_string(),
            action,
        });
    }

    Ok(InstallReport {
        target_dir: root.to_path_buf(),
        files,
    })
}

fn write_asset_idempotent(dest: &Path, content: &str, force: bool) -> anyhow::Result<FileAction> {
    if dest.exists() {
        let existing = fs::read_to_string(dest)
            .with_context(|| format!("Failed to read existing asset '{}'", dest.display()))?;
        if existing == content {
            return Ok(FileAction::Unchanged);
        }
        if !force {
            return Ok(FileAction::SkippedExisting);
        }
        fs::write(dest, content.as_bytes())
            .with_context(|| format!("Failed to overwrite asset '{}'", dest.display()))?;
        return Ok(FileAction::Updated);
    }

    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create directory '{}'", parent.display()))?;
    }
    fs::write(dest, content.as_bytes())
        .with_context(|| format!("Failed to write asset '{}'", dest.display()))?;
    Ok(FileAction::Created)
}

fn merge_mcp_config(dest: &Path, molock_entry: &Value, force: bool) -> anyhow::Result<FileAction> {
    if !dest.exists() {
        let mut servers = Map::new();
        servers.insert("molock".to_string(), molock_entry.clone());
        let mut root = Map::new();
        root.insert("mcpServers".to_string(), Value::Object(servers));

        if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create directory '{}'", parent.display()))?;
        }
        write_pretty_json(dest, &Value::Object(root))?;
        return Ok(FileAction::Created);
    }

    let raw = fs::read_to_string(dest)
        .with_context(|| format!("Failed to read MCP config '{}'", dest.display()))?;
    let mut doc: Value = serde_json::from_str(&raw)
        .with_context(|| format!("Failed to parse existing MCP config '{}'", dest.display()))?;

    let root_obj = doc.as_object_mut().ok_or_else(|| {
        anyhow::anyhow!(
            "Existing MCP config '{}' must have a JSON object root",
            dest.display()
        )
    })?;

    let servers_val = root_obj
        .entry("mcpServers".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    let servers_obj = servers_val.as_object_mut().ok_or_else(|| {
        anyhow::anyhow!(
            "Existing MCP config '{}' field 'mcpServers' must be a JSON object",
            dest.display()
        )
    })?;

    match servers_obj.get("molock") {
        None => {
            servers_obj.insert("molock".to_string(), molock_entry.clone());
            write_pretty_json(dest, &doc)?;
            Ok(FileAction::Updated)
        }
        Some(existing) if existing == molock_entry => Ok(FileAction::Unchanged),
        Some(_) if !force => Ok(FileAction::SkippedExisting),
        Some(_) => {
            servers_obj.insert("molock".to_string(), molock_entry.clone());
            write_pretty_json(dest, &doc)?;
            Ok(FileAction::Updated)
        }
    }
}

fn write_pretty_json(dest: &Path, value: &Value) -> anyhow::Result<()> {
    let mut serialized = serde_json::to_string_pretty(value)
        .with_context(|| format!("Failed to serialize MCP config '{}'", dest.display()))?;
    serialized.push('\n');
    fs::write(dest, serialized.as_bytes())
        .with_context(|| format!("Failed to write MCP config '{}'", dest.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_embedded_mcp_snippet_and_admin_url_entry() {
        let base = molock_mcp_server_entry(None).unwrap();
        assert_eq!(base, json!({ "command": "molock", "args": ["mcp"] }));

        let with_url = molock_mcp_server_entry(Some("http://127.0.0.1:8080/__molock/")).unwrap();
        assert_eq!(
            with_url,
            json!({
                "command": "molock",
                "args": ["mcp", "--admin-url", "http://127.0.0.1:8080/__molock"]
            })
        );

        assert!(molock_mcp_server_entry(Some("ftp://invalid")).is_err());
    }

    #[test]
    fn test_install_agent_pack_fresh_and_idempotent() {
        let dir = tempdir().unwrap();
        let first = install_agent_pack(dir.path(), &InstallOptions::default()).unwrap();
        assert_eq!(first.files.len(), 7);
        assert!(first.files.iter().all(|f| f.action == FileAction::Created));

        for asset in AGENT_PACK_ASSETS {
            assert_eq!(
                fs::read_to_string(dir.path().join(asset.relative_path)).unwrap(),
                asset.content
            );
        }

        let second = install_agent_pack(dir.path(), &InstallOptions::default()).unwrap();
        assert!(second
            .files
            .iter()
            .all(|f| f.action == FileAction::Unchanged));
    }

    #[test]
    fn test_install_preserves_existing_servers_and_respects_force() {
        let dir = tempdir().unwrap();
        let existing_mcp = json!({
            "customRootKey": true,
            "mcpServers": {
                "uirapia": { "command": "uirapia", "args": ["mcp"] },
                "sumex": { "command": "sumex", "args": ["mcp"] }
            }
        });
        fs::write(
            dir.path().join(".mcp.json"),
            serde_json::to_string_pretty(&existing_mcp).unwrap(),
        )
        .unwrap();

        let report = install_agent_pack(dir.path(), &InstallOptions::default()).unwrap();
        let mcp_status = report.files.iter().find(|f| f.path == ".mcp.json").unwrap();
        assert_eq!(mcp_status.action, FileAction::Updated);

        let merged: Value =
            serde_json::from_str(&fs::read_to_string(dir.path().join(".mcp.json")).unwrap())
                .unwrap();
        assert_eq!(merged["customRootKey"], true);
        assert_eq!(merged["mcpServers"]["uirapia"]["command"], "uirapia");
        assert_eq!(merged["mcpServers"]["sumex"]["command"], "sumex");
        assert_eq!(
            merged["mcpServers"]["molock"],
            json!({ "command": "molock", "args": ["mcp"] })
        );

        // Customize one skill and the molock MCP entry
        let skill_path = dir.path().join(AGENT_PACK_ASSETS[0].relative_path);
        fs::write(&skill_path, "# customized skill\n").unwrap();

        let skip_report = install_agent_pack(
            dir.path(),
            &InstallOptions {
                force: false,
                admin_url: Some("http://127.0.0.1:9091".to_string()),
            },
        )
        .unwrap();
        assert_eq!(
            skip_report
                .files
                .iter()
                .find(|f| f.path == AGENT_PACK_ASSETS[0].relative_path)
                .unwrap()
                .action,
            FileAction::SkippedExisting
        );
        assert_eq!(
            skip_report
                .files
                .iter()
                .find(|f| f.path == ".mcp.json")
                .unwrap()
                .action,
            FileAction::SkippedExisting
        );
        assert_eq!(
            fs::read_to_string(&skill_path).unwrap(),
            "# customized skill\n"
        );

        // Force overwrites only Molock assets and the 'molock' MCP entry
        let force_report = install_agent_pack(
            dir.path(),
            &InstallOptions {
                force: true,
                admin_url: Some("http://127.0.0.1:9091/".to_string()),
            },
        )
        .unwrap();
        assert_eq!(
            force_report
                .files
                .iter()
                .find(|f| f.path == AGENT_PACK_ASSETS[0].relative_path)
                .unwrap()
                .action,
            FileAction::Updated
        );
        assert_eq!(
            force_report
                .files
                .iter()
                .find(|f| f.path == ".mcp.json")
                .unwrap()
                .action,
            FileAction::Updated
        );
        assert_eq!(
            fs::read_to_string(&skill_path).unwrap(),
            AGENT_PACK_ASSETS[0].content
        );
        let forced: Value =
            serde_json::from_str(&fs::read_to_string(dir.path().join(".mcp.json")).unwrap())
                .unwrap();
        assert_eq!(forced["mcpServers"]["uirapia"]["command"], "uirapia");
        assert_eq!(forced["mcpServers"]["sumex"]["command"], "sumex");
        assert_eq!(
            forced["mcpServers"]["molock"]["args"],
            json!(["mcp", "--admin-url", "http://127.0.0.1:9091/"])
        );
    }

    #[test]
    fn test_install_rejects_invalid_admin_url_and_malformed_mcp_json() {
        let dir = tempdir().unwrap();
        let err = install_agent_pack(
            dir.path(),
            &InstallOptions {
                force: false,
                admin_url: Some("ftp://bad".to_string()),
            },
        );
        assert!(err.is_err());
        assert!(!dir.path().join(".mcp.json").exists());

        let bad_json_path = dir.path().join(".mcp.json");
        fs::write(&bad_json_path, "{broken-json").unwrap();
        assert!(install_agent_pack(dir.path(), &InstallOptions::default()).is_err());
        assert_eq!(fs::read_to_string(&bad_json_path).unwrap(), "{broken-json");

        fs::write(&bad_json_path, "[]").unwrap();
        assert!(install_agent_pack(dir.path(), &InstallOptions::default()).is_err());

        fs::write(&bad_json_path, r#"{"mcpServers":"not-an-object"}"#).unwrap();
        assert!(install_agent_pack(dir.path(), &InstallOptions::default()).is_err());
    }
}
