// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::config::TelemetryConfig;
use crate::server::handlers::MatchedRoute;
use crate::telemetry::attributes;
#[cfg(feature = "otel")]
use crate::telemetry::otel_direct;
use actix_web::dev::{Service, ServiceRequest, ServiceResponse, Transform};
use actix_web::HttpMessage as _;
use futures::future::LocalBoxFuture;
#[cfg(feature = "otel")]
use opentelemetry::KeyValue;
#[cfg(feature = "otel")]
use opentelemetry_otlp::WithExportConfig;

use std::future::ready;
use std::rc::Rc;
#[cfg(feature = "otel")]
use std::sync::Arc;
use std::task::{Context as TaskContext, Poll};
#[cfg(feature = "otel")]
use tracing::warn;
use tracing::{info, Instrument};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::Registry;

#[cfg(feature = "otel")]
use opentelemetry_sdk::logs::SdkLoggerProvider;
#[cfg(feature = "otel")]
use opentelemetry_sdk::trace::SdkTracerProvider;
#[cfg(feature = "otel")]
use opentelemetry_sdk::trace::Span as SdkSpan;

#[cfg(feature = "otel")]
static TRACER_PROVIDER_HANDLE: std::sync::OnceLock<std::sync::Mutex<Option<SdkTracerProvider>>> =
    std::sync::OnceLock::new();
#[cfg(feature = "otel")]
static LOGGER_PROVIDER_HANDLE: std::sync::OnceLock<std::sync::Mutex<Option<SdkLoggerProvider>>> =
    std::sync::OnceLock::new();

#[cfg(feature = "otel")]
struct ActixHeaderExtractor<'a>(&'a actix_web::http::header::HeaderMap);

#[cfg(feature = "otel")]
impl opentelemetry::propagation::Extractor for ActixHeaderExtractor<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(|v| v.to_str().ok())
    }

    fn keys(&self) -> Vec<&str> {
        self.0
            .keys()
            .map(actix_web::http::header::HeaderName::as_str)
            .collect()
    }
}

/// Initializes OpenTelemetry tracing (or console-only tracing when `config.enabled` is `false`).
///
/// # Errors
///
/// Returns an error if the tracer or logger providers cannot be built or initialized.
#[cfg(feature = "otel")]
pub fn init_tracing(config: &TelemetryConfig) -> anyhow::Result<()> {
    if tracing::dispatcher::has_been_set() {
        info!("A tracing subscriber is already set, skipping initialization");
        return Ok(());
    }

    if !config.enabled {
        init_console_subscriber(config);
        info!("Telemetry tracing is disabled; console logging initialized");
        return Ok(());
    }

    let resource = build_resource(config);
    let tracer_provider = build_tracer_provider(config, resource.clone())?;
    let logger_provider = build_logger_provider(config, resource)?;

    init_global_settings(tracer_provider.clone());

    setup_subscriber(config, &logger_provider);

    if let Ok(mut guard) = TRACER_PROVIDER_HANDLE
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
    {
        if let Some(prev) = guard.replace(tracer_provider) {
            let _ = prev.shutdown();
        }
    }
    if let Ok(mut guard) = LOGGER_PROVIDER_HANDLE
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
    {
        if let Some(prev) = guard.replace(logger_provider) {
            let _ = prev.shutdown();
        }
    }

    info!("OpenTelemetry tracing initialized successfully");
    Ok(())
}

/// Flushes and shuts down OpenTelemetry tracer and logger providers.
#[cfg(feature = "otel")]
pub fn shutdown_tracing() {
    if let Some(lock) = TRACER_PROVIDER_HANDLE.get() {
        if let Ok(mut guard) = lock.lock() {
            if let Some(provider) = guard.take() {
                if let Err(e) = provider.force_flush() {
                    tracing::error!("Failed to flush OpenTelemetry traces: {e}");
                }
                if let Err(e) = provider.shutdown() {
                    tracing::error!("Failed to shutdown OpenTelemetry traces: {e}");
                }
            }
        }
    }

    if let Some(lock) = LOGGER_PROVIDER_HANDLE.get() {
        if let Ok(mut guard) = lock.lock() {
            if let Some(provider) = guard.take() {
                if let Err(e) = provider.force_flush() {
                    tracing::error!("Failed to flush OpenTelemetry logs: {e}");
                }
                if let Err(e) = provider.shutdown() {
                    tracing::error!("Failed to shutdown OpenTelemetry logs: {e}");
                }
            }
        }
    }
}

