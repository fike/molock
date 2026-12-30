// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

//! Native Model Context Protocol (MCP) JSON-RPC 2.0 server for Molock.
//!
//! Supports two transports:
//! - **Stdio (`molock mcp [--admin-url <url>]`)**: offline tools directly on local files or inline
//!   YAML/OpenAPI specs, plus live runtime tools proxied to a running Molock Admin API when
//!   `--admin-url` (or `MOLOCK_ADMIN_URL`) is configured.
//! - **Streamable HTTP/SSE (`{admin_prefix}/mcp` and `/mcp` on `admin_port`)**: operates directly
//!   on the live [`AppState`] with strict `CWE-22` filesystem prohibitions.

pub mod agent_pack;
pub mod http;
pub mod stdio;
pub mod tools;

use crate::config::Endpoint;
use crate::server::app::AppState;
use crate::server::journal::{JournalEntry, JournalFilter, VerifyRequest, VerifyResponse};
use crate::server::openapi::{
    DynamicStubDeleteResponse, DynamicStubResponse, EndpointListResponse, JournalListResponse,
    StateResetRequest, StateResetResponse,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

/// Default MCP protocol version advertised by Molock when negotiating with clients.
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

/// MCP protocol versions supported by this server implementation.
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// Maximum allowed byte size of an incoming MCP JSON-RPC request frame (1 MiB).
pub const MAX_MCP_REQUEST_BYTES: usize = 1024 * 1024;

/// Maximum allowed byte size of an MCP tool response payload (256 KiB).
pub const MAX_MCP_TOOL_RESULT_BYTES: usize = 256 * 1024;

/// Maximum allowed byte size of inline YAML or OpenAPI spec inputs (512 KiB).
pub const MAX_MCP_INLINE_YAML_BYTES: usize = 512 * 1024;

/// Maximum `limit` accepted by `molock_query_requests`.
pub const MAX_MCP_QUERY_LIMIT: usize = 200;

/// Default `limit` applied by `molock_query_requests` when omitted.
pub const DEFAULT_MCP_QUERY_LIMIT: usize = 50;

/// Replacement string substituted for redacted sensitive HTTP headers in MCP responses.
pub const REDACTED_HEADER_VALUE: &str = "<REDACTED>";

/// JSON-RPC 2.0 error code for invalid JSON payloads.
pub const JSONRPC_PARSE_ERROR: i32 = -32700;

/// JSON-RPC 2.0 error code for malformed or oversized request envelopes.
pub const JSONRPC_INVALID_REQUEST: i32 = -32600;

/// JSON-RPC 2.0 error code for unknown RPC methods.
pub const JSONRPC_METHOD_NOT_FOUND: i32 = -32601;

/// JSON-RPC 2.0 error code for invalid method parameters or unknown tool names.
pub const JSONRPC_INVALID_PARAMS: i32 = -32602;

/// JSON-RPC 2.0 error code for unexpected internal server failures.
pub const JSONRPC_INTERNAL_ERROR: i32 = -32603;

const SENSITIVE_HEADER_EXACT: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "x-api-key",
    "api-key",
    "x-auth-token",
    "x-access-token",
    "x-csrf-token",
    "x-xsrf-token",
    "x-secret",
    "x-session-token",
];

const SENSITIVE_HEADER_SUBSTRINGS: &[&str] = &[
    "token",
    "secret",
    "password",
    "passwd",
    "credential",
    "api-key",
    "apikey",
    "auth",
];

const ADMIN_HTTP_TIMEOUT_SECS: u64 = 15;

const MCP_INSTRUCTIONS: &str = "Use Molock MCP tools to validate Molock YAML configs, import OpenAPI 3.x specs, inspect effective endpoint precedence, query or verify captured requests (sensitive headers are redacted), reset stateful counters, and manage ephemeral dynamic stubs.";

/// Incoming JSON-RPC 2.0 request or notification envelope.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    /// Must equal `"2.0"`.
    pub jsonrpc: String,
    /// Request identifier; omitted for notifications.
    #[serde(default)]
    pub id: Option<Value>,
    /// Target RPC method name.
    pub method: String,
    /// Optional structured parameters object.
    #[serde(default)]
    pub params: Option<Value>,
}

