//! Transport abstraction for MCP connections
//!
//! Provides a Transport trait and factory for creating different transport types.
//! This follows the Open/Closed Principle - new transports can be added without
//! modifying existing code.

mod http;
pub mod resolution;
mod rest;
pub mod shell_env;
mod stdio;
mod wasm;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use beacongw_core::{
    CredentialRepository, OutboundOAuthRepository, ServerLogManager, WasmCapabilities,
};
use uuid::Uuid;

pub use http::HttpTransport;
pub use rest::RestTransport;
pub use stdio::{
    configure_child_process_platform, is_stdio_disabled, kill_all_stdio_groups, set_stdio_disabled,
    StdioTransport,
};
pub use wasm::{shared_wasm_engine, WasmTransport};

// Re-export TransportType from beacongw-core as the single source of truth
pub use beacongw_core::TransportType;

use super::instance::{McpClient, McpClientHandler};

/// Result of a transport connection attempt
pub enum TransportConnectResult {
    /// Successfully connected
    Connected(McpClient),
    /// OAuth required - returns server URL for OAuth flow
    OAuthRequired { server_url: String },
    /// Connection failed
    Failed(String),
}

/// Transport trait for MCP connections
///
/// Each transport implementation handles the specifics of connecting
/// to an MCP server using a particular protocol.
#[async_trait]
pub trait Transport: Send + Sync {
    /// Attempt to connect to the MCP server
    async fn connect(&self) -> TransportConnectResult;

    /// Get the transport type
    fn transport_type(&self) -> TransportType;

    /// Get a description for logging
    fn description(&self) -> String;
}

/// Resolved transport configuration ready for connection.
///
/// All placeholders like `${input:API_KEY}` have been replaced with actual values.
/// This is the runtime representation, distinct from `beacongw_core::TransportConfig`
/// which is the registry/template format.
#[derive(Debug, Clone)]
pub enum ResolvedTransport {
    Stdio {
        command: String,
        args: Vec<String>,
        env: HashMap<String, String>,
        /// Exact secret values (secret inputs, env overrides, appended
        /// arguments) to scrub from the server's stderr before it is logged.
        /// Not passed to the server.
        redact: Vec<String>,
    },
    Http {
        url: String,
        headers: HashMap<String, String>,
        proxy: Option<String>,
        no_proxy: Option<String>,
    },
    Wasm {
        path: PathBuf,
        sha256: Option<String>,
        env: HashMap<String, String>,
        capabilities: WasmCapabilities,
        redact: Vec<String>,
    },
    /// Declarative REST / OpenAPI connector (in-process MCP server over HTTP)
    Rest {
        base_url: String,
        headers: HashMap<String, String>,
        operations: Vec<beacongw_core::connector::RestOperation>,
        proxy: Option<String>,
        no_proxy: Option<String>,
        redact: Vec<String>,
    },
}

impl ResolvedTransport {
    /// Get the transport type for this config
    pub fn transport_type(&self) -> TransportType {
        match self {
            ResolvedTransport::Stdio { .. } => TransportType::Stdio,
            ResolvedTransport::Http { .. } => TransportType::Http,
            ResolvedTransport::Wasm { .. } => TransportType::Wasm,
            ResolvedTransport::Rest { .. } => TransportType::Rest,
        }
    }

    /// Get URL for HTTP or REST transports
    pub fn url(&self) -> Option<&str> {
        match self {
            ResolvedTransport::Http { url, .. } => Some(url),
            ResolvedTransport::Rest { base_url, .. } => Some(base_url),
            ResolvedTransport::Stdio { .. } | ResolvedTransport::Wasm { .. } => None,
        }
    }

    /// Generate a config hash for instance keying (excludes auth tokens)
    pub fn config_hash(&self) -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let mut hasher = DefaultHasher::new();
        match self {
            ResolvedTransport::Stdio {
                command, args, env, ..
            } => {
                "stdio".hash(&mut hasher);
                command.hash(&mut hasher);
                args.hash(&mut hasher);
                let mut env_pairs: Vec<_> = env.iter().collect();
                env_pairs.sort_by_key(|(k, _)| *k);
                for (k, v) in env_pairs {
                    k.hash(&mut hasher);
                    v.hash(&mut hasher);
                }
            }
            ResolvedTransport::Http {
                url,
                headers,
                proxy,
                no_proxy,
            } => {
                "http".hash(&mut hasher);
                url.hash(&mut hasher);
                proxy.hash(&mut hasher);
                no_proxy.hash(&mut hasher);
                let mut header_pairs: Vec<_> = headers.iter().collect();
                header_pairs.sort_by_key(|(k, _)| *k);
                for (k, v) in header_pairs {
                    // Skip authorization headers for hashing
                    if !k.eq_ignore_ascii_case("authorization") {
                        k.hash(&mut hasher);
                        v.hash(&mut hasher);
                    }
                }
            }
            ResolvedTransport::Wasm {
                path,
                sha256,
                env,
                capabilities,
                ..
            } => {
                "wasm".hash(&mut hasher);
                path.hash(&mut hasher);
                sha256.hash(&mut hasher);
                let mut env_pairs: Vec<_> = env.iter().collect();
                env_pairs.sort_by_key(|(k, _)| *k);
                for (k, v) in env_pairs {
                    k.hash(&mut hasher);
                    v.hash(&mut hasher);
                }
                capabilities.allowed_hosts.hash(&mut hasher);
                capabilities.max_memory_mb.hash(&mut hasher);
                capabilities.timeout_ms.hash(&mut hasher);
                capabilities.max_fuel.hash(&mut hasher);
            }
            ResolvedTransport::Rest {
                base_url,
                headers,
                operations,
                proxy,
                no_proxy,
                ..
            } => {
                "rest".hash(&mut hasher);
                base_url.hash(&mut hasher);
                proxy.hash(&mut hasher);
                no_proxy.hash(&mut hasher);
                let mut header_pairs: Vec<_> = headers.iter().collect();
                header_pairs.sort_by_key(|(k, _)| *k);
                for (k, v) in header_pairs {
                    if !k.eq_ignore_ascii_case("authorization") {
                        k.hash(&mut hasher);
                        v.hash(&mut hasher);
                    }
                }
                operations.len().hash(&mut hasher);
                for op in operations {
                    op.name.hash(&mut hasher);
                    op.method.hash(&mut hasher);
                    op.path.hash(&mut hasher);
                }
            }
        }
        hasher.finish()
    }
}

