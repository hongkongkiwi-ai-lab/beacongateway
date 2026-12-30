//! Shared Wasmtime engine with async execution, Component Model, epoch interruption,
//! and SHA-256 keyed compiled artifact caching.

use crate::policy::{verify_sha256, WasmError};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use wasmtime::component::Component;
use wasmtime::{Cache, CacheConfig, Config, Engine, Module};

/// Epoch tick interval used to enforce wall-clock timeouts.
pub const EPOCH_TICK_MS: u64 = 50;

/// Maximum number of compiled WASM artifacts kept in the in-memory SHA-256 cache.
const MAX_CACHED_ARTIFACTS: usize = 128;

/// Generous default fuel budget used when `WasmCapabilities::max_fuel` is `None`.
const DEFAULT_UNBOUNDED_FUEL: u64 = u64::MAX / 2;

/// Auto-detected execution mode of a loaded `.wasm` artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WasmPluginMode {
    /// Native WIT Component exporting `beacongw:mcp/provider@0.1.0`.
    NativeProvider,
    /// WASI Preview 2 Component exporting `wasi:cli/run`.
    WasiStdioComponent,
    /// Core WASI Preview 1 module exporting `_start`.
    WasiStdioModule,
    /// Native WIT Component exporting `beacongw:gateway/hook@0.1.0`.
    GatewayHook,
}

/// Compiled artifact (either a Component Model component or a core WASI module).
#[derive(Clone)]
pub enum CompiledArtifact {
    Component {
        component: Component,
        sha256: String,
    },
    Module {
        module: Module,
        sha256: String,
    },
}

impl std::fmt::Debug for CompiledArtifact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Component { sha256, .. } => f
                .debug_struct("CompiledArtifact::Component")
                .field("sha256", sha256)
                .finish(),
            Self::Module { sha256, .. } => f
                .debug_struct("CompiledArtifact::Module")
                .field("sha256", sha256)
                .finish(),
        }
    }
}

impl CompiledArtifact {
    pub fn sha256(&self) -> &str {
        match self {
            CompiledArtifact::Component { sha256, .. } => sha256,
            CompiledArtifact::Module { sha256, .. } => sha256,
        }
    }
}

/// Shared Wasmtime engine for the entire Beacon Gateway daemon.
///
/// One `Arc<WasmEngine>` is initialized at startup and shared across all
/// WASM MCP servers and gateway hooks. Compiled components/modules are cached
/// by SHA-256 digest so repeated instantiations are sub-millisecond.
pub struct WasmEngine {
    engine: Engine,
    artifacts: RwLock<HashMap<String, CompiledArtifact>>,
    stop_epoch: Arc<AtomicBool>,
}

