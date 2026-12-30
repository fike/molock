// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::config::types::{Endpoint, FaultConfig, ProxyConfig, ProxyMode};
use crate::rules::{is_valid_session_id, RuleError, RuleRequest, StubError, SESSION_HEADER_NAME};
use crate::server::app::AppState;
use crate::server::journal::{
    format_body_preview, JournalClearQuery, JournalEntry, JournalFilter, VerifyRequest,
    VerifyResponse,
};
use crate::server::openapi::{
    DynamicStubDeleteResponse, DynamicStubResponse, EndpointListResponse, HealthResponse,
    JournalClearResponse, JournalListResponse, ManagedEndpointInfo, StateResetRequest,
    StateResetResponse,
};
use crate::telemetry::metrics::{
    record_error, record_fault_injection, record_latency, record_request, record_sse_events,
};
use actix_web::{http::header, web, HttpMessage as _, HttpRequest, HttpResponse, Responder};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tracing::{debug, info, Instrument, Span};

/// Bounded route label stored in request extensions by [`request_handler`] so
/// tracing middleware can record a low-cardinality `http.route` attribute.
#[derive(Debug, Clone)]
pub struct MatchedRoute(pub String);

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
///
/// Molock exports metrics via OTLP to the OpenTelemetry Collector, which exposes
/// the Prometheus scrape endpoint on `:8889/metrics`.
#[utoipa::path(
    get,
    path = "/__molock/metrics",
    responses(
        (status = 200, description = "Prometheus metrics notice (metrics are exported via OTLP to OTel Collector :8889)", body = String, content_type = "text/plain")
    )
)]
pub async fn metrics_handler() -> impl Responder {
    HttpResponse::Ok()
        .insert_header((header::CONTENT_TYPE, "text/plain"))
        .body("# Metrics are exported via OpenTelemetry (OTLP) and exposed for Prometheus scraping on the OTel Collector (:8889/metrics)")
}

fn resolve_session_id(req: &HttpRequest) -> Option<String> {
    req.headers()
        .get(SESSION_HEADER_NAME)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| is_valid_session_id(s))
        .map(str::to_string)
}

fn resolve_admin_session(
    req: &HttpRequest,
    explicit: Option<&str>,
) -> Result<Option<String>, String> {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        if is_valid_session_id(raw) {
            return Ok(Some(raw.to_string()));
        }
        return Err(format!(
            "Invalid session identifier '{raw}': must be 1-{} ASCII alphanumeric or [-_.:] characters",
            crate::rules::MAX_SESSION_ID_LEN
        ));
    }
    if let Some(hdr) = req.headers().get(SESSION_HEADER_NAME) {
        let raw = hdr
            .to_str()
            .map_err(|_| "Invalid X-Molock-Session header encoding".to_string())?
            .trim();
        if !raw.is_empty() {
            if is_valid_session_id(raw) {
                return Ok(Some(raw.to_string()));
            }
            return Err(format!(
                "Invalid X-Molock-Session header '{raw}': must be 1-{} ASCII alphanumeric or [-_.:] characters",
                crate::rules::MAX_SESSION_ID_LEN
            ));
        }
    }
    Ok(None)
}

/// Queries recorded HTTP requests from the bounded in-memory request journal.
#[utoipa::path(
    get,
    path = "/__molock/requests",
    params(
        JournalFilter,
        ("X-Molock-Session" = Option<String>, Header, description = "Optional session ID scoping the journal query")
    ),
    responses(
        (status = 200, description = "Recorded requests matching filters", body = JournalListResponse),
        (status = 400, description = "Invalid session identifier")
    )
)]
pub async fn list_requests_handler(
    req: HttpRequest,
    query: web::Query<JournalFilter>,
    data: web::Data<AppState>,
) -> impl Responder {
    let mut filter = query.into_inner();
    match resolve_admin_session(&req, filter.session.as_deref()) {
        Ok(session) => filter.session = session,
        Err(msg) => {
            return HttpResponse::BadRequest().json(serde_json::json!({ "error": msg }));
        }
    }
    let requests = data.journal.query(&filter);
    HttpResponse::Ok().json(JournalListResponse {
        total: requests.len(),
        requests,
    })
}

/// Clears all entries currently stored in the request journal, or only those matching the active session.
#[utoipa::path(
    delete,
    path = "/__molock/requests",
    params(
        JournalClearQuery,
        ("X-Molock-Session" = Option<String>, Header, description = "Optional session ID scoping journal clearing")
    ),
    responses(
        (status = 200, description = "Journal cleared", body = JournalClearResponse),
        (status = 400, description = "Invalid session identifier")
    )
)]
pub async fn clear_requests_handler(
    req: HttpRequest,
    query: web::Query<JournalClearQuery>,
    data: web::Data<AppState>,
) -> impl Responder {
    let session = match resolve_admin_session(&req, query.session.as_deref()) {
        Ok(s) => s,
        Err(msg) => {
            return HttpResponse::BadRequest().json(serde_json::json!({ "error": msg }));
        }
    };
    let cleared = match session {
        Some(ref sess) => data.journal.clear_session(sess),
        None => data.journal.clear(),
    };
    HttpResponse::Ok().json(JournalClearResponse { cleared })
}

