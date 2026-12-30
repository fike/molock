// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::config::types::Config;
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Structured diagnostic item emitted by offline configuration validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationDiagnostic {
    /// Validation stage where the error occurred (`load` or `compile`).
    pub stage: String,
    /// Actionable human-readable diagnostic message.
    pub message: String,
}

/// Result of validating a Molock configuration file or inline YAML document without binding sockets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationReport {
    /// Whether the configuration loaded, validated, and compiled cleanly.
    pub valid: bool,
    /// Source file path or label describing the validated configuration.
    pub config_path: String,
    /// Number of effective endpoints (including expanded `openapi_specs`) when loading succeeded.
    pub endpoint_count: usize,
    /// Number of referenced `openapi_specs` entries when loading succeeded.
    pub openapi_spec_count: usize,
    /// Validation diagnostics collected during validation (empty when `valid` is `true`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<ValidationDiagnostic>,
}

pub struct ConfigLoader;

impl ConfigLoader {
    /// Loads configuration from a YAML file.
    ///
    /// Resolves relative `schema_file` paths against the configuration file's parent
    /// directory (falling back to the current working directory) and validates all
    /// schemas, regex patterns, and rules.
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be read, if a referenced `schema_file` cannot
    /// be loaded, or if the YAML content is invalid or fails validation.
    pub fn from_file<P: AsRef<Path>>(path: P) -> anyhow::Result<Config> {
        let content = fs::read_to_string(&path)
            .with_context(|| format!("Failed to read config file: {}", path.as_ref().display()))?;

        Self::parse_with_base_dir(&content, path.as_ref().parent())
    }

    /// Parses configuration from a YAML string.
    ///
    /// # Errors
    ///
    /// Returns an error if the YAML content is invalid, a referenced `schema_file` cannot
    /// be loaded, or configuration validation fails.
    pub fn parse_str(content: &str) -> anyhow::Result<Config> {
        Self::parse_with_base_dir(content, None)
    }

    /// Loads, validates, and compiles a configuration file offline, returning a structured report.
    #[must_use]
    pub fn validate_file<P: AsRef<Path>>(path: P) -> ValidationReport {
        let path_ref = path.as_ref();
        let label = path_ref.display().to_string();
        match Self::from_file(path_ref) {
            Ok(config) => Self::compile_validation_report(config, label),
            Err(err) => ValidationReport {
                valid: false,
                config_path: label,
                endpoint_count: 0,
                openapi_spec_count: 0,
                errors: vec![ValidationDiagnostic {
                    stage: "load".to_string(),
                    message: format!("{err:#}"),
                }],
            },
        }
    }

    /// Parses, validates, and compiles an inline YAML configuration string offline, returning a structured report.
    #[must_use]
    pub fn validate_str_report(content: &str, source_label: &str) -> ValidationReport {
        let label = source_label.to_string();
        match Self::parse_str(content) {
            Ok(config) => Self::compile_validation_report(config, label),
            Err(err) => ValidationReport {
                valid: false,
                config_path: label,
                endpoint_count: 0,
                openapi_spec_count: 0,
                errors: vec![ValidationDiagnostic {
                    stage: "load".to_string(),
                    message: format!("{err:#}"),
                }],
            },
        }
    }

    fn compile_validation_report(config: Config, config_path: String) -> ValidationReport {
        let endpoint_count = config.endpoints.len();
        let openapi_spec_count = config.openapi_specs.len();
        match crate::rules::RuleEngine::try_new(&config.endpoints) {
            Ok(_) => ValidationReport {
                valid: true,
                config_path,
                endpoint_count,
                openapi_spec_count,
                errors: Vec::new(),
            },
            Err(err) => ValidationReport {
                valid: false,
                config_path,
                endpoint_count,
                openapi_spec_count,
                errors: vec![ValidationDiagnostic {
                    stage: "compile".to_string(),
                    message: format!("{err:#}"),
                }],
            },
        }
    }

    fn parse_with_base_dir(content: &str, base_dir: Option<&Path>) -> anyhow::Result<Config> {
        let mut config: Config = serde_saphyr::from_str(content)
            .with_context(|| "Failed to parse YAML configuration")?;

        Self::resolve_external_files(&mut config, base_dir)?;
        Self::validate(&config)?;

        Ok(config)
    }

    fn resolve_path_relative_to_config(rel_or_abs: &str, base_dir: Option<&Path>) -> PathBuf {
        let candidate = Path::new(rel_or_abs);
        if candidate.is_absolute() {
            candidate.to_path_buf()
        } else if let Some(dir) = base_dir {
            let relative_to_config = dir.join(candidate);
            if relative_to_config.exists() {
                relative_to_config
            } else {
                candidate.to_path_buf()
            }
        } else {
            candidate.to_path_buf()
        }
    }

    fn resolve_external_files(config: &mut Config, base_dir: Option<&Path>) -> anyhow::Result<()> {
        for endpoint in &mut config.endpoints {
            if endpoint.schema.is_some() && endpoint.schema_file.is_some() {
                anyhow::bail!(
                    "Endpoint '{}' cannot specify both 'schema' and 'schema_file'",
                    endpoint.name
                );
            }

            if let Some(ref rel_or_abs) = endpoint.schema_file {
                if rel_or_abs.trim().is_empty() {
                    anyhow::bail!(
                        "Endpoint '{}' has an empty 'schema_file' path",
                        endpoint.name
                    );
                }

                let resolved_path = Self::resolve_path_relative_to_config(rel_or_abs, base_dir);
                let raw_schema = fs::read_to_string(&resolved_path).with_context(|| {
                    format!(
                        "Failed to read schema_file '{}' for endpoint '{}'",
                        resolved_path.display(),
                        endpoint.name
                    )
                })?;

                let parsed_schema: serde_json::Value = serde_json::from_str(&raw_schema)
                    .with_context(|| {
                        format!(
                            "Invalid JSON in schema_file '{}' for endpoint '{}'",
                            resolved_path.display(),
                            endpoint.name
                        )
                    })?;

                endpoint.schema = Some(parsed_schema);
            }

            for response in &mut endpoint.responses {
                if response.body.is_some() && response.body_file.is_some() {
                    anyhow::bail!(
                        "Endpoint '{}' response cannot specify both 'body' and 'body_file'",
                        endpoint.name
                    );
                }

                if let Some(ref rel_or_abs) = response.body_file {
                    if rel_or_abs.trim().is_empty() {
                        anyhow::bail!("Endpoint '{}' has an empty 'body_file' path", endpoint.name);
                    }
                    let resolved_path = Self::resolve_path_relative_to_config(rel_or_abs, base_dir);
                    response.body_file = Some(resolved_path.to_string_lossy().into_owned());
                }

                for cb in &mut response.callbacks {
                    if cb.body.is_some() && cb.body_file.is_some() {
                        anyhow::bail!(
                            "Endpoint '{}' callback cannot specify both 'body' and 'body_file'",
                            endpoint.name
                        );
                    }
                    if let Some(ref rel_or_abs) = cb.body_file {
                        if rel_or_abs.trim().is_empty() {
                            anyhow::bail!(
                                "Endpoint '{}' callback has an empty 'body_file' path",
                                endpoint.name
                            );
                        }
                        let resolved_path =
                            Self::resolve_path_relative_to_config(rel_or_abs, base_dir);
                        cb.body_file = Some(resolved_path.to_string_lossy().into_owned());
                    }
                }
            }
        }

        if !config.openapi_specs.is_empty() {
            let mut existing_routes: std::collections::HashSet<(String, String)> = config
                .endpoints
                .iter()
                .map(|ep| (ep.method.to_ascii_uppercase(), ep.path.clone()))
                .collect();
            let mut used_names: std::collections::HashSet<String> =
                config.endpoints.iter().map(|ep| ep.name.clone()).collect();

            for spec_entry in config.openapi_specs.clone() {
                if spec_entry.trim().is_empty() {
                    anyhow::bail!("Config 'openapi_specs' path cannot be empty");
                }
                let resolved_spec = Self::resolve_path_relative_to_config(&spec_entry, base_dir);
                let imported = crate::config::openapi_import::OpenApiImporter::endpoints_from_file(
                    &resolved_spec,
                )?;
                for mut ep in imported {
                    let key = (ep.method.to_ascii_uppercase(), ep.path.clone());
                    if existing_routes.contains(&key) {
                        continue;
                    }
                    if !used_names.insert(ep.name.clone()) {
                        let base = ep.name.clone();
                        let mut suffix = 2_usize;
                        loop {
                            let candidate = format!("{base} (#{suffix})");
                            if used_names.insert(candidate.clone()) {
                                ep.name = candidate;
                                break;
                            }
                            suffix += 1;
                        }
                    }
                    existing_routes.insert(key);
                    config.endpoints.push(ep);
                }
            }
        }

        Ok(())
    }