impl WasmEngine {
    /// Create a new shared `WasmEngine`, optionally using an on-disk Wasmtime
    /// compilation cache directory (e.g. `<app_data_dir>/wasm-cache`).
    pub fn new(cache_dir: Option<&Path>) -> Result<Arc<Self>, WasmError> {
        let mut config = Config::new();
        config.async_support(true);
        config.wasm_component_model(true);
        config.epoch_interruption(true);
        config.consume_fuel(true);

        if let Some(dir) = cache_dir {
            if let Err(e) = std::fs::create_dir_all(dir) {
                tracing::warn!(
                    path = %dir.display(),
                    error = %e,
                    "Failed to create WASM cache directory; continuing without disk cache"
                );
            } else {
                let mut cache_cfg = CacheConfig::new();
                cache_cfg.with_directory(dir);
                match Cache::new(cache_cfg) {
                    Ok(cache) => {
                        config.cache(Some(cache));
                    }
                    Err(e) => {
                        tracing::warn!(
                            path = %dir.display(),
                            error = %e,
                            "Failed to initialize Wasmtime disk cache; continuing without disk cache"
                        );
                    }
                }
            }
        }

        let engine = Engine::new(&config).map_err(|e| WasmError::Compile(e.to_string()))?;

        // Spawn a dedicated OS thread for epoch ticking so tight WASM loops
        // can never starve the ticker (even on a single-threaded Tokio runtime).
        let stop_epoch = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop_epoch);
        let engine_clone = engine.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("beacongw-wasm-epoch".to_string())
            .spawn(move || {
                while !stop_clone.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(EPOCH_TICK_MS));
                    engine_clone.increment_epoch();
                }
            })
        {
            tracing::warn!(error = %e, "Failed to spawn WASM epoch ticker thread");
        }

        Ok(Arc::new(Self {
            engine,
            artifacts: RwLock::new(HashMap::new()),
            stop_epoch,
        }))
    }

    /// Access the underlying Wasmtime `Engine`.
    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Compute the epoch deadline delta for a given timeout in milliseconds.
    pub fn timeout_ticks(timeout_ms: u64) -> u64 {
        (timeout_ms / EPOCH_TICK_MS).max(1)
    }

    /// Resolve the initial fuel budget for a store from `WasmCapabilities::max_fuel`.
    pub fn initial_fuel(max_fuel: Option<u64>) -> u64 {
        max_fuel.unwrap_or(DEFAULT_UNBOUNDED_FUEL)
    }

    /// Load, verify SHA-256, and compile a `.wasm` file from disk (cached by SHA-256).
    pub fn load_file(
        &self,
        path: &Path,
        expected_sha256: Option<&str>,
    ) -> Result<CompiledArtifact, WasmError> {
        let bytes = std::fs::read(path).map_err(|source| WasmError::Io {
            path: path.display().to_string(),
            source,
        })?;
        self.load_bytes(&bytes, expected_sha256)
    }

    /// Verify SHA-256 and compile raw `.wasm` (or `.wat`) bytes, using the SHA-256 cache.
    pub fn load_bytes(
        &self,
        bytes: &[u8],
        expected_sha256: Option<&str>,
    ) -> Result<CompiledArtifact, WasmError> {
        let sha256 = verify_sha256(bytes, expected_sha256)?;

        if let Some(cached) = self.artifacts.read().get(&sha256).cloned() {
            return Ok(cached);
        }

        // Try compiling as a Component Model component first; fall back to core Module.
        let artifact = match Component::new(&self.engine, bytes) {
            Ok(component) => CompiledArtifact::Component {
                component,
                sha256: sha256.clone(),
            },
            Err(component_err) => match Module::new(&self.engine, bytes) {
                Ok(module) => CompiledArtifact::Module {
                    module,
                    sha256: sha256.clone(),
                },
                Err(module_err) => {
                    return Err(WasmError::Compile(format!(
                        "not a valid WASM component ({}) or core module ({})",
                        component_err, module_err
                    )));
                }
            },
        };

        {
            let mut cache = self.artifacts.write();
            if cache.len() >= MAX_CACHED_ARTIFACTS && !cache.contains_key(&sha256) {
                if let Some(evict_key) = cache.keys().next().cloned() {
                    cache.remove(&evict_key);
                }
            }
            cache.insert(sha256, artifact.clone());
        }
        Ok(artifact)
    }

    /// Inspect a compiled artifact to detect which Beacon Gateway execution mode it supports.
    pub fn detect_mode(&self, artifact: &CompiledArtifact) -> Result<WasmPluginMode, WasmError> {
        match artifact {
            CompiledArtifact::Component { component, .. } => {
                let ty = component.component_type();
                let mut has_provider = false;
                let mut has_hook = false;
                let mut has_wasi_run = false;

                for (name, _item) in ty.exports(&self.engine) {
                    if name.starts_with("beacongw:mcp/provider") {
                        has_provider = true;
                    } else if name.starts_with("beacongw:gateway/hook") {
                        has_hook = true;
                    } else if name.starts_with("wasi:cli/run") {
                        has_wasi_run = true;
                    }
                }

                if has_provider {
                    Ok(WasmPluginMode::NativeProvider)
                } else if has_hook {
                    Ok(WasmPluginMode::GatewayHook)
                } else if has_wasi_run {
                    Ok(WasmPluginMode::WasiStdioComponent)
                } else {
                    Err(WasmError::UnsupportedPlugin(
                        "component exports neither 'beacongw:mcp/provider', 'beacongw:gateway/hook', nor 'wasi:cli/run'"
                            .to_string(),
                    ))
                }
            }
            CompiledArtifact::Module { module, .. } => {
                let has_start = module.exports().any(|e| e.name() == "_start");
                if has_start {
                    Ok(WasmPluginMode::WasiStdioModule)
                } else {
                    Err(WasmError::UnsupportedPlugin(
                        "core WASM module does not export '_start' (WASI command)".to_string(),
                    ))
                }
            }
        }
    }
}

impl Drop for WasmEngine {
    fn drop(&mut self) {
        self.stop_epoch.store(true, Ordering::Relaxed);
    }
}
