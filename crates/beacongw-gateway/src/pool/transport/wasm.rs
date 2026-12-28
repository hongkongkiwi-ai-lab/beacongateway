//! WebAssembly (WASM) MCP plugin transport
//!
//! Runs MCP servers compiled as:
//! 1. Native WIT Component Model plugins (`beacongw:mcp/provider@0.1.0`), or
//! 2. WASI Preview 2 (`wasm32-wasip2`) / Preview 1 (`wasm32-wasip1`) stdio MCP servers.
//!
//! All plugins execute inside a shared Wasmtime `Engine` with deny-by-default
//! capabilities, SSRF-protected host-mediated HTTP, host-side secret header
//! injection, SHA-256 verification, and epoch-based execution timeouts.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use beacongw_core::{LogLevel, LogSource, ServerLog, ServerLogManager, WasmCapabilities};
use beacongw_wasm::{
    spawn_wasi_stdio_transport, CompiledArtifact, WasmEngine, WasmPluginMode, WasmProviderPlugin,
};
use rmcp::ServiceExt;
use tracing::{debug, error, info, warn};
use uuid::Uuid;

use super::{create_client_handler, Transport, TransportConnectResult, TransportType};

/// Process-wide shared Wasmtime engine with on-disk compilation cache.
static SHARED_WASM_ENGINE: OnceLock<Result<Arc<WasmEngine>, String>> = OnceLock::new();

/// Obtain (or lazily initialize) the shared [`WasmEngine`].
pub fn shared_wasm_engine() -> Result<Arc<WasmEngine>, String> {
    SHARED_WASM_ENGINE
        .get_or_init(|| {
            let cache_dir = dirs::cache_dir().map(|d| d.join("beacongateway").join("wasm-cache"));
            WasmEngine::new(cache_dir.as_deref())
                .map_err(|e| format!("Failed to initialize WASM engine: {}", e))
        })
        .clone()
}

/// WASM transport for connecting to in-process sandboxed MCP plugins.
pub struct WasmTransport {
    path: PathBuf,
    sha256: Option<String>,
    env: HashMap<String, String>,
    capabilities: WasmCapabilities,
    space_id: Uuid,
    server_id: String,
    log_manager: Option<Arc<ServerLogManager>>,
    connect_timeout: Duration,
    event_tx: Option<tokio::sync::broadcast::Sender<beacongw_core::DomainEvent>>,
    redact: Arc<Vec<String>>,
}

impl WasmTransport {
    /// Create a new WASM transport.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        path: PathBuf,
        sha256: Option<String>,
        env: HashMap<String, String>,
        capabilities: WasmCapabilities,
        space_id: Uuid,
        server_id: String,
        log_manager: Option<Arc<ServerLogManager>>,
        connect_timeout: Duration,
        event_tx: Option<tokio::sync::broadcast::Sender<beacongw_core::DomainEvent>>,
    ) -> Self {
        Self {
            path,
            sha256,
            env,
            capabilities,
            space_id,
            server_id,
            log_manager,
            connect_timeout,
            event_tx,
            redact: Arc::new(Vec::new()),
        }
    }

    /// Secret values to scrub from logs produced by this plugin.
    pub fn with_redacted_values(mut self, redact: Vec<String>) -> Self {
        self.redact = Arc::new(redact);
        self
    }

    async fn log(&self, level: LogLevel, message: impl Into<String>) {
        if let Some(lm) = &self.log_manager {
            let log = ServerLog::new(level, LogSource::App, message.into());
            let _ = lm
                .append(&self.space_id.to_string(), &self.server_id, log)
                .await;
        }
    }
}

