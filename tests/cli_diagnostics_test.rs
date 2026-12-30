// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use serde_json::Value;
use std::process::Command;
use tempfile::tempdir;

fn molock_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_molock"))
}

#[test]
fn test_cli_validate_text_and_json() {
    // Valid default repo config (text)
    let ok_text = molock_bin()
        .args(["validate", "--config", "config/molock-config.yaml"])
        .output()
        .expect("run molock validate");
    assert!(ok_text.status.success());
    let stdout = String::from_utf8_lossy(&ok_text.stdout);
    assert!(stdout.contains("Config valid:"), "stdout was: {stdout}");

    // Valid default repo config (json)
    let ok_json = molock_bin()
        .args([
            "validate",
            "--config",
            "config/molock-config.yaml",
            "--format",
            "json",
        ])
        .output()
        .expect("run molock validate --format json");
    assert!(ok_json.status.success());
    let parsed: Value = serde_json::from_slice(&ok_json.stdout).expect("valid JSON report");
    assert_eq!(parsed["valid"], true);
    assert!(parsed["endpoint_count"].as_u64().unwrap() > 0);
    assert!(parsed.get("errors").is_none());

    // Invalid config (text + json)
    let dir = tempdir().unwrap();
    let bad_path = dir.path().join("invalid.yaml");
    std::fs::write(
        &bad_path,
        r#"
endpoints:
  - name: "BrokenRegex"
    method: GET
    path: "/broken"
    path_regex: "["
    responses:
      - status: 200
"#,
    )
    .unwrap();

    let bad_text = molock_bin()
        .args(["validate", "--config", bad_path.to_str().unwrap()])
        .output()
        .expect("run molock validate on invalid config");
    assert!(!bad_text.status.success());
    let stderr = String::from_utf8_lossy(&bad_text.stderr);
    assert!(
        stderr.contains("Config invalid:") && stderr.contains("BrokenRegex"),
        "stderr was: {stderr}"
    );

    let bad_json = molock_bin()
        .args([
            "validate",
            "--config",
            bad_path.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .expect("run molock validate --format json on invalid config");
    assert!(!bad_json.status.success());
    assert!(
        bad_json.stderr.is_empty(),
        "expected empty stderr on JSON validation failure, got: {}",
        String::from_utf8_lossy(&bad_json.stderr)
    );
    let parsed_bad: Value = serde_json::from_slice(&bad_json.stdout).expect("valid JSON on error");
    assert_eq!(parsed_bad["valid"], false);
    let errors = parsed_bad["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1);
    assert!(errors[0]["message"]
        .as_str()
        .unwrap()
        .contains("BrokenRegex"));
}

#[test]
fn test_cli_routes_table_and_json_precedence() {
    let dir = tempdir().unwrap();
    let cfg_path = dir.path().join("routes.yaml");
    std::fs::write(
        &cfg_path,
        r#"
endpoints:
  - name: "Wildcard"
    method: GET
    path: "/*"
    responses:
      - status: 404
  - name: "UserParam"
    method: GET
    path: "/users/:id"
    stateful: true
    headers_regex:
      accept: "application/json"
    query_regex:
      expand: "true"
    schema:
      type: object
    proxy:
      target_url: "http://127.0.0.1:9000"
      mode: missing
    responses:
      - status: 200
      - status: 429
        condition: "request_count > 3"
  - name: "UserMe"
    method: GET
    path: "/users/me"
    responses:
      - status: 200
"#,
    )
    .unwrap();

    let table_out = molock_bin()
        .args(["routes", "--config", cfg_path.to_str().unwrap()])
        .output()
        .expect("run molock routes");
    assert!(table_out.status.success());
    let table = String::from_utf8_lossy(&table_out.stdout);
    let pos_me = table.find("UserMe").expect("UserMe in table");
    let pos_param = table.find("UserParam").expect("UserParam in table");
    let pos_wild = table.find("Wildcard").expect("Wildcard in table");
    assert!(pos_me < pos_param && pos_param < pos_wild);

    let json_out = molock_bin()
        .args([
            "routes",
            "--config",
            cfg_path.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .expect("run molock routes --format json");
    assert!(json_out.status.success());
    let parsed: Value = serde_json::from_slice(&json_out.stdout).expect("valid routes JSON");
    let routes = parsed["routes"].as_array().unwrap();
    let names: Vec<&str> = routes.iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["UserMe", "UserParam", "Wildcard"]);
    assert_eq!(routes[1]["precedence"], 2);
    assert_eq!(routes[1]["stateful"], true);
    assert_eq!(routes[1]["has_schema"], true);
    assert_eq!(routes[1]["proxy_mode"], "missing");
    assert_eq!(routes[1]["response_count"], 2);
    assert_eq!(
        routes[1]["header_constraints"],
        serde_json::json!(["accept"])
    );
    assert_eq!(
        routes[1]["query_constraints"],
        serde_json::json!(["expand"])
    );
}

#[test]
fn test_cli_schema_stdout_and_output_file() {
    let stdout_out = molock_bin()
        .args(["schema"])
        .output()
        .expect("run molock schema");
    assert!(stdout_out.status.success());
    let schema: Value = serde_json::from_slice(&stdout_out.stdout).expect("valid JSON Schema");
    assert_eq!(
        schema["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );

    let validator = jsonschema::validator_for(&schema).expect("schema compiles");
    let raw_cfg = std::fs::read_to_string("config/molock-config.yaml").unwrap();
    let cfg_val: Value = serde_saphyr::from_str(&raw_cfg).unwrap();
    assert!(validator.is_valid(&cfg_val));

    let dir = tempdir().unwrap();
    let schema_file = dir.path().join("molock-config.schema.json");
    let file_out = molock_bin()
        .args(["schema", "--output", schema_file.to_str().unwrap()])
        .output()
        .expect("run molock schema --output");
    assert!(file_out.status.success());
    let written: Value =
        serde_json::from_str(&std::fs::read_to_string(&schema_file).unwrap()).unwrap();
    assert_eq!(written, schema);
}
