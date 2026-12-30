// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use serde_json::{json, Value};
use std::fs;
use std::process::Command;
use tempfile::TempDir;

#[test]
fn test_cli_init_agents_idempotent_preserves_existing_mcp_servers_and_force_override() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();

    fs::write(
        root.join(".mcp.json"),
        serde_json::to_string_pretty(&json!({
            "mcpServers": {
                "uirapia": { "command": "uirapia", "args": ["mcp"] },
                "sumex": { "command": "sumex", "args": ["mcp"] }
            }
        }))
        .unwrap(),
    )
    .unwrap();
    fs::create_dir_all(root.join(".agents")).unwrap();
    fs::write(
        root.join(".agents/mcp_config.json"),
        serde_json::to_string_pretty(&json!({
            "mcpServers": {
                "sumex": { "command": "sumex", "args": ["mcp"] }
            }
        }))
        .unwrap(),
    )
    .unwrap();

    // First install creates skills/agent and merges into both MCP configs
    let out1 = Command::new(env!("CARGO_BIN_EXE_molock"))
        .args(["init", "--agents", "--dir", root.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out1.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out1.stderr)
    );
    let stdout1 = String::from_utf8_lossy(&out1.stdout);
    assert!(stdout1.contains("Installed Molock Agent Pack"));

    for expected in [
        ".agents/skills/molock-openapi-mock/SKILL.md",
        ".agents/skills/molock-chaos-and-sse/SKILL.md",
        ".agents/skills/molock-verify-traffic/SKILL.md",
        ".agents/skills/molock-record-replay/SKILL.md",
        ".agents/agents/molock-mock-architect.md",
    ] {
        assert!(root.join(expected).is_file(), "missing {expected}");
    }

    let mcp_root: Value =
        serde_json::from_str(&fs::read_to_string(root.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(mcp_root["mcpServers"]["uirapia"]["command"], "uirapia");
    assert_eq!(mcp_root["mcpServers"]["sumex"]["command"], "sumex");
    assert_eq!(
        mcp_root["mcpServers"]["molock"],
        json!({ "command": "molock", "args": ["mcp"] })
    );

    let mcp_agents: Value =
        serde_json::from_str(&fs::read_to_string(root.join(".agents/mcp_config.json")).unwrap())
            .unwrap();
    assert_eq!(mcp_agents["mcpServers"]["sumex"]["command"], "sumex");
    assert_eq!(
        mcp_agents["mcpServers"]["molock"],
        json!({ "command": "molock", "args": ["mcp"] })
    );

    // Second install is completely idempotent
    let out2 = Command::new(env!("CARGO_BIN_EXE_molock"))
        .args(["init", "--agents", "--dir", root.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out2.status.success());
    let stdout2 = String::from_utf8_lossy(&out2.stdout);
    assert!(stdout2.contains("unchanged: .mcp.json"));
    assert!(stdout2.contains("unchanged: .agents/mcp_config.json"));

    // Customize a skill and 'molock' entry; without --force both are skipped
    let skill_file = root.join(".agents/skills/molock-openapi-mock/SKILL.md");
    fs::write(&skill_file, "# local override\n").unwrap();
    let mut custom_mcp = mcp_root.clone();
    custom_mcp["mcpServers"]["molock"] = json!({ "command": "custom-molock", "args": ["mcp"] });
    fs::write(
        root.join(".mcp.json"),
        serde_json::to_string_pretty(&custom_mcp).unwrap(),
    )
    .unwrap();

    let out3 = Command::new(env!("CARGO_BIN_EXE_molock"))
        .args(["init", "--agents", "--dir", root.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out3.status.success());
    let stdout3 = String::from_utf8_lossy(&out3.stdout);
    assert!(stdout3.contains("skipped"));
    assert_eq!(
        fs::read_to_string(&skill_file).unwrap(),
        "# local override\n"
    );
    let kept_mcp: Value =
        serde_json::from_str(&fs::read_to_string(root.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(kept_mcp["mcpServers"]["molock"]["command"], "custom-molock");
    assert_eq!(kept_mcp["mcpServers"]["uirapia"]["command"], "uirapia");
    assert_eq!(kept_mcp["mcpServers"]["sumex"]["command"], "sumex");

    // With --force and --admin-url, Molock assets and 'molock' entry update while others stay intact
    let out4 = Command::new(env!("CARGO_BIN_EXE_molock"))
        .args([
            "init",
            "--agents",
            "--force",
            "--admin-url",
            "http://127.0.0.1:8080/__molock",
            "--dir",
            root.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out4.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out4.stderr)
    );
    assert!(fs::read_to_string(&skill_file)
        .unwrap()
        .contains("molock-openapi-mock"));

    let forced_mcp: Value =
        serde_json::from_str(&fs::read_to_string(root.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(forced_mcp["mcpServers"]["uirapia"]["command"], "uirapia");
    assert_eq!(forced_mcp["mcpServers"]["sumex"]["command"], "sumex");
    assert_eq!(
        forced_mcp["mcpServers"]["molock"],
        json!({
            "command": "molock",
            "args": ["mcp", "--admin-url", "http://127.0.0.1:8080/__molock"]
        })
    );
}

#[test]
fn test_cli_init_without_agents_or_invalid_admin_url_fails() {
    let temp = TempDir::new().unwrap();

    let no_flag = Command::new(env!("CARGO_BIN_EXE_molock"))
        .arg("init")
        .output()
        .unwrap();
    assert!(!no_flag.status.success());
    assert!(String::from_utf8_lossy(&no_flag.stderr).contains("--agents"));

    let bad_url = Command::new(env!("CARGO_BIN_EXE_molock"))
        .args([
            "init",
            "--agents",
            "--admin-url",
            "ftp://bad",
            "--dir",
            temp.path().to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!bad_url.status.success());
    assert!(!temp.path().join(".mcp.json").exists());
}