/// Factory for creating transport instances
pub struct TransportFactory;

impl TransportFactory {
    /// Create a transport from configuration
    ///
    /// For HTTP transports, the repositories are used to create a DatabaseCredentialStore
    /// that enables automatic token refresh via RMCP's AuthClient.
    #[allow(clippy::too_many_arguments)]
    pub fn create(
        config: &ResolvedTransport,
        space_id: Uuid,
        server_id: String,
        credential_repo: Arc<dyn CredentialRepository>,
        backend_oauth_repo: Arc<dyn OutboundOAuthRepository>,
        log_manager: Option<Arc<ServerLogManager>>,
        connect_timeout: std::time::Duration,
        event_tx: Option<tokio::sync::broadcast::Sender<beacongw_core::DomainEvent>>,
    ) -> Box<dyn Transport> {
        match config {
            ResolvedTransport::Stdio {
                command,
                args,
                env,
                redact,
            } => Box::new(
                StdioTransport::new(
                    command.clone(),
                    args.clone(),
                    env.clone(),
                    space_id,
                    server_id,
                    log_manager,
                    connect_timeout,
                    event_tx,
                )
                .with_redacted_values(redact.clone()),
            ),
            ResolvedTransport::Http {
                url,
                headers,
                proxy,
                no_proxy,
            } => Box::new(
                HttpTransport::new(
                    url.clone(),
                    headers.clone(),
                    space_id,
                    server_id,
                    credential_repo,
                    backend_oauth_repo,
                    log_manager,
                    connect_timeout,
                    event_tx,
                )
                .with_proxy(proxy.clone(), no_proxy.clone()),
            ),
            ResolvedTransport::Wasm {
                path,
                sha256,
                env,
                capabilities,
                redact,
            } => Box::new(
                WasmTransport::new(
                    path.clone(),
                    sha256.clone(),
                    env.clone(),
                    capabilities.clone(),
                    space_id,
                    server_id,
                    log_manager,
                    connect_timeout,
                    event_tx,
                )
                .with_redacted_values(redact.clone()),
            ),
            ResolvedTransport::Rest {
                base_url,
                headers,
                operations,
                proxy,
                no_proxy,
                redact,
            } => Box::new(
                RestTransport::new(
                    base_url.clone(),
                    headers.clone(),
                    operations.clone(),
                    space_id,
                    server_id,
                    log_manager,
                    connect_timeout,
                    event_tx,
                )
                .with_proxy(proxy.clone(), no_proxy.clone())
                .with_redacted_values(redact.clone()),
            ),
        }
    }
}

/// Create an MCP client handler for a server
pub fn create_client_handler(
    server_id: &str,
    space_id: uuid::Uuid,
    event_tx: Option<tokio::sync::broadcast::Sender<beacongw_core::DomainEvent>>,
    log_manager: Option<Arc<ServerLogManager>>,
    redact: Arc<Vec<String>>,
) -> McpClientHandler {
    McpClientHandler::new(server_id, space_id, event_tx, log_manager).with_redacted(redact)
}

/// Replace every occurrence of the given secret values with `[redacted]`.
/// Servers commonly echo their configuration (an API key in an error, a
/// token in a debug dump) to their logs. `secrets` should be longest first,
/// so a value containing another is replaced whole. Encoded forms (base64,
/// URL-encoded) of a secret are not caught.
pub(crate) fn scrub_secrets(line: &str, secrets: &[String]) -> String {
    let mut out = line.to_string();
    for secret in secrets {
        if !secret.is_empty() && out.contains(secret.as_str()) {
            out = out.replace(secret.as_str(), "[redacted]");
        }
    }
    out
}

/// Longest server log line kept (stderr lines and `notifications/message`
/// alike); longer ones are cut on a character boundary.
pub(crate) const MAX_SERVER_LOG_LINE: usize = 16 * 1024;
