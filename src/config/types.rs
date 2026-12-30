// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::Duration;

const fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Config {
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub telemetry: TelemetryConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<ProxyConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub openapi_specs: Vec<String>,
    #[serde(default)]
    pub endpoints: Vec<Endpoint>,
}

/// Forwarding policy for upstream proxy routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProxyMode {
    /// Forward only requests that fail to match a local mock rule or response.
    #[default]
    Missing,
    /// Always forward requests in scope directly to `target_url`.
    All,
}

/// Upstream HTTP proxy configuration (global or per-endpoint).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyConfig {
    pub target_url: String,
    #[serde(default)]
    pub mode: ProxyMode,
    #[serde(default = "default_proxy_timeout")]
    pub timeout: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub preserve_host: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strip_headers: Vec<String>,
    #[serde(
        default = "default_redact_headers",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub redact_headers: Vec<String>,
}

fn default_proxy_timeout() -> String {
    "10s".to_string()
}

fn default_redact_headers() -> Vec<String> {
    vec![
        "authorization".to_string(),
        "cookie".to_string(),
        "set-cookie".to_string(),
        "x-api-key".to_string(),
    ]
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            target_url: String::new(),
            mode: ProxyMode::default(),
            timeout: default_proxy_timeout(),
            preserve_host: false,
            strip_headers: Vec::new(),
            redact_headers: default_redact_headers(),
        }
    }
}

impl ProxyConfig {
    /// Parses `timeout` into a positive `Duration`.
    ///
    /// # Errors
    ///
    /// Returns an error if `timeout` has an invalid duration format or is zero.
    pub fn parse_timeout(&self) -> anyhow::Result<Duration> {
        let duration = parse_duration_str(&self.timeout)?;
        if duration.is_zero() {
            anyhow::bail!("Proxy timeout must be greater than 0");
        }
        Ok(duration)
    }
}

/// Optional Cross-Origin Resource Sharing (`CORS`) policy for browser clients and E2E suites.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorsConfig {
    /// Allowed origin values (`"*"` or explicit `http://` / `https://` origins without paths).
    #[serde(default = "default_cors_allow_origins")]
    pub allow_origins: Vec<String>,
    /// Allowed HTTP methods (`"*"` or valid HTTP method tokens).
    #[serde(default = "default_cors_allow_methods")]
    pub allow_methods: Vec<String>,
    /// Allowed request header names (`"*"` or valid HTTP header names).
    #[serde(default = "default_cors_allow_headers")]
    pub allow_headers: Vec<String>,
    /// Response header names exposed to browser scripts (`"*"` forbidden with credentials).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expose_headers: Vec<String>,
    /// Whether to emit `Access-Control-Allow-Credentials: true`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_credentials: bool,
    /// Optional preflight cache lifetime in seconds (`Access-Control-Max-Age`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_age: Option<u64>,
}

fn default_cors_allow_origins() -> Vec<String> {
    vec!["*".to_string()]
}

fn default_cors_allow_methods() -> Vec<String> {
    vec![
        "GET".to_string(),
        "POST".to_string(),
        "PUT".to_string(),
        "PATCH".to_string(),
        "DELETE".to_string(),
        "HEAD".to_string(),
        "OPTIONS".to_string(),
    ]
}

fn default_cors_allow_headers() -> Vec<String> {
    vec!["*".to_string()]
}

impl Default for CorsConfig {
    fn default() -> Self {
        Self {
            allow_origins: default_cors_allow_origins(),
            allow_methods: default_cors_allow_methods(),
            allow_headers: default_cors_allow_headers(),
            expose_headers: Vec::new(),
            allow_credentials: false,
            max_age: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_workers")]
    pub workers: usize,
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_max_request_size")]
    pub max_request_size: usize,
    #[serde(default = "default_admin_prefix")]
    pub admin_prefix: String,
    #[serde(default)]
    pub admin_port: Option<u16>,
    #[serde(default = "default_max_journal_entries")]
    pub max_journal_entries: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cors: Option<CorsConfig>,
}

const fn default_max_journal_entries() -> usize {
    1000
}

const fn default_port() -> u16 {
    8080
}

const fn default_workers() -> usize {
    4
}

fn default_host() -> String {
    "0.0.0.0".to_string()
}

const fn default_max_request_size() -> usize {
    10 * 1024 * 1024 // 10MB
}

fn default_admin_prefix() -> String {
    "/__molock".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetryConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default = "default_service_name")]
    pub service_name: String,
    #[serde(default = "default_service_version")]
    pub service_version: String,
    #[serde(default = "default_endpoint")]
    pub endpoint: String,
    #[serde(default = "default_protocol")]
    pub protocol: String,
    #[serde(default = "default_sampling_rate")]
    pub sampling_rate: f64,
    #[serde(default = "default_log_level")]
    pub log_level: String,
    #[serde(default = "default_log_format")]
    pub log_format: String,
    #[serde(default = "default_timeout_seconds")]
    pub timeout_seconds: u64,
    #[serde(default = "default_export_batch_size")]
    pub export_batch_size: usize,
    #[serde(default = "default_export_timeout_millis")]
    pub export_timeout_millis: u64,
}

