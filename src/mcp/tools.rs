// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

//! MCP tool registry, JSON Schema definitions, and execution handlers for Molock.

use crate::config::{Config, ConfigLoader, Endpoint, OpenApiImporter, ProxyMode};
use crate::mcp::{
    redact_journal_entry, JsonRpcError, McpBackend, DEFAULT_MCP_QUERY_LIMIT,
    JSONRPC_INVALID_PARAMS, MAX_MCP_INLINE_YAML_BYTES, MAX_MCP_QUERY_LIMIT,
    MAX_MCP_TOOL_RESULT_BYTES,
};
use crate::rules::stubs::validate_dynamic_stub;
use crate::rules::{is_valid_session_id, RuleEngine, MAX_SESSION_ID_LEN};
use crate::server::app::AppState;
use crate::server::journal::{JournalEntry, JournalFilter, VerifyRequest};
use crate::server::openapi::{
    DynamicStubResponse, EndpointListResponse, ManagedEndpointInfo, StateResetRequest,
    StateResetResponse,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

/// MCP tool descriptor exposed in `tools/list`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    /// Stable tool identifier.
    pub name: String,
    /// Human-readable description of the tool's behavior and boundaries.
    pub description: String,
    /// JSON Schema describing accepted `arguments`.
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
}

/// Content item inside an MCP `tools/call` result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolContent {
    /// Content item kind (always `"text"`).
    #[serde(rename = "type")]
    pub content_type: String,
    /// UTF-8 text payload.
    pub text: String,
}

impl ToolContent {
    /// Wraps a UTF-8 text string as an MCP `text` content item.
    #[must_use]
    pub fn text(text: String) -> Self {
        Self {
            content_type: "text".to_string(),
            text,
        }
    }
}

/// Envelope returned by `tools/call`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallToolResult {
    /// Human- and model-readable content entries.
    pub content: Vec<ToolContent>,
    /// Optional structured JSON mirroring the result when within payload limits.
    #[serde(rename = "structuredContent", skip_serializing_if = "Option::is_none")]
    pub structured_content: Option<Value>,
    /// `true` when the tool execution failed (domain error, validation error, or policy block).
    #[serde(rename = "isError")]
    pub is_error: bool,
}

fn error_result(message: impl Into<String>) -> CallToolResult {
    CallToolResult {
        content: vec![ToolContent::text(message.into())],
        structured_content: None,
        is_error: true,
    }
}

fn truncate_utf8(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = 0;
    for (idx, ch) in input.char_indices() {
        let next = idx + ch.len_utf8();
        if next > max_bytes {
            break;
        }
        end = next;
    }
    &input[..end]
}

fn bounded_json_result(value: Value, is_error: bool) -> CallToolResult {
    let serialized = serde_json::to_string_pretty(&value)
        .unwrap_or_else(|err| format!("{{\"error\":\"serialization failed: {err}\"}}"));

    if serialized.len() <= MAX_MCP_TOOL_RESULT_BYTES {
        return CallToolResult {
            content: vec![ToolContent::text(serialized)],
            structured_content: Some(value),
            is_error,
        };
    }

    let suffix = "\n...(truncated to fit MCP payload limit)";
    let budget = MAX_MCP_TOOL_RESULT_BYTES.saturating_sub(suffix.len());
    let truncated_text = format!("{}{suffix}", truncate_utf8(&serialized, budget));
    CallToolResult {
        content: vec![ToolContent::text(truncated_text)],
        structured_content: None,
        is_error,
    }
}

fn offline_tool_definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "molock_validate_config".to_string(),
            description: "Validate a Molock YAML configuration and compile rules offline without binding sockets. Provide inline 'yaml' (all transports) or 'config_path' (stdio only; forbidden over HTTP for CWE-22).".to_string(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "yaml": { "type": "string", "description": "Inline Molock YAML configuration content." },
                    "config_path": { "type": "string", "description": "Local filesystem path to a Molock YAML file (stdio mode only)." }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "molock_import_openapi".to_string(),
            description: "Convert an OpenAPI 3.0/3.1 YAML or JSON specification into validated Molock YAML. Provide inline 'spec' (all transports) or 'openapi_path' with optional 'output_path' (stdio only; forbidden over HTTP for CWE-22).".to_string(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "spec": { "type": "string", "description": "Inline OpenAPI 3.x YAML or JSON document." },
                    "openapi_path": { "type": "string", "description": "Local path to an OpenAPI 3.x file (stdio mode only)." },
                    "output_path": { "type": "string", "description": "Optional local path to write generated YAML (stdio mode only)." }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "molock_list_endpoints".to_string(),
            description: "List active base and dynamic mock endpoints ordered by effective RuleMatcher precedence. Provide 'yaml' or 'config_path' (stdio only) for offline inspection, or omit both to query the live server.".to_string(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "yaml": { "type": "string", "description": "Optional inline Molock YAML configuration for offline inspection." },
                    "config_path": { "type": "string", "description": "Optional local config path for offline inspection (stdio mode only)." }
                },
                "additionalProperties": false
            }),
        },
    ]
}

