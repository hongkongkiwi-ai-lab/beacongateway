//! Unified proxy configuration for outbound HTTP/HTTPS/SOCKS requests.
//!
//! Precedence (highest to lowest):
//! 1. CLI flags `--proxy <URL>` and `--no-proxy <LIST>` (override ALL proxy env vars;
//!    if any proxy env var is also set, a warning is printed to `stderr` — never `stdout`,
//!    preserving MCP stdio JSON-RPC framing).
//! 2. `MCP_PROXY` (routes all schemes)
//! 3. Standard environment variables: `HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`,
//!    `SOCKS_PROXY`, and `NO_PROXY` (uppercase checked before lowercase).
//!
//! Supported schemes: `http://`, `https://`, `socks5://`, `socks5h://`, `socks4://`, `socks4a://`
//! (with optional `user:pass@host:port` credentials).
//!
//! Credentials are always redacted before logging or returning errors.

use std::sync::{OnceLock, RwLock};

const PROXY_ENV_VARS: &[&str] = &[
    "MCP_PROXY",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "SOCKS_PROXY",
    "mcp_proxy",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "socks_proxy",
];

const NO_PROXY_ENV_VARS: &[&str] = &["NO_PROXY", "no_proxy"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliProxyOverrides {
    pub proxy: Option<String>,
    pub no_proxy: Option<String>,
}

static CLI_OVERRIDES: OnceLock<CliProxyOverrides> = OnceLock::new();
static RUNTIME_OVERRIDES: OnceLock<RwLock<CliProxyOverrides>> = OnceLock::new();

fn runtime_lock() -> &'static RwLock<CliProxyOverrides> {
    RUNTIME_OVERRIDES.get_or_init(|| RwLock::new(CliProxyOverrides::default()))
}

/// Update dynamic global proxy settings (e.g. from persisted `GatewaySettings`).
///
/// CLI flags (`--proxy` / `--no-proxy`) still take precedence over runtime settings,
/// and runtime settings take precedence over process environment variables.
pub fn set_runtime_overrides(proxy: Option<String>, no_proxy: Option<String>) {
    let proxy = normalize_opt(proxy);
    let no_proxy = normalize_opt(no_proxy);
    if let Ok(mut guard) = runtime_lock().write() {
        *guard = CliProxyOverrides { proxy, no_proxy };
    }
}

pub fn runtime_overrides() -> CliProxyOverrides {
    runtime_lock().read().map(|g| g.clone()).unwrap_or_default()
}

/// Returns `true` if a proxy string explicitly requests bypassing all proxies
/// (`"direct"` or `"none"`, case-insensitive).
pub fn is_direct_proxy(val: &str) -> bool {
    matches!(val.trim().to_ascii_lowercase().as_str(), "direct" | "none")
}

/// Register global CLI `--proxy` / `--no-proxy` flags.
///
/// If both a CLI flag and corresponding environment variable(s) are set,
/// prints a redacted warning to `stderr` listing the overridden env var names
/// (never printing credentials and never writing to `stdout`).
pub fn set_cli_overrides(proxy: Option<String>, no_proxy: Option<String>) {
    let proxy = normalize_opt(proxy);
    let no_proxy = normalize_opt(no_proxy);

    if let Some(warning) = detect_override_warning(proxy.as_deref(), no_proxy.as_deref(), |key| {
        std::env::var(key).ok()
    }) {
        eprintln!("{warning}");
    }

    let _ = CLI_OVERRIDES.set(CliProxyOverrides { proxy, no_proxy });
}

pub fn cli_overrides() -> CliProxyOverrides {
    CLI_OVERRIDES.get().cloned().unwrap_or_default()
}

