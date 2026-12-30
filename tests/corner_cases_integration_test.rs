// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use actix_web::{test, web, App};
use molock::config::types::{Config, Endpoint, Response};
use molock::rules::RuleEngine;
use molock::server::app::AppState;
use std::collections::HashMap;
use std::sync::Arc;

#[actix_web::test]
async fn test_integration_path_specificity() {
    let config = Config {
        endpoints: vec![
            Endpoint {
                name: "user_details".to_string(),
                method: "GET".to_string(),
                path: "/users/:id".to_string(),
                stateful: false,
                state_key: None,
                responses: vec![Response {
                    status: 200,
                    delay: None,
                    body: Some("User Detail".to_string()),
                    headers: HashMap::new(),
                    condition: None,
                    probability: None,
                    default: true,
                    ..Response::default()
                }],
                schema: None,
                schema_file: None,
                path_regex: None,
                headers_regex: None,
                query_regex: None,
                proxy: None,
            },
            Endpoint {
                name: "user_me".to_string(),
                method: "GET".to_string(),
                path: "/users/me".to_string(),
                stateful: false,
                state_key: None,
                responses: vec![Response {
                    status: 200,
                    delay: None,
                    body: Some("User Me".to_string()),
                    headers: HashMap::new(),
                    condition: None,
                    probability: None,
                    default: true,
                    ..Response::default()
                }],
                schema: None,
                schema_file: None,
                path_regex: None,
                headers_regex: None,
                query_regex: None,
                proxy: None,
            },
        ],
        ..Config::default()
    };

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine.clone()));

    let app = test::init_service(
        App::new()
            .app_data(app_state.clone())
            .default_service(web::to(molock::server::request_handler)),
    )
    .await;

    // "/users/me" is more specific than "/users/:id", so it should win
    let req = test::TestRequest::get().uri("/users/me").to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 200);

    let body = test::read_body(resp).await;
    assert_eq!(body, web::Bytes::from_static(b"User Me"));

    // "/users/123" should match "/users/:id"
    let req = test::TestRequest::get().uri("/users/123").to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 200);

    let body = test::read_body(resp).await;
    assert_eq!(body, web::Bytes::from_static(b"User Detail"));
}

#[actix_web::test]
async fn test_integration_wildcard_fallback() {
    let config = Config {
        endpoints: vec![
            Endpoint {
                name: "api_v1".to_string(),
                method: "GET".to_string(),
                path: "/api/v1/*".to_string(),
                stateful: false,
                state_key: None,
                responses: vec![Response {
                    status: 200,
                    delay: None,
                    body: Some("API V1".to_string()),
                    headers: HashMap::new(),
                    condition: None,
                    probability: None,
                    default: true,
                    ..Response::default()
                }],
                schema: None,
                schema_file: None,
                path_regex: None,
                headers_regex: None,
                query_regex: None,
                proxy: None,
            },
            Endpoint {
                name: "catch_all".to_string(),
                method: "GET".to_string(),
                path: "/*".to_string(),
                stateful: false,
                state_key: None,
                responses: vec![Response {
                    status: 404,
                    delay: None,
                    body: Some("Not Found".to_string()),
                    headers: HashMap::new(),
                    condition: None,
                    probability: None,
                    default: true,
                    ..Response::default()
                }],
                schema: None,
                schema_file: None,
                path_regex: None,
                headers_regex: None,
                query_regex: None,
                proxy: None,
            },
        ],
        ..Config::default()
    };

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine.clone()));

    let app = test::init_service(
        App::new()
            .app_data(app_state.clone())
            .default_service(web::to(molock::server::request_handler)),
    )
    .await;

    // Should match "/api/v1/*"
    let req = test::TestRequest::get()
        .uri("/api/v1/resource")
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 200);

    // Should match "/*"
    let req = test::TestRequest::get().uri("/other").to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 404);
}

#[actix_web::test]
async fn test_integration_invalid_utf8_body() {
    let config = Config {
        endpoints: vec![
            Endpoint {
                name: "BinaryUpload".to_string(),
                method: "POST".to_string(),
                path: "/upload".to_string(),
                responses: vec![Response {
                    status: 200,
                    body: Some(r#"{"uploaded":true}"#.to_string()),
                    default: true,
                    ..Response::default()
                }],
                ..Endpoint::default()
            },
            Endpoint {
                name: "StrictJson".to_string(),
                method: "POST".to_string(),
                path: "/strict-json".to_string(),
                schema: Some(serde_json::json!({
                    "type": "object",
                    "properties": { "id": { "type": "integer" } },
                    "required": ["id"]
                })),
                responses: vec![Response {
                    status: 201,
                    body: Some(r#"{"ok":true}"#.to_string()),
                    default: true,
                    ..Response::default()
                }],
                ..Endpoint::default()
            },
        ],
        ..Config::default()
    };
    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config, rule_engine));

    let app = test::init_service(
        App::new()
            .app_data(app_state.clone())
            .default_service(web::to(molock::server::request_handler)),
    )
    .await;

    // 1. Unmatched binary request returns 404 (not 400 UTF-8 error)
    let req = test::TestRequest::post()
        .uri("/any")
        .set_payload(vec![0, 159, 146, 150])
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 404);

    // 2. Matched binary POST /upload succeeds
    let req = test::TestRequest::post()
        .uri("/upload")
        .set_payload(vec![0, 159, 146, 150, 255])
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 200);

    // 3. Schema-validated endpoint still rejects non-JSON binary payload with 400
    let req = test::TestRequest::post()
        .uri("/strict-json")
        .set_payload(vec![0, 159, 146, 150])
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 400);
}

#[actix_web::test]
async fn test_integration_unmatched_route_returns_404() {
    let config = Config::default();
    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config, rule_engine));

    let app = test::init_service(
        App::new()
            .app_data(app_state.clone())
            .default_service(web::to(molock::server::request_handler)),
    )
    .await;

    let req = test::TestRequest::get().uri("/does-not-exist").to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 404);

    let body: serde_json::Value = test::read_body_json(resp).await;
    assert_eq!(body["error"], "Route not found");
    assert_eq!(body["method"], "GET");
    assert_eq!(body["path"], "/does-not-exist");
}

#[actix_web::test]
async fn test_integration_invalid_json_body_returns_400() {
    let config = Config {
        endpoints: vec![Endpoint {
            name: "CreateOrder".to_string(),
            method: "POST".to_string(),
            path: "/orders".to_string(),
            stateful: false,
            state_key: None,
            schema: Some(serde_json::json!({
                "type": "object",
                "properties": { "id": { "type": "integer" } },
                "required": ["id"]
            })),
            schema_file: None,
            path_regex: None,
            headers_regex: None,
            query_regex: None,
            responses: vec![Response {
                status: 201,
                delay: None,
                body: Some(r#"{"created":true}"#.to_string()),
                headers: HashMap::new(),
                condition: None,
                probability: None,
                default: true,
                ..Response::default()
            }],
            proxy: None,
        }],
        ..Config::default()
    };

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config, rule_engine));

    let app = test::init_service(
        App::new()
            .app_data(app_state.clone())
            .default_service(web::to(molock::server::request_handler)),
    )
    .await;

    let req = test::TestRequest::post()
        .uri("/orders")
        .set_payload("{broken json")
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 400);

    let body: serde_json::Value = test::read_body_json(resp).await;
    assert_eq!(body["error"], "Invalid JSON body");
}

#[actix_web::test]
async fn test_integration_schema_validation_failure_returns_400() {
    let config = Config {
        endpoints: vec![Endpoint {
            name: "CreateOrder".to_string(),
            method: "POST".to_string(),
            path: "/orders".to_string(),
            stateful: false,
            state_key: None,
            schema: Some(serde_json::json!({
                "type": "object",
                "properties": { "id": { "type": "integer" } },
                "required": ["id"]
            })),
            schema_file: None,
            path_regex: None,
            headers_regex: None,
            query_regex: None,
            responses: vec![Response {
                status: 201,
                delay: None,
                body: Some(r#"{"created":true}"#.to_string()),
                headers: HashMap::new(),
                condition: None,
                probability: None,
                default: true,
                ..Response::default()
            }],
            proxy: None,
        }],
        ..Config::default()
    };

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config, rule_engine));

    let app = test::init_service(
        App::new()
            .app_data(app_state.clone())
            .default_service(web::to(molock::server::request_handler)),
    )
    .await;

    let req = test::TestRequest::post()
        .uri("/orders")
        .set_payload(r#"{"id": "not-an-int"}"#)
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 400);

    let body: serde_json::Value = test::read_body_json(resp).await;
    assert_eq!(body["error"], "Schema validation failed");
    assert_eq!(body["endpoint"], "CreateOrder");
    assert!(!body["details"].as_str().unwrap_or("").is_empty());
}

#[actix_web::test]
async fn test_integration_missing_body_for_schema_returns_400() {
    let config = Config {
        endpoints: vec![Endpoint {
            name: "CreateOrder".to_string(),
            method: "POST".to_string(),
            path: "/orders".to_string(),
            stateful: false,
            state_key: None,
            schema: Some(serde_json::json!({
                "type": "object",
                "properties": { "id": { "type": "integer" } },
                "required": ["id"]
            })),
            schema_file: None,
            path_regex: None,
            headers_regex: None,
            query_regex: None,
            responses: vec![Response {
                status: 201,
                delay: None,
                body: Some(r#"{"created":true}"#.to_string()),
                headers: HashMap::new(),
                condition: None,
                probability: None,
                default: true,
                ..Response::default()
            }],
            proxy: None,
        }],
        ..Config::default()
    };

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config, rule_engine));

    let app = test::init_service(
        App::new()
            .app_data(app_state.clone())
            .default_service(web::to(molock::server::request_handler)),
    )
    .await;

    let req = test::TestRequest::post().uri("/orders").to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 400);

    let body: serde_json::Value = test::read_body_json(resp).await;
    assert_eq!(body["error"], "Schema validation failed");
}

