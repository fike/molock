// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use arc_swap::ArcSwap;
use molock::config::types::ServerConfig;
use molock::config::{Config, Endpoint, Response, TelemetryConfig};
use molock::mcp::REDACTED_HEADER_VALUE;
use molock::rules::RuleEngine;
use molock::server::app::{run_servers_with_recorder, serve_until_shutdown};
use serde_json::{json, Value};
use std::process::Stdio;
use std::sync::Arc;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

const EXPECTED_TOOLS: &[&str] = &[
    "molock_validate_config",
    "molock_import_openapi",
    "molock_list_endpoints",
    "molock_query_requests",
    "molock_verify_requests",
    "molock_reset_state",
    "molock_upsert_stub",
    "molock_delete_stub",
];

fn sample_config() -> Config {
    Config {
        server: ServerConfig {
            host: "127.0.0.1".to_string(),
            port: 0,
            admin_port: Some(0),
            workers: 1,
            ..ServerConfig::default()
        },
        telemetry: TelemetryConfig {
            enabled: false,
            ..TelemetryConfig::default()
        },
        endpoints: vec![
            Endpoint {
                name: "ItemGet".to_string(),
                method: "GET".to_string(),
                path: "/items/1".to_string(),
                responses: vec![Response {
                    status: 200,
                    body: Some("base-item".to_string()),
                    default: true,
                    ..Response::default()
                }],
                ..Endpoint::default()
            },
            Endpoint {
                name: "StatefulStep".to_string(),
                method: "GET".to_string(),
                path: "/step".to_string(),
                stateful: true,
                state_key: Some("client_ip".to_string()),
                responses: vec![
                    Response {
                        status: 200,
                        body: Some("step-1".to_string()),
                        condition: Some("request_count == 1".to_string()),
                        ..Response::default()
                    },
                    Response {
                        status: 200,
                        body: Some("step-2".to_string()),
                        default: true,
                        ..Response::default()
                    },
                ],
                ..Endpoint::default()
            },
        ],
        ..Config::default()
    }
}

async fn post_mcp(client: &reqwest::Client, url: &str, payload: &Value) -> Value {
    let resp = client
        .post(url)
        .json(payload)
        .send()
        .await
        .expect("send MCP HTTP POST");
    assert_eq!(resp.status(), 200);
    resp.json::<Value>().await.expect("decode MCP JSON")
}

async fn send_stdio_rpc<W, R>(writer: &mut W, reader: &mut R, payload: &Value) -> Value
where
    W: AsyncWriteExt + Unpin,
    R: AsyncBufReadExt + Unpin,
{
    let encoded = serde_json::to_string(payload).expect("encode JSON-RPC request");
    writer.write_all(encoded.as_bytes()).await.unwrap();
    writer.write_all(b"\n").await.unwrap();
    writer.flush().await.unwrap();

    let mut line = String::new();
    let bytes = reader.read_line(&mut line).await.unwrap();
    assert!(bytes > 0, "unexpected EOF from molock mcp stdio");
    serde_json::from_str(&line).expect("decode JSON-RPC response")
}