/// JSON-RPC 2.0 error object returned on protocol-level failures.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct JsonRpcError {
    /// Numeric JSON-RPC 2.0 error code.
    pub code: i32,
    /// Human-readable error summary.
    pub message: String,
    /// Optional structured error details.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl JsonRpcError {
    /// Creates a new [`JsonRpcError`] with no extra `data` field.
    #[must_use]
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
}

/// Outgoing JSON-RPC 2.0 response envelope.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    /// Always `"2.0"`.
    pub jsonrpc: String,
    /// Matching request identifier (or `Value::Null` when unrecoverable).
    pub id: Value,
    /// Successful result payload when `error` is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Error object when `result` is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

impl JsonRpcResponse {
    /// Builds a successful JSON-RPC 2.0 response.
    #[must_use]
    pub fn success(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            result: Some(result),
            error: None,
        }
    }

    /// Builds an error JSON-RPC 2.0 response.
    #[must_use]
    pub fn error(id: Value, error: JsonRpcError) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            result: None,
            error: Some(error),
        }
    }
}

/// Returns `true` if HTTP header `name` may carry secrets or credentials and must be redacted.
#[must_use]
pub fn is_sensitive_header(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    SENSITIVE_HEADER_EXACT.iter().any(|exact| lower == *exact)
        || SENSITIVE_HEADER_SUBSTRINGS
            .iter()
            .any(|needle| lower.contains(needle))
}

/// Replaces values of sensitive headers in `headers` with [`REDACTED_HEADER_VALUE`].
pub fn redact_headers_map(headers: &mut HashMap<String, String>) {
    for (name, value) in headers.iter_mut() {
        if is_sensitive_header(name) {
            value.clear();
            value.push_str(REDACTED_HEADER_VALUE);
        }
    }
}

/// Redacts sensitive headers in a captured [`JournalEntry`] before exposing it via MCP.
pub fn redact_journal_entry(entry: &mut JournalEntry) {
    redact_headers_map(&mut entry.headers);
}

/// Validates and normalizes an `--admin-url` base URL for stdio proxying.
///
/// Requires an `http://` or `https://` scheme with a non-empty host, rejects query strings
/// and fragments, and strips any trailing `/` characters from the path.
///
/// # Errors
///
/// Returns an error if `raw` cannot be parsed as a URL, uses a non-HTTP(S) scheme, lacks
/// a host, or includes a query string or fragment.
pub fn normalize_admin_url(raw: &str) -> anyhow::Result<reqwest::Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        anyhow::bail!("--admin-url cannot be empty");
    }

    let mut url = reqwest::Url::parse(trimmed)
        .map_err(|err| anyhow::anyhow!("Invalid --admin-url '{trimmed}': {err}"))?;

    if !matches!(url.scheme(), "http" | "https") {
        anyhow::bail!(
            "Unsupported scheme '{}' in --admin-url '{trimmed}' (expected http or https)",
            url.scheme()
        );
    }
    if url.host_str().is_none() {
        anyhow::bail!("--admin-url '{trimmed}' must include a host");
    }
    if url.query().is_some() || url.fragment().is_some() {
        anyhow::bail!("--admin-url '{trimmed}' must not contain query parameters or fragments");
    }

    let normalized_path = url.path().trim_end_matches('/').to_string();
    url.set_path(&normalized_path);
    Ok(url)
}

/// Hardened HTTP client used by `molock mcp --admin-url <url>` to proxy live runtime tools.
#[derive(Debug, Clone)]
pub struct AdminHttpClient {
    base_url: reqwest::Url,
    client: reqwest::Client,
}