#[actix_web::test]
async fn test_integration_schema_file_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let schema_path = dir.path().join("user.schema.json");
    std::fs::write(
        &schema_path,
        r#"{"type":"object","properties":{"id":{"type":"integer"}},"required":["id"]}"#,
    )
    .unwrap();

    let config_path = dir.path().join("molock.yaml");
    std::fs::write(
        &config_path,
        r#"
server:
  port: 8080
  workers: 1
telemetry:
  enabled: false
endpoints:
  - name: "CreateUser"
    method: POST
    path: "/users"
    schema_file: "user.schema.json"
    responses:
      - status: 201
        body: '{"ok":true}'
        default: true
"#,
    )
    .unwrap();

    let config = molock::config::ConfigLoader::from_file(&config_path).unwrap();
    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config, rule_engine));

    let app = test::init_service(
        App::new()
            .app_data(app_state.clone())
            .default_service(web::to(molock::server::request_handler)),
    )
    .await;

    let ok_req = test::TestRequest::post()
        .uri("/users")
        .set_payload(r#"{"id": 42}"#)
        .to_request();
    let ok_resp = test::call_service(&app, ok_req).await;
    assert_eq!(ok_resp.status(), 201);

    let bad_req = test::TestRequest::post()
        .uri("/users")
        .set_payload(r#"{"id": "wrong"}"#)
        .to_request();
    let bad_resp = test::call_service(&app, bad_req).await;
    assert_eq!(bad_resp.status(), 400);
}

#[actix_web::test]
async fn test_integration_hot_reload_updates_live_routes_and_preserves_state() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("molock.yaml");
    std::fs::write(
        &config_path,
        r#"
server:
  port: 8080
  workers: 1
telemetry:
  enabled: false
endpoints:
  - name: "Counter"
    method: GET
    path: "/counter"
    stateful: true
    state_key: "client_ip"
    responses:
      - status: 200
        body: "count={{request_count}}"
        default: true
  - name: "V1"
    method: GET
    path: "/v1"
    responses:
      - status: 200
        body: "old"
        default: true
"#,
    )
    .unwrap();

    let config = molock::config::ConfigLoader::from_file(&config_path).unwrap();
    let initial_engine = Arc::new(RuleEngine::try_new(&config.endpoints).unwrap());
    let rule_engine_swap = Arc::new(arc_swap::ArcSwap::from(initial_engine));
    let app_state = web::Data::new(AppState::with_swap(config, rule_engine_swap.clone()));

    let app = test::init_service(
        App::new()
            .app_data(app_state.clone())
            .default_service(web::to(molock::server::request_handler)),
    )
    .await;

    // Initial hits: stateful counter increments 1 -> 2, /v1 returns "old", /v2 returns 404
    let resp =
        test::call_service(&app, test::TestRequest::get().uri("/counter").to_request()).await;
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers().get("X-Request-Count").unwrap(), "1");

    let resp =
        test::call_service(&app, test::TestRequest::get().uri("/counter").to_request()).await;
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers().get("X-Request-Count").unwrap(), "2");

    let resp = test::call_service(&app, test::TestRequest::get().uri("/v1").to_request()).await;
    assert_eq!(resp.status(), 200);
    assert_eq!(test::read_body(resp).await, web::Bytes::from_static(b"old"));

    let resp = test::call_service(&app, test::TestRequest::get().uri("/v2").to_request()).await;
    assert_eq!(resp.status(), 404);

    // Reload valid updated config: /v1 -> "new", add /v2 -> "added", keep /counter
    std::fs::write(
        &config_path,
        r#"
server:
  port: 8080
  workers: 1
telemetry:
  enabled: false
endpoints:
  - name: "Counter"
    method: GET
    path: "/counter"
    stateful: true
    state_key: "client_ip"
    responses:
      - status: 200
        body: "count={{request_count}}"
        default: true
  - name: "V1"
    method: GET
    path: "/v1"
    responses:
      - status: 200
        body: "new"
        default: true
  - name: "V2"
    method: GET
    path: "/v2"
    responses:
      - status: 200
        body: "added"
        default: true
"#,
    )
    .unwrap();

    molock::rules::reload_rules_from_file(&config_path, &rule_engine_swap).unwrap();

    let resp = test::call_service(&app, test::TestRequest::get().uri("/v1").to_request()).await;
    assert_eq!(resp.status(), 200);
    assert_eq!(test::read_body(resp).await, web::Bytes::from_static(b"new"));

    let resp = test::call_service(&app, test::TestRequest::get().uri("/v2").to_request()).await;
    assert_eq!(resp.status(), 200);
    assert_eq!(
        test::read_body(resp).await,
        web::Bytes::from_static(b"added")
    );

    // StateManager counter must be preserved at 3 (not reset to 1)
    let resp =
        test::call_service(&app, test::TestRequest::get().uri("/counter").to_request()).await;
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers().get("X-Request-Count").unwrap(), "3");

    // Invalid YAML reload fails cleanly without corrupting active rules
    std::fs::write(&config_path, "invalid: [yaml").unwrap();
    assert!(molock::rules::reload_rules_from_file(&config_path, &rule_engine_swap).is_err());

    let resp = test::call_service(&app, test::TestRequest::get().uri("/v1").to_request()).await;
    assert_eq!(resp.status(), 200);
    assert_eq!(test::read_body(resp).await, web::Bytes::from_static(b"new"));
}

#[actix_web::test]
async fn test_integration_user_health_and_metrics_not_shadowed() {
    let config = Config {
        endpoints: vec![
            Endpoint {
                name: "CustomHealth".to_string(),
                method: "GET".to_string(),
                path: "/health".to_string(),
                stateful: false,
                state_key: None,
                schema: None,
                schema_file: None,
                path_regex: None,
                headers_regex: None,
                query_regex: None,
                responses: vec![Response {
                    status: 503,
                    delay: None,
                    body: Some(r#"{"custom":"degraded"}"#.to_string()),
                    headers: HashMap::new(),
                    condition: None,
                    probability: None,
                    default: true,
                    ..Response::default()
                }],
                proxy: None,
            },
            Endpoint {
                name: "CustomMetrics".to_string(),
                method: "GET".to_string(),
                path: "/metrics".to_string(),
                stateful: false,
                state_key: None,
                schema: None,
                schema_file: None,
                path_regex: None,
                headers_regex: None,
                query_regex: None,
                responses: vec![Response {
                    status: 200,
                    delay: None,
                    body: Some("custom_metric 1\n".to_string()),
                    headers: HashMap::new(),
                    condition: None,
                    probability: None,
                    default: true,
                    ..Response::default()
                }],
                proxy: None,
            },
        ],
        ..Config::default()
    };

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let admin_prefix = config.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(|cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &admin_prefix, 1024 * 1024)
    }))
    .await;

    // User-defined /health and /metrics mocks must NOT be shadowed
    let health_resp =
        test::call_service(&app, test::TestRequest::get().uri("/health").to_request()).await;
    assert_eq!(health_resp.status(), 503);
    assert_eq!(
        test::read_body(health_resp).await,
        web::Bytes::from_static(br#"{"custom":"degraded"}"#)
    );

    let metrics_resp =
        test::call_service(&app, test::TestRequest::get().uri("/metrics").to_request()).await;
    assert_eq!(metrics_resp.status(), 200);
    assert_eq!(
        test::read_body(metrics_resp).await,
        web::Bytes::from_static(b"custom_metric 1\n")
    );

    // Internal Molock endpoints remain accessible under /__molock
    let internal_health = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/__molock/health")
            .to_request(),
    )
    .await;
    assert_eq!(internal_health.status(), 200);
    let body: serde_json::Value = test::read_body_json(internal_health).await;
    assert_eq!(body["status"], "healthy");

    let openapi_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/__molock/api-docs/openapi.json")
            .to_request(),
    )
    .await;
    assert_eq!(openapi_resp.status(), 200);
}

#[actix_web::test]
async fn test_integration_swagger_ui_serves_vendored_assets() {
    let config = Config::default();
    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let admin_prefix = config.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(|cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &admin_prefix, 1024 * 1024)
    }))
    .await;

    let index_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/__molock/swagger-ui/index.html")
            .to_request(),
    )
    .await;
    assert_eq!(index_resp.status(), 200);
    let content_type = index_resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        content_type.contains("text/html"),
        "expected text/html content-type, got {content_type}"
    );
    let index_body = test::read_body(index_resp).await;
    let index_text = String::from_utf8_lossy(&index_body);
    assert!(
        index_text.contains("swagger-ui"),
        "expected Swagger UI HTML body to reference swagger-ui"
    );

    let init_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/__molock/swagger-ui/swagger-initializer.js")
            .to_request(),
    )
    .await;
    assert_eq!(init_resp.status(), 200);
    let init_body = test::read_body(init_resp).await;
    let init_text = String::from_utf8_lossy(&init_body);
    assert!(
        init_text.contains("/__molock/api-docs/openapi.json"),
        "expected swagger-initializer.js to point at /__molock/api-docs/openapi.json"
    );
}

#[actix_web::test]
async fn test_integration_custom_admin_prefix() {
    let mut config = Config::default();
    config.server.admin_prefix = "/_internal".to_string();

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let admin_prefix = config.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(|cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &admin_prefix, 1024 * 1024)
    }))
    .await;

    let ok_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/_internal/health")
            .to_request(),
    )
    .await;
    assert_eq!(ok_resp.status(), 200);

    let missing_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/__molock/health")
            .to_request(),
    )
    .await;
    assert_eq!(missing_resp.status(), 404);
}

#[tokio::test]
async fn test_integration_dedicated_admin_port() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = molock::server::app::bind_admin_server(listener, "/__molock").unwrap();
    let handle = server.handle();
    let task = tokio::spawn(server);

    let root_health = reqwest::get(format!("http://{addr}/health")).await.unwrap();
    assert_eq!(root_health.status(), 200);

    let prefixed_health = reqwest::get(format!("http://{addr}/__molock/health"))
        .await
        .unwrap();
    assert_eq!(prefixed_health.status(), 200);

    handle.stop(true).await;
    let _ = task.await;
}

#[actix_web::test]
async fn test_integration_custom_admin_prefix_openapi_and_swagger_ui() {
    let mut config = Config::default();
    config.server.admin_prefix = "/_ctrl".to_string();

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let admin_prefix = config.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(|cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &admin_prefix, 1024 * 1024)
    }))
    .await;

    let openapi_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/_ctrl/api-docs/openapi.json")
            .to_request(),
    )
    .await;
    assert_eq!(openapi_resp.status(), 200);
    let openapi_json: serde_json::Value = test::read_body_json(openapi_resp).await;
    let paths = openapi_json["paths"].as_object().unwrap();

    for expected in [
        "/_ctrl/health",
        "/_ctrl/metrics",
        "/_ctrl/requests",
        "/_ctrl/requests/verify",
        "/_ctrl/state/reset",
        "/{any:.*}",
    ] {
        assert!(
            paths.contains_key(expected),
            "Expected OpenAPI spec to contain path '{expected}', got keys: {:?}",
            paths.keys().collect::<Vec<_>>()
        );
    }
    assert!(
        paths.keys().all(|k| !k.starts_with("/__molock")),
        "Expected no /__molock paths in rewritten OpenAPI spec, got: {:?}",
        paths.keys().collect::<Vec<_>>()
    );

    // metrics_handler should document text/plain response
    assert!(
        paths["/_ctrl/metrics"]["get"]["responses"]["200"]["content"]
            .get("text/plain")
            .is_some(),
        "Expected /_ctrl/metrics 200 response to document text/plain content type, got: {}",
        paths["/_ctrl/metrics"]["get"]["responses"]["200"]
    );

    // Catch-all route should document 200, 400, 404, 500, 502 responses
    let catch_all_responses = paths["/{any:.*}"]["get"]["responses"].as_object().unwrap();
    for status in ["200", "400", "404", "500", "502"] {
        assert!(
            catch_all_responses.contains_key(status),
            "Expected catch-all OpenAPI responses to include {status}"
        );
    }

    let init_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/_ctrl/swagger-ui/swagger-initializer.js")
            .to_request(),
    )
    .await;
    assert_eq!(init_resp.status(), 200);
    let init_body = test::read_body(init_resp).await;
    let init_text = String::from_utf8_lossy(&init_body);
    assert!(
        init_text.contains("/_ctrl/api-docs/openapi.json"),
        "expected swagger-initializer.js to point at /_ctrl/api-docs/openapi.json, got: {init_text}"
    );
    assert!(
        !init_text.contains("/__molock/api-docs/openapi.json"),
        "expected swagger-initializer.js not to point at /__molock/api-docs/openapi.json"
    );
}

