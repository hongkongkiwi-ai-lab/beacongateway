//! Native WIT `beacongw:mcp/provider@0.1.0` plugin runner and in-process `rmcp` bridge.
//!
//! Each tool/resource call instantiates the component fresh via `InstancePre::instantiate_async`,
//! providing sub-millisecond isolation with zero memory leaks across calls.

use crate::engine::WasmEngine;
use crate::http::WasmHostState;
use crate::policy::WasmError;
use beacongw_core::WasmCapabilities;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListResourcesResult, ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams,
    ReadResourceResponse, ReadResourceResult, Resource, ResourceContents, ServerCapabilities,
    ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData as McpError, ServerHandler};
use std::collections::HashMap;
use std::sync::Arc;
use wasmtime::component::{Component, Linker};
use wasmtime::Store;

pub mod bindings {
    wasmtime::component::bindgen!({
        path: "wit/mcp-provider.wit",
        world: "mcp-provider",
        imports: { default: async },
        exports: { default: async },
    });
}

use bindings::exports::beacongw::mcp::provider::{ResourceDef, ToolDef, ToolResult};
use bindings::{McpProvider, McpProviderPre};

/// Compiled & pre-linked native WIT MCP provider plugin.
#[derive(Clone)]
pub struct WasmProviderPlugin {
    engine: Arc<WasmEngine>,
    instance_pre: Arc<McpProviderPre<WasmHostState>>,
    env: Arc<HashMap<String, String>>,
    capabilities: Arc<WasmCapabilities>,
    server_id: String,
}

impl WasmProviderPlugin {
    /// Pre-link a compiled Component Model plugin against WASI + WASI-HTTP.
    pub fn new(
        engine: Arc<WasmEngine>,
        component: &Component,
        server_id: impl Into<String>,
        env: HashMap<String, String>,
        capabilities: WasmCapabilities,
    ) -> Result<Self, WasmError> {
        let mut linker: Linker<WasmHostState> = Linker::new(engine.engine());
        wasmtime_wasi::p2::add_to_linker_async(&mut linker)
            .map_err(|e| WasmError::Compile(format!("WASI linker error: {}", e)))?;
        wasmtime_wasi_http::add_only_http_to_linker_async(&mut linker)
            .map_err(|e| WasmError::Compile(format!("WASI-HTTP linker error: {}", e)))?;

        let instance_pre = linker
            .instantiate_pre(component)
            .map_err(|e| WasmError::Compile(format!("component pre-instantiation error: {}", e)))?;
        let provider_pre = McpProviderPre::new(instance_pre)
            .map_err(|e| WasmError::Compile(format!("provider world mismatch: {}", e)))?;

        Ok(Self {
            engine,
            instance_pre: Arc::new(provider_pre),
            env: Arc::new(env),
            capabilities: Arc::new(capabilities),
            server_id: server_id.into(),
        })
    }

    fn new_store(&self) -> Result<Store<WasmHostState>, WasmError> {
        let host = WasmHostState::new(&self.env, Arc::clone(&self.capabilities), |_| {})?;
        let mut store = Store::new(self.engine.engine(), host);
        store.limiter(|state| &mut state.limits);
        store.set_epoch_deadline(WasmEngine::timeout_ticks(self.capabilities.timeout_ms));
        store
            .set_fuel(WasmEngine::initial_fuel(self.capabilities.max_fuel))
            .map_err(|e| WasmError::Execution(format!("failed to set fuel: {e}")))?;
        Ok(store)
    }

    async fn instantiate(&self) -> Result<(Store<WasmHostState>, McpProvider), WasmError> {
        let mut store = self.new_store()?;
        let bindings = self
            .instance_pre
            .instantiate_async(&mut store)
            .await
            .map_err(|e| self.map_trap(e))?;
        Ok((store, bindings))
    }

