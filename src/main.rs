// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use anyhow::Context;
use arc_swap::ArcSwap;
use clap::{Parser, Subcommand};
use molock::config::{ConfigLoader, OpenApiImporter};
use molock::rules::RuleEngine;
use molock::server::app::{run_servers_with_recorder, serve_until_shutdown};
use molock::server::proxy::TrafficRecorder;
use molock::telemetry::{init_telemetry, shutdown_telemetry};
use molock::utils::shutdown_signal;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tracing::info;

#[derive(Subcommand, Debug)]
enum Commands {
    /// Import an OpenAPI 3.x specification into a Molock YAML configuration file.
    Import {
        /// Path to the OpenAPI 3.0/3.1 YAML or JSON specification file.
        #[arg(short = 'i', long)]
        openapi: PathBuf,

        /// Destination path for the generated Molock YAML configuration file.
        #[arg(short, long)]
        output: PathBuf,
    },
}

/// High-performance HTTP mock server for CI/CD pipelines and testing.
#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct Args {
    /// Path to the Molock YAML configuration file.
    #[arg(short, long, default_value = "config/molock-config.yaml")]
    config: PathBuf,

    /// Watch the configuration file and reload mock rules automatically without restarting.
    #[arg(long, default_value = "false")]
    hot_reload: bool,

    /// Record proxied upstream HTTP exchanges into a redacted replay YAML file at this path.
    #[arg(long)]
    record: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    run(args).await
}

async fn run(args: Args) -> anyhow::Result<()> {
    run_with_shutdown(args, shutdown_signal()).await
}

async fn run_with_shutdown<F>(args: Args, shutdown: F) -> anyhow::Result<()>
where
    F: std::future::Future<Output = ()>,
{
    if let Some(Commands::Import { openapi, output }) = args.command {
        let cfg = OpenApiImporter::import_to_yaml_file(&openapi, &output).with_context(|| {
            format!(
                "Failed to import OpenAPI specification from {}",
                openapi.display()
            )
        })?;
        println!(
            "Imported {} endpoint(s) from {} to {}",
            cfg.endpoints.len(),
            openapi.display(),
            output.display()
        );
        return Ok(());
    }

    let config = ConfigLoader::from_file(&args.config)
        .with_context(|| format!("Failed to load config from {}", args.config.display()))?;

    init_telemetry(&config.telemetry).await?;

    let rule_engine = Arc::new(RuleEngine::try_new(&config.endpoints)?);
    let rule_engine_swap = Arc::new(ArcSwap::from(rule_engine.clone()));

    if args.hot_reload {
        start_hot_reload(&args.config, rule_engine_swap.clone());
    }

    let recorder = args
        .record
        .as_deref()
        .map(TrafficRecorder::new)
        .transpose()?
        .map(Arc::new);

    let servers = run_servers_with_recorder(config, rule_engine_swap, recorder).await?;

    info!("Molock server is running on {}", servers.mock_addr);
    if let Some(admin_addr) = servers.admin_addr {
        info!("Dedicated admin server is running on {admin_addr}");
    }
    info!("Press Ctrl+C to shutdown");

    serve_until_shutdown(servers, shutdown).await?;

    shutdown_telemetry();

    Ok(())
}

#[cfg(feature = "hot-reload")]
fn start_hot_reload(config_path: &Path, rule_engine_swap: Arc<ArcSwap<RuleEngine>>) {
    use notify::{RecommendedWatcher, RecursiveMode, Watcher};
    use std::sync::mpsc;

    let (tx, rx) = mpsc::channel();
    let mut watcher: RecommendedWatcher = match Watcher::new(tx, notify::Config::default()) {
        Ok(w) => w,
        Err(e) => {
            tracing::error!("Failed to initialize hot-reload file watcher: {e}");
            return;
        }
    };

    let watch_dir = config_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    if let Err(e) = watcher.watch(watch_dir, RecursiveMode::NonRecursive) {
        tracing::error!(
            "Failed to watch {} for hot-reload: {e}",
            watch_dir.display()
        );
        return;
    }

    let config_path = config_path.to_path_buf();

    if let Err(e) = std::thread::Builder::new()
        .name("molock-hot-reload".to_string())
        .spawn(move || {
            // Keep watcher alive for the lifetime of the background thread
            let _watcher = watcher;
            run_hot_reload_loop(&rx, &config_path, &rule_engine_swap);
        })
    {
        tracing::error!("Failed to spawn hot-reload thread: {e}");
    }
}

