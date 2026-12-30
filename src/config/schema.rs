// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use serde_json::{json, Value};

/// Builds the Draft 2020-12 JSON Schema describing Molock's YAML configuration (`molock-config.yaml`).
#[must_use]
pub fn config_json_schema() -> Value {
    let mut defs = serde_json::Map::new();
    defs.insert("Duration".to_string(), duration_schema());
    defs.insert("Delay".to_string(), delay_schema());
    defs.insert("ProxyMode".to_string(), proxy_mode_schema());
    defs.insert("ProxyConfig".to_string(), proxy_config_schema());
    defs.insert("CorsConfig".to_string(), cors_config_schema());
    defs.insert("ServerConfig".to_string(), server_config_schema());
    defs.insert("TelemetryConfig".to_string(), telemetry_config_schema());
    defs.insert("Endpoint".to_string(), endpoint_schema());
    defs.insert("FaultConfig".to_string(), fault_config_schema());
    defs.insert("SseEvent".to_string(), sse_event_schema());
    defs.insert("CallbackConfig".to_string(), callback_config_schema());
    defs.insert("Response".to_string(), response_schema());

    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://fike.github.io/molock/schemas/molock-config.schema.json",
        "title": "Molock Configuration",
        "description": "Configuration schema for the Molock HTTP mock server (molock-config.yaml).",
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "server": { "$ref": "#/$defs/ServerConfig" },
            "telemetry": { "$ref": "#/$defs/TelemetryConfig" },
            "proxy": {
                "anyOf": [
                    { "$ref": "#/$defs/ProxyConfig" },
                    { "type": "null" }
                ]
            },
            "openapi_specs": {
                "type": "array",
                "description": "Paths to OpenAPI 3.x YAML/JSON specs expanded into mock endpoints.",
                "items": { "type": "string", "minLength": 1 },
                "default": []
            },
            "endpoints": {
                "type": "array",
                "description": "Static, parameterized, regex, stateful, SSE, or fault-injected mock endpoints.",
                "items": { "$ref": "#/$defs/Endpoint" },
                "default": []
            }
        },
        "$defs": Value::Object(defs)
    })
}

fn duration_schema() -> Value {
    json!({
        "type": "string",
        "description": "Positive or zero duration string ending in 'ms' or 's' (for example, '100ms' or '10s').",
        "pattern": "^[0-9]+(ms|s)$"
    })
}

fn delay_schema() -> Value {
    json!({
        "type": "string",
        "description": "Fixed delay ('50ms', '2s') or randomized delay range ('20ms-80ms', '1s-3s').",
        "pattern": "^[0-9]+(ms|s)(-[0-9]+(ms|s))?$"
    })
}

fn proxy_mode_schema() -> Value {
    json!({
        "type": "string",
        "description": "Upstream proxy forwarding policy.",
        "enum": ["missing", "all"],
        "default": "missing"
    })
}

fn proxy_config_schema() -> Value {
    json!({
        "type": "object",
        "description": "Upstream HTTP reverse-proxy configuration (global or per-endpoint).",
        "additionalProperties": false,
        "required": ["target_url"],
        "properties": {
            "target_url": {
                "type": "string",
                "description": "Upstream base URL (must use http:// or https://).",
                "minLength": 1,
                "pattern": "^https?://.+"
            },
            "mode": { "$ref": "#/$defs/ProxyMode" },
            "timeout": { "$ref": "#/$defs/Duration", "default": "10s" },
            "preserve_host": { "type": "boolean", "default": false },
            "strip_headers": {
                "type": "array",
                "items": { "type": "string" },
                "default": []
            },
            "redact_headers": {
                "type": "array",
                "items": { "type": "string" },
                "default": ["authorization", "cookie", "set-cookie", "x-api-key"]
            }
        }
    })
}

