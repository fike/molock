// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use anyhow::Context;
use arc_swap::ArcSwap;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use molock::config::{Config, ConfigLoader, OpenApiImporter, ProxyConfig};
use molock::rules::RuleEngine;
use molock::server::app::{run_servers_with_swaps, serve_until_shutdown};
use molock::server::proxy::TrafficRecorder;
use molock::telemetry::{init_telemetry, shutdown_telemetry};
use molock::utils::shutdown_signal;
#[cfg(feature = "hot-reload")]
use std::collections::HashSet;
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

fn parse_env_bool(val: &str) -> Option<bool> {
    match val.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

impl Args {
    fn try_parse_with_env_from<I, T>(itr: I) -> Result<Self, clap::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<std::ffi::OsString> + Clone,
    {
        let matches = Self::command().try_get_matches_from(itr)?;
        let mut args = Self::from_arg_matches(&matches)?;

        if matches.value_source("config") != Some(clap::parser::ValueSource::CommandLine) {
            if let Ok(path) = std::env::var("MOLOCK_CONFIG_PATH") {
                if !path.trim().is_empty() {
                    args.config = PathBuf::from(path);
                }
            }
        }

        if matches.value_source("hot_reload") != Some(clap::parser::ValueSource::CommandLine) {
            if let Ok(val) = std::env::var("MOLOCK_ENABLE_HOT_RELOAD") {
                if let Some(enabled) = parse_env_bool(&val) {
                    args.hot_reload = enabled;
                }
            }
        }

        Ok(args)
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::try_parse_with_env_from(std::env::args_os()).unwrap_or_else(|err| err.exit());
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
    let proxy_swap = Arc::new(ArcSwap::from_pointee(config.proxy.clone()));

    if args.hot_reload {
        start_hot_reload(
            &args.config,
            &config,
            rule_engine_swap.clone(),
            proxy_swap.clone(),
        );
    }

    let recorder = args
        .record
        .as_deref()
        .map(TrafficRecorder::new)
        .transpose()?
        .map(Arc::new);

    let servers = run_servers_with_swaps(config, rule_engine_swap, proxy_swap, recorder).await?;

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
fn canonicalize_path(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    if let (Some(parent), Some(file_name)) = (path.parent(), path.file_name()) {
        let parent_dir = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        if let Ok(canon_parent) = std::fs::canonicalize(parent_dir) {
            return canon_parent.join(file_name);
        }
    }
    path.to_path_buf()
}

#[cfg(feature = "hot-reload")]
fn resolve_watched_path(raw: &str, base_dir: Option<&Path>) -> PathBuf {
    let candidate = Path::new(raw);
    let resolved = if candidate.is_absolute() {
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
    };
    canonicalize_path(&resolved)
}

#[cfg(feature = "hot-reload")]
fn collect_watched_files(config_path: &Path, config: &Config) -> HashSet<PathBuf> {
    let base_dir = config_path.parent().filter(|p| !p.as_os_str().is_empty());
    let mut files = HashSet::new();
    files.insert(canonicalize_path(config_path));

    for spec in &config.openapi_specs {
        if !spec.trim().is_empty() {
            files.insert(resolve_watched_path(spec, base_dir));
        }
    }

    for ep in &config.endpoints {
        if let Some(ref schema_file) = ep.schema_file {
            if !schema_file.trim().is_empty() {
                files.insert(resolve_watched_path(schema_file, base_dir));
            }
        }
        for resp in &ep.responses {
            if let Some(ref body_file) = resp.body_file {
                if !body_file.trim().is_empty() {
                    files.insert(resolve_watched_path(body_file, base_dir));
                }
            }
            for cb in &resp.callbacks {
                if let Some(ref body_file) = cb.body_file {
                    if !body_file.trim().is_empty() {
                        files.insert(resolve_watched_path(body_file, base_dir));
                    }
                }
            }
        }
    }

    files
}

#[cfg(feature = "hot-reload")]
fn collect_watch_dirs(files: &HashSet<PathBuf>) -> HashSet<PathBuf> {
    files
        .iter()
        .map(|f| {
            let dir = f
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            canonicalize_path(dir)
        })
        .collect()
}

#[cfg(feature = "hot-reload")]
fn start_hot_reload(
    config_path: &Path,
    initial_config: &Config,
    rule_engine_swap: Arc<ArcSwap<RuleEngine>>,
    proxy_swap: Arc<ArcSwap<Option<ProxyConfig>>>,
) {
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

    let mut watched_files = collect_watched_files(config_path, initial_config);
    let mut watched_dirs = collect_watch_dirs(&watched_files);
    let primary_dir = canonicalize_path(
        config_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new(".")),
    );

    if let Err(e) = watcher.watch(&primary_dir, RecursiveMode::NonRecursive) {
        tracing::error!(
            "Failed to watch {} for hot-reload: {e}",
            primary_dir.display()
        );
        return;
    }
    for dir in &watched_dirs {
        if dir != &primary_dir {
            if let Err(e) = watcher.watch(dir, RecursiveMode::NonRecursive) {
                tracing::warn!("Failed to watch {} for hot-reload: {e}", dir.display());
            }
        }
    }

    let config_path = config_path.to_path_buf();

    if let Err(e) = std::thread::Builder::new()
        .name("molock-hot-reload".to_string())
        .spawn(move || {
            // Keep watcher alive for the lifetime of the background thread
            let mut watcher = watcher;
            while let Ok(msg) = rx.recv() {
                let event = match msg {
                    Ok(ev) => ev,
                    Err(notify_err) => {
                        tracing::warn!("Hot-reload file watcher error (continuing): {notify_err}");
                        continue;
                    }
                };
                if !matches!(
                    event.kind,
                    notify::EventKind::Modify(_)
                        | notify::EventKind::Create(_)
                        | notify::EventKind::Remove(_)
                        | notify::EventKind::Access(notify::event::AccessKind::Close(
                            notify::event::AccessMode::Write
                        ))
                ) {
                    continue;
                }

                let matches_target = event
                    .paths
                    .iter()
                    .any(|p| watched_files.contains(&canonicalize_path(p)));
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

                info!("Configuration or referenced file modified, reloading...");
                match molock::rules::reload_rules_and_proxy_from_file(
                    &config_path,
                    &rule_engine_swap,
                    Some(&proxy_swap),
                ) {
                    Ok(new_config) => {
                        let new_files = collect_watched_files(&config_path, &new_config);
                        let new_dirs = collect_watch_dirs(&new_files);
                        for dir in new_dirs.difference(&watched_dirs) {
                            if let Err(e) = watcher.watch(dir, RecursiveMode::NonRecursive) {
                                tracing::warn!(
                                    "Failed to watch {} for hot-reload: {e}",
                                    dir.display()
                                );
                            }
                        }
                        for dir in watched_dirs.difference(&new_dirs) {
                            let _ = watcher.unwatch(dir);
                        }
                        watched_files = new_files;
                        watched_dirs = new_dirs;
                        info!("Configuration reloaded successfully");
                    }
                    Err(e) => tracing::error!("Failed to reload configuration: {e}"),
                }
            }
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
fn start_hot_reload(
    _config_path: &Path,
    _initial_config: &Config,
    _rule_engine_swap: Arc<ArcSwap<RuleEngine>>,
    _proxy_swap: Arc<ArcSwap<Option<ProxyConfig>>>,
) {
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

        let initial_config = Config::default();
        let rule_engine = Arc::new(RuleEngine::new(&[]));
        let rule_engine_swap = Arc::new(ArcSwap::from(rule_engine));
        let proxy_swap = Arc::new(ArcSwap::from_pointee(None));

        start_hot_reload(
            &config_path,
            &initial_config,
            rule_engine_swap.clone(),
            proxy_swap,
        );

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

    #[cfg(feature = "hot-reload")]
    #[tokio::test]
    async fn test_start_hot_reload_external_files_and_proxy() {
        let dir = tempdir().unwrap();
        let bodies_dir = dir.path().join("bodies");
        let schemas_dir = dir.path().join("schemas");
        let specs_dir = dir.path().join("specs");
        std::fs::create_dir_all(&bodies_dir).unwrap();
        std::fs::create_dir_all(&schemas_dir).unwrap();
        std::fs::create_dir_all(&specs_dir).unwrap();

        let body_file = bodies_dir.join("resp.json");
        let schema_file = schemas_dir.join("req.json");
        let spec_file = specs_dir.join("api.yaml");
        let config_path = dir.path().join("config.yaml");

        std::fs::write(&body_file, r#"{"v":1}"#).unwrap();
        std::fs::write(
            &schema_file,
            r#"{"type":"object","properties":{"id":{"type":"integer"}},"required":["id"]}"#,
        )
        .unwrap();
        std::fs::write(
            &spec_file,
            "openapi: \"3.0.3\"\ninfo:\n  title: Spec\n  version: \"1.0\"\npaths:\n  /spec-ping:\n    get:\n      responses:\n        \"200\":\n          description: ok\n          content:\n            application/json:\n              example:\n                spec: 1\n",
        )
        .unwrap();
        std::fs::write(
            &config_path,
            r#"
server:
  host: 127.0.0.1
  port: 8080
  workers: 1
telemetry:
  enabled: false
proxy:
  target_url: "http://127.0.0.1:19001"
  mode: missing
openapi_specs:
  - "specs/api.yaml"
endpoints:
  - name: "ExternalBodyAndSchema"
    method: POST
    path: "/ext"
    schema_file: "schemas/req.json"
    responses:
      - status: 200
        body_file: "bodies/resp.json"
        default: true
"#,
        )
        .unwrap();

        let initial_config = ConfigLoader::from_file(&config_path).unwrap();
        let rule_engine = Arc::new(RuleEngine::try_new(&initial_config.endpoints).unwrap());
        let rule_engine_swap = Arc::new(ArcSwap::from(rule_engine));
        let proxy_swap = Arc::new(ArcSwap::from_pointee(initial_config.proxy.clone()));

        start_hot_reload(
            &config_path,
            &initial_config,
            rule_engine_swap.clone(),
            proxy_swap.clone(),
        );
        tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

        // 1. Modify external body_file
        std::fs::write(&body_file, r#"{"v":2}"#).unwrap();
        let mut body_updated = false;
        for _ in 0..30 {
            if let Ok(resp) = rule_engine_swap
                .load()
                .execute(
                    "POST",
                    "/ext",
                    "",
                    &std::collections::HashMap::new(),
                    Some(r#"{"id":1}"#),
                    "127.0.0.1",
                )
                .await
            {
                if resp.raw_body.as_deref() == Some(br#"{"v":2}"#.as_slice()) {
                    body_updated = true;
                    break;
                }
            }
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }
        assert!(
            body_updated,
            "Expected hot reload on external body_file change"
        );

        // 2. Modify external schema_file (require "code" string instead of "id" integer)
        std::fs::write(
            &schema_file,
            r#"{"type":"object","properties":{"code":{"type":"string"}},"required":["code"]}"#,
        )
        .unwrap();
        let mut schema_updated = false;
        for _ in 0..30 {
            let old_ok = rule_engine_swap
                .load()
                .execute(
                    "POST",
                    "/ext",
                    "",
                    &std::collections::HashMap::new(),
                    Some(r#"{"id":1}"#),
                    "127.0.0.1",
                )
                .await
                .is_err();
            let new_ok = rule_engine_swap
                .load()
                .execute(
                    "POST",
                    "/ext",
                    "",
                    &std::collections::HashMap::new(),
                    Some(r#"{"code":"abc"}"#),
                    "127.0.0.1",
                )
                .await
                .is_ok();
            if old_ok && new_ok {
                schema_updated = true;
                break;
            }
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }
        assert!(
            schema_updated,
            "Expected hot reload on external schema_file change"
        );

        // 3. Modify external openapi_specs file to add /spec-v2
        std::fs::write(
            &spec_file,
            "openapi: \"3.0.3\"\ninfo:\n  title: Spec\n  version: \"1.0\"\npaths:\n  /spec-v2:\n    get:\n      responses:\n        \"200\":\n          description: ok\n",
        )
        .unwrap();
        let mut spec_updated = false;
        for _ in 0..30 {
            if rule_engine_swap
                .load()
                .execute(
                    "GET",
                    "/spec-v2",
                    "",
                    &std::collections::HashMap::new(),
                    None,
                    "127.0.0.1",
                )
                .await
                .is_ok()
            {
                spec_updated = true;
                break;
            }
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }
        assert!(
            spec_updated,
            "Expected hot reload on external openapi_specs change"
        );

        // 4. Modify primary config to swap proxy target_url and add a new dynamic body_file directory
        let bodies_v2_dir = dir.path().join("bodies_v2");
        std::fs::create_dir_all(&bodies_v2_dir).unwrap();
        let body_v2 = bodies_v2_dir.join("new.json");
        std::fs::write(&body_v2, r#"{"dynamic":1}"#).unwrap();
        std::fs::write(
            &config_path,
            r#"
server:
  host: 127.0.0.1
  port: 8080
  workers: 1
telemetry:
  enabled: false
proxy:
  target_url: "http://127.0.0.1:19002"
  mode: all
endpoints:
  - name: "DynamicBody"
    method: GET
    path: "/dyn"
    responses:
      - status: 200
        body_file: "bodies_v2/new.json"
        default: true
"#,
        )
        .unwrap();

        let mut proxy_updated = false;
        for _ in 0..30 {
            if let Some(ref p) = **proxy_swap.load() {
                if p.target_url == "http://127.0.0.1:19002" {
                    proxy_updated = true;
                    break;
                }
            }
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }
        assert!(proxy_updated, "Expected hot reload to update proxy_swap");

        // 5. Modify the newly added bodies_v2/new.json to prove watched-file set refreshed dynamically
        std::fs::write(&body_v2, r#"{"dynamic":2}"#).unwrap();
        let mut dyn_updated = false;
        for _ in 0..30 {
            if let Ok(resp) = rule_engine_swap
                .load()
                .execute(
                    "GET",
                    "/dyn",
                    "",
                    &std::collections::HashMap::new(),
                    None,
                    "127.0.0.1",
                )
                .await
            {
                if resp.raw_body.as_deref() == Some(br#"{"dynamic":2}"#.as_slice()) {
                    dyn_updated = true;
                    break;
                }
            }
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }
        assert!(
            dyn_updated,
            "Expected dynamically added external body_file to trigger hot reload"
        );
    }

    #[test]
    fn test_parse_args_env_vars_and_cli_override() {
        static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = ENV_LOCK.lock().unwrap();

        let prev_cfg = std::env::var("MOLOCK_CONFIG_PATH").ok();
        let prev_hr = std::env::var("MOLOCK_ENABLE_HOT_RELOAD").ok();

        std::env::set_var("MOLOCK_CONFIG_PATH", "/etc/molock/custom.yaml");
        std::env::set_var("MOLOCK_ENABLE_HOT_RELOAD", "true");

        let from_env = Args::try_parse_with_env_from(["molock"]).unwrap();
        assert_eq!(from_env.config, PathBuf::from("/etc/molock/custom.yaml"));
        assert!(from_env.hot_reload);

        let cli_override =
            Args::try_parse_with_env_from(["molock", "--config", "/tmp/cli.yaml"]).unwrap();
        assert_eq!(cli_override.config, PathBuf::from("/tmp/cli.yaml"));
        assert!(cli_override.hot_reload);

        std::env::set_var("MOLOCK_ENABLE_HOT_RELOAD", "false");
        let cli_hr = Args::try_parse_with_env_from(["molock", "--hot-reload"]).unwrap();
        assert!(cli_hr.hot_reload);

        match prev_cfg {
            Some(v) => std::env::set_var("MOLOCK_CONFIG_PATH", v),
            None => std::env::remove_var("MOLOCK_CONFIG_PATH"),
        }
        match prev_hr {
            Some(v) => std::env::set_var("MOLOCK_ENABLE_HOT_RELOAD", v),
            None => std::env::remove_var("MOLOCK_ENABLE_HOT_RELOAD"),
        }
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

        let initial_config = Config::default();
        let rule_engine = Arc::new(RuleEngine::new(&[]));
        let rule_engine_swap = Arc::new(ArcSwap::from(rule_engine));
        let proxy_swap = Arc::new(ArcSwap::from_pointee(None));

        start_hot_reload(
            &config_path,
            &initial_config,
            rule_engine_swap.clone(),
            proxy_swap,
        );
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