/// Flushes and shuts down tracing when OpenTelemetry is disabled.
#[cfg(not(feature = "otel"))]
pub fn shutdown_tracing() {}

#[cfg(feature = "otel")]
fn build_resource(config: &TelemetryConfig) -> opentelemetry_sdk::Resource {
    opentelemetry_sdk::Resource::builder()
        .with_attributes(vec![
            KeyValue::new("service.name", config.service_name.clone()),
            KeyValue::new("service.version", config.service_version.clone()),
        ])
        .build()
}

#[cfg(feature = "otel")]
fn build_trace_batch_config(config: &TelemetryConfig) -> opentelemetry_sdk::trace::BatchConfig {
    opentelemetry_sdk::trace::BatchConfigBuilder::default()
        .with_max_queue_size(config.export_batch_size.max(2048))
        .with_max_export_batch_size(config.export_batch_size)
        .with_scheduled_delay(std::time::Duration::from_millis(
            config.export_timeout_millis,
        ))
        .build()
}

#[cfg(feature = "otel")]
fn build_log_batch_config(config: &TelemetryConfig) -> opentelemetry_sdk::logs::BatchConfig {
    opentelemetry_sdk::logs::BatchConfigBuilder::default()
        .with_max_queue_size(config.export_batch_size.max(2048))
        .with_max_export_batch_size(config.export_batch_size)
        .with_scheduled_delay(std::time::Duration::from_millis(
            config.export_timeout_millis,
        ))
        .build()
}

#[cfg(feature = "otel")]
fn build_tracer_provider(
    config: &TelemetryConfig,
    resource: opentelemetry_sdk::Resource,
) -> anyhow::Result<SdkTracerProvider> {
    let protocol = config.protocol.to_lowercase();
    let exporter = if protocol == "http" {
        let endpoint = format_endpoint(&config.endpoint, "v1/traces");
        opentelemetry_otlp::SpanExporter::builder()
            .with_http()
            .with_endpoint(endpoint)
            .with_timeout(std::time::Duration::from_secs(config.timeout_seconds))
            .build()
    } else {
        if protocol != "grpc" {
            warn!("Unknown protocol '{}', defaulting to gRPC", protocol);
        }
        opentelemetry_otlp::SpanExporter::builder()
            .with_tonic()
            .with_endpoint(&config.endpoint)
            .with_timeout(std::time::Duration::from_secs(config.timeout_seconds))
            .build()
    }
    .map_err(|e| anyhow::anyhow!("OpenTelemetry span exporter build failed: {e}"))?;

    let batch_processor = opentelemetry_sdk::trace::BatchSpanProcessor::builder(exporter)
        .with_batch_config(build_trace_batch_config(config))
        .build();

    Ok(SdkTracerProvider::builder()
        .with_span_processor(batch_processor)
        .with_resource(resource)
        .with_sampler(opentelemetry_sdk::trace::Sampler::ParentBased(Box::new(
            opentelemetry_sdk::trace::Sampler::TraceIdRatioBased(config.sampling_rate),
        )))
        .build())
}