/// Verifies recorded requests against expected filters and call-count assertions.
#[utoipa::path(
    post,
    path = "/__molock/requests/verify",
    params(
        ("X-Molock-Session" = Option<String>, Header, description = "Optional session ID scoping request verification")
    ),
    request_body = VerifyRequest,
    responses(
        (status = 200, description = "Verification passed", body = VerifyResponse),
        (status = 409, description = "Verification assertion failed", body = VerifyResponse),
        (status = 400, description = "Invalid verification request (e.g., bad path_regex or session identifier)")
    )
)]
pub async fn verify_requests_handler(
    req: HttpRequest,
    payload: web::Json<VerifyRequest>,
    data: web::Data<AppState>,
) -> impl Responder {
    let mut verify_req = payload.into_inner();
    match resolve_admin_session(&req, verify_req.session.as_deref()) {
        Ok(session) => verify_req.session = session,
        Err(msg) => {
            return HttpResponse::BadRequest().json(serde_json::json!({ "error": msg }));
        }
    }
    match data.journal.verify(&verify_req) {
        Ok(resp) if resp.verified => HttpResponse::Ok().json(resp),
        Ok(resp) => HttpResponse::Conflict().json(resp),
        Err(err) => HttpResponse::BadRequest().json(serde_json::json!({
            "error": err.to_string(),
        })),
    }
}

/// Resets stateful mock counters globally, for a session, or for a single state key.
#[utoipa::path(
    post,
    path = "/__molock/state/reset",
    params(
        ("X-Molock-Session" = Option<String>, Header, description = "Optional session ID scoping stateful counter reset")
    ),
    request_body = Option<StateResetRequest>,
    responses(
        (status = 200, description = "State counters reset", body = StateResetResponse),
        (status = 400, description = "Invalid session identifier")
    )
)]
pub async fn reset_state_handler(
    req: HttpRequest,
    payload: Option<web::Json<StateResetRequest>>,
    data: web::Data<AppState>,
) -> impl Responder {
    let body = payload.map(web::Json::into_inner).unwrap_or_default();
    let session = match resolve_admin_session(&req, body.session.as_deref()) {
        Ok(s) => s,
        Err(msg) => {
            return HttpResponse::BadRequest().json(serde_json::json!({ "error": msg }));
        }
    };
    let key = body.key.filter(|k| !k.trim().is_empty());

    let state_manager = data.rule_engine.load().state_manager();
    let cleared_keys = match (session.as_deref(), key.as_deref()) {
        (Some(sess), Some(k)) => state_manager.reset_session_matching(sess, k),
        (Some(sess), None) => state_manager.reset_session(sess),
        (None, Some(k)) => state_manager.reset_matching(k),
        (None, None) => state_manager.reset_all(),
    };

    HttpResponse::Ok().json(StateResetResponse {
        reset: true,
        cleared_keys,
    })
}

fn stub_error_response(err: StubError) -> HttpResponse {
    match err {
        StubError::Validation(msg) => {
            HttpResponse::BadRequest().json(serde_json::json!({ "error": msg }))
        }
        StubError::Conflict(name) => HttpResponse::Conflict().json(serde_json::json!({
            "error": format!("Dynamic stub '{name}' already exists; use PUT to replace it")
        })),
        StubError::NotFound(name) => HttpResponse::NotFound()
            .json(serde_json::json!({ "error": format!("Dynamic stub '{name}' not found") })),
        StubError::CapacityExceeded { max } => HttpResponse::TooManyRequests().json(
            serde_json::json!({ "error": format!("Dynamic stub limit reached (max {max})") }),
        ),
    }
}

/// Lists all active base and dynamic mock endpoints in effective matching precedence order.
#[utoipa::path(
    get,
    path = "/__molock/endpoints",
    responses(
        (status = 200, description = "Active endpoints ordered by precedence", body = EndpointListResponse)
    )
)]
pub async fn list_endpoints_handler(data: web::Data<AppState>) -> impl Responder {
    let dynamic_names = data.stub_store.dynamic_stub_names();
    let (base_count, dynamic_count) = data.stub_store.counts();
    let summaries = data.rule_engine.load().route_summaries();
    let endpoints: Vec<ManagedEndpointInfo> = summaries
        .into_iter()
        .map(|r| {
            let source = if dynamic_names.contains(&r.name) {
                "dynamic"
            } else {
                "base"
            };
            let proxy_mode = r.proxy_mode.map(|m| match m {
                ProxyMode::Missing => "missing".to_string(),
                ProxyMode::All => "all".to_string(),
            });
            ManagedEndpointInfo {
                precedence: r.precedence,
                name: r.name,
                method: r.method,
                path: r.path,
                source: source.to_string(),
                stateful: r.stateful,
                has_schema: r.has_schema,
                response_count: r.response_count,
                path_regex: r.path_regex,
                header_constraints: r.header_constraints,
                query_constraints: r.query_constraints,
                proxy_mode,
            }
        })
        .collect();

    HttpResponse::Ok().json(EndpointListResponse {
        total: endpoints.len(),
        base_count,
        dynamic_count,
        endpoints,
    })
}

