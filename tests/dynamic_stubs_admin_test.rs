// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use actix_web::{test, web, App};
use arc_swap::ArcSwap;
use molock::config::types::{Config, Endpoint, Response, ServerConfig};
use molock::rules::{reload_rules_and_proxy_from_file_with_stubs, DynamicStubStore, RuleEngine};
use molock::server::app::{
    configure_admin_routes, run_servers_with_swaps_and_stubs, serve_until_shutdown, AppState,
};
use molock::server::handlers::request_handler;
use serde_json::{json, Value};
use std::sync::Arc;
use tempfile::tempdir;

fn base_endpoint(name: &str, path: &str, body: &str) -> Endpoint {
    Endpoint {
        name: name.to_string(),
        method: "GET".to_string(),
        path: path.to_string(),
        responses: vec![Response {
            status: 200,
            body: Some(body.to_string()),
            default: true,
            ..Response::default()
        }],
        ..Endpoint::default()
    }
}

#[actix_web::test]
async fn test_dynamic_stubs_crud_validation_and_cwe22_rejection() {
    let base = vec![base_endpoint("BaseGreet", "/greet", "hello-base")];
    let config = Config {
        server: ServerConfig {
            host: "127.0.0.1".to_string(),
            port: 0,
            workers: 1,
            max_journal_entries: 100,
            ..ServerConfig::default()
        },
        endpoints: base.clone(),
        ..Config::default()
    };
    let engine = Arc::new(RuleEngine::try_new(&base).unwrap());
    let swap = Arc::new(ArcSwap::from(engine));
    let state = web::Data::new(AppState::with_swap(config, swap));

    let app = test::init_service(
        App::new()
            .app_data(state)
            .configure(|cfg| configure_admin_routes(cfg, "/__molock", false))
            .default_service(web::to(request_handler)),
    )
    .await;

    // 1. Initial GET lists base endpoint
    let list0: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::get()
            .uri("/__molock/endpoints")
            .to_request(),
    )
    .await;
    assert_eq!(list0["total"], 1);
    assert_eq!(list0["base_count"], 1);
    assert_eq!(list0["dynamic_count"], 0);
    assert_eq!(list0["endpoints"][0]["source"], "base");

    // 2. POST creates dynamic stub overriding /greet
    let create_resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/__molock/endpoints")
            .set_json(json!({
                "name": "BaseGreet",
                "method": "GET",
                "path": "/greet",
                "responses": [{ "status": 200, "body": "hello-dynamic", "default": true }]
            }))
            .to_request(),
    )
    .await;
    assert_eq!(create_resp.status(), 201);
    let created_json: Value = test::read_body_json(create_resp).await;
    assert_eq!(created_json["created"], true);
    assert_eq!(created_json["source"], "dynamic");

    let live_greet =
        test::call_service(&app, test::TestRequest::get().uri("/greet").to_request()).await;
    assert_eq!(live_greet.status(), 200);
    assert_eq!(
        std::str::from_utf8(&test::read_body(live_greet).await).unwrap(),
        "hello-dynamic"
    );

    // Duplicate POST returns 409 Conflict
    let dup_resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/__molock/endpoints")
            .set_json(json!({
                "name": "BaseGreet",
                "method": "GET",
                "path": "/greet",
                "responses": [{ "status": 200, "body": "dup", "default": true }]
            }))
            .to_request(),
    )
    .await;
    assert_eq!(dup_resp.status(), 409);

    // 3. PUT creates (201) and replaces (200) a URL-encoded stub name
    let put_create = test::call_service(
        &app,
        test::TestRequest::put()
            .uri("/__molock/endpoints/dynamic%20stub")
            .set_json(json!({
                "name": "",
                "method": "GET",
                "path": "/dynamic",
                "responses": [{ "status": 201, "body": "v1", "default": true }]
            }))
            .to_request(),
    )
    .await;
    assert_eq!(put_create.status(), 201);

    let put_replace = test::call_service(
        &app,
        test::TestRequest::put()
            .uri("/__molock/endpoints/dynamic%20stub")
            .set_json(json!({
                "name": "dynamic stub",
                "method": "GET",
                "path": "/dynamic",
                "responses": [{ "status": 200, "body": "v2", "default": true }]
            }))
            .to_request(),
    )
    .await;
    assert_eq!(put_replace.status(), 200);
    let replace_json: Value = test::read_body_json(put_replace).await;
    assert_eq!(replace_json["created"], false);

    let dyn_live =
        test::call_service(&app, test::TestRequest::get().uri("/dynamic").to_request()).await;
    assert_eq!(dyn_live.status(), 200);
    assert_eq!(
        std::str::from_utf8(&test::read_body(dyn_live).await).unwrap(),
        "v2"
    );

    // 4. Reject invalid definitions and CWE-22 external file fields without altering active routes
    for bad_payload in [
        json!({
            "name": "BadStatus",
            "method": "GET",
            "path": "/bad",
            "responses": [{ "status": 999, "body": "x" }]
        }),
        json!({
            "name": "BadRegex",
            "method": "GET",
            "path": "/bad",
            "path_regex": "[",
            "responses": [{ "status": 200, "body": "x" }]
        }),
        json!({
            "name": "SchemaFile",
            "method": "POST",
            "path": "/bad",
            "schema_file": "/etc/passwd",
            "responses": [{ "status": 200, "body": "x" }]
        }),
        json!({
            "name": "BodyFile",
            "method": "GET",
            "path": "/bad",
            "responses": [{ "status": 200, "body_file": "/etc/passwd" }]
        }),
        json!({
            "name": "CallbackBodyFile",
            "method": "GET",
            "path": "/bad",
            "responses": [{
                "status": 200,
                "body": "ok",
                "callbacks": [{ "url": "https://example.com/cb", "body_file": "/etc/passwd" }]
            }]
        }),
    ] {
        let resp = test::call_service(
            &app,
            test::TestRequest::post()
                .uri("/__molock/endpoints")
                .set_json(bad_payload)
                .to_request(),
        )
        .await;
        assert_eq!(resp.status(), 400);
    }

    // Active dynamic route still serves v2 untouched
    let still_v2 =
        test::call_service(&app, test::TestRequest::get().uri("/dynamic").to_request()).await;
    assert_eq!(
        std::str::from_utf8(&test::read_body(still_v2).await).unwrap(),
        "v2"
    );

    // 5. DELETE removes dynamic override and restores base YAML route
    let del_override = test::call_service(
        &app,
        test::TestRequest::delete()
            .uri("/__molock/endpoints/BaseGreet")
            .to_request(),
    )
    .await;
    assert_eq!(del_override.status(), 200);
    let restored =
        test::call_service(&app, test::TestRequest::get().uri("/greet").to_request()).await;
    assert_eq!(
        std::str::from_utf8(&test::read_body(restored).await).unwrap(),
        "hello-base"
    );

    // Deleting missing or base-only endpoint returns 404
    let del_missing = test::call_service(
        &app,
        test::TestRequest::delete()
            .uri("/__molock/endpoints/BaseGreet")
            .to_request(),
    )
    .await;
    assert_eq!(del_missing.status(), 404);
}