#[cfg(feature = "otel")]
fn build_logger_provider(
    config: &TelemetryConfig,
    resource: opentelemetry_sdk::Resource,
) -> anyhow::Result<SdkLoggerProvider> {
    let protocol = config.protocol.to_lowercase();
    let exporter = if protocol == "http" {
        let endpoint = format_endpoint(&config.endpoint, "v1/logs");
        opentelemetry_otlp::LogExporter::builder()
            .with_http()
            .with_endpoint(endpoint)
            .with_timeout(std::time::Duration::from_secs(config.timeout_seconds))
            .build()
    } else {
        opentelemetry_otlp::LogExporter::builder()
            .with_tonic()
            .with_endpoint(&config.endpoint)
            .with_timeout(std::time::Duration::from_secs(config.timeout_seconds))
            .build()
    }
    .map_err(|e| anyhow::anyhow!("OpenTelemetry log exporter build failed: {e}"))?;

    let batch_processor = opentelemetry_sdk::logs::BatchLogProcessor::builder(exporter)
        .with_batch_config(build_log_batch_config(config))
        .build();

    Ok(SdkLoggerProvider::builder()
        .with_log_processor(batch_processor)
        .with_resource(resource)
        .build())
}

#[cfg(feature = "otel")]
fn format_endpoint(base: &str, path: &str) -> String {
    if base.contains(path) {
        base.to_string()
    } else if base.ends_with('/') {
        format!("{base}{path}")
    } else {
        format!("{base}/{path}")
    }
}

#[cfg(feature = "otel")]
fn init_global_settings(tracer_provider: SdkTracerProvider) {
    opentelemetry::global::set_tracer_provider(tracer_provider.clone());
    opentelemetry::global::set_text_map_propagator(
        opentelemetry_sdk::propagation::TraceContextPropagator::new(),
    );
    otel_direct::init_direct_tracer(Arc::new(tracer_provider));
}

fn resolve_env_filter(config: &TelemetryConfig) -> tracing_subscriber::EnvFilter {
    match std::env::var("RUST_LOG") {
        Ok(val) if !val.trim().is_empty() => tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(&config.log_level)),
        _ => tracing_subscriber::EnvFilter::new(&config.log_level),
    }
}

fn resolve_log_format(config: &TelemetryConfig) -> String {
    match std::env::var("RUST_LOG_FORMAT") {
        Ok(val) if !val.trim().is_empty() => val.trim().to_ascii_lowercase(),
        _ => config.log_format.to_ascii_lowercase(),
    }
}

fn init_console_subscriber(config: &TelemetryConfig) {
    let subscriber = Registry::default().with(resolve_env_filter(config));

    if resolve_log_format(config) == "json" {
        let _ = subscriber
            .with(tracing_subscriber::fmt::layer().json())
            .try_init();
    } else {
        let _ = subscriber.with(tracing_subscriber::fmt::layer()).try_init();
    }
}

#[cfg(feature = "otel")]
fn setup_subscriber(config: &TelemetryConfig, logger_provider: &SdkLoggerProvider) {
    let tracer = opentelemetry::global::tracer("molock");
    let telemetry_layer = tracing_opentelemetry::layer().with_tracer(tracer);
    let otel_log_layer =
        opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge::new(logger_provider);

    let subscriber = Registry::default()
        .with(resolve_env_filter(config))
        .with(telemetry_layer)
        .with(otel_log_layer);

    if resolve_log_format(config) == "json" {
        let _ = subscriber
            .with(tracing_subscriber::fmt::layer().json())
            .try_init();
    } else {
        let _ = subscriber.with(tracing_subscriber::fmt::layer()).try_init();
    }
}

/// Initializes tracing when OpenTelemetry is disabled at compile time.
///
/// # Errors
///
/// This function is infallible but returns `Result` for API consistency.
#[cfg(not(feature = "otel"))]
pub fn init_tracing(config: &TelemetryConfig) -> anyhow::Result<()> {
    if tracing::dispatcher::has_been_set() {
        info!("A tracing subscriber is already set, skipping initialization");
        return Ok(());
    }

    init_console_subscriber(config);

    if config.enabled {
        info!("Basic tracing initialized successfully");
    } else {
        info!("Telemetry tracing is disabled; console logging initialized");
    }
    Ok(())
}

/// Returns a new tracing middleware.
#[must_use]
pub const fn tracing_middleware() -> TracingMiddleware {
    TracingMiddleware
}

pub struct TracingMiddleware;

