// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

pub mod condition;
pub mod executor;
pub mod matcher;
pub mod rng;
pub mod state;
pub mod stubs;
pub mod template;

use crate::config::Endpoint;
use crate::rules::executor::ResponseExecutor;
pub use crate::rules::matcher::RouteSummary;
use crate::rules::matcher::RuleMatcher;
pub use crate::rules::rng::ChaosRng;
use crate::rules::state::StateManager;
pub use crate::rules::stubs::{DynamicStubStore, StubError, DEFAULT_MAX_DYNAMIC_STUBS};
use anyhow::Context;
use jsonschema::Validator;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// HTTP header name used to partition request journal entries and stateful counters per test session.
pub const SESSION_HEADER_NAME: &str = "x-molock-session";

/// Maximum allowed byte length of an `X-Molock-Session` identifier.
pub const MAX_SESSION_ID_LEN: usize = 128;

/// Returns `true` if `value` is a valid session identifier: non-empty, at most
/// [`MAX_SESSION_ID_LEN`] bytes, and containing only ASCII alphanumerics or `-`, `_`, `.`, `:`.
#[must_use]
pub fn is_valid_session_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_SESSION_ID_LEN
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

/// Extracts and validates an `X-Molock-Session` identifier from a request header map
/// using case-insensitive key lookup.
#[must_use]
pub fn extract_session_id(headers: &HashMap<String, String>) -> Option<String> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(SESSION_HEADER_NAME))
        .map(|(_, v)| v.trim())
        .filter(|s| is_valid_session_id(s))
        .map(str::to_string)
}

/// Returns `true` if `value` is a valid correlation request ID: non-empty, at most 128 bytes,
/// and composed solely of printable ASCII characters (not whitespace-only).
#[must_use]
pub fn is_valid_request_id(value: &str) -> bool {
    !value.is_empty()
        && !value.trim().is_empty()
        && value.len() <= 128
        && value.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
}

/// Domain errors produced during rule matching, request validation, and response execution.
#[derive(Debug, thiserror::Error)]
pub enum RuleError {
    /// No configured endpoint matched the incoming HTTP request.
    #[error("No matching endpoint found for {method} {path}")]
    RouteNotFound { method: String, path: String },
    /// Request payload was not valid JSON when schema validation was required.
    #[error("Invalid JSON body: {details}")]
    InvalidJsonBody { route: String, details: String },
    /// Request payload violated the endpoint's JSON Schema.
    #[error("Body validation failed for endpoint '{endpoint}': {details}")]
    SchemaValidationFailed {
        endpoint: String,
        route: String,
        details: String,
    },
    /// Unexpected internal rule execution failure.
    #[error("Rule execution failed: {source}")]
    Execution {
        route: String,
        #[source]
        source: anyhow::Error,
    },
}

/// Pre-formatted Server-Sent Event frame with optional inter-event emission delay.
#[derive(Debug, Clone)]
pub struct PreparedSseEvent {
    pub frame: actix_web::web::Bytes,
    pub delay: Option<std::time::Duration>,
}

/// Rendered outbound webhook / callback ready for asynchronous background dispatch.
#[derive(Debug, Clone)]
pub struct PreparedCallback {
    pub url: String,
    pub method: String,
    pub headers: HashMap<String, String>,
    pub body: actix_web::web::Bytes,
    pub delay: Option<std::time::Duration>,
    pub timeout: std::time::Duration,
}