    fn validate(config: &Config) -> anyhow::Result<()> {
        if config.server.port == 0 {
            anyhow::bail!("Server port cannot be 0");
        }

        if config.server.workers == 0 {
            anyhow::bail!("Number of workers cannot be 0");
        }

        let trimmed_prefix = config.server.admin_prefix.trim_end_matches('/');
        if !config.server.admin_prefix.starts_with('/') || trimmed_prefix.is_empty() {
            anyhow::bail!(
                "Invalid server.admin_prefix '{}': must start with '/' and not be root '/'",
                config.server.admin_prefix
            );
        }

        if let Some(admin_port) = config.server.admin_port {
            if admin_port == 0 {
                anyhow::bail!("Server admin_port cannot be 0");
            }
            if admin_port == config.server.port {
                anyhow::bail!("Server admin_port ({admin_port}) cannot equal server.port");
            }
        }

        if let Some(ref cors) = config.server.cors {
            Self::validate_cors_config(cors)?;
        }

        if !(0.0..=1.0).contains(&config.telemetry.sampling_rate) {
            anyhow::bail!("Sampling rate must be between 0.0 and 1.0");
        }

        // Validate telemetry endpoint URL
        if config.telemetry.enabled {
            Self::validate_telemetry_config(&config.telemetry)?;
        }

        if let Some(ref proxy) = config.proxy {
            Self::validate_proxy_config(proxy, "global proxy")?;
        }

        let mut seen_names = std::collections::HashSet::with_capacity(config.endpoints.len());
        for endpoint in &config.endpoints {
            Self::validate_endpoint(endpoint)?;
            if !seen_names.insert(endpoint.name.as_str()) {
                anyhow::bail!("Duplicate endpoint name '{}'", endpoint.name);
            }
        }

        Ok(())
    }

    fn validate_cors_config(cors: &crate::config::types::CorsConfig) -> anyhow::Result<()> {
        if cors.allow_origins.is_empty() {
            anyhow::bail!("server.cors.allow_origins cannot be empty");
        }

        let mut has_wildcard_origin = false;
        for origin in &cors.allow_origins {
            let trimmed = origin.trim();
            if trimmed.is_empty() {
                anyhow::bail!("server.cors.allow_origins entries cannot be empty");
            }
            if trimmed == "*" {
                has_wildcard_origin = true;
                continue;
            }
            let parsed = reqwest::Url::parse(trimmed)
                .with_context(|| format!("Invalid server.cors origin URL '{trimmed}'"))?;
            let scheme = parsed.scheme();
            if scheme != "http" && scheme != "https" {
                anyhow::bail!("server.cors origin '{trimmed}' must use http:// or https:// scheme");
            }
            if parsed.host().is_none() {
                anyhow::bail!("server.cors origin '{trimmed}' must have a host");
            }
            if (parsed.path() != "/" && !parsed.path().is_empty())
                || parsed.query().is_some()
                || parsed.fragment().is_some()
            {
                anyhow::bail!(
                    "server.cors origin '{trimmed}' must not include a path, query, or fragment"
                );
            }
        }

        if has_wildcard_origin && cors.allow_credentials {
            anyhow::bail!(
                "server.cors cannot combine allow_origins: [\"*\"] with allow_credentials: true"
            );
        }

        if cors.allow_methods.is_empty() {
            anyhow::bail!("server.cors.allow_methods cannot be empty");
        }
        for method in &cors.allow_methods {
            let trimmed = method.trim();
            if trimmed.is_empty() {
                anyhow::bail!("server.cors.allow_methods entries cannot be empty");
            }
            if trimmed != "*" && trimmed.parse::<http::Method>().is_err() {
                anyhow::bail!("Invalid HTTP method '{trimmed}' in server.cors.allow_methods");
            }
        }

        for header_name in &cors.allow_headers {
            let trimmed = header_name.trim();
            if trimmed.is_empty() {
                anyhow::bail!("server.cors.allow_headers entries cannot be empty");
            }
            if trimmed != "*" && trimmed.parse::<http::header::HeaderName>().is_err() {
                anyhow::bail!("Invalid header name '{trimmed}' in server.cors.allow_headers");
            }
        }

        for header_name in &cors.expose_headers {
            let trimmed = header_name.trim();
            if trimmed.is_empty() {
                anyhow::bail!("server.cors.expose_headers entries cannot be empty");
            }
            if trimmed == "*" {
                if cors.allow_credentials {
                    anyhow::bail!(
                        "server.cors cannot combine expose_headers: [\"*\"] with allow_credentials: true"
                    );
                }
                continue;
            }
            if trimmed.parse::<http::header::HeaderName>().is_err() {
                anyhow::bail!("Invalid header name '{trimmed}' in server.cors.expose_headers");
            }
        }

        Ok(())
    }

    fn validate_proxy_config(
        proxy: &crate::config::types::ProxyConfig,
        scope: &str,
    ) -> anyhow::Result<()> {
        if proxy.target_url.trim().is_empty() {
            anyhow::bail!("Proxy target_url cannot be empty in {scope}");
        }

        let url = reqwest::Url::parse(&proxy.target_url).with_context(|| {
            format!("Invalid proxy target_url '{}' in {scope}", proxy.target_url)
        })?;

        let scheme = url.scheme();
        if scheme != "http" && scheme != "https" {
            anyhow::bail!("Proxy target_url must use http:// or https:// scheme in {scope}");
        }

        if url.host().is_none() {
            anyhow::bail!("Proxy target_url must have a host in {scope}");
        }

        proxy
            .parse_timeout()
            .with_context(|| format!("Invalid proxy timeout in {scope}"))?;

        Ok(())
    }