#[tokio::test]
async fn test_integration_dedicated_admin_port_openapi_and_swagger_ui() {
    let mut config = Config::default();
    config.server.admin_prefix = "/_ctrl".to_string();
    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config, rule_engine));

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server =
        molock::server::app::bind_admin_server_with_state(listener, "/_ctrl", app_state).unwrap();
    let handle = server.handle();
    let task = tokio::spawn(server);

    // Root-relative OpenAPI spec on dedicated admin_port
    let root_spec_resp = reqwest::get(format!("http://{addr}/api-docs/openapi.json"))
        .await
        .unwrap();
    assert_eq!(root_spec_resp.status(), 200);
    let root_spec: serde_json::Value = root_spec_resp.json().await.unwrap();
    let root_paths = root_spec["paths"].as_object().unwrap();
    for expected in [
        "/health",
        "/metrics",
        "/requests",
        "/requests/verify",
        "/state/reset",
    ] {
        assert!(
            root_paths.contains_key(expected),
            "Expected root-relative OpenAPI spec to contain '{expected}', got: {:?}",
            root_paths.keys().collect::<Vec<_>>()
        );
    }
    assert!(
        root_paths
            .keys()
            .all(|k| !k.starts_with("/__molock") && !k.starts_with("/_ctrl")),
        "Expected no prefixed admin paths in root-relative OpenAPI spec, got: {:?}",
        root_paths.keys().collect::<Vec<_>>()
    );

    let root_init = reqwest::get(format!("http://{addr}/swagger-ui/swagger-initializer.js"))
        .await
        .unwrap();
    assert_eq!(root_init.status(), 200);
    let root_init_text = root_init.text().await.unwrap();
    assert!(
        root_init_text.contains("\"/api-docs/openapi.json\""),
        "Expected root swagger-initializer.js to point at /api-docs/openapi.json, got: {root_init_text}"
    );

    // Prefixed OpenAPI spec on dedicated admin_port
    let prefixed_spec_resp = reqwest::get(format!("http://{addr}/_ctrl/api-docs/openapi.json"))
        .await
        .unwrap();
    assert_eq!(prefixed_spec_resp.status(), 200);
    let prefixed_spec: serde_json::Value = prefixed_spec_resp.json().await.unwrap();
    let prefixed_paths = prefixed_spec["paths"].as_object().unwrap();
    for expected in ["/_ctrl/health", "/_ctrl/requests"] {
        assert!(
            prefixed_paths.contains_key(expected),
            "Expected prefixed OpenAPI spec to contain '{expected}', got: {:?}",
            prefixed_paths.keys().collect::<Vec<_>>()
        );
    }

    let prefixed_init = reqwest::get(format!(
        "http://{addr}/_ctrl/swagger-ui/swagger-initializer.js"
    ))
    .await
    .unwrap();
    assert_eq!(prefixed_init.status(), 200);
    let prefixed_init_text = prefixed_init.text().await.unwrap();
    assert!(
        prefixed_init_text.contains("/_ctrl/api-docs/openapi.json"),
        "Expected prefixed swagger-initializer.js to point at /_ctrl/api-docs/openapi.json, got: {prefixed_init_text}"
    );

    handle.stop(true).await;
    let _ = task.await;
}

#[tokio::test]
async fn test_integration_dedicated_admin_port_api_docs_prefix_disambiguation() {
    let mut config = Config::default();
    config.server.admin_prefix = "/api-docs".to_string();
    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config, rule_engine));

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server =
        molock::server::app::bind_admin_server_with_state(listener, "/api-docs", app_state)
            .unwrap();
    let handle = server.handle();
    let task = tokio::spawn(server);

    // Root route on dedicated admin_port must stay root-relative even when admin_prefix == "/api-docs"
    let root_spec_resp = reqwest::get(format!("http://{addr}/api-docs/openapi.json"))
        .await
        .unwrap();
    assert_eq!(root_spec_resp.status(), 200);
    let root_spec: serde_json::Value = root_spec_resp.json().await.unwrap();
    let root_paths = root_spec["paths"].as_object().unwrap();
    assert!(
        root_paths.contains_key("/health"),
        "Expected root /api-docs/openapi.json to contain '/health', got: {:?}",
        root_paths.keys().collect::<Vec<_>>()
    );
    assert!(
        root_paths.contains_key("/requests"),
        "Expected root /api-docs/openapi.json to contain '/requests', got: {:?}",
        root_paths.keys().collect::<Vec<_>>()
    );
    assert!(
        !root_paths.contains_key("/api-docs/health"),
        "Expected root /api-docs/openapi.json not to contain '/api-docs/health'"
    );

    // Prefixed route /api-docs/api-docs/openapi.json must emit /api-docs/* paths
    let prefixed_spec_resp = reqwest::get(format!("http://{addr}/api-docs/api-docs/openapi.json"))
        .await
        .unwrap();
    assert_eq!(prefixed_spec_resp.status(), 200);
    let prefixed_spec: serde_json::Value = prefixed_spec_resp.json().await.unwrap();
    let prefixed_paths = prefixed_spec["paths"].as_object().unwrap();
    assert!(
        prefixed_paths.contains_key("/api-docs/health"),
        "Expected /api-docs/api-docs/openapi.json to contain '/api-docs/health', got: {:?}",
        prefixed_paths.keys().collect::<Vec<_>>()
    );
    assert!(
        prefixed_paths.contains_key("/api-docs/requests"),
        "Expected /api-docs/api-docs/openapi.json to contain '/api-docs/requests', got: {:?}",
        prefixed_paths.keys().collect::<Vec<_>>()
    );

    handle.stop(true).await;
    let _ = task.await;
}

#[actix_web::test]
async fn test_integration_conditional_expressions_evaluation() {
    let mut config = molock::config::ConfigLoader::from_file("config/molock-config.yaml").unwrap();
    // Avoid unintended artificial delays or 1-5% random faults while still exercising condition rules
    for ep in &mut config.endpoints {
        for resp in &mut ep.responses {
            resp.delay = None;
            resp.probability = None;
        }
    }

    let rule_engine = Arc::new(RuleEngine::try_new(&config.endpoints).unwrap());
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let admin_prefix = config.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(|cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &admin_prefix, 1024 * 1024)
    }))
    .await;

    // GET /users/unknown -> condition `id == 'unknown'` matches 404
    let resp = test::call_service(
        &app,
        test::TestRequest::get().uri("/users/unknown").to_request(),
    )
    .await;
    assert_eq!(resp.status(), 404);
    let body: serde_json::Value = test::read_body_json(resp).await;
    assert_eq!(body["error"], "User not found");

    // POST /orders with empty order_items -> condition `body.order_items == null or body.order_items.length == 0` -> 400
    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/orders")
            .insert_header(("Content-Type", "application/json"))
            .set_payload(r#"{"order_items": []}"#)
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 400);
    let body: serde_json::Value = test::read_body_json(resp).await;
    assert_eq!(body["error"], "No items in order");

    // GET /products?page=0 -> 400; ?page=2 -> 200
    let resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/products?page=0")
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 400);
    let body: serde_json::Value = test::read_body_json(resp).await;
    assert_eq!(body["error"], "Invalid page number");

    let resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/products?page=2")
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 200);

    // GET /secure without Authorization -> 401; with valid-token -> 200
    let resp = test::call_service(&app, test::TestRequest::get().uri("/secure").to_request()).await;
    assert_eq!(resp.status(), 401);

    let resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/secure")
            .insert_header(("Authorization", "Bearer valid-token"))
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 200);
}

#[actix_web::test]
async fn test_integration_template_rendering_body_and_headers() {
    let mut config = molock::config::ConfigLoader::from_file("config/molock-config.yaml").unwrap();
    for ep in &mut config.endpoints {
        for resp in &mut ep.responses {
            resp.delay = None;
            resp.probability = None;
        }
    }

    let rule_engine = Arc::new(RuleEngine::try_new(&config.endpoints).unwrap());
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let admin_prefix = config.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(|cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &admin_prefix, 1024 * 1024)
    }))
    .await;

    // 1. POST /webhooks/stripe renders path param and nested JSON body field
    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/webhooks/stripe")
            .insert_header(("Content-Type", "application/json"))
            .set_payload(r#"{"event": "charge.succeeded"}"#)
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = test::read_body_json(resp).await;
    assert_eq!(body["received"], true);
    assert_eq!(body["provider"], "stripe");
    assert_eq!(body["event"], "charge.succeeded");

    // 2. POST /echo renders raw {{request_body}}
    let echo_payload = r#"{"msg":"hello-molock","n":42}"#;
    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/echo")
            .insert_header(("Content-Type", "application/json"))
            .set_payload(echo_payload)
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 200);
    assert_eq!(test::read_body(resp).await, web::Bytes::from(echo_payload));

    // 3. POST /orders renders header Location: /orders/{{uuid}}
    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/orders")
            .insert_header(("Content-Type", "application/json"))
            .set_payload(r#"{"order_items":[{"sku":"A1"}]}"#)
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 201);
    let location = resp
        .headers()
        .get("Location")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let uuid_part = location.strip_prefix("/orders/").unwrap();
    assert!(uuid::Uuid::parse_str(uuid_part).is_ok());

    // 4. GET /rate-limited renders header arithmetic & timestamp_plus_60s
    let resp1 = test::call_service(
        &app,
        test::TestRequest::get().uri("/rate-limited").to_request(),
    )
    .await;
    assert_eq!(resp1.status(), 200);
    assert_eq!(resp1.headers().get("X-RateLimit-Remaining").unwrap(), "4");
    let reset = resp1
        .headers()
        .get("X-RateLimit-Reset")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        time::OffsetDateTime::parse(reset, &time::format_description::well_known::Rfc3339).is_ok()
    );

    let resp2 = test::call_service(
        &app,
        test::TestRequest::get().uri("/rate-limited").to_request(),
    )
    .await;
    assert_eq!(resp2.status(), 200);
    assert_eq!(resp2.headers().get("X-RateLimit-Remaining").unwrap(), "3");
}

