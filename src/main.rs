// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use anyhow::Context;
use arc_swap::ArcSwap;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use molock::config::{
    config_json_schema_pretty, Config, ConfigLoader, OpenApiImporter, ProxyConfig, ProxyMode,
};
use molock::rules::{DynamicStubStore, RouteSummary, RuleEngine};
use molock::server::app::{run_servers_with_swaps_and_stubs, serve_until_shutdown};
use molock::server::proxy::TrafficRecorder;
use molock::telemetry::{init_telemetry, shutdown_telemetry};
use molock::utils::shutdown_signal;
use serde::Serialize;
#[cfg(feature = "hot-reload")]
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tracing::info;

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
enum ValidateFormat {
    Text,
    Json,
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
enum RoutesFormat {
    Table,
    Json,
}

#[derive(Debug)]
struct ValidationFailed;

impl std::fmt::Display for ValidationFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("configuration validation failed")
    }
}

impl std::error::Error for ValidationFailed {}

#[derive(Debug, Serialize)]
struct RoutesReport {
    config_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    global_proxy_mode: Option<ProxyMode>,
    routes: Vec<RouteSummary>,
}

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
    /// Validate a Molock YAML configuration and compile rules offline without binding sockets.
    Validate {
        /// Path to the Molock YAML configuration file (defaults to top-level --config).
        #[arg(short, long)]
        config: Option<PathBuf>,

        /// Output format for validation results.
        #[arg(long, value_enum, default_value_t = ValidateFormat::Text)]
        format: ValidateFormat,
    },
    /// Inspect compiled routes in effective RuleMatcher precedence order.
    Routes {
        /// Path to the Molock YAML configuration file (defaults to top-level --config).
        #[arg(short, long)]
        config: Option<PathBuf>,

        /// Output format for the compiled routing table.
        #[arg(long, value_enum, default_value_t = RoutesFormat::Table)]
        format: RoutesFormat,
    },
    /// Export the Draft 2020-12 JSON Schema for Molock YAML configuration files.
    Schema {
        /// Optional output path for the generated JSON Schema (writes to stdout if omitted).
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Run the native Model Context Protocol (MCP) JSON-RPC 2.0 server over stdio.
    Mcp {
        /// Optional base URL of a running Molock Admin API (e.g. http://127.0.0.1:8080/__molock or http://127.0.0.1:9091) to enable live runtime tools.
        #[arg(long)]
        admin_url: Option<String>,
    },
    /// Probe a running Molock server health endpoint and exit 0 if healthy.
    Healthcheck {
        /// Health endpoint URL to probe (must use http:// or https://).
        #[arg(long, default_value = "http://127.0.0.1:8080/__molock/health")]
        url: String,

        /// Request timeout in milliseconds.
        #[arg(long, default_value_t = 2000)]
        timeout_ms: u64,
    },
    /// Initialize Molock workspace assets (such as the embedded Apache-2.0 Agent Pack).
    Init {
        /// Install the embedded Molock Agent Pack (4 skills, specialist subagent, and MCP configs).
        #[arg(long, default_value_t = false)]
        agents: bool,

        /// Overwrite existing Molock skill/agent files and replace an existing 'molock' MCP server entry.
        #[arg(long, default_value_t = false)]
        force: bool,

        /// Optional Molock Admin API base URL to embed in the installed 'molock' MCP server args.
        #[arg(long)]
        admin_url: Option<String>,

        /// Target workspace directory (defaults to the current working directory).
        #[arg(short, long)]
        dir: Option<PathBuf>,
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

    /// Optional deterministic PRNG seed for reproducible probabilistic responses, delay ranges, and random templates.
    #[arg(long)]
    seed: Option<u64>,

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
    if let Err(err) = run(args).await {
        if err.is::<ValidationFailed>() {
            std::process::exit(1);
        }
        return Err(err);
    }
    Ok(())
}

fn execute_validate(
    config_path: &Path,
    format: ValidateFormat,
    out: &mut dyn Write,
    err_out: &mut dyn Write,
) -> anyhow::Result<bool> {
    let report = ConfigLoader::validate_file(config_path);
    match format {
        ValidateFormat::Json => {
            let json = serde_json::to_string_pretty(&report)?;
            writeln!(out, "{json}")?;
        }
        ValidateFormat::Text => {
            if report.valid {
                if report.openapi_spec_count > 0 {
                    writeln!(
                        out,
                        "Config valid: {} ({} endpoint(s), {} OpenAPI spec(s))",
                        report.config_path, report.endpoint_count, report.openapi_spec_count
                    )?;
                } else {
                    writeln!(
                        out,
                        "Config valid: {} ({} endpoint(s))",
                        report.config_path, report.endpoint_count
                    )?;
                }
            } else {
                writeln!(err_out, "Config invalid: {}", report.config_path)?;
                for diag in &report.errors {
                    writeln!(err_out, "  - [{}] {}", diag.stage, diag.message)?;
                }
            }
        }
    }
    Ok(report.valid)
}

fn format_route_constraints(route: &RouteSummary) -> String {
    let mut parts = Vec::new();
    if route.path_regex.is_some() {
        parts.push("path_regex".to_string());
    }
    if !route.header_constraints.is_empty() {
        parts.push(format!("headers({})", route.header_constraints.join(",")));
    }
    if !route.query_constraints.is_empty() {
        parts.push(format!("query({})", route.query_constraints.join(",")));
    }
    if route.has_schema {
        parts.push("schema".to_string());
    }
    if parts.is_empty() {
        "-".to_string()
    } else {
        parts.join(" ")
    }
}

fn format_proxy_mode(mode: Option<ProxyMode>) -> &'static str {
    match mode {
        Some(ProxyMode::Missing) => "missing",
        Some(ProxyMode::All) => "all",
        None => "-",
    }
}

