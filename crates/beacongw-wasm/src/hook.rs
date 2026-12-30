//! Gateway request/response middleware hook runner (`beacongw:gateway/hook@0.1.0`).

use crate::engine::WasmEngine;
use crate::http::WasmHostState;
use crate::policy::WasmError;
use beacongw_core::WasmCapabilities;
use std::collections::HashMap;
use std::sync::Arc;
use wasmtime::component::{Component, Linker};
use wasmtime::Store;

pub mod bindings {
    wasmtime::component::bindgen!({
        path: "wit/gateway-hook.wit",
        world: "gateway-hook",
        imports: { default: async },
        exports: { default: async },
    });
}

pub use bindings::exports::beacongw::gateway::hook::{
    AfterDecision, BeforeDecision, CallContext, ResponseContext,
};
use bindings::{GatewayHook, GatewayHookPre};

/// Compiled & pre-linked gateway middleware hook plugin.
#[derive(Clone)]
pub struct WasmHookPlugin {
    engine: Arc<WasmEngine>,
    instance_pre: Arc<GatewayHookPre<WasmHostState>>,
    env: Arc<HashMap<String, String>>,
    capabilities: Arc<WasmCapabilities>,
    name: String,
}

impl WasmHookPlugin {
    /// Pre-link a compiled gateway hook component.
    pub fn new(
        engine: Arc<WasmEngine>,
        component: &Component,
        name: impl Into<String>,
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
            .map_err(|e| WasmError::Compile(format!("hook pre-instantiation error: {}", e)))?;
        let hook_pre = GatewayHookPre::new(instance_pre)
            .map_err(|e| WasmError::Compile(format!("hook world mismatch: {}", e)))?;

        Ok(Self {
            engine,
            instance_pre: Arc::new(hook_pre),
            env: Arc::new(env),
            capabilities: Arc::new(capabilities),
            name: name.into(),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    async fn instantiate(&self) -> Result<(Store<WasmHostState>, GatewayHook), WasmError> {
        let host = WasmHostState::new(&self.env, Arc::clone(&self.capabilities), |_| {})?;
        let mut store = Store::new(self.engine.engine(), host);
        store.limiter(|s| &mut s.limits);
        store.set_epoch_deadline(WasmEngine::timeout_ticks(self.capabilities.timeout_ms));
        store
            .set_fuel(WasmEngine::initial_fuel(self.capabilities.max_fuel))
            .map_err(|e| WasmError::Execution(format!("failed to set fuel: {e}")))?;

        let hook = self
            .instance_pre
            .instantiate_async(&mut store)
            .await
            .map_err(|e| WasmError::Execution(e.to_string()))?;
        Ok((store, hook))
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

    /// Execute `beacongw:gateway/hook.before-call`.
    pub async fn before_call(&self, ctx: &CallContext) -> Result<BeforeDecision, WasmError> {
        let (mut store, hook) = self.instantiate().await?;
        let res = hook
            .beacongw_gateway_hook()
            .call_before_call(&mut store, ctx)
            .await
            .map_err(|e| self.map_trap(e))?;
        res.map_err(WasmError::Execution)
    }

    /// Execute `beacongw:gateway/hook.after-call`.
    pub async fn after_call(&self, ctx: &ResponseContext) -> Result<AfterDecision, WasmError> {
        let (mut store, hook) = self.instantiate().await?;
        let res = hook
            .beacongw_gateway_hook()
            .call_after_call(&mut store, ctx)
            .await
            .map_err(|e| self.map_trap(e))?;
        res.map_err(WasmError::Execution)
    }
}

/// Ordered chain of WASM middleware hooks executed around MCP tool calls.
#[derive(Clone, Default)]
pub struct WasmHookChain {
    hooks: Vec<WasmHookPlugin>,
}

impl WasmHookChain {
    pub fn new(hooks: Vec<WasmHookPlugin>) -> Self {
        Self { hooks }
    }

    pub fn is_empty(&self) -> bool {
        self.hooks.is_empty()
    }

    pub fn hooks(&self) -> &[WasmHookPlugin] {
        &self.hooks
    }

    /// Run all `before-call` hooks in order. Stops immediately on `Deny`.
    pub async fn run_before(&self, mut ctx: CallContext) -> Result<BeforeDecision, WasmError> {
        let mut rewritten = false;
        for hook in &self.hooks {
            match hook.before_call(&ctx).await? {
                BeforeDecision::Allow => {}
                BeforeDecision::Rewrite(new_args) => {
                    ctx.arguments_json = new_args;
                    rewritten = true;
                }
                BeforeDecision::Deny(reason) => {
                    return Ok(BeforeDecision::Deny(reason));
                }
            }
        }
        if rewritten {
            Ok(BeforeDecision::Rewrite(ctx.arguments_json))
        } else {
            Ok(BeforeDecision::Allow)
        }
    }

    /// Run all `after-call` hooks in order, threading any rewritten content through.
    pub async fn run_after(&self, mut ctx: ResponseContext) -> Result<AfterDecision, WasmError> {
        let mut rewritten = false;
        for hook in &self.hooks {
            match hook.after_call(&ctx).await? {
                AfterDecision::Pass => {}
                AfterDecision::Rewrite(new_content) => {
                    ctx.content = new_content;
                    rewritten = true;
                }
            }
        }
        if rewritten {
            Ok(AfterDecision::Rewrite(ctx.content))
        } else {
            Ok(AfterDecision::Pass)
        }
    }
}