fn normalize_opt(val: Option<String>) -> Option<String> {
    val.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn env_first<F>(names: &[&str], lookup: &F) -> Option<String>
where
    F: Fn(&str) -> Option<String>,
{
    for name in names {
        if let Some(val) = normalize_opt(lookup(name)) {
            return Some(val);
        }
    }
    None
}

/// Returns a human-readable warning message if CLI flags override one or more
/// set proxy environment variables.
pub fn detect_override_warning<F>(
    cli_proxy: Option<&str>,
    cli_no_proxy: Option<&str>,
    lookup: F,
) -> Option<String>
where
    F: Fn(&str) -> Option<String>,
{
    let mut warnings = Vec::new();

    if let Some(proxy_url) = cli_proxy.map(str::trim).filter(|s| !s.is_empty()) {
        let active_env: Vec<&str> = PROXY_ENV_VARS
            .iter()
            .copied()
            .filter(|k| normalize_opt(lookup(k)).is_some())
            .collect();
        if !active_env.is_empty() {
            warnings.push(format!(
                "Warning: --proxy ({}) overrides proxy environment variable(s): {}",
                redact_proxy_url(proxy_url),
                active_env.join(", ")
            ));
        }
    }

    if let Some(no_proxy_val) = cli_no_proxy.map(str::trim).filter(|s| !s.is_empty()) {
        let active_no_proxy: Vec<&str> = NO_PROXY_ENV_VARS
            .iter()
            .copied()
            .filter(|k| normalize_opt(lookup(k)).is_some())
            .collect();
        if !active_no_proxy.is_empty() {
            warnings.push(format!(
                "Warning: --no-proxy ({no_proxy_val}) overrides environment variable(s): {}",
                active_no_proxy.join(", ")
            ));
        }
    }

    if warnings.is_empty() {
        None
    } else {
        Some(warnings.join("\n"))
    }
}

/// Redact `user:pass@` credentials from a proxy URL before logging or returning errors.
pub fn redact_proxy_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, suffix) = rest.split_at(authority_end);
        if let Some((_, host_port)) = authority.rsplit_once('@') {
            return format!("{scheme}://***@{host_port}{suffix}");
        }
        return trimmed.to_string();
    }
    let authority_end = trimmed.find(['/', '?', '#']).unwrap_or(trimmed.len());
    let (authority, suffix) = trimmed.split_at(authority_end);
    if let Some((_, host_port)) = authority.rsplit_once('@') {
        format!("***@{host_port}{suffix}")
    } else {
        trimmed.to_string()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxyConfig {
    pub explicit_all: Option<String>,
    pub http_proxy: Option<String>,
    pub https_proxy: Option<String>,
    pub all_proxy: Option<String>,
    pub socks_proxy: Option<String>,
    pub no_proxy: Option<String>,
    pub insecure_tls: bool,
    pub direct: bool,
}

impl ProxyConfig {
    /// Load global configuration from CLI overrides + runtime settings + environment variables.
    pub fn from_env() -> Self {
        let cli = cli_overrides();
        let runtime = runtime_overrides();
        let proxy = cli.proxy.or(runtime.proxy);
        let no_proxy = cli.no_proxy.or(runtime.no_proxy);
        Self::from_sources(proxy, no_proxy, |key| std::env::var(key).ok())
    }

    /// Resolve proxy configuration for a specific account or server.
    ///
    /// Precedence (highest to lowest):
    /// 1. Account/server `account_proxy` / `account_no_proxy` (use `"direct"` or `"none"` to bypass)
    /// 2. CLI `--proxy` / `--no-proxy`
    /// 3. Runtime global settings (`GatewaySettings`)
    /// 4. Process environment variables (`MCP_PROXY`, `HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`, `SOCKS_PROXY`, `NO_PROXY`)
    pub fn for_account(account_proxy: Option<&str>, account_no_proxy: Option<&str>) -> Self {
        let cli = cli_overrides();
        let runtime = runtime_overrides();
        let proxy = normalize_opt(account_proxy.map(str::to_string))
            .or(cli.proxy)
            .or(runtime.proxy);
        let no_proxy = normalize_opt(account_no_proxy.map(str::to_string))
            .or(cli.no_proxy)
            .or(runtime.no_proxy);
        Self::from_sources(proxy, no_proxy, |key| std::env::var(key).ok())
    }

    /// Deterministic constructor for unit tests and custom env lookups.
    pub fn from_sources<F>(
        cli_proxy: Option<String>,
        cli_no_proxy: Option<String>,
        lookup: F,
    ) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let cli_proxy = normalize_opt(cli_proxy);
        let no_proxy =
            normalize_opt(cli_no_proxy).or_else(|| env_first(NO_PROXY_ENV_VARS, &lookup));
        let insecure_tls = env_first(&["MCP_PROXY_INSECURE"], &lookup)
            .map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
            .unwrap_or(false);

        if let Some(explicit) = cli_proxy {
            if is_direct_proxy(&explicit) {
                return Self {
                    explicit_all: None,
                    http_proxy: None,
                    https_proxy: None,
                    all_proxy: None,
                    socks_proxy: None,
                    no_proxy,
                    insecure_tls,
                    direct: true,
                };
            }
            return Self {
                explicit_all: Some(explicit),
                http_proxy: None,
                https_proxy: None,
                all_proxy: None,
                socks_proxy: None,
                no_proxy,
                insecure_tls,
                direct: false,
            };
        }

        if let Some(mcp_proxy) = env_first(&["MCP_PROXY", "mcp_proxy"], &lookup) {
            if is_direct_proxy(&mcp_proxy) {
                return Self {
                    explicit_all: None,
                    http_proxy: None,
                    https_proxy: None,
                    all_proxy: None,
                    socks_proxy: None,
                    no_proxy,
                    insecure_tls,
                    direct: true,
                };
            }
            return Self {
                explicit_all: Some(mcp_proxy),
                http_proxy: None,
                https_proxy: None,
                all_proxy: None,
                socks_proxy: None,
                no_proxy,
                insecure_tls,
                direct: false,
            };
        }

        Self {
            explicit_all: None,
            http_proxy: env_first(&["HTTP_PROXY", "http_proxy"], &lookup),
            https_proxy: env_first(&["HTTPS_PROXY", "https_proxy"], &lookup),
            all_proxy: env_first(&["ALL_PROXY", "all_proxy"], &lookup),
            socks_proxy: env_first(&["SOCKS_PROXY", "socks_proxy"], &lookup),
            no_proxy,
            insecure_tls,
            direct: false,
        }
    }

    /// Apply this proxy configuration to a `reqwest::ClientBuilder`.
    pub fn apply(
        &self,
        mut builder: reqwest::ClientBuilder,
    ) -> Result<reqwest::ClientBuilder, String> {
        // Always disable reqwest's implicit env reader so our precedence
        // (CLI > MCP_PROXY > HTTP/HTTPS/ALL/SOCKS_PROXY + NO_PROXY) is exact.
        builder = builder.no_proxy();

        let no_proxy = self
            .no_proxy
            .as_deref()
            .and_then(reqwest::NoProxy::from_string);

        if let Some(url) = &self.explicit_all {
            let mut proxy = reqwest::Proxy::all(url)
                .map_err(|e| format!("invalid proxy URL ({}): {e}", redact_proxy_url(url)))?;
            if let Some(np) = no_proxy {
                proxy = proxy.no_proxy(Some(np));
            }
            builder = builder.proxy(proxy);
        } else {
            if let Some(url) = &self.https_proxy {
                let mut proxy = reqwest::Proxy::https(url)
                    .map_err(|e| format!("invalid HTTPS_PROXY ({}): {e}", redact_proxy_url(url)))?;
                if let Some(np) = no_proxy.clone() {
                    proxy = proxy.no_proxy(Some(np));
                }
                builder = builder.proxy(proxy);
            }
            if let Some(url) = &self.http_proxy {
                let mut proxy = reqwest::Proxy::http(url)
                    .map_err(|e| format!("invalid HTTP_PROXY ({}): {e}", redact_proxy_url(url)))?;
                if let Some(np) = no_proxy.clone() {
                    proxy = proxy.no_proxy(Some(np));
                }
                builder = builder.proxy(proxy);
            }
            if let Some(url) = self.all_proxy.as_ref().or(self.socks_proxy.as_ref()) {
                let mut proxy = reqwest::Proxy::all(url).map_err(|e| {
                    format!(
                        "invalid ALL_PROXY/SOCKS_PROXY ({}): {e}",
                        redact_proxy_url(url)
                    )
                })?;
                if let Some(np) = no_proxy {
                    proxy = proxy.no_proxy(Some(np));
                }
                builder = builder.proxy(proxy);
            }
        }

        if self.should_accept_invalid_certs() {
            builder = builder.danger_accept_invalid_certs(true);
        }

        Ok(builder)
    }

    /// Whether `danger_accept_invalid_certs` should be enabled for this config.
    /// Only active when `insecure_tls` is set AND an outbound proxy is actually in use.
    pub fn should_accept_invalid_certs(&self) -> bool {
        self.insecure_tls && !self.direct && self.effective_proxy_url().is_some()
    }
    /// Return the single effective outbound proxy URL if one applies to all schemes
    /// (CLI/runtime override, `MCP_PROXY`, `ALL_PROXY`, `SOCKS_PROXY`, `HTTPS_PROXY`, or `HTTP_PROXY`).
    pub fn effective_proxy_url(&self) -> Option<&str> {
        self.explicit_all
            .as_deref()
            .or(self.all_proxy.as_deref())
            .or(self.socks_proxy.as_deref())
            .or(self.https_proxy.as_deref())
            .or(self.http_proxy.as_deref())
    }
}

