//! `beacongw-server` — Beacon Gateway headless daemon.
//!
//! Linux-first Phase 1 release. Binds the Streamable HTTP gateway on
//! `127.0.0.1:45818` by default, logs to journald (stdout), and exits
//! cleanly on SIGTERM / SIGINT. See `docs/manual/headless-cli-roadmap.md`
//! for the full plan.

use std::io::IsTerminal;
use std::process::ExitCode;

use beacongw_gateway::GatewayConfig;
use beacongw_runtime::{
    init_tracing, shutdown_gateway_runtime, wait_for_health, wait_for_shutdown, HealthCheckConfig,
    HealthStatus, KeyProviderPolicy, LogSink, RuntimeBuilder, TracingConfig,
};
use clap::Parser;
use tokio::time::Duration;
use tracing::error;
use tracing::{info, warn};
use tracing_appender::non_blocking::WorkerGuard;

mod args;
mod config;
mod control;
mod service;
mod web;
use args::{Args, Command, KeyProviderArg, ServiceCommand};

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() -> ExitCode {
    let args = Args::parse();
    beacongw_core::proxy::set_cli_overrides(args.proxy.clone(), args.no_proxy.clone());

    if let Err(e) = run(args).await {
        error!(error = %e, "[beacongw-server] exited with error");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

/// Flag combinations the daemon refuses to start with.
fn check_args(args: &Args) -> anyhow::Result<()> {
    if args.cloud_mode && args.auth_disabled {
        anyhow::bail!(
            "--auth-disabled is forbidden in --cloud-mode (BEACONGW_CLOUD_MODE=1): \
             cloud deployments must always enforce inbound authentication"
        );
    }
    if args.cloud_mode
        && matches!(
            &args.command,
            Some(Command::Service {
                command: ServiceCommand::Install
            })
        )
    {
        anyhow::bail!("`service install` is disabled in --cloud-mode (BEACONGW_CLOUD_MODE=1)");
    }
    let bind_ip = normalize_bind_host(&args.host)?;
    if args.auth_disabled && (args.public_base_url.is_some() || !bind_ip.is_loopback()) {
        anyhow::bail!(
            "--auth-disabled can't be combined with --public-base-url or a non-loopback --host: \
             anyone who reaches the gateway would get tool access without signing in{}",
            if std::env::var_os("INVOCATION_ID").is_some() {
                // Started by systemd: most likely a unit from an older version.
                ". Re-run `beacongw-server service install` to regenerate the unit"
            } else {
                ""
            }
        );
    }
    Ok(())
}

fn normalize_bind_host(raw: &str) -> anyhow::Result<std::net::IpAddr> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("localhost") {
        return Ok(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
    }
    let bare = trimmed
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(trimmed);
    bare.parse::<std::net::IpAddr>()
        .map_err(|_| anyhow::anyhow!("invalid --host IP address: {raw:?} (expected an IP like 127.0.0.1, 0.0.0.0, ::1, or ::)"))
}

fn local_connect_host(ip: std::net::IpAddr) -> String {
    match ip {
        std::net::IpAddr::V4(v4) if v4.is_unspecified() => "127.0.0.1".to_string(),
        std::net::IpAddr::V6(v6) if v6.is_unspecified() => "[::1]".to_string(),
        std::net::IpAddr::V6(v6) => format!("[{v6}]"),
        std::net::IpAddr::V4(v4) => v4.to_string(),
    }
}

async fn run(args: Args) -> anyhow::Result<()> {
    let _log_guard = init_logging(&args);
    check_args(&args)?;

    if matches!(
        &args.command,
        Some(Command::Service {
            command: ServiceCommand::Install
        })
    ) {
        return service::install(&args);
    }

    info!(
        version = env!("CARGO_PKG_VERSION"),
        "beacongw-server {} starting",
        beacongw_core::branding::DISPLAY_NAME,
    );

    beacongw_gateway::pool::transport::shell_env::use_process_path();
    let config = args
        .config
        .as_deref()
        .map(config::Config::load)
        .transpose()?;
    if args.disable_stdio
        || (args.cloud_mode
            && !std::env::var("BEACONGW_ALLOW_STDIO").ok().is_some_and(|v| {
                let s = v.trim();
                s == "1" || s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("yes")
            }))
    {
        beacongw_gateway::pool::transport::set_stdio_disabled(true);
    }

    if args.cloud_mode {
        info!(
            stdio_disabled = beacongw_gateway::pool::transport::is_stdio_disabled(),
            "running in cloud mode (file key provider, local service install disabled)"
        );
    }

    let key_provider = if args.cloud_mode {
        KeyProviderPolicy::File
    } else {
        map_key_policy(args.key_provider)
    };
    let mut runtime_builder = RuntimeBuilder::new()
        .with_data_dir(
            args.data_dir
                .clone()
                .unwrap_or_else(beacongw_runtime::default_data_dir),
        )
        .with_registry_url(if config.as_ref().is_some_and(|c| !c.registry) {
            String::new()
        } else {
            args.registry_url
                .clone()
                .unwrap_or_else(|| beacongw_runtime::DEFAULT_REGISTRY_URL.to_string())
        })
        .with_key_provider_policy(key_provider);
    if let Some(log_dir) = args.log_dir.clone() {
        runtime_builder = runtime_builder.with_log_dir(log_dir);
    }
    let runtime = runtime_builder.build().await.map_err(|e| {
        error!(error = %e, "[beacongw-server] runtime init failed");
        anyhow::anyhow!(e.to_string())
    })?;

    info!(
        data_dir = %runtime.data_dir.display(),
        keys_dir = %runtime.keys_dir.display(),
        logs_dir = %runtime.logs_dir.display(),
        "beacongw-server runtime ready"
    );

    let bind_ip = normalize_bind_host(&args.host)?;
    let bind_host = bind_ip.to_string();
    let probe_host = local_connect_host(bind_ip);
    let preferred_port = match args.port {
        Some(port) => port,
        None => runtime
            .gateway_port_service
            .load_persisted_port()
            .await
            .unwrap_or(beacongw_core::DEFAULT_GATEWAY_PORT),
    };
    let gw_config = GatewayConfig {
        host: bind_host.clone(),
        port: preferred_port,
        public_base_url: args.public_base_url.clone(),
        enable_cors: true,
    };

    let policy: beacongw_gateway::server::LivePolicy =
        std::sync::Arc::new(std::sync::RwLock::new(match &config {
            Some(cfg) => cfg.sync(&runtime).await?,
            None => Default::default(),
        }));
    if let Some(data) = runtime
        .repositories
        .app_settings
        .get("headless.limits")
        .await?
    {
        policy.write().expect("gateway policy").limits = serde_json::from_str(&data)?;
    }
    if let Some(data) = runtime
        .repositories
        .app_settings
        .get("headless.portals")
        .await?
    {
        let (portals, bindings) = serde_json::from_str(&data)?;
        let mut guard = policy.write().expect("policy");
        guard.portals = portals;
        guard.bindings = bindings;
    }
    if let Some(data) = runtime
        .repositories
        .app_settings
        .get("headless.gateway_settings")
        .await?
    {
        if let Ok(settings) = serde_json::from_str::<serde_json::Value>(&data) {
            let mut guard = policy.write().expect("policy");
            if let Ok(mode) = serde_json::from_value(settings["unified_mode"].clone()) {
                guard.unified_mode = mode;
            }
            if let Ok(eager) = serde_json::from_value(settings["unified_eager_tools"].clone()) {
                guard.unified_eager_tools = eager;
            }
            if let Some(secs) = settings.get("idle_timeout_secs") {
                guard.idle_timeout_secs = secs.as_u64();
            }
            let proxy = settings
                .get("proxy")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let no_proxy = settings
                .get("no_proxy")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            if proxy.is_some() || no_proxy.is_some() {
                beacongw_core::proxy::set_runtime_overrides(proxy, no_proxy);
            }
        }
    }
    if let Some(data) = runtime
        .repositories
        .app_settings
        .get("headless.connector_permissions")
        .await?
    {
        if let Ok(perms) = serde_json::from_str(&data) {
            policy.write().expect("policy").connector_permissions = perms;
        }
    }
    let server = runtime
        .build_gateway_server(gw_config.clone())
        .await?
        .with_policy(policy.clone());
    let broker = server.approval_broker();
    let gateway_state = server.state();
    // Capture the pool/feature/server-manager handles before `spawn` consumes
    // the server; the control socket drives the same live instances.
    let startup = server.startup_orchestrator();
    let control_pool_service = server.pool_service();
    let shutdown_pool_service = control_pool_service.clone();
    let control_feature_service = server.feature_service();
    let control_server_manager = server.server_manager();

    // Install the signal listener before publishing the HTTP listener. This
    // closes the startup window where systemd could observe `/health` and
    // send SIGTERM before `wait_for_shutdown` had subscribed to it.
    let shutdown_task = tokio::spawn(wait_for_shutdown());
    tokio::task::yield_now().await;

    // `--auth-disabled` applies to this run only. It is never persisted:
    // a one-off local test must not leave a later service start (possibly
    // behind --public-base-url) unauthenticated.
    if args.auth_disabled {
        warn!("[beacongw-server] inbound MCP auth is DISABLED for this run (--auth-disabled)");
        gateway_state.write().await.set_auth_disabled(true);
    }

    // Bridge gateway events into the shared EventBus. Phase 3 forwards
    // these to the control socket; the daemon itself does not need them.
    let _event_bridge =
        beacongw_runtime::spawn_event_bridge(runtime.event_bus.clone(), gateway_state.clone())
            .await;

    let mut handle = server.spawn();

    // Fail on our own bind result: a /health 200 alone could come from
    // another process (e.g. the desktop app) already owning this port.
    if let Err(e) = handle.wait_until_bound().await {
        error!(error = %e, "[beacongw-server] gateway failed to bind");
        shutdown_gateway_runtime(Some(handle), Some(shutdown_pool_service)).await;
        shutdown_task.abort();
        return Err(anyhow::anyhow!(
            "gateway failed to bind {bind_host}:{preferred_port}: {e} \
             (is the Beacon Gateway desktop app or another beacongw-server already using this port?)"
        ));
    }

    // Post-spawn /health probe. systemd-journal readers see "ready" as
    // soon as this returns Ok.
    let probe_url = format!("http://{}:{}/health", probe_host, preferred_port);
    let health_cfg = HealthCheckConfig::new(probe_url.clone(), Duration::from_secs(2));
    match wait_for_health(&health_cfg).await {
        HealthStatus::Ok {
            version,
            round_trip,
        } => {
            info!(
                url = %probe_url,
                version = version.as_deref().unwrap_or("unknown"),
                rtt_ms = round_trip.as_millis() as u64,
                "beacongw-server ready"
            );
        }
        HealthStatus::Unreachable {
            attempts,
            last_error,
        } => {
            error!(
                attempts,
                last_error, "[beacongw-server] /health did not return 200 within the probe window"
            );
            shutdown_gateway_runtime(Some(handle), Some(shutdown_pool_service)).await;
            shutdown_task.abort();
            return Err(anyhow::anyhow!("health probe failed"));
        }
        HealthStatus::InvalidUrl(e) => {
            warn!(error = %e, "[beacongw-server] invalid health probe URL");
        }
    }

    // Start the local control socket now that the gateway is confirmed up.
    // The CLI refuses to run without it, so a bind failure (e.g. another
    // daemon on the same data dir) is fatal rather than silent.
    let gateway_events = beacongw_core::EventSender::from_broadcast(
        gateway_state.read().await.domain_event_sender(),
    );
    let control_state = std::sync::Arc::new(control::ControlState {
        runtime: runtime.clone(),
        gateway_state: gateway_state.clone(),
        gateway_events,
        startup,
        pool_service: control_pool_service,
        feature_service: control_feature_service,
        server_manager: control_server_manager,
        pid: std::process::id(),
        version: env!("CARGO_PKG_VERSION"),
        gateway_origin: gw_config
            .public_base_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(|url| url.trim_end_matches('/').to_string())
            .unwrap_or_else(|| format!("http://{}:{}", probe_host, preferred_port)),
        port: preferred_port,
    });
    web::start(control_state.clone(), policy.clone(), broker).await?;
    {
        let idle_policy = policy.clone();
        let idle_pool = control_state.pool_service.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                let timeout = idle_policy
                    .read()
                    .ok()
                    .and_then(|p| p.idle_timeout_secs)
                    .filter(|&s| s > 0);
                if let Some(secs) = timeout {
                    let _ = idle_pool
                        .disconnect_idle(std::time::Duration::from_secs(secs))
                        .await;
                }
            }
        });
    }
    if let (Some(path), Some(initial)) = (args.config.clone(), config) {
        tokio::spawn(config::watch(path, initial, policy, control_state.clone()));
    }
    let control_server = match control::ControlServer::spawn(control_state).await {
        Ok(server) => server,
        Err(e) => {
            error!(error = %e, "[beacongw-server] control socket failed to start");
            shutdown_gateway_runtime(Some(handle), Some(shutdown_pool_service)).await;
            shutdown_task.abort();
            return Err(anyhow::anyhow!(e.to_string()));
        }
    };
    info!(
        path = %control_server.socket_path().display(),
        "beacongw-server control socket ready"
    );

    let reason = shutdown_task.await.unwrap_or("signal-handler-cancelled");
    info!(
        reason,
        "[beacongw-server] shutdown signal received, draining gateway"
    );

    drop(control_server);
    shutdown_gateway_runtime(Some(handle), Some(shutdown_pool_service)).await;

    info!("[beacongw-server] stopped cleanly");
    Ok(())
}

