//! WASI-stdio MCP shim for running existing MCP servers compiled to
//! `wasm32-wasip2` (Component Model `wasi:cli/run`) or `wasm32-wasip1` (`_start`).
//!
//! Wires `tokio::io::duplex` streams into the guest's WASI stdin/stdout and returns
//! the host `(ReadHalf, WriteHalf)` pair directly usable by `rmcp::service::serve_client`.

use crate::engine::{CompiledArtifact, WasmEngine};
use crate::http::WasmHostState;
use crate::policy::WasmError;
use beacongw_core::WasmCapabilities;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::io::{DuplexStream, ReadHalf, WriteHalf};
use wasmtime::Store;
use wasmtime_wasi::cli::{AsyncStdinStream, AsyncStdoutStream};
use wasmtime_wasi::p2::bindings::CommandPre;

/// Spawn a WASI-stdio MCP server (either Component Model `wasi:cli/run` or core WASI P1 `_start`)
/// connected to an in-memory `tokio::io::duplex` stream.
pub fn spawn_wasi_stdio_transport(
    engine: Arc<WasmEngine>,
    artifact: CompiledArtifact,
    server_id: String,
    env: HashMap<String, String>,
    capabilities: WasmCapabilities,
) -> Result<(ReadHalf<DuplexStream>, WriteHalf<DuplexStream>), WasmError> {
    // Two simplex pipes:
    // - host writes to `host_to_guest_tx`, guest reads from `host_to_guest_rx` (guest stdin)
    // - guest writes to `guest_to_host_tx`, host reads from `guest_to_host_rx` (guest stdout)
    let (host_to_guest_tx, host_to_guest_rx) = tokio::io::duplex(256 * 1024);
    let (guest_to_host_tx, guest_to_host_rx) = tokio::io::duplex(256 * 1024);

    let caps = Arc::new(capabilities);

    match artifact {
        CompiledArtifact::Component { component, .. } => {
            let mut linker = wasmtime::component::Linker::<WasmHostState>::new(engine.engine());
            wasmtime_wasi::p2::add_to_linker_async(&mut linker)
                .map_err(|e| WasmError::Compile(format!("WASI P2 linker error: {}", e)))?;
            wasmtime_wasi_http::add_only_http_to_linker_async(&mut linker)
                .map_err(|e| WasmError::Compile(format!("WASI-HTTP linker error: {}", e)))?;

            let instance_pre = linker
                .instantiate_pre(&component)
                .map_err(|e| WasmError::Compile(format!("WASI P2 pre-instantiate error: {}", e)))?;
            let command_pre = CommandPre::new(instance_pre).map_err(|e| {
                WasmError::Compile(format!("WASI P2 command world mismatch: {}", e))
            })?;

            let host = WasmHostState::new(&env, Arc::clone(&caps), |builder| {
                builder.stdin(AsyncStdinStream::new(host_to_guest_rx));
                builder.stdout(AsyncStdoutStream::new(64 * 1024, guest_to_host_tx));
            })?;

            let fuel = WasmEngine::initial_fuel(caps.max_fuel);
            tokio::spawn(async move {
                let mut store = Store::new(engine.engine(), host);
                store.limiter(|s| &mut s.limits);
                // Long-running stdio MCP server: allow epochs to advance without killing idle servers.
                store.epoch_deadline_async_yield_and_update(1);
                if let Err(e) = store.set_fuel(fuel) {
                    tracing::warn!(
                        server_id = %server_id,
                        error = %e,
                        "Failed to set fuel for WASI P2 stdio MCP plugin"
                    );
                    return;
                }

                match command_pre.instantiate_async(&mut store).await {
                    Ok(cmd) => {
                        if let Err(e) = cmd.wasi_cli_run().call_run(&mut store).await {
                            tracing::debug!(
                                server_id = %server_id,
                                error = %e,
                                "WASI P2 stdio MCP plugin exited"
                            );
                        }
                    }
                    Err(e) => {
                        tracing::warn!(
                            server_id = %server_id,
                            error = %e,
                            "Failed to instantiate WASI P2 stdio MCP plugin"
                        );
                    }
                }
            });
        }
        CompiledArtifact::Module { module, .. } => {
            let mut linker = wasmtime::Linker::<wasmtime_wasi::p1::WasiP1Ctx>::new(engine.engine());
            wasmtime_wasi::p1::add_to_linker_async(&mut linker, |ctx| ctx)
                .map_err(|e| WasmError::Compile(format!("WASI P1 linker error: {}", e)))?;

            let mut builder = wasmtime_wasi::WasiCtxBuilder::new();
            for (k, v) in &env {
                builder.env(k, v);
            }
            for dir in &caps.preopened_dirs {
                let dir_perms = if dir.writable {
                    wasmtime_wasi::DirPerms::all()
                } else {
                    wasmtime_wasi::DirPerms::READ
                };
                let file_perms = if dir.writable {
                    wasmtime_wasi::FilePerms::all()
                } else {
                    wasmtime_wasi::FilePerms::READ
                };
                builder
                    .preopened_dir(&dir.host_path, &dir.guest_path, dir_perms, file_perms)
                    .map_err(|e| WasmError::CapabilityDenied(e.to_string()))?;
            }
            builder.stdin(AsyncStdinStream::new(host_to_guest_rx));
            builder.stdout(AsyncStdoutStream::new(64 * 1024, guest_to_host_tx));
            let wasi_p1 = builder.build_p1();

            let fuel = WasmEngine::initial_fuel(caps.max_fuel);
            tokio::spawn(async move {
                let mut store = Store::new(engine.engine(), wasi_p1);
                store.epoch_deadline_async_yield_and_update(1);
                if let Err(e) = store.set_fuel(fuel) {
                    tracing::warn!(
                        server_id = %server_id,
                        error = %e,
                        "Failed to set fuel for WASI P1 stdio MCP plugin"
                    );
                    return;
                }

                match linker.instantiate_async(&mut store, &module).await {
                    Ok(instance) => {
                        if let Ok(start) = instance.get_typed_func::<(), ()>(&mut store, "_start") {
                            if let Err(e) = start.call_async(&mut store, ()).await {
                                tracing::debug!(
                                    server_id = %server_id,
                                    error = %e,
                                    "WASI P1 stdio MCP plugin exited"
                                );
                            }
                        }
                    }
                    Err(e) => {
                        tracing::warn!(
                            server_id = %server_id,
                            error = %e,
                            "Failed to instantiate WASI P1 stdio MCP plugin"
                        );
                    }
                }
            });
        }
    }

    let (read_half, _unused_write) = tokio::io::split(guest_to_host_rx);
    let (_unused_read, write_half) = tokio::io::split(host_to_guest_tx);
    Ok((read_half, write_half))
}
