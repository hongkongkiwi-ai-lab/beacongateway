//! CLI args for `beacongw-server`. Subcommands land in Phase 3; this is the
//! minimal `serve`-style invocation.
//!
//! Every flag matches the roadmap's "CLI contract (MVP)" with the
//! exception of `serve` itself being implicit (today the binary IS the
//! serve command).

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

#[derive(Debug, Clone, Parser)]
#[command(
    name = "beacongw-server",
    about = "Beacon Gateway headless daemon — long-running Streamable HTTP gateway",
    version
)]
pub struct Args {
    #[command(subcommand)]
    pub command: Option<Command>,

    /// Persistent data directory. Overrides `$XDG_STATE_HOME/beacongw`.
    #[arg(long, env = "BEACONGW_DATA_DIR", value_name = "PATH", global = true)]
    pub data_dir: Option<PathBuf>,

    /// IP address the gateway binds to. Defaults to `127.0.0.1` (loopback only).
    /// Set to `0.0.0.0`, `::`, or a specific LAN IP when exposing the gateway
    /// to a container network, LAN, or reverse proxy.
    #[arg(
        long,
        env = "BEACONGW_HOST",
        default_value = "127.0.0.1",
        value_name = "IP",
        global = true
    )]
    pub host: String,

    /// Port the gateway binds to. Defaults to the gateway's built-in
    /// default (45818). The desktop already persists overrides here; the
    /// daemon will load any persisted override on first start.
    #[arg(long, env = "BEACONGW_PORT", global = true)]
    pub port: Option<u16>,

    /// Manage default-space servers and HTTP paths from TOML.
    #[arg(long, env = "BEACONGW_CONFIG", global = true)]
    pub config: Option<PathBuf>,

    /// Registry API URL used by `ServerDiscoveryService`. Overrides
    /// `BEACONGW_REGISTRY_URL`. Defaults to `https://api.beacongateway.dev`.
    #[arg(long, env = "BEACONGW_REGISTRY_URL", value_name = "URL", global = true)]
    pub registry_url: Option<String>,

    /// Master-key provider policy. `auto` matches the desktop default
    /// (DPAPI / OS keychain with file fallback). `keychain` fails clearly
    /// when no Secret Service is available. `file` always uses
    /// `<data_dir>/keys/master.key` (0600).
    #[arg(long, env = "BEACONGW_KEY_PROVIDER", value_enum, default_value_t = KeyProviderArg::Auto, global = true)]
    pub key_provider: KeyProviderArg,

    /// Optional override for the server-log directory. When unset, logs
    /// go to stdout/stderr (the systemd-journal default). Setting this
    /// switches the daemon to daily-rotated files in the given directory.
    #[arg(long, value_name = "PATH", global = true)]
    pub log_dir: Option<PathBuf>,

    /// `RUST_LOG`-style tracing filter, e.g.
    /// `info,beacongw_gateway=debug` while troubleshooting. Defaults to `info`:
    /// debug output includes request details that don't belong in a
    /// long-lived log.
    #[arg(long, env = "RUST_LOG", default_value = "info", global = true)]
    pub log_filter: String,

    /// Public base URL advertised in OAuth / MCP metadata (e.g.
    /// `https://mcp.example.com` when fronted by a Cloudflare Tunnel).
    /// Defaults to `http://localhost:<port>` when unset.
    #[arg(
        long,
        env = "BEACONGW_PUBLIC_BASE_URL",
        value_name = "URL",
        global = true
    )]
    pub public_base_url: Option<String>,

    /// Disable inbound MCP auth for this run only (loopback convenience).
    /// Not persisted: every start without the flag enforces auth.
    #[arg(long, global = true)]
    pub auth_disabled: bool,

    /// Cloud / Cloudflare deployment mode: forces file key provider (no OS
    /// keychain), refuses --auth-disabled and local `service install`, and
    /// disables local stdio MCP child processes unless BEACONGW_ALLOW_STDIO=1.
    #[arg(
        long,
        env = "BEACONGW_CLOUD_MODE",
        global = true,
        default_value_t = false
    )]
    pub cloud_mode: bool,

    /// Disallow spawning local stdio MCP child processes (remote HTTP/SSE only).
    #[arg(
        long,
        env = "BEACONGW_DISABLE_STDIO",
        global = true,
        default_value_t = false
    )]
    pub disable_stdio: bool,

    /// Route outbound HTTP/HTTPS/SOCKS requests through this proxy URL
    /// (overrides MCP_PROXY, HTTP_PROXY, HTTPS_PROXY, ALL_PROXY, SOCKS_PROXY).
    #[arg(long, value_name = "URL", global = true)]
    pub proxy: Option<String>,

    /// Comma-separated hosts/CIDRs to bypass the proxy (overrides NO_PROXY / no_proxy).
    #[arg(long, value_name = "LIST", global = true)]
    pub no_proxy: Option<String>,
}

/// CLI-side mirror of `beacongw_runtime::KeyProviderPolicy`.
#[derive(Debug, Clone, Copy, ValueEnum, PartialEq, Eq)]
pub enum KeyProviderArg {
    Auto,
    Keychain,
    File,
}

impl KeyProviderArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Keychain => "keychain",
            Self::File => "file",
        }
    }
}

#[derive(Debug, Clone, Subcommand)]
pub enum Command {
    /// Manage the Linux systemd user service.
    Service {
        #[command(subcommand)]
        command: ServiceCommand,
    },
}

#[derive(Debug, Clone, Subcommand)]
pub enum ServiceCommand {
    /// Install, enable, and start the beacongw.service for the current user.
    Install,
}