/// Creates a new dynamic runtime stub layered over base YAML endpoints.
#[utoipa::path(
    post,
    path = "/__molock/endpoints",
    request_body(
        content = serde_json::Value,
        description = "Mock Endpoint definition (same schema as endpoints[] in molock-config.yaml; body_file and schema_file are forbidden)"
    ),
    responses(
        (status = 201, description = "Dynamic stub registered", body = DynamicStubResponse),
        (status = 400, description = "Invalid stub definition or forbidden external file field"),
        (status = 409, description = "Dynamic stub with the same name already exists"),
        (status = 429, description = "Dynamic stub capacity limit reached")
    )
)]
pub async fn create_endpoint_handler(
    payload: web::Json<Endpoint>,
    data: web::Data<AppState>,
) -> impl Responder {
    match data
        .stub_store
        .create(payload.into_inner(), &data.rule_engine)
    {
        Ok(ep) => HttpResponse::Created().json(DynamicStubResponse {
            name: ep.name,
            method: ep.method.to_ascii_uppercase(),
            path: ep.path,
            source: "dynamic".to_string(),
            created: true,
        }),
        Err(err) => stub_error_response(err),
    }
}

/// Creates or replaces a dynamic runtime stub identified by `{name}`.
#[utoipa::path(
    put,
    path = "/__molock/endpoints/{name}",
    params(
        ("name" = String, Path, description = "Dynamic stub name")
    ),
    request_body(
        content = serde_json::Value,
        description = "Mock Endpoint definition (same schema as endpoints[] in molock-config.yaml; body_file and schema_file are forbidden)"
    ),
    responses(
        (status = 200, description = "Dynamic stub replaced", body = DynamicStubResponse),
        (status = 201, description = "Dynamic stub created", body = DynamicStubResponse),
        (status = 400, description = "Invalid stub definition, name mismatch, or forbidden external file field"),
        (status = 429, description = "Dynamic stub capacity limit reached")
    )
)]
pub async fn upsert_endpoint_handler(
    path: web::Path<String>,
    payload: web::Json<Endpoint>,
    data: web::Data<AppState>,
) -> impl Responder {
    let name = path.into_inner();
    match data
        .stub_store
        .upsert(&name, payload.into_inner(), &data.rule_engine)
    {
        Ok((ep, created)) => {
            let body = DynamicStubResponse {
                name: ep.name,
                method: ep.method.to_ascii_uppercase(),
                path: ep.path,
                source: "dynamic".to_string(),
                created,
            };
            if created {
                HttpResponse::Created().json(body)
            } else {
                HttpResponse::Ok().json(body)
            }
        }
        Err(err) => stub_error_response(err),
    }
}

/// Deletes a dynamic runtime stub and restores any shadowed base YAML endpoint.
#[utoipa::path(
    delete,
    path = "/__molock/endpoints/{name}",
    params(
        ("name" = String, Path, description = "Dynamic stub name")
    ),
    responses(
        (status = 200, description = "Dynamic stub deleted", body = DynamicStubDeleteResponse),
        (status = 404, description = "Dynamic stub not found")
    )
)]
pub async fn delete_endpoint_handler(
    path: web::Path<String>,
    data: web::Data<AppState>,
) -> impl Responder {
    let name = path.into_inner();
    match data.stub_store.delete(&name, &data.rule_engine) {
        Ok(()) => HttpResponse::Ok().json(DynamicStubDeleteResponse {
            deleted: true,
            name,
        }),
        Err(err) => stub_error_response(err),
    }
}

#[derive(Clone)]
struct PendingJournalMeta {
    session: Option<String>,
    method: String,
    path: String,
    query: String,
    headers: HashMap<String, String>,
    body_preview: Option<String>,
    body_size: usize,
    client_ip: String,
    matched: bool,
    endpoint_name: Option<String>,
}

fn resolve_request_id(req: &HttpRequest) -> String {
    req.headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| crate::rules::is_valid_request_id(s))
        .map_or_else(|| uuid::Uuid::new_v4().to_string(), str::to_string)
}

fn current_utc_rfc3339() -> String {
    let now = time::OffsetDateTime::now_utc();
    now.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| now.unix_timestamp().to_string())
}