    fn validate_telemetry_config(
        config: &crate::config::types::TelemetryConfig,
    ) -> anyhow::Result<()> {
        // Validate endpoint URL
        if config.endpoint.is_empty() {
            anyhow::bail!("Telemetry endpoint cannot be empty");
        }

        // Try to parse the URL to validate format
        if let Ok(url) = reqwest::Url::parse(&config.endpoint) {
            // Check if URL has a scheme
            if url.scheme().is_empty() {
                anyhow::bail!("Telemetry endpoint must have a scheme (http:// or https://)");
            }

            // Check for valid schemes
            let scheme = url.scheme();
            if scheme != "http" && scheme != "https" {
                anyhow::bail!("Telemetry endpoint must use http:// or https:// scheme");
            }

            // Check if URL has a host
            if url.host().is_none() {
                anyhow::bail!("Telemetry endpoint must have a host");
            }
        } else {
            anyhow::bail!(
                "Invalid telemetry endpoint URL format: {endpoint}",
                endpoint = config.endpoint
            );
        }

        // Validate protocol
        let protocol = config.protocol.to_lowercase();
        if protocol != "http" && protocol != "grpc" {
            anyhow::bail!(
                "Telemetry protocol must be 'http' or 'grpc', got '{protocol}'",
                protocol = config.protocol
            );
        }

        // Validate timeout
        if config.timeout_seconds == 0 {
            anyhow::bail!("Telemetry timeout must be greater than 0");
        }

        // Validate export batch size
        if config.export_batch_size == 0 {
            anyhow::bail!("Telemetry export batch size must be greater than 0");
        }

        // Validate export timeout
        if config.export_timeout_millis == 0 {
            anyhow::bail!("Telemetry export timeout must be greater than 0");
        }

        Ok(())
    }

    /// Validates a single endpoint definition (required fields, proxy config, regexes,
    /// inline JSON schema, conditions, templates, delays, SSE events, and callbacks).
    ///
    /// # Errors
    ///
    /// Returns an error if any field on `endpoint` fails validation.
    pub fn validate_endpoint(endpoint: &crate::config::types::Endpoint) -> anyhow::Result<()> {
        if endpoint.name.is_empty() {
            anyhow::bail!("Endpoint name cannot be empty");
        }

        if endpoint.method.is_empty() {
            anyhow::bail!("Endpoint method cannot be empty");
        }

        if endpoint.path.is_empty() {
            anyhow::bail!("Endpoint path cannot be empty");
        }

        if let Some(ref proxy) = endpoint.proxy {
            Self::validate_proxy_config(proxy, &format!("endpoint '{}'", endpoint.name))?;
        }

        if endpoint.responses.is_empty() && endpoint.proxy.is_none() {
            anyhow::bail!("Endpoint must have at least one response");
        }

        if endpoint.responses.iter().filter(|r| r.default).count() > 1 {
            anyhow::bail!("Endpoint can have at most one default response");
        }

        if let Some(ref path_re_str) = endpoint.path_regex {
            regex::Regex::new(path_re_str).with_context(|| {
                format!(
                    "Invalid path_regex '{}' for endpoint '{}'",
                    path_re_str, endpoint.name
                )
            })?;
        }

        if let Some(ref headers_regex) = endpoint.headers_regex {
            for (header, re_str) in headers_regex {
                regex::Regex::new(re_str).with_context(|| {
                    format!(
                        "Invalid headers_regex '{}' for header '{header}' on endpoint '{}'",
                        re_str, endpoint.name
                    )
                })?;
            }
        }

        if let Some(ref query_regex) = endpoint.query_regex {
            for (param, re_str) in query_regex {
                regex::Regex::new(re_str).with_context(|| {
                    format!(
                        "Invalid query_regex '{}' for param '{param}' on endpoint '{}'",
                        re_str, endpoint.name
                    )
                })?;
            }
        }

        if let Some(ref schema_val) = endpoint.schema {
            jsonschema::validator_for(schema_val).map_err(|e| {
                anyhow::anyhow!("Invalid JSON schema for endpoint '{}': {e}", endpoint.name)
            })?;
        }

        for response in &endpoint.responses {
            Self::validate_response(response)?;
            if let Some(ref condition) = response.condition {
                crate::rules::condition::CompiledCondition::compile(condition).with_context(
                    || {
                        format!(
                            "Invalid condition '{}' on endpoint '{}'",
                            condition, endpoint.name
                        )
                    },
                )?;
            }
            if let Some(ref body) = response.body {
                crate::rules::template::validate_template(body).with_context(|| {
                    format!("Invalid body template on endpoint '{}'", endpoint.name)
                })?;
            }
            for (hdr_name, hdr_val) in &response.headers {
                crate::rules::template::validate_template(hdr_val).with_context(|| {
                    format!(
                        "Invalid header '{hdr_name}' template on endpoint '{}'",
                        endpoint.name
                    )
                })?;
            }
            if let Some(ref events) = response.sse {
                for (ev_idx, ev) in events.iter().enumerate() {
                    crate::rules::template::validate_template(&ev.data).with_context(|| {
                        format!(
                            "Invalid SSE event #{ev_idx} data template on endpoint '{}'",
                            endpoint.name
                        )
                    })?;
                    if let Some(ref ev_name) = ev.event {
                        crate::rules::template::validate_template(ev_name).with_context(|| {
                            format!(
                                "Invalid SSE event #{ev_idx} event name template on endpoint '{}'",
                                endpoint.name
                            )
                        })?;
                    }
                    if let Some(ref ev_id) = ev.id {
                        crate::rules::template::validate_template(ev_id).with_context(|| {
                            format!(
                                "Invalid SSE event #{ev_idx} id template on endpoint '{}'",
                                endpoint.name
                            )
                        })?;
                    }
                }
            }
            for (cb_idx, cb) in response.callbacks.iter().enumerate() {
                if crate::rules::template::is_dynamic_template(&cb.url) {
                    crate::rules::template::validate_template(&cb.url).with_context(|| {
                        format!(
                            "Invalid callback #{cb_idx} url template on endpoint '{}'",
                            endpoint.name
                        )
                    })?;
                }
                if let Some(ref cb_body) = cb.body {
                    crate::rules::template::validate_template(cb_body).with_context(|| {
                        format!(
                            "Invalid callback #{cb_idx} body template on endpoint '{}'",
                            endpoint.name
                        )
                    })?;
                }
                for (hdr_name, hdr_val) in &cb.headers {
                    crate::rules::template::validate_template(hdr_val).with_context(|| {
                        format!(
                            "Invalid callback #{cb_idx} header '{hdr_name}' template on endpoint '{}'",
                            endpoint.name
                        )
                    })?;
                }
            }
        }

        Ok(())
    }

    fn validate_response(response: &crate::config::types::Response) -> anyhow::Result<()> {
        if response.status < 100 || response.status >= 600 {
            anyhow::bail!(
                "Invalid HTTP status code: {status}",
                status = response.status
            );
        }

        if let Some(probability) = response.probability {
            if !(0.0..=1.0).contains(&probability) {
                anyhow::bail!("Probability must be between 0.0 and 1.0");
            }
        }

        if let Some(delay) = &response.delay {
            if let Err(e) = delay.parse_duration() {
                anyhow::bail!("Invalid delay format: {e}");
            }
        }

        if response.body.is_some() && response.body_file.is_some() {
            anyhow::bail!("Response cannot specify both 'body' and 'body_file'");
        }

        if let Some(ref body_file) = response.body_file {
            if body_file.trim().is_empty() {
                anyhow::bail!("Response 'body_file' path cannot be empty");
            }
            let raw_bytes = fs::read(body_file)
                .with_context(|| format!("Failed to read response body_file '{body_file}'"))?;
            if response.template {
                let text = std::str::from_utf8(&raw_bytes).with_context(|| {
                    format!(
                        "Response body_file '{body_file}' with template: true must be valid UTF-8"
                    )
                })?;
                crate::rules::template::validate_template(text)
                    .with_context(|| format!("Invalid template in body_file '{body_file}'"))?;
            }
        }

        if let Some(crate::config::types::FaultConfig::SlowDrip {
            chunk_bytes,
            chunk_delay,
        }) = &response.fault
        {
            if *chunk_bytes == 0 {
                anyhow::bail!("SlowDrip chunk_bytes must be greater than 0");
            }
            crate::config::types::Delay::Fixed(chunk_delay.clone())
                .parse_duration()
                .with_context(|| format!("Invalid SlowDrip chunk_delay '{chunk_delay}'"))?;
        }

        if let Some(ref events) = response.sse {
            if events.is_empty() {
                anyhow::bail!("Response sse event list cannot be empty");
            }
            if response.body.is_some() || response.body_file.is_some() || response.fault.is_some() {
                anyhow::bail!(
                    "Response with 'sse' cannot also define 'body', 'body_file', or 'fault'"
                );
            }
            for ev in events {
                if let Some(ref d) = ev.delay {
                    d.parse_duration()
                        .with_context(|| "Invalid SSE event delay format")?;
                }
            }
        }

        for cb in &response.callbacks {
            Self::validate_callback(cb)?;
        }

        Ok(())
    }

