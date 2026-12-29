// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::rules::PreparedCallback;
use crate::telemetry::metrics::{record_callback, record_error};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tracing::{info, warn, Instrument};

struct ActiveTaskGuard {
    active_tasks: Arc<AtomicUsize>,
    drain_notify: Arc<Notify>,
}

impl Drop for ActiveTaskGuard {
    fn drop(&mut self) {
        if self.active_tasks.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.drain_notify.notify_waiters();
        }
    }
}

/// Asynchronous outbound HTTP webhook / callback dispatcher backed by a pooled `reqwest::Client`.
#[derive(Clone, Debug)]
pub struct CallbackDispatcher {
    client: reqwest::Client,
    active_tasks: Arc<AtomicUsize>,
    drain_notify: Arc<Notify>,
    runtime_handle: Option<tokio::runtime::Handle>,
}

impl Default for CallbackDispatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl CallbackDispatcher {
    /// Creates a new `CallbackDispatcher` reusing an internal `reqwest::Client` connection pool.
    #[must_use]
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::new(),
            active_tasks: Arc::new(AtomicUsize::new(0)),
            drain_notify: Arc::new(Notify::new()),
            runtime_handle: tokio::runtime::Handle::try_current().ok(),
        }
    }

    /// Returns the number of background callback tasks currently in flight.
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.active_tasks.load(Ordering::Acquire)
    }

    /// Waits up to `timeout` for all currently active background callback tasks to complete.
    pub async fn drain(&self, timeout: Duration) {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.drain_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            let active = self.active_tasks.load(Ordering::Acquire);
            if active == 0 {
                return;
            }

            let now = tokio::time::Instant::now();
            if now >= deadline {
                warn!(
                    remaining_callbacks = active,
                    "Callback drain timed out with in-flight callbacks still running"
                );
                return;
            }

            let remaining = deadline.saturating_duration_since(now);
            if tokio::time::timeout(remaining, notified).await.is_err() {
                let still_active = self.active_tasks.load(Ordering::Acquire);
                if still_active > 0 {
                    warn!(
                        remaining_callbacks = still_active,
                        "Callback drain timed out with in-flight callbacks still running"
                    );
                }
                return;
            }
        }
    }

    /// Executes a single prepared outbound HTTP callback, returning its upstream HTTP status code on
    /// `2xx`/`3xx` completion or a human-readable error message otherwise.
    ///
    /// # Errors
    ///
    /// Returns an `Err(String)` description if the URL/method is invalid, the outbound request
    /// fails, or the callback endpoint returns HTTP status `>= 400`.
    pub async fn execute_single_callback(
        &self,
        cb: PreparedCallback,
        route_label: &str,
        request_id: &str,
        inbound_headers: &HashMap<String, String>,
    ) -> Result<u16, String> {
        #[cfg(feature = "otel")]
        let otel_cx = resolve_active_otel_context(inbound_headers);
        #[cfg(not(feature = "otel"))]
        let _ = inbound_headers;

        let span = tracing::info_span!(
            "http.callback",
            http.method = %cb.method,
            url.full = %cb.url,
            request.id = %request_id,
        );

        #[cfg(feature = "otel")]
        {
            use opentelemetry::trace::FutureExt as _;
            let fut = self.execute_inner(cb, route_label, request_id, otel_cx.as_ref());
            if let Some(ref cx) = otel_cx {
                fut.with_context(cx.clone()).instrument(span).await
            } else {
                fut.instrument(span).await
            }
        }

        #[cfg(not(feature = "otel"))]
        {
            self.execute_inner(cb, route_label, request_id)
                .instrument(span)
                .await
        }
    }

    async fn execute_inner(
        &self,
        cb: PreparedCallback,
        route_label: &str,
        request_id: &str,
        #[cfg(feature = "otel")] otel_cx: Option<&opentelemetry::Context>,
    ) -> Result<u16, String> {
        if let Some(delay) = cb.delay {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
        }

        let url = match reqwest::Url::parse(&cb.url) {
            Ok(parsed)
                if (parsed.scheme() == "http" || parsed.scheme() == "https")
                    && parsed.host().is_some() =>
            {
                parsed
            }
            Ok(_) => {
                let msg = format!(
                    "Callback URL '{}' must use http:// or https:// with a host",
                    cb.url
                );
                warn!(request_id = %request_id, route = %route_label, error = %msg, "Callback dispatch aborted");
                record_callback(&cb.method, route_label, "error");
                record_error(&cb.method, route_label, "callback_error");
                return Err(msg);
            }
            Err(err) => {
                let msg = format!("Invalid callback URL '{}': {err}", cb.url);
                warn!(request_id = %request_id, route = %route_label, error = %msg, "Callback dispatch aborted");
                record_callback(&cb.method, route_label, "error");
                record_error(&cb.method, route_label, "callback_error");
                return Err(msg);
            }
        };

        let req_method = match reqwest::Method::from_bytes(cb.method.as_bytes()) {
            Ok(m) => m,
            Err(err) => {
                let msg = format!("Invalid callback method '{}': {err}", cb.method);
                warn!(request_id = %request_id, route = %route_label, error = %msg, "Callback dispatch aborted");
                record_callback(&cb.method, route_label, "error");
                record_error(&cb.method, route_label, "callback_error");
                return Err(msg);
            }
        };

        let mut outbound_headers = HeaderMap::new();
        for (name, value) in &cb.headers {
            if let (Ok(hdr_name), Ok(hdr_val)) = (
                HeaderName::from_bytes(name.as_bytes()),
                HeaderValue::from_str(value),
            ) {
                outbound_headers.insert(hdr_name, hdr_val);
            }
        }

        #[cfg(feature = "otel")]
        if let Some(cx) = otel_cx {
            inject_trace_context(cx, &mut outbound_headers);
        }

        let result = self
            .client
            .request(req_method, url)
            .headers(outbound_headers)
            .timeout(cb.timeout)
            .body(cb.body.to_vec())
            .send()
            .await;

        match result {
            Ok(resp) => {
                let status = resp.status().as_u16();
                if status >= 400 {
                    let msg = format!("Callback target {} returned HTTP {status}", cb.url);
                    warn!(
                        request_id = %request_id,
                        route = %route_label,
                        url = %cb.url,
                        status = status,
                        "Callback failed with error HTTP status"
                    );
                    record_callback(&cb.method, route_label, "error");
                    record_error(&cb.method, route_label, "callback_error");
                    Err(msg)
                } else {
                    info!(
                        request_id = %request_id,
                        route = %route_label,
                        url = %cb.url,
                        status = status,
                        "Callback delivered successfully"
                    );
                    record_callback(&cb.method, route_label, "success");
                    Ok(status)
                }
            }
            Err(err) => {
                let msg = format!("Callback delivery failed to {}: {err}", cb.url);
                warn!(
                    request_id = %request_id,
                    route = %route_label,
                    url = %cb.url,
                    error = %err,
                    "Callback delivery failed"
                );
                record_callback(&cb.method, route_label, "error");
                record_error(&cb.method, route_label, "callback_error");
                Err(msg)
            }
        }
    }

    /// Spawns background `tokio::spawn` tasks to execute each callback without blocking the
    /// primary HTTP response, propagating active parent spans and OpenTelemetry context.
    pub fn spawn_callbacks(
        &self,
        callbacks: Vec<PreparedCallback>,
        inbound_headers: &HashMap<String, String>,
        route_label: &str,
        request_id: &str,
    ) {
        if callbacks.is_empty() {
            return;
        }

        let parent_span = tracing::Span::current();
        #[cfg(feature = "otel")]
        let otel_cx = resolve_active_otel_context(inbound_headers);
        #[cfg(not(feature = "otel"))]
        let _ = inbound_headers;

        for cb in callbacks {
            let dispatcher = self.clone();
            let route = route_label.to_string();
            let req_id = request_id.to_string();
            let cb_span = tracing::info_span!(
                parent: &parent_span,
                "http.callback",
                http.method = %cb.method,
                url.full = %cb.url,
                request.id = %req_id,
            );

            #[cfg(feature = "otel")]
            let cx_clone = otel_cx.clone();

            self.active_tasks.fetch_add(1, Ordering::AcqRel);
            let _task_guard = ActiveTaskGuard {
                active_tasks: self.active_tasks.clone(),
                drain_notify: self.drain_notify.clone(),
            };

            let task_fut = async move {
                let _guard = _task_guard;
                #[cfg(feature = "otel")]
                {
                    use opentelemetry::trace::FutureExt as _;
                    let attach_cx = cx_clone.clone();
                    let fut = dispatcher.execute_inner(cb, &route, &req_id, cx_clone.as_ref());
                    let _ = if let Some(cx) = attach_cx {
                        fut.with_context(cx).instrument(cb_span).await
                    } else {
                        fut.instrument(cb_span).await
                    };
                }

                #[cfg(not(feature = "otel"))]
                {
                    let _ = dispatcher
                        .execute_inner(cb, &route, &req_id)
                        .instrument(cb_span)
                        .await;
                }
            };

            if let Some(ref handle) = self.runtime_handle {
                drop(handle.spawn(task_fut));
            } else {
                drop(tokio::spawn(task_fut));
            }
        }
    }
}

