// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::config::Config;
use crate::rules::RuleEngine;
use crate::server::callback::CallbackDispatcher;
use crate::server::journal::RequestJournal;
use crate::server::openapi::ApiDoc;
use crate::server::proxy::{ProxyEngine, TrafficRecorder};
use crate::telemetry::tracer::tracing_middleware;
use actix_web::dev::Server;
use actix_web::http::header;
use actix_web::web;
use actix_web::App;
use actix_web::HttpResponse;
use actix_web::HttpServer;
use actix_web::Responder;
use arc_swap::ArcSwap;
use std::sync::Arc;
use tracing::info;
use utoipa::OpenApi;
use utoipa_swagger_ui::SwaggerUi;

/// Normalizes `admin_prefix` so it has a single leading `/` and no trailing `/`.
#[must_use]
pub fn normalize_admin_prefix(prefix: &str) -> String {
    let trimmed = prefix.trim_end_matches('/');
    if trimmed.is_empty() {
        "/__molock".to_string()
    } else if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    }
}

/// Registers internal health, metrics, `OpenAPI`, and Swagger UI routes under `prefix`
/// (and optionally at root `/` when running on a dedicated `admin_port`).
pub fn configure_admin_routes(cfg: &mut web::ServiceConfig, prefix: &str, include_root: bool) {
    let prefix = normalize_admin_prefix(prefix);
    let openapi_path = format!("{prefix}/api-docs/openapi.json");
    let swagger_path = format!("{prefix}/swagger-ui/{{_:.*}}");

    cfg.service(web::resource(format!("{prefix}/health")).to(crate::server::health_handler))
        .service(web::resource(format!("{prefix}/metrics")).to(crate::server::metrics_handler))
        .service(
            web::resource(format!("{prefix}/requests"))
                .route(web::get().to(crate::server::list_requests_handler))
                .route(web::delete().to(crate::server::clear_requests_handler)),
        )
        .service(
            web::resource(format!("{prefix}/requests/verify"))
                .route(web::post().to(crate::server::verify_requests_handler)),
        )
        .service(
            web::resource(format!("{prefix}/state/reset"))
                .route(web::post().to(crate::server::reset_state_handler)),
        )
        .service(web::resource(openapi_path.clone()).to(openapi_json_handler))
        .service(SwaggerUi::new(swagger_path).url(openapi_path, ApiDoc::openapi()));

    if include_root {
        cfg.service(web::resource("/health").to(crate::server::health_handler))
            .service(web::resource("/metrics").to(crate::server::metrics_handler))
            .service(
                web::resource("/requests")
                    .route(web::get().to(crate::server::list_requests_handler))
                    .route(web::delete().to(crate::server::clear_requests_handler)),
            )
            .service(
                web::resource("/requests/verify")
                    .route(web::post().to(crate::server::verify_requests_handler)),
            )
            .service(
                web::resource("/state/reset")
                    .route(web::post().to(crate::server::reset_state_handler)),
            )
            .service(web::resource("/api-docs/openapi.json").to(openapi_json_handler))
            .service(
                SwaggerUi::new("/swagger-ui/{_:.*}")
                    .url("/api-docs/openapi.json", ApiDoc::openapi()),
            );
    }
}

/// Configures an Actix service with namespaced admin routes and the catch-all mock handler.
pub fn configure_mock_app(
    cfg: &mut web::ServiceConfig,
    app_state: web::Data<AppState>,
    admin_prefix: &str,
    max_request_size: usize,
) {
    cfg.app_data(app_state)
        .app_data(web::JsonConfig::default().limit(max_request_size))
        .app_data(web::PayloadConfig::default().limit(max_request_size));
    configure_admin_routes(cfg, admin_prefix, false);
    cfg.default_service(web::to(crate::server::request_handler));
}

/// Binds a dedicated admin HTTP server on `listener` serving internal health, metrics,
/// request journal/verification, state reset, and `OpenAPI` routes.
///
/// # Errors
///
/// Returns an error if the Actix `HttpServer` fails to attach to `listener`.
pub fn bind_admin_server(
    listener: std::net::TcpListener,
    admin_prefix: &str,
) -> anyhow::Result<Server> {
    let default_config = Config::default();
    let default_engine = Arc::new(RuleEngine::new(&[]));
    let default_state = web::Data::new(AppState::new(default_config, default_engine));
    bind_admin_server_with_state(listener, admin_prefix, default_state)
}

/// Binds a dedicated admin HTTP server sharing `app_state` with the mock workers.
///
/// # Errors
///
/// Returns an error if the Actix `HttpServer` fails to attach to `listener`.
pub fn bind_admin_server_with_state(
    listener: std::net::TcpListener,
    admin_prefix: &str,
    app_state: web::Data<AppState>,
) -> anyhow::Result<Server> {
    let prefix = normalize_admin_prefix(admin_prefix);
    let server = HttpServer::new(move || {
        let p = prefix.clone();
        App::new()
            .app_data(app_state.clone())
            .configure(move |cfg| configure_admin_routes(cfg, &p, true))
    })
    .workers(1)
    .listen(listener)?
    .run();

    Ok(server)
}

/// Runs the Molock HTTP server with a static `RuleEngine`.
///
/// # Errors
///
/// Returns an error if the server fails to bind to the specified address or if worker startup fails.
pub async fn run_server(config: Config, rule_engine: Arc<RuleEngine>) -> anyhow::Result<Server> {
    let rule_engine_swap = Arc::new(ArcSwap::from(rule_engine));
    run_server_with_swap(config, rule_engine_swap).await
}

