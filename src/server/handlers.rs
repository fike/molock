// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::rules::RuleError;
use crate::server::app::AppState;
use crate::server::openapi::{HealthResponse, MetricsResponse};
use crate::telemetry::metrics::{record_error, record_latency, record_request};
use actix_web::{http::header, web, HttpRequest, HttpResponse, Responder};
use std::time::Instant;
use tracing::{info, Instrument, Span};

/// Health check handler.
#[utoipa::path(
    get,
    path = "/__molock/health",
    responses(
        (status = 200, description = "Service is healthy", body = HealthResponse)
    )
)]
pub async fn health_handler() -> impl Responder {
    HttpResponse::Ok().json(HealthResponse {
        status: "healthy".to_string(),
    })
}

/// Metrics handler.
#[utoipa::path(
    get,
    path = "/__molock/metrics",
    responses(
        (status = 200, description = "Prometheus metrics", body = MetricsResponse)
    )
)]
pub async fn metrics_handler() -> impl Responder {
    HttpResponse::Ok()
        .insert_header((header::CONTENT_TYPE, "text/plain"))
        .body("# Metrics endpoint - use OpenTelemetry metrics instead")
}

#[allow(unused_variables)]
#[allow(clippy::future_not_send)]
pub async fn request_handler(
    req: HttpRequest,
    #[allow(unused_variables)] body: web::Bytes,
    data: web::Data<AppState>,
) -> impl Responder {
    let start_time = Instant::now();
    let span = Span::current();

    let request_id = uuid::Uuid::new_v4().to_string();
    span.record("request.id", &request_id);

    info!(
        method = %req.method(),
        path = %req.uri().path(),
        request_id = %request_id,
        "Processing request"
    );

    let method = req.method().to_string();
    let result = process_request(req, body, data, &request_id)
        .instrument(span.clone())
        .await;

    match result {
        Ok((response, route_label)) => {
            let latency = start_time.elapsed().as_secs_f64() * 1000.0;
            let status = response.status().as_u16();

            span.record("http.route", route_label.as_str());
            record_request(&method, &route_label, status);
            record_latency(&method, &route_label, latency);

            info!(
                request_id = %request_id,
                route = %route_label,
                status = status,
                latency_ms = latency,
                "Request completed"
            );
            response
        }
        Err((e, route_label)) => {
            let latency = start_time.elapsed().as_secs_f64() * 1000.0;

            span.record("http.route", route_label.as_str());
            record_request(&method, &route_label, 500);
            record_latency(&method, &route_label, latency);
            record_error(&method, &route_label, "internal_error");

            tracing::error!(
                request_id = %request_id,
                route = %route_label,
                error = %e,
                latency_ms = latency,
                "Request processing failed"
            );
            HttpResponse::InternalServerError().json(serde_json::json!({
                "error": "Internal server error",
                "request_id": request_id
            }))
        }
    }
}