fn runtime_tool_definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "molock_query_requests".to_string(),
            description: "Query recent captured HTTP requests from the Molock RequestJournal (newest first). Sensitive headers are redacted and payloads are bounded.".to_string(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "method": { "type": "string" },
                    "path": { "type": "string" },
                    "endpoint": { "type": "string" },
                    "matched": { "type": "boolean" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_MCP_QUERY_LIMIT },
                    "session": { "type": "string", "description": "Optional X-Molock-Session identifier." }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "molock_verify_requests".to_string(),
            description: "Assert expected call counts and request attributes against the RequestJournal. Supports optional 'session' scoping; recent_requests on failure are redacted.".to_string(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "method": { "type": "string" },
                    "path": { "type": "string" },
                    "path_regex": { "type": "string" },
                    "endpoint": { "type": "string" },
                    "matched": { "type": "boolean" },
                    "headers": {
                        "type": "object",
                        "additionalProperties": { "type": "string" }
                    },
                    "body_contains": { "type": "string" },
                    "session": { "type": "string" },
                    "exact": { "type": "integer", "minimum": 0 },
                    "at_least": { "type": "integer", "minimum": 0 },
                    "at_most": { "type": "integer", "minimum": 0 }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "molock_reset_state".to_string(),
            description: "Reset stateful mock counters globally, for a specific state key, or scoped to an optional X-Molock-Session.".to_string(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "key": { "type": "string" },
                    "session": { "type": "string" }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "molock_upsert_stub".to_string(),
            description: "Create or replace a dynamic runtime stub layered over base YAML endpoints. External file fields (schema_file, body_file) are forbidden (CWE-22).".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["endpoint"],
                "properties": {
                    "name": { "type": "string", "description": "Optional stub name override (defaults to endpoint.name)." },
                    "endpoint": { "type": "object", "description": "Molock Endpoint definition matching endpoints[] schema." }
                },
                "additionalProperties": false
            }),
        },
        ToolDefinition {
            name: "molock_delete_stub".to_string(),
            description: "Delete a dynamic runtime stub by name and restore any shadowed base YAML endpoint.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string", "minLength": 1 }
                },
                "additionalProperties": false
            }),
        },
    ]
}

/// Returns the complete list of 8 native Molock MCP tool definitions.
#[must_use]
pub fn tool_definitions() -> Vec<ToolDefinition> {
    let mut defs = offline_tool_definitions();
    defs.extend(runtime_tool_definitions());
    defs
}

/// Dispatches an MCP `tools/call` invocation to one of the 8 built-in Molock tools.
///
/// # Errors
///
/// Returns [`JsonRpcError`] with [`JSONRPC_INVALID_PARAMS`] if `name` is unknown. Domain,
/// validation, and `CWE-22` policy rejections are returned as `Ok(CallToolResult { is_error: true, .. })`.
pub async fn execute_tool(
    backend: &McpBackend,
    name: &str,
    arguments: Value,
) -> Result<CallToolResult, JsonRpcError> {
    if !arguments.is_object() {
        return Err(JsonRpcError::new(
            JSONRPC_INVALID_PARAMS,
            "Invalid params: tool 'arguments' must be a JSON object",
        ));
    }

    let result = match name {
        "molock_validate_config" => tool_validate_config(backend, arguments),
        "molock_import_openapi" => tool_import_openapi(backend, arguments),
        "molock_list_endpoints" => tool_list_endpoints(backend, arguments).await,
        "molock_query_requests" => tool_query_requests(backend, arguments).await,
        "molock_verify_requests" => tool_verify_requests(backend, arguments).await,
        "molock_reset_state" => tool_reset_state(backend, arguments).await,
        "molock_upsert_stub" => tool_upsert_stub(backend, arguments).await,
        "molock_delete_stub" => tool_delete_stub(backend, arguments).await,
        _ => {
            return Err(JsonRpcError::new(
                JSONRPC_INVALID_PARAMS,
                format!("Unknown tool: {name}"),
            ));
        }
    };

    Ok(result)
}