const fn default_enabled() -> bool {
    true
}

fn default_service_name() -> String {
    "molock".to_string()
}

fn default_endpoint() -> String {
    "http://localhost:4317".to_string()
}

fn default_protocol() -> String {
    "grpc".to_string()
}

const fn default_sampling_rate() -> f64 {
    1.0
}

fn default_log_level() -> String {
    "info".to_string()
}

fn default_log_format() -> String {
    "json".to_string()
}

fn default_service_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

const fn default_timeout_seconds() -> u64 {
    30
}

const fn default_export_batch_size() -> usize {
    512
}

const fn default_export_timeout_millis() -> u64 {
    30000
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Endpoint {
    pub name: String,
    pub method: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub stateful: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_regex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers_regex: Option<HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_regex: Option<HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<ProxyConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub responses: Vec<Response>,
}

/// Synthetic TCP/HTTP transport fault injection modes for a [`Response`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FaultConfig {
    /// Drop the TCP connection before writing HTTP response headers or body.
    #[serde(alias = "EmptyResponse")]
    EmptyResponse,
    /// Send HTTP chunked transfer framing and reset the connection without the `0\r\n\r\n` terminator.
    #[serde(alias = "MalformedChunk")]
    MalformedChunk,
    /// Advertise a full `Content-Length` header and drop the socket midway through the body.
    #[serde(alias = "TruncatedBody")]
    TruncatedBody,
    /// Trickle fixed-size byte chunks separated by `chunk_delay` intervals (slowloris/read-timeout simulation).
    #[serde(alias = "SlowDrip")]
    SlowDrip {
        #[serde(default = "default_drip_chunk_bytes")]
        chunk_bytes: usize,
        #[serde(default = "default_drip_chunk_delay")]
        chunk_delay: String,
    },
}

const fn default_drip_chunk_bytes() -> usize {
    16
}

fn default_drip_chunk_delay() -> String {
    "100ms".to_string()
}

impl FaultConfig {
    /// Returns the stable `snake_case` fault identifier used in telemetry and logs.
    #[must_use]
    pub const fn kind_label(&self) -> &'static str {
        match self {
            Self::EmptyResponse => "empty_response",
            Self::MalformedChunk => "malformed_chunk",
            Self::TruncatedBody => "truncated_body",
            Self::SlowDrip { .. } => "slow_drip",
        }
    }
}

/// Single Server-Sent Event (`text/event-stream`) item streamed incrementally to clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SseEvent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub data: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<Delay>,
}

/// Asynchronous outbound HTTP webhook / callback triggered when a [`Response`] matches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallbackConfig {
    pub url: String,
    #[serde(default = "default_callback_method")]
    pub method: String,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub headers: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_file: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub template: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<Delay>,
    #[serde(default = "default_callback_timeout")]
    pub timeout: String,
}

fn default_callback_method() -> String {
    "POST".to_string()
}

fn default_callback_timeout() -> String {
    "10s".to_string()
}

impl Default for CallbackConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            method: default_callback_method(),
            headers: HashMap::new(),
            body: None,
            body_file: None,
            template: false,
            delay: None,
            timeout: default_callback_timeout(),
        }
    }
}