/// Apply the active process proxy configuration (CLI overrides + runtime settings + env vars) to
/// a `reqwest::ClientBuilder`.
pub fn apply_proxy(builder: reqwest::ClientBuilder) -> Result<reqwest::ClientBuilder, String> {
    ProxyConfig::from_env().apply(builder)
}

/// Apply per-account/per-server proxy configuration (falling back to global CLI/runtime/env)
/// to a `reqwest::ClientBuilder`.
pub fn apply_proxy_for_account(
    builder: reqwest::ClientBuilder,
    account_proxy: Option<&str>,
    account_no_proxy: Option<&str>,
) -> Result<reqwest::ClientBuilder, String> {
    ProxyConfig::for_account(account_proxy, account_no_proxy).apply(builder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn env_map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn redacts_credentials_in_proxy_urls() {
        assert_eq!(
            redact_proxy_url("http://alice:s3cr3t@proxy.example:8080"),
            "http://***@proxy.example:8080"
        );
        assert_eq!(
            redact_proxy_url("socks5h://user:p@ss@127.0.0.1:1080/path"),
            "socks5h://***@127.0.0.1:1080/path"
        );
        assert_eq!(
            redact_proxy_url("http://127.0.0.1:8080"),
            "http://127.0.0.1:8080"
        );
    }

    #[test]
    fn cli_proxy_overrides_all_env_vars_and_emits_warning() {
        let env = env_map(&[
            ("HTTPS_PROXY", "http://env-user:env-pass@env-proxy:8080"),
            ("SOCKS_PROXY", "socks5h://127.0.0.1:1080"),
            ("NO_PROXY", "localhost"),
        ]);

        let cfg = ProxyConfig::from_sources(
            Some("socks5h://cli-user:cli-pass@127.0.0.1:9050".into()),
            Some("127.0.0.1,localhost".into()),
            |k| env.get(k).cloned(),
        );
        assert_eq!(
            cfg.explicit_all.as_deref(),
            Some("socks5h://cli-user:cli-pass@127.0.0.1:9050")
        );
        assert!(cfg.http_proxy.is_none());
        assert!(cfg.https_proxy.is_none());
        assert!(cfg.socks_proxy.is_none());
        assert_eq!(cfg.no_proxy.as_deref(), Some("127.0.0.1,localhost"));

        let warning = detect_override_warning(
            Some("socks5h://cli-user:cli-pass@127.0.0.1:9050"),
            Some("127.0.0.1,localhost"),
            |k| env.get(k).cloned(),
        )
        .expect("expected override warning");
        assert!(warning.contains("HTTPS_PROXY"));
        assert!(warning.contains("SOCKS_PROXY"));
        assert!(warning.contains("NO_PROXY"));
        assert!(warning.contains("socks5h://***@127.0.0.1:9050"));
        assert!(!warning.contains("cli-pass"));
        assert!(!warning.contains("env-pass"));
    }

    #[test]
    fn no_warning_when_only_cli_or_only_env_is_set() {
        let empty = env_map(&[]);
        assert!(
            detect_override_warning(Some("http://127.0.0.1:8080"), None, |k| empty
                .get(k)
                .cloned(),)
            .is_none()
        );

        let with_env = env_map(&[("HTTP_PROXY", "http://127.0.0.1:8080")]);
        assert!(detect_override_warning(None, None, |k| with_env.get(k).cloned()).is_none());
    }

    #[test]
    fn supports_socks_proxy_and_case_insensitive_env_vars() {
        let env = env_map(&[
            ("http_proxy", "http://127.0.0.1:8081"),
            ("socks_proxy", "socks5h://127.0.0.1:1080"),
            ("no_proxy", "localhost,.internal"),
        ]);

        let cfg = ProxyConfig::from_sources(None, None, |k| env.get(k).cloned());
        assert_eq!(cfg.http_proxy.as_deref(), Some("http://127.0.0.1:8081"));
        assert_eq!(cfg.socks_proxy.as_deref(), Some("socks5h://127.0.0.1:1080"));
        assert_eq!(cfg.no_proxy.as_deref(), Some("localhost,.internal"));
        assert!(cfg.apply(reqwest::Client::builder()).is_ok());
    }

    #[tokio::test]
    async fn routes_http_request_through_configured_proxy() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let n = sock.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let resp = "HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nproxied";
            sock.write_all(resp.as_bytes()).await.unwrap();
            req
        });

        let cfg = ProxyConfig {
            explicit_all: Some(format!("http://{addr}")),
            ..Default::default()
        };
        let client = cfg
            .apply(reqwest::Client::builder())
            .unwrap()
            .build()
            .unwrap();
        let body = client
            .get("http://example.test/hello")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();

        let captured = server.await.unwrap();
        assert_eq!(body, "proxied");
        assert!(
            captured.starts_with("GET http://example.test/hello HTTP/1.1"),
            "unexpected proxy request line, got: {captured}"
        );
    }

    #[test]
    fn direct_proxy_bypasses_all_proxies() {
        assert!(is_direct_proxy("direct"));
        assert!(is_direct_proxy("DIRECT"));
        assert!(is_direct_proxy(" none "));
        assert!(!is_direct_proxy("http://127.0.0.1:8080"));

        let env = env_map(&[
            ("MCP_PROXY", "http://127.0.0.1:8080"),
            ("HTTP_PROXY", "http://127.0.0.1:8081"),
            ("NO_PROXY", "localhost"),
        ]);
        let cfg =
            ProxyConfig::from_sources(Some("direct".to_string()), None, |k| env.get(k).cloned());
        assert!(cfg.direct);
        assert!(cfg.explicit_all.is_none());
        assert!(cfg.http_proxy.is_none());
        assert!(cfg.https_proxy.is_none());
        assert!(cfg.all_proxy.is_none());
        assert!(cfg.socks_proxy.is_none());
        assert!(cfg.effective_proxy_url().is_none());

        let cfg_none =
            ProxyConfig::from_sources(Some("none".to_string()), None, |k| env.get(k).cloned());
        assert!(cfg_none.direct);
        assert!(cfg_none.effective_proxy_url().is_none());

        let env_direct = env_map(&[
            ("MCP_PROXY", "direct"),
            ("HTTP_PROXY", "http://127.0.0.1:8081"),
        ]);
        let cfg_env_direct = ProxyConfig::from_sources(None, None, |k| env_direct.get(k).cloned());
        assert!(cfg_env_direct.direct);
        assert!(cfg_env_direct.effective_proxy_url().is_none());

        let env_none = env_map(&[
            ("MCP_PROXY", "NONE"),
            ("HTTPS_PROXY", "http://127.0.0.1:8082"),
        ]);
        let cfg_env_none = ProxyConfig::from_sources(None, None, |k| env_none.get(k).cloned());
        assert!(cfg_env_none.direct);
        assert!(cfg_env_none.effective_proxy_url().is_none());

        let cfg_url = ProxyConfig::from_sources(Some("http://127.0.0.1:8080".into()), None, |k| {
            env.get(k).cloned()
        });
        assert!(!cfg_url.direct);

        let env_http = env_map(&[("HTTP_PROXY", "http://127.0.0.1:8081")]);
        let cfg_http = ProxyConfig::from_sources(None, None, |k| env_http.get(k).cloned());
        assert!(!cfg_http.direct);

        let empty = env_map(&[]);
        let cfg_empty = ProxyConfig::from_sources(None, None, |k| empty.get(k).cloned());
        assert!(!cfg_empty.direct);
    }

    #[test]
    fn runtime_overrides_and_account_precedence() {
        set_runtime_overrides(
            Some("http://runtime-proxy:8080".into()),
            Some("runtime.local".into()),
        );
        let rt = runtime_overrides();
        assert_eq!(rt.proxy.as_deref(), Some("http://runtime-proxy:8080"));
        assert_eq!(rt.no_proxy.as_deref(), Some("runtime.local"));

        // Account override wins over runtime override
        let acct = ProxyConfig::for_account(Some("socks5h://acct-proxy:1080"), Some("acct.local"));
        assert!(!acct.direct);
        assert_eq!(
            acct.effective_proxy_url(),
            Some("socks5h://acct-proxy:1080")
        );
        assert_eq!(acct.no_proxy.as_deref(), Some("acct.local"));

        // Account "direct" bypasses runtime override
        let bypassed = ProxyConfig::for_account(Some("direct"), None);
        assert!(bypassed.direct);
        assert!(bypassed.effective_proxy_url().is_none());

        // Clear runtime overrides so other tests in the process are unaffected
        set_runtime_overrides(None, None);
    }

    #[test]
    fn insecure_tls_ignored_without_active_proxy_or_in_direct_mode() {
        let env_insecure_no_proxy = env_map(&[("MCP_PROXY_INSECURE", "1")]);
        let cfg_none =
            ProxyConfig::from_sources(None, None, |k| env_insecure_no_proxy.get(k).cloned());
        assert!(cfg_none.insecure_tls);
        assert!(
            !cfg_none.should_accept_invalid_certs(),
            "insecure_tls must not apply when no proxy is configured"
        );

        let env_insecure_direct = env_map(&[
            ("MCP_PROXY_INSECURE", "true"),
            ("HTTP_PROXY", "http://127.0.0.1:8080"),
        ]);
        let cfg_direct = ProxyConfig::from_sources(Some("direct".into()), None, |k| {
            env_insecure_direct.get(k).cloned()
        });
        assert!(cfg_direct.direct);
        assert!(
            !cfg_direct.should_accept_invalid_certs(),
            "insecure_tls must not apply in direct mode"
        );

        let cfg_proxied =
            ProxyConfig::from_sources(Some("http://127.0.0.1:8080".into()), None, |k| {
                env_insecure_no_proxy.get(k).cloned()
            });
        assert!(
            cfg_proxied.should_accept_invalid_certs(),
            "insecure_tls should apply when an outbound proxy is active"
        );
    }

    #[test]
    fn redact_proxy_url_without_scheme() {
        assert_eq!(
            redact_proxy_url("alice:s3cr3t@proxy.example:8080"),
            "***@proxy.example:8080"
        );
        assert_eq!(
            redact_proxy_url("user:p@ss@proxy.example:8080/path?a=1"),
            "***@proxy.example:8080/path?a=1"
        );
        assert_eq!(redact_proxy_url("proxy.example:8080"), "proxy.example:8080");
        assert_eq!(
            redact_proxy_url("proxy.example:8080/user@host"),
            "proxy.example:8080/user@host"
        );
    }
}
