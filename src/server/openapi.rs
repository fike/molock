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
        version = "0.1.0",
        description = "High-performance mock server for CI/CD pipelines and testing"
    ),
    paths(
        request_handler_path,
        crate::server::handlers::health_handler,
        crate::server::handlers::metrics_handler,
        crate::server::handlers::list_requests_handler,
        crate::server::handlers::clear_requests_handler,
        crate::server::handlers::verify_requests_handler,
        crate::server::handlers::reset_state_handler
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
        StateResetResponse
    ))
)]
pub struct ApiDoc;

/// A placeholder function to provide `OpenAPI` documentation for the catch-all request handler.
#[utoipa::path(
    get,
    path = "/{any:.*}",
    responses(
        (status = 200, description = "Mock response - returns configured mock response"),
        (status = 500, description = "Internal server error", body = ErrorResponse)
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
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StateResetResponse {
    pub reset: bool,
    pub cleared_keys: usize,
}
