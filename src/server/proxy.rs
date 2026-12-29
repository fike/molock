// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::config::types::{
    Config, Endpoint, ProxyConfig, Response, ServerConfig, TelemetryConfig,
};
use actix_web::web;
use anyhow::Context;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const REDACTED_VALUE: &str = "<REDACTED>";

const HOP_BY_HOP_HEADERS: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "content-length",
];

/// Errors produced while forwarding requests to an upstream service.
#[derive(Debug, thiserror::Error)]
pub enum ProxyError {
    #[error("Invalid proxy target URL: {0}")]
    InvalidTargetUrl(String),
    #[error("Invalid HTTP method for proxy request: {0}")]
    InvalidMethod(String),
    #[error("Invalid proxy timeout configuration: {0}")]
    InvalidTimeout(String),
    #[error("Upstream request failed: {0}")]
    UpstreamRequest(#[from] reqwest::Error),
}

/// Buffered upstream HTTP response returned by [`ProxyEngine`].
#[derive(Debug, Clone, Default)]
pub struct ProxiedResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub raw_headers: Vec<(String, String)>,
    pub body: web::Bytes,
}

/// Asynchronous HTTP reverse-proxy client backed by a pooled `reqwest::Client`.
#[derive(Clone, Debug)]
pub struct ProxyEngine {
    client: reqwest::Client,
}

impl Default for ProxyEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl ProxyEngine {
    /// Creates a new `ProxyEngine` that preserves upstream `3xx` redirects instead of following them.
    ///
    /// # Panics
    ///
    /// Panics if the TLS backend cannot be initialized by `reqwest`.
    #[must_use]
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { client }
    }

    /// Returns `true` if `name` is an RFC 9110 / RFC 7230 hop-by-hop header (or `content-length`).
    #[must_use]
    pub fn is_hop_by_hop_header(name: &str) -> bool {
        HOP_BY_HOP_HEADERS
            .iter()
            .any(|h| h.eq_ignore_ascii_case(name))
    }

    /// Combines a configured `target_url` base with an incoming request `path` and `query`.
    ///
    /// # Errors
    ///
    /// Returns [`ProxyError::InvalidTargetUrl`] if `target_url` is malformed, uses a non-HTTP(S)
    /// scheme, or has no host.
    pub fn build_upstream_url(
        target_url: &str,
        path: &str,
        query: &str,
    ) -> Result<reqwest::Url, ProxyError> {
        let mut url = reqwest::Url::parse(target_url)
            .map_err(|e| ProxyError::InvalidTargetUrl(format!("{target_url}: {e}")))?;

        let scheme = url.scheme();
        if scheme != "http" && scheme != "https" {
            return Err(ProxyError::InvalidTargetUrl(format!(
                "unsupported scheme '{scheme}'"
            )));
        }
        if url.host().is_none() {
            return Err(ProxyError::InvalidTargetUrl(
                "target URL must contain a host".to_string(),
            ));
        }

        let base_path = url.path().trim_end_matches('/');
        let req_suffix = path.trim_start_matches('/');
        let combined_path = if req_suffix.is_empty() {
            if base_path.is_empty() {
                "/".to_string()
            } else {
                base_path.to_string()
            }
        } else if base_path.is_empty() {
            format!("/{req_suffix}")
        } else {
            format!("{base_path}/{req_suffix}")
        };

        url.set_path(&combined_path);
        url.set_query((!query.is_empty()).then_some(query));
        Ok(url)
    }

    /// Forwards an HTTP request to `proxy_config.target_url` and returns the buffered response.
    ///
    /// # Errors
    ///
    /// Returns [`ProxyError`] if the URL, HTTP method, or timeout is invalid, or if the upstream
    /// connection/request fails.
    pub async fn forward(
        &self,
        proxy_config: &ProxyConfig,
        method: &str,
        path: &str,
        query: &str,
        inbound_headers: &HashMap<String, String>,
        body: &[u8],
    ) -> Result<ProxiedResponse, ProxyError> {
        let upstream_url = Self::build_upstream_url(&proxy_config.target_url, path, query)?;
        let req_method = reqwest::Method::from_bytes(method.as_bytes())
            .map_err(|e| ProxyError::InvalidMethod(format!("{method}: {e}")))?;
        let timeout = proxy_config
            .parse_timeout()
            .map_err(|e| ProxyError::InvalidTimeout(e.to_string()))?;

        let mut outbound_headers = HeaderMap::new();
        for (name, value) in inbound_headers {
            if Self::is_hop_by_hop_header(name) {
                continue;
            }
            if !proxy_config.preserve_host && name.eq_ignore_ascii_case("host") {
                continue;
            }
            if header_in_list(name, &proxy_config.strip_headers) {
                continue;
            }
            if let (Ok(hdr_name), Ok(hdr_val)) = (
                HeaderName::from_bytes(name.as_bytes()),
                HeaderValue::from_str(value),
            ) {
                outbound_headers.append(hdr_name, hdr_val);
            }
        }

        #[cfg(feature = "otel")]
        inject_trace_context(
            inbound_headers,
            &mut outbound_headers,
            &proxy_config.strip_headers,
        );

        let upstream_resp = self
            .client
            .request(req_method, upstream_url)
            .headers(outbound_headers)
            .timeout(timeout)
            .body(body.to_vec())
            .send()
            .await?;

        let status = upstream_resp.status().as_u16();
        let mut resp_headers = HashMap::new();
        let mut raw_headers = Vec::new();
        for (k, v) in upstream_resp.headers() {
            if Self::is_hop_by_hop_header(k.as_str()) {
                continue;
            }
            if let Ok(val_str) = v.to_str() {
                resp_headers.insert(k.to_string(), val_str.to_string());
                raw_headers.push((k.to_string(), val_str.to_string()));
            }
        }

        let resp_bytes = upstream_resp.bytes().await?;
        Ok(ProxiedResponse {
            status,
            headers: resp_headers,
            raw_headers,
            body: web::Bytes::from(resp_bytes.to_vec()),
        })
    }
}

