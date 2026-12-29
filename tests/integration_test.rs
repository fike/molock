// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use actix_web::{test, web, App};
use arc_swap::ArcSwap;
use molock::config::types::ServerConfig;
use molock::config::{Config, ConfigLoader, Endpoint, Response, TelemetryConfig};
use molock::rules::RuleEngine;
use molock::server::app::{configure_mock_app, AppState};
use molock::server::journal::VerifyResponse;
use molock::server::openapi::JournalListResponse;
use molock::telemetry::attributes;
use molock::telemetry::tracer::tracing_middleware;
use molock::telemetry::{init_telemetry, shutdown_telemetry};
use std::collections::HashMap;
use std::sync::Arc;

#[actix_web::test]
async fn test_mock_app_routes_journal_and_state_lifecycle() {
    let config = ConfigLoader::from_file("config/molock-config.yaml")
        .expect("default example config should load and validate");
    let rule_engine = Arc::new(RuleEngine::try_new(&config.endpoints).unwrap());
    let rule_engine_swap = Arc::new(ArcSwap::from(rule_engine));
    let app_state = web::Data::new(AppState::with_swap(config.clone(), rule_engine_swap));

    let app = test::init_service(App::new().wrap(tracing_middleware()).configure(|cfg| {
        configure_mock_app(
            cfg,
            app_state.clone(),
            &config.server.admin_prefix,
            config.server.max_request_size,
        );
    }))
    .await;

    // 1. Admin health & OpenAPI endpoints
    let health_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/__molock/health")
            .to_request(),
    )
    .await;
    assert_eq!(health_resp.status(), 200);
    let health_json: serde_json::Value = test::read_body_json(health_resp).await;
    assert_eq!(health_json["status"], "healthy");

    let openapi_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/__molock/api-docs/openapi.json")
            .to_request(),
    )
    .await;
    assert_eq!(openapi_resp.status(), 200);
    let openapi_json: serde_json::Value = test::read_body_json(openapi_resp).await;
    assert_eq!(openapi_json["info"]["title"], "Molock API");
    assert!(openapi_json["paths"]["/__molock/health"].is_object());

    // 2. Mock endpoints from config/molock-config.yaml (/health, /secure, /retry)
    let mock_health =
        test::call_service(&app, test::TestRequest::get().uri("/health").to_request()).await;
    assert_eq!(mock_health.status(), 200);
    assert!(mock_health.headers().get("x-request-id").is_some());
    let mock_health_json: serde_json::Value = test::read_body_json(mock_health).await;
    assert_eq!(mock_health_json["status"], "healthy");
    assert!(mock_health_json["timestamp"].is_string());

    let unauth_resp =
        test::call_service(&app, test::TestRequest::get().uri("/secure").to_request()).await;
    assert_eq!(unauth_resp.status(), 401);

    let auth_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/secure")
            .insert_header(("Authorization", "Bearer valid-token"))
            .to_request(),
    )
    .await;
    assert_eq!(auth_resp.status(), 200);

    // 3. Stateful endpoint + /__molock/state/reset
    for expected_status in [503u16, 503u16, 200u16] {
        let retry_resp =
            test::call_service(&app, test::TestRequest::get().uri("/retry").to_request()).await;
        assert_eq!(retry_resp.status(), expected_status);
    }

    let reset_resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/__molock/state/reset")
            .to_request(),
    )
    .await;
    assert_eq!(reset_resp.status(), 200);

    let after_reset =
        test::call_service(&app, test::TestRequest::get().uri("/retry").to_request()).await;
    assert_eq!(after_reset.status(), 503);

    // 4. Request journal query, verification, and clear
    let list_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/__molock/requests?endpoint=Authentication+Required")
            .to_request(),
    )
    .await;
    assert_eq!(list_resp.status(), 200);
    let journal_list: JournalListResponse = test::read_body_json(list_resp).await;
    assert_eq!(journal_list.total, 2);

    let verify_ok_resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/__molock/requests/verify")
            .set_json(serde_json::json!({
                "method": "GET",
                "path": "/health",
                "matched": true,
                "exact": 1
            }))
            .to_request(),
    )
    .await;
    assert_eq!(verify_ok_resp.status(), 200);
    let verify_ok: VerifyResponse = test::read_body_json(verify_ok_resp).await;
    assert!(verify_ok.verified);
    assert_eq!(verify_ok.matched_count, 1);

    let verify_fail_resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/__molock/requests/verify")
            .set_json(serde_json::json!({
                "method": "GET",
                "path": "/health",
                "exact": 2
            }))
            .to_request(),
    )
    .await;
    assert_eq!(verify_fail_resp.status(), 409);

    let clear_resp = test::call_service(
        &app,
        test::TestRequest::delete()
            .uri("/__molock/requests")
            .to_request(),
    )
    .await;
    assert_eq!(clear_resp.status(), 200);
    let clear_json: serde_json::Value = test::read_body_json(clear_resp).await;
    assert_eq!(clear_json["cleared"], 7);
}

