//! # Beacon Gateway WASM Plugin Runtime
//!
//! Wasmtime + WASI Preview 2 / Component Model runtime supporting:
//! - Native WIT MCP provider plugins (`beacongw:mcp/provider@0.1.0`)
//! - WASI-stdio MCP servers (`wasm32-wasip2` / `wasm32-wasip1`)
//! - Gateway request/response middleware hooks (`beacongw:gateway/hook@0.1.0`)
//! - Deny-by-default capabilities, SSRF-protected host-mediated HTTP,
//!   host-side secret header injection, SHA-256 verification, and epoch timeouts.

pub mod engine;
pub mod hook;
pub mod http;
pub mod policy;
pub mod provider;
pub mod stdio_shim;

pub use engine::{CompiledArtifact, WasmEngine, WasmPluginMode};
pub use hook::{
    AfterDecision, BeforeDecision, CallContext, ResponseContext, WasmHookChain, WasmHookPlugin,
};
pub use policy::{is_blocked_ip, sha256_hex, validate_outgoing_url, verify_sha256, WasmError};
pub use provider::WasmProviderPlugin;
pub use stdio_shim::spawn_wasi_stdio_transport;