fn header_in_list(name: &str, list: &[String]) -> bool {
    list.iter().any(|item| item.eq_ignore_ascii_case(name))
}

#[cfg(feature = "otel")]
fn inject_trace_context(
    inbound_headers: &HashMap<String, String>,
    outbound_headers: &mut HeaderMap,
    strip_headers: &[String],
) {
    use opentelemetry::propagation::{Extractor, Injector, TextMapPropagator};
    use opentelemetry::trace::TraceContextExt;
    use opentelemetry_sdk::propagation::TraceContextPropagator;
    use tracing_opentelemetry::OpenTelemetrySpanExt;

    struct HashMapExtractor<'a>(&'a HashMap<String, String>);

    impl Extractor for HashMapExtractor<'_> {
        fn get(&self, key: &str) -> Option<&str> {
            self.0
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v.as_str())
        }

        fn keys(&self) -> Vec<&str> {
            self.0.keys().map(String::as_str).collect()
        }
    }

    struct HeaderMapInjector<'a> {
        headers: &'a mut HeaderMap,
        strip_headers: &'a [String],
    }

    impl Injector for HeaderMapInjector<'_> {
        fn set(&mut self, key: &str, value: String) {
            if header_in_list(key, self.strip_headers) {
                return;
            }
            if let (Ok(name), Ok(val)) = (
                HeaderName::from_bytes(key.as_bytes()),
                HeaderValue::from_str(&value),
            ) {
                self.headers.insert(name, val);
            }
        }
    }

    let propagator = TraceContextPropagator::new();

    let span_cx = tracing::Span::current().context();
    let active_cx = if span_cx.span().span_context().is_valid() {
        span_cx
    } else {
        let current_cx = opentelemetry::Context::current();
        if current_cx.span().span_context().is_valid() {
            current_cx
        } else {
            let extracted_cx = propagator.extract(&HashMapExtractor(inbound_headers));
            if !extracted_cx.span().span_context().is_valid() {
                return;
            }
            extracted_cx
        }
    };

    let mut injector = HeaderMapInjector {
        headers: outbound_headers,
        strip_headers,
    };
    propagator.inject_context(&active_cx, &mut injector);
}