impl AdminHttpClient {
    /// Creates a new [`AdminHttpClient`] targeting `raw_url`.
    ///
    /// Disables HTTP redirects and applies a bounded 15-second request timeout.
    ///
    /// # Errors
    ///
    /// Returns an error if `raw_url` fails [`normalize_admin_url`] or TLS client initialization fails.
    pub fn new(raw_url: &str) -> anyhow::Result<Self> {
        let base_url = normalize_admin_url(raw_url)?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(ADMIN_HTTP_TIMEOUT_SECS))
            .build()
            .map_err(|err| anyhow::anyhow!("Failed to build MCP admin HTTP client: {err}"))?;
        Ok(Self { base_url, client })
    }

    /// Returns the normalized base URL configured for this client.
    #[must_use]
    pub const fn base_url(&self) -> &reqwest::Url {
        &self.base_url
    }

    fn url_with_segments(&self, segments: &[&str]) -> Result<reqwest::Url, String> {
        let mut url = self.base_url.clone();
        {
            let mut path_segments = url
                .path_segments_mut()
                .map_err(|()| "Admin base URL cannot be extended with path segments".to_string())?;
            path_segments.pop_if_empty();
            for segment in segments {
                path_segments.push(segment);
            }
        }
        Ok(url)
    }

    async fn read_error_body(resp: reqwest::Response) -> String {
        let status = resp.status();
        match resp.text().await {
            Ok(body) if !body.trim().is_empty() => format!("Admin API returned {status}: {body}"),
            _ => format!("Admin API returned {status}"),
        }
    }

    /// Calls `GET {base}/endpoints`.
    ///
    /// # Errors
    ///
    /// Returns an error message on network failure, non-2xx HTTP status, or JSON decode failure.
    pub async fn list_endpoints(&self) -> Result<EndpointListResponse, String> {
        let url = self.url_with_segments(&["endpoints"])?;
        let resp = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|err| format!("Failed to reach Molock Admin API: {err}"))?;
        if !resp.status().is_success() {
            return Err(Self::read_error_body(resp).await);
        }
        resp.json::<EndpointListResponse>()
            .await
            .map_err(|err| format!("Failed to decode endpoint list response: {err}"))
    }

    /// Calls `GET {base}/requests` with query filters.
    ///
    /// # Errors
    ///
    /// Returns an error message on network failure, non-2xx HTTP status, or JSON decode failure.
    pub async fn query_requests(
        &self,
        filter: &JournalFilter,
    ) -> Result<JournalListResponse, String> {
        let mut url = self.url_with_segments(&["requests"])?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(ref method) = filter.method {
                pairs.append_pair("method", method);
            }
            if let Some(ref path) = filter.path {
                pairs.append_pair("path", path);
            }
            if let Some(ref endpoint) = filter.endpoint {
                pairs.append_pair("endpoint", endpoint);
            }
            if let Some(matched) = filter.matched {
                pairs.append_pair("matched", if matched { "true" } else { "false" });
            }
            if let Some(limit) = filter.limit {
                pairs.append_pair("limit", &limit.to_string());
            }
            if let Some(ref session) = filter.session {
                pairs.append_pair("session", session);
            }
        }
        let resp = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|err| format!("Failed to reach Molock Admin API: {err}"))?;
        if !resp.status().is_success() {
            return Err(Self::read_error_body(resp).await);
        }
        resp.json::<JournalListResponse>()
            .await
            .map_err(|err| format!("Failed to decode request journal response: {err}"))
    }

    /// Calls `POST {base}/requests/verify`, parsing both `200 OK` and `409 Conflict` into [`VerifyResponse`].
    ///
    /// # Errors
    ///
    /// Returns an error message on network failure, unexpected HTTP status, or JSON decode failure.
    pub async fn verify_requests(&self, req: &VerifyRequest) -> Result<VerifyResponse, String> {
        let url = self.url_with_segments(&["requests", "verify"])?;
        let resp = self
            .client
            .post(url)
            .json(req)
            .send()
            .await
            .map_err(|err| format!("Failed to reach Molock Admin API: {err}"))?;
        let status = resp.status();
        if status == reqwest::StatusCode::OK || status == reqwest::StatusCode::CONFLICT {
            return resp
                .json::<VerifyResponse>()
                .await
                .map_err(|err| format!("Failed to decode verify response: {err}"));
        }
        Err(Self::read_error_body(resp).await)
    }

    /// Calls `POST {base}/state/reset`.
    ///
    /// # Errors
    ///
    /// Returns an error message on network failure, non-2xx HTTP status, or JSON decode failure.
    pub async fn reset_state(&self, req: &StateResetRequest) -> Result<StateResetResponse, String> {
        let url = self.url_with_segments(&["state", "reset"])?;
        let resp = self
            .client
            .post(url)
            .json(req)
            .send()
            .await
            .map_err(|err| format!("Failed to reach Molock Admin API: {err}"))?;
        if !resp.status().is_success() {
            return Err(Self::read_error_body(resp).await);
        }
        resp.json::<StateResetResponse>()
            .await
            .map_err(|err| format!("Failed to decode state reset response: {err}"))
    }

    /// Calls `PUT {base}/endpoints/{name}`, accepting both `200 OK` and `201 Created`.
    ///
    /// # Errors
    ///
    /// Returns an error message on network failure, non-2xx HTTP status, or JSON decode failure.
    pub async fn upsert_stub(
        &self,
        name: &str,
        endpoint: &Endpoint,
    ) -> Result<DynamicStubResponse, String> {
        let url = self.url_with_segments(&["endpoints", name])?;
        let resp = self
            .client
            .put(url)
            .json(endpoint)
            .send()
            .await
            .map_err(|err| format!("Failed to reach Molock Admin API: {err}"))?;
        if !resp.status().is_success() {
            return Err(Self::read_error_body(resp).await);
        }
        resp.json::<DynamicStubResponse>()
            .await
            .map_err(|err| format!("Failed to decode dynamic stub response: {err}"))
    }

    /// Calls `DELETE {base}/endpoints/{name}`.
    ///
    /// # Errors
    ///
    /// Returns an error message on network failure, non-2xx HTTP status, or JSON decode failure.
    pub async fn delete_stub(&self, name: &str) -> Result<DynamicStubDeleteResponse, String> {
        let url = self.url_with_segments(&["endpoints", name])?;
        let resp = self
            .client
            .delete(url)
            .send()
            .await
            .map_err(|err| format!("Failed to reach Molock Admin API: {err}"))?;
        if !resp.status().is_success() {
            return Err(Self::read_error_body(resp).await);
        }
        resp.json::<DynamicStubDeleteResponse>()
            .await
            .map_err(|err| format!("Failed to decode delete stub response: {err}"))
    }
}