/// Formats a single Server-Sent Event (`text/event-stream`) frame ending in a blank line.
#[must_use]
pub fn format_sse_frame(
    event: Option<&str>,
    id: Option<&str>,
    retry: Option<u64>,
    data: &str,
) -> String {
    use std::fmt::Write;

    let mut out = String::new();
    if let Some(ev) = event {
        let clean = ev.replace(['\r', '\n'], "");
        let _ = writeln!(out, "event: {clean}");
    }
    if let Some(ev_id) = id {
        let clean = ev_id.replace(['\r', '\n'], "");
        let _ = writeln!(out, "id: {clean}");
    }
    if let Some(ms) = retry {
        let _ = writeln!(out, "retry: {ms}");
    }
    for line in data.split('\n') {
        let clean_line = line.strip_suffix('\r').unwrap_or(line);
        let _ = writeln!(out, "data: {clean_line}");
    }
    out.push('\n');
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleResponse {
    pub status: u16,
    pub body: Option<String>,
    #[serde(skip)]
    pub raw_body: Option<actix_web::web::Bytes>,
    pub headers: HashMap<String, String>,
    pub matched_route: String,
    #[serde(default)]
    pub matched_endpoint: Option<String>,
    #[serde(default)]
    pub fault: Option<crate::config::types::FaultConfig>,
    #[serde(skip)]
    pub sse_events: Option<Vec<PreparedSseEvent>>,
    #[serde(skip)]
    pub callbacks: Vec<PreparedCallback>,
}

#[derive(Debug, Clone)]
pub struct ExecutionContext {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: HashMap<String, String>,
    pub body: Option<String>,
    pub client_ip: String,
    pub path_params: HashMap<String, String>,
}

/// Borrowed HTTP request inputs passed to [`RuleEngine::execute_bytes_with_request_id`].
#[derive(Debug, Clone, Copy)]
pub struct RuleRequest<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub headers: &'a HashMap<String, String>,
    pub raw_body: &'a [u8],
    pub client_ip: &'a str,
}

#[derive(Clone)]
pub struct RuleEngine {
    matcher: RuleMatcher,
    executor: ResponseExecutor,
    pub compiled_schemas: HashMap<String, Arc<Validator>>,
    compiled_schemas_by_idx: HashMap<usize, Arc<Validator>>,
}

impl RuleEngine {
    /// Creates a new `RuleEngine`, validating regexes, external schemas, and JSON schemas.
    ///
    /// # Errors
    ///
    /// Returns an error if any endpoint regex, external `schema_file`, or JSON schema is invalid.
    pub fn try_new(endpoints: &[Endpoint]) -> anyhow::Result<Self> {
        Self::try_new_with_seed(endpoints, None)
    }

    /// Creates a new `RuleEngine` with an optional deterministic PRNG `seed`.
    ///
    /// # Errors
    ///
    /// Returns an error if any endpoint regex, external `schema_file`, or JSON schema is invalid.
    pub fn try_new_with_seed(endpoints: &[Endpoint], seed: Option<u64>) -> anyhow::Result<Self> {
        Self::try_new_with_state_and_rng(
            endpoints,
            Arc::new(StateManager::new()),
            ChaosRng::from_seed(seed),
        )
    }

    /// Creates a new `RuleEngine` reusing an existing shared `StateManager`.
    ///
    /// # Errors
    ///
    /// Returns an error if any endpoint regex, external `schema_file`, or JSON schema is invalid.
    pub fn try_new_with_state(
        endpoints: &[Endpoint],
        state_manager: Arc<StateManager>,
    ) -> anyhow::Result<Self> {
        Self::try_new_with_state_and_rng(endpoints, state_manager, ChaosRng::unseeded())
    }

    /// Creates a new `RuleEngine` reusing an existing shared `StateManager` and [`ChaosRng`].
    ///
    /// # Errors
    ///
    /// Returns an error if any endpoint regex, external `schema_file`, or JSON schema is invalid.
    pub fn try_new_with_state_and_rng(
        endpoints: &[Endpoint],
        state_manager: Arc<StateManager>,
        rng: ChaosRng,
    ) -> anyhow::Result<Self> {
        let matcher = RuleMatcher::try_new(endpoints.to_owned())?;
        let executor_engine = ResponseExecutor::try_new_with_rng(endpoints, state_manager, rng)?;
        let mut compiled_schemas = HashMap::new();
        let mut compiled_schemas_by_idx = HashMap::new();

        for (idx, endpoint) in endpoints.iter().enumerate() {
            let loaded_schema = if let Some(schema_val) = &endpoint.schema {
                Some(schema_val.clone())
            } else if let Some(schema_file) = &endpoint.schema_file {
                let raw = std::fs::read_to_string(schema_file).with_context(|| {
                    format!(
                        "Failed to read schema_file '{}' for '{}'",
                        schema_file, endpoint.name
                    )
                })?;
                let parsed: serde_json::Value = serde_json::from_str(&raw).with_context(|| {
                    format!(
                        "Failed to parse schema_file '{}' for '{}'",
                        schema_file, endpoint.name
                    )
                })?;
                Some(parsed)
            } else {
                None
            };

            if let Some(schema_val) = loaded_schema {
                let validator = Arc::new(jsonschema::validator_for(&schema_val).map_err(|e| {
                    anyhow::anyhow!("Failed to compile JSON schema for '{}': {e}", endpoint.name)
                })?);
                compiled_schemas_by_idx.insert(idx, Arc::clone(&validator));
                compiled_schemas.insert(endpoint.name.clone(), validator);
            }
        }

        Ok(Self {
            matcher,
            executor: executor_engine,
            compiled_schemas,
            compiled_schemas_by_idx,
        })
    }