fn ensure_request_id_header(response: &mut HttpResponse, request_id: &str) {
    if !response.headers().contains_key("x-request-id") {
        if let Ok(val) = header::HeaderValue::from_str(request_id) {
            response
                .headers_mut()
                .insert(header::HeaderName::from_static("x-request-id"), val);
        }
    }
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

    let request_id = resolve_request_id(&req);
    span.record("request.id", &request_id);

    debug!(
        method = %req.method(),
        path = %req.uri().path(),
        request_id = %request_id,
        "Processing request"
    );

    let method = req.method().to_string();
    let req_for_ext = req.clone();
    let result = process_request(req, body, data.clone(), &request_id)
        .instrument(span.clone())
        .await;

    match result {
        Ok((mut response, route_label, journal_meta)) => {
            ensure_request_id_header(&mut response, &request_id);
            let latency = start_time.elapsed().as_secs_f64() * 1000.0;
            let status = response.status().as_u16();

            req_for_ext
                .extensions_mut()
                .insert(MatchedRoute(route_label.clone()));
            span.record("http.route", route_label.as_str());
            record_request(&method, &route_label, status);
            record_latency(&method, &route_label, latency);

            if let Some(meta) = journal_meta {
                data.journal.record(JournalEntry {
                    id: request_id.clone(),
                    session: meta.session,
                    timestamp: current_utc_rfc3339(),
                    method: meta.method,
                    path: meta.path,
                    query: meta.query,
                    headers: meta.headers,
                    body_preview: meta.body_preview,
                    body_size: meta.body_size,
                    client_ip: meta.client_ip,
                    matched: meta.matched,
                    endpoint_name: meta.endpoint_name,
                    matched_route: route_label.clone(),
                    status,
                    latency_ms: latency,
                });
            }

            info!(
                request_id = %request_id,
                method = %method,
                route = %route_label,
                status = status,
                latency_ms = latency,
                "Request completed"
            );
            response
        }
        Err((e, route_label, journal_meta)) => {
            let latency = start_time.elapsed().as_secs_f64() * 1000.0;

            req_for_ext
                .extensions_mut()
                .insert(MatchedRoute(route_label.clone()));
            span.record("http.route", route_label.as_str());
            record_request(&method, &route_label, 500);
            record_latency(&method, &route_label, latency);
            record_error(&method, &route_label, "internal_error");

            if let Some(meta) = journal_meta {
                data.journal.record(JournalEntry {
                    id: request_id.clone(),
                    session: meta.session,
                    timestamp: current_utc_rfc3339(),
                    method: meta.method,
                    path: meta.path,
                    query: meta.query,
                    headers: meta.headers,
                    body_preview: meta.body_preview,
                    body_size: meta.body_size,
                    client_ip: meta.client_ip,
                    matched: meta.matched,
                    endpoint_name: meta.endpoint_name,
                    matched_route: route_label.clone(),
                    status: 500,
                    latency_ms: latency,
                });
            }

            tracing::error!(
                request_id = %request_id,
                route = %route_label,
                error = %e,
                latency_ms = latency,
                "Request processing failed"
            );
            let mut resp = HttpResponse::InternalServerError().json(serde_json::json!({
                "error": "Internal server error",
                "request_id": request_id
            }));
            ensure_request_id_header(&mut resp, &request_id);
            resp
        }
    }
}

type ProcessOutcome = Result<
    (HttpResponse, String, Option<Box<PendingJournalMeta>>),
    (anyhow::Error, String, Option<Box<PendingJournalMeta>>),
>;

struct ProxyCall<'a> {
    data: &'a AppState,
    proxy_cfg: &'a ProxyConfig,
    route_label: String,
    method: &'a str,
    path: &'a str,
    query: &'a str,
    headers: &'a HashMap<String, String>,
    body: &'a [u8],
    request_id: &'a str,
    pending_meta: Option<Box<PendingJournalMeta>>,
}

async fn forward_via_proxy(call: ProxyCall<'_>) -> ProcessOutcome {
    match call
        .data
        .proxy_engine
        .forward(
            call.proxy_cfg,
            call.method,
            call.path,
            call.query,
            call.headers,
            call.body,
        )
        .await
    {
        Ok(proxied) => {
            if let Some(ref recorder) = call.data.recorder {
                if let Err(err) = recorder
                    .record_exchange_async(
                        call.method,
                        call.path,
                        call.query,
                        &proxied,
                        &call.proxy_cfg.redact_headers,
                    )
                    .await
                {
                    tracing::error!(
                        request_id = %call.request_id,
                        error = %err,
                        "Failed to record proxied exchange"
                    );
                }
            }

            let status_code =
                actix_web::http::StatusCode::from_u16(proxied.status).map_err(|e| {
                    (
                        anyhow::Error::from(e),
                        call.route_label.clone(),
                        call.pending_meta.clone(),
                    )
                })?;
            let mut builder = HttpResponse::build(status_code);
            let header_pairs: Vec<(String, String)> = if proxied.raw_headers.is_empty() {
                proxied.headers.into_iter().collect()
            } else {
                proxied.raw_headers
            };
            for (k, v) in header_pairs {
                if k.eq_ignore_ascii_case("x-request-id") {
                    continue;
                }
                builder.append_header((k, v));
            }
            builder.insert_header(("X-Request-ID", call.request_id));
            Ok((
                builder.body(proxied.body),
                call.route_label,
                call.pending_meta,
            ))
        }
        Err(err) => {
            tracing::warn!(
                request_id = %call.request_id,
                route = %call.route_label,
                error = %err,
                "Upstream proxy request failed"
            );
            record_error(call.method, &call.route_label, "proxy_error");
            let resp = HttpResponse::BadGateway().json(serde_json::json!({
                "error": "Upstream proxy error",
                "request_id": call.request_id
            }));
            Ok((resp, call.route_label, call.pending_meta))
        }
    }
}

