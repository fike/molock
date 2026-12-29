// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

pub mod attributes;
pub mod metrics;
#[cfg(feature = "otel")]
pub mod otel_direct;
pub mod tracer;

use crate::config::TelemetryConfig;
use anyhow::Context;
use tracing::info;

/// Check if telemetry debug mode is enabled via environment variable
#[must_use]
pub fn is_debug_enabled() -> bool {
    std::env::var("MOLOCK_TELEMETRY_DEBUG").is_ok_and(|v| v.to_lowercase() == "true" || v == "1")
}

/// Debug logging helper for telemetry operations
pub fn debug_log(message: &str, config: &TelemetryConfig) {
    if is_debug_enabled() {
        info!(
            "[TELEMETRY DEBUG] {message} (Service: {}, Endpoint: {}, Protocol: {})",
            config.service_name, config.endpoint, config.protocol
        );
    }
}

/// Initializes all telemetry components (tracing, logging, and metrics).
///
/// When `config.enabled` is `false`, a lightweight console `tracing_subscriber`
/// is still initialized so operational logs honor `log_level` / `RUST_LOG` and
/// `log_format`.
///
/// # Errors
///
/// Returns an error if tracing or metrics initialization fails.
pub async fn init_telemetry(config: &TelemetryConfig) -> anyhow::Result<()> {
    if !config.enabled {
        tracer::init_tracing(config).context("Failed to initialize console tracing")?;
        info!("Telemetry is disabled; console logging active");
        return Ok(());
    }

    info!(
        "Initializing telemetry with service name: {}",
        config.service_name
    );

    debug_log("Starting telemetry initialization", config);

    info!("Starting tracing initialization...");
    tracer::init_tracing(config).context("Failed to initialize tracing")?;

    info!("Tracing initialized, starting metrics...");
    metrics::init_metrics(config).context("Failed to initialize metrics")?;

    info!("Telemetry initialized successfully");
    debug_log("Telemetry initialization completed successfully", config);
    Ok(())
}

/// Flushes and shuts down all telemetry providers (traces, logs, and metrics).
pub fn shutdown_telemetry() {
    info!("Shutting down telemetry");

    tracer::shutdown_tracing();
    metrics::shutdown_metrics();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TelemetryConfig;

    #[test]
    fn test_is_debug_enabled() {
        std::env::set_var("MOLOCK_TELEMETRY_DEBUG", "true");
        assert!(is_debug_enabled());
        std::env::set_var("MOLOCK_TELEMETRY_DEBUG", "1");
        assert!(is_debug_enabled());
        std::env::set_var("MOLOCK_TELEMETRY_DEBUG", "false");
        assert!(!is_debug_enabled());
        std::env::remove_var("MOLOCK_TELEMETRY_DEBUG");
        assert!(!is_debug_enabled());
    }

    #[test]
    fn test_debug_log() {
        let config = TelemetryConfig::default();
        std::env::set_var("MOLOCK_TELEMETRY_DEBUG", "true");
        debug_log("Test message", &config);
        std::env::remove_var("MOLOCK_TELEMETRY_DEBUG");
    }

    #[tokio::test]
    async fn test_init_telemetry_connectivity_failure() {
        // Clear any provider left behind by an earlier unit test so we measure
        // `init_telemetry` startup latency without prior-provider shutdown flush.
        shutdown_telemetry();

        let config = TelemetryConfig {
            enabled: true,
            service_name: "test".to_string(),
            service_version: "0.1.0".to_string(),
            endpoint: "https://invalid-host.invalid:4318".to_string(),
            protocol: "http".to_string(),
            sampling_rate: 1.0,
            log_level: "info".to_string(),
            log_format: "json".to_string(),
            timeout_seconds: 1,
            export_batch_size: 512,
            export_timeout_millis: 1000,
        };

        let start = std::time::Instant::now();
        let result = init_telemetry(&config).await;
        let elapsed = start.elapsed();
        assert!(result.is_ok());
        assert!(
            elapsed < std::time::Duration::from_millis(500),
            "init_telemetry took {elapsed:?} on unreachable OTLP HTTP endpoint"
        );

        shutdown_telemetry();
    }

    #[tokio::test]
    async fn test_init_telemetry_grpc() {
        let config = TelemetryConfig {
            enabled: true,
            service_name: "test".to_string(),
            service_version: "0.1.0".to_string(),
            endpoint: "http://localhost:4317".to_string(),
            protocol: "grpc".to_string(),
            sampling_rate: 1.0,
            log_level: "info".to_string(),
            log_format: "json".to_string(),
            timeout_seconds: 1,
            export_batch_size: 512,
            export_timeout_millis: 1000,
        };

        let result = init_telemetry(&config).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_init_telemetry_disabled() {
        let pretty_config = TelemetryConfig {
            enabled: false,
            log_level: "info".to_string(),
            log_format: "pretty".to_string(),
            ..TelemetryConfig::default()
        };
        assert!(init_telemetry(&pretty_config).await.is_ok());

        let json_config = TelemetryConfig {
            enabled: false,
            log_level: "debug".to_string(),
            log_format: "json".to_string(),
            ..TelemetryConfig::default()
        };
        assert!(init_telemetry(&json_config).await.is_ok());
    }
}