#[tokio::test]
async fn test_dedicated_admin_port_stubs_and_hot_reload_survival() {
    let dir = tempdir().unwrap();
    let cfg_path = dir.path().join("molock.yaml");
    std::fs::write(
        &cfg_path,
        r#"
server:
  host: "127.0.0.1"
  port: 8080
  workers: 1
  admin_port: 9091
telemetry:
  enabled: false
endpoints:
  - name: "StatefulBase"
    method: GET
    path: "/count"
    stateful: true
    responses:
      - status: 200
        body: "base-{{request_count}}"
        default: true
"#,
    )
    .unwrap();

    let mut config = molock::config::ConfigLoader::from_file(&cfg_path).unwrap();
    config.server.port = 0;
    config.server.admin_port = Some(0);
    let engine = Arc::new(RuleEngine::try_new(&config.endpoints).unwrap());
    let swap = Arc::new(ArcSwap::from(engine));
    let proxy_swap = Arc::new(ArcSwap::from_pointee(config.proxy.clone()));
    let stub_store = Arc::new(DynamicStubStore::new(config.endpoints.clone()));

    let servers = run_servers_with_swaps_and_stubs(
        config,
        swap.clone(),
        proxy_swap.clone(),
        stub_store.clone(),
        None,
    )
    .await
    .unwrap();
    let mock_addr = servers.mock_addr;
    let admin_addr = servers.admin_addr.expect("dedicated admin port bound");
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(serve_until_shutdown(servers, async move {
        let _ = shutdown_rx.await;
    }));

    let client = reqwest::Client::new();
    // Hit stateful base route once -> base-1
    let c1 = client
        .get(format!("http://{mock_addr}/count"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(c1, "base-1");

    // Register dynamic stub on dedicated admin_port root /endpoints
    let create = client
        .post(format!("http://{admin_addr}/endpoints"))
        .json(&json!({
            "name": "LiveOverride",
            "method": "GET",
            "path": "/live",
            "responses": [{ "status": 200, "body": "from-admin-port", "default": true }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create.status(), 201);

    let live_body = client
        .get(format!("http://{mock_addr}/live"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(live_body, "from-admin-port");

    // Modify YAML on disk and trigger reload_rules_and_proxy_from_file_with_stubs
    std::fs::write(
        &cfg_path,
        r#"
server:
  host: "127.0.0.1"
  port: 8080
  workers: 1
  admin_port: 9091
telemetry:
  enabled: false
endpoints:
  - name: "StatefulBase"
    method: GET
    path: "/count"
    stateful: true
    responses:
      - status: 200
        body: "reloaded-{{request_count}}"
        default: true
"#,
    )
    .unwrap();
    let _ = reload_rules_and_proxy_from_file_with_stubs(
        &cfg_path,
        &swap,
        Some(&proxy_swap),
        Some(&stub_store),
    )
    .unwrap();

    // Dynamic stub survived hot reload AND StateManager counter continued at 2
    let live_after = client
        .get(format!("http://{mock_addr}/live"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(live_after, "from-admin-port");

    let c2 = client
        .get(format!("http://{mock_addr}/count"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(c2, "reloaded-2");

    // Delete dynamic stub via admin_port root /endpoints/{name}
    let del = client
        .delete(format!("http://{admin_addr}/endpoints/LiveOverride"))
        .send()
        .await
        .unwrap();
    assert_eq!(del.status(), 200);
    let after_del = client
        .get(format!("http://{mock_addr}/live"))
        .send()
        .await
        .unwrap();
    assert_eq!(after_del.status(), 404);

    let _ = shutdown_tx.send(());
    task.await.unwrap().unwrap();
}