    /// Returns the shared `StateManager` used by this rule engine.
    #[must_use]
    pub fn state_manager(&self) -> Arc<StateManager> {
        self.executor.state_manager()
    }

    /// Returns the shared [`ChaosRng`] handle used by this rule engine.
    #[must_use]
    pub fn chaos_rng(&self) -> ChaosRng {
        self.executor.chaos_rng()
    }

    /// Returns compiled endpoints sorted in effective matching precedence order.
    #[must_use]
    pub fn endpoints(&self) -> &[Endpoint] {
        self.matcher.endpoints()
    }

    /// Returns structured summaries for all compiled routes in effective matching precedence order.
    #[must_use]
    pub fn route_summaries(&self) -> Vec<RouteSummary> {
        self.matcher.route_summaries()
    }

    /// Returns the first matching `Endpoint` definition for an incoming request, if any.
    #[must_use]
    pub fn match_endpoint(
        &self,
        method: &str,
        path: &str,
        headers: &HashMap<String, String>,
        query: &str,
    ) -> Option<&Endpoint> {
        self.matcher
            .find_match_with_context(method, path, headers, query)
            .ok()
    }

    /// Creates a new `RuleEngine`.
    ///
    /// # Panics
    ///
    /// Panics if a JSON schema, external `schema_file`, or regex cannot be compiled.
    #[must_use]
    pub fn new(endpoints: &[Endpoint]) -> Self {
        Self::try_new(endpoints).unwrap_or_else(|e| panic!("{e}"))
    }

    /// Executes the rule engine for an incoming text request.
    ///
    /// # Errors
    ///
    /// Returns [`RuleError::RouteNotFound`] if no endpoint matches, [`RuleError::InvalidJsonBody`]
    /// or [`RuleError::SchemaValidationFailed`] when request body schema validation fails, or
    /// [`RuleError::Execution`] if response execution fails.
    pub async fn execute(
        &self,
        method: &str,
        path: &str,
        query: &str,
        headers: &HashMap<String, String>,
        body: Option<&str>,
        client_ip: &str,
    ) -> Result<RuleResponse, RuleError> {
        self.execute_bytes(
            method,
            path,
            query,
            headers,
            body.map_or(&[], str::as_bytes),
            client_ip,
        )
        .await
    }

    /// Executes the rule engine for an incoming request with arbitrary raw body bytes.
    ///
    /// Binary (non-UTF-8) payloads succeed on matched routes unless the matched endpoint enforces
    /// a JSON Schema, in which case non-JSON payloads fail with [`RuleError::InvalidJsonBody`].
    ///
    /// # Errors
    ///
    /// Returns [`RuleError::RouteNotFound`] if no endpoint matches, [`RuleError::InvalidJsonBody`]
    /// or [`RuleError::SchemaValidationFailed`] when request body schema validation fails, or
    /// [`RuleError::Execution`] if response execution fails.
    pub async fn execute_bytes(
        &self,
        method: &str,
        path: &str,
        query: &str,
        headers: &HashMap<String, String>,
        raw_body: &[u8],
        client_ip: &str,
    ) -> Result<RuleResponse, RuleError> {
        let req = RuleRequest {
            method,
            path,
            query,
            headers,
            raw_body,
            client_ip,
        };
        self.execute_bytes_inner(req, None).await
    }

