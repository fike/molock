// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::config::{Config, ProxyConfig};
use crate::rules::{DynamicStubStore, RuleEngine};
use crate::server::callback::CallbackDispatcher;
use crate::server::cors::CorsMiddleware;
use crate::server::journal::RequestJournal;
use crate::server::openapi::build_openapi_spec;
use crate::server::proxy::{ProxyEngine, TrafficRecorder};
use crate::telemetry::tracer::tracing_middleware;
use actix_web::dev::Server;
use actix_web::http::header;
use actix_web::web;
use actix_web::App;
use actix_web::HttpRequest;
use actix_web::HttpResponse;
use actix_web::HttpServer;
use actix_web::Responder;
use arc_swap::ArcSwap;
use std::sync::Arc;
use tracing::info;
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
    let prefixed_openapi = build_openapi_spec(&prefix, false);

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
        .service(
            web::resource(format!("{prefix}/endpoints"))
                .route(web::get().to(crate::server::list_endpoints_handler))
                .route(web::post().to(crate::server::create_endpoint_handler)),
        )
        .service(
            web::resource(format!("{prefix}/endpoints/{{name}}"))
                .route(web::put().to(crate::server::upsert_endpoint_handler))
                .route(web::delete().to(crate::server::delete_endpoint_handler)),
        )
        .service(
            web::resource(format!("{prefix}/mcp"))
                .app_data(crate::mcp::http::mcp_json_config())
                .route(web::post().to(crate::mcp::http::mcp_post_handler))
                .route(web::get().to(crate::mcp::http::mcp_get_handler))
                .route(web::delete().to(crate::mcp::http::mcp_delete_handler)),
        )
        .service(web::resource(openapi_path.clone()).to(openapi_json_handler))
        .service(SwaggerUi::new(swagger_path).url(openapi_path, prefixed_openapi));

    if include_root {
        let root_openapi = build_openapi_spec(&prefix, true);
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
            .service(
                web::resource("/endpoints")
                    .route(web::get().to(crate::server::list_endpoints_handler))
                    .route(web::post().to(crate::server::create_endpoint_handler)),
            )
            .service(
                web::resource("/endpoints/{name}")
                    .route(web::put().to(crate::server::upsert_endpoint_handler))
                    .route(web::delete().to(crate::server::delete_endpoint_handler)),
            )
            .service(
                web::resource("/mcp")
                    .app_data(crate::mcp::http::mcp_json_config())
                    .route(web::post().to(crate::mcp::http::mcp_post_handler))
                    .route(web::get().to(crate::mcp::http::mcp_get_handler))
                    .route(web::delete().to(crate::mcp::http::mcp_delete_handler)),
            )
            .service(web::resource("/api-docs/openapi.json").to(openapi_json_handler))
            .service(
                SwaggerUi::new("/swagger-ui/{_:.*}").url("/api-docs/openapi.json", root_openapi),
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
    let mut default_config = Config::default();
    default_config.server.admin_prefix = normalize_admin_prefix(admin_prefix);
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
    let max_request_size = app_state.config.server.max_request_size;
    let cors_config = app_state.config.server.cors.clone();
    let server = HttpServer::new(move || {
        let p = prefix.clone();
        App::new()
            .app_data(app_state.clone())
            .app_data(web::JsonConfig::default().limit(max_request_size))
            .app_data(web::PayloadConfig::default().limit(max_request_size))
            .wrap(CorsMiddleware::new(cors_config.clone()))
            .configure(move |cfg| configure_admin_routes(cfg, &p, true))
    })
    .workers(1)
    .listen(listener)?
    .run();

    Ok(server)
}

/// Bound mock and optional dedicated admin HTTP servers returned by
/// [`run_servers_with_recorder`].
pub struct RunningServers {
    /// Primary mock HTTP server future.
    pub server: Server,
    /// Bound socket address of the primary mock HTTP server.
    pub mock_addr: std::net::SocketAddr,
    /// Dedicated admin HTTP server future when `server.admin_port` is configured.
    pub admin_server: Option<Server>,
    /// Bound socket address of the dedicated admin HTTP server, if started.
    pub admin_addr: Option<std::net::SocketAddr>,
    /// Shared callback dispatcher drained during graceful shutdown.
    pub(crate) callback_dispatcher: Arc<CallbackDispatcher>,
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
/// Note: callers that configure `server.admin_port` and need coordinated graceful shutdown
/// of both listeners should prefer [`run_servers_with_recorder`] paired with
/// [`serve_until_shutdown`].
///
/// # Errors
///
/// Returns an error if the server fails to bind to the specified address or if worker startup fails.
pub async fn run_server_with_recorder(
    config: Config,
    rule_engine: Arc<ArcSwap<RuleEngine>>,
    recorder: Option<Arc<TrafficRecorder>>,
) -> anyhow::Result<Server> {
    let servers = run_servers_with_recorder(config, rule_engine, recorder).await?;
    if let Some(admin_server) = servers.admin_server {
        tokio::spawn(async move {
            if let Err(e) = admin_server.await {
                tracing::error!("Dedicated admin server exited with error: {e}");
            }
        });
    }
    Ok(servers.server)
}

/// Starts the primary mock HTTP server and optional dedicated admin server, returning both
/// [`Server`] instances and their bound socket addresses without spawning detached tasks.
///
/// # Errors
///
/// Returns an error if binding either TCP listener or starting Actix workers fails.
pub async fn run_servers_with_recorder(
    config: Config,
    rule_engine: Arc<ArcSwap<RuleEngine>>,
    recorder: Option<Arc<TrafficRecorder>>,
) -> anyhow::Result<RunningServers> {
    let proxy_swap = Arc::new(ArcSwap::from_pointee(config.proxy.clone()));
    run_servers_with_swaps(config, rule_engine, proxy_swap, recorder).await
}

/// Starts the primary mock HTTP server and optional dedicated admin server with shared
/// hot-reloadable [`RuleEngine`] and global [`ProxyConfig`] swaps.
///
/// # Errors
///
/// Returns an error if binding either TCP listener or starting Actix workers fails.
pub async fn run_servers_with_swaps(
    config: Config,
    rule_engine: Arc<ArcSwap<RuleEngine>>,
    proxy_swap: Arc<ArcSwap<Option<ProxyConfig>>>,
    recorder: Option<Arc<TrafficRecorder>>,
) -> anyhow::Result<RunningServers> {
    let stub_store = Arc::new(DynamicStubStore::new(config.endpoints.clone()));
    run_servers_with_swaps_and_stubs(config, rule_engine, proxy_swap, stub_store, recorder).await
}

/// Starts the primary mock HTTP server and optional dedicated admin server with shared
/// hot-reloadable [`RuleEngine`], global [`ProxyConfig`], and [`DynamicStubStore`] handles.
///
/// # Errors
///
/// Returns an error if binding either TCP listener or starting Actix workers fails.
pub async fn run_servers_with_swaps_and_stubs(
    config: Config,
    rule_engine: Arc<ArcSwap<RuleEngine>>,
    proxy_swap: Arc<ArcSwap<Option<ProxyConfig>>>,
    stub_store: Arc<DynamicStubStore>,
    recorder: Option<Arc<TrafficRecorder>>,
) -> anyhow::Result<RunningServers> {
    let server_config = config.server.clone();
    let addr = format!("{}:{}", server_config.host, server_config.port);
    let admin_prefix = normalize_admin_prefix(&server_config.admin_prefix);

    info!("Starting server on {addr}");
    info!("Server workers: {}", server_config.workers);
    info!("Max request size: {} bytes", server_config.max_request_size);
    info!("Admin endpoints prefix: {admin_prefix}");

    let shared_state = web::Data::new(
        AppState::with_swaps(config.clone(), rule_engine, proxy_swap)
            .with_stub_store(stub_store)
            .with_recorder(recorder),
    );

    let (admin_server, admin_addr) = if let Some(admin_port) = server_config.admin_port {
        let admin_bind = format!("{}:{admin_port}", server_config.host);
        let listener = std::net::TcpListener::bind(&admin_bind)?;
        let bound_addr = listener.local_addr()?;
        info!("Starting dedicated admin server on {bound_addr}");
        let admin_srv =
            bind_admin_server_with_state(listener, &admin_prefix, shared_state.clone())?;
        (Some(admin_srv), Some(bound_addr))
    } else {
        (None, None)
    };

    let callback_dispatcher = shared_state.callback_dispatcher.clone();

    let cors_config = config.server.cors.clone();
    let bound_server = HttpServer::new(move || {
        let app_state = shared_state.clone();
        let prefix = admin_prefix.clone();
        let max_size = config.server.max_request_size;

        App::new()
            .wrap(CorsMiddleware::new(cors_config.clone()))
            .wrap(tracing_middleware())
            .configure(move |cfg| configure_mock_app(cfg, app_state, &prefix, max_size))
    })
    .workers(server_config.workers)
    .bind(&addr)?;

    let mock_addr = bound_server
        .addrs()
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("Mock HTTP server bound with no socket address"))?;
    let server = bound_server.run();

    Ok(RunningServers {
        server,
        mock_addr,
        admin_server,
        admin_addr,
        callback_dispatcher,
    })
}

const DEFAULT_CALLBACK_DRAIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(4);

/// Drives the mock and optional dedicated admin servers until `shutdown` resolves or either server
/// exits, then gracefully stops and drains all active server handles and in-flight callbacks.
///
/// # Errors
///
/// Returns an error if a server task panics or exits with an I/O error before shutdown.
pub async fn serve_until_shutdown<F>(servers: RunningServers, shutdown: F) -> anyhow::Result<()>
where
    F: std::future::Future<Output = ()>,
{
    let main_handle = servers.server.handle();
    let admin_handle = servers.admin_server.as_ref().map(Server::handle);
    let callback_dispatcher = servers.callback_dispatcher;

    let mut main_task = tokio::spawn(servers.server);
    let mut admin_task = servers.admin_server.map(tokio::spawn);

    let admin_fut = async {
        match admin_task.as_mut() {
            Some(task) => Some(task.await),
            None => std::future::pending().await,
        }
    };

    tokio::select! {
        res = &mut main_task => {
            info!("Server stopped");
            if let Some(handle) = admin_handle {
                handle.stop(true).await;
            }
            if let Some(task) = admin_task {
                if let Err(e) = task.await {
                    tracing::warn!("Dedicated admin server task join error during shutdown: {e}");
                }
            }
            callback_dispatcher.drain(DEFAULT_CALLBACK_DRAIN_TIMEOUT).await;
            res??;
        }
        admin_res = admin_fut => {
            info!("Dedicated admin server stopped");
            main_handle.stop(true).await;
            let _ = main_task.await;
            callback_dispatcher.drain(DEFAULT_CALLBACK_DRAIN_TIMEOUT).await;
            if let Some(res) = admin_res {
                res??;
            }
        }
        () = shutdown => {
            info!("Shutdown signal received");
            if let Some(handle) = admin_handle {
                tokio::join!(main_handle.stop(true), handle.stop(true));
            } else {
                main_handle.stop(true).await;
            }
            match main_task.await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => tracing::warn!("Server exited with error during shutdown: {e}"),
                Err(e) => tracing::warn!("Server task join error during shutdown: {e}"),
            }
            if let Some(task) = admin_task {
                match task.await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => {
                        tracing::warn!("Dedicated admin server exited with error during shutdown: {e}");
                    }
                    Err(e) => {
                        tracing::warn!("Dedicated admin server task join error during shutdown: {e}");
                    }
                }
            }
            callback_dispatcher.drain(DEFAULT_CALLBACK_DRAIN_TIMEOUT).await;
            info!("Server shutdown complete");
        }
    }

    Ok(())
}

