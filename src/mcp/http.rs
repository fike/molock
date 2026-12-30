// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

//! Streamable HTTP/SSE MCP endpoint handlers mounted at `{admin_prefix}/mcp` (and `/mcp` on `admin_port`).

use crate::mcp::{
    JsonRpcError, JsonRpcRequest, JsonRpcResponse, McpServer, JSONRPC_INVALID_REQUEST,
    JSONRPC_PARSE_ERROR, MAX_MCP_REQUEST_BYTES,
};
use crate::server::app::AppState;
use actix_web::error::{InternalError, JsonPayloadError};
use actix_web::{http::header, web, HttpRequest, HttpResponse, Responder};
use serde_json::Value;

const MCP_SESSION_HEADER: &str = "Mcp-Session-Id";

/// Builds the bounded Actix JSON extractor configuration for MCP HTTP endpoints.
///
/// Enforces [`MAX_MCP_REQUEST_BYTES`] during extraction and maps payload errors to
/// JSON-RPC 2.0 responses (`413` / `-32600` on overflow, `400` / `-32600` on schema
/// mismatch, and `400` / `-32700` on malformed JSON).
#[must_use]
pub fn mcp_json_config() -> web::JsonConfig {
    web::JsonConfig::default()
        .limit(MAX_MCP_REQUEST_BYTES)
        .content_type_required(false)
        .error_handler(|err, _req| {
            let response = match err {
                JsonPayloadError::OverflowKnownLength { .. }
                | JsonPayloadError::Overflow { .. } => {
                    let rpc_err = JsonRpcResponse::error(
                        Value::Null,
                        JsonRpcError::new(
                            JSONRPC_INVALID_REQUEST,
                            format!(
                                "Invalid Request: payload exceeds {MAX_MCP_REQUEST_BYTES} bytes"
                            ),
                        ),
                    );
                    HttpResponse::PayloadTooLarge().json(rpc_err)
                }
                JsonPayloadError::Deserialize(ref de) if de.is_data() => {
                    let rpc_err = JsonRpcResponse::error(
                        Value::Null,
                        JsonRpcError::new(
                            JSONRPC_INVALID_REQUEST,
                            format!("Invalid Request: {de}"),
                        ),
                    );
                    HttpResponse::BadRequest().json(rpc_err)
                }
                ref other => {
                    let rpc_err = JsonRpcResponse::error(
                        Value::Null,
                        JsonRpcError::new(JSONRPC_PARSE_ERROR, format!("Parse error: {other}")),
                    );
                    HttpResponse::BadRequest().json(rpc_err)
                }
            };
            InternalError::from_response(err, response).into()
        })
}

fn prefers_sse(req: &HttpRequest) -> bool {
    let accept = req
        .headers()
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    accept.contains("text/event-stream") && !accept.contains("application/json")
}

fn accepts_sse(req: &HttpRequest) -> bool {
    req.headers()
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .contains("text/event-stream")
}

/// Handles MCP JSON-RPC 2.0 requests over Streamable HTTP (`POST /__molock/mcp`).
///
/// Responds with `application/json` by default, or `text/event-stream` (`event: message`)
/// when the client sends `Accept: text/event-stream` without `application/json`.
/// Notifications receive `202 Accepted`.
#[utoipa::path(
    post,
    path = "/__molock/mcp",
    request_body(
        content = serde_json::Value,
        description = "JSON-RPC 2.0 MCP request or notification payload"
    ),
    responses(
        (status = 200, description = "JSON-RPC 2.0 response (JSON or SSE stream)"),
        (status = 202, description = "Notification accepted"),
        (status = 400, description = "Malformed JSON-RPC payload"),
        (status = 413, description = "Payload exceeds MAX_MCP_REQUEST_BYTES")
    )
)]
pub async fn mcp_post_handler(
    req: HttpRequest,
    payload: web::Json<JsonRpcRequest>,
    data: web::Data<AppState>,
) -> impl Responder {
    let request = payload.into_inner();
    let is_initialize = request.method == "initialize";

    let session_id = if is_initialize {
        req.headers()
            .get(MCP_SESSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| crate::rules::is_valid_session_id(s))
            .map_or_else(|| uuid::Uuid::new_v4().to_string(), str::to_string)
            .into()
    } else {
        None
    };

    let server = McpServer::live(data.get_ref().clone());
    let Some(response) = server.handle_request(request).await else {
        return HttpResponse::Accepted().finish();
    };

    let mut builder = HttpResponse::Ok();
    if let Some(sid) = session_id {
        builder.insert_header((MCP_SESSION_HEADER, sid));
    }

    if prefers_sse(&req) {
        let payload = serde_json::to_string(&response).unwrap_or_default();
        return builder
            .insert_header((header::CONTENT_TYPE, "text/event-stream"))
            .insert_header((header::CACHE_CONTROL, "no-cache"))
            .insert_header(("X-Accel-Buffering", "no"))
            .body(format!("event: message\ndata: {payload}\n\n"));
    }

    builder.json(response)
}