/// Execution backend powering an [`McpServer`] instance.
#[derive(Clone)]
pub enum McpBackend {
    /// Local stdio transport with optional HTTP proxy to a running Molock Admin API.
    Stdio {
        /// Optional Admin API proxy client configured via `--admin-url` / `MOLOCK_ADMIN_URL`.
        admin_client: Option<AdminHttpClient>,
    },
    /// Embedded HTTP/SSE transport operating directly on the live server [`AppState`].
    Live(Box<AppState>),
}

impl McpBackend {
    /// Returns `true` when local filesystem reads/writes are permitted (stdio mode only).
    #[must_use]
    pub const fn allow_filesystem(&self) -> bool {
        matches!(self, Self::Stdio { .. })
    }
}

/// Transport-agnostic MCP JSON-RPC 2.0 protocol dispatcher.
#[derive(Clone)]
pub struct McpServer {
    backend: McpBackend,
}

impl McpServer {
    /// Builds an MCP server configured for stdio transport.
    ///
    /// # Errors
    ///
    /// Returns an error if `admin_url` is provided and fails URL validation or client construction.
    pub fn stdio(admin_url: Option<&str>) -> anyhow::Result<Self> {
        let admin_client = admin_url.map(AdminHttpClient::new).transpose()?;
        Ok(Self {
            backend: McpBackend::Stdio { admin_client },
        })
    }

    /// Builds an MCP server bound directly to a live Molock [`AppState`] (HTTP/SSE transport).
    #[must_use]
    pub fn live(state: AppState) -> Self {
        Self {
            backend: McpBackend::Live(Box::new(state)),
        }
    }

    /// Returns a reference to the backing [`McpBackend`].
    #[must_use]
    pub const fn backend(&self) -> &McpBackend {
        &self.backend
    }

    /// Parses and dispatches a raw JSON-RPC 2.0 payload string.
    ///
    /// Returns `None` for notifications (requests without an `id`).
    pub async fn handle_json_str(&self, raw: &str) -> Option<JsonRpcResponse> {
        let value: Value = match serde_json::from_str(raw) {
            Ok(v) => v,
            Err(err) => {
                return Some(JsonRpcResponse::error(
                    Value::Null,
                    JsonRpcError::new(JSONRPC_PARSE_ERROR, format!("Parse error: {err}")),
                ));
            }
        };
        self.handle_value(value).await
    }

