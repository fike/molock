// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use actix_web::{test, web, App};
use molock::config::types::{Config, Endpoint, Response, ServerConfig};
use molock::rules::RuleEngine;
use molock::server::app::{configure_admin_routes, AppState};
use molock::server::handlers::request_handler;
use molock::server::openapi::build_openapi_spec;
use serde_json::Value;
use std::sync::Arc;

fn build_app_state(endpoints: &[Endpoint], seed: Option<u64>) -> web::Data<AppState> {
    let config = Config {
        server: ServerConfig {
            host: "127.0.0.1".to_string(),
            port: 0,
            workers: 1,
            max_journal_entries: 100,
            ..ServerConfig::default()
        },
        endpoints: endpoints.to_vec(),
        ..Config::default()
    };
    let engine = Arc::new(RuleEngine::try_new_with_seed(&config.endpoints, seed).unwrap());
    let rule_engine = Arc::new(arc_swap::ArcSwap::from(engine));
    web::Data::new(AppState::with_swap(config, rule_engine))
}

#[actix_web::test]
async fn test_session_isolation_end_to_end_and_admin_validation() {
    let endpoints = vec![Endpoint {
        name: "Retry".to_string(),
        method: "GET".to_string(),
        path: "/retry".to_string(),
        stateful: true,
        responses: vec![Response {
            status: 200,
            body: Some("{{request_count}}".to_string()),
            default: true,
            ..Response::default()
        }],
        ..Endpoint::default()
    }];
    let state = build_app_state(&endpoints, None);
    let prefix = state.config.server.admin_prefix.clone();

    let app = test::init_service(
        App::new()
            .app_data(state)
            .configure(|cfg| configure_admin_routes(cfg, &prefix, false))
            .default_service(web::to(request_handler)),
    )
    .await;

    // Session alpha: hit twice (1, 2); session beta: hit once (1); unscoped: hit once (1)
    for (sess, expected) in [
        (Some("alpha"), "1"),
        (Some("alpha"), "2"),
        (Some("beta"), "1"),
        (None, "1"),
    ] {
        let mut req = test::TestRequest::get().uri("/retry");
        if let Some(s) = sess {
            req = req.insert_header(("X-Molock-Session", s));
        }
        let resp = test::call_service(&app, req.to_request()).await;
        assert_eq!(resp.status(), 200);
        let body = test::read_body(resp).await;
        assert_eq!(std::str::from_utf8(&body).unwrap(), expected);
    }

    // Query journal scoped by header and by query param
    let alpha_list: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::get()
            .uri("/__molock/requests")
            .insert_header(("X-Molock-Session", "alpha"))
            .to_request(),
    )
    .await;
    assert_eq!(alpha_list["total"], 2);
    assert!(alpha_list["requests"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["session"] == "alpha"));

    let beta_list: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::get()
            .uri("/__molock/requests?session=beta")
            .to_request(),
    )
    .await;
    assert_eq!(beta_list["total"], 1);
    assert_eq!(beta_list["requests"][0]["session"], "beta");

    // Verify failure diff only includes entries for the requested session
    let verify_fail = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/__molock/requests/verify")
            .set_json(serde_json::json!({
                "session": "beta",
                "exact": 5
            }))
            .to_request(),
    )
    .await;
    assert_eq!(verify_fail.status(), 409);
    let fail_json: Value = test::read_body_json(verify_fail).await;
    assert_eq!(fail_json["matched_count"], 1);
    assert_eq!(fail_json["recent_requests"].as_array().unwrap().len(), 1);
    assert_eq!(fail_json["recent_requests"][0]["session"], "beta");

    // Invalid X-Molock-Session on admin routes returns 400 without clearing any session
    let bad_clear = test::call_service(
        &app,
        test::TestRequest::delete()
            .uri("/__molock/requests")
            .insert_header(("X-Molock-Session", "bad/session"))
            .to_request(),
    )
    .await;
    assert_eq!(bad_clear.status(), 400);

    let bad_reset = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/__molock/state/reset")
            .insert_header(("X-Molock-Session", "bad/session"))
            .set_json(serde_json::json!({}))
            .to_request(),
    )
    .await;
    assert_eq!(bad_reset.status(), 400);

    // Session-scoped state reset clears alpha only
    let reset_alpha: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/__molock/state/reset")
            .insert_header(("X-Molock-Session", "alpha"))
            .set_json(serde_json::json!({}))
            .to_request(),
    )
    .await;
    assert_eq!(reset_alpha["cleared_keys"], 1);

    let alpha_after_reset = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/retry")
            .insert_header(("X-Molock-Session", "alpha"))
            .to_request(),
    )
    .await;
    assert_eq!(
        std::str::from_utf8(&test::read_body(alpha_after_reset).await).unwrap(),
        "1"
    );

    let beta_still_incrementing = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/retry")
            .insert_header(("X-Molock-Session", "beta"))
            .to_request(),
    )
    .await;
    assert_eq!(
        std::str::from_utf8(&test::read_body(beta_still_incrementing).await).unwrap(),
        "2"
    );

    // Session-scoped journal clear leaves beta intact
    let clear_alpha: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::delete()
            .uri("/__molock/requests?session=alpha")
            .to_request(),
    )
    .await;
    assert_eq!(clear_alpha["cleared"], 3);

    let beta_after_clear: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::get()
            .uri("/__molock/requests?session=beta")
            .to_request(),
    )
    .await;
    assert_eq!(beta_after_clear["total"], 2);

    // Headerless DELETE clears remaining entries globally (backward compatible)
    let clear_all: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::delete()
            .uri("/__molock/requests")
            .to_request(),
    )
    .await;
    assert_eq!(clear_all["cleared"], 3);

    // Headerless state reset clears remaining counters globally
    let reset_all: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/__molock/state/reset")
            .set_json(serde_json::json!({}))
            .to_request(),
    )
    .await;
    assert_eq!(reset_all["cleared_keys"], 3);
}