impl CallbackConfig {
    /// Parses `timeout` into a positive `Duration`.
    ///
    /// # Errors
    ///
    /// Returns an error if `timeout` has an invalid duration format or is zero.
    pub fn parse_timeout(&self) -> anyhow::Result<Duration> {
        let duration = parse_duration_str(&self.timeout)?;
        if duration.is_zero() {
            anyhow::bail!("Callback timeout must be greater than 0");
        }
        Ok(duration)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    pub status: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<Delay>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_file: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub template: bool,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub headers: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probability: Option<f64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub default: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fault: Option<FaultConfig>,
    #[serde(default, alias = "stream", skip_serializing_if = "Option::is_none")]
    pub sse: Option<Vec<SseEvent>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub callbacks: Vec<CallbackConfig>,
}

impl Default for Response {
    fn default() -> Self {
        Self {
            status: 200,
            delay: None,
            body: None,
            body_file: None,
            template: false,
            headers: HashMap::new(),
            condition: None,
            probability: None,
            default: false,
            fault: None,
            sse: None,
            callbacks: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delay {
    Fixed(String),
    Range(String),
}

impl Serialize for Delay {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            Self::Fixed(s) | Self::Range(s) => serializer.serialize_str(s),
        }
    }
}

impl<'de> Deserialize<'de> for Delay {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        if s.contains('-') {
            Ok(Self::Range(s))
        } else {
            Ok(Self::Fixed(s))
        }
    }
}

impl Delay {
    /// Parses the delay into a `Duration`.
    ///
    /// # Errors
    ///
    /// Returns an error if the delay format is invalid or if the range is logically incorrect.
    pub fn parse_duration(&self) -> anyhow::Result<Duration> {
        match self {
            Self::Fixed(delay_str) => parse_duration_str(delay_str),
            Self::Range(range_str) => {
                let parts: Vec<&str> = range_str.split('-').collect();
                if parts.len() != 2 {
                    anyhow::bail!("Invalid delay range format: {range_str}");
                }
                let min = parse_duration_str(parts[0])?;
                let max = parse_duration_str(parts[1])?;
                if min > max {
                    anyhow::bail!("Min delay cannot be greater than max delay");
                }
                Ok(min)
            }
        }
    }