#[actix_web::test]
async fn test_integration_body_file_static_templated_and_binary() {
    let dir = tempfile::tempdir().unwrap();
    let static_path = dir.path().join("static.json");
    let tpl_path = dir.path().join("greet.json");
    let bin_path = dir.path().join("image.png");

    let binary_bytes: Vec<u8> = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0xFF, 0xFE,
    ];
    std::fs::write(&static_path, r#"{"mode":"static","ok":true}"#).unwrap();
    std::fs::write(
        &tpl_path,
        r#"{"id":"{{id}}","client":"{{headers.x_client}}"}"#,
    )
    .unwrap();
    std::fs::write(&bin_path, &binary_bytes).unwrap();

    let cfg_path = dir.path().join("molock.yaml");
    std::fs::write(
        &cfg_path,
        r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "StaticFile"
    method: GET
    path: "/files/static"
    responses:
      - status: 200
        body_file: "static.json"
        headers:
          Content-Type: "application/json"
  - name: "TemplatedFile"
    method: GET
    path: "/files/greet/:id"
    responses:
      - status: 200
        template: true
        body_file: "greet.json"
        headers:
          Content-Type: "application/json"
  - name: "BinaryFile"
    method: GET
    path: "/files/image.png"
    responses:
      - status: 200
        body_file: "image.png"
        headers:
          Content-Type: "application/octet-stream"
"#,
    )
    .unwrap();

    let config = molock::config::ConfigLoader::from_file(&cfg_path).unwrap();
    let rule_engine = Arc::new(RuleEngine::try_new(&config.endpoints).unwrap());
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let admin_prefix = config.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(|cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &admin_prefix, 1024 * 1024)
    }))
    .await;

    // 1. Static body_file
    let resp = test::call_service(
        &app,
        test::TestRequest::get().uri("/files/static").to_request(),
    )
    .await;
    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = test::read_body_json(resp).await;
    assert_eq!(body["mode"], "static");

    // 2. Templated body_file
    let resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/files/greet/u-99")
            .insert_header(("X_Client", "ci-runner"))
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = test::read_body_json(resp).await;
    assert_eq!(body["id"], "u-99");
    assert_eq!(body["client"], "ci-runner");

    // 3. Raw binary body_file served byte-for-byte
    let resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/files/image.png")
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 200);
    assert_eq!(test::read_body(resp).await, web::Bytes::from(binary_bytes));
}

#[actix_web::test]
async fn test_integration_admin_request_journal_verify_state_reset_and_openapi() {
    let mut config = Config {
        endpoints: vec![Endpoint {
            name: "FlakyWebhook".to_string(),
            method: "POST".to_string(),
            path: "/webhook".to_string(),
            stateful: true,
            state_key: Some("X-Client".to_string()),
            responses: vec![
                Response {
                    status: 500,
                    condition: Some("request_count == 1".to_string()),
                    body: Some(r#"{"attempt":{{request_count}},"status":"fail"}"#.to_string()),
                    ..Response::default()
                },
                Response {
                    status: 200,
                    body: Some(r#"{"attempt":{{request_count}},"status":"ok"}"#.to_string()),
                    default: true,
                    ..Response::default()
                },
            ],
            ..Endpoint::default()
        }],
        ..Config::default()
    };
    config.server.max_journal_entries = 3;

    let rule_engine = Arc::new(RuleEngine::try_new(&config.endpoints).unwrap());
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let admin_prefix = config.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(|cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &admin_prefix, 1024 * 1024)
    }))
    .await;

    // 1. Trigger 1 unmatched 404 and 2 matched stateful POST calls
    let miss = test::call_service(
        &app,
        test::TestRequest::get().uri("/unmatched").to_request(),
    )
    .await;
    assert_eq!(miss.status(), 404);

    let hit1 = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/webhook")
            .insert_header(("X-Client", "ci-a"))
            .set_payload(r#"{"event":"order.paid"}"#)
            .to_request(),
    )
    .await;
    assert_eq!(hit1.status(), 500);

    let hit2 = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/webhook")
            .insert_header(("X-Client", "ci-a"))
            .set_payload(r#"{"event":"order.paid"}"#)
            .to_request(),
    )
    .await;
    assert_eq!(hit2.status(), 200);

    // 2. Query unmatched calls
    let unmatched_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/__molock/requests?matched=false")
            .to_request(),
    )
    .await;
    assert_eq!(unmatched_resp.status(), 200);
    let unmatched_json: serde_json::Value = test::read_body_json(unmatched_resp).await;
    assert_eq!(unmatched_json["total"], 1);
    assert_eq!(unmatched_json["requests"][0]["path"], "/unmatched");

    // 3. Verify 2 matching POST /webhook calls (200) and fail assertion on 3 (409)
    let verify_ok = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/__molock/requests/verify")
            .set_json(serde_json::json!({
                "method": "POST",
                "path": "/webhook",
                "endpoint": "FlakyWebhook",
                "matched": true,
                "body_contains": "order.paid",
                "exact": 2
            }))
            .to_request(),
    )
    .await;
    assert_eq!(verify_ok.status(), 200);
    let ok_json: serde_json::Value = test::read_body_json(verify_ok).await;
    assert_eq!(ok_json["verified"], true);
    assert_eq!(ok_json["matched_count"], 2);

    let verify_fail = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/__molock/requests/verify")
            .set_json(serde_json::json!({
                "method": "POST",
                "exact": 3
            }))
            .to_request(),
    )
    .await;
    assert_eq!(verify_fail.status(), 409);
    let fail_json: serde_json::Value = test::read_body_json(verify_fail).await;
    assert_eq!(fail_json["verified"], false);
    assert_eq!(fail_json["recent_requests"].as_array().unwrap().len(), 3);

    // 4. Reset stateful counter for X-Client="ci-a" -> next POST sees attempt == 1 (500 again)
    let reset_resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/__molock/state/reset")
            .set_json(serde_json::json!({ "key": "ci-a" }))
            .to_request(),
    )
    .await;
    assert_eq!(reset_resp.status(), 200);
    let reset_json: serde_json::Value = test::read_body_json(reset_resp).await;
    assert_eq!(reset_json["cleared_keys"], 1);

    let retry_after_reset = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/webhook")
            .insert_header(("X-Client", "ci-a"))
            .to_request(),
    )
    .await;
    assert_eq!(retry_after_reset.status(), 500);

    // 5. Ring-buffer bound (capacity 3): 4 requests made -> total capped at 3
    let bounded_list = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/__molock/requests")
            .to_request(),
    )
    .await;
    let bounded_json: serde_json::Value = test::read_body_json(bounded_list).await;
    assert_eq!(bounded_json["total"], 3);

    // 6. DELETE /__molock/requests clears journal
    let del_resp = test::call_service(
        &app,
        test::TestRequest::delete()
            .uri("/__molock/requests")
            .to_request(),
    )
    .await;
    assert_eq!(del_resp.status(), 200);
    let del_json: serde_json::Value = test::read_body_json(del_resp).await;
    assert_eq!(del_json["cleared"], 3);

    // 7. OpenAPI exposes admin endpoints
    let openapi_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/__molock/api-docs/openapi.json")
            .to_request(),
    )
    .await;
    assert_eq!(openapi_resp.status(), 200);
    let openapi_json: serde_json::Value = test::read_body_json(openapi_resp).await;
    let paths = openapi_json["paths"].as_object().unwrap();
    assert!(paths.contains_key("/__molock/requests"));
    assert!(paths.contains_key("/__molock/requests/verify"));
    assert!(paths.contains_key("/__molock/state/reset"));
}

#[actix_web::test]
async fn test_integration_proxy_missing_mode_and_per_endpoint_and_502() {
    use molock::config::types::{ProxyConfig, ProxyMode};
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let upstream = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/upstream/items"))
        .and(query_param("tag", "alpha"))
        .respond_with(
            ResponseTemplate::new(201)
                .insert_header("X-Upstream", "created")
                .set_body_string(r#"{"id":42}"#),
        )
        .mount(&upstream)
        .await;

    Mock::given(method("GET"))
        .and(path("/proxy-only"))
        .respond_with(ResponseTemplate::new(200).set_body_string("from-endpoint-proxy"))
        .mount(&upstream)
        .await;

    // Allocate an unused local port and immediately drop the listener to trigger 502 deterministically
    let dead_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_addr = dead_listener.local_addr().unwrap();
    drop(dead_listener);

    let config = Config {
        proxy: Some(ProxyConfig {
            target_url: upstream.uri(),
            mode: ProxyMode::Missing,
            strip_headers: vec!["x-strip".to_string()],
            ..ProxyConfig::default()
        }),
        endpoints: vec![
            Endpoint {
                name: "LocalOnly".to_string(),
                method: "GET".to_string(),
                path: "/local".to_string(),
                responses: vec![Response {
                    status: 200,
                    body: Some("local-ok".to_string()),
                    default: true,
                    ..Response::default()
                }],
                ..Endpoint::default()
            },
            Endpoint {
                name: "EndpointProxy".to_string(),
                method: "GET".to_string(),
                path: "/proxy-only".to_string(),
                proxy: Some(ProxyConfig {
                    target_url: upstream.uri(),
                    mode: ProxyMode::All,
                    ..ProxyConfig::default()
                }),
                ..Endpoint::default()
            },
            Endpoint {
                name: "BrokenUpstream".to_string(),
                method: "GET".to_string(),
                path: "/broken-upstream".to_string(),
                proxy: Some(ProxyConfig {
                    target_url: format!("http://{dead_addr}"),
                    mode: ProxyMode::All,
                    timeout: "500ms".to_string(),
                    ..ProxyConfig::default()
                }),
                ..Endpoint::default()
            },
        ],
        ..Config::default()
    };

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let prefix = config.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(move |cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &prefix, 1024 * 1024);
    }))
    .await;

    // 1. Local mock route wins over mode: missing
    let local_resp =
        test::call_service(&app, test::TestRequest::get().uri("/local").to_request()).await;
    assert_eq!(local_resp.status(), 200);
    assert_eq!(
        test::read_body(local_resp).await,
        web::Bytes::from_static(b"local-ok")
    );

    // 2. Unmatched route forwards via global proxy preserving status, headers, query, and body
    let upstream_resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/upstream/items?tag=alpha")
            .insert_header(("X-Strip", "should-be-stripped"))
            .set_payload(r#"{"name":"widget"}"#)
            .to_request(),
    )
    .await;
    assert_eq!(upstream_resp.status(), 201);
    assert_eq!(
        upstream_resp.headers().get("x-upstream").unwrap(),
        "created"
    );
    assert_eq!(
        test::read_body(upstream_resp).await,
        web::Bytes::from_static(br#"{"id":42}"#)
    );

    let recorded = upstream.received_requests().await.unwrap();
    assert_eq!(recorded.len(), 1);
    assert!(!recorded[0].headers.contains_key("x-strip"));
    assert_eq!(recorded[0].body, br#"{"name":"widget"}"#);

    // 3. Per-endpoint proxy forwards cleanly
    let ep_resp = test::call_service(
        &app,
        test::TestRequest::get().uri("/proxy-only").to_request(),
    )
    .await;
    assert_eq!(ep_resp.status(), 200);
    assert_eq!(
        test::read_body(ep_resp).await,
        web::Bytes::from_static(b"from-endpoint-proxy")
    );

    // 4. Unreachable upstream returns 502 Bad Gateway
    let err_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/broken-upstream")
            .to_request(),
    )
    .await;
    assert_eq!(err_resp.status(), 502);

    // 5. Journal recorded the proxied and 502 exchanges
    let journal_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/__molock/requests")
            .to_request(),
    )
    .await;
    assert_eq!(journal_resp.status(), 200);
    let journal_json: serde_json::Value = test::read_body_json(journal_resp).await;
    assert_eq!(journal_json["total"], 4);
}