fn cors_config_schema() -> Value {
    json!({
        "type": "object",
        "description": "Optional Cross-Origin Resource Sharing (CORS) policy for browser clients and E2E suites.",
        "additionalProperties": false,
        "properties": {
            "allow_origins": {
                "type": "array",
                "description": "Allowed origins ('*' or explicit http(s) origins without paths).",
                "minItems": 1,
                "items": { "type": "string", "minLength": 1 },
                "default": ["*"]
            },
            "allow_methods": {
                "type": "array",
                "description": "Allowed HTTP methods ('*' or valid HTTP method names).",
                "minItems": 1,
                "items": { "type": "string", "minLength": 1 },
                "default": ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"]
            },
            "allow_headers": {
                "type": "array",
                "description": "Allowed request header names ('*' or valid HTTP header names).",
                "items": { "type": "string", "minLength": 1 },
                "default": ["*"]
            },
            "expose_headers": {
                "type": "array",
                "description": "Response header names exposed to browser scripts ('*' disallowed with credentials).",
                "items": { "type": "string", "minLength": 1 },
                "default": []
            },
            "allow_credentials": {
                "type": "boolean",
                "default": false
            },
            "max_age": {
                "type": ["integer", "null"],
                "minimum": 0
            }
        }
    })
}

fn server_config_schema() -> Value {
    json!({
        "type": "object",
        "description": "HTTP listener, worker pool, admin control-plane, and journal settings.",
        "additionalProperties": false,
        "properties": {
            "port": { "type": "integer", "minimum": 1, "maximum": 65535, "default": 8080 },
            "workers": { "type": "integer", "minimum": 1, "default": 4 },
            "host": { "type": "string", "default": "0.0.0.0" },
            "max_request_size": { "type": "integer", "minimum": 0, "default": 10_485_760 },
            "admin_prefix": { "type": "string", "pattern": "^/.+", "default": "/__molock" },
            "admin_port": { "type": ["integer", "null"], "minimum": 1, "maximum": 65535 },
            "max_journal_entries": { "type": "integer", "minimum": 0, "default": 1000 },
            "cors": {
                "anyOf": [
                    { "$ref": "#/$defs/CorsConfig" },
                    { "type": "null" }
                ]
            }
        }
    })
}

fn telemetry_config_schema() -> Value {
    json!({
        "type": "object",
        "description": "OpenTelemetry trace, metric, and structured logging configuration.",
        "additionalProperties": false,
        "properties": {
            "enabled": { "type": "boolean", "default": true },
            "service_name": { "type": "string", "default": "molock" },
            "service_version": { "type": "string", "default": env!("CARGO_PKG_VERSION") },
            "endpoint": {
                "type": "string",
                "pattern": "^https?://.+",
                "default": "http://localhost:4317"
            },
            "protocol": { "type": "string", "enum": ["grpc", "http"], "default": "grpc" },
            "sampling_rate": { "type": "number", "minimum": 0.0, "maximum": 1.0, "default": 1.0 },
            "log_level": { "type": "string", "default": "info" },
            "log_format": { "type": "string", "enum": ["json", "pretty"], "default": "json" },
            "timeout_seconds": { "type": "integer", "minimum": 1, "default": 30 },
            "export_batch_size": { "type": "integer", "minimum": 1, "default": 512 },
            "export_timeout_millis": { "type": "integer", "minimum": 1, "default": 30000 }
        }
    })
}

fn endpoint_schema() -> Value {
    json!({
        "type": "object",
        "description": "Mock HTTP route definition with optional matching constraints, schema validation, and responses.",
        "additionalProperties": false,
        "required": ["name", "method", "path"],
        "properties": {
            "name": { "type": "string", "minLength": 1 },
            "method": { "type": "string", "minLength": 1 },
            "path": { "type": "string", "minLength": 1 },
            "stateful": { "type": "boolean", "default": false },
            "state_key": { "type": ["string", "null"] },
            "schema": {
                "type": ["object", "boolean", "null"],
                "description": "Inline JSON Schema validating incoming request bodies."
            },
            "schema_file": {
                "type": ["string", "null"],
                "description": "Path to an external JSON Schema file (mutually exclusive with 'schema')."
            },
            "path_regex": { "type": ["string", "null"] },
            "headers_regex": {
                "type": ["object", "null"],
                "additionalProperties": { "type": "string" }
            },
            "query_regex": {
                "type": ["object", "null"],
                "additionalProperties": { "type": "string" }
            },
            "proxy": {
                "anyOf": [
                    { "$ref": "#/$defs/ProxyConfig" },
                    { "type": "null" }
                ]
            },
            "responses": {
                "type": "array",
                "items": { "$ref": "#/$defs/Response" },
                "default": []
            }
        }
    })
}