#[tokio::test]
async fn test_mcp_http_sse_all_8_tools_redaction_session_and_cwe22() {
    let cfg = sample_config();
    let swap = Arc::new(ArcSwap::from(Arc::new(
        RuleEngine::try_new(&cfg.endpoints).unwrap(),
    )));
    let servers = run_servers_with_recorder(cfg, swap, None).await.unwrap();
    let mock_addr = servers.mock_addr;
    let admin_addr = servers.admin_addr.unwrap();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let serve_task = tokio::spawn(serve_until_shutdown(servers, async move {
        let _ = shutdown_rx.await;
    }));

    let client = reqwest::Client::new();
    let mcp_url = format!("http://{mock_addr}/__molock/mcp");
    let admin_mcp_url = format!("http://{admin_addr}/mcp");

    // 1. Initialize, notification, GET SSE, POST SSE, DELETE, and tools/list
    let init_resp = client
        .post(&mcp_url)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(init_resp.status(), 200);
    assert!(init_resp.headers().get("Mcp-Session-Id").is_some());
    let init_json: Value = init_resp.json().await.unwrap();
    assert_eq!(init_json["result"]["protocolVersion"], "2025-03-26");

    let notif = client
        .post(&admin_mcp_url)
        .json(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .send()
        .await
        .unwrap();
    assert_eq!(notif.status(), 202);

    let sse_get = client
        .get(&admin_mcp_url)
        .header("Accept", "text/event-stream")
        .send()
        .await
        .unwrap();
    assert_eq!(sse_get.status(), 200);
    assert!(sse_get.text().await.unwrap().contains("event: ready"));

    let sse_post = client
        .post(&mcp_url)
        .header("Accept", "text/event-stream")
        .json(&json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }))
        .send()
        .await
        .unwrap();
    assert_eq!(sse_post.status(), 200);
    assert!(sse_post.text().await.unwrap().contains("event: message"));

    let del_resp = client.delete(&admin_mcp_url).send().await.unwrap();
    assert_eq!(del_resp.status(), 204);

    let tools_json = post_mcp(
        &client,
        &mcp_url,
        &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
    )
    .await;
    let tool_names: Vec<&str> = tools_json["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(tool_names, EXPECTED_TOOLS);

    // 2. Offline tools with inline payloads and CWE-22 blocking over HTTP
    let spec = "openapi: '3.0.3'\ninfo:\n  title: Inline\n  version: '1.0'\npaths:\n  /ok:\n    get:\n      responses:\n        '200':\n          description: ok\n";
    let import_ok = post_mcp(
        &client,
        &admin_mcp_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "molock_import_openapi", "arguments": { "spec": spec } }
        }),
    )
    .await;
    assert_eq!(import_ok["result"]["isError"], false);
    let imported_yaml = import_ok["result"]["structuredContent"]["yaml"]
        .as_str()
        .unwrap();

    let validate_ok = post_mcp(
        &client,
        &admin_mcp_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "molock_validate_config", "arguments": { "yaml": imported_yaml } }
        }),
    )
    .await;
    assert_eq!(validate_ok["result"]["structuredContent"]["valid"], true);

    let validate_bad = post_mcp(
        &client,
        &admin_mcp_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": { "name": "molock_validate_config", "arguments": { "yaml": "endpoints:\n  - name: Bad\n    method: GET\n    path: /b\n    responses:\n      - status: 999\n" } }
        }),
    )
    .await;
    assert_eq!(validate_bad["result"]["isError"], false);
    assert_eq!(validate_bad["result"]["structuredContent"]["valid"], false);

    for (tool, args) in [
        (
            "molock_validate_config",
            json!({ "config_path": "/etc/passwd" }),
        ),
        (
            "molock_validate_config",
            json!({ "yaml": "endpoints:\n  - name: X\n    method: GET\n    path: /x\n    schema_file: /etc/passwd\n    responses:\n      - status: 200\n" }),
        ),
        (
            "molock_import_openapi",
            json!({ "openapi_path": "/etc/passwd" }),
        ),
        (
            "molock_import_openapi",
            json!({ "spec": spec, "output_path": "/tmp/evil.yaml" }),
        ),
        (
            "molock_list_endpoints",
            json!({ "config_path": "/etc/passwd" }),
        ),
        (
            "molock_upsert_stub",
            json!({
                "endpoint": {
                    "name": "BadStub",
                    "method": "GET",
                    "path": "/bad",
                    "responses": [{ "status": 200, "body_file": "/etc/passwd", "default": true }]
                }
            }),
        ),
    ] {
        let blocked = post_mcp(
            &client,
            &mcp_url,
            &json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": { "name": tool, "arguments": args }
            }),
        )
        .await;
        assert_eq!(
            blocked["result"]["isError"], true,
            "expected CWE-22 block for {tool}"
        );
    }

    // 3. List live endpoints and upsert/delete dynamic stub
    let listed = post_mcp(
        &client,
        &mcp_url,
        &json!({ "jsonrpc": "2.0", "id": 8, "method": "tools/call", "params": { "name": "molock_list_endpoints" } }),
    )
    .await;
    assert_eq!(listed["result"]["structuredContent"]["total"], 2);

    let upserted = post_mcp(
        &client,
        &mcp_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "molock_upsert_stub",
                "arguments": {
                    "endpoint": {
                        "name": "ItemGet",
                        "method": "GET",
                        "path": "/items/1",
                        "responses": [{ "status": 200, "body": "dynamic-item", "default": true }]
                    }
                }
            }
        }),
    )
    .await;
    assert_eq!(upserted["result"]["isError"], false);
    assert_eq!(
        client
            .get(format!("http://{mock_addr}/items/1"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "dynamic-item"
    );

    // 4. Traffic with sensitive headers across two sessions
    for sess in ["sess-alpha", "sess-beta"] {
        let body = client
            .get(format!("http://{mock_addr}/step"))
            .header("X-Molock-Session", sess)
            .header("Authorization", "Bearer test-secret-token")
            .header("Cookie", "sid=test-cookie")
            .header("X-Api-Key", "test-api-key-123")
            .header("X-Trace", "trace-42")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert_eq!(body, "step-1");
    }

    let queried = post_mcp(
        &client,
        &mcp_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": { "name": "molock_query_requests", "arguments": { "path": "/step", "session": "sess-alpha" } }
        }),
    )
    .await;
    let reqs = queried["result"]["structuredContent"]["requests"]
        .as_array()
        .unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0]["session"], "sess-alpha");
    assert_eq!(reqs[0]["headers"]["authorization"], REDACTED_HEADER_VALUE);
    assert_eq!(reqs[0]["headers"]["cookie"], REDACTED_HEADER_VALUE);
    assert_eq!(reqs[0]["headers"]["x-api-key"], REDACTED_HEADER_VALUE);
    assert_eq!(reqs[0]["headers"]["x-trace"], "trace-42");

    let verify_ok = post_mcp(
        &client,
        &mcp_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": { "name": "molock_verify_requests", "arguments": { "path": "/step", "session": "sess-alpha", "exact": 1 } }
        }),
    )
    .await;
    assert_eq!(verify_ok["result"]["structuredContent"]["verified"], true);

    let verify_fail = post_mcp(
        &client,
        &mcp_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": { "name": "molock_verify_requests", "arguments": { "path": "/step", "session": "sess-alpha", "exact": 3 } }
        }),
    )
    .await;
    assert_eq!(verify_fail["result"]["isError"], false);
    assert_eq!(
        verify_fail["result"]["structuredContent"]["verified"],
        false
    );
    let recent = verify_fail["result"]["structuredContent"]["recent_requests"]
        .as_array()
        .unwrap();
    assert!(recent.iter().all(|r| r["session"] == "sess-alpha"));
    assert_eq!(recent[0]["headers"]["authorization"], REDACTED_HEADER_VALUE);

    // 5. Reset only sess-alpha state; sess-beta continues to step-2
    let reset = post_mcp(
        &client,
        &mcp_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": { "name": "molock_reset_state", "arguments": { "session": "sess-alpha" } }
        }),
    )
    .await;
    assert_eq!(reset["result"]["structuredContent"]["reset"], true);

    assert_eq!(
        client
            .get(format!("http://{mock_addr}/step"))
            .header("X-Molock-Session", "sess-alpha")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "step-1"
    );
    assert_eq!(
        client
            .get(format!("http://{mock_addr}/step"))
            .header("X-Molock-Session", "sess-beta")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "step-2"
    );

    // 6. Delete stub restores base route; second delete reports isError
    let deleted = post_mcp(
        &client,
        &mcp_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": { "name": "molock_delete_stub", "arguments": { "name": "ItemGet" } }
        }),
    )
    .await;
    assert_eq!(deleted["result"]["structuredContent"]["deleted"], true);
    assert_eq!(
        client
            .get(format!("http://{mock_addr}/items/1"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "base-item"
    );

    let deleted_again = post_mcp(
        &client,
        &mcp_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "tools/call",
            "params": { "name": "molock_delete_stub", "arguments": { "name": "ItemGet" } }
        }),
    )
    .await;
    assert_eq!(deleted_again["result"]["isError"], true);

    shutdown_tx.send(()).unwrap();
    serve_task.await.unwrap().unwrap();
}