fn build_fault_response(
    mut builder: actix_web::HttpResponseBuilder,
    fault: FaultConfig,
    payload: web::Bytes,
) -> HttpResponse {
    match fault {
        FaultConfig::EmptyResponse => {
            builder.streaming(futures::stream::once(std::future::ready(Err::<
                web::Bytes,
                _,
            >(
                std::io::Error::new(std::io::ErrorKind::ConnectionReset, "fault: empty_response"),
            ))))
        }
        FaultConfig::MalformedChunk => {
            let chunk = if payload.is_empty() {
                web::Bytes::from_static(b"partial-chunk")
            } else {
                payload
            };
            let stream = futures::stream::unfold((0_u8, chunk), |(step, data)| async move {
                match step {
                    0 => Some((Ok::<_, std::io::Error>(data.clone()), (1, data))),
                    1 => {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                        Some((
                            Err(std::io::Error::new(
                                std::io::ErrorKind::ConnectionReset,
                                "fault: malformed_chunk",
                            )),
                            (2, data),
                        ))
                    }
                    _ => None,
                }
            });
            builder
                .insert_header((header::CONNECTION, "close"))
                .streaming(stream)
        }
        FaultConfig::TruncatedBody => {
            let (declared_len, partial) = if payload.len() >= 2 {
                let len = payload.len();
                (len as u64, payload.slice(0..len / 2))
            } else {
                (64_u64, web::Bytes::from_static(b"trunc"))
            };
            let stream = futures::stream::unfold((0_u8, partial), |(step, data)| async move {
                match step {
                    0 => Some((Ok::<_, std::io::Error>(data.clone()), (1, data))),
                    1 => {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                        Some((
                            Err(std::io::Error::new(
                                std::io::ErrorKind::UnexpectedEof,
                                "fault: truncated_body",
                            )),
                            (2, data),
                        ))
                    }
                    _ => None,
                }
            });
            builder
                .no_chunking(declared_len)
                .insert_header((header::CONNECTION, "close"))
                .streaming(stream)
        }
        FaultConfig::SlowDrip {
            chunk_bytes,
            chunk_delay,
        } => {
            let delay_dur = crate::config::types::Delay::Fixed(chunk_delay)
                .parse_duration()
                .unwrap_or(Duration::from_millis(100));
            let step_size = chunk_bytes.max(1);
            let buf = if payload.is_empty() {
                web::Bytes::from_static(b"slow-drip-payload")
            } else {
                payload
            };
            let stream =
                futures::stream::unfold((buf, 0_usize), move |(data, offset)| async move {
                    if offset >= data.len() {
                        return None;
                    }
                    if !delay_dur.is_zero() {
                        tokio::time::sleep(delay_dur).await;
                    }
                    let end = (offset + step_size).min(data.len());
                    let slice = data.slice(offset..end);
                    Some((Ok::<_, std::io::Error>(slice), (data, end)))
                });
            builder.streaming(stream)
        }
    }
}