/// Processes an incoming HTTP request and executes matching rules.
///
/// Returns `(HttpResponse, route_label)` on completion, or `(anyhow::Error, route_label)` on
/// internal execution failures so telemetry uses bounded route labels instead of raw URIs.
#[allow(clippy::future_not_send)]
async fn process_request(
    req: HttpRequest,
    body: web::Bytes,
    data: web::Data<AppState>,
    request_id: &str,
) -> Result<(HttpResponse, String), (anyhow::Error, String)> {
    let method = req.method().to_string();
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    let headers = req
        .headers()
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();

    let client_ip = req
        .connection_info()
        .realip_remote_addr()
        .unwrap_or("unknown")
        .to_string();

    let active_engine = data.rule_engine.load();
    let response = match active_engine
        .execute_bytes(&method, &path, &query, &headers, &body, &client_ip)
        .await
    {
        Ok(resp) => resp,
        Err(RuleError::RouteNotFound { method: m, path: p }) => {
            let resp = HttpResponse::NotFound().json(serde_json::json!({
                "error": "Route not found",
                "method": m,
                "path": p,
                "request_id": request_id
            }));
            return Ok((resp, "unmatched".to_string()));
        }
        Err(RuleError::InvalidJsonBody { route, details }) => {
            let resp = HttpResponse::BadRequest().json(serde_json::json!({
                "error": "Invalid JSON body",
                "details": details,
                "request_id": request_id
            }));
            return Ok((resp, route));
        }
        Err(RuleError::SchemaValidationFailed {
            endpoint,
            route,
            details,
        }) => {
            let resp = HttpResponse::BadRequest().json(serde_json::json!({
                "error": "Schema validation failed",
                "endpoint": endpoint,
                "details": details,
                "request_id": request_id
            }));
            return Ok((resp, route));
        }
        Err(RuleError::Execution { route, source }) => return Err((source, route)),
    };

    let status_code = actix_web::http::StatusCode::from_u16(response.status)
        .map_err(|e| (anyhow::Error::from(e), response.matched_route.clone()))?;
    let mut builder = HttpResponse::build(status_code);

    for (k, v) in response.headers {
        builder.insert_header((k, v));
    }

    let http_resp = if let Some(raw) = response.raw_body {
        builder.body(raw)
    } else if let Some(text) = response.body {
        builder.body(text)
    } else {
        builder.finish()
    };

    Ok((http_resp, response.matched_route))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::rules::RuleEngine;
    use actix_web::test;
    use std::sync::Arc;

    #[actix_web::test]
    async fn test_health_handler() {
        let resp = health_handler()
            .await
            .respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(resp.status(), 200);
    }

    #[actix_web::test]
    async fn test_metrics_handler() {
        let resp = metrics_handler()
            .await
            .respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(resp.status(), 200);
        assert_eq!(resp.headers().get("content-type").unwrap(), "text/plain");
    }

    #[actix_web::test]
    async fn test_request_handler_binary_payload_allowed_on_matched_route() {
        use crate::config::types::{Endpoint, Response};

        let mut config = Config {
            endpoints: vec![Endpoint {
                name: "BinaryUpload".to_string(),
                method: "POST".to_string(),
                path: "/upload".to_string(),
                responses: vec![Response {
                    status: 202,
                    body: Some(r#"{"accepted":true}"#.to_string()),
                    default: true,
                    ..Response::default()
                }],
                ..Endpoint::default()
            }],
            ..Config::default()
        };
        config.server.max_request_size = 1024 * 1024;
        let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
        let app_state = web::Data::new(AppState::new(config, rule_engine));

        let raw_binary = vec![0, 159, 146, 150, 255];
        let req = test::TestRequest::post().uri("/upload").to_http_request();
        let body = web::Bytes::from(raw_binary);

        let resp = request_handler(req, body, app_state).await;
        let resp = resp.respond_to(&test::TestRequest::default().to_http_request());

        assert_eq!(resp.status(), 202);
    }

    #[actix_web::test]
    async fn test_request_handler_success() {
        use crate::config::types::{Endpoint, Response};
        use std::collections::HashMap;

        let config = Config {
            endpoints: vec![Endpoint {
                name: "Health".to_string(),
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
                    status: 200,
                    delay: None,
                    body: Some(r#"{"status":"ok"}"#.to_string()),
                    headers: HashMap::new(),
                    condition: None,
                    probability: None,
                    default: true,
                    ..Response::default()
                }],
            }],
            ..Config::default()
        };
        let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
        let app_state = web::Data::new(AppState::new(config, rule_engine));

        let req = test::TestRequest::get().uri("/health").to_http_request();
        let body = web::Bytes::new();

        let resp = request_handler(req, body, app_state).await;
        let resp = resp.respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(resp.status(), 200);
    }

    #[actix_web::test]
    async fn test_request_handler_not_found() {
        let config = Config::default();
        let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
        let app_state = web::Data::new(AppState::new(config, rule_engine));

        let req = test::TestRequest::get().uri("/missing").to_http_request();
        let body = web::Bytes::new();

        let resp = request_handler(req, body, app_state).await;
        let resp = resp.respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(resp.status(), 404);
    }

    #[actix_web::test]
    async fn test_request_handler_schema_validation_bad_request() {
        use crate::config::types::{Endpoint, Response};
        use std::collections::HashMap;

        let config = Config {
            endpoints: vec![Endpoint {
                name: "ValidateUser".to_string(),
                method: "POST".to_string(),
                path: "/users".to_string(),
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
                    body: Some("created".to_string()),
                    headers: HashMap::new(),
                    condition: None,
                    probability: None,
                    default: true,
                    ..Response::default()
                }],
            }],
            ..Config::default()
        };
        let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
        let app_state = web::Data::new(AppState::new(config, rule_engine));

        let req_bad_json = test::TestRequest::post().uri("/users").to_http_request();
        let resp = request_handler(
            req_bad_json,
            web::Bytes::from_static(b"{bad"),
            app_state.clone(),
        )
        .await
        .respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(resp.status(), 400);

        let req_bad_schema = test::TestRequest::post().uri("/users").to_http_request();
        let resp = request_handler(
            req_bad_schema,
            web::Bytes::from_static(br#"{"id":"abc"}"#),
            app_state,
        )
        .await
        .respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(resp.status(), 400);
    }

    #[actix_web::test]
    async fn test_request_handler_rule_error() {
        use crate::config::types::{Endpoint, Response};
        use std::collections::HashMap;

        let config = Config {
            endpoints: vec![Endpoint {
                name: "NoFallback".to_string(),
                method: "GET".to_string(),
                path: "/error".to_string(),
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
                    body: Some("OK".to_string()),
                    headers: HashMap::new(),
                    condition: Some("request_count > 5".to_string()),
                    probability: None,
                    default: false,
                    ..Response::default()
                }],
            }],
            ..Config::default()
        };
        let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
        let app_state = web::Data::new(AppState::new(config, rule_engine));

        let req = test::TestRequest::get().uri("/error").to_http_request();
        let body = web::Bytes::new();

        let resp = request_handler(req, body, app_state).await;
        let resp = resp.respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(resp.status(), 500);
    }
}