#[derive(Debug, Default)]
struct RecorderState {
    endpoints: Vec<Endpoint>,
    key_to_index: HashMap<(String, String, String), usize>,
    next_fixture_id: usize,
}

/// Captures proxied HTTP exchanges and serializes them into replayable Molock YAML configs.
#[derive(Debug)]
pub struct TrafficRecorder {
    yaml_path: PathBuf,
    fixtures_dir: PathBuf,
    fixtures_rel_prefix: String,
    state: Mutex<RecorderState>,
    io_lock: tokio::sync::Mutex<()>,
}

struct RecordPersistPlan {
    yaml_path: PathBuf,
    fixtures_dir: PathBuf,
    binary_fixture: Option<(PathBuf, web::Bytes)>,
    endpoints: Vec<Endpoint>,
}

impl TrafficRecorder {
    /// Creates a new `TrafficRecorder` targeting a directory or explicit YAML file path.
    ///
    /// # Errors
    ///
    /// Returns an error if the target parent directory cannot be created.
    pub fn new(target: &Path) -> anyhow::Result<Self> {
        let raw = target.to_string_lossy();
        let treat_as_dir = target.is_dir() || raw.ends_with('/') || raw.ends_with('\\');

        let (yaml_path, fixtures_dir, fixtures_rel_prefix) = if treat_as_dir {
            (
                target.join("recorded-config.yaml"),
                target.join("fixtures"),
                "fixtures".to_string(),
            )
        } else {
            let parent = target
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let stem = target
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("recorded");
            let prefix = format!("{stem}_fixtures");
            (target.to_path_buf(), parent.join(&prefix), prefix)
        };

        if let Some(parent) = yaml_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("Failed to create recorder directory '{}'", parent.display())
            })?;
        }

        Ok(Self {
            yaml_path,
            fixtures_dir,
            fixtures_rel_prefix,
            state: Mutex::new(RecorderState::default()),
            io_lock: tokio::sync::Mutex::new(()),
        })
    }

    /// Returns the path of the generated Molock YAML configuration file.
    #[must_use]
    pub fn yaml_path(&self) -> &Path {
        &self.yaml_path
    }

    /// Strips hop-by-hop headers and masks any header matching `redact_headers` with `"<REDACTED>"`.
    #[must_use]
    pub fn sanitize_headers(
        headers: &HashMap<String, String>,
        redact_headers: &[String],
    ) -> HashMap<String, String> {
        headers
            .iter()
            .filter(|(k, _)| !ProxyEngine::is_hop_by_hop_header(k))
            .map(|(k, v)| {
                let value = if header_in_list(k, redact_headers) {
                    REDACTED_VALUE.to_string()
                } else {
                    v.clone()
                };
                (k.clone(), value)
            })
            .collect()
    }

    /// Records a proxied HTTP request/response pair and updates the YAML configuration on disk.
    ///
    /// # Errors
    ///
    /// Returns an error if writing binary fixtures or serializing/writing the YAML file fails.
    pub fn record_exchange(
        &self,
        method: &str,
        path: &str,
        query: &str,
        response: &ProxiedResponse,
        redact_headers: &[String],
    ) -> anyhow::Result<()> {
        let Some(plan) = self.prepare_record_plan(method, path, query, response, redact_headers)?
        else {
            return Ok(());
        };
        persist_record_plan(plan)
    }

    /// Asynchronously records a proxied HTTP request/response pair without blocking async workers.
    ///
    /// Disk persistence is serialized with an async mutex acquired before mutating recorder state
    /// and offloaded onto `tokio::task::spawn_blocking`, preventing `yaml.tmp` races and
    /// out-of-order overwrites.
    ///
    /// # Errors
    ///
    /// Returns an error if writing binary fixtures, serializing/writing the YAML file, or the
    /// background blocking task fails.
    pub async fn record_exchange_async(
        &self,
        method: &str,
        path: &str,
        query: &str,
        response: &ProxiedResponse,
        redact_headers: &[String],
    ) -> anyhow::Result<()> {
        let _io_guard = self.io_lock.lock().await;
        let Some(plan) = self.prepare_record_plan(method, path, query, response, redact_headers)?
        else {
            return Ok(());
        };
        tokio::task::spawn_blocking(move || persist_record_plan(plan))
            .await
            .context("TrafficRecorder background persistence task failed")?
    }

    fn prepare_record_plan(
        &self,
        method: &str,
        path: &str,
        query: &str,
        response: &ProxiedResponse,
        redact_headers: &[String],
    ) -> anyhow::Result<Option<RecordPersistPlan>> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("TrafficRecorder mutex poisoned"))?;

        let mut binary_fixture = None;
        let (body, body_file) = if response.body.is_empty() {
            (None, None)
        } else {
            match std::str::from_utf8(&response.body) {
                Ok(text) if !crate::rules::template::is_dynamic_template(text) => {
                    (Some(text.to_string()), None)
                }
                _ => {
                    guard.next_fixture_id += 1;
                    let filename = format!("response_{}.bin", guard.next_fixture_id);
                    let disk_path = self.fixtures_dir.join(&filename);
                    binary_fixture = Some((disk_path, response.body.clone()));
                    (
                        None,
                        Some(format!("{}/{}", self.fixtures_rel_prefix, filename)),
                    )
                }
            }
        };

        let sanitized_headers = Self::sanitize_headers(&response.headers, redact_headers);
        let new_response = Response {
            status: response.status,
            body,
            body_file,
            headers: sanitized_headers,
            default: true,
            ..Response::default()
        };

        let upper_method = method.to_uppercase();
        let key = (upper_method.clone(), path.to_string(), query.to_string());

        if let Some(&ep_idx) = guard.key_to_index.get(&key) {
            let ep = &mut guard.endpoints[ep_idx];
            if let Some(last) = ep.responses.last() {
                if last.status == new_response.status
                    && last.headers == new_response.headers
                    && last.body == new_response.body
                    && new_response.body_file.is_none()
                    && last.body_file.is_none()
                {
                    return Ok(None);
                }
            }

            ep.stateful = true;
            ep.state_key = Some(format!("recorded:{ep_idx}"));
            let existing_len = ep.responses.len();
            for (idx, existing) in ep.responses.iter_mut().enumerate() {
                existing.condition = Some(format!("request_count == {}", idx + 1));
                existing.default = false;
            }
            let mut next_resp = new_response;
            next_resp.condition = Some(format!("request_count == {}", existing_len + 1));
            next_resp.default = true;
            ep.responses.push(next_resp);
        } else {
            let ep_idx = guard.endpoints.len();
            let query_regex = if query.is_empty() {
                None
            } else {
                let mut map = HashMap::new();
                for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
                    map.insert(k.into_owned(), format!("^{}$", regex::escape(&v)));
                }
                Some(map)
            };

            let endpoint = Endpoint {
                name: format!("Recorded {} {} (#{})", upper_method, path, ep_idx + 1),
                method: upper_method,
                path: path.to_string(),
                stateful: false,
                state_key: None,
                schema: None,
                schema_file: None,
                path_regex: None,
                headers_regex: None,
                query_regex,
                proxy: None,
                responses: vec![new_response],
            };
            guard.endpoints.push(endpoint);
            guard.key_to_index.insert(key, ep_idx);
        }

        Ok(Some(RecordPersistPlan {
            yaml_path: self.yaml_path.clone(),
            fixtures_dir: self.fixtures_dir.clone(),
            binary_fixture,
            endpoints: guard.endpoints.clone(),
        }))
    }
}