fn init_logging(args: &Args) -> Option<WorkerGuard> {
    let sink = match &args.log_dir {
        Some(dir) => LogSink::DailyRolling {
            dir: dir.clone(),
            prefix: beacongw_core::branding::LOG_PREFIX.to_string(),
        },
        None => LogSink::StdoutOnly,
    };
    let console_ansi = args.log_dir.is_none() && std::io::stdout().is_terminal();
    let cfg = TracingConfig {
        sink,
        filter: args.log_filter.clone(),
        console_ansi,
    };
    init_tracing(&cfg)
}

fn map_key_policy(arg: KeyProviderArg) -> KeyProviderPolicy {
    match arg {
        KeyProviderArg::Auto => KeyProviderPolicy::Auto,
        KeyProviderArg::Keychain => KeyProviderPolicy::Keychain,
        KeyProviderArg::File => KeyProviderPolicy::File,
    }
}

#[cfg(test)]
mod tests {
    use super::{check_args, local_connect_host, normalize_bind_host, Args};
    use clap::Parser;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    #[test]
    fn auth_cannot_be_disabled_behind_a_public_url_or_network_bind() {
        let args = Args::parse_from([
            "beacongw-server",
            "--auth-disabled",
            "--public-base-url",
            "https://mcp.example.com",
        ]);
        assert!(check_args(&args).is_err());

        let args = Args::parse_from(["beacongw-server", "--auth-disabled", "--host", "0.0.0.0"]);
        assert!(check_args(&args).is_err());

        let args = Args::parse_from([
            "beacongw-server",
            "--auth-disabled",
            "--host",
            "192.168.1.10",
        ]);
        assert!(check_args(&args).is_err());

        assert!(check_args(&Args::parse_from(["beacongw-server", "--auth-disabled"])).is_ok());
        assert!(check_args(&Args::parse_from(["beacongw-server", "--host", "0.0.0.0"])).is_ok());
        assert!(check_args(&Args::parse_from([
            "beacongw-server",
            "--public-base-url",
            "https://mcp.example.com"
        ]))
        .is_ok());
    }