/// Runs the Molock HTTP server backed by a hot-reloadable `ArcSwap<RuleEngine>`.
///
/// # Errors
///
/// Returns an error if the server fails to bind to the specified address or if worker startup fails.
pub async fn run_server_with_swap(
    config: Config,
    rule_engine: Arc<ArcSwap<RuleEngine>>,
) -> anyhow::Result<Server> {
    run_server_with_recorder(config, rule_engine, None).await
}

/// Runs the Molock HTTP server with hot-reload support and an optional traffic recorder.
///
/// # Errors
///
/// Returns an error if the server fails to bind to the specified address or if worker startup fails.
pub async fn run_server_with_recorder(
    config: Config,
    rule_engine: Arc<ArcSwap<RuleEngine>>,
    recorder: Option<Arc<TrafficRecorder>>,
) -> anyhow::Result<Server> {
    let server_config = config.server.clone();
    let addr = format!("{}:{}", server_config.host, server_config.port);
    let admin_prefix = normalize_admin_prefix(&server_config.admin_prefix);

    info!("Starting server on {addr}");
    info!("Server workers: {}", server_config.workers);
    info!("Max request size: {} bytes", server_config.max_request_size);
    info!("Admin endpoints prefix: {admin_prefix}");

    let shared_state =
        web::Data::new(AppState::with_swap(config.clone(), rule_engine).with_recorder(recorder));

    if let Some(admin_port) = server_config.admin_port {
        let admin_addr = format!("{}:{admin_port}", server_config.host);
        info!("Starting dedicated admin server on {admin_addr}");
        let listener = std::net::TcpListener::bind(&admin_addr)?;
        let admin_server =
            bind_admin_server_with_state(listener, &admin_prefix, shared_state.clone())?;
        tokio::spawn(async move {
            if let Err(e) = admin_server.await {
                tracing::error!("Dedicated admin server exited with error: {e}");
            }
        });
    }

    let server = HttpServer::new(move || {
        let app_state = shared_state.clone();
        let prefix = admin_prefix.clone();
        let max_size = config.server.max_request_size;

        App::new()
            .wrap(tracing_middleware())
            .configure(move |cfg| configure_mock_app(cfg, app_state, &prefix, max_size))
    })
    .workers(server_config.workers)
    .bind(addr)?
    .run();

    Ok(server)
}

async fn openapi_json_handler() -> impl Responder {
    let openapi = ApiDoc::openapi();
    let json = serde_json::to_string(&openapi).unwrap();
    HttpResponse::Ok()
        .insert_header(header::ContentType::json())
        .body(json)
}

#[derive(Clone)]
pub struct AppState {
    pub config: Config,
    pub rule_engine: Arc<ArcSwap<RuleEngine>>,
    pub journal: Arc<RequestJournal>,
    pub proxy_engine: Arc<ProxyEngine>,
    pub recorder: Option<Arc<TrafficRecorder>>,
    pub callback_dispatcher: Arc<CallbackDispatcher>,
}

impl AppState {
    /// Creates an `AppState` wrapping a single `RuleEngine` snapshot.
    #[must_use]
    pub fn new(config: Config, rule_engine: Arc<RuleEngine>) -> Self {
        Self::with_swap(config, Arc::new(ArcSwap::from(rule_engine)))
    }

    /// Creates an `AppState` backed by a shared `ArcSwap<RuleEngine>`.
    #[must_use]
    pub fn with_swap(config: Config, rule_engine: Arc<ArcSwap<RuleEngine>>) -> Self {
        let journal = Arc::new(RequestJournal::new(config.server.max_journal_entries));
        Self {
            config,
            rule_engine,
            journal,
            proxy_engine: Arc::new(ProxyEngine::new()),
            recorder: None,
            callback_dispatcher: Arc::new(CallbackDispatcher::new()),
        }
    }

    /// Creates an `AppState` backed by an explicit `ArcSwap<RuleEngine>` and [`RequestJournal`].
    #[must_use]
    pub fn with_swap_and_journal(
        config: Config,
        rule_engine: Arc<ArcSwap<RuleEngine>>,
        journal: Arc<RequestJournal>,
    ) -> Self {
        Self {
            config,
            rule_engine,
            journal,
            proxy_engine: Arc::new(ProxyEngine::new()),
            recorder: None,
            callback_dispatcher: Arc::new(CallbackDispatcher::new()),
        }
    }

    /// Attaches an optional [`TrafficRecorder`] for recording proxied HTTP exchanges.
    #[must_use]
    pub fn with_recorder(mut self, recorder: Option<Arc<TrafficRecorder>>) -> Self {
        self.recorder = recorder;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::types::{Endpoint, Response};
    use std::collections::HashMap;

    #[test]
    fn test_app_state() {
        let config = Config {
            endpoints: vec![Endpoint {
                name: "Test".to_string(),
                method: "GET".to_string(),
                path: "/test".to_string(),
                stateful: false,
                state_key: None,
                responses: vec![Response {
                    status: 200,
                    delay: None,
                    body: Some("OK".to_string()),
                    headers: HashMap::new(),
                    condition: None,
                    probability: None,
                    default: false,
                    ..Response::default()
                }],
                schema: None,
                schema_file: None,
                path_regex: None,
                headers_regex: None,
                query_regex: None,
                proxy: None,
            }],
            ..Config::default()
        };

        let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
        let app_state = AppState::new(config, rule_engine);

        assert_eq!(app_state.config.endpoints.len(), 1);
        assert_eq!(app_state.config.endpoints[0].name, "Test");
    }

    #[actix_web::test]
    async fn test_openapi_json_handler() {
        let resp = openapi_json_handler()
            .await
            .respond_to(&actix_web::test::TestRequest::default().to_http_request());
        assert_eq!(resp.status(), 200);
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/json"
        );
    }
}