#[cfg(feature = "hot-reload")]
fn run_hot_reload_loop(
    rx: &std::sync::mpsc::Receiver<notify::Result<notify::Event>>,
    config_path: &Path,
    rule_engine_swap: &ArcSwap<RuleEngine>,
) {
    let target_name = config_path.file_name().map(std::ffi::OsStr::to_os_string);

    while let Ok(msg) = rx.recv() {
        let event = match msg {
            Ok(event) => event,
            Err(notify_err) => {
                tracing::warn!("Hot-reload file watcher error (continuing): {notify_err}");
                continue;
            }
        };

        if !matches!(
            event.kind,
            notify::EventKind::Modify(_)
                | notify::EventKind::Create(_)
                | notify::EventKind::Access(notify::event::AccessKind::Close(
                    notify::event::AccessMode::Write
                ))
        ) {
            continue;
        }

        let matches_target = event.paths.iter().any(|p| {
            p == config_path || (target_name.is_some() && p.file_name() == target_name.as_deref())
        });
        if !matches_target {
            continue;
        }

        // Coalesce bursty editor writes / atomic renames before reloading
        while let Ok(coalesced) = rx.recv_timeout(std::time::Duration::from_millis(50)) {
            if let Err(notify_err) = coalesced {
                tracing::warn!(
                    "Hot-reload file watcher error during coalesce (continuing): {notify_err}"
                );
            }
        }

        info!("Configuration file modified, reloading...");
        match molock::rules::reload_rules_from_file(config_path, rule_engine_swap) {
            Ok(()) => info!("Configuration reloaded successfully"),
            Err(e) => tracing::error!("Failed to reload configuration: {e}"),
        }
    }
}