    /// Executes the rule engine for an incoming request with arbitrary raw body bytes and an
    /// explicit correlation `request_id` resolved by the caller.
    ///
    /// Leaving `headers` untouched preserves raw header matching and journaling while guaranteeing
    /// that invalid incoming `X-Request-ID` headers never leak into template rendering or responses.
    ///
    /// # Errors
    ///
    /// Returns [`RuleError::RouteNotFound`] if no endpoint matches, [`RuleError::InvalidJsonBody`]
    /// or [`RuleError::SchemaValidationFailed`] when request body schema validation fails, or
    /// [`RuleError::Execution`] if response execution fails.
    pub async fn execute_bytes_with_request_id(
        &self,
        request: RuleRequest<'_>,
        request_id: &str,
    ) -> Result<RuleResponse, RuleError> {
        self.execute_bytes_inner(request, Some(request_id)).await
    }

    async fn execute_bytes_inner(
        &self,
        request: RuleRequest<'_>,
        explicit_request_id: Option<&str>,
    ) -> Result<RuleResponse, RuleError> {
        let (endpoint_idx, endpoint) = self.matcher.find_match_with_index(
            request.method,
            request.path,
            request.headers,
            request.query,
        )?;

        // Validate body schema if configured (and preserve parsed JSON for condition/template evaluation)
        let mut parsed_body: Option<serde_json::Value> = None;
        if let Some(validator) = self.compiled_schemas_by_idx.get(&endpoint_idx) {
            if request.raw_body.is_empty() {
                return Err(RuleError::SchemaValidationFailed {
                    endpoint: endpoint.name.clone(),
                    route: endpoint.path.clone(),
                    details: "Body is required for schema validation".to_string(),
                });
            }

            let json_body: serde_json::Value =
                serde_json::from_slice(request.raw_body).map_err(|e| {
                    RuleError::InvalidJsonBody {
                        route: endpoint.path.clone(),
                        details: e.to_string(),
                    }
                })?;

            let errors: Vec<String> = validator
                .iter_errors(&json_body)
                .map(|e| e.to_string())
                .collect();
            if !errors.is_empty() {
                return Err(RuleError::SchemaValidationFailed {
                    endpoint: endpoint.name.clone(),
                    route: endpoint.path.clone(),
                    details: errors.join("; "),
                });
            }
            parsed_body = Some(json_body);
        }

        let body_str = if request.raw_body.is_empty() {
            None
        } else {
            std::str::from_utf8(request.raw_body)
                .ok()
                .map(str::to_string)
        };

        let path_params = self
            .matcher
            .extract_path_params(&endpoint.path, request.path);

        let context = ExecutionContext {
            method: request.method.to_string(),
            path: request.path.to_string(),
            query: request.query.to_string(),
            headers: request.headers.clone(),
            body: body_str,
            client_ip: request.client_ip.to_string(),
            path_params,
        };

        let exec_res = match explicit_request_id {
            Some(req_id) => {
                self.executor
                    .execute_with_parsed_body_at_with_request_id(
                        endpoint_idx,
                        endpoint,
                        &context,
                        parsed_body.as_ref(),
                        req_id,
                    )
                    .await
            }
            None => {
                self.executor
                    .execute_with_parsed_body_at(
                        endpoint_idx,
                        endpoint,
                        &context,
                        parsed_body.as_ref(),
                    )
                    .await
            }
        };

        exec_res.map_err(|source| RuleError::Execution {
            route: endpoint.path.clone(),
            source,
        })
    }
}

/// Reloads configuration from `config_path` into `rule_engine_swap`, preserving `StateManager` counters.
///
/// # Errors
///
/// Returns an error if reading, validating, or compiling the updated configuration fails;
/// on failure, the active `RuleEngine` inside `rule_engine_swap` remains unchanged.
pub fn reload_rules_from_file(
    config_path: &std::path::Path,
    rule_engine_swap: &arc_swap::ArcSwap<RuleEngine>,
) -> anyhow::Result<()> {
    let _ = reload_rules_and_proxy_from_file(config_path, rule_engine_swap, None)?;
    Ok(())
}

/// Reloads configuration from `config_path` into `rule_engine_swap` and optional `proxy_swap`,
/// preserving `StateManager` counters and returning the newly loaded [`crate::config::Config`].
///
/// # Errors
///
/// Returns an error if reading, validating, or compiling the updated configuration fails;
/// on failure, both `rule_engine_swap` and `proxy_swap` remain unchanged.
pub fn reload_rules_and_proxy_from_file(
    config_path: &std::path::Path,
    rule_engine_swap: &arc_swap::ArcSwap<RuleEngine>,
    proxy_swap: Option<&arc_swap::ArcSwap<Option<crate::config::ProxyConfig>>>,
) -> anyhow::Result<crate::config::Config> {
    reload_rules_and_proxy_from_file_with_stubs(config_path, rule_engine_swap, proxy_swap, None)
}