#[cfg(feature = "otel")]
#[actix_web::test]
async fn test_integration_proxy_otel_traceparent_propagation() {
    use molock::config::types::{ProxyConfig, ProxyMode};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let upstream = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/trace-upstream"))
        .respond_with(ResponseTemplate::new(200).set_body_string("ok"))
        .mount(&upstream)
        .await;

    let config = Config {
        proxy: Some(ProxyConfig {
            target_url: upstream.uri(),
            mode: ProxyMode::Missing,
            ..ProxyConfig::default()
        }),
        ..Config::default()
    };

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let prefix = config.server.admin_prefix.clone();

    let app = test::init_service(
        App::new()
            .wrap(molock::telemetry::tracer::tracing_middleware())
            .configure(move |cfg| {
                molock::server::app::configure_mock_app(
                    cfg,
                    app_state.clone(),
                    &prefix,
                    1024 * 1024,
                );
            }),
    )
    .await;

    let resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/trace-upstream")
            .insert_header((
                "traceparent",
                "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            ))
            .insert_header(("tracestate", "vendor=molock"))
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 200);

    let recorded = upstream.received_requests().await.unwrap();
    assert_eq!(recorded.len(), 1);
    let tp = recorded[0]
        .headers
        .get("traceparent")
        .and_then(|v| v.to_str().ok())
        .unwrap();
    assert!(
        tp.contains("4bf92f3577b34da6a3ce929d0e0e4736"),
        "Expected upstream traceparent to propagate trace ID, got: {tp}"
    );
    let ts = recorded[0]
        .headers
        .get("tracestate")
        .and_then(|v| v.to_str().ok());
    assert_eq!(ts, Some("vendor=molock"));
}

#[actix_web::test]
async fn test_integration_proxy_record_and_offline_replay() {
    use molock::config::types::{ProxyConfig, ProxyMode};
    use molock::config::ConfigLoader;
    use molock::server::proxy::TrafficRecorder;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let upstream = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/user"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Set-Cookie", "sid=supersecret")
                .insert_header("Authorization", "Bearer tok")
                .insert_header("X-Upstream", "ok")
                .set_body_string(r#"{"user":"alice"}"#),
        )
        .mount(&upstream)
        .await;

    let png_bytes: &[u8] = &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0xFF];
    Mock::given(method("GET"))
        .and(path("/assets/logo.bin"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(png_bytes.to_vec()))
        .mount(&upstream)
        .await;

    let dir = tempfile::tempdir().unwrap();
    let yaml_file = dir.path().join("recorded.yaml");
    let recorder = Arc::new(TrafficRecorder::new(&yaml_file).unwrap());

    let record_cfg = Config {
        proxy: Some(ProxyConfig {
            target_url: upstream.uri(),
            mode: ProxyMode::Missing,
            ..ProxyConfig::default()
        }),
        ..Config::default()
    };
    let rule_engine = Arc::new(RuleEngine::new(&record_cfg.endpoints));
    let app_state = web::Data::new(
        AppState::new(record_cfg.clone(), rule_engine).with_recorder(Some(recorder.clone())),
    );
    let prefix = record_cfg.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(move |cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &prefix, 1024 * 1024);
    }))
    .await;

    let r1 = test::call_service(&app, test::TestRequest::get().uri("/api/user").to_request()).await;
    assert_eq!(r1.status(), 200);
    let r2 = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/assets/logo.bin")
            .to_request(),
    )
    .await;
    assert_eq!(r2.status(), 200);

    // Drop upstream server completely to prove offline replay!
    drop(upstream);

    let yaml_text = std::fs::read_to_string(recorder.yaml_path()).unwrap();
    assert!(yaml_text.contains("<REDACTED>"));
    assert!(!yaml_text.contains("supersecret"));
    assert!(!yaml_text.contains("Bearer tok"));

    let replayed_cfg = ConfigLoader::from_file(recorder.yaml_path()).unwrap();
    assert!(replayed_cfg.proxy.is_none());
    let replay_engine = Arc::new(RuleEngine::try_new(&replayed_cfg.endpoints).unwrap());
    let replay_state = web::Data::new(AppState::new(replayed_cfg.clone(), replay_engine));
    let replay_prefix = replayed_cfg.server.admin_prefix.clone();

    let replay_app = test::init_service(App::new().configure(move |cfg| {
        molock::server::app::configure_mock_app(
            cfg,
            replay_state.clone(),
            &replay_prefix,
            1024 * 1024,
        );
    }))
    .await;

    let offline_user = test::call_service(
        &replay_app,
        test::TestRequest::get().uri("/api/user").to_request(),
    )
    .await;
    assert_eq!(offline_user.status(), 200);
    assert_eq!(offline_user.headers().get("x-upstream").unwrap(), "ok");
    assert_eq!(
        offline_user.headers().get("set-cookie").unwrap(),
        "<REDACTED>"
    );
    assert_eq!(
        test::read_body(offline_user).await,
        web::Bytes::from_static(br#"{"user":"alice"}"#)
    );

    let offline_bin = test::call_service(
        &replay_app,
        test::TestRequest::get()
            .uri("/assets/logo.bin")
            .to_request(),
    )
    .await;
    assert_eq!(offline_bin.status(), 200);
    assert_eq!(
        test::read_body(offline_bin).await,
        web::Bytes::from_static(png_bytes)
    );
}