#[tokio::test]
async fn test_telemetry_attributes_and_init_shutdown_lifecycle() {
    assert_eq!(attributes::http::METHOD, "http.method");
    assert_eq!(attributes::http::ROUTE, "http.route");
    assert_eq!(attributes::http::TARGET, "http.target");
    assert_eq!(
        attributes::http::RESPONSE_STATUS_CODE,
        "http.response.status_code"
    );
    assert_eq!(attributes::error::TYPE, "error.type");
    assert_eq!(attributes::molock::FAULT_TYPE, "molock.fault.type");
    assert_eq!(
        attributes::molock::SSE_EVENT_COUNT,
        "molock.sse.event_count"
    );
    assert_eq!(
        attributes::molock::CALLBACK_STATUS,
        "molock.callback.status"
    );

    #[cfg(feature = "otel")]
    {
        let method = attributes::kv::http_method("GET");
        let route = attributes::kv::http_route("/users/:id");
        let target = attributes::kv::http_target("/users/42");
        let status = attributes::kv::http_response_status_code(200);
        let err_type = attributes::kv::error_type("validation_error");
        let fault = attributes::kv::fault_type("truncated_body");
        let cb_status = attributes::kv::callback_status("success");

        assert_eq!(method.key.as_str(), "http.method");
        assert_eq!(route.value.to_string(), "/users/:id");
        assert_eq!(target.value.to_string(), "/users/42");
        assert_eq!(status.value.to_string(), "200");
        assert_eq!(err_type.value.to_string(), "validation_error");
        assert_eq!(fault.value.to_string(), "truncated_body");
        assert_eq!(cb_status.value.to_string(), "success");
    }

    let telemetry_cfg = TelemetryConfig {
        enabled: false,
        ..TelemetryConfig::default()
    };
    init_telemetry(&telemetry_cfg)
        .await
        .expect("init_telemetry with telemetry disabled should succeed");

    // Repeated shutdown calls must remain safe and idempotent
    shutdown_telemetry();
    shutdown_telemetry();
}

#[actix_web::test]
async fn test_unmatched_route_returns_404_and_records_journal() {
    let config = Config {
        server: ServerConfig {
            host: "127.0.0.1".to_string(),
            port: 8080,
            workers: 1,
            max_request_size: 1024 * 1024,
            ..ServerConfig::default()
        },
        endpoints: vec![Endpoint {
            name: "Echo".to_string(),
            method: "POST".to_string(),
            path: "/echo".to_string(),
            responses: vec![Response {
                status: 200,
                body: Some("{{request_body}}".to_string()),
                headers: HashMap::new(),
                default: true,
                ..Response::default()
            }],
            ..Endpoint::default()
        }],
        ..Config::default()
    };

    let rule_engine = Arc::new(RuleEngine::try_new(&config.endpoints).unwrap());
    let rule_engine_swap = Arc::new(ArcSwap::from(rule_engine));
    let app_state = web::Data::new(AppState::with_swap(config, rule_engine_swap));

    let app = test::init_service(App::new().wrap(tracing_middleware()).configure(|cfg| {
        configure_mock_app(cfg, app_state.clone(), "/__molock", 1024 * 1024);
    }))
    .await;

    let not_found_resp = test::call_service(
        &app,
        test::TestRequest::get().uri("/does-not-exist").to_request(),
    )
    .await;
    assert_eq!(not_found_resp.status(), 404);

    let list_resp = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/__molock/requests?matched=false")
            .to_request(),
    )
    .await;
    assert_eq!(list_resp.status(), 200);
    let journal: JournalListResponse = test::read_body_json(list_resp).await;
    assert_eq!(journal.total, 1);
    assert_eq!(journal.requests[0].path, "/does-not-exist");
    assert_eq!(journal.requests[0].status, 404);
    assert!(!journal.requests[0].matched);
}