fn validate_session_opt(session: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = session.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if is_valid_session_id(raw) {
        Ok(Some(raw.to_string()))
    } else {
        Err(format!(
            "Invalid session identifier '{raw}': must be 1-{MAX_SESSION_ID_LEN} ASCII alphanumeric or [-_.:] characters"
        ))
    }
}

fn reject_external_file_refs(yaml: &str) -> Result<(), String> {
    let Ok(config) = serde_saphyr::from_str::<Config>(yaml) else {
        // Syntax errors fail in ConfigLoader::validate_str_report / parse_str before touching disk.
        return Ok(());
    };
    if !config.openapi_specs.is_empty() {
        return Err(
            "External 'openapi_specs' file references are forbidden over HTTP MCP (CWE-22); inline endpoints instead"
                .to_string(),
        );
    }
    for ep in &config.endpoints {
        if ep.schema_file.is_some() {
            return Err(format!(
                "Endpoint '{}' cannot reference 'schema_file' over HTTP MCP (CWE-22); use inline 'schema' instead",
                ep.name
            ));
        }
        for (idx, resp) in ep.responses.iter().enumerate() {
            if resp.body_file.is_some() {
                return Err(format!(
                    "Endpoint '{}' response #{idx} cannot reference 'body_file' over HTTP MCP (CWE-22); use inline 'body' instead",
                    ep.name
                ));
            }
            for (cb_idx, cb) in resp.callbacks.iter().enumerate() {
                if cb.body_file.is_some() {
                    return Err(format!(
                        "Endpoint '{}' response #{idx} callback #{cb_idx} cannot reference 'body_file' over HTTP MCP (CWE-22); use inline 'body' instead",
                        ep.name
                    ));
                }
            }
        }
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ValidateConfigArgs {
    #[serde(default)]
    yaml: Option<String>,
    #[serde(default)]
    config_path: Option<String>,
}

fn tool_validate_config(backend: &McpBackend, arguments: Value) -> CallToolResult {
    let args: ValidateConfigArgs = match serde_json::from_value(arguments) {
        Ok(a) => a,
        Err(err) => return error_result(format!("Invalid arguments: {err}")),
    };

    let report = match (args.yaml, args.config_path) {
        (Some(_), Some(_)) => {
            return error_result("Provide either 'yaml' or 'config_path', not both");
        }
        (None, None) => {
            return error_result("Provide either 'yaml' or 'config_path'");
        }
        (Some(yaml), None) => {
            if yaml.len() > MAX_MCP_INLINE_YAML_BYTES {
                return error_result(format!(
                    "Inline 'yaml' exceeds maximum size of {MAX_MCP_INLINE_YAML_BYTES} bytes"
                ));
            }
            if !backend.allow_filesystem() {
                if let Err(msg) = reject_external_file_refs(&yaml) {
                    return error_result(msg);
                }
            }
            ConfigLoader::validate_str_report(&yaml, "<inline>")
        }
        (None, Some(path)) => {
            if !backend.allow_filesystem() {
                return error_result(
                    "Filesystem argument 'config_path' is forbidden over HTTP MCP (CWE-22); pass inline 'yaml' instead",
                );
            }
            ConfigLoader::validate_file(path)
        }
    };

    match serde_json::to_value(report) {
        Ok(val) => bounded_json_result(val, false),
        Err(err) => error_result(format!("Failed to serialize validation report: {err}")),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportOpenApiArgs {
    #[serde(default)]
    spec: Option<String>,
    #[serde(default)]
    openapi_path: Option<String>,
    #[serde(default)]
    output_path: Option<String>,
}

fn tool_import_openapi(backend: &McpBackend, arguments: Value) -> CallToolResult {
    let args: ImportOpenApiArgs = match serde_json::from_value(arguments) {
        Ok(a) => a,
        Err(err) => return error_result(format!("Invalid arguments: {err}")),
    };

    if !backend.allow_filesystem() && (args.openapi_path.is_some() || args.output_path.is_some()) {
        return error_result(
            "Filesystem arguments 'openapi_path' and 'output_path' are forbidden over HTTP MCP (CWE-22); pass inline 'spec' instead",
        );
    }

    let config = match (args.spec, args.openapi_path) {
        (Some(_), Some(_)) => {
            return error_result("Provide either 'spec' or 'openapi_path', not both");
        }
        (None, None) => {
            return error_result("Provide either 'spec' or 'openapi_path'");
        }
        (Some(spec), None) => {
            if spec.len() > MAX_MCP_INLINE_YAML_BYTES {
                return error_result(format!(
                    "Inline 'spec' exceeds maximum size of {MAX_MCP_INLINE_YAML_BYTES} bytes"
                ));
            }
            match OpenApiImporter::config_from_str(&spec) {
                Ok(c) => c,
                Err(err) => return error_result(format!("OpenAPI import failed: {err:#}")),
            }
        }
        (None, Some(path)) => match OpenApiImporter::config_from_file(&path) {
            Ok(c) => c,
            Err(err) => return error_result(format!("OpenAPI import failed: {err:#}")),
        },
    };

    let yaml = match serde_saphyr::to_string(&config) {
        Ok(y) => y,
        Err(err) => return error_result(format!("Failed to serialize YAML: {err}")),
    };

    let report = ConfigLoader::validate_str_report(&yaml, "<imported-openapi>");
    if !report.valid {
        return bounded_json_result(
            json!({
                "error": "Imported OpenAPI config failed Molock validation",
                "validation": report
            }),
            true,
        );
    }

    let mut written_path: Option<String> = None;
    if let Some(output_path) = args.output_path {
        let out = Path::new(&output_path);
        if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
            if let Err(err) = fs::create_dir_all(parent) {
                return error_result(format!(
                    "Failed to create output directory '{}': {err}",
                    parent.display()
                ));
            }
        }
        if let Err(err) = fs::write(out, yaml.as_bytes()) {
            return error_result(format!(
                "Failed to write output file '{}': {err}",
                out.display()
            ));
        }
        written_path = Some(output_path);
    }

    bounded_json_result(
        json!({
            "endpoint_count": config.endpoints.len(),
            "written_path": written_path,
            "yaml": yaml
        }),
        false,
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListEndpointsArgs {
    #[serde(default)]
    yaml: Option<String>,
    #[serde(default)]
    config_path: Option<String>,
}

fn live_endpoint_list(state: &AppState) -> EndpointListResponse {
    let dynamic_names = state.stub_store.dynamic_stub_names();
    let (base_count, dynamic_count) = state.stub_store.counts();
    let summaries = state.rule_engine.load().route_summaries();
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

    EndpointListResponse {
        total: endpoints.len(),
        base_count,
        dynamic_count,
        endpoints,
    }
}

fn offline_endpoint_list(config: &Config) -> Result<EndpointListResponse, String> {
    let engine = RuleEngine::try_new(&config.endpoints).map_err(|err| format!("{err:#}"))?;
    let summaries = engine.route_summaries();
    let endpoints: Vec<ManagedEndpointInfo> = summaries
        .into_iter()
        .map(|r| ManagedEndpointInfo {
            precedence: r.precedence,
            name: r.name,
            method: r.method,
            path: r.path,
            source: "base".to_string(),
            stateful: r.stateful,
            has_schema: r.has_schema,
            response_count: r.response_count,
            path_regex: r.path_regex,
            header_constraints: r.header_constraints,
            query_constraints: r.query_constraints,
            proxy_mode: r.proxy_mode.map(|m| match m {
                ProxyMode::Missing => "missing".to_string(),
                ProxyMode::All => "all".to_string(),
            }),
        })
        .collect();
    let total = endpoints.len();
    Ok(EndpointListResponse {
        total,
        base_count: total,
        dynamic_count: 0,
        endpoints,
    })
}

async fn tool_list_endpoints(backend: &McpBackend, arguments: Value) -> CallToolResult {
    let args: ListEndpointsArgs = match serde_json::from_value(arguments) {
        Ok(a) => a,
        Err(err) => return error_result(format!("Invalid arguments: {err}")),
    };

    let response = match (args.yaml, args.config_path) {
        (Some(_), Some(_)) => {
            return error_result("Provide either 'yaml' or 'config_path', not both");
        }
        (Some(yaml), None) => {
            if yaml.len() > MAX_MCP_INLINE_YAML_BYTES {
                return error_result(format!(
                    "Inline 'yaml' exceeds maximum size of {MAX_MCP_INLINE_YAML_BYTES} bytes"
                ));
            }
            if !backend.allow_filesystem() {
                if let Err(msg) = reject_external_file_refs(&yaml) {
                    return error_result(msg);
                }
            }
            let config = match ConfigLoader::parse_str(&yaml) {
                Ok(c) => c,
                Err(err) => return error_result(format!("Failed to parse config: {err:#}")),
            };
            match offline_endpoint_list(&config) {
                Ok(list) => list,
                Err(err) => return error_result(err),
            }
        }
        (None, Some(path)) => {
            if !backend.allow_filesystem() {
                return error_result(
                    "Filesystem argument 'config_path' is forbidden over HTTP MCP (CWE-22); pass inline 'yaml' or omit arguments to list live endpoints",
                );
            }
            let config = match ConfigLoader::from_file(path) {
                Ok(c) => c,
                Err(err) => return error_result(format!("Failed to load config: {err:#}")),
            };
            match offline_endpoint_list(&config) {
                Ok(list) => list,
                Err(err) => return error_result(err),
            }
        }
        (None, None) => match backend {
            McpBackend::Live(state) => live_endpoint_list(state),
            McpBackend::Stdio {
                admin_client: Some(client),
            } => match client.list_endpoints().await {
                Ok(list) => list,
                Err(err) => return error_result(err),
            },
            McpBackend::Stdio { admin_client: None } => {
                return error_result(
                    "Live endpoint listing requires --admin-url <url> (or pass 'config_path' / 'yaml' for offline inspection)",
                );
            }
        },
    };

    match serde_json::to_value(response) {
        Ok(val) => bounded_json_result(val, false),
        Err(err) => error_result(format!("Failed to serialize endpoint list: {err}")),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryRequestsArgs {
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    endpoint: Option<String>,
    #[serde(default)]
    matched: Option<bool>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    session: Option<String>,
}

fn bounded_requests_result(mut requests: Vec<JournalEntry>) -> CallToolResult {
    for entry in &mut requests {
        redact_journal_entry(entry);
    }
    let total = requests.len();
    let mut truncated = false;

    loop {
        let payload = json!({
            "total": total,
            "returned": requests.len(),
            "truncated": truncated,
            "requests": requests
        });
        let size = serde_json::to_string_pretty(&payload)
            .map(|s| s.len())
            .unwrap_or(usize::MAX);
        if size <= MAX_MCP_TOOL_RESULT_BYTES || requests.is_empty() {
            return bounded_json_result(payload, false);
        }
        requests.pop();
        truncated = true;
    }
}

async fn tool_query_requests(backend: &McpBackend, arguments: Value) -> CallToolResult {
    let args: QueryRequestsArgs = match serde_json::from_value(arguments) {
        Ok(a) => a,
        Err(err) => return error_result(format!("Invalid arguments: {err}")),
    };

    let session = match validate_session_opt(args.session.as_deref()) {
        Ok(s) => s,
        Err(msg) => return error_result(msg),
    };

    let limit = match args.limit {
        Some(0) => return error_result("Parameter 'limit' must be at least 1"),
        Some(n) => n.min(MAX_MCP_QUERY_LIMIT),
        None => DEFAULT_MCP_QUERY_LIMIT,
    };

    let filter = JournalFilter {
        method: args.method,
        path: args.path,
        endpoint: args.endpoint,
        matched: args.matched,
        limit: Some(limit),
        session,
    };

    let requests = match backend {
        McpBackend::Live(state) => state.journal.query(&filter),
        McpBackend::Stdio {
            admin_client: Some(client),
        } => match client.query_requests(&filter).await {
            Ok(resp) => resp.requests,
            Err(err) => return error_result(err),
        },
        McpBackend::Stdio { admin_client: None } => {
            return error_result(
                "Tool 'molock_query_requests' requires a running Molock instance (--admin-url <url>)",
            );
        }
    };

    bounded_requests_result(requests)
}

async fn tool_verify_requests(backend: &McpBackend, arguments: Value) -> CallToolResult {
    let mut req: VerifyRequest = match serde_json::from_value(arguments) {
        Ok(r) => r,
        Err(err) => return error_result(format!("Invalid arguments: {err}")),
    };

    match validate_session_opt(req.session.as_deref()) {
        Ok(s) => req.session = s,
        Err(msg) => return error_result(msg),
    }

    let mut response = match backend {
        McpBackend::Live(state) => match state.journal.verify(&req) {
            Ok(resp) => resp,
            Err(err) => return error_result(format!("{err:#}")),
        },
        McpBackend::Stdio {
            admin_client: Some(client),
        } => match client.verify_requests(&req).await {
            Ok(resp) => resp,
            Err(err) => return error_result(err),
        },
        McpBackend::Stdio { admin_client: None } => {
            return error_result(
                "Tool 'molock_verify_requests' requires a running Molock instance (--admin-url <url>)",
            );
        }
    };

    for entry in &mut response.recent_requests {
        redact_journal_entry(entry);
    }

    match serde_json::to_value(response) {
        Ok(val) => bounded_json_result(val, false),
        Err(err) => error_result(format!("Failed to serialize verify response: {err}")),
    }
}

async fn tool_reset_state(backend: &McpBackend, arguments: Value) -> CallToolResult {
    let req: StateResetRequest = match serde_json::from_value(arguments) {
        Ok(r) => r,
        Err(err) => return error_result(format!("Invalid arguments: {err}")),
    };

    let session = match validate_session_opt(req.session.as_deref()) {
        Ok(s) => s,
        Err(msg) => return error_result(msg),
    };
    let key = req.key.filter(|k| !k.trim().is_empty());

    let response = match backend {
        McpBackend::Live(state) => {
            let state_manager = state.rule_engine.load().state_manager();
            let cleared_keys = match (session.as_deref(), key.as_deref()) {
                (Some(sess), Some(k)) => state_manager.reset_session_matching(sess, k),
                (Some(sess), None) => state_manager.reset_session(sess),
                (None, Some(k)) => state_manager.reset_matching(k),
                (None, None) => state_manager.reset_all(),
            };
            StateResetResponse {
                reset: true,
                cleared_keys,
            }
        }
        McpBackend::Stdio {
            admin_client: Some(client),
        } => {
            let payload = StateResetRequest { key, session };
            match client.reset_state(&payload).await {
                Ok(resp) => resp,
                Err(err) => return error_result(err),
            }
        }
        McpBackend::Stdio { admin_client: None } => {
            return error_result(
                "Tool 'molock_reset_state' requires a running Molock instance (--admin-url <url>)",
            );
        }
    };

    match serde_json::to_value(response) {
        Ok(val) => bounded_json_result(val, false),
        Err(err) => error_result(format!("Failed to serialize state reset response: {err}")),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpsertStubArgs {
    #[serde(default)]
    name: Option<String>,
    endpoint: Endpoint,
}

async fn tool_upsert_stub(backend: &McpBackend, arguments: Value) -> CallToolResult {
    let args: UpsertStubArgs = match serde_json::from_value(arguments) {
        Ok(a) => a,
        Err(err) => return error_result(format!("Invalid arguments: {err}")),
    };

    let mut endpoint = args.endpoint;
    let stub_name = match args
        .name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        Some(explicit) => {
            if !endpoint.name.trim().is_empty() && endpoint.name != explicit {
                return error_result(format!(
                    "Endpoint body name '{}' does not match 'name' argument '{explicit}'",
                    endpoint.name
                ));
            }
            endpoint.name = explicit.clone();
            explicit
        }
        None => {
            if endpoint.name.trim().is_empty() {
                return error_result("Dynamic stub requires a non-empty 'name' or 'endpoint.name'");
            }
            endpoint.name.clone()
        }
    };

    if let Err(err) = validate_dynamic_stub(&endpoint) {
        return error_result(err.to_string());
    }

    let response = match backend {
        McpBackend::Live(state) => {
            match state
                .stub_store
                .upsert(&stub_name, endpoint, &state.rule_engine)
            {
                Ok((ep, created)) => DynamicStubResponse {
                    name: ep.name,
                    method: ep.method.to_ascii_uppercase(),
                    path: ep.path,
                    source: "dynamic".to_string(),
                    created,
                },
                Err(err) => return error_result(err.to_string()),
            }
        }
        McpBackend::Stdio {
            admin_client: Some(client),
        } => match client.upsert_stub(&stub_name, &endpoint).await {
            Ok(resp) => resp,
            Err(err) => return error_result(err),
        },
        McpBackend::Stdio { admin_client: None } => {
            return error_result(
                "Tool 'molock_upsert_stub' requires a running Molock instance (--admin-url <url>)",
            );
        }
    };

    match serde_json::to_value(response) {
        Ok(val) => bounded_json_result(val, false),
        Err(err) => error_result(format!("Failed to serialize dynamic stub response: {err}")),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteStubArgs {
    name: String,
}

async fn tool_delete_stub(backend: &McpBackend, arguments: Value) -> CallToolResult {
    let args: DeleteStubArgs = match serde_json::from_value(arguments) {
        Ok(a) => a,
        Err(err) => return error_result(format!("Invalid arguments: {err}")),
    };

    let name = args.name.trim();
    if name.is_empty() {
        return error_result("Parameter 'name' cannot be empty");
    }

    let response = match backend {
        McpBackend::Live(state) => match state.stub_store.delete(name, &state.rule_engine) {
            Ok(()) => json!({ "deleted": true, "name": name }),
            Err(err) => return error_result(err.to_string()),
        },
        McpBackend::Stdio {
            admin_client: Some(client),
        } => match client.delete_stub(name).await {
            Ok(resp) => match serde_json::to_value(resp) {
                Ok(val) => val,
                Err(err) => {
                    return error_result(format!("Failed to serialize delete stub response: {err}"))
                }
            },
            Err(err) => return error_result(err),
        },
        McpBackend::Stdio { admin_client: None } => {
            return error_result(
                "Tool 'molock_delete_stub' requires a running Molock instance (--admin-url <url>)",
            );
        }
    };

    bounded_json_result(response, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::REDACTED_HEADER_VALUE;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn sample_live_backend() -> McpBackend {
        let cfg = Config::default();
        let engine = Arc::new(RuleEngine::new(&[]));
        McpBackend::Live(Box::new(AppState::new(cfg, engine)))
    }

    #[test]
    fn test_tool_definitions_count_and_names() {
        let defs = tool_definitions();
        let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "molock_validate_config",
                "molock_import_openapi",
                "molock_list_endpoints",
                "molock_query_requests",
                "molock_verify_requests",
                "molock_reset_state",
                "molock_upsert_stub",
                "molock_delete_stub",
            ]
        );
    }

    #[tokio::test]
    async fn test_http_cwe22_blocks_paths_and_inline_file_refs() {
        let live = sample_live_backend();

        for (tool, args) in [
            (
                "molock_validate_config",
                json!({ "config_path": "/etc/passwd" }),
            ),
            (
                "molock_validate_config",
                json!({ "yaml": "openapi_specs:\n  - /etc/passwd\n" }),
            ),
            (
                "molock_validate_config",
                json!({ "yaml": "endpoints:\n  - name: S\n    method: GET\n    path: /s\n    schema_file: /etc/passwd\n    responses:\n      - status: 200\n" }),
            ),
            (
                "molock_validate_config",
                json!({ "yaml": "endpoints:\n  - name: B\n    method: GET\n    path: /b\n    responses:\n      - status: 200\n        body_file: /etc/passwd\n" }),
            ),
            (
                "molock_validate_config",
                json!({ "yaml": "endpoints:\n  - name: C\n    method: GET\n    path: /c\n    responses:\n      - status: 200\n        callbacks:\n          - url: https://example.com\n            body_file: /etc/passwd\n" }),
            ),
            (
                "molock_import_openapi",
                json!({ "openapi_path": "/etc/passwd" }),
            ),
            (
                "molock_import_openapi",
                json!({ "spec": "openapi: '3.0.3'\npaths: {}", "output_path": "/tmp/out.yaml" }),
            ),
            (
                "molock_list_endpoints",
                json!({ "config_path": "/etc/passwd" }),
            ),
            (
                "molock_list_endpoints",
                json!({ "yaml": "endpoints:\n  - name: B\n    method: GET\n    path: /b\n    responses:\n      - status: 200\n        body_file: /etc/passwd\n" }),
            ),
            (
                "molock_upsert_stub",
                json!({
                    "endpoint": {
                        "name": "Evil",
                        "method": "GET",
                        "path": "/evil",
                        "responses": [{ "status": 200, "body_file": "/etc/passwd", "default": true }]
                    }
                }),
            ),
        ] {
            let res = execute_tool(&live, tool, args).await.unwrap();
            assert!(res.is_error, "expected CWE-22 rejection for {tool}");
        }
    }

    #[tokio::test]
    async fn test_stdio_without_admin_url_reports_clear_error_for_live_tools() {
        let stdio = McpBackend::Stdio { admin_client: None };
        for (tool, args) in [
            ("molock_list_endpoints", json!({})),
            ("molock_query_requests", json!({})),
            ("molock_verify_requests", json!({ "exact": 1 })),
            ("molock_reset_state", json!({})),
            (
                "molock_upsert_stub",
                json!({
                    "endpoint": {
                        "name": "Dyn",
                        "method": "GET",
                        "path": "/dyn",
                        "responses": [{ "status": 200, "body": "ok", "default": true }]
                    }
                }),
            ),
            ("molock_delete_stub", json!({ "name": "Dyn" })),
        ] {
            let res = execute_tool(&stdio, tool, args).await.unwrap();
            assert!(
                res.is_error,
                "expected error for {tool} without --admin-url"
            );
            assert!(res.content[0].text.contains("--admin-url"));
        }
    }

    #[test]
    fn test_bounded_requests_result_redacts_and_truncates_large_payloads() {
        let large_body = "x".repeat(4000);
        let entries: Vec<JournalEntry> = (0..100)
            .map(|i| JournalEntry {
                id: format!("req-{i}"),
                session: Some("sess-1".to_string()),
                timestamp: "2026-12-30T00:00:00Z".to_string(),
                method: "POST".to_string(),
                path: "/orders".to_string(),
                query: String::new(),
                headers: HashMap::from([
                    (
                        "authorization".to_string(),
                        "Bearer test-secret-token".to_string(),
                    ),
                    ("x-trace".to_string(), "ok".to_string()),
                ]),
                body_preview: Some(large_body.clone()),
                body_size: large_body.len(),
                client_ip: "127.0.0.1".to_string(),
                matched: true,
                endpoint_name: Some("Orders".to_string()),
                matched_route: "/orders".to_string(),
                status: 201,
                latency_ms: 1.5,
            })
            .collect();

        let res = bounded_requests_result(entries);
        assert!(!res.is_error);
        assert!(res.content[0].text.len() <= MAX_MCP_TOOL_RESULT_BYTES);
        let structured = res.structured_content.unwrap();
        assert_eq!(structured["truncated"], true);
        assert_eq!(structured["total"], 100);
        assert!(structured["returned"].as_u64().unwrap() < 100);
        let first = &structured["requests"][0];
        assert_eq!(first["headers"]["authorization"], REDACTED_HEADER_VALUE);
        assert_eq!(first["headers"]["x-trace"], "ok");
    }

    #[tokio::test]
    async fn test_inline_validate_import_and_list_endpoints_succeed() {
        let live = sample_live_backend();
        let spec = r#"
openapi: "3.0.3"
info:
  title: Demo
  version: "1.0.0"
paths:
  /ping:
    get:
      responses:
        "200":
          description: ok
"#;
        let imported = execute_tool(&live, "molock_import_openapi", json!({ "spec": spec }))
            .await
            .unwrap();
        assert!(!imported.is_error);
        let yaml = imported.structured_content.unwrap()["yaml"]
            .as_str()
            .unwrap()
            .to_string();

        let validated = execute_tool(&live, "molock_validate_config", json!({ "yaml": yaml }))
            .await
            .unwrap();
        assert!(!validated.is_error);
        assert_eq!(validated.structured_content.unwrap()["valid"], true);

        let listed = execute_tool(&live, "molock_list_endpoints", json!({ "yaml": yaml }))
            .await
            .unwrap();
        assert!(!listed.is_error);
        assert_eq!(listed.structured_content.unwrap()["total"], 1);
    }

    #[test]
    fn test_bounded_json_result_truncates_oversized_single_value() {
        let huge = json!({ "blob": "a".repeat(MAX_MCP_TOOL_RESULT_BYTES + 1024) });
        let res = bounded_json_result(huge, false);
        assert!(res.content[0].text.len() <= MAX_MCP_TOOL_RESULT_BYTES);
        assert!(res.structured_content.is_none());
        assert!(res.content[0].text.contains("truncated"));
    }

    #[tokio::test]
    async fn test_query_requests_rejects_zero_limit_and_bad_session() {
        let live = sample_live_backend();
        let bad_limit = execute_tool(&live, "molock_query_requests", json!({ "limit": 0 }))
            .await
            .unwrap();
        assert!(bad_limit.is_error);

        let bad_session = execute_tool(
            &live,
            "molock_query_requests",
            json!({ "session": "bad session!" }),
        )
        .await
        .unwrap();
        assert!(bad_session.is_error);
    }
}