    #[test]
    fn cloud_mode_rejects_auth_disabled_and_service_install() {
        assert!(check_args(&Args::parse_from([
            "beacongw-server",
            "--cloud-mode",
            "--auth-disabled"
        ]))
        .is_err());

        assert!(check_args(&Args::parse_from([
            "beacongw-server",
            "--cloud-mode",
            "service",
            "install"
        ]))
        .is_err());

        assert!(check_args(&Args::parse_from([
            "beacongw-server",
            "--cloud-mode",
            "--host",
            "0.0.0.0"
        ]))
        .is_ok());
    }

    #[test]
    fn bind_host_normalization_and_probe_host() {
        assert_eq!(
            normalize_bind_host("localhost").unwrap(),
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        );
        assert_eq!(
            normalize_bind_host("0.0.0.0").unwrap(),
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        );
        assert_eq!(
            normalize_bind_host("[::1]").unwrap(),
            IpAddr::V6(Ipv6Addr::LOCALHOST)
        );
        assert!(normalize_bind_host("not-an-ip").is_err());

        assert_eq!(
            local_connect_host(IpAddr::V4(Ipv4Addr::UNSPECIFIED)),
            "127.0.0.1"
        );
        assert_eq!(
            local_connect_host(IpAddr::V6(Ipv6Addr::UNSPECIFIED)),
            "[::1]"
        );
        assert_eq!(
            local_connect_host(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50))),
            "192.168.1.50"
        );
    }
}