#[actix_web::test]
async fn test_integration_proxy_record_and_replay_multiple_stateful_endpoints() {
    use molock::config::types::{ProxyConfig, ProxyMode};
    use molock::config::ConfigLoader;
    use molock::server::proxy::TrafficRecorder;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

    struct SeqResponder {
        count: AtomicUsize,
        first: &'static str,
        second: &'static str,
    }

    impl Respond for SeqResponder {
        fn respond(&self, _req: &Request) -> ResponseTemplate {
            let n = self.count.fetch_add(1, Ordering::SeqCst);
            let body = if n == 0 { self.first } else { self.second };
            ResponseTemplate::new(200).set_body_string(body)
        }
    }

    let upstream = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/jobs/1"))
        .respond_with(SeqResponder {
            count: AtomicUsize::new(0),
            first: r#"{"job":1,"state":"pending"}"#,
            second: r#"{"job":1,"state":"done"}"#,
        })
        .mount(&upstream)
        .await;
    Mock::given(method("GET"))
        .and(path("/jobs/2"))
        .respond_with(SeqResponder {
            count: AtomicUsize::new(0),
            first: r#"{"job":2,"state":"queued"}"#,
            second: r#"{"job":2,"state":"completed"}"#,
        })
        .mount(&upstream)
        .await;

    let dir = tempfile::tempdir().unwrap();
    let yaml_file = dir.path().join("multi-recorded.yaml");
    let recorder = Arc::new(TrafficRecorder::new(&yaml_file).unwrap());

    let record_cfg = Config {
        proxy: Some(ProxyConfig {
            target_url: upstream.uri(),
            mode: ProxyMode::Missing,
            ..ProxyConfig::default()
        }),
        ..Config::default()
    };
    let rule_engine = Arc::new(RuleEngine::new(&record_cfg.endpoints));
    let app_state = web::Data::new(
        AppState::new(record_cfg.clone(), rule_engine).with_recorder(Some(recorder.clone())),
    );
    let prefix = record_cfg.server.admin_prefix.clone();

    let record_app = test::init_service(App::new().configure(move |cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &prefix, 1024 * 1024);
    }))
    .await;

    // Record 2 sequential responses for /jobs/1 and 2 sequential responses for /jobs/2
    for uri in ["/jobs/1", "/jobs/1", "/jobs/2", "/jobs/2"] {
        let resp =
            test::call_service(&record_app, test::TestRequest::get().uri(uri).to_request()).await;
        assert_eq!(resp.status(), 200);
    }
    drop(upstream);

    let replayed_cfg = ConfigLoader::from_file(recorder.yaml_path()).unwrap();
    assert_eq!(replayed_cfg.endpoints.len(), 2);
    assert!(replayed_cfg.endpoints[0].stateful);
    assert!(replayed_cfg.endpoints[1].stateful);

    let replay_engine = Arc::new(RuleEngine::try_new(&replayed_cfg.endpoints).unwrap());
    let replay_state = web::Data::new(AppState::new(replayed_cfg.clone(), replay_engine));
    let replay_prefix = replayed_cfg.server.admin_prefix.clone();
    let replay_app = test::init_service(App::new().configure(move |cfg| {
        molock::server::app::configure_mock_app(
            cfg,
            replay_state.clone(),
            &replay_prefix,
            1024 * 1024,
        );
    }))
    .await;

    // Interleaved offline replay must advance each endpoint's counter independently
    let j1_first = test::call_service(
        &replay_app,
        test::TestRequest::get().uri("/jobs/1").to_request(),
    )
    .await;
    assert_eq!(
        test::read_body(j1_first).await,
        web::Bytes::from_static(br#"{"job":1,"state":"pending"}"#)
    );

    let j2_first = test::call_service(
        &replay_app,
        test::TestRequest::get().uri("/jobs/2").to_request(),
    )
    .await;
    assert_eq!(
        test::read_body(j2_first).await,
        web::Bytes::from_static(br#"{"job":2,"state":"queued"}"#)
    );

    let j1_second = test::call_service(
        &replay_app,
        test::TestRequest::get().uri("/jobs/1").to_request(),
    )
    .await;
    assert_eq!(
        test::read_body(j1_second).await,
        web::Bytes::from_static(br#"{"job":1,"state":"done"}"#)
    );

    let j2_second = test::call_service(
        &replay_app,
        test::TestRequest::get().uri("/jobs/2").to_request(),
    )
    .await;
    assert_eq!(
        test::read_body(j2_second).await,
        web::Bytes::from_static(br#"{"job":2,"state":"completed"}"#)
    );
}

#[actix_web::test]
async fn test_integration_fault_injection_transport_errors_and_slow_drip() {
    use molock::config::types::FaultConfig;

    let config = Config {
        endpoints: vec![
            Endpoint {
                name: "FaultEmpty".to_string(),
                method: "GET".to_string(),
                path: "/fault/empty".to_string(),
                responses: vec![Response {
                    status: 200,
                    fault: Some(FaultConfig::EmptyResponse),
                    default: true,
                    ..Response::default()
                }],
                ..Endpoint::default()
            },
            Endpoint {
                name: "FaultMalformed".to_string(),
                method: "GET".to_string(),
                path: "/fault/malformed".to_string(),
                responses: vec![Response {
                    status: 200,
                    fault: Some(FaultConfig::MalformedChunk),
                    body: Some("partial-body".to_string()),
                    default: true,
                    ..Response::default()
                }],
                ..Endpoint::default()
            },
            Endpoint {
                name: "FaultTruncated".to_string(),
                method: "GET".to_string(),
                path: "/fault/truncated".to_string(),
                responses: vec![Response {
                    status: 200,
                    fault: Some(FaultConfig::TruncatedBody),
                    body: Some("0123456789abcdef".to_string()),
                    default: true,
                    ..Response::default()
                }],
                ..Endpoint::default()
            },
            Endpoint {
                name: "FaultSlowDrip".to_string(),
                method: "GET".to_string(),
                path: "/fault/slow".to_string(),
                responses: vec![Response {
                    status: 200,
                    fault: Some(FaultConfig::SlowDrip {
                        chunk_bytes: 4,
                        chunk_delay: "50ms".to_string(),
                    }),
                    body: Some("0123456789abcdef".to_string()),
                    default: true,
                    ..Response::default()
                }],
                ..Endpoint::default()
            },
        ],
        ..Config::default()
    };

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let prefix = config.server.admin_prefix.clone();

    let server = actix_web::HttpServer::new(move || {
        let state = app_state.clone();
        let p = prefix.clone();
        App::new().configure(move |cfg| {
            molock::server::app::configure_mock_app(cfg, state, &p, 1024 * 1024);
        })
    })
    .workers(1)
    .listen(listener)
    .unwrap()
    .run();

    let server_handle = server.handle();
    let server_task = tokio::spawn(server);
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();

    // 1. EmptyResponse drops connection before HTTP headers arrive
    let empty_res = client.get(format!("{base}/fault/empty")).send().await;
    assert!(
        empty_res.is_err(),
        "Expected EmptyResponse to trigger transport error"
    );

    // 2. MalformedChunk cuts connection before closing 0-byte chunk terminator
    let malformed_failed = match client.get(format!("{base}/fault/malformed")).send().await {
        Ok(resp) => resp.bytes().await.is_err(),
        Err(_) => true,
    };
    assert!(
        malformed_failed,
        "Expected MalformedChunk to fail body read"
    );

    // 3. TruncatedBody declares full Content-Length then closes early
    let truncated_failed = match client.get(format!("{base}/fault/truncated")).send().await {
        Ok(resp) => resp.bytes().await.is_err(),
        Err(_) => true,
    };
    assert!(
        truncated_failed,
        "Expected TruncatedBody to trigger unexpected EOF on body read"
    );

    // 4. SlowDrip triggers client timeout on short deadline and completes incrementally on generous timeout
    let short_client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(60))
        .build()
        .unwrap();
    let short_failed = match short_client.get(format!("{base}/fault/slow")).send().await {
        Ok(resp) => resp.bytes().await.is_err(),
        Err(_) => true,
    };
    assert!(short_failed, "Expected SlowDrip to time out short client");

    let long_client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .unwrap();
    let started = std::time::Instant::now();
    let slow_resp = long_client
        .get(format!("{base}/fault/slow"))
        .send()
        .await
        .unwrap();
    assert_eq!(slow_resp.status(), 200);
    let slow_body = slow_resp.bytes().await.unwrap();
    assert_eq!(slow_body.as_ref(), b"0123456789abcdef");
    assert!(
        started.elapsed() >= std::time::Duration::from_millis(150),
        "Expected SlowDrip to take >= 150ms for 4 chunks at 50ms, took {:?}",
        started.elapsed()
    );

    server_handle.stop(true).await;
    let _ = server_task.await;
}

#[actix_web::test]
async fn test_integration_sse_incremental_streaming_and_templates() {
    use molock::config::types::{Delay, SseEvent};

    let config = Config {
        endpoints: vec![Endpoint {
            name: "SseStream".to_string(),
            method: "POST".to_string(),
            path: "/events/:topic".to_string(),
            responses: vec![Response {
                status: 200,
                sse: Some(vec![
                    SseEvent {
                        event: Some("open".to_string()),
                        id: Some("evt-1".to_string()),
                        retry: Some(1500),
                        data: "topic={{topic}} user={{body.user}}".to_string(),
                        delay: None,
                    },
                    SseEvent {
                        event: None,
                        id: Some("evt-2".to_string()),
                        retry: None,
                        data: "alpha\nbeta".to_string(),
                        delay: Some(Delay::Fixed("60ms".to_string())),
                    },
                    SseEvent {
                        event: Some("close".to_string()),
                        id: None,
                        retry: None,
                        data: "done".to_string(),
                        delay: Some(Delay::Fixed("60ms".to_string())),
                    },
                ]),
                default: true,
                ..Response::default()
            }],
            ..Endpoint::default()
        }],
        ..Config::default()
    };

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let prefix = config.server.admin_prefix.clone();

    let server = actix_web::HttpServer::new(move || {
        let state = app_state.clone();
        let p = prefix.clone();
        App::new().configure(move |cfg| {
            molock::server::app::configure_mock_app(cfg, state, &p, 1024 * 1024);
        })
    })
    .workers(1)
    .listen(listener)
    .unwrap()
    .run();

    let server_handle = server.handle();
    let server_task = tokio::spawn(server);
    let url = format!("http://127.0.0.1:{port}/events/payments");

    let client = reqwest::Client::new();
    let started = std::time::Instant::now();
    let mut resp = client
        .post(&url)
        .header("Content-Type", "application/json")
        .body(r#"{"user":"carol"}"#)
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        content_type.contains("text/event-stream"),
        "Unexpected Content-Type: {content_type}"
    );

    let mut payload = Vec::new();
    let mut arrivals = Vec::new();
    while let Some(chunk) = resp.chunk().await.unwrap() {
        arrivals.push(started.elapsed());
        payload.extend_from_slice(&chunk);
    }

    assert!(
        arrivals.len() >= 2,
        "Expected multiple incremental chunks, got {}",
        arrivals.len()
    );
    let stream_span = arrivals
        .last()
        .copied()
        .unwrap_or_default()
        .saturating_sub(arrivals[0]);
    assert!(
        stream_span >= std::time::Duration::from_millis(80),
        "Expected incremental delivery across SSE delays (last - first >= 80ms), got {stream_span:?} (arrivals: {arrivals:?})"
    );
    assert!(
        *arrivals.last().unwrap() >= std::time::Duration::from_millis(100),
        "Expected staggered SSE stream >= 100ms total, took {:?}",
        arrivals.last()
    );

    let expected = concat!(
        "event: open\nid: evt-1\nretry: 1500\ndata: topic=payments user=carol\n\n",
        "id: evt-2\ndata: alpha\ndata: beta\n\n",
        "event: close\ndata: done\n\n",
    );
    assert_eq!(String::from_utf8(payload).unwrap(), expected);

    server_handle.stop(true).await;
    let _ = server_task.await;
}

#[actix_web::test]
async fn test_integration_openapi_3_import_schema_validation_and_direct_include() {
    use molock::config::{ConfigLoader, OpenApiImporter};

    let spec = r##"
openapi: "3.0.3"
info:
  title: Orders API
  version: "1.0.0"
servers:
  - url: "https://api.example.com/v1"
paths:
  /users/{id}:
    parameters:
      - name: id
        in: path
        required: true
        schema:
          type: integer
    get:
      operationId: getUser
      responses:
        "200":
          description: User record
          content:
            application/json:
              schema:
                $ref: "#/components/schemas/User"
        "404":
          description: Missing user
          content:
            application/json:
              example:
                error: "user_not_found"
  /users:
    post:
      operationId: createUser
      requestBody:
        required: true
        content:
          application/json:
            schema:
              $ref: "#/components/schemas/CreateUserRequest"
      responses:
        "201":
          description: Created
          content:
            application/json:
              example:
                id: 77
                email: "alice@example.com"
  /search:
    get:
      operationId: searchItems
      parameters:
        - name: q
          in: query
          required: true
          schema:
            type: string
            pattern: "^[a-z]+$"
        - name: limit
          in: query
          required: false
          schema:
            type: integer
      responses:
        "200":
          description: Search hits
          content:
            application/json:
              schema:
                type: object
                properties:
                  items:
                    type: array
                    items:
                      type: string
components:
  schemas:
    User:
      type: object
      properties:
        id:
          type: integer
          minimum: 1
        email:
          type: string
          format: email
    CreateUserRequest:
      type: object
      required:
        - email
        - age
      properties:
        email:
          type: string
          format: email
        age:
          type: integer
"##;

    let dir = tempfile::tempdir().unwrap();
    let spec_path = dir.path().join("api.yaml");
    let imported_cfg_path = dir.path().join("molock-generated.yaml");
    std::fs::write(&spec_path, spec).unwrap();

    // Flow A: import_to_yaml_file -> load -> serve with Actix
    OpenApiImporter::import_to_yaml_file(&spec_path, &imported_cfg_path).unwrap();
    let imported_cfg = ConfigLoader::from_file(&imported_cfg_path).unwrap();
    let rule_engine = Arc::new(RuleEngine::try_new(&imported_cfg.endpoints).unwrap());
    let app_state = web::Data::new(AppState::new(imported_cfg.clone(), rule_engine));
    let prefix = imported_cfg.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(move |cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &prefix, 1024 * 1024);
    }))
    .await;

    // 1. Path parameter type: integer matching + schema-derived 200 body + Prefer 404 selection
    let ok_user = test::call_service(
        &app,
        test::TestRequest::get().uri("/v1/users/42").to_request(),
    )
    .await;
    assert_eq!(ok_user.status(), 200);
    let user_json: serde_json::Value = test::read_body_json(ok_user).await;
    assert_eq!(user_json["id"], 1);
    assert_eq!(user_json["email"], "user@example.com");

    let bad_id = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/v1/users/not-an-int")
            .to_request(),
    )
    .await;
    assert_eq!(bad_id.status(), 404);

    let prefer_404 = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/v1/users/42")
            .insert_header(("Prefer", "code=404"))
            .to_request(),
    )
    .await;
    assert_eq!(prefer_404.status(), 404);
    let err_json: serde_json::Value = test::read_body_json(prefer_404).await;
    assert_eq!(err_json["error"], "user_not_found");

    // 2. RequestBody JSON Schema wired into SchemaValidationFailed (400) & valid 201 example
    let invalid_body = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/v1/users")
            .set_json(serde_json::json!({ "email": "a@b.com", "age": "wrong" }))
            .to_request(),
    )
    .await;
    assert_eq!(invalid_body.status(), 400);

    let valid_create = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/v1/users")
            .set_json(serde_json::json!({ "email": "a@b.com", "age": 30 }))
            .to_request(),
    )
    .await;
    assert_eq!(valid_create.status(), 201);
    let created_json: serde_json::Value = test::read_body_json(valid_create).await;
    assert_eq!(created_json["id"], 77);
    assert_eq!(created_json["email"], "alice@example.com");

    // 3. Required query param pattern enforced while optional param is omitted
    let search_ok = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/v1/search?q=rust")
            .to_request(),
    )
    .await;
    assert_eq!(search_ok.status(), 200);

    let search_bad_pattern = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/v1/search?q=123")
            .to_request(),
    )
    .await;
    assert_eq!(search_bad_pattern.status(), 404);

    let search_missing_req = test::call_service(
        &app,
        test::TestRequest::get().uri("/v1/search").to_request(),
    )
    .await;
    assert_eq!(search_missing_req.status(), 404);

    // Flow B: Direct include via openapi_specs with explicit endpoint override
    let include_cfg_path = dir.path().join("include.yaml");
    std::fs::write(
        &include_cfg_path,
        r#"
server:
  port: 8080
telemetry:
  enabled: false
openapi_specs:
  - "api.yaml"
endpoints:
  - name: "CustomOverrideSearch"
    method: GET
    path: "/v1/search"
    responses:
      - status: 200
        body: '{"overridden":true}'
        default: true
"#,
    )
    .unwrap();

    let combined_cfg = ConfigLoader::from_file(&include_cfg_path).unwrap();
    let combined_engine = Arc::new(RuleEngine::try_new(&combined_cfg.endpoints).unwrap());
    let combined_state = web::Data::new(AppState::new(combined_cfg.clone(), combined_engine));
    let combined_prefix = combined_cfg.server.admin_prefix.clone();

    let combined_app = test::init_service(App::new().configure(move |cfg| {
        molock::server::app::configure_mock_app(
            cfg,
            combined_state.clone(),
            &combined_prefix,
            1024 * 1024,
        );
    }))
    .await;

    let overridden = test::call_service(
        &combined_app,
        test::TestRequest::get().uri("/v1/search").to_request(),
    )
    .await;
    assert_eq!(overridden.status(), 200);
    let overridden_json: serde_json::Value = test::read_body_json(overridden).await;
    assert_eq!(overridden_json["overridden"], true);

    let inherited = test::call_service(
        &combined_app,
        test::TestRequest::get().uri("/v1/users/42").to_request(),
    )
    .await;
    assert_eq!(inherited.status(), 200);
}

