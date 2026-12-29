// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::config::TelemetryConfig;
#[cfg(feature = "otel")]
use crate::telemetry::attributes;
#[cfg(feature = "otel")]
use arc_swap::ArcSwap;
#[cfg(feature = "otel")]
use opentelemetry::KeyValue;
#[cfg(feature = "otel")]
use opentelemetry_otlp::WithExportConfig;
#[cfg(feature = "otel")]
use std::sync::{Arc, Mutex, OnceLock};
#[cfg(feature = "otel")]
use tracing::error;
use tracing::info;
#[cfg(feature = "otel")]
use tracing::warn;

#[cfg(feature = "otel")]
struct MetricsInstruments {
    request_count: opentelemetry::metrics::Counter<u64>,
    request_duration: opentelemetry::metrics::Histogram<f64>,
    request_errors: opentelemetry::metrics::Counter<u64>,
    fault_injections: opentelemetry::metrics::Counter<u64>,
    sse_events: opentelemetry::metrics::Counter<u64>,
    callbacks_total: opentelemetry::metrics::Counter<u64>,
}

#[cfg(feature = "otel")]
static METRICS_INSTRUMENTS: OnceLock<ArcSwap<MetricsInstruments>> = OnceLock::new();

#[cfg(feature = "otel")]
static METER_PROVIDER: OnceLock<Mutex<Option<opentelemetry_sdk::metrics::SdkMeterProvider>>> =
    OnceLock::new();

#[cfg(feature = "otel")]
fn build_instruments() -> MetricsInstruments {
    let meter = opentelemetry::global::meter("molock");
    MetricsInstruments {
        request_count: meter.u64_counter("http.server.request.count").build(),
        request_duration: meter
            .f64_histogram("http.server.request.duration")
            .with_unit("ms")
            .build(),
        request_errors: meter.u64_counter("http.server.request.errors").build(),
        fault_injections: meter.u64_counter("molock.fault.injections").build(),
        sse_events: meter.u64_counter("molock.sse.events").build(),
        callbacks_total: meter.u64_counter("molock.callbacks.total").build(),
    }
}

#[cfg(feature = "otel")]
fn get_instruments() -> arc_swap::Guard<Arc<MetricsInstruments>> {
    METRICS_INSTRUMENTS
        .get_or_init(|| ArcSwap::from_pointee(build_instruments()))
        .load()
}

#[cfg(feature = "otel")]
const HTTP_DURATION_BUCKETS_MS: &[f64] = &[
    1.0, 2.5, 5.0, 10.0, 25.0, 50.0, 100.0, 250.0, 500.0, 1000.0, 2500.0, 5000.0, 10000.0,
];

#[cfg(feature = "otel")]
fn duration_histogram_view(
    inst: &opentelemetry_sdk::metrics::Instrument,
) -> Option<opentelemetry_sdk::metrics::Stream> {
    if inst.name() == "http.server.request.duration" {
        opentelemetry_sdk::metrics::Stream::builder()
            .with_aggregation(
                opentelemetry_sdk::metrics::Aggregation::ExplicitBucketHistogram {
                    boundaries: HTTP_DURATION_BUCKETS_MS.to_vec(),
                    record_min_max: true,
                },
            )
            .build()
            .ok()
    } else {
        None
    }
}

#[cfg(feature = "otel")]
fn build_meter_provider_with_reader<E: opentelemetry_sdk::metrics::exporter::PushMetricExporter>(
    reader: opentelemetry_sdk::metrics::PeriodicReader<E>,
    resource: opentelemetry_sdk::Resource,
) -> opentelemetry_sdk::metrics::SdkMeterProvider {
    opentelemetry_sdk::metrics::SdkMeterProvider::builder()
        .with_reader(reader)
        .with_view(duration_histogram_view)
        .with_resource(resource)
        .build()
}