fn execute_routes(
    config_path: &Path,
    format: RoutesFormat,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    let config = ConfigLoader::from_file(config_path)
        .with_context(|| format!("Failed to load config from {}", config_path.display()))?;
    let engine = RuleEngine::try_new(&config.endpoints)?;
    let routes = engine.route_summaries();
    let global_proxy_mode = config.proxy.as_ref().map(|p| p.mode);

    match format {
        RoutesFormat::Json => {
            let report = RoutesReport {
                config_path: config_path.display().to_string(),
                global_proxy_mode,
                routes,
            };
            let json = serde_json::to_string_pretty(&report)?;
            writeln!(out, "{json}")?;
        }
        RoutesFormat::Table => {
            if routes.is_empty() {
                writeln!(out, "No routes configured in {}", config_path.display())?;
                if let Some(mode) = global_proxy_mode {
                    writeln!(out, "Global proxy mode: {}", format_proxy_mode(Some(mode)))?;
                }
                return Ok(());
            }

            let headers = [
                "#",
                "METHOD",
                "PATH",
                "NAME",
                "CONSTRAINTS",
                "STATEFUL",
                "PROXY",
                "RESPONSES",
            ];
            let rows: Vec<[String; 8]> = routes
                .iter()
                .map(|r| {
                    [
                        r.precedence.to_string(),
                        r.method.clone(),
                        r.path.clone(),
                        r.name.clone(),
                        format_route_constraints(r),
                        if r.stateful { "yes" } else { "no" }.to_string(),
                        format_proxy_mode(r.proxy_mode).to_string(),
                        r.response_count.to_string(),
                    ]
                })
                .collect();

            let mut widths: [usize; 8] = headers.map(str::len);
            for row in &rows {
                for (i, cell) in row.iter().enumerate() {
                    widths[i] = widths[i].max(cell.len());
                }
            }

            writeln!(
                out,
                "{:<w0$}  {:<w1$}  {:<w2$}  {:<w3$}  {:<w4$}  {:<w5$}  {:<w6$}  {}",
                headers[0],
                headers[1],
                headers[2],
                headers[3],
                headers[4],
                headers[5],
                headers[6],
                headers[7],
                w0 = widths[0],
                w1 = widths[1],
                w2 = widths[2],
                w3 = widths[3],
                w4 = widths[4],
                w5 = widths[5],
                w6 = widths[6],
            )?;
            for row in &rows {
                writeln!(
                    out,
                    "{:<w0$}  {:<w1$}  {:<w2$}  {:<w3$}  {:<w4$}  {:<w5$}  {:<w6$}  {}",
                    row[0],
                    row[1],
                    row[2],
                    row[3],
                    row[4],
                    row[5],
                    row[6],
                    row[7],
                    w0 = widths[0],
                    w1 = widths[1],
                    w2 = widths[2],
                    w3 = widths[3],
                    w4 = widths[4],
                    w5 = widths[5],
                    w6 = widths[6],
                )?;
            }
            if let Some(mode) = global_proxy_mode {
                writeln!(out, "Global proxy mode: {}", format_proxy_mode(Some(mode)))?;
            }
        }
    }

    Ok(())
}