    fn validate_callback(cb: &crate::config::types::CallbackConfig) -> anyhow::Result<()> {
        if cb.url.trim().is_empty() {
            anyhow::bail!("Callback 'url' cannot be empty");
        }
        if !crate::rules::template::is_dynamic_template(&cb.url) {
            let parsed = reqwest::Url::parse(&cb.url)
                .with_context(|| format!("Invalid callback url '{}'", cb.url))?;
            let scheme = parsed.scheme();
            if scheme != "http" && scheme != "https" {
                anyhow::bail!("Callback url must use http:// or https:// scheme");
            }
            if parsed.host().is_none() {
                anyhow::bail!("Callback url must have a host");
            }
        }

        let trimmed_method = cb.method.trim();
        if trimmed_method.is_empty()
            || reqwest::Method::from_bytes(trimmed_method.as_bytes()).is_err()
        {
            anyhow::bail!("Invalid callback HTTP method '{}'", cb.method);
        }

        cb.parse_timeout()
            .with_context(|| "Invalid callback timeout")?;

        if let Some(ref delay) = cb.delay {
            delay
                .parse_duration()
                .with_context(|| "Invalid callback delay format")?;
        }

        if cb.body.is_some() && cb.body_file.is_some() {
            anyhow::bail!("Callback cannot specify both 'body' and 'body_file'");
        }

        if let Some(ref body_file) = cb.body_file {
            if body_file.trim().is_empty() {
                anyhow::bail!("Callback 'body_file' path cannot be empty");
            }
            let raw_bytes = fs::read(body_file)
                .with_context(|| format!("Failed to read callback body_file '{body_file}'"))?;
            if cb.template {
                let text = std::str::from_utf8(&raw_bytes).with_context(|| {
                    format!(
                        "Callback body_file '{body_file}' with template: true must be valid UTF-8"
                    )
                })?;
                crate::rules::template::validate_template(text).with_context(|| {
                    format!("Invalid template in callback body_file '{body_file}'")
                })?;
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_load_valid_config() {
        let config_str = r#"
server:
  port: 8080
  workers: 4

telemetry:
  enabled: true
  service_name: "test"

logging:
  level: "info"

endpoints:
  - name: "Test"
    method: GET
    path: "/test"
    responses:
      - status: 200
        body: "OK"
        "#;

        let config = ConfigLoader::parse_str(config_str).unwrap();
        assert_eq!(config.server.port, 8080);
        assert_eq!(config.endpoints.len(), 1);
        assert_eq!(config.endpoints[0].name, "Test");
    }

    #[test]
    fn test_invalid_port() {
        let config_str = r#"
server:
  port: 0
  workers: 4

telemetry:
  enabled: true

logging:
  level: "info"

endpoints: []
        "#;

        let result = ConfigLoader::parse_str(config_str);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("port cannot be 0"));
    }

    #[test]
    fn test_invalid_sampling_rate() {
        let config_str = r#"
server:
  port: 8080
  workers: 4

telemetry:
  enabled: true
  sampling_rate: 1.5

logging:
  level: "info"

endpoints: []
        "#;

        let result = ConfigLoader::parse_str(config_str);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Sampling rate must be between"));
    }

    #[test]
    fn test_empty_endpoint_name() {
        let config_str = r#"
server:
  port: 8080
  workers: 4

telemetry:
  enabled: true

logging:
  level: "info"

endpoints:
  - name: ""
    method: GET
    path: "/test"
    responses:
      - status: 200
        "#;

        let result = ConfigLoader::parse_str(config_str);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Endpoint name cannot be empty"));
    }

    #[test]
    fn test_multiple_default_responses() {
        let config_str = r#"
server:
  port: 8080
  workers: 4

telemetry:
  enabled: true

logging:
  level: "info"

endpoints:
  - name: "Test"
    method: GET
    path: "/test"
    responses:
      - status: 200
        default: true
      - status: 404
        default: true
        "#;

        let result = ConfigLoader::parse_str(config_str);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("at most one default response"));
    }

    #[test]
    fn test_invalid_delay_format() {
        let config_str = r#"
server:
  port: 8080
  workers: 4

telemetry:
  enabled: true

logging:
  level: "info"

endpoints:
  - name: "Test"
    method: GET
    path: "/test"
    responses:
      - status: 200
        delay: "invalid"
        "#;

        let result = ConfigLoader::parse_str(config_str);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Invalid delay format"));
    }

    #[test]
    fn test_invalid_telemetry_endpoint() {
        let config_str = r#"
server:
  port: 8080
  workers: 4

telemetry:
  enabled: true
  endpoint: "not-a-valid-url"
  protocol: "http"

endpoints: []
        "#;

        let result = ConfigLoader::parse_str(config_str);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Invalid telemetry endpoint URL format"));
    }

    #[test]
    fn test_invalid_telemetry_protocol() {
        let config_str = r#"
server:
  port: 8080
  workers: 4

telemetry:
  enabled: true
  endpoint: "http://localhost:4318"
  protocol: "invalid-protocol"

endpoints: []
        "#;

        let result = ConfigLoader::parse_str(config_str);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Telemetry protocol must be 'http' or 'grpc'"));
    }

    #[test]
    fn test_valid_telemetry_config() {
        let config_str = r#"
server:
  port: 8080
  workers: 4

telemetry:
  enabled: true
  endpoint: "http://localhost:4318"
  protocol: "http"
  sampling_rate: 0.5
  timeout_seconds: 30
  export_batch_size: 512
  export_timeout_millis: 30000

endpoints: []
        "#;

        let config = ConfigLoader::parse_str(config_str).unwrap();
        assert!(config.telemetry.enabled);
        assert_eq!(config.telemetry.endpoint, "http://localhost:4318");
        assert_eq!(config.telemetry.protocol, "http");
        assert_eq!(config.telemetry.sampling_rate, 0.5);
    }

    #[test]
    fn test_from_file_not_found() {
        let result = ConfigLoader::from_file("non-existent-file.yaml");
        assert!(result.is_err());
    }

    #[test]
    fn test_invalid_workers() {
        let config_str = r#"
server:
  port: 8080
  workers: 0
telemetry:
  enabled: false
endpoints: []
        "#;
        let result = ConfigLoader::parse_str(config_str);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("workers cannot be 0"));
    }