/// Initializes OpenTelemetry metrics.
///
/// # Errors
///
/// Returns an error if the metric exporter cannot be built.
#[cfg(feature = "otel")]
pub fn init_metrics(config: &TelemetryConfig) -> anyhow::Result<()> {
    if !config.enabled {
        info!("Metrics are disabled");
        return Ok(());
    }

    let protocol = config.protocol.to_lowercase();
    let exporter = if protocol == "grpc" {
        opentelemetry_otlp::MetricExporter::builder()
            .with_tonic()
            .with_endpoint(&config.endpoint)
            .with_timeout(std::time::Duration::from_secs(config.timeout_seconds))
            .build()
    } else {
        if protocol != "http" {
            warn!("Unknown protocol '{protocol}', defaulting to HTTP");
        }
        let endpoint = if config.endpoint.contains("/v1/metrics") {
            config.endpoint.clone()
        } else if config.endpoint.ends_with('/') {
            format!("{endpoint}v1/metrics", endpoint = config.endpoint)
        } else {
            format!("{endpoint}/v1/metrics", endpoint = config.endpoint)
        };
        info!("Initializing OpenTelemetry metrics with HTTP protocol to: {endpoint}");
        opentelemetry_otlp::MetricExporter::builder()
            .with_http()
            .with_endpoint(endpoint)
            .with_timeout(std::time::Duration::from_secs(config.timeout_seconds))
            .build()
    }
    .map_err(|e| {
        error!("Failed to build OpenTelemetry metric exporter: {e}");
        anyhow::anyhow!("OpenTelemetry metric exporter build failed: {e}")
    })?;

    // Create meter provider with the exporter
    // Wrap exporter in a PeriodicReader for regular export
    let reader = opentelemetry_sdk::metrics::PeriodicReader::builder(exporter)
        .with_interval(std::time::Duration::from_secs(10))
        .build();

    let resource = opentelemetry_sdk::Resource::builder()
        .with_attributes(vec![
            KeyValue::new("service.name", config.service_name.clone()),
            KeyValue::new("service.version", config.service_version.clone()),
        ])
        .build();

    let meter_provider = build_meter_provider_with_reader(reader, resource);

    opentelemetry::global::set_meter_provider(meter_provider.clone());
    if let Ok(mut guard) = METER_PROVIDER.get_or_init(|| Mutex::new(None)).lock() {
        if let Some(prev) = guard.replace(meter_provider) {
            let _ = prev.shutdown();
        }
    }
    let swap = METRICS_INSTRUMENTS.get_or_init(|| ArcSwap::from_pointee(build_instruments()));
    swap.store(Arc::new(build_instruments()));

    #[cfg(debug_assertions)]
    {
        info!("[TELEMETRY DEBUG] Metrics configured with 10-second export interval and explicit histogram buckets");
    }
    Ok(())
}

/// Flushes and shuts down the global OpenTelemetry meter provider.
#[cfg(feature = "otel")]
pub fn shutdown_metrics() {
    if let Some(lock) = METER_PROVIDER.get() {
        if let Ok(mut guard) = lock.lock() {
            if let Some(provider) = guard.take() {
                if let Err(e) = provider.force_flush() {
                    error!("Failed to flush OpenTelemetry metrics: {e}");
                }
                if let Err(e) = provider.shutdown() {
                    error!("Failed to shutdown OpenTelemetry metrics: {e}");
                }
            }
        }
    }
}

/// Flushes and shuts down metrics when OpenTelemetry is disabled.
#[cfg(not(feature = "otel"))]
pub fn shutdown_metrics() {}

/// Initializes metrics when OpenTelemetry is disabled.
///
/// # Errors
///
/// This function is infallible but returns `Result` for API consistency.
#[cfg(not(feature = "otel"))]
pub fn init_metrics(config: &TelemetryConfig) -> anyhow::Result<()> {
    if !config.enabled {
        info!("Metrics are disabled");
        return Ok(());
    }

    #[cfg(debug_assertions)]
    {
        info!("[TELEMETRY DEBUG] Metrics initialized in no-op mode (OTel disabled)");
    }
    Ok(())
}

/// Records an HTTP request count metric using the cached counter instrument.
#[cfg(feature = "otel")]
pub fn record_request(method: &str, route: &str, status: u16) {
    let instruments = get_instruments();
    let attrs = [
        attributes::kv::http_method(method),
        attributes::kv::http_route(route),
        attributes::kv::http_response_status_code(status),
    ];
    instruments.request_count.add(1, &attrs);
}

/// Records an HTTP request count metric (no-op when OpenTelemetry is disabled).
#[cfg(not(feature = "otel"))]
pub fn record_request(_method: &str, _route: &str, _status: u16) {}

/// Records an HTTP request latency histogram observation using the cached instrument.
#[cfg(feature = "otel")]
pub fn record_latency(method: &str, route: &str, latency_ms: f64) {
    let instruments = get_instruments();
    let attrs = [
        attributes::kv::http_method(method),
        attributes::kv::http_route(route),
    ];
    instruments.request_duration.record(latency_ms, &attrs);
}