    fn map_trap(&self, err: wasmtime::Error) -> WasmError {
        if err.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::Interrupt) {
            return WasmError::Timeout(self.capabilities.timeout_ms);
        }
        let msg = format!("{err:#}");
        if msg.contains("epoch") || msg.contains("interrupt") {
            WasmError::Timeout(self.capabilities.timeout_ms)
        } else {
            WasmError::Execution(msg)
        }
    }

    /// Invoke `beacongw:mcp/provider.list-tools` in a fresh stateless instance.
    pub async fn list_tools(&self) -> Result<Vec<ToolDef>, WasmError> {
        let (mut store, bindings) = self.instantiate().await?;
        let res = bindings
            .beacongw_mcp_provider()
            .call_list_tools(&mut store)
            .await
            .map_err(|e| self.map_trap(e))?;
        res.map_err(WasmError::Execution)
    }

    /// Invoke `beacongw:mcp/provider.call-tool` in a fresh stateless instance.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments_json: &str,
    ) -> Result<ToolResult, WasmError> {
        let (mut store, bindings) = self.instantiate().await?;
        let res = bindings
            .beacongw_mcp_provider()
            .call_call_tool(&mut store, name, arguments_json)
            .await
            .map_err(|e| self.map_trap(e))?;
        res.map_err(WasmError::Execution)
    }

    /// Invoke `beacongw:mcp/provider.list-resources` in a fresh stateless instance.
    pub async fn list_resources(&self) -> Result<Vec<ResourceDef>, WasmError> {
        let (mut store, bindings) = self.instantiate().await?;
        let res = bindings
            .beacongw_mcp_provider()
            .call_list_resources(&mut store)
            .await
            .map_err(|e| self.map_trap(e))?;
        res.map_err(WasmError::Execution)
    }

    /// Invoke `beacongw:mcp/provider.read-resource` in a fresh stateless instance.
    pub async fn read_resource(&self, uri: &str) -> Result<String, WasmError> {
        let (mut store, bindings) = self.instantiate().await?;
        let res = bindings
            .beacongw_mcp_provider()
            .call_read_resource(&mut store, uri)
            .await
            .map_err(|e| self.map_trap(e))?;
        res.map_err(WasmError::Execution)
    }

    /// Spawn an in-process `rmcp` server over `tokio::io::duplex` and return the
    /// client side `(ReadHalf, WriteHalf)` ready for `rmcp::service::serve_client`.
    pub fn spawn_in_process_mcp_transport(
        self,
    ) -> (
        tokio::io::ReadHalf<tokio::io::DuplexStream>,
        tokio::io::WriteHalf<tokio::io::DuplexStream>,
    ) {
        let (client_io, server_io) = tokio::io::duplex(256 * 1024);
        let server_id = self.server_id.clone();
        let handler = WasmMcpServerHandler { plugin: self };

        tokio::spawn(async move {
            match rmcp::service::serve_server(handler, server_io).await {
                Ok(running) => {
                    let _ = running.waiting().await;
                }
                Err(e) => {
                    tracing::warn!(
                        server_id = %server_id,
                        error = %e,
                        "In-process WASM MCP server bridge exited with error"
                    );
                }
            }
        });

        tokio::io::split(client_io)
    }
}

/// `rmcp::ServerHandler` adapter exposing a `WasmProviderPlugin` as a standard MCP server.
#[derive(Clone)]
struct WasmMcpServerHandler {
    plugin: WasmProviderPlugin,
}

impl ServerHandler for WasmMcpServerHandler {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::default();
        info.capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_resources()
            .build();
        info.server_info = Implementation::new(
            format!("wasm:{}", self.plugin.server_id),
            env!("CARGO_PKG_VERSION"),
        );
        info
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let defs = self
            .plugin
            .list_tools()
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;

        let tools =
            defs.into_iter()
                .map(|d| {
                    let schema_map = serde_json::from_str::<
                        serde_json::Map<String, serde_json::Value>,
                    >(&d.input_schema_json)
                    .unwrap_or_else(|_| {
                        let mut m = serde_json::Map::new();
                        m.insert("type".into(), serde_json::Value::String("object".into()));
                        m
                    });
                    Tool::new(
                        d.name,
                        d.description.unwrap_or_default(),
                        Arc::new(schema_map),
                    )
                })
                .collect();

        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let args_json = match request.arguments {
            Some(map) => serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_string()),
            None => "{}".to_string(),
        };

        let result = self
            .plugin
            .call_tool(request.name.as_ref(), &args_json)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;

        let content = vec![ContentBlock::text(result.content)];
        let call_result = if result.is_error {
            CallToolResult::error(content)
        } else {
            CallToolResult::success(content)
        };
        Ok(call_result.into())
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        let defs = self
            .plugin
            .list_resources()
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;

        let resources = defs
            .into_iter()
            .map(|r| {
                let mut res = Resource::new(r.uri, r.name);
                res.description = r.description;
                res.mime_type = r.mime_type;
                res
            })
            .collect();

        Ok(ListResourcesResult::with_all_items(resources))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        let text = self
            .plugin
            .read_resource(&request.uri)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;

        Ok(ReadResourceResult::new(vec![ResourceContents::text(text, request.uri)]).into())
    }
}