/// Opens a lightweight SSE readiness probe for Streamable HTTP MCP clients (`GET /__molock/mcp`).
#[utoipa::path(
    get,
    path = "/__molock/mcp",
    responses(
        (status = 200, description = "SSE readiness event stream", content_type = "text/event-stream"),
        (status = 405, description = "Client did not request text/event-stream")
    )
)]
pub async fn mcp_get_handler(req: HttpRequest) -> impl Responder {
    if accepts_sse(&req) {
        return HttpResponse::Ok()
            .insert_header((header::CONTENT_TYPE, "text/event-stream"))
            .insert_header((header::CACHE_CONTROL, "no-cache"))
            .insert_header(("X-Accel-Buffering", "no"))
            .body(
                "event: ready\ndata: {\"server\":\"molock\",\"transport\":\"streamable-http\"}\n\n",
            );
    }

    HttpResponse::MethodNotAllowed()
        .insert_header((header::ALLOW, "POST, GET, DELETE"))
        .finish()
}

/// Terminates a stateless Streamable HTTP MCP session (`DELETE /__molock/mcp`).
#[utoipa::path(
    delete,
    path = "/__molock/mcp",
    responses(
        (status = 204, description = "MCP session closed")
    )
)]
pub async fn mcp_delete_handler() -> impl Responder {
    HttpResponse::NoContent().finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::rules::RuleEngine;
    use actix_web::{test, App};
    use std::sync::Arc;

    #[actix_web::test]
    async fn test_mcp_http_handlers_json_sse_errors_and_delete() {
        let cfg = Config::default();
        let state = web::Data::new(AppState::new(cfg, Arc::new(RuleEngine::new(&[]))));
        let app = test::init_service(
            App::new()
                .app_data(state)
                .app_data(web::PayloadConfig::default().limit(MAX_MCP_REQUEST_BYTES + 128))
                .service(
                    web::resource("/__molock/mcp")
                        .app_data(mcp_json_config())
                        .route(web::post().to(mcp_post_handler))
                        .route(web::get().to(mcp_get_handler))
                        .route(web::delete().to(mcp_delete_handler)),
                ),
        )
        .await;

        // Initialize returns Mcp-Session-Id
        let init_req = test::TestRequest::post()
            .uri("/__molock/mcp")
            .set_payload(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#)
            .to_request();
        let init_resp = test::call_service(&app, init_req).await;
        assert_eq!(init_resp.status(), 200);
        assert!(init_resp.headers().get(MCP_SESSION_HEADER).is_some());

        // SSE response when Accept: text/event-stream
        let sse_req = test::TestRequest::post()
            .uri("/__molock/mcp")
            .insert_header((header::ACCEPT, "text/event-stream"))
            .set_payload(r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#)
            .to_request();
        let sse_resp = test::call_service(&app, sse_req).await;
        assert_eq!(sse_resp.status(), 200);
        assert_eq!(
            sse_resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "text/event-stream"
        );
        let sse_body = test::read_body(sse_resp).await;
        let sse_text = std::str::from_utf8(&sse_body).unwrap();
        assert!(sse_text.starts_with("event: message\ndata: "));
        assert!(sse_text.ends_with("\n\n"));

        // Notification returns 202
        let notif_req = test::TestRequest::post()
            .uri("/__molock/mcp")
            .set_payload(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .to_request();
        let notif_resp = test::call_service(&app, notif_req).await;
        assert_eq!(notif_resp.status(), 202);

        // Malformed JSON returns 400 with JSONRPC_PARSE_ERROR (-32700)
        let bad_req = test::TestRequest::post()
            .uri("/__molock/mcp")
            .set_payload("{not-json")
            .to_request();
        let bad_resp = test::call_service(&app, bad_req).await;
        assert_eq!(bad_resp.status(), 400);
        let bad_json: JsonRpcResponse = test::read_body_json(bad_resp).await;
        assert_eq!(bad_json.error.unwrap().code, JSONRPC_PARSE_ERROR);

        // Non-object JSON returns 400 with JSONRPC_INVALID_REQUEST (-32600)
        let arr_req = test::TestRequest::post()
            .uri("/__molock/mcp")
            .set_payload("[1,2,3]")
            .to_request();
        let arr_resp = test::call_service(&app, arr_req).await;
        assert_eq!(arr_resp.status(), 400);
        let arr_json: JsonRpcResponse = test::read_body_json(arr_resp).await;
        assert_eq!(arr_json.error.unwrap().code, JSONRPC_INVALID_REQUEST);

        // Oversized payload returns 413 with JSONRPC_INVALID_REQUEST (-32600)
        let huge = vec![b'x'; MAX_MCP_REQUEST_BYTES + 1];
        let big_req = test::TestRequest::post()
            .uri("/__molock/mcp")
            .set_payload(huge)
            .to_request();
        let big_resp = test::call_service(&app, big_req).await;
        assert_eq!(big_resp.status(), 413);
        let big_json: JsonRpcResponse = test::read_body_json(big_resp).await;
        assert_eq!(big_json.error.unwrap().code, JSONRPC_INVALID_REQUEST);

        // GET SSE returns 200; non-SSE GET returns 405
        let get_sse = test::TestRequest::get()
            .uri("/__molock/mcp")
            .insert_header((header::ACCEPT, "text/event-stream"))
            .to_request();
        assert_eq!(test::call_service(&app, get_sse).await.status(), 200);

        let get_plain = test::TestRequest::get().uri("/__molock/mcp").to_request();
        assert_eq!(test::call_service(&app, get_plain).await.status(), 405);

        // DELETE returns 204
        let del_req = test::TestRequest::delete()
            .uri("/__molock/mcp")
            .to_request();
        assert_eq!(test::call_service(&app, del_req).await.status(), 204);
    }
}