#[cfg(feature = "otel")]
fn resolve_active_otel_context(
    inbound_headers: &HashMap<String, String>,
) -> Option<opentelemetry::Context> {
    use opentelemetry::propagation::{Extractor, TextMapPropagator};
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

    let span_cx = tracing::Span::current().context();
    if span_cx.span().span_context().is_valid() {
        return Some(span_cx);
    }

    let current_cx = opentelemetry::Context::current();
    if current_cx.span().span_context().is_valid() {
        return Some(current_cx);
    }

    let extracted = TraceContextPropagator::new().extract(&HashMapExtractor(inbound_headers));
    extracted
        .span()
        .span_context()
        .is_valid()
        .then_some(extracted)
}

#[cfg(feature = "otel")]
fn inject_trace_context(cx: &opentelemetry::Context, outbound_headers: &mut HeaderMap) {
    use opentelemetry::propagation::{Injector, TextMapPropagator};
    use opentelemetry_sdk::propagation::TraceContextPropagator;

    struct HeaderMapInjector<'a>(&'a mut HeaderMap);

    impl Injector for HeaderMapInjector<'_> {
        fn set(&mut self, key: &str, value: String) {
            if let (Ok(name), Ok(val)) = (
                HeaderName::from_bytes(key.as_bytes()),
                HeaderValue::from_str(&value),
            ) {
                self.0.insert(name, val);
            }
        }
    }

    let propagator = TraceContextPropagator::new();
    let mut injector = HeaderMapInjector(outbound_headers);
    propagator.inject_context(cx, &mut injector);
}