    /// Validates and dispatches a parsed JSON-RPC 2.0 [`Value`].
    ///
    /// Returns `None` for notifications (requests without an `id`).
    pub async fn handle_value(&self, value: Value) -> Option<JsonRpcResponse> {
        if !value.is_object() {
            return Some(JsonRpcResponse::error(
                Value::Null,
                JsonRpcError::new(
                    JSONRPC_INVALID_REQUEST,
                    "Invalid Request: expected a JSON object",
                ),
            ));
        }

        let request: JsonRpcRequest = match serde_json::from_value(value) {
            Ok(req) => req,
            Err(err) => {
                return Some(JsonRpcResponse::error(
                    Value::Null,
                    JsonRpcError::new(JSONRPC_INVALID_REQUEST, format!("Invalid Request: {err}")),
                ));
            }
        };

        self.handle_request(request).await
    }

    /// Validates and dispatches a deserialized [`JsonRpcRequest`].
    ///
    /// Returns `None` for notifications (requests without an `id`).
    pub async fn handle_request(&self, request: JsonRpcRequest) -> Option<JsonRpcResponse> {
        if request.jsonrpc != "2.0" {
            let id = request.id.unwrap_or(Value::Null);
            return Some(JsonRpcResponse::error(
                id,
                JsonRpcError::new(
                    JSONRPC_INVALID_REQUEST,
                    "Invalid Request: 'jsonrpc' must be '2.0'",
                ),
            ));
        }

        let id = request.id?;

        match request.method.as_str() {
            "initialize" => Some(Self::handle_initialize(id, request.params.as_ref())),
            "ping" => Some(JsonRpcResponse::success(id, json!({}))),
            "tools/list" => Some(JsonRpcResponse::success(
                id,
                json!({ "tools": tools::tool_definitions() }),
            )),
            "tools/call" => Some(self.handle_tools_call(id, request.params).await),
            other => Some(JsonRpcResponse::error(
                id,
                JsonRpcError::new(
                    JSONRPC_METHOD_NOT_FOUND,
                    format!("Method not found: {other}"),
                ),
            )),
        }
    }