fn fault_config_schema() -> Value {
    json!({
        "description": "Synthetic TCP/HTTP transport fault injection configuration.",
        "oneOf": [
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["type"],
                "properties": {
                    "type": { "type": "string", "enum": ["empty_response", "EmptyResponse"] }
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["type"],
                "properties": {
                    "type": { "type": "string", "enum": ["malformed_chunk", "MalformedChunk"] }
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["type"],
                "properties": {
                    "type": { "type": "string", "enum": ["truncated_body", "TruncatedBody"] }
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["type"],
                "properties": {
                    "type": { "type": "string", "enum": ["slow_drip", "SlowDrip"] },
                    "chunk_bytes": { "type": "integer", "minimum": 1, "default": 16 },
                    "chunk_delay": { "$ref": "#/$defs/Duration", "default": "100ms" }
                }
            }
        ]
    })
}

fn sse_event_schema() -> Value {
    json!({
        "type": "object",
        "description": "Single Server-Sent Event item streamed incrementally.",
        "additionalProperties": false,
        "required": ["data"],
        "properties": {
            "event": { "type": ["string", "null"] },
            "id": { "type": ["string", "null"] },
            "data": { "type": "string" },
            "retry": { "type": ["integer", "null"], "minimum": 0 },
            "delay": {
                "anyOf": [
                    { "$ref": "#/$defs/Delay" },
                    { "type": "null" }
                ]
            }
        }
    })
}

fn callback_config_schema() -> Value {
    json!({
        "type": "object",
        "description": "Asynchronous outbound HTTP webhook/callback triggered on response match.",
        "additionalProperties": false,
        "required": ["url"],
        "properties": {
            "url": { "type": "string", "minLength": 1 },
            "method": { "type": "string", "minLength": 1, "default": "POST" },
            "headers": {
                "type": "object",
                "additionalProperties": { "type": "string" },
                "default": {}
            },
            "body": { "type": ["string", "null"] },
            "body_file": { "type": ["string", "null"] },
            "template": { "type": "boolean", "default": false },
            "delay": {
                "anyOf": [
                    { "$ref": "#/$defs/Delay" },
                    { "type": "null" }
                ]
            },
            "timeout": { "$ref": "#/$defs/Duration", "default": "10s" }
        }
    })
}

fn response_schema() -> Value {
    let sse_array = json!({
        "anyOf": [
            {
                "type": "array",
                "minItems": 1,
                "items": { "$ref": "#/$defs/SseEvent" }
            },
            { "type": "null" }
        ]
    });
    let mut stream_alias = sse_array.clone();
    stream_alias.as_object_mut().expect("object").insert(
        "description".to_string(),
        Value::String("Alias for 'sse'.".to_string()),
    );

    json!({
        "type": "object",
        "description": "HTTP response definition with optional condition, probability, delay, fault, SSE stream, or callbacks.",
        "additionalProperties": false,
        "required": ["status"],
        "properties": {
            "status": { "type": "integer", "minimum": 100, "maximum": 599 },
            "delay": {
                "anyOf": [
                    { "$ref": "#/$defs/Delay" },
                    { "type": "null" }
                ]
            },
            "body": { "type": ["string", "null"] },
            "body_file": { "type": ["string", "null"] },
            "template": { "type": "boolean", "default": false },
            "headers": {
                "type": "object",
                "additionalProperties": { "type": "string" },
                "default": {}
            },
            "condition": { "type": ["string", "null"] },
            "probability": { "type": ["number", "null"], "minimum": 0.0, "maximum": 1.0 },
            "default": { "type": "boolean", "default": false },
            "fault": {
                "anyOf": [
                    { "$ref": "#/$defs/FaultConfig" },
                    { "type": "null" }
                ]
            },
            "sse": sse_array,
            "stream": stream_alias,
            "callbacks": {
                "type": "array",
                "items": { "$ref": "#/$defs/CallbackConfig" },
                "default": []
            }
        }
    })
}

/// Serializes [`config_json_schema`] as pretty-printed JSON.
///
/// # Errors
///
/// Returns an error if JSON serialization fails.
pub fn config_json_schema_pretty() -> anyhow::Result<String> {
    Ok(serde_json::to_string_pretty(&config_json_schema())?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::types::{
        CallbackConfig, Config, CorsConfig, Delay, Endpoint, FaultConfig, ProxyConfig, ProxyMode,
        Response, ServerConfig, SseEvent, TelemetryConfig,
    };
    use std::collections::HashMap;

    fn assert_all_keys_in_schema(value: &Value, props: &Value, type_name: &str) {
        let obj = value.as_object().expect("serialized value must be object");
        let schema_props = props.as_object().expect("schema properties must be object");
        for key in obj.keys() {
            assert!(
                schema_props.contains_key(key),
                "Field '{type_name}.{key}' is missing from config JSON Schema"
            );
        }
    }

    #[test]
    fn test_schema_compiles_and_matches_all_config_fields() {
        let schema = config_json_schema();
        let validator = jsonschema::validator_for(&schema).expect("schema must compile");

        let full_config = Config {
            server: ServerConfig {
                admin_port: Some(9091),
                cors: Some(CorsConfig {
                    allow_origins: vec!["https://app.example.com".to_string()],
                    allow_methods: vec![
                        "GET".to_string(),
                        "POST".to_string(),
                        "OPTIONS".to_string(),
                    ],
                    allow_headers: vec!["Content-Type".to_string(), "Authorization".to_string()],
                    expose_headers: vec!["X-Request-ID".to_string()],
                    allow_credentials: true,
                    max_age: Some(600),
                }),
                ..ServerConfig::default()
            },
            telemetry: TelemetryConfig::default(),
            proxy: Some(ProxyConfig {
                target_url: "http://127.0.0.1:9000".to_string(),
                mode: ProxyMode::Missing,
                preserve_host: true,
                strip_headers: vec!["x-strip".to_string()],
                ..ProxyConfig::default()
            }),
            openapi_specs: vec!["specs/petstore.yaml".to_string()],
            endpoints: vec![Endpoint {
                name: "Full".to_string(),
                method: "POST".to_string(),
                path: "/full/:id".to_string(),
                stateful: true,
                state_key: Some("client_ip".to_string()),
                schema: Some(json!({"type": "object"})),
                schema_file: Some("schemas/full.json".to_string()),
                path_regex: Some("^/full/[0-9]+$".to_string()),
                headers_regex: Some(HashMap::from([("accept".to_string(), "json".to_string())])),
                query_regex: Some(HashMap::from([("v".to_string(), "^1$".to_string())])),
                proxy: Some(ProxyConfig {
                    target_url: "https://upstream.example.com".to_string(),
                    mode: ProxyMode::All,
                    preserve_host: true,
                    strip_headers: vec!["x-drop".to_string()],
                    ..ProxyConfig::default()
                }),
                responses: vec![Response {
                    status: 200,
                    delay: Some(Delay::Range("20ms-80ms".to_string())),
                    body: Some("{\"ok\":true}".to_string()),
                    body_file: Some("fixtures/ok.json".to_string()),
                    template: true,
                    headers: HashMap::from([(
                        "Content-Type".to_string(),
                        "application/json".to_string(),
                    )]),
                    condition: Some("id == '1'".to_string()),
                    probability: Some(0.5),
                    default: true,
                    fault: Some(FaultConfig::SlowDrip {
                        chunk_bytes: 32,
                        chunk_delay: "50ms".to_string(),
                    }),
                    sse: Some(vec![SseEvent {
                        event: Some("tick".to_string()),
                        id: Some("1".to_string()),
                        data: "hello".to_string(),
                        retry: Some(1000),
                        delay: Some(Delay::Fixed("10ms".to_string())),
                    }]),
                    callbacks: vec![CallbackConfig {
                        url: "https://hooks.example.com/cb".to_string(),
                        method: "POST".to_string(),
                        headers: HashMap::from([("X-Sig".to_string(), "abc".to_string())]),
                        body: Some("{\"event\":\"ok\"}".to_string()),
                        body_file: Some("fixtures/cb.json".to_string()),
                        template: true,
                        delay: Some(Delay::Range("10ms-20ms".to_string())),
                        timeout: "5s".to_string(),
                    }],
                }],
            }],
        };

        let val = serde_json::to_value(&full_config).unwrap();
        let errors: Vec<String> = validator.iter_errors(&val).map(|e| e.to_string()).collect();
        assert!(errors.is_empty(), "Full config failed schema: {errors:?}");

        let defs = &schema["$defs"];
        assert_all_keys_in_schema(&val, &schema["properties"], "Config");
        assert_all_keys_in_schema(
            &val["server"],
            &defs["ServerConfig"]["properties"],
            "ServerConfig",
        );
        assert_all_keys_in_schema(
            &val["server"]["cors"],
            &defs["CorsConfig"]["properties"],
            "CorsConfig",
        );
        assert_all_keys_in_schema(
            &val["telemetry"],
            &defs["TelemetryConfig"]["properties"],
            "TelemetryConfig",
        );
        assert_all_keys_in_schema(
            &val["proxy"],
            &defs["ProxyConfig"]["properties"],
            "ProxyConfig",
        );
        assert_all_keys_in_schema(
            &val["endpoints"][0],
            &defs["Endpoint"]["properties"],
            "Endpoint",
        );
        assert_all_keys_in_schema(
            &val["endpoints"][0]["responses"][0],
            &defs["Response"]["properties"],
            "Response",
        );
        assert_all_keys_in_schema(
            &val["endpoints"][0]["responses"][0]["sse"][0],
            &defs["SseEvent"]["properties"],
            "SseEvent",
        );
        assert_all_keys_in_schema(
            &val["endpoints"][0]["responses"][0]["callbacks"][0],
            &defs["CallbackConfig"]["properties"],
            "CallbackConfig",
        );

        let pretty = config_json_schema_pretty().unwrap();
        let reparsed: Value = serde_json::from_str(&pretty).unwrap();
        assert_eq!(reparsed, schema);
    }

    #[test]
    fn test_all_checked_in_configs_validate_against_schema() {
        let schema = config_json_schema();
        let validator = jsonschema::validator_for(&schema).unwrap();

        let paths = [
            "config/molock-config.yaml",
            "config/benchmark-config.yaml",
            "config/benchmark-docker-config.yaml",
            "config/benchmark-stress-config.yaml",
            "config/examples/error-injection.yaml",
        ];

        for path in paths {
            let raw = std::fs::read_to_string(path).unwrap();
            let val: Value = serde_saphyr::from_str(&raw)
                .unwrap_or_else(|e| panic!("failed to parse {path}: {e}"));
            let errors: Vec<String> = validator.iter_errors(&val).map(|e| e.to_string()).collect();
            assert!(
                errors.is_empty(),
                "Checked-in config '{path}' failed schema validation: {errors:?}"
            );
        }
    }

    #[test]
    fn test_schema_rejects_invalid_and_accepts_aliases() {
        let schema = config_json_schema();
        let validator = jsonschema::validator_for(&schema).unwrap();

        // Unknown top-level field
        assert!(!validator.is_valid(&json!({ "unknown_key": 1 })));
        // Invalid port
        assert!(!validator.is_valid(&json!({ "server": { "port": 0 } })));
        // Invalid status code
        assert!(!validator.is_valid(&json!({
            "endpoints": [{
                "name": "BadStatus",
                "method": "GET",
                "path": "/x",
                "responses": [{ "status": 999 }]
            }]
        })));
        // Invalid telemetry protocol
        assert!(!validator.is_valid(&json!({
            "telemetry": { "protocol": "udp" }
        })));
        // Invalid delay string
        assert!(!validator.is_valid(&json!({
            "endpoints": [{
                "name": "BadDelay",
                "method": "GET",
                "path": "/x",
                "responses": [{ "status": 200, "delay": "100" }]
            }]
        })));

        // Accepted aliases: `stream` for `sse` and PascalCase FaultConfig variants
        assert!(validator.is_valid(&json!({
            "endpoints": [{
                "name": "StreamAlias",
                "method": "GET",
                "path": "/stream",
                "responses": [{
                    "status": 200,
                    "stream": [{ "data": "ping" }]
                }]
            }]
        })));
        for variant in [
            json!({ "type": "EmptyResponse" }),
            json!({ "type": "MalformedChunk" }),
            json!({ "type": "TruncatedBody" }),
            json!({ "type": "SlowDrip", "chunk_bytes": 8, "chunk_delay": "25ms" }),
        ] {
            assert!(validator.is_valid(&json!({
                "endpoints": [{
                    "name": "FaultAlias",
                    "method": "GET",
                    "path": "/fault",
                    "responses": [{ "status": 200, "fault": variant }]
                }]
            })));
        }
    }
}