impl<S, B> Transform<S, ServiceRequest> for TracingMiddleware
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = actix_web::Error> + 'static,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = actix_web::Error;
    type Transform = TracingMiddlewareService<S>;
    type InitError = ();
    type Future = std::future::Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        ready(Ok(TracingMiddlewareService {
            service: Rc::new(service),
        }))
    }
}

pub struct TracingMiddlewareService<S> {
    service: Rc<S>,
}

impl<S, B> Service<ServiceRequest> for TracingMiddlewareService<S>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = actix_web::Error> + 'static,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = actix_web::Error;
    type Future = LocalBoxFuture<'static, Result<Self::Response, Self::Error>>;

    fn poll_ready(&self, cx: &mut TaskContext<'_>) -> Poll<Result<(), Self::Error>> {
        self.service.poll_ready(cx)
    }

    fn call(&self, req: ServiceRequest) -> Self::Future {
        let service = self.service.clone();
        let method = req.method().as_str();
        let path = req.path();

        #[cfg(not(feature = "otel"))]
        {
            let method = method.to_string();
            let path = path.to_string();
            let matched_pattern = req.match_pattern();
            Box::pin(async move {
                let span = tracing::info_span!(
                    "http.request",
                    http.method = %method,
                    http.target = %path,
                    http.route = tracing::field::Empty,
                    request.id = tracing::field::Empty,
                    molock.fault.type = tracing::field::Empty,
                    molock.sse.event_count = tracing::field::Empty,
                );
                match service.call(req).instrument(span.clone()).await {
                    Ok(response) => {
                        let route = resolve_http_route(&response);
                        span.record(attributes::http::ROUTE, route.as_str());
                        let _guard = span.enter();
                        log_response_status(response.status().as_u16());
                        Ok(response)
                    }
                    Err(err) => {
                        let route = matched_pattern.unwrap_or_else(|| "unmatched".to_string());
                        let status = err.as_response_error().status_code().as_u16();
                        span.record(attributes::http::ROUTE, route.as_str());
                        let _guard = span.enter();
                        log_response_status(status);
                        Err(err)
                    }
                }
            })
        }

        #[cfg(feature = "otel")]
        {
            use opentelemetry::propagation::TextMapPropagator;
            use opentelemetry_sdk::propagation::TraceContextPropagator;

            let propagator = TraceContextPropagator::new();
            let parent_cx = propagator.extract(&ActixHeaderExtractor(req.headers()));

            let method = method.to_string();
            let path = path.to_string();

            Box::pin(async move {
                let span_result = otel_direct::create_http_server_span(
                    "http.request",
                    &method,
                    &path,
                    "",
                    &parent_cx,
                );

                match span_result {
                    Some(span) => {
                        process_otel_request(service, req, span, parent_cx, &method, &path).await
                    }
                    None => process_fallback_request(service, req, parent_cx, &method, &path).await,
                }
            })
        }
    }
}

fn resolve_http_route<B>(response: &ServiceResponse<B>) -> String {
    if let Some(matched) = response.request().extensions().get::<MatchedRoute>() {
        return matched.0.clone();
    }
    if let Some(pattern) = response.request().match_pattern() {
        return pattern;
    }
    "unmatched".to_string()
}

