// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use molock::config::types::{Config, Endpoint, Response, ServerConfig};
use molock::rules::RuleEngine;
use molock::server::{run_server, run_servers_with_recorder, serve_until_shutdown};
use std::sync::Arc;
use tokio::time::{timeout, Duration};

#[tokio::test]
async fn test_server_startup_and_shutdown() {
    let config = Config {
        server: ServerConfig {
            host: "127.0.0.1".to_string(),
            port: 0,
            workers: 1,
            max_request_size: 1024 * 1024,
            ..ServerConfig::default()
        },
        ..Config::default()
    };

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));

    let server = run_server(config, rule_engine)
        .await
        .expect("Failed to start server");
    let server_handle = server.handle();

    // Spawn server in background
    let server_task = tokio::spawn(server);

    // Shutdown the server immediately
    server_handle.stop(true).await;

    // Ensure the task finishes
    let _ = timeout(Duration::from_secs(1), server_task).await;

    // Verify telemetry shutdown is safe and idempotent
    molock::telemetry::shutdown_telemetry();
    molock::telemetry::shutdown_telemetry();
}

#[tokio::test]
async fn test_dedicated_admin_port_drains_on_shutdown() {
    let config = Config {
        server: ServerConfig {
            host: "127.0.0.1".to_string(),
            port: 0,
            workers: 1,
            max_request_size: 1024 * 1024,
            admin_port: Some(0),
            ..ServerConfig::default()
        },
        endpoints: vec![Endpoint {
            name: "Ping".to_string(),
            method: "GET".to_string(),
            path: "/ping".to_string(),
            responses: vec![Response {
                status: 200,
                body: Some("pong".to_string()),
                default: true,
                ..Response::default()
            }],
            ..Endpoint::default()
        }],
        ..Config::default()
    };

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let rule_engine_swap = Arc::new(arc_swap::ArcSwap::from(rule_engine));
    let servers = run_servers_with_recorder(config, rule_engine_swap, None)
        .await
        .expect("Failed to start servers");

    let mock_addr = servers.mock_addr;
    let admin_addr = servers
        .admin_addr
        .expect("Dedicated admin_addr must be bound");

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let serve_task = tokio::spawn(serve_until_shutdown(servers, async move {
        let _ = shutdown_rx.await;
    }));

    // Both mock and dedicated admin servers are live before shutdown
    let mock_resp = reqwest::get(format!("http://{mock_addr}/ping"))
        .await
        .unwrap();
    assert_eq!(mock_resp.status(), 200);

    let admin_url = format!("http://{admin_addr}/health");
    let admin_resp = reqwest::get(&admin_url).await.unwrap();
    assert_eq!(admin_resp.status(), 200);

    // Trigger coordinated graceful shutdown
    shutdown_tx.send(()).unwrap();
    timeout(Duration::from_secs(3), serve_task)
        .await
        .expect("serve_until_shutdown timed out")
        .expect("serve_task panicked")
        .expect("serve_until_shutdown returned error");

    // Both mock and dedicated admin listeners must be drained and closed after shutdown
    let client = reqwest::Client::new();
    let post_mock = client
        .get(format!("http://{mock_addr}/ping"))
        .timeout(Duration::from_millis(200))
        .send()
        .await;
    assert!(
        post_mock.is_err(),
        "Expected mock port to be closed after graceful shutdown"
    );

    let post_admin = client
        .get(&admin_url)
        .timeout(Duration::from_millis(200))
        .send()
        .await;
    assert!(
        post_admin.is_err(),
        "Expected dedicated admin_port to be drained and closed after shutdown"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn test_binary_sigterm_drains_mock_and_admin_ports() {
    struct ChildGuard(Option<std::process::Child>);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    let mock_probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mock_port = mock_probe.local_addr().unwrap().port();
    let admin_probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let admin_port = admin_probe.local_addr().unwrap().port();
    drop(mock_probe);
    drop(admin_probe);

    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("lifecycle.yaml");
    std::fs::write(
        &cfg_path,
        format!(
            "server:\n  host: 127.0.0.1\n  port: {mock_port}\n  admin_port: {admin_port}\n  workers: 1\ntelemetry:\n  enabled: false\nendpoints:\n  - name: \"Ping\"\n    method: GET\n    path: \"/ping\"\n    responses:\n      - status: 200\n        body: \"pong\"\n        default: true\n"
        ),
    )
    .unwrap();

    let child = std::process::Command::new(env!("CARGO_BIN_EXE_molock"))
        .arg("--config")
        .arg(&cfg_path)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("Failed to spawn molock binary");
    let mut guard = ChildGuard(Some(child));

    let client = reqwest::Client::new();
    let mock_url = format!("http://127.0.0.1:{mock_port}/ping");
    let admin_url = format!("http://127.0.0.1:{admin_port}/health");

    let mut ready = false;
    for _ in 0..50 {
        let mock_ok = client
            .get(&mock_url)
            .send()
            .await
            .is_ok_and(|r| r.status() == 200);
        let admin_ok = client
            .get(&admin_url)
            .send()
            .await
            .is_ok_and(|r| r.status() == 200);
        if mock_ok && admin_ok {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "Timed out waiting for mock and admin listeners");

    let pid = guard.0.as_ref().unwrap().id();
    let kill_status = std::process::Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .expect("Failed to send SIGTERM");
    assert!(kill_status.success());

    let child = guard.0.take().unwrap();
    let output = timeout(
        Duration::from_secs(5),
        tokio::task::spawn_blocking(move || child.wait_with_output()),
    )
    .await
    .expect("Timed out waiting for molock process to exit on SIGTERM")
    .unwrap()
    .unwrap();
    assert!(
        output.status.success(),
        "Expected clean exit on SIGTERM, got {:?}; stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );

    assert!(client.get(&mock_url).send().await.is_err());
    assert!(client.get(&admin_url).send().await.is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn test_binary_emits_console_logs_when_telemetry_disabled() {
    struct ChildGuard(Option<std::process::Child>);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    let mock_probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mock_port = mock_probe.local_addr().unwrap().port();
    drop(mock_probe);

    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("console-logs.yaml");
    std::fs::write(
        &cfg_path,
        format!(
            "server:\n  host: 127.0.0.1\n  port: {mock_port}\n  workers: 1\ntelemetry:\n  enabled: false\n  log_level: info\n  log_format: pretty\nendpoints:\n  - name: \"Ping\"\n    method: GET\n    path: \"/ping\"\n    responses:\n      - status: 200\n        body: \"pong\"\n        default: true\n"
        ),
    )
    .unwrap();

    let child = std::process::Command::new(env!("CARGO_BIN_EXE_molock"))
        .arg("--config")
        .arg(&cfg_path)
        .env_remove("RUST_LOG")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("Failed to spawn molock binary");
    let mut guard = ChildGuard(Some(child));

    let client = reqwest::Client::new();
    let mock_url = format!("http://127.0.0.1:{mock_port}/ping");

    let mut ready = false;
    for _ in 0..50 {
        if client
            .get(&mock_url)
            .send()
            .await
            .is_ok_and(|r| r.status() == 200)
        {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "Timed out waiting for mock listener");

    let pid = guard.0.as_ref().unwrap().id();
    let kill_status = std::process::Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .expect("Failed to send SIGTERM");
    assert!(kill_status.success());

    let child = guard.0.take().unwrap();
    let output = timeout(
        Duration::from_secs(5),
        tokio::task::spawn_blocking(move || child.wait_with_output()),
    )
    .await
    .expect("Timed out waiting for molock process to exit on SIGTERM")
    .unwrap()
    .unwrap();

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        combined.contains("Molock server is running on"),
        "Expected startup log on stdout/stderr when telemetry.enabled is false; got:\n{combined}"
    );
    assert!(
        combined.contains("Request completed") || combined.contains("Telemetry is disabled"),
        "Expected operational/telemetry logs on stdout/stderr when telemetry.enabled is false; got:\n{combined}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn test_binary_emits_json_console_logs_and_respects_rust_log_when_telemetry_disabled() {
    struct ChildGuard(Option<std::process::Child>);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    let mock_probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mock_port = mock_probe.local_addr().unwrap().port();
    drop(mock_probe);

    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("console-json-logs.yaml");
    std::fs::write(
        &cfg_path,
        format!(
            "server:\n  host: 127.0.0.1\n  port: {mock_port}\n  workers: 1\ntelemetry:\n  enabled: false\n  log_level: error\n  log_format: json\nendpoints:\n  - name: \"Ping\"\n    method: GET\n    path: \"/ping\"\n    responses:\n      - status: 200\n        body: \"pong\"\n        default: true\n"
        ),
    )
    .unwrap();

    let child = std::process::Command::new(env!("CARGO_BIN_EXE_molock"))
        .arg("--config")
        .arg(&cfg_path)
        .env("RUST_LOG", "info")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("Failed to spawn molock binary");
    let mut guard = ChildGuard(Some(child));

    let client = reqwest::Client::new();
    let mock_url = format!("http://127.0.0.1:{mock_port}/ping");

    let mut ready = false;
    for _ in 0..50 {
        if client
            .get(&mock_url)
            .send()
            .await
            .is_ok_and(|r| r.status() == 200)
        {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "Timed out waiting for mock listener");

    let pid = guard.0.as_ref().unwrap().id();
    let kill_status = std::process::Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .expect("Failed to send SIGTERM");
    assert!(kill_status.success());

    let child = guard.0.take().unwrap();
    let output = timeout(
        Duration::from_secs(5),
        tokio::task::spawn_blocking(move || child.wait_with_output()),
    )
    .await
    .expect("Timed out waiting for molock process to exit on SIGTERM")
    .unwrap()
    .unwrap();

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let json_lines: Vec<serde_json::Value> = combined
        .lines()
        .filter(|line| line.trim_start().starts_with('{'))
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    assert!(
        !json_lines.is_empty(),
        "Expected JSON log lines on stdout/stderr when log_format is json and RUST_LOG=info; got:\n{combined}"
    );
    assert!(
        combined.contains("Molock server is running on"),
        "Expected RUST_LOG=info to override log_level=error; got:\n{combined}"
    );
    let has_completed_event = json_lines.iter().any(|entry| {
        let fields = entry.get("fields");
        entry.get("level").and_then(|v| v.as_str()) == Some("INFO")
            && fields
                .and_then(|f| f.get("message"))
                .and_then(|v| v.as_str())
                == Some("Request completed")
            && fields
                .and_then(|f| f.get("method"))
                .and_then(|v| v.as_str())
                == Some("GET")
            && fields.and_then(|f| f.get("route")).and_then(|v| v.as_str()) == Some("/ping")
            && fields
                .and_then(|f| f.get("status"))
                .and_then(|v| v.as_u64())
                == Some(200)
    });
    assert!(
        has_completed_event,
        "Expected INFO 'Request completed' JSON log with method=GET, route=/ping, status=200; got:\n{combined}"
    );
    let redundant_info_logs: Vec<&serde_json::Value> = json_lines
        .iter()
        .filter(|entry| {
            entry.get("level").and_then(|v| v.as_str()) == Some("INFO")
                && matches!(
                    entry
                        .get("fields")
                        .and_then(|f| f.get("message"))
                        .and_then(|v| v.as_str()),
                    Some(
                        "Processing request"
                            | "Executing endpoint"
                            | "Request successful"
                            | "Adding delay to response"
                    )
                )
        })
        .collect();
    assert!(
        redundant_info_logs.is_empty(),
        "Expected no redundant INFO request lifecycle logs; got:\n{redundant_info_logs:?}"
    );
    let http_request_info_logs: Vec<&serde_json::Value> = json_lines
        .iter()
        .filter(|entry| {
            entry.get("level").and_then(|v| v.as_str()) == Some("INFO")
                && entry
                    .get("span")
                    .and_then(|s| s.get("name"))
                    .and_then(|v| v.as_str())
                    == Some("http.request")
        })
        .collect();
    assert_eq!(
        http_request_info_logs.len(),
        1,
        "Expected exactly 1 INFO log scoped to http.request span; got {}:\n{http_request_info_logs:?}",
        http_request_info_logs.len()
    );
}

#[test]
fn test_grafana_dashboard_and_datasources_parity() {
    use serde::de::{Deserializer, MapAccess, SeqAccess, Visitor};
    use std::collections::HashSet;
    use std::fmt;
    use std::path::Path;

    struct NoDuplicateKeys;
    impl<'de> serde::de::DeserializeSeed<'de> for NoDuplicateKeys {
        type Value = ();
        fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
            deserializer.deserialize_any(self)
        }
    }
    impl<'de> Visitor<'de> for NoDuplicateKeys {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("any valid JSON without duplicate object keys")
        }
        fn visit_bool<E>(self, _: bool) -> Result<(), E> {
            Ok(())
        }
        fn visit_i64<E>(self, _: i64) -> Result<(), E> {
            Ok(())
        }
        fn visit_u64<E>(self, _: u64) -> Result<(), E> {
            Ok(())
        }
        fn visit_f64<E>(self, _: f64) -> Result<(), E> {
            Ok(())
        }
        fn visit_str<E>(self, _: &str) -> Result<(), E> {
            Ok(())
        }
        fn visit_unit<E>(self) -> Result<(), E> {
            Ok(())
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
            while seq.next_element_seed(NoDuplicateKeys)?.is_some() {}
            Ok(())
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
            let mut seen = HashSet::new();
            while let Some(key) = map.next_key::<String>()? {
                if !seen.insert(key.clone()) {
                    return Err(serde::de::Error::custom(format!(
                        "duplicate JSON key: {key}"
                    )));
                }
                map.next_value_seed(NoDuplicateKeys)?;
            }
            Ok(())
        }
    }

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    if !manifest_dir.join("deployment").exists() {
        return;
    }
    let backup_path = manifest_dir.join("deployment/dashboards/molock-overview.json.backup");
    assert!(
        !backup_path.exists(),
        "Backup file {} should be deleted",
        backup_path.display()
    );

    let datasources_raw =
        std::fs::read_to_string(manifest_dir.join("deployment/grafana-datasources.yml"))
            .expect("Failed to read grafana-datasources.yml");
    let datasources_yaml: serde_json::Value =
        serde_saphyr::from_str(&datasources_raw).expect("Invalid grafana-datasources.yml");
    let datasources = datasources_yaml["datasources"]
        .as_array()
        .expect("datasources must be a YAML sequence");
    let prom_ds = datasources
        .iter()
        .find(|ds| ds["type"] == "prometheus")
        .expect("Prometheus datasource must exist");
    assert_eq!(
        prom_ds["uid"].as_str(),
        Some("prometheus"),
        "Prometheus datasource must declare uid: prometheus"
    );

    let dashboard_raw =
        std::fs::read_to_string(manifest_dir.join("deployment/dashboards/molock-overview.json"))
            .expect("Failed to read molock-overview.json");
    let mut de = serde_json::Deserializer::from_str(&dashboard_raw);
    serde::de::DeserializeSeed::deserialize(NoDuplicateKeys, &mut de)
        .expect("molock-overview.json must not contain duplicate keys");

    let dashboard: serde_json::Value =
        serde_json::from_str(&dashboard_raw).expect("molock-overview.json must be valid JSON");
    let panels = dashboard["panels"]
        .as_array()
        .expect("dashboard.panels must be an array");

    for panel in panels {
        assert_eq!(
            panel["datasource"]["uid"].as_str(),
            Some("prometheus"),
            "Panel {:?} datasource.uid must be prometheus",
            panel["id"]
        );
        let targets = panel["targets"]
            .as_array()
            .expect("panel.targets must be an array");
        for target in targets {
            assert_eq!(
                target["datasource"]["uid"].as_str(),
                Some("prometheus"),
                "Target in panel {:?} datasource.uid must be prometheus",
                panel["id"]
            );
        }
    }

    let find_panel = |id: u64| -> &serde_json::Value {
        panels
            .iter()
            .find(|p| p["id"].as_u64() == Some(id))
            .unwrap_or_else(|| panic!("Missing panel id {id}"))
    };

    assert_eq!(
        find_panel(2)["targets"][0]["expr"].as_str(),
        Some("rate(http_server_request_count_total[5m])")
    );
    assert_eq!(
        find_panel(3)["targets"][0]["expr"].as_str(),
        Some("histogram_quantile(0.95, sum by (le, http_route) (rate(http_server_request_duration_milliseconds_bucket[5m])))")
    );
    assert_eq!(
        find_panel(4)["targets"][0]["expr"].as_str(),
        Some("sum by (http_response_status_code) (rate(http_server_request_count_total[5m]))")
    );
    assert_eq!(
        find_panel(4)["targets"][0]["legendFormat"].as_str(),
        Some("{{http_response_status_code}}")
    );
    assert_eq!(
        find_panel(5)["targets"][0]["expr"].as_str(),
        Some("rate(http_server_request_errors_total[5m])")
    );
}