/// Reloads configuration from `config_path` into `rule_engine_swap` and optional `proxy_swap`,
/// layering preserved runtime stubs from `stub_store` when provided and keeping `StateManager`
/// counters and `ChaosRng` seed intact.
///
/// # Errors
///
/// Returns an error if reading, validating, or compiling the updated configuration fails;
/// on failure, `rule_engine_swap`, `proxy_swap`, and `stub_store` remain unchanged.
pub fn reload_rules_and_proxy_from_file_with_stubs(
    config_path: &std::path::Path,
    rule_engine_swap: &arc_swap::ArcSwap<RuleEngine>,
    proxy_swap: Option<&arc_swap::ArcSwap<Option<crate::config::ProxyConfig>>>,
    stub_store: Option<&DynamicStubStore>,
) -> anyhow::Result<crate::config::Config> {
    let new_config = crate::config::ConfigLoader::from_file(config_path)?;
    if let Some(store) = stub_store {
        store.replace_base_endpoints(new_config.endpoints.clone(), rule_engine_swap)?;
    } else {
        let current = rule_engine_swap.load();
        let current_state = current.state_manager();
        let current_rng = current.chaos_rng();
        let new_engine = RuleEngine::try_new_with_state_and_rng(
            &new_config.endpoints,
            current_state,
            current_rng,
        )?;
        rule_engine_swap.store(Arc::new(new_engine));
    }
    if let Some(swap) = proxy_swap {
        swap.store(Arc::new(new_config.proxy.clone()));
    }
    Ok(new_config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Response;

    #[test]
    fn test_rule_engine_creation() {
        let endpoints = vec![Endpoint {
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
                default: true,
                ..Response::default()
            }],
            schema: None,
            schema_file: None,
            path_regex: None,
            headers_regex: None,
            query_regex: None,
            proxy: None,
        }];

        let _engine = RuleEngine::new(&endpoints);
    }

    #[tokio::test]
    async fn test_execute_no_endpoints() {
        let engine = RuleEngine::new(&[]);
        let result = engine
            .execute("GET", "/test", "", &HashMap::new(), None, "127.0.0.1")
            .await;

        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_execute_schema_validation_success() {
        let endpoints = vec![Endpoint {
            name: "SchemaTest".to_string(),
            method: "POST".to_string(),
            path: "/api".to_string(),
            stateful: false,
            state_key: None,
            schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id": { "type": "number" }
                },
                "required": ["id"]
            })),
            schema_file: None,
            responses: vec![Response {
                status: 201,
                delay: None,
                body: Some("Created".to_string()),
                headers: HashMap::new(),
                condition: None,
                probability: None,
                default: true,
                ..Response::default()
            }],
            path_regex: None,
            headers_regex: None,
            query_regex: None,
            proxy: None,
        }];

        let engine = RuleEngine::new(&endpoints);
        let result = engine
            .execute(
                "POST",
                "/api",
                "",
                &HashMap::new(),
                Some(r#"{"id": 123}"#),
                "127.0.0.1",
            )
            .await;

        assert!(result.is_ok());
        assert_eq!(result.unwrap().status, 201);
    }

    #[tokio::test]
    async fn test_execute_schema_validation_failure() {
        let endpoints = vec![Endpoint {
            name: "SchemaTest".to_string(),
            method: "POST".to_string(),
            path: "/api".to_string(),
            stateful: false,
            state_key: None,
            schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id": { "type": "number" }
                },
                "required": ["id"]
            })),
            schema_file: None,
            responses: vec![Response {
                status: 201,
                delay: None,
                body: Some("Created".to_string()),
                headers: HashMap::new(),
                condition: None,
                probability: None,
                default: true,
                ..Response::default()
            }],
            path_regex: None,
            headers_regex: None,
            query_regex: None,
            proxy: None,
        }];

        let engine = RuleEngine::new(&endpoints);
        let result = engine
            .execute(
                "POST",
                "/api",
                "",
                &HashMap::new(),
                Some(r#"{"id": "not-a-number"}"#),
                "127.0.0.1",
            )
            .await;

        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("validation failed"));
    }

    #[tokio::test]
    async fn test_execute_with_regex_matching() {
        let endpoint = Endpoint {
            name: "RegexTest".to_string(),
            method: "POST".to_string(),
            path: "/api".to_string(),
            stateful: false,
            state_key: None,
            schema: None,
            schema_file: None,
            path_regex: None,
            headers_regex: Some({
                let mut h = HashMap::new();
                h.insert("X-Required".to_string(), "^secret$".to_string());
                h
            }),
            query_regex: Some({
                let mut q = HashMap::new();
                q.insert("v".to_string(), "^1$".to_string());
                q
            }),
            responses: vec![Response {
                status: 200,
                delay: None,
                body: Some("Regex Match".to_string()),
                headers: HashMap::new(),
                condition: None,
                probability: None,
                default: true,
                ..Response::default()
            }],
            proxy: None,
        };

        let engine = RuleEngine::new(&[endpoint]);

        // Should match with correct headers and query
        let mut headers = HashMap::new();
        headers.insert("X-Required".to_string(), "secret".to_string());
        let result = engine
            .execute("POST", "/api", "v=1", &headers, None, "127.0.0.1")
            .await;
        assert!(result.is_ok());

        // Should fail with wrong headers
        let mut bad_headers = HashMap::new();
        bad_headers.insert("X-Required".to_string(), "wrong".to_string());
        let result = engine
            .execute("POST", "/api", "v=1", &bad_headers, None, "127.0.0.1")
            .await;
        assert!(result.is_err());

        // Should fail with wrong query
        let result = engine
            .execute("POST", "/api", "v=2", &headers, None, "127.0.0.1")
            .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_execute_returns_matched_route_template() {
        let endpoint = Endpoint {
            name: "UserById".to_string(),
            method: "GET".to_string(),
            path: "/users/:id".to_string(),
            stateful: false,
            state_key: None,
            schema: None,
            schema_file: None,
            path_regex: None,
            headers_regex: None,
            query_regex: None,
            proxy: None,
            responses: vec![Response {
                status: 200,
                delay: None,
                body: Some("OK".to_string()),
                headers: HashMap::new(),
                condition: None,
                probability: None,
                default: true,
                ..Response::default()
            }],
        };

        let engine = RuleEngine::new(&[endpoint]);
        let resp = engine
            .execute("GET", "/users/123", "", &HashMap::new(), None, "127.0.0.1")
            .await
            .unwrap();
        assert_eq!(resp.matched_route, "/users/:id");
    }

    #[tokio::test]
    async fn test_duplicate_endpoint_names_isolated_in_rule_engine() {
        let endpoints = vec![
            Endpoint {
                name: "Items".to_string(),
                method: "GET".to_string(),
                path: "/items/*".to_string(),
                responses: vec![
                    Response {
                        status: 200,
                        condition: Some("query.k == \"1\"".to_string()),
                        body: Some("get-cond-{{query.k}}".to_string()),
                        ..Response::default()
                    },
                    Response {
                        status: 204,
                        default: true,
                        ..Response::default()
                    },
                ],
                ..Endpoint::default()
            },
            Endpoint {
                name: "Items".to_string(),
                method: "POST".to_string(),
                path: "/items/create".to_string(),
                schema: Some(serde_json::json!({
                    "type": "object",
                    "properties": { "id": { "type": "integer" } },
                    "required": ["id"]
                })),
                responses: vec![Response {
                    status: 201,
                    body: Some("created-{{body.id}}".to_string()),
                    default: true,
                    ..Response::default()
                }],
                ..Endpoint::default()
            },
        ];

        let engine = RuleEngine::new(&endpoints);

        // GET /items/any?k=1 must NOT inherit POST's JSON schema and must use GET's own condition & template
        let get_resp = engine
            .execute(
                "GET",
                "/items/any",
                "k=1",
                &HashMap::new(),
                None,
                "127.0.0.1",
            )
            .await
            .unwrap();
        assert_eq!(get_resp.status, 200);
        assert_eq!(get_resp.body.as_deref(), Some("get-cond-1"));

        // POST /items/create must enforce its own schema and use its own template
        let post_err = engine
            .execute(
                "POST",
                "/items/create",
                "",
                &HashMap::new(),
                Some(r#"{"bad":true}"#),
                "127.0.0.1",
            )
            .await;
        assert!(post_err.is_err());

        let post_ok = engine
            .execute(
                "POST",
                "/items/create",
                "",
                &HashMap::new(),
                Some(r#"{"id":42}"#),
                "127.0.0.1",
            )
            .await
            .unwrap();
        assert_eq!(post_ok.status, 201);
        assert_eq!(post_ok.body.as_deref(), Some("created-42"));
    }

    #[tokio::test]
    async fn test_execute_bytes_with_request_id_overrides_header_and_isolates_invalid() {
        let endpoint = Endpoint {
            name: "ReqIdEcho".to_string(),
            method: "GET".to_string(),
            path: "/corr".to_string(),
            responses: vec![Response {
                status: 200,
                body: Some(r#"{"id":"{{request_id}}"}"#.to_string()),
                default: true,
                ..Response::default()
            }],
            ..Endpoint::default()
        };

        let engine = RuleEngine::new(&[endpoint]);
        let mut headers = HashMap::new();
        headers.insert("X-Request-ID".to_string(), "invalid\nid".to_string());

        let resp = engine
            .execute_bytes_with_request_id(
                RuleRequest {
                    method: "GET",
                    path: "/corr",
                    query: "",
                    headers: &headers,
                    raw_body: b"",
                    client_ip: "127.0.0.1",
                },
                "resolved-corr-id-99",
            )
            .await
            .unwrap();

        assert_eq!(
            resp.headers.get("X-Request-ID").map(String::as_str),
            Some("resolved-corr-id-99")
        );
        assert_eq!(
            resp.body.as_deref(),
            Some(r#"{"id":"resolved-corr-id-99"}"#)
        );
    }

    #[test]
    fn test_session_id_validation_and_extraction() {
        assert!(is_valid_session_id("worker-1_a.b:99"));
        assert!(!is_valid_session_id(""));
        assert!(!is_valid_session_id("bad space"));
        assert!(!is_valid_session_id("bad/slash"));
        assert!(!is_valid_session_id(&"x".repeat(MAX_SESSION_ID_LEN + 1)));

        let headers = HashMap::from([("X-Molock-Session".to_string(), "  sess-42  ".to_string())]);
        assert_eq!(extract_session_id(&headers).as_deref(), Some("sess-42"));

        let invalid = HashMap::from([("x-molock-session".to_string(), "bad\nsess".to_string())]);
        assert_eq!(extract_session_id(&invalid), None);
    }

    #[tokio::test]
    async fn test_seeded_rule_engine_and_hot_reload_preserve_seed() {
        let ep = Endpoint {
            name: "Rand".to_string(),
            method: "GET".to_string(),
            path: "/rand".to_string(),
            responses: vec![Response {
                status: 200,
                body: Some("{{random_int(1, 100000)}}-{{random_string(12)}}".to_string()),
                default: true,
                ..Response::default()
            }],
            ..Endpoint::default()
        };

        let engine_a =
            RuleEngine::try_new_with_seed(std::slice::from_ref(&ep), Some(1234)).unwrap();
        let engine_b =
            RuleEngine::try_new_with_seed(std::slice::from_ref(&ep), Some(1234)).unwrap();
        let empty = HashMap::new();

        for _ in 0..5 {
            let ra = engine_a
                .execute("GET", "/rand", "", &empty, None, "127.0.0.1")
                .await
                .unwrap();
            let rb = engine_b
                .execute("GET", "/rand", "", &empty, None, "127.0.0.1")
                .await
                .unwrap();
            assert_eq!(ra.body, rb.body);
        }

        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("cfg.yaml");
        std::fs::write(
            &cfg_path,
            "endpoints:\n  - name: Rand\n    method: GET\n    path: /rand\n    responses:\n      - status: 200\n        body: ok\n",
        )
        .unwrap();
        let swap = arc_swap::ArcSwap::from(Arc::new(engine_a));
        let _ = reload_rules_and_proxy_from_file(&cfg_path, &swap, None).unwrap();
        assert_eq!(swap.load().chaos_rng().seed(), Some(1234));
    }
}