    #[test]
    fn test_empty_telemetry_endpoint() {
        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: true
  endpoint: ""
endpoints: []
        "#;
        let result = ConfigLoader::parse_str(config_str);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("endpoint cannot be empty"));
    }

    #[test]
    fn test_invalid_telemetry_scheme() {
        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: true
  endpoint: "ftp://localhost:4318"
endpoints: []
        "#;
        let result = ConfigLoader::parse_str(config_str);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("must use http:// or https:// scheme"));
    }

    #[test]
    fn test_telemetry_invalid_host() {
        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: true
  endpoint: "http://"
endpoints: []
        "#;
        let result = ConfigLoader::parse_str(config_str);
        assert!(result.is_err());
        // reqwest::Url::parse("http://") might fail or result in no host
    }

    #[test]
    fn test_invalid_telemetry_timeout() {
        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: true
  timeout_seconds: 0
endpoints: []
        "#;
        let result = ConfigLoader::parse_str(config_str);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("timeout must be greater than 0"));
    }

    #[test]
    fn test_invalid_telemetry_batch_size() {
        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: true
  export_batch_size: 0
endpoints: []
        "#;
        let result = ConfigLoader::parse_str(config_str);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("export batch size must be greater than 0"));
    }

    #[test]
    fn test_invalid_telemetry_export_timeout() {
        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: true
  export_timeout_millis: 0
endpoints: []
        "#;
        let result = ConfigLoader::parse_str(config_str);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("export timeout must be greater than 0"));
    }

    #[test]
    fn test_direct_telemetry_validation() {
        let config_base = crate::config::types::TelemetryConfig {
            enabled: true,
            ..Default::default()
        };

        let mut config = config_base.clone();
        config.timeout_seconds = 0;
        assert!(ConfigLoader::validate_telemetry_config(&config).is_err());

        config = config_base.clone();
        config.export_batch_size = 0;
        assert!(ConfigLoader::validate_telemetry_config(&config).is_err());

        config = config_base.clone();
        config.export_timeout_millis = 0;
        assert!(ConfigLoader::validate_telemetry_config(&config).is_err());
    }

    #[test]
    fn test_invalid_endpoint_fields() {
        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "test"
    method: ""
    path: "/test"
    responses: [{status: 200}]
        "#;
        assert!(ConfigLoader::parse_str(config_str).is_err());

        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "test"
    method: "GET"
    path: ""
    responses: [{status: 200}]
        "#;
        assert!(ConfigLoader::parse_str(config_str).is_err());

        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "test"
    method: "GET"
    path: "/test"
    responses: []
        "#;
        assert!(ConfigLoader::parse_str(config_str).is_err());
    }

    #[test]
    fn test_invalid_response_fields() {
        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "test"
    method: "GET"
    path: "/test"
    responses: [{status: 99}]
        "#;
        assert!(ConfigLoader::parse_str(config_str).is_err());

        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "test"
    method: "GET"
    path: "/test"
    responses: [{status: 200, probability: 1.1}]
        "#;
        assert!(ConfigLoader::parse_str(config_str).is_err());
    }

    #[test]
    fn test_invalid_path_regex_rejected() {
        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "bad-path-regex"
    method: "GET"
    path: "/users/:id"
    path_regex: "[unclosed"
    responses: [{status: 200}]
        "#;
        let err = ConfigLoader::parse_str(config_str).unwrap_err();
        assert!(err.to_string().contains("path_regex"));
    }

    #[test]
    fn test_invalid_headers_regex_rejected() {
        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "bad-headers-regex"
    method: "GET"
    path: "/users"
    headers_regex:
      X-Token: "[unclosed"
    responses: [{status: 200}]
        "#;
        let err = ConfigLoader::parse_str(config_str).unwrap_err();
        assert!(err.to_string().contains("headers_regex"));
    }

    #[test]
    fn test_invalid_query_regex_rejected() {
        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "bad-query-regex"
    method: "GET"
    path: "/users"
    query_regex:
      page: "(unclosed"
    responses: [{status: 200}]
        "#;
        let err = ConfigLoader::parse_str(config_str).unwrap_err();
        assert!(err.to_string().contains("query_regex"));
    }

    #[test]
    fn test_invalid_inline_schema_rejected() {
        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "bad-schema"
    method: "POST"
    path: "/orders"
    schema:
      type: "not-a-valid-json-schema-type"
    responses: [{status: 201}]
        "#;
        let err = ConfigLoader::parse_str(config_str).unwrap_err();
        assert!(err.to_string().to_lowercase().contains("schema"));
    }

    #[test]
    fn test_schema_and_schema_file_mutually_exclusive() {
        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "both-schemas"
    method: "POST"
    path: "/orders"
    schema:
      type: "object"
    schema_file: "schemas/order.json"
    responses: [{status: 201}]
        "#;
        let err = ConfigLoader::parse_str(config_str).unwrap_err();
        assert!(err.to_string().contains("schema"));
    }

    #[test]
    fn test_missing_schema_file_rejected() {
        let config_str = r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "missing-schema-file"
    method: "POST"
    path: "/orders"
    schema_file: "does-not-exist-anywhere.json"
    responses: [{status: 201}]
        "#;
        let err = ConfigLoader::parse_str(config_str).unwrap_err();
        assert!(
            err.to_string().contains("schema_file") || err.to_string().contains("does-not-exist")
        );
    }

    #[test]
    fn test_load_from_file_resolves_relative_schema_file() {
        let dir = tempfile::tempdir().unwrap();
        let schemas_dir = dir.path().join("schemas");
        std::fs::create_dir_all(&schemas_dir).unwrap();
        std::fs::write(
            schemas_dir.join("order.json"),
            r#"{"type":"object","properties":{"id":{"type":"integer"}},"required":["id"]}"#,
        )
        .unwrap();

        let config_path = dir.path().join("molock.yaml");
        std::fs::write(
            &config_path,
            r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "create-order"
    method: "POST"
    path: "/orders"
    schema_file: "schemas/order.json"
    responses: [{status: 201}]
"#,
        )
        .unwrap();

        let config = ConfigLoader::from_file(&config_path).unwrap();
        assert!(config.endpoints[0].schema.is_some());
        assert_eq!(
            config.endpoints[0].schema.as_ref().unwrap()["properties"]["id"]["type"],
            "integer"
        );
    }

    #[test]
    fn test_invalid_admin_prefix_rejected() {
        for bad_prefix in ["", "/", "no-leading-slash"] {
            let config_str = format!(
                "server:\n  port: 8080\n  admin_prefix: \"{bad_prefix}\"\ntelemetry:\n  enabled: false\nendpoints: []\n"
            );
            let err = ConfigLoader::parse_str(&config_str).unwrap_err();
            assert!(
                err.to_string().contains("admin_prefix"),
                "Unexpected error for '{bad_prefix}': {err}"
            );
        }
    }

    #[test]
    fn test_invalid_admin_port_rejected() {
        let zero_port =
            "server:\n  port: 8080\n  admin_port: 0\ntelemetry:\n  enabled: false\nendpoints: []\n";
        assert!(ConfigLoader::parse_str(zero_port).is_err());

        let same_port = "server:\n  port: 8080\n  admin_port: 8080\ntelemetry:\n  enabled: false\nendpoints: []\n";
        let err = ConfigLoader::parse_str(same_port).unwrap_err();
        assert!(err.to_string().contains("admin_port"));
    }

    #[test]
    fn test_valid_admin_config() {
        let config_str = "server:\n  port: 8080\n  admin_prefix: \"/_internal\"\n  admin_port: 9091\ntelemetry:\n  enabled: false\nendpoints: []\n";
        let config = ConfigLoader::parse_str(config_str).unwrap();
        assert_eq!(config.server.admin_prefix, "/_internal");
        assert_eq!(config.server.admin_port, Some(9091));
    }

    #[test]
    fn test_invalid_response_condition_rejected() {
        for bad_cond in ["request_count ?? 3", "id == 'unclosed", "path matches '['"] {
            let config_str = format!(
                r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "Bad Condition"
    method: GET
    path: "/bad"
    responses:
      - status: 200
        condition: "{bad_cond}"
"#
            );
            let err = ConfigLoader::parse_str(&config_str).unwrap_err();
            assert!(
                err.to_string().contains("condition") || err.to_string().contains("Bad Condition"),
                "Unexpected error for '{bad_cond}': {err}"
            );
        }
    }

    #[test]
    fn test_load_repo_default_config_valid() {
        let config = ConfigLoader::from_file("config/molock-config.yaml").unwrap();
        assert!(!config.endpoints.is_empty());
    }

    #[test]
    fn test_invalid_response_template_rejected() {
        let bad_body = r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "Bad Body Template"
    method: GET
    path: "/bad-body"
    responses:
      - status: 200
        body: "hello {{ unclosed"
"#;
        assert!(ConfigLoader::parse_str(bad_body).is_err());

        let bad_header = r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "Bad Header Template"
    method: GET
    path: "/bad-header"
    responses:
      - status: 200
        headers:
          Location: "/orders/{{ unclosed"
"#;
        assert!(ConfigLoader::parse_str(bad_header).is_err());
    }

    #[test]
    fn test_body_file_validation_rules() {
        let dir = tempfile::tempdir().unwrap();
        let text_path = dir.path().join("ok.json");
        std::fs::write(&text_path, r#"{"user":"{{id}}"}"#).unwrap();
        let bad_tpl_path = dir.path().join("bad_tpl.txt");
        std::fs::write(&bad_tpl_path, "broken {{ template").unwrap();
        let bin_path = dir.path().join("payload.bin");
        std::fs::write(&bin_path, [0x89_u8, 0x50, 0x4E, 0x47, 0xFF, 0x00]).unwrap();

        // Both body and body_file rejected
        let both = format!(
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: Both\n    method: GET\n    path: /both\n    responses:\n      - status: 200\n        body: hi\n        body_file: \"{}\"\n",
            text_path.display()
        );
        assert!(ConfigLoader::parse_str(&both).is_err());

        // Missing body_file rejected
        let missing = "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: Missing\n    method: GET\n    path: /missing\n    responses:\n      - status: 200\n        body_file: \"does/not/exist.bin\"\n";
        assert!(ConfigLoader::parse_str(missing).is_err());

        // Binary body_file with template: true rejected (invalid UTF-8)
        let bin_as_tpl = format!(
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: BinTpl\n    method: GET\n    path: /bintpl\n    responses:\n      - status: 200\n        template: true\n        body_file: \"{}\"\n",
            bin_path.display()
        );
        assert!(ConfigLoader::parse_str(&bin_as_tpl).is_err());

        // Broken template inside UTF-8 body_file with template: true rejected
        let broken_tpl = format!(
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: BrokenTpl\n    method: GET\n    path: /brokentpl\n    responses:\n      - status: 200\n        template: true\n        body_file: \"{}\"\n",
            bad_tpl_path.display()
        );
        assert!(ConfigLoader::parse_str(&broken_tpl).is_err());

        // Relative binary & templated body_file resolved against config dir
        let cfg_path = dir.path().join("cfg.yaml");
        std::fs::write(
            &cfg_path,
            r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: BinaryAndText
    method: GET
    path: /asset/:id
    responses:
      - status: 200
        body_file: "payload.bin"
        condition: "id == 'bin'"
      - status: 200
        template: true
        body_file: "ok.json"
        default: true
"#,
        )
        .unwrap();
        let cfg = ConfigLoader::from_file(&cfg_path).unwrap();
        assert!(cfg.endpoints[0].responses[0]
            .body_file
            .as_deref()
            .unwrap()
            .ends_with("payload.bin"));
    }

    #[test]
    fn test_proxy_config_validation() {
        let valid_global = r#"
server:
  port: 8080
telemetry:
  enabled: false
proxy:
  target_url: "https://upstream.example.com/api"
  mode: missing
  timeout: "5s"
  preserve_host: true
  strip_headers:
    - "x-internal-secret"
endpoints:
  - name: "ProxiedOnly"
    method: GET
    path: "/direct"
    proxy:
      target_url: "http://127.0.0.1:9000"
      mode: all
      redact_headers:
        - "authorization"
"#;
        let parsed = ConfigLoader::parse_str(valid_global).unwrap();
        let global_proxy = parsed.proxy.as_ref().unwrap();
        assert_eq!(global_proxy.target_url, "https://upstream.example.com/api");
        assert_eq!(global_proxy.mode, crate::config::types::ProxyMode::Missing);
        assert!(global_proxy.preserve_host);
        assert_eq!(global_proxy.strip_headers, vec!["x-internal-secret"]);
        assert_eq!(
            global_proxy.parse_timeout().unwrap(),
            std::time::Duration::from_secs(5)
        );
        let ep_proxy = parsed.endpoints[0].proxy.as_ref().unwrap();
        assert_eq!(ep_proxy.mode, crate::config::types::ProxyMode::All);
        assert_eq!(ep_proxy.redact_headers, vec!["authorization"]);

        // Endpoint without proxy and without responses still fails
        let no_resp_no_proxy = r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "Empty"
    method: GET
    path: "/empty"
    responses: []
"#;
        let err = ConfigLoader::parse_str(no_resp_no_proxy).unwrap_err();
        assert!(err
            .to_string()
            .contains("Endpoint must have at least one response"));

        // Invalid proxy target_url and invalid timeout values
        for bad_cfg in [
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nproxy:\n  target_url: \"\"\nendpoints: []\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nproxy:\n  target_url: \"ftp://example.com\"\nendpoints: []\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nproxy:\n  target_url: \"http://\"\nendpoints: []\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nproxy:\n  target_url: \"relative/path\"\nendpoints: []\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nproxy:\n  target_url: \"http://localhost:9000\"\n  timeout: \"0ms\"\nendpoints: []\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nproxy:\n  target_url: \"http://localhost:9000\"\n  timeout: \"0s\"\nendpoints: []\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nproxy:\n  target_url: \"http://localhost:9000\"\n  timeout: \"abc\"\nendpoints: []\n",
        ] {
            assert!(
                ConfigLoader::parse_str(bad_cfg).is_err(),
                "Expected error for bad config: {bad_cfg}"
            );
        }
    }

    #[test]
    fn test_fault_and_sse_validation() {
        let valid_yaml = r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "FaultEmpty"
    method: GET
    path: "/fault/empty"
    responses:
      - status: 200
        fault:
          type: empty_response
  - name: "FaultPascal"
    method: GET
    path: "/fault/pascal"
    responses:
      - status: 200
        fault:
          type: EmptyResponse
  - name: "FaultMalformed"
    method: GET
    path: "/fault/malformed"
    responses:
      - status: 200
        fault:
          type: malformed_chunk
        body: "partial"
  - name: "FaultTruncated"
    method: GET
    path: "/fault/truncated"
    responses:
      - status: 200
        fault:
          type: truncated_body
        body: "0123456789"
  - name: "FaultSlowDrip"
    method: GET
    path: "/fault/slow"
    responses:
      - status: 200
        fault:
          type: slow_drip
          chunk_bytes: 8
          chunk_delay: "25ms"
        body: "abcdefghijklmnop"
  - name: "SseEvents"
    method: GET
    path: "/events"
    responses:
      - status: 200
        sse:
          - event: "open"
            id: "1"
            retry: 1500
            data: "connected {{method}}"
          - data: "tick"
            delay: "50ms"
  - name: "StreamAlias"
    method: GET
    path: "/stream"
    responses:
      - status: 200
        stream:
          - data: "chunk-1"
"#;
        let parsed = ConfigLoader::parse_str(valid_yaml).unwrap();
        assert_eq!(parsed.endpoints.len(), 7);
        assert_eq!(
            parsed.endpoints[0].responses[0]
                .fault
                .as_ref()
                .unwrap()
                .kind_label(),
            "empty_response"
        );
        assert_eq!(
            parsed.endpoints[1].responses[0]
                .fault
                .as_ref()
                .unwrap()
                .kind_label(),
            "empty_response"
        );
        assert_eq!(
            parsed.endpoints[4].responses[0]
                .fault
                .as_ref()
                .unwrap()
                .kind_label(),
            "slow_drip"
        );
        assert_eq!(
            parsed.endpoints[5].responses[0].sse.as_ref().unwrap().len(),
            2
        );
        assert_eq!(
            parsed.endpoints[6].responses[0].sse.as_ref().unwrap().len(),
            1
        );

        let invalid_cases = [
            // slow_drip chunk_bytes: 0
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: Bad1\n    method: GET\n    path: /b1\n    responses:\n      - status: 200\n        fault:\n          type: slow_drip\n          chunk_bytes: 0\n",
            // slow_drip bad chunk_delay
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: Bad2\n    method: GET\n    path: /b2\n    responses:\n      - status: 200\n        fault:\n          type: slow_drip\n          chunk_bytes: 8\n          chunk_delay: \"abc\"\n",
            // empty sse list
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: Bad3\n    method: GET\n    path: /b3\n    responses:\n      - status: 200\n        sse: []\n",
            // sse combined with body
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: Bad4\n    method: GET\n    path: /b4\n    responses:\n      - status: 200\n        body: \"hi\"\n        sse:\n          - data: \"ok\"\n",
            // sse combined with fault
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: Bad5\n    method: GET\n    path: /b5\n    responses:\n      - status: 200\n        fault:\n          type: empty_response\n        sse:\n          - data: \"ok\"\n",
            // bad template in sse data
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: Bad6\n    method: GET\n    path: /b6\n    responses:\n      - status: 200\n        sse:\n          - data: \"{{ unclosed\"\n",
            // bad template in sse event
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: Bad7\n    method: GET\n    path: /b7\n    responses:\n      - status: 200\n        sse:\n          - event: \"{{ bad\"\n            data: \"ok\"\n",
            // bad template in sse id
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: Bad8\n    method: GET\n    path: /b8\n    responses:\n      - status: 200\n        sse:\n          - id: \"{{ bad\"\n            data: \"ok\"\n",
            // bad delay on sse event
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: Bad9\n    method: GET\n    path: /b9\n    responses:\n      - status: 200\n        sse:\n          - data: \"ok\"\n            delay: \"invalid\"\n",
        ];

        for bad in invalid_cases {
            assert!(
                ConfigLoader::parse_str(bad).is_err(),
                "Expected error for invalid fault/sse config:\n{bad}"
            );
        }
    }

    #[test]
    fn test_openapi_specs_include_and_override() {
        let dir = tempfile::tempdir().unwrap();
        let spec_path = dir.path().join("petstore.yaml");
        fs::write(
            &spec_path,
            r#"
openapi: "3.0.3"
info:
  title: Petstore
  version: "1.0"
paths:
  /pets:
    get:
      operationId: listPets
      responses:
        "200":
          description: ok
          content:
            application/json:
              example:
                - id: 1
                  name: "Fido"
    post:
      operationId: createPet
      responses:
        "201":
          description: created
          content:
            application/json:
              example:
                id: 2
"#,
        )
        .unwrap();

        let cfg_path = dir.path().join("molock-config.yaml");
        fs::write(
            &cfg_path,
            r#"
server:
  port: 8080
telemetry:
  enabled: false
openapi_specs:
  - "petstore.yaml"
endpoints:
  - name: "OverrideGetPets"
    method: GET
    path: "/pets"
    responses:
      - status: 200
        body: '[{"id":999,"name":"Override"}]'
        default: true
"#,
        )
        .unwrap();

        let loaded = ConfigLoader::from_file(&cfg_path).unwrap();
        assert_eq!(loaded.endpoints.len(), 2);
        assert_eq!(loaded.endpoints[0].name, "OverrideGetPets");
        assert_eq!(loaded.endpoints[1].name, "createPet");
        assert_eq!(loaded.endpoints[1].method, "POST");

        // Empty spec path or missing spec fails
        assert!(ConfigLoader::parse_str(
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nopenapi_specs:\n  - \"\"\n"
        )
        .is_err());
        assert!(ConfigLoader::parse_str(
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nopenapi_specs:\n  - \"missing.yaml\"\n"
        )
        .is_err());
    }

    #[test]
    fn test_callback_config_validation() {
        let dir = tempfile::tempdir().unwrap();
        let cb_tpl = dir.path().join("cb.json");
        fs::write(&cb_tpl, r#"{"id":"{{uuid}}","order":"{{body.id}}"}"#).unwrap();
        let cb_bin = dir.path().join("cb.bin");
        fs::write(&cb_bin, [0x01_u8, 0x02, 0xFF]).unwrap();
        let bad_tpl = dir.path().join("bad_cb.json");
        fs::write(&bad_tpl, "{{ unclosed").unwrap();

        let cfg_path = dir.path().join("callbacks.yaml");
        fs::write(
            &cfg_path,
            r#"
server:
  port: 8080
telemetry:
  enabled: false
endpoints:
  - name: "PaymentAccepted"
    method: POST
    path: "/payments"
    responses:
      - status: 202
        body: '{"accepted":true}'
        callbacks:
          - url: "{{body.webhook_url}}"
            delay: "50ms"
            timeout: "5s"
            headers:
              X-Event: "payment.done"
              X-Trace: "{{uuid}}"
            body: '{"id":"{{uuid}}"}'
          - url: "https://hooks.example.com/tpl"
            method: PUT
            body_file: "cb.json"
            template: true
          - url: "https://hooks.example.com/bin"
            body_file: "cb.bin"
"#,
        )
        .unwrap();

        let loaded = ConfigLoader::from_file(&cfg_path).unwrap();
        let cbs = &loaded.endpoints[0].responses[0].callbacks;
        assert_eq!(cbs.len(), 3);
        assert_eq!(cbs[0].method, "POST");
        assert_eq!(
            cbs[0].parse_timeout().unwrap(),
            std::time::Duration::from_secs(5)
        );
        assert_eq!(cbs[1].method, "PUT");
        assert!(cbs[1].template);
        assert!(cbs[1].body_file.as_deref().unwrap().ends_with("cb.json"));
        assert!(cbs[2].body_file.as_deref().unwrap().ends_with("cb.bin"));

        let invalid_cases = [
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: B1\n    method: POST\n    path: /p\n    responses:\n      - status: 202\n        callbacks:\n          - url: \"\"\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: B2\n    method: POST\n    path: /p\n    responses:\n      - status: 202\n        callbacks:\n          - url: \"ftp://bad.example.com/cb\"\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: B3\n    method: POST\n    path: /p\n    responses:\n      - status: 202\n        callbacks:\n          - url: \"not-a-url\"\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: B4\n    method: POST\n    path: /p\n    responses:\n      - status: 202\n        callbacks:\n          - url: \"{{ unclosed\"\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: B5\n    method: POST\n    path: /p\n    responses:\n      - status: 202\n        callbacks:\n          - url: \"https://example.com/cb\"\n            method: \"BAD METHOD\"\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: B6\n    method: POST\n    path: /p\n    responses:\n      - status: 202\n        callbacks:\n          - url: \"https://example.com/cb\"\n            method: \"\"\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: B7\n    method: POST\n    path: /p\n    responses:\n      - status: 202\n        callbacks:\n          - url: \"https://example.com/cb\"\n            timeout: \"0ms\"\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: B8\n    method: POST\n    path: /p\n    responses:\n      - status: 202\n        callbacks:\n          - url: \"https://example.com/cb\"\n            timeout: \"abc\"\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: B9\n    method: POST\n    path: /p\n    responses:\n      - status: 202\n        callbacks:\n          - url: \"https://example.com/cb\"\n            delay: \"bad\"\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: B10\n    method: POST\n    path: /p\n    responses:\n      - status: 202\n        callbacks:\n          - url: \"https://example.com/cb\"\n            body: \"x\"\n            body_file: \"cb.bin\"\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: B11\n    method: POST\n    path: /p\n    responses:\n      - status: 202\n        callbacks:\n          - url: \"https://example.com/cb\"\n            body_file: \"missing_cb.json\"\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: B12\n    method: POST\n    path: /p\n    responses:\n      - status: 202\n        callbacks:\n          - url: \"https://example.com/cb\"\n            body: \"{{ unclosed\"\n",
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: B13\n    method: POST\n    path: /p\n    responses:\n      - status: 202\n        callbacks:\n          - url: \"https://example.com/cb\"\n            headers:\n              X-Test: \"{{ unclosed\"\n",
        ];
        for bad in invalid_cases {
            assert!(
                ConfigLoader::parse_str(bad).is_err(),
                "Expected error for invalid callback config:\n{bad}"
            );
        }

        let bad_file_cfg = dir.path().join("bad_file_cb.yaml");
        fs::write(
            &bad_file_cfg,
            "server:\n  port: 8080\ntelemetry:\n  enabled: false\nendpoints:\n  - name: BF\n    method: POST\n    path: /p\n    responses:\n      - status: 202\n        callbacks:\n          - url: \"https://example.com/cb\"\n            body_file: \"bad_cb.json\"\n            template: true\n",
        )
        .unwrap();
        assert!(ConfigLoader::from_file(&bad_file_cfg).is_err());
    }

    #[test]
    fn test_load_error_injection_example_config() {
        let cfg = ConfigLoader::from_file("config/examples/error-injection.yaml").unwrap();
        let slow_timeout = cfg
            .endpoints
            .iter()
            .find(|ep| ep.name == "Slow Timeout")
            .unwrap();
        assert_eq!(
            slow_timeout.responses[0].delay,
            Some(crate::config::types::Delay::Range("1s-3s".to_string()))
        );
    }

    #[test]
    fn test_duplicate_endpoint_name_rejected() {
        let yaml = r#"
endpoints:
  - name: "Duplicate Endpoint"
    method: GET
    path: "/first"
    responses:
      - status: 200
  - name: "Duplicate Endpoint"
    method: POST
    path: "/second"
    responses:
      - status: 201
"#;
        let err = ConfigLoader::parse_str(yaml).unwrap_err();
        assert!(
            err.to_string().contains("Duplicate Endpoint"),
            "Expected duplicate endpoint name in error, got: {err}"
        );
    }

    #[test]
    fn test_nan_sampling_rate_rejected() {
        let yaml = r#"
telemetry:
  enabled: true
  sampling_rate: .nan
endpoints: []
"#;
        let err = ConfigLoader::parse_str(yaml).unwrap_err();
        assert!(
            err.to_string().contains("Sampling rate must be between"),
            "Expected sampling rate error for NaN, got: {err}"
        );
    }

    #[test]
    fn test_validate_file_and_str_report() {
        let ok_report = ConfigLoader::validate_file("config/molock-config.yaml");
        assert!(ok_report.valid);
        assert!(ok_report.endpoint_count > 0);
        assert!(ok_report.errors.is_empty());

        let missing = ConfigLoader::validate_file("config/does-not-exist-molock.yaml");
        assert!(!missing.valid);
        assert_eq!(missing.errors[0].stage, "load");
        assert!(missing.errors[0]
            .message
            .contains("Failed to read config file"));

        let bad_yaml = ConfigLoader::validate_str_report("server: [unclosed", "<inline>");
        assert!(!bad_yaml.valid);
        assert_eq!(bad_yaml.config_path, "<inline>");
        assert_eq!(bad_yaml.errors[0].stage, "load");

        let bad_rule = ConfigLoader::validate_str_report(
            "endpoints:\n  - name: Bad\n    method: GET\n    path: /x\n    path_regex: '['\n    responses:\n      - status: 200\n",
            "<bad-regex>",
        );
        assert!(!bad_rule.valid);
        assert_eq!(bad_rule.errors[0].stage, "load");
        assert!(bad_rule.errors[0].message.contains("Bad"));

        let bad_tpl = ConfigLoader::validate_str_report(
            "endpoints:\n  - name: BadTpl\n    method: GET\n    path: /t\n    responses:\n      - status: 200\n        body: '{{ unclosed'\n",
            "<bad-tpl>",
        );
        assert!(!bad_tpl.valid);
        assert!(bad_tpl.errors[0].message.contains("BadTpl"));

        let valid_inline = ConfigLoader::validate_str_report(
            "endpoints:\n  - name: Ok\n    method: GET\n    path: /ok\n    responses:\n      - status: 200\n",
            "<ok>",
        );
        assert!(valid_inline.valid);
        assert_eq!(valid_inline.endpoint_count, 1);
    }

    #[test]
    fn test_cors_config_validation() {
        let valid_default = ConfigLoader::parse_str("server:\n  cors: {}\nendpoints: []\n");
        assert!(valid_default.is_ok());

        let valid_explicit = ConfigLoader::parse_str(
            r#"
server:
  cors:
    allow_origins:
      - "https://app.example.com"
      - "http://localhost:5173"
    allow_methods: ["GET", "POST", "OPTIONS"]
    allow_headers: ["Content-Type", "Authorization"]
    expose_headers: ["X-Request-ID"]
    allow_credentials: true
    max_age: 600
endpoints: []
"#,
        );
        assert!(valid_explicit.is_ok());

        // Wildcard origin + credentials must fail
        let wildcard_creds = ConfigLoader::parse_str(
            r#"
server:
  cors:
    allow_origins: ["*"]
    allow_credentials: true
endpoints: []
"#,
        );
        assert!(wildcard_creds
            .unwrap_err()
            .to_string()
            .contains("allow_credentials"));

        // Wildcard expose_headers + credentials must fail
        let wildcard_expose = ConfigLoader::parse_str(
            r#"
server:
  cors:
    allow_origins: ["https://app.example.com"]
    expose_headers: ["*"]
    allow_credentials: true
endpoints: []
"#,
        );
        assert!(wildcard_expose.is_err());

        // Empty origins / methods / bad origin URL / path / method / header
        for bad_yaml in [
            "server:\n  cors:\n    allow_origins: []\nendpoints: []\n",
            "server:\n  cors:\n    allow_origins: [\"\"]\nendpoints: []\n",
            "server:\n  cors:\n    allow_origins: [\"ftp://example.com\"]\nendpoints: []\n",
            "server:\n  cors:\n    allow_origins: [\"https://example.com/path\"]\nendpoints: []\n",
            "server:\n  cors:\n    allow_methods: []\nendpoints: []\n",
            "server:\n  cors:\n    allow_methods: [\"BAD METHOD\"]\nendpoints: []\n",
            "server:\n  cors:\n    allow_headers: [\"bad header\"]\nendpoints: []\n",
            "server:\n  cors:\n    expose_headers: [\"bad header\"]\nendpoints: []\n",
        ] {
            assert!(
                ConfigLoader::parse_str(bad_yaml).is_err(),
                "expected validation failure for:\n{bad_yaml}"
            );
        }
    }
}