#[actix_web::test]
async fn test_integration_async_webhook_callbacks_delay_templating_otel_and_failure_resilience() {
    use molock::config::types::{CallbackConfig, Delay};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let receiver = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/hooks/payment"))
        .respond_with(ResponseTemplate::new(200).set_body_string("ack"))
        .mount(&receiver)
        .await;

    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_addr = dead.local_addr().unwrap();
    drop(dead);

    let config = Config {
        endpoints: vec![Endpoint {
            name: "AsyncPayments".to_string(),
            method: "POST".to_string(),
            path: "/payments".to_string(),
            responses: vec![Response {
                status: 202,
                body: Some(r#"{"status":"accepted"}"#.to_string()),
                default: true,
                callbacks: vec![
                    CallbackConfig {
                        url: "{{body.webhook_url}}".to_string(),
                        method: "POST".to_string(),
                        headers: HashMap::from([
                            ("X-Order-Id".to_string(), "{{body.order_id}}".to_string()),
                            ("Content-Type".to_string(), "application/json".to_string()),
                        ]),
                        body: Some(
                            r#"{"event":"payment.completed","order":"{{body.order_id}}"}"#
                                .to_string(),
                        ),
                        delay: Some(Delay::Fixed("250ms".to_string())),
                        timeout: "2s".to_string(),
                        ..CallbackConfig::default()
                    },
                    CallbackConfig {
                        url: format!("http://{dead_addr}/dead-hook"),
                        timeout: "200ms".to_string(),
                        ..CallbackConfig::default()
                    },
                ],
                ..Response::default()
            }],
            ..Endpoint::default()
        }],
        ..Config::default()
    };

    let rule_engine = Arc::new(RuleEngine::try_new(&config.endpoints).unwrap());
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let prefix = config.server.admin_prefix.clone();

    let app = test::init_service(
        App::new()
            .wrap(molock::telemetry::tracer::tracing_middleware())
            .configure(move |cfg| {
                molock::server::app::configure_mock_app(
                    cfg,
                    app_state.clone(),
                    &prefix,
                    1024 * 1024,
                );
            }),
    )
    .await;

    let webhook_url = format!("{}/hooks/payment", receiver.uri());
    let started = std::time::Instant::now();
    let primary_resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/payments")
            .insert_header(("Content-Type", "application/json"))
            .insert_header((
                "traceparent",
                "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            ))
            .set_json(serde_json::json!({
                "order_id": "ord-99",
                "webhook_url": webhook_url,
            }))
            .to_request(),
    )
    .await;

    let primary_elapsed = started.elapsed();
    assert_eq!(primary_resp.status(), 202);
    assert!(
        primary_elapsed < std::time::Duration::from_millis(220),
        "Primary 202 response must return before 250ms callback delay, took {primary_elapsed:?}"
    );
    assert!(
        receiver.received_requests().await.unwrap().is_empty(),
        "Webhook should not fire synchronously before primary response returns"
    );

    // Wait asynchronously for background callback task to fire after its 250ms delay
    let mut delivered = Vec::new();
    for _ in 0..125 {
        delivered = receiver.received_requests().await.unwrap();
        if !delivered.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        delivered.len(),
        1,
        "Expected async webhook callback arrival"
    );

    let hook = &delivered[0];
    assert_eq!(
        hook.headers.get("x-order-id").and_then(|v| v.to_str().ok()),
        Some("ord-99")
    );
    let body_json: serde_json::Value = serde_json::from_slice(&hook.body).unwrap();
    assert_eq!(
        body_json,
        serde_json::json!({ "event": "payment.completed", "order": "ord-99" })
    );
    #[cfg(feature = "otel")]
    {
        let tp = hook
            .headers
            .get("traceparent")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(
            tp.contains("4bf92f3577b34da6a3ce929d0e0e4736"),
            "Expected propagated OTel trace ID in callback traceparent, got '{tp}'"
        );
    }

    // Ensure failing second callback did not affect subsequent requests to the worker
    let follow_up = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/payments")
            .insert_header(("Content-Type", "application/json"))
            .set_json(serde_json::json!({
                "order_id": "ord-100",
                "webhook_url": webhook_url,
            }))
            .to_request(),
    )
    .await;
    assert_eq!(follow_up.status(), 202);
}

#[actix_web::test]
async fn test_integration_max_request_size_enforced_via_payload_config() {
    let max_size = 512 * 1024; // 512 KiB (> Actix default 256 KiB PayloadConfig limit)
    let mut config = Config {
        endpoints: vec![Endpoint {
            name: "LargeUpload".to_string(),
            method: "POST".to_string(),
            path: "/upload".to_string(),
            responses: vec![Response {
                status: 200,
                body: Some("accepted".to_string()),
                default: true,
                ..Response::default()
            }],
            ..Endpoint::default()
        }],
        ..Config::default()
    };
    config.server.max_request_size = max_size;

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let prefix = config.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(move |cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &prefix, max_size);
    }))
    .await;

    // 300 KiB exceeds Actix default 256 KiB, but is within configured 512 KiB max_request_size
    let within_limit = vec![b'a'; 300 * 1024];
    let ok_resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/upload")
            .set_payload(within_limit)
            .to_request(),
    )
    .await;
    assert_eq!(
        ok_resp.status(),
        200,
        "Payload >256 KiB and <= max_request_size (512 KiB) must succeed"
    );

    // 600 KiB exceeds configured 512 KiB max_request_size -> 413 Payload Too Large
    let over_limit = vec![b'b'; 600 * 1024];
    let err_resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/upload")
            .set_payload(over_limit)
            .to_request(),
    )
    .await;
    assert_eq!(
        err_resp.status(),
        413,
        "Payload exceeding max_request_size must be rejected with 413"
    );

    // Small custom max_request_size (1 KiB) also rejects payloads exceeding 1 KiB
    let small_limit = 1024;
    let mut small_cfg = Config {
        endpoints: config.endpoints,
        ..Config::default()
    };
    small_cfg.server.max_request_size = small_limit;
    let small_engine = Arc::new(RuleEngine::new(&small_cfg.endpoints));
    let small_state = web::Data::new(AppState::new(small_cfg.clone(), small_engine));
    let small_prefix = small_cfg.server.admin_prefix.clone();

    let small_app = test::init_service(App::new().configure(move |cfg| {
        molock::server::app::configure_mock_app(
            cfg,
            small_state.clone(),
            &small_prefix,
            small_limit,
        );
    }))
    .await;

    let small_ok = test::call_service(
        &small_app,
        test::TestRequest::post()
            .uri("/upload")
            .set_payload(vec![b'x'; 512])
            .to_request(),
    )
    .await;
    assert_eq!(small_ok.status(), 200);

    let small_over = test::call_service(
        &small_app,
        test::TestRequest::post()
            .uri("/upload")
            .set_payload(vec![b'x'; 2048])
            .to_request(),
    )
    .await;
    assert_eq!(small_over.status(), 413);
}