#[tokio::test]
async fn test_mcp_stdio_binary_offline_and_admin_url_proxy() {
    let temp = TempDir::new().unwrap();
    let openapi_file = temp.path().join("pet.yaml");
    let imported_yaml = temp.path().join("molock-pet.yaml");
    std::fs::write(
        &openapi_file,
        "openapi: '3.0.3'\ninfo:\n  title: Pet\n  version: '1.0'\npaths:\n  /pets:\n    get:\n      responses:\n        '200':\n          description: ok\n",
    )
    .unwrap();

    // 1. Offline stdio mode
    let mut offline_child = Command::new(env!("CARGO_BIN_EXE_molock"))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = offline_child.stdin.take().unwrap();
    let mut stdout = BufReader::new(offline_child.stdout.take().unwrap());

    let init = send_stdio_rpc(
        &mut stdin,
        &mut stdout,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
    )
    .await;
    assert_eq!(init["result"]["serverInfo"]["name"], "molock");

    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n")
        .await
        .unwrap();
    stdin.flush().await.unwrap();

    let tools = send_stdio_rpc(
        &mut stdin,
        &mut stdout,
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    )
    .await;
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 8);

    let imported = send_stdio_rpc(
        &mut stdin,
        &mut stdout,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "molock_import_openapi",
                "arguments": {
                    "openapi_path": openapi_file.to_str().unwrap(),
                    "output_path": imported_yaml.to_str().unwrap()
                }
            }
        }),
    )
    .await;
    assert_eq!(imported["result"]["isError"], false);
    assert!(imported_yaml.is_file());

    let validated = send_stdio_rpc(
        &mut stdin,
        &mut stdout,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "molock_validate_config",
                "arguments": { "config_path": imported_yaml.to_str().unwrap() }
            }
        }),
    )
    .await;
    assert_eq!(validated["result"]["structuredContent"]["valid"], true);

    let listed = send_stdio_rpc(
        &mut stdin,
        &mut stdout,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "molock_list_endpoints",
                "arguments": { "config_path": imported_yaml.to_str().unwrap() }
            }
        }),
    )
    .await;
    assert_eq!(listed["result"]["structuredContent"]["total"], 1);

    let no_admin = send_stdio_rpc(
        &mut stdin,
        &mut stdout,
        &json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": { "name": "molock_query_requests", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(no_admin["result"]["isError"], true);
    assert!(no_admin["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("--admin-url"));

    drop(stdin);
    assert!(offline_child.wait().await.unwrap().success());

    // 2. Live --admin-url stdio proxy mode
    let cfg = sample_config();
    let swap = Arc::new(ArcSwap::from(Arc::new(
        RuleEngine::try_new(&cfg.endpoints).unwrap(),
    )));
    let servers = run_servers_with_recorder(cfg, swap, None).await.unwrap();
    let mock_addr = servers.mock_addr;
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let serve_task = tokio::spawn(serve_until_shutdown(servers, async move {
        let _ = shutdown_rx.await;
    }));

    let mut proxy_child = Command::new(env!("CARGO_BIN_EXE_molock"))
        .args([
            "mcp",
            "--admin-url",
            &format!("http://{mock_addr}/__molock"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut p_in = proxy_child.stdin.take().unwrap();
    let mut p_out = BufReader::new(proxy_child.stdout.take().unwrap());

    let listed_live = send_stdio_rpc(
        &mut p_in,
        &mut p_out,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "molock_list_endpoints", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(listed_live["result"]["structuredContent"]["total"], 2);

    let upserted = send_stdio_rpc(
        &mut p_in,
        &mut p_out,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "molock_upsert_stub",
                "arguments": {
                    "endpoint": {
                        "name": "ItemGet",
                        "method": "GET",
                        "path": "/items/1",
                        "responses": [{ "status": 200, "body": "proxy-stub", "default": true }]
                    }
                }
            }
        }),
    )
    .await;
    assert_eq!(upserted["result"]["isError"], false);

    let http_client = reqwest::Client::new();
    let hit = http_client
        .get(format!("http://{mock_addr}/items/1"))
        .header("X-Molock-Session", "stdio-sess")
        .header("Authorization", "Bearer test-secret-token")
        .header("X-Api-Key", "test-api-key-123")
        .send()
        .await
        .unwrap();
    assert_eq!(hit.text().await.unwrap(), "proxy-stub");

    let queried = send_stdio_rpc(
        &mut p_in,
        &mut p_out,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "molock_query_requests",
                "arguments": { "session": "stdio-sess" }
            }
        }),
    )
    .await;
    let entry = &queried["result"]["structuredContent"]["requests"][0];
    assert_eq!(entry["headers"]["authorization"], REDACTED_HEADER_VALUE);
    assert_eq!(entry["headers"]["x-api-key"], REDACTED_HEADER_VALUE);

    let verified_ok = send_stdio_rpc(
        &mut p_in,
        &mut p_out,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "molock_verify_requests",
                "arguments": { "session": "stdio-sess", "exact": 1 }
            }
        }),
    )
    .await;
    assert_eq!(verified_ok["result"]["structuredContent"]["verified"], true);

    let verified_fail = send_stdio_rpc(
        &mut p_in,
        &mut p_out,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "molock_verify_requests",
                "arguments": { "session": "stdio-sess", "exact": 5 }
            }
        }),
    )
    .await;
    assert_eq!(verified_fail["result"]["isError"], false);
    assert_eq!(
        verified_fail["result"]["structuredContent"]["verified"],
        false
    );
    assert_eq!(
        verified_fail["result"]["structuredContent"]["recent_requests"][0]["headers"]
            ["authorization"],
        REDACTED_HEADER_VALUE
    );

    let reset = send_stdio_rpc(
        &mut p_in,
        &mut p_out,
        &json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": { "name": "molock_reset_state", "arguments": { "session": "stdio-sess" } }
        }),
    )
    .await;
    assert_eq!(reset["result"]["structuredContent"]["reset"], true);

    let deleted = send_stdio_rpc(
        &mut p_in,
        &mut p_out,
        &json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": { "name": "molock_delete_stub", "arguments": { "name": "ItemGet" } }
        }),
    )
    .await;
    assert_eq!(deleted["result"]["structuredContent"]["deleted"], true);

    drop(p_in);
    assert!(proxy_child.wait().await.unwrap().success());

    // 3. Invalid --admin-url scheme exits non-zero cleanly
    let bad_url = Command::new(env!("CARGO_BIN_EXE_molock"))
        .args(["mcp", "--admin-url", "ftp://invalid"])
        .output()
        .await
        .unwrap();
    assert!(!bad_url.status.success());

    shutdown_tx.send(()).unwrap();
    serve_task.await.unwrap().unwrap();
}