fn execute_schema(output: Option<&Path>, out: &mut dyn Write) -> anyhow::Result<()> {
    let schema = config_json_schema_pretty()?;
    if let Some(path) = output {
        std::fs::write(path, format!("{schema}\n"))
            .with_context(|| format!("Failed to write JSON Schema to {}", path.display()))?;
        writeln!(out, "Wrote Molock config JSON Schema to {}", path.display())?;
    } else {
        writeln!(out, "{schema}")?;
    }
    Ok(())
}

fn execute_init_agents(
    dir: Option<&Path>,
    force: bool,
    admin_url: Option<String>,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    let target_dir = match dir {
        Some(path) => path.to_path_buf(),
        None => std::env::current_dir().context("Failed to determine current directory")?,
    };
    let report = molock::mcp::agent_pack::install_agent_pack(
        &target_dir,
        &molock::mcp::agent_pack::InstallOptions { force, admin_url },
    )?;
    for status in &report.files {
        writeln!(out, "{}: {}", status.action.label(), status.path)?;
    }
    writeln!(
        out,
        "Installed Molock Agent Pack in {} ({} file(s) processed)",
        report.target_dir.display(),
        report.files.len()
    )?;
    Ok(())
}

async fn execute_healthcheck(url: &str, timeout_ms: u64) -> anyhow::Result<()> {
    anyhow::ensure!(
        timeout_ms > 0,
        "healthcheck timeout_ms must be greater than 0"
    );
    let parsed =
        url::Url::parse(url).with_context(|| format!("Invalid healthcheck URL '{url}'"))?;
    anyhow::ensure!(
        matches!(parsed.scheme(), "http" | "https"),
        "Healthcheck URL scheme must be http or https (got '{}')",
        parsed.scheme()
    );

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(timeout_ms))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .context("Failed to build healthcheck HTTP client")?;
    let resp = client
        .get(parsed)
        .send()
        .await
        .with_context(|| format!("Healthcheck request failed for {url}"))?;
    if !resp.status().is_success() {
        anyhow::bail!(
            "Healthcheck failed: HTTP {} from {}",
            resp.status().as_u16(),
            url
        );
    }
    Ok(())
}

async fn run(args: Args) -> anyhow::Result<()> {
    run_with_shutdown(args, shutdown_signal()).await
}