#[async_trait]
impl Transport for WasmTransport {
    async fn connect(&self) -> TransportConnectResult {
        info!(
            server_id = %self.server_id,
            path = %self.path.display(),
            "[WasmTransport] Loading WASM plugin"
        );

        let engine = match shared_wasm_engine() {
            Ok(e) => e,
            Err(e) => {
                error!(server_id = %self.server_id, error = %e, "[WasmTransport] Engine init failed");
                self.log(LogLevel::Error, &e).await;
                return TransportConnectResult::Failed(e);
            }
        };

        // Load, verify SHA-256, and compile on a blocking thread so we never stall Tokio.
        let engine_for_load = Arc::clone(&engine);
        let path = self.path.clone();
        let sha256 = self.sha256.clone();
        let artifact = match tokio::task::spawn_blocking(move || {
            engine_for_load.load_file(&path, sha256.as_deref())
        })
        .await
        {
            Ok(Ok(a)) => a,
            Ok(Err(e)) => {
                let msg = format!(
                    "Failed to load WASM plugin '{}': {}",
                    self.path.display(),
                    e
                );
                error!(server_id = %self.server_id, error = %msg, "[WasmTransport] Load failed");
                self.log(LogLevel::Error, &msg).await;
                return TransportConnectResult::Failed(msg);
            }
            Err(e) => {
                let msg = format!("WASM compilation task panicked: {}", e);
                error!(server_id = %self.server_id, error = %msg, "[WasmTransport] Task panic");
                return TransportConnectResult::Failed(msg);
            }
        };

        let mode = match engine.detect_mode(&artifact) {
            Ok(m) => m,
            Err(e) => {
                let msg = format!("Unsupported WASM plugin '{}': {}", self.path.display(), e);
                warn!(server_id = %self.server_id, error = %msg, "[WasmTransport] Unsupported plugin");
                self.log(LogLevel::Error, &msg).await;
                return TransportConnectResult::Failed(msg);
            }
        };

        debug!(
            server_id = %self.server_id,
            mode = ?mode,
            sha256 = %artifact.sha256(),
            "[WasmTransport] Detected WASM plugin mode"
        );

        let handler = create_client_handler(
            &self.server_id,
            self.space_id,
            self.event_tx.clone(),
            self.log_manager.clone(),
            Arc::clone(&self.redact),
        );

        let transport_pair = match mode {
            WasmPluginMode::NativeProvider => {
                let component = match artifact {
                    CompiledArtifact::Component { component, .. } => component,
                    CompiledArtifact::Module { .. } => {
                        return TransportConnectResult::Failed(
                            "Internal error: NativeProvider requires a Component".into(),
                        );
                    }
                };
                let plugin = match WasmProviderPlugin::new(
                    Arc::clone(&engine),
                    &component,
                    self.server_id.clone(),
                    self.env.clone(),
                    self.capabilities.clone(),
                ) {
                    Ok(p) => p,
                    Err(e) => {
                        let msg = format!("Failed to initialize native WASM provider: {}", e);
                        self.log(LogLevel::Error, &msg).await;
                        return TransportConnectResult::Failed(msg);
                    }
                };
                plugin.spawn_in_process_mcp_transport()
            }
            WasmPluginMode::WasiStdioComponent | WasmPluginMode::WasiStdioModule => {
                match spawn_wasi_stdio_transport(
                    Arc::clone(&engine),
                    artifact,
                    self.server_id.clone(),
                    self.env.clone(),
                    self.capabilities.clone(),
                ) {
                    Ok(pair) => pair,
                    Err(e) => {
                        let msg = format!("Failed to spawn WASI stdio MCP plugin: {}", e);
                        self.log(LogLevel::Error, &msg).await;
                        return TransportConnectResult::Failed(msg);
                    }
                }
            }
            WasmPluginMode::GatewayHook => {
                let msg = format!(
                    "WASM plugin '{}' exports beacongw:gateway/hook (middleware hook), not an MCP server",
                    self.path.display()
                );
                self.log(LogLevel::Error, &msg).await;
                return TransportConnectResult::Failed(msg);
            }
        };

        // Perform the MCP initialize handshake with timeout.
        match tokio::time::timeout(self.connect_timeout, handler.serve(transport_pair)).await {
            Ok(Ok(client)) => {
                info!(
                    server_id = %self.server_id,
                    mode = ?mode,
                    "[WasmTransport] Connected to WASM MCP plugin"
                );
                self.log(
                    LogLevel::Info,
                    format!("Connected to WASM plugin ({:?})", mode),
                )
                .await;
                TransportConnectResult::Connected(client)
            }
            Ok(Err(e)) => {
                let msg = format!("MCP handshake failed for WASM plugin: {}", e);
                error!(server_id = %self.server_id, error = %msg, "[WasmTransport] Handshake failed");
                self.log(LogLevel::Error, &msg).await;
                TransportConnectResult::Failed(msg)
            }
            Err(_) => {
                let msg = format!(
                    "WASM plugin MCP handshake timed out after {:?}",
                    self.connect_timeout
                );
                error!(server_id = %self.server_id, error = %msg, "[WasmTransport] Timeout");
                self.log(LogLevel::Error, &msg).await;
                TransportConnectResult::Failed(msg)
            }
        }
    }

    fn transport_type(&self) -> TransportType {
        TransportType::Wasm
    }

    fn description(&self) -> String {
        format!("wasm:{}", self.path.display())
    }
}