/// Records an HTTP request latency observation (no-op when OpenTelemetry is disabled).
#[cfg(not(feature = "otel"))]
pub fn record_latency(_method: &str, _route: &str, _latency_ms: f64) {}

/// Records an HTTP error count metric using the cached counter instrument.
#[cfg(feature = "otel")]
pub fn record_error(method: &str, route: &str, error_type: &str) {
    let instruments = get_instruments();
    let attrs = [
        attributes::kv::http_method(method),
        attributes::kv::http_route(route),
        attributes::kv::error_type(error_type),
    ];
    instruments.request_errors.add(1, &attrs);
}

/// Records an HTTP error count metric (no-op when OpenTelemetry is disabled).
#[cfg(not(feature = "otel"))]
pub fn record_error(_method: &str, _route: &str, _error_type: &str) {}

/// Records a fault injection event using the cached counter instrument.
#[cfg(feature = "otel")]
pub fn record_fault_injection(method: &str, route: &str, fault_type: &str) {
    let instruments = get_instruments();
    let attrs = [
        attributes::kv::http_method(method),
        attributes::kv::http_route(route),
        attributes::kv::fault_type(fault_type),
    ];
    instruments.fault_injections.add(1, &attrs);
}

/// Records a fault injection event (no-op when OpenTelemetry is disabled).
#[cfg(not(feature = "otel"))]
pub fn record_fault_injection(_method: &str, _route: &str, _fault_type: &str) {}

/// Records the number of SSE events streamed for a request.
#[cfg(feature = "otel")]
pub fn record_sse_events(method: &str, route: &str, count: u64) {
    let instruments = get_instruments();
    let attrs = [
        attributes::kv::http_method(method),
        attributes::kv::http_route(route),
    ];
    instruments.sse_events.add(count, &attrs);
}

/// Records the number of SSE events streamed for a request (no-op when OpenTelemetry is disabled).
#[cfg(not(feature = "otel"))]
pub fn record_sse_events(_method: &str, _route: &str, _count: u64) {}

/// Records an asynchronous outbound callback attempt outcome (`success` or `error`).
#[cfg(feature = "otel")]
pub fn record_callback(method: &str, route: &str, status_label: &str) {
    let instruments = get_instruments();
    let attrs = [
        attributes::kv::http_method(method),
        attributes::kv::http_route(route),
        attributes::kv::callback_status(status_label),
    ];
    instruments.callbacks_total.add(1, &attrs);
}