async fn run_with_shutdown<F>(args: Args, shutdown: F) -> anyhow::Result<()>
where
    F: std::future::Future<Output = ()>,
{
    match args.command {
        Some(Commands::Import { openapi, output }) => {
            let cfg =
                OpenApiImporter::import_to_yaml_file(&openapi, &output).with_context(|| {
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
        Some(Commands::Validate { config, format }) => {
            let config_path = config.unwrap_or(args.config);
            let mut stdout = std::io::stdout().lock();
            let mut stderr = std::io::stderr().lock();
            let valid = execute_validate(&config_path, format, &mut stdout, &mut stderr)?;
            if !valid {
                return Err(ValidationFailed.into());
            }
            return Ok(());
        }
        Some(Commands::Routes { config, format }) => {
            let config_path = config.unwrap_or(args.config);
            let mut stdout = std::io::stdout().lock();
            execute_routes(&config_path, format, &mut stdout)?;
            return Ok(());
        }
        Some(Commands::Schema { output }) => {
            let mut stdout = std::io::stdout().lock();
            execute_schema(output.as_deref(), &mut stdout)?;
            return Ok(());
        }
        Some(Commands::Mcp { admin_url }) => {
            let effective_admin_url = admin_url.or_else(|| {
                std::env::var("MOLOCK_ADMIN_URL")
                    .ok()
                    .filter(|val| !val.trim().is_empty())
            });
            let server = molock::mcp::McpServer::stdio(effective_admin_url.as_deref())?;
            molock::mcp::stdio::run_stdio(server).await?;
            return Ok(());
        }
        Some(Commands::Healthcheck { url, timeout_ms }) => {
            execute_healthcheck(&url, timeout_ms).await?;
            return Ok(());
        }
        Some(Commands::Init {
            agents,
            force,
            admin_url,
            dir,
        }) => {
            if !agents {
                anyhow::bail!(
                    "Nothing to initialize; pass '--agents' to install the Molock Agent Pack (e.g. 'molock init --agents')"
                );
            }
            let mut stdout = std::io::stdout().lock();
            execute_init_agents(dir.as_deref(), force, admin_url, &mut stdout)?;
            return Ok(());
        }
        None => {}
    }

    let config = ConfigLoader::from_file(&args.config)
        .with_context(|| format!("Failed to load config from {}", args.config.display()))?;

    init_telemetry(&config.telemetry).await?;

    if let Some(seed) = args.seed {
        info!(seed, "Deterministic chaos seed enabled");
    }
    let rule_engine = Arc::new(RuleEngine::try_new_with_seed(&config.endpoints, args.seed)?);
    let rule_engine_swap = Arc::new(ArcSwap::from(rule_engine.clone()));
    let proxy_swap = Arc::new(ArcSwap::from_pointee(config.proxy.clone()));
    let stub_store = Arc::new(DynamicStubStore::new(config.endpoints.clone()));

    if args.hot_reload {
        start_hot_reload(
            &args.config,
            &config,
            rule_engine_swap.clone(),
            proxy_swap.clone(),
            stub_store.clone(),
        );
    }

    let recorder = args
        .record
        .as_deref()
        .map(TrafficRecorder::new)
        .transpose()?
        .map(Arc::new);

    let servers = run_servers_with_swaps_and_stubs(
        config,
        rule_engine_swap,
        proxy_swap,
        stub_store,
        recorder,
    )
    .await?;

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
struct HotReloadTargets {
    files: HashSet<PathBuf>,
    dirs: HashSet<PathBuf>,
}

#[cfg(feature = "hot-reload")]
fn start_hot_reload(
    config_path: &Path,
    initial_config: &Config,
    rule_engine_swap: Arc<ArcSwap<RuleEngine>>,
    proxy_swap: Arc<ArcSwap<Option<ProxyConfig>>>,
    stub_store: Arc<DynamicStubStore>,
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

    let watched_files = collect_watched_files(config_path, initial_config);
    let watched_dirs = collect_watch_dirs(&watched_files);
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
            run_hot_reload_loop_with_watcher(
                Some(&mut watcher),
                &rx,
                &config_path,
                &rule_engine_swap,
                Some(&proxy_swap),
                Some(&stub_store),
                HotReloadTargets {
                    files: watched_files,
                    dirs: watched_dirs,
                },
            );
        })
    {
        tracing::error!("Failed to spawn hot-reload thread: {e}");
    }
}

#[cfg(feature = "hot-reload")]
fn run_hot_reload_loop_with_watcher<W: notify::Watcher>(
    mut watcher: Option<&mut W>,
    rx: &std::sync::mpsc::Receiver<notify::Result<notify::Event>>,
    config_path: &Path,
    rule_engine_swap: &ArcSwap<RuleEngine>,
    proxy_swap: Option<&ArcSwap<Option<ProxyConfig>>>,
    stub_store: Option<&DynamicStubStore>,
    mut watched: HotReloadTargets,
) {
    use notify::RecursiveMode;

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
            .any(|p| watched.files.contains(&canonicalize_path(p)));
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
        match molock::rules::reload_rules_and_proxy_from_file_with_stubs(
            config_path,
            rule_engine_swap,
            proxy_swap,
            stub_store,
        ) {
            Ok(new_config) => {
                let new_files = collect_watched_files(config_path, &new_config);
                let new_dirs = collect_watch_dirs(&new_files);
                if let Some(ref mut w) = watcher {
                    for dir in new_dirs.difference(&watched.dirs) {
                        if let Err(e) = w.watch(dir, RecursiveMode::NonRecursive) {
                            tracing::warn!("Failed to watch {} for hot-reload: {e}", dir.display());
                        }
                    }
                    for dir in watched.dirs.difference(&new_dirs) {
                        let _ = w.unwatch(dir);
                    }
                }
                watched.files = new_files;
                watched.dirs = new_dirs;
                info!("Configuration reloaded successfully");
            }
            Err(e) => tracing::error!("Failed to reload configuration: {e}"),
        }
    }
}

#[cfg(all(test, feature = "hot-reload"))]
fn run_hot_reload_loop(
    rx: &std::sync::mpsc::Receiver<notify::Result<notify::Event>>,
    config_path: &Path,
    rule_engine_swap: &ArcSwap<RuleEngine>,
) {
    let mut watched_files = HashSet::new();
    watched_files.insert(canonicalize_path(config_path));
    let watched_dirs = collect_watch_dirs(&watched_files);
    run_hot_reload_loop_with_watcher::<notify::RecommendedWatcher>(
        None,
        rx,
        config_path,
        rule_engine_swap,
        None,
        None,
        HotReloadTargets {
            files: watched_files,
            dirs: watched_dirs,
        },
    );
}

#[cfg(not(feature = "hot-reload"))]
fn start_hot_reload(
    _config_path: &Path,
    _initial_config: &Config,
    _rule_engine_swap: Arc<ArcSwap<RuleEngine>>,
    _proxy_swap: Arc<ArcSwap<Option<ProxyConfig>>>,
    _stub_store: Arc<DynamicStubStore>,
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
            seed: None,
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
            seed: None,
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
            seed: None,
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
            seed: None,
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
        let stub_store = Arc::new(DynamicStubStore::new(initial_config.endpoints.clone()));

        start_hot_reload(
            &config_path,
            &initial_config,
            rule_engine_swap.clone(),
            proxy_swap,
            stub_store,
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
        let stub_store = Arc::new(DynamicStubStore::new(initial_config.endpoints.clone()));

        start_hot_reload(
            &config_path,
            &initial_config,
            rule_engine_swap.clone(),
            proxy_swap.clone(),
            stub_store,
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
        let stub_store = Arc::new(DynamicStubStore::new(initial_config.endpoints.clone()));

        start_hot_reload(
            &config_path,
            &initial_config,
            rule_engine_swap.clone(),
            proxy_swap,
            stub_store,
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

    #[test]
    fn test_cli_diagnostics_subcommands_parsing_and_execution() {
        // Subcommand --config and top-level --config both parse cleanly
        let v_sub = Args::try_parse_with_env_from([
            "molock", "validate", "--config", "a.yaml", "--format", "json",
        ])
        .unwrap();
        match v_sub.command {
            Some(Commands::Validate { config, format }) => {
                assert_eq!(config, Some(PathBuf::from("a.yaml")));
                assert_eq!(format, ValidateFormat::Json);
            }
            _ => panic!("expected Validate subcommand"),
        }

        let r_top = Args::try_parse_with_env_from([
            "molock", "--config", "b.yaml", "routes", "--format", "json",
        ])
        .unwrap();
        assert_eq!(r_top.config, PathBuf::from("b.yaml"));
        match r_top.command {
            Some(Commands::Routes { config, format }) => {
                assert_eq!(config, None);
                assert_eq!(format, RoutesFormat::Json);
            }
            _ => panic!("expected Routes subcommand"),
        }

        let s_cmd =
            Args::try_parse_with_env_from(["molock", "schema", "--output", "schema.json"]).unwrap();
        match s_cmd.command {
            Some(Commands::Schema { output }) => {
                assert_eq!(output, Some(PathBuf::from("schema.json")));
            }
            _ => panic!("expected Schema subcommand"),
        }

        // Valid config in text & JSON formats
        let mut out = Vec::new();
        let mut err = Vec::new();
        let valid = execute_validate(
            Path::new("config/molock-config.yaml"),
            ValidateFormat::Text,
            &mut out,
            &mut err,
        )
        .unwrap();
        assert!(valid);
        assert!(String::from_utf8(out).unwrap().contains("Config valid:"));
        assert!(err.is_empty());

        let dir = tempdir().unwrap();
        let bad_cfg = dir.path().join("bad.yaml");
        std::fs::write(
            &bad_cfg,
            "endpoints:\n  - name: Bad\n    method: GET\n    path: /bad\n    responses:\n      - status: 999\n",
        )
        .unwrap();

        let mut out = Vec::new();
        let mut err = Vec::new();
        let valid = execute_validate(&bad_cfg, ValidateFormat::Text, &mut out, &mut err).unwrap();
        assert!(!valid);
        assert!(out.is_empty());
        assert!(String::from_utf8(err).unwrap().contains("[load]"));

        let mut out = Vec::new();
        let mut err = Vec::new();
        let valid = execute_validate(&bad_cfg, ValidateFormat::Json, &mut out, &mut err).unwrap();
        assert!(!valid);
        assert!(err.is_empty());
        let json_val: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(json_val["valid"], false);
        assert!(!json_val["errors"].as_array().unwrap().is_empty());

        // Routes table (empty + global proxy) and JSON
        let empty_cfg = dir.path().join("empty.yaml");
        std::fs::write(
            &empty_cfg,
            "proxy:\n  target_url: \"http://127.0.0.1:9000\"\n  mode: missing\nendpoints: []\n",
        )
        .unwrap();
        let mut out = Vec::new();
        execute_routes(&empty_cfg, RoutesFormat::Table, &mut out).unwrap();
        let empty_table = String::from_utf8(out).unwrap();
        assert!(empty_table.contains("No routes configured"));
        assert!(empty_table.contains("Global proxy mode: missing"));

        let multi_cfg = dir.path().join("multi.yaml");
        std::fs::write(
            &multi_cfg,
            r#"
endpoints:
  - name: CatchAll
    method: GET
    path: "/*"
    responses:
      - status: 404
  - name: UserById
    method: GET
    path: "/users/:id"
    stateful: true
    headers_regex:
      accept: "json"
    query_regex:
      verbose: "true"
    schema:
      type: object
    proxy:
      target_url: "http://127.0.0.1:9000"
      mode: all
    responses:
      - status: 200
  - name: UserMe
    method: GET
    path: "/users/me"
    responses:
      - status: 200
"#,
        )
        .unwrap();

        let mut out = Vec::new();
        execute_routes(&multi_cfg, RoutesFormat::Table, &mut out).unwrap();
        let table = String::from_utf8(out).unwrap();
        let pos_me = table.find("UserMe").unwrap();
        let pos_id = table.find("UserById").unwrap();
        let pos_all = table.find("CatchAll").unwrap();
        assert!(pos_me < pos_id && pos_id < pos_all);
        assert!(table.contains("headers(accept)"));
        assert!(table.contains("query(verbose)"));
        assert!(table.contains("schema"));
        assert!(table.contains("yes"));
        assert!(table.contains("all"));

        // Schema stdout & file write
        let mut out = Vec::new();
        execute_schema(None, &mut out).unwrap();
        let stdout_schema: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(stdout_schema["title"], "Molock Configuration");

        let schema_path = dir.path().join("molock-config.schema.json");
        let mut out = Vec::new();
        execute_schema(Some(&schema_path), &mut out).unwrap();
        assert!(String::from_utf8(out)
            .unwrap()
            .contains("Wrote Molock config JSON Schema"));
        let disk_schema: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&schema_path).unwrap()).unwrap();
        assert_eq!(disk_schema, stdout_schema);

        let seeded = Args::try_parse_with_env_from(["molock", "--seed", "42"]).unwrap();
        assert_eq!(seeded.seed, Some(42));
        let unseeded = Args::try_parse_with_env_from(["molock"]).unwrap();
        assert_eq!(unseeded.seed, None);

        let mcp_offline = Args::try_parse_with_env_from(["molock", "mcp"]).unwrap();
        assert!(matches!(
            mcp_offline.command,
            Some(Commands::Mcp { admin_url: None })
        ));

        let mcp_live = Args::try_parse_with_env_from([
            "molock",
            "mcp",
            "--admin-url",
            "http://127.0.0.1:8080/__molock",
        ])
        .unwrap();
        match mcp_live.command {
            Some(Commands::Mcp { admin_url }) => {
                assert_eq!(admin_url.as_deref(), Some("http://127.0.0.1:8080/__molock"));
            }
            _ => panic!("expected Mcp subcommand"),
        }

        let init_basic = Args::try_parse_with_env_from(["molock", "init", "--agents"]).unwrap();
        assert!(matches!(
            init_basic.command,
            Some(Commands::Init {
                agents: true,
                force: false,
                admin_url: None,
                dir: None,
            })
        ));

        let init_full = Args::try_parse_with_env_from([
            "molock",
            "init",
            "--agents",
            "--force",
            "--admin-url",
            "http://127.0.0.1:9091",
            "--dir",
            "/tmp/ws",
        ])
        .unwrap();
        match init_full.command {
            Some(Commands::Init {
                agents,
                force,
                admin_url,
                dir,
            }) => {
                assert!(agents);
                assert!(force);
                assert_eq!(admin_url.as_deref(), Some("http://127.0.0.1:9091"));
                assert_eq!(dir, Some(PathBuf::from("/tmp/ws")));
            }
            _ => panic!("expected Init subcommand"),
        }

        let hc_default = Args::try_parse_with_env_from(["molock", "healthcheck"]).unwrap();
        match hc_default.command {
            Some(Commands::Healthcheck { url, timeout_ms }) => {
                assert_eq!(url, "http://127.0.0.1:8080/__molock/health");
                assert_eq!(timeout_ms, 2000);
            }
            _ => panic!("expected Healthcheck subcommand"),
        }

        let hc_custom = Args::try_parse_with_env_from([
            "molock",
            "healthcheck",
            "--url",
            "https://127.0.0.1:9090/health",
            "--timeout-ms",
            "750",
        ])
        .unwrap();
        match hc_custom.command {
            Some(Commands::Healthcheck { url, timeout_ms }) => {
                assert_eq!(url, "https://127.0.0.1:9090/health");
                assert_eq!(timeout_ms, 750);
            }
            _ => panic!("expected Healthcheck subcommand"),
        }
    }

    #[tokio::test]
    async fn test_execute_healthcheck_validation() {
        let zero_err = execute_healthcheck("http://127.0.0.1:8080/__molock/health", 0)
            .await
            .unwrap_err();
        assert!(zero_err.to_string().contains("greater than 0"));

        let scheme_err = execute_healthcheck("file:///etc/passwd", 1000)
            .await
            .unwrap_err();
        assert!(
            scheme_err.to_string().contains("http") && scheme_err.to_string().contains("https")
        );

        let url_err = execute_healthcheck("not a url", 1000).await.unwrap_err();
        assert!(url_err.to_string().contains("Invalid healthcheck URL"));
    }
}
