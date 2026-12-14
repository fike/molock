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