    /// Parses the delay into a range of `Duration`s.
    ///
    /// # Errors
    ///
    /// Returns an error if the delay format is invalid or if the range is logically incorrect.
    pub fn parse_range(&self) -> anyhow::Result<(Duration, Duration)> {
        match self {
            Self::Fixed(delay_str) => {
                let duration = parse_duration_str(delay_str)?;
                Ok((duration, duration))
            }
            Self::Range(range_str) => {
                let parts: Vec<&str> = range_str.split('-').collect();
                if parts.len() != 2 {
                    anyhow::bail!("Invalid delay range format: {range_str}");
                }
                let min = parse_duration_str(parts[0])?;
                let max = parse_duration_str(parts[1])?;
                if min > max {
                    anyhow::bail!("Min delay cannot be greater than max delay");
                }
                Ok((min, max))
            }
        }
    }
}

fn parse_duration_str(duration_str: &str) -> anyhow::Result<Duration> {
    let duration_str = duration_str.trim();
    if let Some(stripped) = duration_str.strip_suffix("ms") {
        let ms = stripped
            .parse::<u64>()
            .map_err(|e| anyhow::anyhow!("Invalid milliseconds: {e}"))?;
        Ok(Duration::from_millis(ms))
    } else if let Some(stripped) = duration_str.strip_suffix('s') {
        let secs = stripped
            .parse::<u64>()
            .map_err(|e| anyhow::anyhow!("Invalid seconds: {e}"))?;
        Ok(Duration::from_secs(secs))
    } else {
        anyhow::bail!("Invalid duration format: {duration_str}");
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            port: default_port(),
            workers: default_workers(),
            host: default_host(),
            max_request_size: default_max_request_size(),
            admin_prefix: default_admin_prefix(),
            admin_port: None,
            max_journal_entries: default_max_journal_entries(),
            cors: None,
        }
    }
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled(),
            service_name: default_service_name(),
            service_version: default_service_version(),
            endpoint: default_endpoint(),
            protocol: default_protocol(),
            sampling_rate: default_sampling_rate(),
            log_level: default_log_level(),
            log_format: default_log_format(),
            timeout_seconds: default_timeout_seconds(),
            export_batch_size: default_export_batch_size(),
            export_timeout_millis: default_export_timeout_millis(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_fixed_delay() {
        let delay = Delay::Fixed("100ms".to_string());
        assert_eq!(delay.parse_duration().unwrap(), Duration::from_millis(100));

        let delay = Delay::Fixed("2s".to_string());
        assert_eq!(delay.parse_duration().unwrap(), Duration::from_secs(2));
    }

    #[test]
    fn test_parse_range_delay() {
        let delay = Delay::Range("100ms-500ms".to_string());
        let (min, max) = delay.parse_range().unwrap();
        assert_eq!(min, Duration::from_millis(100));
        assert_eq!(max, Duration::from_millis(500));
    }

    #[test]
    fn test_invalid_delay_format() {
        let delay = Delay::Fixed("100".to_string());
        assert!(delay.parse_duration().is_err());

        let delay = Delay::Range("100ms-".to_string());
        assert!(delay.parse_range().is_err());
    }

    #[test]
    fn test_default_config() {
        let config = Config::default();
        assert_eq!(config.server.port, 8080);
        assert_eq!(config.server.workers, 4);
        assert!(config.telemetry.enabled);
        assert_eq!(config.telemetry.log_level, "info");
    }

    #[test]
    fn test_default_telemetry_service_version_matches_pkg() {
        let config = TelemetryConfig::default();
        assert_eq!(config.service_version, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn test_endpoint_deserialization_with_schema() {
        let json = r#"{
            "name": "Test Schema",
            "method": "POST",
            "path": "/api/data",
            "schema": {
                "type": "object",
                "properties": {
                    "id": { "type": "integer" }
                }
            },
            "responses": []
        }"#;
        let endpoint: Endpoint = serde_json::from_str(json).unwrap();
        assert!(endpoint.schema.is_some());
        let schema = endpoint.schema.unwrap();
        assert_eq!(schema["properties"]["id"]["type"], "integer");
    }

    #[test]
    fn test_endpoint_deserialization_with_schema_file() {
        let json = r#"{
            "name": "Test Schema File",
            "method": "POST",
            "path": "/api/data",
            "schema_file": "schemas/user.json",
            "responses": []
        }"#;
        let endpoint: Endpoint = serde_json::from_str(json).unwrap();
        assert_eq!(endpoint.schema_file, Some("schemas/user.json".to_string()));
    }

    #[test]
    fn test_endpoint_deserialization_with_regex() {
        let json = r#"{
            "name": "Test Regex",
            "method": "GET",
            "path": "/users/:id",
            "path_regex": "^/users/[0-9]+$",
            "headers_regex": {
                "X-Auth-Token": "^[a-zA-Z0-9]+$"
            },
            "query_regex": {
                "page": "^[0-9]+$"
            },
            "responses": []
        }"#;
        let endpoint: Endpoint = serde_json::from_str(json).unwrap();
        assert_eq!(endpoint.path_regex, Some("^/users/[0-9]+$".to_string()));
        assert_eq!(
            endpoint.headers_regex.as_ref().unwrap().get("X-Auth-Token"),
            Some(&"^[a-zA-Z0-9]+$".to_string())
        );
        assert_eq!(
            endpoint.query_regex.as_ref().unwrap().get("page"),
            Some(&"^[0-9]+$".to_string())
        );
    }

    #[test]
    fn test_delay_deserialization_and_serialization() {
        let fixed: Delay = serde_json::from_str(r#""100ms""#).unwrap();
        assert_eq!(fixed, Delay::Fixed("100ms".to_string()));
        assert_eq!(serde_json::to_string(&fixed).unwrap(), r#""100ms""#);

        let range: Delay = serde_json::from_str(r#""20ms-80ms""#).unwrap();
        assert_eq!(range, Delay::Range("20ms-80ms".to_string()));
        assert_eq!(serde_json::to_string(&range).unwrap(), r#""20ms-80ms""#);
    }

    #[test]
    fn test_config_deserialization_defaults_server_and_telemetry() {
        let yaml = r#"
endpoints:
  - name: "Minimal"
    method: GET
    path: "/minimal"
    responses:
      - status: 200
        delay: 20ms-80ms
"#;
        let config: Config = serde_saphyr::from_str(yaml).unwrap();
        assert_eq!(config.server.port, 8080);
        assert!(config.telemetry.enabled);
        assert_eq!(
            config.endpoints[0].responses[0].delay,
            Some(Delay::Range("20ms-80ms".to_string()))
        );
    }
}