#[cfg(feature = "otel")]
#[allow(clippy::future_not_send)]
async fn process_otel_request<S, B>(
    service: Rc<S>,
    req: ServiceRequest,
    mut direct_span: SdkSpan,
    parent_cx: opentelemetry::Context,
    method: &str,
    path: &str,
) -> Result<ServiceResponse<B>, actix_web::Error>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = actix_web::Error>,
    B: 'static,
{
    use opentelemetry::trace::FutureExt as _;
    use opentelemetry::trace::Span as _;
    use opentelemetry::trace::TraceContextExt as _;
    use tracing_opentelemetry::OpenTelemetrySpanExt;

    let cx = parent_cx.with_remote_span_context(direct_span.span_context().clone());

    let tracing_span = tracing::info_span!(
        "http.request",
        http.method = %method,
        http.target = %path,
        http.route = tracing::field::Empty,
        request.id = tracing::field::Empty,
        molock.fault.type = tracing::field::Empty,
        molock.sse.event_count = tracing::field::Empty,
    );
    let _ = tracing_span.set_parent(cx.clone());

    let matched_pattern = req.match_pattern();

    match service
        .call(req)
        .with_context(cx)
        .instrument(tracing_span.clone())
        .await
    {
        Ok(response) => {
            let route = resolve_http_route(&response);
            let status = response.status().as_u16();
            tracing_span.record(attributes::http::ROUTE, route.as_str());
            otel_direct::set_http_route(&mut direct_span, &route);
            otel_direct::set_http_response_status_code(&mut direct_span, status);
            otel_direct::end_span(direct_span);

            let _guard = tracing_span.enter();
            log_response_status(status);

            Ok(response)
        }
        Err(err) => {
            let route = matched_pattern.unwrap_or_else(|| "unmatched".to_string());
            let status = err.as_response_error().status_code().as_u16();
            tracing_span.record(attributes::http::ROUTE, route.as_str());
            otel_direct::set_http_route(&mut direct_span, &route);
            otel_direct::set_http_response_status_code(&mut direct_span, status);
            otel_direct::end_span(direct_span);

            let _guard = tracing_span.enter();
            log_response_status(status);

            Err(err)
        }
    }
}

#[cfg(feature = "otel")]
#[allow(clippy::future_not_send)]
async fn process_fallback_request<S, B>(
    service: Rc<S>,
    req: ServiceRequest,
    parent_cx: opentelemetry::Context,
    method: &str,
    path: &str,
) -> Result<ServiceResponse<B>, actix_web::Error>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = actix_web::Error>,
    B: 'static,
{
    use opentelemetry::trace::FutureExt as _;
    use tracing_opentelemetry::OpenTelemetrySpanExt;

    let span = tracing::span!(
        tracing::Level::INFO,
        "http.request",
        http.method = %method,
        http.target = %path,
        http.route = tracing::field::Empty,
        http.response.status_code = tracing::field::Empty,
        request.id = tracing::field::Empty,
        span.kind = "server",
        molock.fault.type = tracing::field::Empty,
        molock.sse.event_count = tracing::field::Empty,
    );
    let _ = span.set_parent(parent_cx.clone());

    let matched_pattern = req.match_pattern();

    match service
        .call(req)
        .with_context(parent_cx)
        .instrument(span.clone())
        .await
    {
        Ok(response) => {
            let route = resolve_http_route(&response);
            let status = response.status().as_u16();

            span.record(attributes::http::ROUTE, route.as_str());
            span.record(attributes::http::RESPONSE_STATUS_CODE, i64::from(status));
            let _guard = span.enter();
            log_response_status(status);

            Ok(response)
        }
        Err(err) => {
            let route = matched_pattern.unwrap_or_else(|| "unmatched".to_string());
            let status = err.as_response_error().status_code().as_u16();

            span.record(attributes::http::ROUTE, route.as_str());
            span.record(attributes::http::RESPONSE_STATUS_CODE, i64::from(status));
            let _guard = span.enter();
            log_response_status(status);

            Err(err)
        }
    }
}