/// Records an asynchronous outbound callback attempt outcome (no-op when OpenTelemetry is disabled).
#[cfg(not(feature = "otel"))]
pub fn record_callback(_method: &str, _route: &str, _status_label: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_record_request() {
        record_request("GET", "/test", 200);
    }

    #[test]
    fn test_record_latency() {
        record_latency("GET", "/test", 10.5);
    }

    #[test]
    fn test_record_callback_metric() {
        record_callback("POST", "/payments", "success");
        record_callback("POST", "/payments", "error");
    }

    #[test]
    fn test_record_error() {
        record_error("GET", "/test", "not_found");
    }

    #[test]
    fn test_record_fault_and_sse_metrics() {
        record_fault_injection("GET", "/fault", "truncated_body");
        record_sse_events("GET", "/events", 3);
    }

    #[test]
    fn test_record_request_multi() {
        record_request("GET", "/test", 200);
        record_request("POST", "/api", 201);
        record_request("GET", "/test", 404);
    }

    #[test]
    fn test_record_latency_multi() {
        record_latency("GET", "/test", 10.5);
        record_latency("POST", "/api", 50.2);
    }

    #[test]
    fn test_record_error_multi() {
        record_error("GET", "/test", "not_found");
        record_error("POST", "/api", "validation_failed");
    }

    #[test]
    fn test_edge_case_latencies() {
        record_latency("GET", "/test", 0.0);
        record_latency("GET", "/test", 0.001);
        record_latency("GET", "/test", 999999.9);
        record_latency("GET", "/test", -1.0);
    }

    #[test]
    fn test_init_metrics_http() {
        let config = TelemetryConfig {
            protocol: "http".to_string(),
            endpoint: "http://localhost:4318".to_string(),
            ..TelemetryConfig::default()
        };
        let _ = init_metrics(&config);
    }

    #[test]
    fn test_init_metrics_http_with_slash() {
        let config = TelemetryConfig {
            protocol: "http".to_string(),
            endpoint: "http://localhost:4318/".to_string(),
            ..TelemetryConfig::default()
        };
        let _ = init_metrics(&config);
    }

    #[test]
    fn test_init_metrics_http_with_v1_metrics() {
        let config = TelemetryConfig {
            protocol: "http".to_string(),
            endpoint: "http://localhost:4318/v1/metrics".to_string(),
            ..TelemetryConfig::default()
        };
        let _ = init_metrics(&config);
    }

    #[test]
    fn test_init_metrics_unknown_protocol() {
        let config = TelemetryConfig {
            protocol: "unknown".to_string(),
            ..TelemetryConfig::default()
        };
        let _ = init_metrics(&config);
    }

    #[cfg(feature = "otel")]
    #[test]
    fn test_sse_events_omits_event_count_attribute_and_duration_histogram_buckets() {
        use opentelemetry::metrics::MeterProvider as _;
        use opentelemetry_sdk::error::OTelSdkResult;
        use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData, ResourceMetrics};
        use opentelemetry_sdk::metrics::exporter::PushMetricExporter;
        use opentelemetry_sdk::metrics::{PeriodicReader, Temporality};

        #[derive(Clone, Default)]
        struct CapturedMetrics {
            sse_attrs: Vec<(String, String)>,
            sse_value: Option<u64>,
            duration_bounds: Vec<f64>,
        }

        #[derive(Clone, Default)]
        struct CapturingExporter {
            captured: Arc<Mutex<CapturedMetrics>>,
        }

        impl PushMetricExporter for CapturingExporter {
            fn export(
                &self,
                metrics: &ResourceMetrics,
            ) -> impl std::future::Future<Output = OTelSdkResult> + Send {
                let mut cap = self.captured.lock().unwrap();
                for sm in metrics.scope_metrics() {
                    for metric in sm.metrics() {
                        if metric.name() == "molock.sse.events" {
                            if let AggregatedMetrics::U64(MetricData::Sum(sum)) = metric.data() {
                                if let Some(dp) = sum.data_points().next() {
                                    cap.sse_value = Some(dp.value());
                                    cap.sse_attrs = dp
                                        .attributes()
                                        .map(|kv| (kv.key.to_string(), kv.value.to_string()))
                                        .collect();
                                }
                            }
                        } else if metric.name() == "http.server.request.duration" {
                            if let AggregatedMetrics::F64(MetricData::Histogram(hist)) =
                                metric.data()
                            {
                                if let Some(dp) = hist.data_points().next() {
                                    cap.duration_bounds = dp.bounds().collect();
                                }
                            }
                        }
                    }
                }
                async { Ok(()) }
            }

            fn force_flush(&self) -> OTelSdkResult {
                Ok(())
            }

            fn shutdown_with_timeout(&self, _timeout: std::time::Duration) -> OTelSdkResult {
                Ok(())
            }

            fn temporality(&self) -> Temporality {
                Temporality::Cumulative
            }
        }

        let exporter = CapturingExporter::default();
        let reader = PeriodicReader::builder(exporter.clone()).build();
        let provider = build_meter_provider_with_reader(
            reader,
            opentelemetry_sdk::Resource::builder().build(),
        );
        let meter = provider.meter("molock");
        let sse = meter.u64_counter("molock.sse.events").build();
        let hist = meter
            .f64_histogram("http.server.request.duration")
            .with_unit("ms")
            .build();
        hist.record(42.0, &[attributes::kv::http_method("GET")]);

        // Also exercise global record_sse_events with active provider
        opentelemetry::global::set_meter_provider(provider.clone());
        let swap = METRICS_INSTRUMENTS.get_or_init(|| ArcSwap::from_pointee(build_instruments()));
        swap.store(Arc::new(build_instruments()));
        record_sse_events("GET", "/events", 3);
        let _ = sse;

        provider.force_flush().unwrap();
        let cap = exporter.captured.lock().unwrap();
        assert_eq!(cap.sse_value, Some(3));
        assert!(
            !cap.sse_attrs
                .iter()
                .any(|(k, _)| k == attributes::molock::SSE_EVENT_COUNT),
            "molock.sse.event_count must NOT be a metric attribute; got {:?}",
            cap.sse_attrs
        );
        assert_eq!(
            cap.duration_bounds,
            vec![
                1.0, 2.5, 5.0, 10.0, 25.0, 50.0, 100.0, 250.0, 500.0, 1000.0, 2500.0, 5000.0,
                10000.0
            ]
        );
    }
}
