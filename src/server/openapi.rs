// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

#![allow(clippy::needless_for_each)]

use crate::server::journal::{JournalEntry, VerifyRequest, VerifyResponse};
use serde::{Deserialize, Serialize};
use utoipa::OpenApi;
use utoipa::ToSchema;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Molock API",
        version = "0.4.1",
        description = "High-performance mock server for CI/CD pipelines and testing"
    ),
    paths(
        request_handler_path,
        crate::server::handlers::health_handler,
        crate::server::handlers::metrics_handler,
        crate::server::handlers::list_requests_handler,
        crate::server::handlers::clear_requests_handler,
        crate::server::handlers::verify_requests_handler,
        crate::server::handlers::reset_state_handler,
        crate::server::handlers::list_endpoints_handler,
        crate::server::handlers::create_endpoint_handler,
        crate::server::handlers::upsert_endpoint_handler,
        crate::server::handlers::delete_endpoint_handler,
        crate::mcp::http::mcp_post_handler,
        crate::mcp::http::mcp_get_handler,
        crate::mcp::http::mcp_delete_handler
    ),
    components(schemas(
        HealthResponse,
        MetricsResponse,
        ErrorResponse,
        JournalEntry,
        JournalListResponse,
        JournalClearResponse,
        VerifyRequest,
        VerifyResponse,
        StateResetRequest,
        StateResetResponse,
        ManagedEndpointInfo,
        EndpointListResponse,
        DynamicStubResponse,
        DynamicStubDeleteResponse
    ))
)]
pub struct ApiDoc;

/// Builds the `OpenAPI` specification with internal `/__molock/*` paths rewritten
/// to the configured `admin_prefix`, or stripped to root-relative paths (`/*`) when
/// `root_relative` is `true` (used on dedicated `admin_port` root routes).
#[must_use]
pub fn build_openapi_spec(admin_prefix: &str, root_relative: bool) -> utoipa::openapi::OpenApi {
    let prefix = crate::server::app::normalize_admin_prefix(admin_prefix);
    let mut openapi = ApiDoc::openapi();
    let original_paths = std::mem::take(&mut openapi.paths.paths);
    for (path, item) in original_paths {
        let rewritten = if let Some(suffix) = path.strip_prefix("/__molock/") {
            if root_relative {
                format!("/{suffix}")
            } else {
                format!("{prefix}/{suffix}")
            }
        } else if path == "/__molock" {
            if root_relative {
                "/".to_string()
            } else {
                prefix.clone()
            }
        } else {
            path
        };
        openapi.paths.paths.insert(rewritten, item);
    }
    openapi
}

/// A placeholder function to provide `OpenAPI` documentation for the catch-all request handler.
#[utoipa::path(
    get,
    path = "/{any:.*}",
    responses(
        (status = 200, description = "Mock response - returns configured mock response"),
        (status = 400, description = "Request body failed schema validation", body = ErrorResponse),
        (status = 404, description = "No matching mock rule found", body = ErrorResponse),
        (status = 500, description = "Internal server error", body = ErrorResponse),
        (status = 502, description = "Upstream proxy error", body = ErrorResponse)
    )
)]
#[allow(dead_code)]
pub const fn request_handler_path() {}

#[derive(ToSchema, Serialize)]
pub struct HealthResponse {
    #[schema(example = "healthy")]
    pub status: String,
}

#[derive(ToSchema, Serialize)]
pub struct MetricsResponse {
    #[schema(example = "# HELP http_server_request_count ...")]
    pub metrics: String,
}

#[derive(ToSchema, Serialize)]
pub struct ErrorResponse {
    #[schema(example = "Internal server error")]
    pub error: String,
    #[schema(example = "550e8400-e29b-41d4-a716-446655440000")]
    pub request_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct JournalListResponse {
    pub total: usize,
    pub requests: Vec<JournalEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct JournalClearResponse {
    pub cleared: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct StateResetRequest {
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StateResetResponse {
    pub reset: bool,
    pub cleared_keys: usize,
}

/// Summary of an active mock endpoint exposed by `GET /__molock/endpoints`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ManagedEndpointInfo {
    pub precedence: usize,
    pub name: String,
    pub method: String,
    pub path: String,
    /// Origin layer (`"dynamic"` or `"base"`).
    pub source: String,
    pub stateful: bool,
    pub has_schema: bool,
    pub response_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_regex: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub header_constraints: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub query_constraints: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_mode: Option<String>,
}

/// Effective routing table returned by `GET /__molock/endpoints`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct EndpointListResponse {
    pub total: usize,
    pub base_count: usize,
    pub dynamic_count: usize,
    pub endpoints: Vec<ManagedEndpointInfo>,
}

/// Response returned after creating or replacing a dynamic runtime stub.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DynamicStubResponse {
    pub name: String,
    pub method: String,
    pub path: String,
    pub source: String,
    pub created: bool,
}

/// Response returned after deleting a dynamic runtime stub.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DynamicStubDeleteResponse {
    pub deleted: bool,
    pub name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_openapi_spec_rewrites_custom_prefix() {
        let spec = build_openapi_spec("/_ctrl/", false);
        assert!(spec.paths.paths.contains_key("/_ctrl/health"));
        assert!(spec.paths.paths.contains_key("/_ctrl/metrics"));
        assert!(spec.paths.paths.contains_key("/_ctrl/requests"));
        assert!(spec.paths.paths.contains_key("/_ctrl/requests/verify"));
        assert!(spec.paths.paths.contains_key("/_ctrl/state/reset"));
        assert!(spec.paths.paths.contains_key("/_ctrl/endpoints"));
        assert!(spec.paths.paths.contains_key("/_ctrl/endpoints/{name}"));
        assert!(spec.paths.paths.contains_key("/_ctrl/mcp"));
        assert!(spec.paths.paths.contains_key("/{any:.*}"));
        assert!(spec.paths.paths.keys().all(|k| !k.starts_with("/__molock")));
    }

    #[test]
    fn test_build_openapi_spec_root_relative_strips_prefix() {
        let spec = build_openapi_spec("/_ctrl", true);
        assert!(spec.paths.paths.contains_key("/health"));
        assert!(spec.paths.paths.contains_key("/metrics"));
        assert!(spec.paths.paths.contains_key("/requests"));
        assert!(spec.paths.paths.contains_key("/requests/verify"));
        assert!(spec.paths.paths.contains_key("/state/reset"));
        assert!(spec.paths.paths.contains_key("/endpoints"));
        assert!(spec.paths.paths.contains_key("/endpoints/{name}"));
        assert!(spec.paths.paths.contains_key("/mcp"));
        assert!(spec.paths.paths.contains_key("/{any:.*}"));
        assert!(spec
            .paths
            .paths
            .keys()
            .all(|k| !k.starts_with("/__molock") && !k.starts_with("/_ctrl")));
    }
}