fn persist_record_plan(plan: RecordPersistPlan) -> anyhow::Result<()> {
    if let Some((disk_path, bytes)) = plan.binary_fixture {
        std::fs::create_dir_all(&plan.fixtures_dir).with_context(|| {
            format!(
                "Failed to create fixtures directory '{}'",
                plan.fixtures_dir.display()
            )
        })?;
        std::fs::write(&disk_path, &bytes)
            .with_context(|| format!("Failed to write binary fixture '{}'", disk_path.display()))?;
    }

    let config = Config {
        server: ServerConfig::default(),
        telemetry: TelemetryConfig {
            enabled: false,
            ..TelemetryConfig::default()
        },
        proxy: None,
        openapi_specs: Vec::new(),
        endpoints: plan.endpoints,
    };

    let yaml_content = serde_saphyr::to_string(&config)
        .with_context(|| "Failed to serialize recorded configuration to YAML")?;

    let tmp_path = plan.yaml_path.with_extension("yaml.tmp");
    std::fs::write(&tmp_path, yaml_content.as_bytes()).with_context(|| {
        format!(
            "Failed to write temporary YAML file '{}'",
            tmp_path.display()
        )
    })?;
    std::fs::rename(&tmp_path, &plan.yaml_path).with_context(|| {
        format!(
            "Failed to persist recorded YAML config '{}'",
            plan.yaml_path.display()
        )
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ConfigLoader;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn test_build_upstream_url_combinations_and_validation() {
        let u1 = ProxyEngine::build_upstream_url("http://127.0.0.1:9000", "/users/42", "active=1")
            .unwrap();
        assert_eq!(u1.as_str(), "http://127.0.0.1:9000/users/42?active=1");

        let u2 =
            ProxyEngine::build_upstream_url("https://api.example.com/v1/", "/items", "").unwrap();
        assert_eq!(u2.as_str(), "https://api.example.com/v1/items");

        let u3 = ProxyEngine::build_upstream_url("http://127.0.0.1:9000/base", "/", "").unwrap();
        assert_eq!(u3.as_str(), "http://127.0.0.1:9000/base");

        // Host override protection via double slashes
        let safe =
            ProxyEngine::build_upstream_url("http://127.0.0.1:9000", "//evil.com/p", "").unwrap();
        assert_eq!(safe.host_str(), Some("127.0.0.1"));
        assert_eq!(safe.path(), "/evil.com/p");

        assert!(ProxyEngine::build_upstream_url("ftp://example.com", "/", "").is_err());
        assert!(ProxyEngine::build_upstream_url("not-a-url", "/", "").is_err());
    }

    #[test]
    fn test_hop_by_hop_and_sanitize_headers() {
        assert!(ProxyEngine::is_hop_by_hop_header("Connection"));
        assert!(ProxyEngine::is_hop_by_hop_header("transfer-encoding"));
        assert!(ProxyEngine::is_hop_by_hop_header("Content-Length"));
        assert!(!ProxyEngine::is_hop_by_hop_header("X-Request-Id"));

        let raw = HashMap::from([
            ("Connection".to_string(), "keep-alive".to_string()),
            ("Authorization".to_string(), "Bearer topsecret".to_string()),
            ("set-cookie".to_string(), "session=abc".to_string()),
            ("X-Custom".to_string(), "visible".to_string()),
        ]);
        let redact = vec!["authorization".to_string(), "set-cookie".to_string()];
        let sanitized = TrafficRecorder::sanitize_headers(&raw, &redact);
        assert!(!sanitized.contains_key("Connection"));
        assert_eq!(sanitized["Authorization"], "<REDACTED>");
        assert_eq!(sanitized["set-cookie"], "<REDACTED>");
        assert_eq!(sanitized["X-Custom"], "visible");
    }

    #[tokio::test]
    async fn test_proxy_engine_forward_headers_redirect_and_errors() {
        let upstream = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/orders"))
            .and(query_param("dry_run", "true"))
            .and(header("host", "custom.client.local"))
            .respond_with(
                ResponseTemplate::new(302)
                    .insert_header("Location", "https://upstream.local/redirected")
                    .set_body_string("redirecting"),
            )
            .mount(&upstream)
            .await;

        let engine = ProxyEngine::new();
        let cfg = ProxyConfig {
            target_url: format!("{}/v1", upstream.uri()),
            preserve_host: true,
            strip_headers: vec!["x-strip-me".to_string()],
            ..ProxyConfig::default()
        };

        let headers = HashMap::from([
            ("Host".to_string(), "custom.client.local".to_string()),
            ("X-Strip-Me".to_string(), "secret".to_string()),
            ("Connection".to_string(), "close".to_string()),
        ]);

        let resp = engine
            .forward(&cfg, "POST", "/orders", "dry_run=true", &headers, b"{}")
            .await
            .unwrap();
        assert_eq!(resp.status, 302);
        assert_eq!(
            resp.headers.get("location").map(String::as_str),
            Some("https://upstream.local/redirected")
        );
        assert_eq!(resp.body.as_ref(), b"redirecting");

        // Invalid method & bad timeout
        assert!(matches!(
            engine
                .forward(&cfg, "BAD METHOD", "/orders", "", &HashMap::new(), b"")
                .await,
            Err(ProxyError::InvalidMethod(_))
        ));
        let bad_timeout_cfg = ProxyConfig {
            timeout: "0ms".to_string(),
            ..cfg
        };
        assert!(matches!(
            engine
                .forward(&bad_timeout_cfg, "GET", "/orders", "", &HashMap::new(), b"")
                .await,
            Err(ProxyError::InvalidTimeout(_))
        ));
    }

    #[cfg(feature = "otel")]
    #[tokio::test]
    async fn test_proxy_engine_otel_trace_propagation_and_strip() {
        let upstream = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/trace"))
            .and(header(
                "traceparent",
                "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            ))
            .and(header("tracestate", "vendor=molock"))
            .respond_with(ResponseTemplate::new(200).set_body_string("traced"))
            .mount(&upstream)
            .await;

        let engine = ProxyEngine::new();
        let cfg = ProxyConfig {
            target_url: upstream.uri(),
            ..ProxyConfig::default()
        };

        let headers = HashMap::from([
            (
                "traceparent".to_string(),
                "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01".to_string(),
            ),
            ("tracestate".to_string(), "vendor=molock".to_string()),
        ]);

        let ok = engine
            .forward(&cfg, "GET", "/trace", "", &headers, b"")
            .await
            .unwrap();
        assert_eq!(ok.status, 200);

        // When traceparent is explicitly listed in strip_headers, it must NOT be sent outbound
        let upstream_stripped = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/no-trace"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&upstream_stripped)
            .await;

        let strip_cfg = ProxyConfig {
            target_url: upstream_stripped.uri(),
            strip_headers: vec!["traceparent".to_string()],
            ..ProxyConfig::default()
        };
        engine
            .forward(&strip_cfg, "GET", "/no-trace", "", &headers, b"")
            .await
            .unwrap();
        let received = upstream_stripped.received_requests().await.unwrap();
        assert!(!received[0].headers.contains_key("traceparent"));
    }

    #[test]
    fn test_traffic_recorder_stateful_binary_template_and_replay_load() {
        let dir = tempfile::tempdir().unwrap();
        let dir_recorder = TrafficRecorder::new(dir.path()).unwrap();
        assert!(dir_recorder.yaml_path().ends_with("recorded-config.yaml"));

        let yaml_target = dir.path().join("captures/session.yaml");
        let recorder = TrafficRecorder::new(&yaml_target).unwrap();
        let redact = vec!["set-cookie".to_string(), "authorization".to_string()];

        // 1. JSON response
        recorder
            .record_exchange(
                "GET",
                "/items",
                "tag=alpha.1",
                &ProxiedResponse {
                    status: 200,
                    headers: HashMap::from([
                        ("content-type".to_string(), "application/json".to_string()),
                        ("Set-Cookie".to_string(), "sid=supersecret".to_string()),
                    ]),
                    body: web::Bytes::from_static(br#"{"step":1}"#),
                    ..ProxiedResponse::default()
                },
                &redact,
            )
            .unwrap();

        // Duplicate exchange is deduplicated
        recorder
            .record_exchange(
                "GET",
                "/items",
                "tag=alpha.1",
                &ProxiedResponse {
                    status: 200,
                    headers: HashMap::from([
                        ("content-type".to_string(), "application/json".to_string()),
                        ("Set-Cookie".to_string(), "sid=supersecret".to_string()),
                    ]),
                    body: web::Bytes::from_static(br#"{"step":1}"#),
                    ..ProxiedResponse::default()
                },
                &redact,
            )
            .unwrap();

        let cfg = ConfigLoader::from_file(recorder.yaml_path()).unwrap();
        assert!(!cfg.endpoints[0].stateful);
        assert_eq!(cfg.endpoints[0].responses.len(), 1);
        assert_eq!(
            cfg.endpoints[0].query_regex.as_ref().unwrap()["tag"],
            "^alpha\\.1$"
        );
        assert_eq!(
            cfg.endpoints[0].responses[0].headers["Set-Cookie"],
            "<REDACTED>"
        );

        // 2. Varying response upgrades endpoint to stateful sequence
        recorder
            .record_exchange(
                "GET",
                "/items",
                "tag=alpha.1",
                &ProxiedResponse {
                    status: 200,
                    headers: HashMap::new(),
                    body: web::Bytes::from_static(br#"{"step":2}"#),
                    ..ProxiedResponse::default()
                },
                &redact,
            )
            .unwrap();

        // 3. Response containing template delimiters must go to binary fixture with template=false
        recorder
            .record_exchange(
                "GET",
                "/literal-braces",
                "",
                &ProxiedResponse {
                    status: 200,
                    headers: HashMap::new(),
                    body: web::Bytes::from_static(b"Hello {{not_a_template}}"),
                    ..ProxiedResponse::default()
                },
                &redact,
            )
            .unwrap();

        // 4. Raw binary response
        recorder
            .record_exchange(
                "GET",
                "/logo.png",
                "",
                &ProxiedResponse {
                    status: 200,
                    headers: HashMap::new(),
                    body: web::Bytes::from_static(&[0x89, 0x50, 0x4E, 0x47, 0xFF]),
                    ..ProxiedResponse::default()
                },
                &redact,
            )
            .unwrap();

        let yaml_on_disk = std::fs::read_to_string(recorder.yaml_path()).unwrap();
        assert!(!yaml_on_disk.contains("supersecret"));

        let reloaded = ConfigLoader::from_file(recorder.yaml_path()).unwrap();
        assert_eq!(reloaded.endpoints.len(), 3);
        assert!(reloaded.endpoints[0].stateful);
        assert_eq!(reloaded.endpoints[0].responses.len(), 2);
        assert_eq!(
            reloaded.endpoints[0].responses[0].condition.as_deref(),
            Some("request_count == 1")
        );
        assert_eq!(
            reloaded.endpoints[0].responses[1].condition.as_deref(),
            Some("request_count == 2")
        );
        assert!(reloaded.endpoints[1].responses[0].body.is_none());
        assert!(reloaded.endpoints[1].responses[0].body_file.is_some());
        assert!(!reloaded.endpoints[1].responses[0].template);
        assert!(reloaded.endpoints[2].responses[0].body_file.is_some());
    }

    #[tokio::test]
    async fn test_traffic_recorder_replays_multiple_stateful_endpoints_without_collision() {
        let dir = tempfile::tempdir().unwrap();
        let yaml_target = dir.path().join("multi-stateful.yaml");
        let recorder = TrafficRecorder::new(&yaml_target).unwrap();

        // Record two distinct endpoints with varying multi-response sequences
        for step in ["a-1", "a-2"] {
            recorder
                .record_exchange(
                    "GET",
                    "/alpha",
                    "",
                    &ProxiedResponse {
                        status: 200,
                        headers: HashMap::new(),
                        body: web::Bytes::from(step.as_bytes().to_vec()),
                        ..ProxiedResponse::default()
                    },
                    &[],
                )
                .unwrap();
        }
        for step in ["b-1", "b-2"] {
            recorder
                .record_exchange(
                    "GET",
                    "/beta",
                    "",
                    &ProxiedResponse {
                        status: 200,
                        headers: HashMap::new(),
                        body: web::Bytes::from(step.as_bytes().to_vec()),
                        ..ProxiedResponse::default()
                    },
                    &[],
                )
                .unwrap();
        }

        let cfg = ConfigLoader::from_file(recorder.yaml_path()).unwrap();
        let engine = crate::rules::RuleEngine::try_new(&cfg.endpoints).unwrap();

        // Interleave requests across both endpoints from the same client IP
        let a1 = engine
            .execute("GET", "/alpha", "", &HashMap::new(), None, "127.0.0.1")
            .await
            .unwrap();
        let b1 = engine
            .execute("GET", "/beta", "", &HashMap::new(), None, "127.0.0.1")
            .await
            .unwrap();
        let a2 = engine
            .execute("GET", "/alpha", "", &HashMap::new(), None, "127.0.0.1")
            .await
            .unwrap();
        let b2 = engine
            .execute("GET", "/beta", "", &HashMap::new(), None, "127.0.0.1")
            .await
            .unwrap();

        assert_eq!(a1.body.as_deref(), Some("a-1"));
        assert_eq!(b1.body.as_deref(), Some("b-1"));
        assert_eq!(a2.body.as_deref(), Some("a-2"));
        assert_eq!(b2.body.as_deref(), Some("b-2"));
    }

    #[tokio::test]
    async fn test_proxy_engine_preserves_multi_value_headers() {
        let upstream = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/cookies"))
            .respond_with(
                ResponseTemplate::new(200)
                    .append_header("Set-Cookie", "a=1; Path=/")
                    .append_header("Set-Cookie", "b=2; HttpOnly")
                    .set_body_string("ok"),
            )
            .mount(&upstream)
            .await;

        let engine = ProxyEngine::new();
        let cfg = ProxyConfig {
            target_url: upstream.uri(),
            ..ProxyConfig::default()
        };

        let resp = engine
            .forward(&cfg, "GET", "/cookies", "", &HashMap::new(), b"")
            .await
            .unwrap();

        let cookies: Vec<&str> = resp
            .raw_headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(cookies, vec!["a=1; Path=/", "b=2; HttpOnly"]);
    }

    #[tokio::test]
    async fn test_traffic_recorder_async_concurrent_writes_preserve_all_endpoints() {
        let dir = tempfile::tempdir().unwrap();
        let yaml_target = dir.path().join("async-concurrent.yaml");
        let recorder = std::sync::Arc::new(TrafficRecorder::new(&yaml_target).unwrap());

        let mut handles = Vec::new();
        for i in 0..16_usize {
            let rec = recorder.clone();
            handles.push(tokio::spawn(async move {
                let body = if i % 4 == 0 {
                    web::Bytes::from(vec![0xFF_u8, 0x00, u8::try_from(i).unwrap()])
                } else {
                    web::Bytes::from(format!(r#"{{"idx":{i}}}"#))
                };
                rec.record_exchange_async(
                    "GET",
                    &format!("/ep-{i}"),
                    "",
                    &ProxiedResponse {
                        status: 200,
                        headers: HashMap::from([("x-idx".to_string(), i.to_string())]),
                        raw_headers: vec![("x-idx".to_string(), i.to_string())],
                        body,
                    },
                    &[],
                )
                .await
            }));
        }

        for h in handles {
            h.await.unwrap().unwrap();
        }

        let cfg = ConfigLoader::from_file(recorder.yaml_path()).unwrap();
        assert_eq!(cfg.endpoints.len(), 16);
        assert!(!recorder.yaml_path().with_extension("yaml.tmp").exists());
    }
}