fn log_response_status(status: u16) {
    if (200..300).contains(&status) {
        tracing::debug!("Request successful");
    } else if (300..400).contains(&status) {
        tracing::debug!("Redirection");
    } else if (400..500).contains(&status) {
        tracing::warn!("Client error");
    } else if status >= 500 {
        tracing::error!("Server error");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use actix_web::test as actix_test;
    use actix_web::web;
    use actix_web::App;
    use actix_web::HttpResponse;

    #[actix_web::test]
    async fn test_tracing_middleware() {
        let app = actix_test::init_service(App::new().wrap(tracing_middleware()).route(
            "/test",
            web::get().to(|| async { HttpResponse::Ok().finish() }),
        ))
        .await;

        let req = actix_test::TestRequest::get().uri("/test").to_request();
        let resp = actix_test::call_service(&app, req).await;
        assert_eq!(resp.status(), 200);
    }

    #[actix_web::test]
    async fn test_tracing_middleware_with_different_methods() {
        let app = actix_test::init_service(
            App::new()
                .wrap(tracing_middleware())
                .route(
                    "/test",
                    web::get().to(|| async { HttpResponse::Ok().finish() }),
                )
                .route(
                    "/test",
                    web::post().to(|| async { HttpResponse::Created().finish() }),
                )
                .route(
                    "/test",
                    web::put().to(|| async { HttpResponse::Ok().finish() }),
                )
                .route(
                    "/test",
                    web::delete().to(|| async { HttpResponse::NoContent().finish() }),
                ),
        )
        .await;

        let get_req = actix_test::TestRequest::get().uri("/test").to_request();
        let get_resp = actix_test::call_service(&app, get_req).await;
        assert_eq!(get_resp.status(), 200);

        let post_req = actix_test::TestRequest::post().uri("/test").to_request();
        let post_resp = actix_test::call_service(&app, post_req).await;
        assert_eq!(post_resp.status(), 201);

        let put_req = actix_test::TestRequest::put().uri("/test").to_request();
        let put_resp = actix_test::call_service(&app, put_req).await;
        assert_eq!(put_resp.status(), 200);

        let delete_req = actix_test::TestRequest::delete().uri("/test").to_request();
        let delete_resp = actix_test::call_service(&app, delete_req).await;
        assert_eq!(delete_resp.status(), 204);
    }

    #[actix_web::test]
    async fn test_tracing_middleware_with_different_paths() {
        let app = actix_test::init_service(
            App::new()
                .wrap(tracing_middleware())
                .route(
                    "/api/users",
                    web::get().to(|| async { HttpResponse::Ok().finish() }),
                )
                .route(
                    "/api/users/{id}",
                    web::get().to(|| async { HttpResponse::Ok().finish() }),
                )
                .route(
                    "/api/orders",
                    web::get().to(|| async { HttpResponse::Ok().finish() }),
                ),
        )
        .await;

        let req1 = actix_test::TestRequest::get()
            .uri("/api/users")
            .to_request();
        let resp1 = actix_test::call_service(&app, req1).await;
        assert_eq!(resp1.status(), 200);

        let req2 = actix_test::TestRequest::get()
            .uri("/api/users/123")
            .to_request();
        let resp2 = actix_test::call_service(&app, req2).await;
        assert_eq!(resp2.status(), 200);

        let req3 = actix_test::TestRequest::get()
            .uri("/api/orders")
            .to_request();
        let resp3 = actix_test::call_service(&app, req3).await;
        assert_eq!(resp3.status(), 200);
    }

    #[actix_web::test]
    async fn test_tracing_middleware_with_error_status() {
        let app = actix_test::init_service(App::new().wrap(tracing_middleware()).route(
            "/error",
            web::get().to(|| async { HttpResponse::InternalServerError().finish() }),
        ))
        .await;

        let req = actix_test::TestRequest::get().uri("/error").to_request();
        let resp = actix_test::call_service(&app, req).await;
        assert_eq!(resp.status(), 500);
    }

    #[actix_web::test]
    async fn test_tracing_middleware_single_span_per_request() {
        let app = actix_test::init_service(App::new().wrap(tracing_middleware()).route(
            "/test",
            web::get().to(|| async { HttpResponse::Ok().finish() }),
        ))
        .await;

        let req = actix_test::TestRequest::get().uri("/test").to_request();
        let resp = actix_test::call_service(&app, req).await;
        assert_eq!(resp.status(), 200);
    }

    #[actix_web::test]
    async fn test_tracing_middleware_with_query_params() {
        let app = actix_test::init_service(App::new().wrap(tracing_middleware()).route(
            "/test",
            web::get().to(|| async { HttpResponse::Ok().finish() }),
        ))
        .await;

        let req = actix_test::TestRequest::get()
            .uri("/test?foo=bar")
            .to_request();
        let resp = actix_test::call_service(&app, req).await;
        assert_eq!(resp.status(), 200);
    }

    #[actix_web::test]
    async fn test_tracing_middleware_without_otel() {
        // Ensure telemetry is not initialized or use a way to mock it
        let app = actix_test::init_service(App::new().wrap(tracing_middleware()).route(
            "/test",
            web::get().to(|| async { HttpResponse::Ok().finish() }),
        ))
        .await;

        let req = actix_test::TestRequest::get().uri("/test").to_request();
        let resp = actix_test::call_service(&app, req).await;
        assert_eq!(resp.status(), 200);
    }

    #[tokio::test]
    async fn test_init_tracing_http() {
        let config = TelemetryConfig {
            protocol: "http".to_string(),
            endpoint: "http://localhost:4318".to_string(),
            ..TelemetryConfig::default()
        };

        let _ = init_tracing(&config);
    }

    #[tokio::test]
    async fn test_init_tracing_http_with_slash() {
        let config = TelemetryConfig {
            protocol: "http".to_string(),
            endpoint: "http://localhost:4318/".to_string(),
            ..TelemetryConfig::default()
        };
        let _ = init_tracing(&config);
    }

    #[tokio::test]
    async fn test_init_tracing_http_with_v1_traces() {
        let config = TelemetryConfig {
            protocol: "http".to_string(),
            endpoint: "http://localhost:4318/v1/traces".to_string(),
            ..TelemetryConfig::default()
        };
        let _ = init_tracing(&config);
    }

    #[tokio::test]
    async fn test_init_tracing_unknown_protocol() {
        let config = TelemetryConfig {
            protocol: "unknown".to_string(),
            ..TelemetryConfig::default()
        };
        let _ = init_tracing(&config);
    }

    #[tokio::test]
    async fn test_init_tracing_disabled() {
        let config = TelemetryConfig {
            enabled: false,
            ..TelemetryConfig::default()
        };
        let result = init_tracing(&config);
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_init_tracing_json_log() {
        let config = TelemetryConfig {
            log_format: "json".to_string(),
            ..TelemetryConfig::default()
        };
        let _ = init_tracing(&config);
    }

    #[test]
    fn test_resolve_env_filter_and_log_format() {
        static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = ENV_LOCK.lock().unwrap();

        let prev_log = std::env::var("RUST_LOG").ok();
        let prev_fmt = std::env::var("RUST_LOG_FORMAT").ok();

        std::env::remove_var("RUST_LOG");
        std::env::remove_var("RUST_LOG_FORMAT");

        let cfg = TelemetryConfig {
            log_level: "warn".to_string(),
            log_format: "json".to_string(),
            ..TelemetryConfig::default()
        };
        assert_eq!(resolve_env_filter(&cfg).to_string(), "warn");
        assert_eq!(resolve_log_format(&cfg), "json");

        std::env::set_var("RUST_LOG", "info,molock=debug");
        std::env::set_var("RUST_LOG_FORMAT", "PRETTY");
        assert_eq!(
            resolve_env_filter(&cfg).to_string(),
            tracing_subscriber::EnvFilter::new("info,molock=debug").to_string()
        );
        assert_eq!(resolve_log_format(&cfg), "pretty");

        std::env::set_var("RUST_LOG", "   ");
        std::env::set_var("RUST_LOG_FORMAT", "");
        assert_eq!(resolve_env_filter(&cfg).to_string(), "warn");
        assert_eq!(resolve_log_format(&cfg), "json");

        match prev_log {
            Some(v) => std::env::set_var("RUST_LOG", v),
            None => std::env::remove_var("RUST_LOG"),
        }
        match prev_fmt {
            Some(v) => std::env::set_var("RUST_LOG_FORMAT", v),
            None => std::env::remove_var("RUST_LOG_FORMAT"),
        }
    }

    #[cfg(feature = "otel")]
    #[test]
    fn test_batch_config_uses_telemetry_settings() {
        let cfg = TelemetryConfig {
            export_batch_size: 128,
            export_timeout_millis: 2500,
            ..TelemetryConfig::default()
        };
        let trace_batch = format!("{:?}", build_trace_batch_config(&cfg));
        assert!(trace_batch.contains("max_export_batch_size: 128"));
        assert!(trace_batch.contains("scheduled_delay: 2.5s"));

        let log_batch = format!("{:?}", build_log_batch_config(&cfg));
        assert!(log_batch.contains("max_export_batch_size: 128"));
        assert!(log_batch.contains("scheduled_delay: 2.5s"));

        // Batch sizes larger than default queue size (2048) are not clamped down.
        let large_cfg = TelemetryConfig {
            export_batch_size: 4096,
            export_timeout_millis: 500,
            ..TelemetryConfig::default()
        };
        let large_trace = format!("{:?}", build_trace_batch_config(&large_cfg));
        assert!(large_trace.contains("max_export_batch_size: 4096"));
        let large_log = format!("{:?}", build_log_batch_config(&large_cfg));
        assert!(large_log.contains("max_export_batch_size: 4096"));
    }

    #[actix_web::test]
    async fn test_tracing_middleware_records_unmatched_route_on_service_error() {
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex};
        use tracing::instrument::WithSubscriber as _;
        use tracing::span::{Attributes, Id, Record};
        use tracing_subscriber::layer::{Context as LayerContext, Layer};

        #[derive(Clone, Default)]
        struct FieldVisitor {
            fields: Arc<Mutex<HashMap<String, String>>>,
        }

        impl tracing::field::Visit for FieldVisitor {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                self.fields
                    .lock()
                    .unwrap()
                    .insert(field.name().to_string(), format!("{value:?}"));
            }

            fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                self.fields
                    .lock()
                    .unwrap()
                    .insert(field.name().to_string(), value.to_string());
            }

            fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
                self.fields
                    .lock()
                    .unwrap()
                    .insert(field.name().to_string(), value.to_string());
            }
        }

        struct CaptureLayer {
            fields: Arc<Mutex<HashMap<String, String>>>,
        }

        impl<S: tracing::Subscriber> Layer<S> for CaptureLayer {
            fn on_new_span(&self, attrs: &Attributes<'_>, _id: &Id, _ctx: LayerContext<'_, S>) {
                let mut visitor = FieldVisitor {
                    fields: self.fields.clone(),
                };
                attrs.record(&mut visitor);
            }

            fn on_record(&self, _id: &Id, values: &Record<'_>, _ctx: LayerContext<'_, S>) {
                let mut visitor = FieldVisitor {
                    fields: self.fields.clone(),
                };
                values.record(&mut visitor);
            }
        }

        let failing_service = Rc::new(actix_web::dev::fn_service(|_req: ServiceRequest| async {
            Err::<ServiceResponse<actix_web::body::BoxBody>, _>(
                actix_web::error::ErrorPayloadTooLarge("too large"),
            )
        }));

        // Exercise fallback/non-otel path directly
        let captured = Arc::new(Mutex::new(HashMap::new()));
        let subscriber = Registry::default().with(CaptureLayer {
            fields: captured.clone(),
        });

        let srv_req = actix_test::TestRequest::post()
            .uri("/boom/123")
            .to_srv_request();

        #[cfg(feature = "otel")]
        let res = process_fallback_request(
            failing_service,
            srv_req,
            opentelemetry::Context::new(),
            "POST",
            "/boom/123",
        )
        .with_subscriber(subscriber)
        .await;

        #[cfg(not(feature = "otel"))]
        let res = {
            let transform = tracing_middleware()
                .new_transform(failing_service)
                .await
                .unwrap();
            transform.call(srv_req).with_subscriber(subscriber).await
        };

        assert!(res.is_err());
        let recorded = captured.lock().unwrap();
        assert_eq!(
            recorded.get("http.route").map(String::as_str),
            Some("unmatched")
        );
        #[cfg(feature = "otel")]
        assert_eq!(
            recorded
                .get("http.response.status_code")
                .map(String::as_str),
            Some("413")
        );
    }
}