#[actix_web::test]
async fn test_seeded_apps_produce_identical_status_and_template_sequences() {
    let endpoints = vec![Endpoint {
        name: "Chaos".to_string(),
        method: "GET".to_string(),
        path: "/chaos".to_string(),
        responses: vec![
            Response {
                status: 503,
                probability: Some(0.4),
                body: Some("err-{{random_int(1, 100000)}}-{{random_string(16)}}".to_string()),
                ..Response::default()
            },
            Response {
                status: 200,
                default: true,
                body: Some("ok-{{random_int(1, 100000)}}-{{random_string(16)}}".to_string()),
                ..Response::default()
            },
        ],
        ..Endpoint::default()
    }];

    let app_a = test::init_service(
        App::new()
            .app_data(build_app_state(&endpoints, Some(42)))
            .default_service(web::to(request_handler)),
    )
    .await;
    let app_b = test::init_service(
        App::new()
            .app_data(build_app_state(&endpoints, Some(42)))
            .default_service(web::to(request_handler)),
    )
    .await;

    let mut seq_a = Vec::new();
    let mut seq_b = Vec::new();
    for _ in 0..10 {
        let ra =
            test::call_service(&app_a, test::TestRequest::get().uri("/chaos").to_request()).await;
        let sa = ra.status().as_u16();
        let ba = String::from_utf8(test::read_body(ra).await.to_vec()).unwrap();
        seq_a.push((sa, ba));

        let rb =
            test::call_service(&app_b, test::TestRequest::get().uri("/chaos").to_request()).await;
        let sb = rb.status().as_u16();
        let bb = String::from_utf8(test::read_body(rb).await.to_vec()).unwrap();
        seq_b.push((sb, bb));
    }
    assert_eq!(seq_a, seq_b);
}

#[core::prelude::v1::test]
fn test_openapi_spec_documents_session_header_and_schema_fields() {
    let spec = build_openapi_spec("/__molock", false);
    let json = serde_json::to_value(&spec).unwrap();

    let get_params = json["paths"]["/__molock/requests"]["get"]["parameters"]
        .as_array()
        .unwrap();
    assert!(get_params.iter().any(|p| p["name"] == "X-Molock-Session"));
    assert!(get_params.iter().any(|p| p["name"] == "session"));

    let delete_params = json["paths"]["/__molock/requests"]["delete"]["parameters"]
        .as_array()
        .unwrap();
    assert!(delete_params
        .iter()
        .any(|p| p["name"] == "X-Molock-Session"));
    assert!(delete_params.iter().any(|p| p["name"] == "session"));

    let schemas = &json["components"]["schemas"];
    assert!(schemas["JournalEntry"]["properties"]["session"].is_object());
    assert!(schemas["VerifyRequest"]["properties"]["session"].is_object());
    assert!(schemas["StateResetRequest"]["properties"]["session"].is_object());
}