    fn handle_initialize(id: Value, params: Option<&Value>) -> JsonRpcResponse {
        let requested_version = params
            .and_then(|p| p.get("protocolVersion"))
            .and_then(Value::as_str);

        let negotiated_version = match requested_version {
            Some(v) if SUPPORTED_PROTOCOL_VERSIONS.contains(&v) => v,
            _ => MCP_PROTOCOL_VERSION,
        };

        JsonRpcResponse::success(
            id,
            json!({
                "protocolVersion": negotiated_version,
                "capabilities": {
                    "tools": {
                        "listChanged": false
                    }
                },
                "serverInfo": {
                    "name": "molock",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "instructions": MCP_INSTRUCTIONS
            }),
        )
    }

    async fn handle_tools_call(&self, id: Value, params: Option<Value>) -> JsonRpcResponse {
        let Some(params_obj) = params.and_then(|p| p.as_object().cloned()) else {
            return JsonRpcResponse::error(
                id,
                JsonRpcError::new(
                    JSONRPC_INVALID_PARAMS,
                    "Invalid params: 'tools/call' expects an object with 'name'",
                ),
            );
        };

        let Some(tool_name) = params_obj
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
        else {
            return JsonRpcResponse::error(
                id,
                JsonRpcError::new(
                    JSONRPC_INVALID_PARAMS,
                    "Invalid params: missing or empty tool 'name'",
                ),
            );
        };

        let arguments = params_obj
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        match tools::execute_tool(&self.backend, tool_name, arguments).await {
            Ok(result) => match serde_json::to_value(result) {
                Ok(val) => JsonRpcResponse::success(id, val),
                Err(err) => JsonRpcResponse::error(
                    id,
                    JsonRpcError::new(
                        JSONRPC_INTERNAL_ERROR,
                        format!("Failed to serialize tool result: {err}"),
                    ),
                ),
            },
            Err(err) => JsonRpcResponse::error(id, err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_admin_url_validation_and_trailing_slash() {
        let u1 = normalize_admin_url("http://127.0.0.1:8080/__molock/").unwrap();
        assert_eq!(u1.as_str(), "http://127.0.0.1:8080/__molock");

        let u2 = normalize_admin_url("https://molock.internal:9091///").unwrap();
        assert_eq!(u2.as_str(), "https://molock.internal:9091/");

        assert!(normalize_admin_url("").is_err());
        assert!(normalize_admin_url("ftp://127.0.0.1:8080").is_err());
        assert!(normalize_admin_url("http://127.0.0.1:8080?x=1").is_err());
        assert!(normalize_admin_url("http://127.0.0.1:8080#frag").is_err());
        assert!(normalize_admin_url("not-a-url").is_err());
    }

    #[test]
    fn test_admin_client_encodes_stub_path_segments() {
        let client = AdminHttpClient::new("http://127.0.0.1:8080/__molock/").unwrap();
        let url = client
            .url_with_segments(&["endpoints", "../evil/name"])
            .unwrap();
        assert_eq!(
            url.as_str(),
            "http://127.0.0.1:8080/__molock/endpoints/..%2Fevil%2Fname"
        );
    }

    #[test]
    fn test_sensitive_header_redaction() {
        for sensitive in [
            "Authorization",
            "proxy-authorization",
            "Cookie",
            "Set-Cookie",
            "X-Api-Key",
            "api-key",
            "X-Auth-Token",
            "X-Access-Token",
            "X-CSRF-Token",
            "X-Secret-Header",
            "X-Db-Password",
            "X-Custom-Credential",
        ] {
            assert!(
                is_sensitive_header(sensitive),
                "expected '{sensitive}' to be sensitive"
            );
        }

        for safe in [
            "X-Molock-Session",
            "Content-Type",
            "Accept",
            "User-Agent",
            "X-Request-ID",
            "X-Trace",
            "Host",
            "Origin",
        ] {
            assert!(
                !is_sensitive_header(safe),
                "expected '{safe}' NOT to be sensitive"
            );
        }

        let mut headers = HashMap::from([
            (
                "authorization".to_string(),
                "Bearer test-secret-token".to_string(),
            ),
            ("x-api-key".to_string(), "test-api-key-123".to_string()),
            ("x-trace".to_string(), "trace-42".to_string()),
        ]);
        redact_headers_map(&mut headers);
        assert_eq!(headers["authorization"], REDACTED_HEADER_VALUE);
        assert_eq!(headers["x-api-key"], REDACTED_HEADER_VALUE);
        assert_eq!(headers["x-trace"], "trace-42");
    }

    #[tokio::test]
    async fn test_jsonrpc_dispatch_lifecycle_and_errors() {
        let server = McpServer::stdio(None).unwrap();

        // Parse error
        let parse_err = server.handle_json_str("{bad json").await.unwrap();
        assert_eq!(parse_err.error.unwrap().code, JSONRPC_PARSE_ERROR);

        // Non-object request
        let non_obj = server.handle_json_str("[1,2,3]").await.unwrap();
        assert_eq!(non_obj.error.unwrap().code, JSONRPC_INVALID_REQUEST);

        // Wrong jsonrpc version
        let bad_ver = server
            .handle_json_str(r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#)
            .await
            .unwrap();
        assert_eq!(bad_ver.error.unwrap().code, JSONRPC_INVALID_REQUEST);

        // Initialize negotiates supported client version
        let init = server
            .handle_json_str(
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
            )
            .await
            .unwrap();
        assert_eq!(init.result.unwrap()["protocolVersion"], "2024-11-05");

        // Initialize falls back for unknown version
        let init_fb = server
            .handle_json_str(
                r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#,
            )
            .await
            .unwrap();
        assert_eq!(
            init_fb.result.unwrap()["protocolVersion"],
            MCP_PROTOCOL_VERSION
        );

        // Notification produces no response
        assert!(server
            .handle_json_str(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .await
            .is_none());

        // Ping
        let ping = server
            .handle_json_str(r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#)
            .await
            .unwrap();
        assert_eq!(ping.result.unwrap(), json!({}));

        // Method not found
        let missing = server
            .handle_json_str(r#"{"jsonrpc":"2.0","id":4,"method":"unknown/op"}"#)
            .await
            .unwrap();
        assert_eq!(missing.error.unwrap().code, JSONRPC_METHOD_NOT_FOUND);

        // Malformed tools/call params
        let bad_call = server
            .handle_json_str(r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{}}"#)
            .await
            .unwrap();
        assert_eq!(bad_call.error.unwrap().code, JSONRPC_INVALID_PARAMS);

        // Unknown tool name
        let unknown_tool = server
            .handle_json_str(
                r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"does_not_exist"}}"#,
            )
            .await
            .unwrap();
        assert_eq!(unknown_tool.error.unwrap().code, JSONRPC_INVALID_PARAMS);
    }
}