#[cfg(not(feature = "hot-reload"))]
fn start_hot_reload(_config_path: &Path, _rule_engine_swap: Arc<ArcSwap<RuleEngine>>) {
    tracing::warn!(
        "--hot-reload requested, but molock was compiled without the 'hot-reload' feature"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use std::fs::File;
    use std::io::Write;
    use tempfile::tempdir;

    #[test]
    fn test_cli_help_documents_all_flags() {
        let mut cmd = Args::command();
        let help = cmd.render_help().to_string();

        assert!(
            help.contains("High-performance mock server"),
            "Expected CLI help to contain about description, got:\n{help}"
        );

        for flag in ["--config", "--hot-reload", "--record"] {
            let line = help
                .lines()
                .find(|l| l.contains(flag))
                .unwrap_or_else(|| panic!("Expected help output to list '{flag}':\n{help}"));
            let after_flag = line.split(flag).nth(1).unwrap_or("").trim();
            // Strip optional <VALUE> placeholder and check non-empty description remains
            let desc = after_flag
                .trim_start_matches(|c: char| !c.is_whitespace())
                .trim();
            assert!(
                desc.len() >= 10 && !desc.starts_with('['),
                "Expected '{flag}' to have a meaningful description in --help, got line: '{line}'"
            );
        }
    }

    #[tokio::test]
    async fn test_run_invalid_config() {
        let dir = tempdir().unwrap();
        let config_path = dir.path().join("invalid.yaml");
        let mut file = File::create(&config_path).unwrap();
        writeln!(file, "invalid yaml").unwrap();

        let args = Args {
            config: config_path,
            hot_reload: false,
            record: None,
            command: None,
        };

        let result = run(args).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_run_import_subcommand() {
        let dir = tempdir().unwrap();
        let spec_path = dir.path().join("api.yaml");
        let output_path = dir.path().join("generated.yaml");
        std::fs::write(
            &spec_path,
            "openapi: \"3.0.3\"\ninfo:\n  title: CLI\n  version: \"1.0\"\npaths:\n  /ping:\n    get:\n      responses:\n        \"200\":\n          description: pong\n",
        )
        .unwrap();

        let args = Args {
            config: PathBuf::from("unused.yaml"),
            hot_reload: false,
            record: None,
            command: Some(Commands::Import {
                openapi: spec_path,
                output: output_path.clone(),
            }),
        };

        run(args).await.unwrap();
        let loaded = ConfigLoader::from_file(&output_path).unwrap();
        assert_eq!(loaded.endpoints.len(), 1);
        assert_eq!(loaded.endpoints[0].path, "/ping");
    }

    #[tokio::test]
    async fn test_run_zero_port_rejected() {
        let dir = tempdir().unwrap();
        let config_path = dir.path().join("config.yaml");
        let mut file = File::create(&config_path).unwrap();
        writeln!(file, "server:\n  host: 127.0.0.1\n  port: 0\n  workers: 1\n  max_request_size: 1048576\nendpoints: []\ntelemetry:\n  enabled: false").unwrap();

        let args = Args {
            config: config_path,
            hot_reload: false,
            record: None,
            command: None,
        };

        let err = run(args)
            .await
            .expect_err("port: 0 must be rejected by config validation");
        assert!(
            format!("{err:#}").contains("Server port cannot be 0"),
            "Unexpected error message: {err:#}"
        );
    }

    #[tokio::test]
    async fn test_run_success_shutdown() {
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let dir = tempdir().unwrap();
        let config_path = dir.path().join("config.yaml");
        let mut file = File::create(&config_path).unwrap();
        writeln!(
            file,
            "server:\n  host: 127.0.0.1\n  port: {port}\n  workers: 1\n  max_request_size: 1048576\nendpoints: []\ntelemetry:\n  enabled: false"
        )
        .unwrap();

        let args = Args {
            config: config_path,
            hot_reload: false,
            record: None,
            command: None,
        };

        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let server_task = tokio::spawn(run_with_shutdown(args, async move {
            let _ = shutdown_rx.await;
        }));

        let client = reqwest::Client::new();
        let health_url = format!("http://127.0.0.1:{port}/__molock/health");
        let mut ready = false;
        for _ in 0..50 {
            if client
                .get(&health_url)
                .send()
                .await
                .is_ok_and(|r| r.status() == 200)
            {
                ready = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(
            ready,
            "Expected server started by run_with_shutdown to respond on {health_url}"
        );

        shutdown_tx.send(()).unwrap();
        let result = tokio::time::timeout(std::time::Duration::from_secs(5), server_task)
            .await
            .expect("Timed out waiting for graceful shutdown")
            .expect("Server task panicked");
        assert!(
            result.is_ok(),
            "run_with_shutdown returned error: {result:?}"
        );
    }

    #[cfg(feature = "hot-reload")]
    #[tokio::test]
    async fn test_start_hot_reload_change() {
        let dir = tempdir().unwrap();
        let config_path = dir.path().join("config.yaml");
        let mut file = File::create(&config_path).unwrap();
        writeln!(file, "server:\n  host: 127.0.0.1\n  port: 0\n  workers: 1\n  max_request_size: 1048576\nendpoints: []\ntelemetry:\n  enabled: false").unwrap();

        let rule_engine = Arc::new(RuleEngine::new(&[]));
        let rule_engine_swap = Arc::new(ArcSwap::from(rule_engine));

        start_hot_reload(&config_path, rule_engine_swap.clone());

        // Give watcher thread time to start
        tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

        // Trigger change that adds an endpoint
        std::fs::write(
            &config_path,
            "server:\n  host: 127.0.0.1\n  port: 8080\n  workers: 1\n  max_request_size: 1048576\nendpoints:\n  - name: \"Reloaded\"\n    method: GET\n    path: \"/reloaded\"\n    responses:\n      - status: 200\n        body: \"ok\"\n        default: true\ntelemetry:\n  enabled: false\n",
        )
        .unwrap();

        // Wait up to 2s for hot reload to update the swap
        let mut updated = false;
        for _ in 0..20 {
            if rule_engine_swap
                .load()
                .execute(
                    "GET",
                    "/reloaded",
                    "",
                    &std::collections::HashMap::new(),
                    None,
                    "127.0.0.1",
                )
                .await
                .is_ok()
            {
                updated = true;
                break;
            }
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }
        assert!(
            updated,
            "Expected hot reload to swap in the new /reloaded endpoint"
        );
    }

    #[cfg(feature = "hot-reload")]
    #[tokio::test]
    async fn test_hot_reload_loop_survives_watcher_error_and_reloads() {
        let dir = tempdir().unwrap();
        let config_path = dir.path().join("config.yaml");
        std::fs::write(
            &config_path,
            "server:\n  host: 127.0.0.1\n  port: 0\n  workers: 1\n  max_request_size: 1048576\nendpoints: []\ntelemetry:\n  enabled: false\n",
        )
        .unwrap();

        let rule_engine = Arc::new(RuleEngine::new(&[]));
        let rule_engine_swap = Arc::new(ArcSwap::from(rule_engine));
        let (tx, rx) = std::sync::mpsc::channel();

        let cfg_clone = config_path.clone();
        let swap_clone = rule_engine_swap.clone();
        let handle = std::thread::spawn(move || {
            run_hot_reload_loop(&rx, &cfg_clone, &swap_clone);
        });

        // Inject transient watcher error; loop must log and continue
        tx.send(Err(notify::Error::generic("transient"))).unwrap();

        // Update file and emit valid modify event after the transient error
        std::fs::write(
            &config_path,
            "server:\n  host: 127.0.0.1\n  port: 8080\n  workers: 1\n  max_request_size: 1048576\nendpoints:\n  - name: \"AfterErr\"\n    method: GET\n    path: \"/after-err\"\n    responses:\n      - status: 200\n        body: \"recovered\"\n        default: true\ntelemetry:\n  enabled: false\n",
        )
        .unwrap();

        let event = notify::Event::new(notify::EventKind::Modify(notify::event::ModifyKind::Any))
            .add_path(config_path);
        tx.send(Ok(event)).unwrap();
        drop(tx);

        tokio::task::spawn_blocking(move || handle.join().unwrap())
            .await
            .unwrap();

        let resp = rule_engine_swap
            .load()
            .execute(
                "GET",
                "/after-err",
                "",
                &std::collections::HashMap::new(),
                None,
                "127.0.0.1",
            )
            .await
            .expect("Expected hot-reload loop to recover after watcher error and reload");
        assert_eq!(resp.body.as_deref(), Some("recovered"));
    }

    #[cfg(not(feature = "hot-reload"))]
    #[tokio::test]
    async fn test_start_hot_reload_without_feature_is_noop() {
        let dir = tempdir().unwrap();
        let config_path = dir.path().join("config.yaml");
        std::fs::write(
            &config_path,
            "server:\n  host: 127.0.0.1\n  port: 0\n  workers: 1\n  max_request_size: 1048576\nendpoints: []\ntelemetry:\n  enabled: false\n",
        )
        .unwrap();

        let rule_engine = Arc::new(RuleEngine::new(&[]));
        let rule_engine_swap = Arc::new(ArcSwap::from(rule_engine));

        start_hot_reload(&config_path, rule_engine_swap.clone());
        assert!(rule_engine_swap
            .load()
            .execute(
                "GET",
                "/reloaded",
                "",
                &std::collections::HashMap::new(),
                None,
                "127.0.0.1",
            )
            .await
            .is_err());
    }
}