/// Processes an incoming HTTP request and executes matching rules.
///
/// Returns `(HttpResponse, route_label, optional_journal_meta)` on completion, or
/// `(anyhow::Error, route_label, optional_journal_meta)` on internal execution failures.
#[allow(clippy::future_not_send)]
async fn process_request(
    req: HttpRequest,
    body: web::Bytes,
    data: web::Data<AppState>,
    request_id: &str,
) -> ProcessOutcome {
    let method = req.method().to_string();
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    let headers: HashMap<String, String> = req
        .headers()
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();

    let client_ip = req
        .connection_info()
        .realip_remote_addr()
        .unwrap_or("unknown")
        .to_string();

    let session = resolve_session_id(&req);
    let mut pending_meta = data.journal.is_enabled().then(|| {
        Box::new(PendingJournalMeta {
            session,
            method: method.clone(),
            path: path.clone(),
            query: query.clone(),
            headers: headers.clone(),
            body_preview: format_body_preview(&body),
            body_size: body.len(),
            client_ip: client_ip.clone(),
            matched: false,
            endpoint_name: None,
        })
    });

    let active_engine = data.rule_engine.load();
    let matched_ep = active_engine.match_endpoint(&method, &path, &headers, &query);

    if let Some(ep) = matched_ep {
        if let Some(ref ep_proxy) = ep.proxy {
            if ep_proxy.mode == ProxyMode::All || ep.responses.is_empty() {
                if let Some(ref mut meta) = pending_meta {
                    meta.matched = true;
                    meta.endpoint_name = Some(ep.name.clone());
                }
                return forward_via_proxy(ProxyCall {
                    data: &data,
                    proxy_cfg: ep_proxy,
                    route_label: ep.path.clone(),
                    method: &method,
                    path: &path,
                    query: &query,
                    headers: &headers,
                    body: &body,
                    request_id,
                    pending_meta,
                })
                .await;
            }
        }
    }

    let global_proxy_guard = data.proxy_swap.load();
    if let Some(ref global_proxy) = **global_proxy_guard {
        if global_proxy.mode == ProxyMode::All {
            return forward_via_proxy(ProxyCall {
                data: &data,
                proxy_cfg: global_proxy,
                route_label: "proxy".to_string(),
                method: &method,
                path: &path,
                query: &query,
                headers: &headers,
                body: &body,
                request_id,
                pending_meta,
            })
            .await;
        }
    }

    let response = match active_engine
        .execute_bytes_with_request_id(
            RuleRequest {
                method: &method,
                path: &path,
                query: &query,
                headers: &headers,
                raw_body: &body,
                client_ip: &client_ip,
            },
            request_id,
        )
        .await
    {
        Ok(resp) => resp,
        Err(RuleError::RouteNotFound { method: m, path: p }) => {
            if let Some(ref global_proxy) = **global_proxy_guard {
                return forward_via_proxy(ProxyCall {
                    data: &data,
                    proxy_cfg: global_proxy,
                    route_label: "proxy".to_string(),
                    method: &method,
                    path: &path,
                    query: &query,
                    headers: &headers,
                    body: &body,
                    request_id,
                    pending_meta,
                })
                .await;
            }
            let resp = HttpResponse::NotFound().json(serde_json::json!({
                "error": "Route not found",
                "method": m,
                "path": p,
                "request_id": request_id
            }));
            return Ok((resp, "unmatched".to_string(), pending_meta));
        }
        Err(RuleError::InvalidJsonBody { route, details }) => {
            if let Some(ref mut meta) = pending_meta {
                meta.matched = true;
            }
            let resp = HttpResponse::BadRequest().json(serde_json::json!({
                "error": "Invalid JSON body",
                "details": details,
                "request_id": request_id
            }));
            return Ok((resp, route, pending_meta));
        }
        Err(RuleError::SchemaValidationFailed {
            endpoint,
            route,
            details,
        }) => {
            if let Some(ref mut meta) = pending_meta {
                meta.matched = true;
                meta.endpoint_name = Some(endpoint.clone());
            }
            let resp = HttpResponse::BadRequest().json(serde_json::json!({
                "error": "Schema validation failed",
                "endpoint": endpoint,
                "details": details,
                "request_id": request_id
            }));
            return Ok((resp, route, pending_meta));
        }
        Err(RuleError::Execution { route, source }) => {
            if let Some(ep) = matched_ep {
                if let Some(ref ep_proxy) = ep.proxy {
                    if let Some(ref mut meta) = pending_meta {
                        meta.matched = true;
                        meta.endpoint_name = Some(ep.name.clone());
                    }
                    return forward_via_proxy(ProxyCall {
                        data: &data,
                        proxy_cfg: ep_proxy,
                        route_label: route,
                        method: &method,
                        path: &path,
                        query: &query,
                        headers: &headers,
                        body: &body,
                        request_id,
                        pending_meta,
                    })
                    .await;
                }
            }
            if let Some(ref mut meta) = pending_meta {
                meta.matched = true;
            }
            return Err((source, route, pending_meta));
        }
    };

    if let Some(ref mut meta) = pending_meta {
        meta.matched = true;
        meta.endpoint_name = response.matched_endpoint.clone();
    }

    if !response.callbacks.is_empty() {
        data.callback_dispatcher.spawn_callbacks(
            response.callbacks,
            &headers,
            &response.matched_route,
            request_id,
        );
    }

    let status_code = actix_web::http::StatusCode::from_u16(response.status).map_err(|e| {
        (
            anyhow::Error::from(e),
            response.matched_route.clone(),
            pending_meta.clone(),
        )
    })?;
    let mut builder = HttpResponse::build(status_code);

    let has_content_type = response
        .headers
        .keys()
        .any(|k| k.eq_ignore_ascii_case("content-type"));
    let has_cache_control = response
        .headers
        .keys()
        .any(|k| k.eq_ignore_ascii_case("cache-control"));

    for (k, v) in response.headers {
        builder.insert_header((k, v));
    }

    let http_resp = if let Some(sse_events) = response.sse_events {
        let count = u64::try_from(sse_events.len()).unwrap_or(u64::MAX);
        Span::current().record("molock.sse.event_count", count);
        record_sse_events(&method, &response.matched_route, count);

        if !has_content_type {
            builder.insert_header((header::CONTENT_TYPE, "text/event-stream"));
        }
        if !has_cache_control {
            builder.insert_header((header::CACHE_CONTROL, "no-cache"));
        }

        let stream = futures::stream::unfold(sse_events.into_iter(), |mut iter| async move {
            let ev = iter.next()?;
            if let Some(d) = ev.delay {
                if !d.is_zero() {
                    tokio::time::sleep(d).await;
                }
            }
            Some((Ok::<_, std::io::Error>(ev.frame), iter))
        });
        builder.streaming(stream)
    } else if let Some(fault) = response.fault {
        let kind = fault.kind_label();
        Span::current().record("molock.fault.type", kind);
        record_fault_injection(&method, &response.matched_route, kind);
        record_error(&method, &response.matched_route, kind);

        let payload = response
            .raw_body
            .or_else(|| response.body.map(web::Bytes::from))
            .unwrap_or_default();
        build_fault_response(builder, fault, payload)
    } else if let Some(raw) = response.raw_body {
        builder.body(raw)
    } else if let Some(text) = response.body {
        builder.body(text)
    } else {
        builder.finish()
    };

    Ok((http_resp, response.matched_route, pending_meta))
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
                proxy: None,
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
                proxy: None,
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
                proxy: None,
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

    #[actix_web::test]
    async fn test_journal_and_state_reset_handlers_directly() {
        use crate::config::types::{Endpoint, Response};

        let config = Config {
            endpoints: vec![Endpoint {
                name: "RetryHook".to_string(),
                method: "POST".to_string(),
                path: "/hook".to_string(),
                stateful: true,
                responses: vec![Response {
                    status: 202,
                    body: Some("{{request_count}}".to_string()),
                    default: true,
                    ..Response::default()
                }],
                ..Endpoint::default()
            }],
            ..Config::default()
        };
        let rule_engine = Arc::new(RuleEngine::new(&config.endpoints));
        let app_state = web::Data::new(AppState::new(config, rule_engine));

        let req = test::TestRequest::post()
            .uri("/hook?src=ci")
            .insert_header(("X-Sig", "sig-1"))
            .to_http_request();
        let resp = request_handler(
            req,
            web::Bytes::from_static(b"{\"ok\":true}"),
            app_state.clone(),
        )
        .await
        .respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(resp.status(), 202);
        let scope = crate::rules::executor::ResponseExecutor::endpoint_state_scope(
            &app_state.config.endpoints[0],
        );
        assert_eq!(
            app_state
                .rule_engine
                .load()
                .state_manager()
                .get_scoped_count(&scope, "unknown"),
            1
        );

        let list_resp = list_requests_handler(
            test::TestRequest::default().to_http_request(),
            web::Query(JournalFilter::default()),
            app_state.clone(),
        )
        .await
        .respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(list_resp.status(), 200);

        let ok_verify = verify_requests_handler(
            test::TestRequest::default().to_http_request(),
            web::Json(VerifyRequest {
                method: Some("POST".to_string()),
                exact: Some(1),
                ..VerifyRequest::default()
            }),
            app_state.clone(),
        )
        .await
        .respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(ok_verify.status(), 200);

        let conflict_verify = verify_requests_handler(
            test::TestRequest::default().to_http_request(),
            web::Json(VerifyRequest {
                method: Some("POST".to_string()),
                exact: Some(5),
                ..VerifyRequest::default()
            }),
            app_state.clone(),
        )
        .await
        .respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(conflict_verify.status(), 409);

        let bad_verify = verify_requests_handler(
            test::TestRequest::default().to_http_request(),
            web::Json(VerifyRequest {
                path_regex: Some("[bad".to_string()),
                ..VerifyRequest::default()
            }),
            app_state.clone(),
        )
        .await
        .respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(bad_verify.status(), 400);

        let reset_resp = reset_state_handler(
            test::TestRequest::default().to_http_request(),
            Some(web::Json(StateResetRequest {
                key: None,
                session: None,
            })),
            app_state.clone(),
        )
        .await
        .respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(reset_resp.status(), 200);
        assert_eq!(
            app_state
                .rule_engine
                .load()
                .state_manager()
                .get_scoped_count(&scope, "unknown"),
            0
        );

        let clear_resp = clear_requests_handler(
            test::TestRequest::default().to_http_request(),
            web::Query(JournalClearQuery::default()),
            app_state.clone(),
        )
        .await
        .respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(clear_resp.status(), 200);
        assert!(app_state.journal.is_empty());
    }

    #[actix_web::test]
    async fn test_request_handler_correlates_request_id_and_rejects_invalid_incoming() {
        use crate::config::types::{CallbackConfig, Endpoint, Response};
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let cb_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/corr-cb"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&cb_server)
            .await;

        let config = Config {
            endpoints: vec![
                Endpoint {
                    name: "Correlate".to_string(),
                    method: "GET".to_string(),
                    path: "/correlate".to_string(),
                    responses: vec![Response {
                        status: 200,
                        body: Some(r#"{"request_id":"{{request_id}}"}"#.to_string()),
                        default: true,
                        callbacks: vec![CallbackConfig {
                            url: format!("{}/corr-cb", cb_server.uri()),
                            method: "POST".to_string(),
                            headers: HashMap::from([(
                                "X-Corr".to_string(),
                                "{{request_id}}".to_string(),
                            )]),
                            body: Some("{{request_id}}".to_string()),
                            ..CallbackConfig::default()
                        }],
                        ..Response::default()
                    }],
                    ..Endpoint::default()
                },
                Endpoint {
                    name: "HeaderMatchOnRaw".to_string(),
                    method: "GET".to_string(),
                    path: "/raw-hdr".to_string(),
                    headers_regex: Some(HashMap::from([(
                        "X-Request-ID".to_string(),
                        "^bad\\s+id$".to_string(),
                    )])),
                    responses: vec![Response {
                        status: 200,
                        body: Some(r#"{"request_id":"{{request_id}}"}"#.to_string()),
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

        // 1. Valid client-supplied X-Request-ID is reused across response header, body, journal, and callback
        let req1 = test::TestRequest::get()
            .uri("/correlate")
            .insert_header(("X-Request-ID", "client-corr-123"))
            .to_http_request();
        let resp1 = request_handler(req1, web::Bytes::new(), app_state.clone())
            .await
            .respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(resp1.status(), 200);
        assert_eq!(
            resp1
                .headers()
                .get("x-request-id")
                .and_then(|v| v.to_str().ok()),
            Some("client-corr-123")
        );
        let body1 = actix_web::body::to_bytes(resp1.into_body())
            .await
            .ok()
            .unwrap();
        let json1: serde_json::Value = serde_json::from_slice(&body1).unwrap();
        assert_eq!(json1["request_id"], "client-corr-123");

        // 2. Missing X-Request-ID generates one shared UUID across header, body, and journal
        let req2 = test::TestRequest::get().uri("/correlate").to_http_request();
        let resp2 = request_handler(req2, web::Bytes::new(), app_state.clone())
            .await
            .respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(resp2.status(), 200);
        let hdr2 = resp2
            .headers()
            .get("x-request-id")
            .and_then(|v| v.to_str().ok())
            .unwrap()
            .to_string();
        assert!(uuid::Uuid::parse_str(&hdr2).is_ok());
        let body2 = actix_web::body::to_bytes(resp2.into_body())
            .await
            .ok()
            .unwrap();
        let json2: serde_json::Value = serde_json::from_slice(&body2).unwrap();
        assert_eq!(json2["request_id"], hdr2);

        // 3. Invalid X-Request-ID (too long / whitespace / non-ASCII) never leaks into ResponseExecutor,
        //    while raw headers remain untouched for headers_regex matching
        let long_id = "x".repeat(129);
        for invalid in ["", "   ", long_id.as_str(), "bad-é"] {
            let req = test::TestRequest::get()
                .uri("/correlate")
                .insert_header(("X-Request-ID", invalid))
                .to_http_request();
            let resp = request_handler(req, web::Bytes::new(), app_state.clone())
                .await
                .respond_to(&test::TestRequest::default().to_http_request());
            let hdr = resp
                .headers()
                .get("x-request-id")
                .and_then(|v| v.to_str().ok())
                .unwrap()
                .to_string();
            assert!(uuid::Uuid::parse_str(&hdr).is_ok(), "invalid={invalid:?}");
            let b = actix_web::body::to_bytes(resp.into_body())
                .await
                .ok()
                .unwrap();
            let j: serde_json::Value = serde_json::from_slice(&b).unwrap();
            assert_eq!(j["request_id"], hdr);
        }

        // Wait for callbacks and verify correlation IDs
        app_state
            .callback_dispatcher
            .drain(Duration::from_secs(2))
            .await;
        let entries = app_state.journal.query(&JournalFilter::default());
        assert_eq!(entries.last().unwrap().id, "client-corr-123");
        let cb_reqs = cb_server.received_requests().await.unwrap();
        assert!(cb_reqs.iter().any(|r| {
            r.headers.get("x-corr").and_then(|v| v.to_str().ok()) == Some("client-corr-123")
                && r.body == b"client-corr-123"
        }));
        assert!(cb_reqs.iter().any(|r| {
            r.headers.get("x-corr").and_then(|v| v.to_str().ok()) == Some(hdr2.as_str())
                && r.body == hdr2.as_bytes()
        }));

        // Raw invalid header (whitespace-only vs spaces) still matches headers_regex if configured
        let req_raw = test::TestRequest::get()
            .uri("/raw-hdr")
            .insert_header(("X-Request-ID", "bad   id"))
            .to_http_request();
        let resp_raw = request_handler(req_raw, web::Bytes::new(), app_state)
            .await
            .respond_to(&test::TestRequest::default().to_http_request());
        assert_eq!(resp_raw.status(), 200);
    }
}