async fn openapi_json_handler(req: HttpRequest, data: web::Data<AppState>) -> impl Responder {
    let prefix = normalize_admin_prefix(&data.config.server.admin_prefix);
    let root_relative = req.path() != format!("{prefix}/api-docs/openapi.json");
    let openapi = build_openapi_spec(&prefix, root_relative);
    match serde_json::to_string(&openapi) {
        Ok(json) => HttpResponse::Ok()
            .insert_header(header::ContentType::json())
            .body(json),
        Err(err) => {
            tracing::error!(error = %err, "Failed to serialize OpenAPI specification");
            HttpResponse::InternalServerError().json(serde_json::json!({
                "error": "Failed to serialize OpenAPI specification"
            }))
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub config: Config,
    pub rule_engine: Arc<ArcSwap<RuleEngine>>,
    pub proxy_swap: Arc<ArcSwap<Option<ProxyConfig>>>,
    pub stub_store: Arc<DynamicStubStore>,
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
        let proxy_swap = Arc::new(ArcSwap::from_pointee(config.proxy.clone()));
        Self::with_swaps(config, rule_engine, proxy_swap)
    }

    /// Creates an `AppState` backed by shared `ArcSwap<RuleEngine>` and `ArcSwap<Option<ProxyConfig>>`.
    #[must_use]
    pub fn with_swaps(
        config: Config,
        rule_engine: Arc<ArcSwap<RuleEngine>>,
        proxy_swap: Arc<ArcSwap<Option<ProxyConfig>>>,
    ) -> Self {
        let journal = Arc::new(RequestJournal::new(config.server.max_journal_entries));
        let stub_store = Arc::new(DynamicStubStore::new(config.endpoints.clone()));
        Self {
            config,
            rule_engine,
            proxy_swap,
            stub_store,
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
        let proxy_swap = Arc::new(ArcSwap::from_pointee(config.proxy.clone()));
        let stub_store = Arc::new(DynamicStubStore::new(config.endpoints.clone()));
        Self {
            config,
            rule_engine,
            proxy_swap,
            stub_store,
            journal,
            proxy_engine: Arc::new(ProxyEngine::new()),
            recorder: None,
            callback_dispatcher: Arc::new(CallbackDispatcher::new()),
        }
    }

    /// Attaches an explicit shared [`DynamicStubStore`].
    #[must_use]
    pub fn with_stub_store(mut self, stub_store: Arc<DynamicStubStore>) -> Self {
        self.stub_store = stub_store;
        self
    }

    /// Attaches an optional [`TrafficRecorder`] for recording proxied HTTP exchanges.
    #[must_use]
    pub fn with_recorder(mut self, recorder: Option<Arc<TrafficRecorder>>) -> Self {
        self.recorder = recorder;
        self
    }

    /// Replaces the shared global proxy swap handle.
    #[must_use]
    pub fn with_proxy_swap(mut self, proxy_swap: Arc<ArcSwap<Option<ProxyConfig>>>) -> Self {
        self.proxy_swap = proxy_swap;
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
        let mut config = Config::default();
        config.server.admin_prefix = "/_ctrl".to_string();
        let state = web::Data::new(AppState::new(config, Arc::new(RuleEngine::new(&[]))));

        let prefixed_req = actix_web::test::TestRequest::get()
            .uri("/_ctrl/api-docs/openapi.json")
            .to_http_request();
        let resp = openapi_json_handler(prefixed_req.clone(), state.clone())
            .await
            .respond_to(&prefixed_req);
        assert_eq!(resp.status(), 200);
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/json"
        );
        let body = actix_web::body::to_bytes(resp.into_body())
            .await
            .ok()
            .unwrap();
        let prefixed_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(prefixed_json["paths"]
            .as_object()
            .unwrap()
            .contains_key("/_ctrl/health"));

        let root_req = actix_web::test::TestRequest::get()
            .uri("/api-docs/openapi.json")
            .to_http_request();
        let root_resp = openapi_json_handler(root_req.clone(), state)
            .await
            .respond_to(&root_req);
        assert_eq!(root_resp.status(), 200);
        let root_body = actix_web::body::to_bytes(root_resp.into_body())
            .await
            .ok()
            .unwrap();
        let root_json: serde_json::Value = serde_json::from_slice(&root_body).unwrap();
        assert!(root_json["paths"]
            .as_object()
            .unwrap()
            .contains_key("/health"));

        // Edge case: admin_prefix == "/api-docs" must not confuse root /api-docs/openapi.json
        let mut api_docs_cfg = Config::default();
        api_docs_cfg.server.admin_prefix = "/api-docs".to_string();
        let api_docs_state =
            web::Data::new(AppState::new(api_docs_cfg, Arc::new(RuleEngine::new(&[]))));

        let root_collision_req = actix_web::test::TestRequest::get()
            .uri("/api-docs/openapi.json")
            .to_http_request();
        let root_collision_resp =
            openapi_json_handler(root_collision_req.clone(), api_docs_state.clone())
                .await
                .respond_to(&root_collision_req);
        assert_eq!(root_collision_resp.status(), 200);
        let root_collision_body = actix_web::body::to_bytes(root_collision_resp.into_body())
            .await
            .ok()
            .unwrap();
        let root_collision_json: serde_json::Value =
            serde_json::from_slice(&root_collision_body).unwrap();
        assert!(root_collision_json["paths"]
            .as_object()
            .unwrap()
            .contains_key("/health"));

        let prefixed_collision_req = actix_web::test::TestRequest::get()
            .uri("/api-docs/api-docs/openapi.json")
            .to_http_request();
        let prefixed_collision_resp =
            openapi_json_handler(prefixed_collision_req.clone(), api_docs_state)
                .await
                .respond_to(&prefixed_collision_req);
        assert_eq!(prefixed_collision_resp.status(), 200);
        let prefixed_collision_body =
            actix_web::body::to_bytes(prefixed_collision_resp.into_body())
                .await
                .ok()
                .unwrap();
        let prefixed_collision_json: serde_json::Value =
            serde_json::from_slice(&prefixed_collision_body).unwrap();
        assert!(prefixed_collision_json["paths"]
            .as_object()
            .unwrap()
            .contains_key("/api-docs/health"));
    }

    #[tokio::test]
    async fn test_serve_until_shutdown_drains_both_when_either_exits_or_without_admin() {
        let make_cfg = |admin_port: Option<u16>| Config {
            server: crate::config::types::ServerConfig {
                host: "127.0.0.1".to_string(),
                port: 0,
                workers: 1,
                admin_port,
                ..crate::config::types::ServerConfig::default()
            },
            ..Config::default()
        };

        // 1. Without admin_port, shutdown signal drains main server cleanly
        let swap1 = Arc::new(ArcSwap::from(Arc::new(RuleEngine::new(&[]))));
        let servers1 = run_servers_with_recorder(make_cfg(None), swap1, None)
            .await
            .unwrap();
        assert!(servers1.admin_server.is_none());
        let (tx1, rx1) = tokio::sync::oneshot::channel::<()>();
        let t1 = tokio::spawn(serve_until_shutdown(servers1, async move {
            let _ = rx1.await;
        }));
        tx1.send(()).unwrap();
        t1.await.unwrap().unwrap();

        // 2. When main server stops early, admin server is also stopped cleanly
        let swap2 = Arc::new(ArcSwap::from(Arc::new(RuleEngine::new(&[]))));
        let servers2 = run_servers_with_recorder(make_cfg(Some(0)), swap2, None)
            .await
            .unwrap();
        let main_handle2 = servers2.server.handle();
        let admin_addr2 = servers2.admin_addr.unwrap();
        let t2 = tokio::spawn(serve_until_shutdown(servers2, std::future::pending()));
        main_handle2.stop(true).await;
        t2.await.unwrap().unwrap();
        assert!(std::net::TcpStream::connect(admin_addr2).is_err());

        // 3. When dedicated admin server stops early, main server is also stopped cleanly
        let swap3 = Arc::new(ArcSwap::from(Arc::new(RuleEngine::new(&[]))));
        let servers3 = run_servers_with_recorder(make_cfg(Some(0)), swap3, None)
            .await
            .unwrap();
        let mock_addr3 = servers3.mock_addr;
        let admin_handle3 = servers3.admin_server.as_ref().unwrap().handle();
        let t3 = tokio::spawn(serve_until_shutdown(servers3, std::future::pending()));
        admin_handle3.stop(true).await;
        t3.await.unwrap().unwrap();
        assert!(std::net::TcpStream::connect(mock_addr3).is_err());
    }

    #[tokio::test]
    async fn test_serve_until_shutdown_drains_inflight_callbacks() {
        use crate::config::types::{CallbackConfig, Delay};
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let target = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/shutdown-hook"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&target)
            .await;

        let cfg = Config {
            server: crate::config::types::ServerConfig {
                host: "127.0.0.1".to_string(),
                port: 0,
                workers: 1,
                ..crate::config::types::ServerConfig::default()
            },
            endpoints: vec![Endpoint {
                name: "AsyncHook".to_string(),
                method: "POST".to_string(),
                path: "/trigger".to_string(),
                responses: vec![Response {
                    status: 202,
                    body: Some("accepted".to_string()),
                    default: true,
                    callbacks: vec![CallbackConfig {
                        url: format!("{}/shutdown-hook", target.uri()),
                        method: "POST".to_string(),
                        delay: Some(Delay::Fixed("150ms".to_string())),
                        timeout: "2s".to_string(),
                        ..CallbackConfig::default()
                    }],
                    ..Response::default()
                }],
                ..Endpoint::default()
            }],
            ..Config::default()
        };

        let swap = Arc::new(ArcSwap::from(Arc::new(RuleEngine::new(&cfg.endpoints))));
        let servers = run_servers_with_recorder(cfg, swap, None).await.unwrap();
        let mock_addr = servers.mock_addr;

        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let serve_task = tokio::spawn(serve_until_shutdown(servers, async move {
            let _ = rx.await;
        }));

        let resp = reqwest::Client::new()
            .post(format!("http://{mock_addr}/trigger"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 202);
        assert!(target.received_requests().await.unwrap().is_empty());

        // Trigger shutdown immediately while callback is still delayed
        tx.send(()).unwrap();
        serve_task.await.unwrap().unwrap();

        let delivered = target.received_requests().await.unwrap();
        assert_eq!(
            delivered.len(),
            1,
            "serve_until_shutdown must drain in-flight callbacks before returning"
        );
    }
}