#[actix_web::test]
async fn test_issue_121_error_injection_and_query_regex_url_decoding_end_to_end() {
    use molock::config::types::Delay;
    use molock::config::ConfigLoader;

    let cfg = ConfigLoader::from_file("config/examples/error-injection.yaml").unwrap();
    let timeout_ep = cfg
        .endpoints
        .iter()
        .find(|ep| ep.name == "Slow Timeout")
        .unwrap();
    assert_eq!(
        timeout_ep.responses[0].delay,
        Some(Delay::Range("1s-3s".to_string()))
    );

    let mut search_cfg = Config::default();
    search_cfg.endpoints.push(Endpoint {
        name: "SearchDecoded".to_string(),
        method: "GET".to_string(),
        path: "/search".to_string(),
        query_regex: Some(HashMap::from([(
            "name".to_string(),
            "^hello world$".to_string(),
        )])),
        responses: vec![Response {
            status: 200,
            body: Some("found".to_string()),
            default: true,
            ..Response::default()
        }],
        ..Endpoint::default()
    });

    let rule_engine = Arc::new(RuleEngine::new(&search_cfg.endpoints));
    let app_state = web::Data::new(AppState::new(search_cfg.clone(), rule_engine));
    let prefix = search_cfg.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(move |cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &prefix, 1024 * 1024);
    }))
    .await;

    let ok_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/search?name=hello%20world")
            .to_request(),
    )
    .await;
    assert_eq!(ok_resp.status(), 200);

    let miss_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/search?name=other")
            .to_request(),
    )
    .await;
    assert_eq!(miss_resp.status(), 404);
}

#[actix_web::test]
async fn test_integration_proxy_preserves_multiple_set_cookie_headers() {
    use molock::config::types::{ProxyConfig, ProxyMode};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let upstream = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/multi-cookie"))
        .respond_with(
            ResponseTemplate::new(200)
                .append_header("Set-Cookie", "session=abc; Path=/")
                .append_header("Set-Cookie", "prefs=dark; HttpOnly")
                .set_body_string("ok"),
        )
        .mount(&upstream)
        .await;

    let config = Config {
        proxy: Some(ProxyConfig {
            target_url: upstream.uri(),
            mode: ProxyMode::Missing,
            ..ProxyConfig::default()
        }),
        ..Config::default()
    };

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let prefix = config.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(move |cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &prefix, 1024 * 1024);
    }))
    .await;

    let resp = test::call_service(
        &app,
        test::TestRequest::get().uri("/multi-cookie").to_request(),
    )
    .await;
    assert_eq!(resp.status(), 200);

    let cookies: Vec<&str> = resp
        .headers()
        .get_all("set-cookie")
        .filter_map(|v| v.to_str().ok())
        .collect();
    assert_eq!(cookies, vec!["session=abc; Path=/", "prefs=dark; HttpOnly"]);
}

#[actix_web::test]
async fn test_integration_proxy_upstream_x_request_id_does_not_diverge_from_journal() {
    use molock::config::types::{ProxyConfig, ProxyMode};
    use molock::server::journal::JournalFilter;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let upstream = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/upstream-req-id"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("X-Request-ID", "upstream-own-id-999")
                .set_body_string("ok"),
        )
        .mount(&upstream)
        .await;

    let config = Config {
        proxy: Some(ProxyConfig {
            target_url: upstream.uri(),
            mode: ProxyMode::Missing,
            ..ProxyConfig::default()
        }),
        ..Config::default()
    };

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let state_check = app_state.clone();
    let prefix = config.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(move |cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &prefix, 1024 * 1024);
    }))
    .await;

    // 1. Without client X-Request-ID: Molock's generated request_id overrides upstream's X-Request-ID
    let resp1 = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/upstream-req-id")
            .to_request(),
    )
    .await;
    assert_eq!(resp1.status(), 200);
    let hdr1 = resp1
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .unwrap()
        .to_string();
    assert_ne!(hdr1, "upstream-own-id-999");
    assert!(uuid::Uuid::parse_str(&hdr1).is_ok());

    // 2. With valid client X-Request-ID: response header preserves client's ID and matches journal
    let resp2 = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/upstream-req-id")
            .insert_header(("X-Request-ID", "client-req-456"))
            .to_request(),
    )
    .await;
    assert_eq!(resp2.status(), 200);
    let hdr2 = resp2
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .unwrap()
        .to_string();
    assert_eq!(hdr2, "client-req-456");

    let entries = state_check.journal.query(&JournalFilter::default());
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].id, hdr2);
    assert_eq!(entries[1].id, hdr1);
}

#[cfg(feature = "otel")]
#[actix_web::test]
async fn test_integration_otel_direct_span_bounded_http_route() {
    use opentelemetry_sdk::error::OTelSdkResult;
    use opentelemetry_sdk::trace::{SdkTracerProvider, SpanData, SpanExporter};
    use std::sync::Mutex;

    #[derive(Debug, Clone, Default)]
    struct TestSpanExporter {
        spans: Arc<Mutex<Vec<SpanData>>>,
    }

    impl SpanExporter for TestSpanExporter {
        fn export(
            &self,
            batch: Vec<SpanData>,
        ) -> impl std::future::Future<Output = OTelSdkResult> + Send {
            let spans = self.spans.clone();
            async move {
                spans.lock().unwrap().extend(batch);
                Ok(())
            }
        }
    }

    let exporter = TestSpanExporter::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(exporter.clone())
        .build();
    molock::telemetry::otel_direct::init_direct_tracer(Arc::new(provider.clone()));

    let config = Config {
        endpoints: vec![Endpoint {
            name: "GetUser".to_string(),
            method: "GET".to_string(),
            path: "/users/:id".to_string(),
            responses: vec![Response {
                status: 200,
                body: Some(r#"{"ok":true}"#.to_string()),
                default: true,
                ..Response::default()
            }],
            ..Endpoint::default()
        }],
        ..Config::default()
    };

    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let prefix = config.server.admin_prefix.clone();

    let app = test::init_service(
        App::new()
            .wrap(molock::telemetry::tracer::tracing_middleware())
            .configure(move |cfg| {
                molock::server::app::configure_mock_app(
                    cfg,
                    app_state.clone(),
                    &prefix,
                    1024 * 1024,
                );
            }),
    )
    .await;

    let ok_resp = test::call_service(
        &app,
        test::TestRequest::get().uri("/users/123").to_request(),
    )
    .await;
    assert_eq!(ok_resp.status(), 200);

    let health_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/__molock/health")
            .to_request(),
    )
    .await;
    assert_eq!(health_resp.status(), 200);

    let unmatched_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/does-not-exist/999")
            .to_request(),
    )
    .await;
    assert_eq!(unmatched_resp.status(), 404);

    let _ = provider.force_flush();
    let spans = exporter.spans.lock().unwrap();
    assert_eq!(spans.len(), 3, "Expected 3 finished direct OTel spans");

    let routes: Vec<String> = spans
        .iter()
        .map(|s| {
            s.attributes
                .iter()
                .find(|kv| kv.key.as_str() == "http.route")
                .map(|kv| kv.value.to_string())
                .unwrap_or_default()
        })
        .collect();

    assert_eq!(
        routes,
        vec![
            "/users/:id".to_string(),
            "/__molock/health".to_string(),
            "unmatched".to_string()
        ],
        "Direct OTel spans must record bounded http.route values rather than raw request paths"
    );
}

#[actix_web::test]
async fn test_integration_metrics_endpoint_and_collector_option_a() {
    let config = Config::default();
    let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
    let app_state = web::Data::new(AppState::new(config.clone(), rule_engine));
    let prefix = config.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(move |cfg| {
        molock::server::app::configure_mock_app(cfg, app_state.clone(), &prefix, 1024 * 1024);
    }))
    .await;

    let resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/__molock/metrics")
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 200);
    let body = String::from_utf8(test::read_body(resp).await.to_vec()).unwrap();
    assert!(
        body.contains("8889"),
        "Expected /__molock/metrics notice to point to OTel Collector :8889, got: {body}"
    );

    let collector_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("deployment/otel-collector-config.yaml");
    if collector_path.exists() {
        let collector_cfg = std::fs::read_to_string(&collector_path).unwrap();
        assert!(
            !collector_cfg.contains("metrics_path: '/__molock/metrics'"),
            "Dead molock Prometheus scrape job must be removed from otel-collector-config.yaml"
        );
        assert!(
            collector_cfg.contains("0.0.0.0:8889"),
            "OTel Collector Prometheus exporter on :8889 must remain enabled"
        );
    }
}

#[actix_web::test]
async fn test_integration_hot_reload_global_proxy_swap() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let upstream_a = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/proxied"))
        .respond_with(ResponseTemplate::new(200).set_body_string("from-upstream-a"))
        .mount(&upstream_a)
        .await;

    let upstream_b = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/proxied"))
        .respond_with(ResponseTemplate::new(200).set_body_string("from-upstream-b"))
        .mount(&upstream_b)
        .await;

    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("proxy-reload.yaml");
    std::fs::write(
        &cfg_path,
        format!(
            "server:\n  host: 127.0.0.1\n  port: 8080\n  workers: 1\ntelemetry:\n  enabled: false\nproxy:\n  target_url: \"{}\"\n  mode: missing\nendpoints: []\n",
            upstream_a.uri()
        ),
    )
    .unwrap();

    let cfg = molock::config::ConfigLoader::from_file(&cfg_path).unwrap();
    let rule_engine_swap = Arc::new(arc_swap::ArcSwap::from_pointee(
        RuleEngine::try_new(&cfg.endpoints).unwrap(),
    ));
    let proxy_swap = Arc::new(arc_swap::ArcSwap::from_pointee(cfg.proxy.clone()));
    let app_state = web::Data::new(AppState::with_swaps(
        cfg.clone(),
        rule_engine_swap.clone(),
        proxy_swap.clone(),
    ));
    let prefix = cfg.server.admin_prefix.clone();

    let app = test::init_service(App::new().configure(move |c| {
        molock::server::app::configure_mock_app(c, app_state.clone(), &prefix, 1024 * 1024);
    }))
    .await;

    let resp_a =
        test::call_service(&app, test::TestRequest::get().uri("/proxied").to_request()).await;
    assert_eq!(resp_a.status(), 200);
    assert_eq!(
        test::read_body(resp_a).await,
        web::Bytes::from_static(b"from-upstream-a")
    );

    // Reload config pointing global proxy to upstream_b
    std::fs::write(
        &cfg_path,
        format!(
            "server:\n  host: 127.0.0.1\n  port: 8080\n  workers: 1\ntelemetry:\n  enabled: false\nproxy:\n  target_url: \"{}\"\n  mode: missing\nendpoints: []\n",
            upstream_b.uri()
        ),
    )
    .unwrap();
    molock::rules::reload_rules_and_proxy_from_file(
        &cfg_path,
        &rule_engine_swap,
        Some(&proxy_swap),
    )
    .unwrap();

    let resp_b =
        test::call_service(&app, test::TestRequest::get().uri("/proxied").to_request()).await;
    assert_eq!(resp_b.status(), 200);
    assert_eq!(
        test::read_body(resp_b).await,
        web::Bytes::from_static(b"from-upstream-b")
    );
}
