// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use arc_swap::ArcSwap;
use molock::config::{config_json_schema, Config, ConfigLoader, CorsConfig, Endpoint, Response};
use molock::rules::RuleEngine;
use molock::server::app::{run_servers_with_recorder, serve_until_shutdown};
use reqwest::Method;
use serde_json::Value;
use std::sync::Arc;

fn test_endpoint() -> Endpoint {
    Endpoint {
        name: "Items".to_string(),
        method: "GET".to_string(),
        path: "/api/items".to_string(),
        responses: vec![Response {
            status: 200,
            body: Some(r#"{"ok":true}"#.to_string()),
            default: true,
            ..Response::default()
        }],
        ..Endpoint::default()
    }
}

#[tokio::test]
async fn test_cors_wildcard_preflight_skips_journal_and_allows_actual_requests() {
    let mut cfg = Config {
        endpoints: vec![test_endpoint()],
        ..Config::default()
    };
    cfg.server.host = "127.0.0.1".to_string();
    cfg.server.port = 0;
    cfg.server.workers = 1;
    cfg.server.cors = Some(CorsConfig {
        max_age: Some(600),
        ..CorsConfig::default()
    });

    let swap = Arc::new(ArcSwap::from(Arc::new(
        RuleEngine::try_new(&cfg.endpoints).unwrap(),
    )));
    let servers = run_servers_with_recorder(cfg, swap, None).await.unwrap();
    let addr = servers.mock_addr;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(serve_until_shutdown(servers, async move {
        let _ = rx.await;
    }));

    let client = reqwest::Client::new();
    let preflight = client
        .request(Method::OPTIONS, format!("http://{addr}/api/items"))
        .header("Origin", "http://localhost:5173")
        .header("Access-Control-Request-Method", "GET")
        .header("Access-Control-Request-Headers", "content-type")
        .send()
        .await
        .unwrap();
    assert_eq!(preflight.status(), 204);
    assert_eq!(
        preflight
            .headers()
            .get("access-control-allow-origin")
            .unwrap(),
        "*"
    );
    assert_eq!(
        preflight.headers().get("access-control-max-age").unwrap(),
        "600"
    );

    // Preflight must not pollute RequestJournal
    let journal_before: Value = client
        .get(format!("http://{addr}/__molock/requests"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(journal_before["total"], 0);

    // Actual cross-origin GET receives CORS headers and is journaled
    let actual = client
        .get(format!("http://{addr}/api/items"))
        .header("Origin", "http://localhost:5173")
        .send()
        .await
        .unwrap();
    assert_eq!(actual.status(), 200);
    assert_eq!(
        actual.headers().get("access-control-allow-origin").unwrap(),
        "*"
    );

    let journal_after: Value = client
        .get(format!("http://{addr}/__molock/requests"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(journal_after["total"], 1);

    let _ = tx.send(());
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn test_cors_explicit_origin_credentials_and_disabled_default() {
    let mut cfg = Config {
        endpoints: vec![test_endpoint()],
        ..Config::default()
    };
    cfg.server.host = "127.0.0.1".to_string();
    cfg.server.port = 0;
    cfg.server.workers = 1;
    cfg.server.cors = Some(CorsConfig {
        allow_origins: vec!["https://app.example.com".to_string()],
        allow_methods: vec!["GET".to_string(), "POST".to_string()],
        allow_headers: vec!["Content-Type".to_string()],
        expose_headers: vec!["X-Request-ID".to_string()],
        allow_credentials: true,
        max_age: Some(120),
    });

    let swap = Arc::new(ArcSwap::from(Arc::new(
        RuleEngine::try_new(&cfg.endpoints).unwrap(),
    )));
    let servers = run_servers_with_recorder(cfg, swap, None).await.unwrap();
    let addr = servers.mock_addr;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(serve_until_shutdown(servers, async move {
        let _ = rx.await;
    }));

    let client = reqwest::Client::new();
    let allowed = client
        .get(format!("http://{addr}/api/items"))
        .header("Origin", "https://app.example.com")
        .send()
        .await
        .unwrap();
    assert_eq!(allowed.status(), 200);
    assert_eq!(
        allowed
            .headers()
            .get("access-control-allow-origin")
            .unwrap(),
        "https://app.example.com"
    );
    assert_eq!(
        allowed
            .headers()
            .get("access-control-allow-credentials")
            .unwrap(),
        "true"
    );
    assert_eq!(
        allowed
            .headers()
            .get("access-control-expose-headers")
            .unwrap(),
        "X-Request-ID"
    );
    assert_eq!(allowed.headers().get("vary").unwrap(), "Origin");

    let denied_pre = client
        .request(Method::OPTIONS, format!("http://{addr}/api/items"))
        .header("Origin", "https://evil.example.com")
        .header("Access-Control-Request-Method", "GET")
        .send()
        .await
        .unwrap();
    assert_eq!(denied_pre.status(), 403);
    assert!(denied_pre
        .headers()
        .get("access-control-allow-origin")
        .is_none());

    let _ = tx.send(());
    task.await.unwrap().unwrap();

    // Default (cors: None) returns 404 for unconfigured OPTIONS with no CORS headers
    let mut default_cfg = Config {
        endpoints: vec![test_endpoint()],
        ..Config::default()
    };
    default_cfg.server.host = "127.0.0.1".to_string();
    default_cfg.server.port = 0;
    default_cfg.server.workers = 1;

    let dswap = Arc::new(ArcSwap::from(Arc::new(
        RuleEngine::try_new(&default_cfg.endpoints).unwrap(),
    )));
    let dservers = run_servers_with_recorder(default_cfg, dswap, None)
        .await
        .unwrap();
    let daddr = dservers.mock_addr;
    let (dtx, drx) = tokio::sync::oneshot::channel();
    let dtask = tokio::spawn(serve_until_shutdown(dservers, async move {
        let _ = drx.await;
    }));

    let opt = client
        .request(Method::OPTIONS, format!("http://{daddr}/api/items"))
        .header("Origin", "https://app.example.com")
        .header("Access-Control-Request-Method", "GET")
        .send()
        .await
        .unwrap();
    assert_eq!(opt.status(), 404);
    assert!(opt.headers().get("access-control-allow-origin").is_none());

    let _ = dtx.send(());
    dtask.await.unwrap().unwrap();
}

#[test]
fn test_schema_validates_yaml_with_server_cors() {
    let yaml = r#"
server:
  port: 8080
  cors:
    allow_origins: ["https://app.example.com"]
    allow_methods: ["GET", "POST", "OPTIONS"]
    allow_headers: ["Content-Type", "Authorization"]
    expose_headers: ["X-Request-ID"]
    allow_credentials: true
    max_age: 600
endpoints: []
"#;
    assert!(ConfigLoader::parse_str(yaml).is_ok());

    let schema = config_json_schema();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let val: Value = serde_saphyr::from_str(yaml).unwrap();
    let errors: Vec<String> = validator.iter_errors(&val).map(|e| e.to_string()).collect();
    assert!(errors.is_empty(), "schema errors: {errors:?}");
}