#[cfg(test)]
mod tests {
    use super::*;
    use actix_web::web::Bytes;
    use std::time::Duration;
    use wiremock::matchers::{body_string, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn test_execute_single_callback_success_and_otel_propagation() {
        let target = MockServer::start().await;
        let mock = Mock::given(method("POST"))
            .and(path("/webhook"))
            .and(header("x-event", "payment.done"))
            .and(body_string(r#"{"ok":true}"#));
        #[cfg(feature = "otel")]
        let mock = mock
            .and(header(
                "traceparent",
                "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            ))
            .and(header("tracestate", "vendor=molock"));
        mock.respond_with(ResponseTemplate::new(204))
            .mount(&target)
            .await;

        let dispatcher = CallbackDispatcher::new();
        let cb = PreparedCallback {
            url: format!("{}/webhook", target.uri()),
            method: "POST".to_string(),
            headers: HashMap::from([("X-Event".to_string(), "payment.done".to_string())]),
            body: Bytes::from_static(br#"{"ok":true}"#),
            delay: Some(Duration::from_millis(10)),
            timeout: Duration::from_secs(2),
        };
        let inbound = HashMap::from([
            (
                "traceparent".to_string(),
                "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01".to_string(),
            ),
            ("tracestate".to_string(), "vendor=molock".to_string()),
        ]);

        let status = dispatcher
            .execute_single_callback(cb, "/payments", "req-1", &inbound)
            .await
            .unwrap();
        assert_eq!(status, 204);
    }

    #[tokio::test]
    async fn test_execute_single_callback_failure_paths_without_panic() {
        let target = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/fail"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&target)
            .await;

        let dispatcher = CallbackDispatcher::new();

        // 1. Upstream HTTP 500
        let err_500 = dispatcher
            .execute_single_callback(
                PreparedCallback {
                    url: format!("{}/fail", target.uri()),
                    method: "POST".to_string(),
                    headers: HashMap::new(),
                    body: Bytes::new(),
                    delay: None,
                    timeout: Duration::from_secs(1),
                },
                "/payments",
                "req-2",
                &HashMap::new(),
            )
            .await
            .unwrap_err();
        assert!(err_500.contains("500"));

        // 2. Non-http(s) rendered scheme
        let err_scheme = dispatcher
            .execute_single_callback(
                PreparedCallback {
                    url: "ftp://bad.example.com/hook".to_string(),
                    method: "POST".to_string(),
                    headers: HashMap::new(),
                    body: Bytes::new(),
                    delay: None,
                    timeout: Duration::from_secs(1),
                },
                "/payments",
                "req-3",
                &HashMap::new(),
            )
            .await
            .unwrap_err();
        assert!(err_scheme.contains("http://"));

        // 3. Connection refused
        let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_addr = dead.local_addr().unwrap();
        drop(dead);
        let err_conn = dispatcher
            .execute_single_callback(
                PreparedCallback {
                    url: format!("http://{dead_addr}/dead"),
                    method: "POST".to_string(),
                    headers: HashMap::new(),
                    body: Bytes::new(),
                    delay: None,
                    timeout: Duration::from_millis(500),
                },
                "/payments",
                "req-4",
                &HashMap::new(),
            )
            .await;
        assert!(err_conn.is_err());

        // 4. Invalid method
        let err_method = dispatcher
            .execute_single_callback(
                PreparedCallback {
                    url: format!("{}/fail", target.uri()),
                    method: "BAD METHOD".to_string(),
                    headers: HashMap::new(),
                    body: Bytes::new(),
                    delay: None,
                    timeout: Duration::from_secs(1),
                },
                "/payments",
                "req-5",
                &HashMap::new(),
            )
            .await;
        assert!(err_method.is_err());
    }

    #[tokio::test]
    async fn test_callback_dispatcher_drain_waits_for_inflight_and_respects_timeout() {
        let target = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/delayed-hook"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&target)
            .await;

        let dispatcher = CallbackDispatcher::new();
        assert_eq!(dispatcher.active_count(), 0);
        // Draining when idle returns immediately
        dispatcher.drain(Duration::from_secs(1)).await;

        dispatcher.spawn_callbacks(
            vec![PreparedCallback {
                url: format!("{}/delayed-hook", target.uri()),
                method: "POST".to_string(),
                headers: HashMap::new(),
                body: Bytes::from_static(b"ok"),
                delay: Some(Duration::from_millis(100)),
                timeout: Duration::from_secs(2),
            }],
            &HashMap::new(),
            "/orders",
            "req-drain-1",
        );
        assert_eq!(dispatcher.active_count(), 1);

        dispatcher.drain(Duration::from_secs(2)).await;
        assert_eq!(dispatcher.active_count(), 0);
        let received = target.received_requests().await.unwrap();
        assert_eq!(received.len(), 1);

        // Drain must also stop waiting once timeout elapses
        dispatcher.spawn_callbacks(
            vec![PreparedCallback {
                url: format!("{}/delayed-hook", target.uri()),
                method: "POST".to_string(),
                headers: HashMap::new(),
                body: Bytes::new(),
                delay: Some(Duration::from_millis(500)),
                timeout: Duration::from_secs(2),
            }],
            &HashMap::new(),
            "/orders",
            "req-drain-2",
        );
        let started = std::time::Instant::now();
        dispatcher.drain(Duration::from_millis(40)).await;
        assert!(started.elapsed() < Duration::from_millis(300));
    }
}
