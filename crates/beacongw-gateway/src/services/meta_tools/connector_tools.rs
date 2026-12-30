//! In-chat connector discovery, connection management, schema lookup, and parallel execution meta-tools.
//!
//! These `beacongw_*` tools give AI agents a Composio-like experience inside any MCP client:
//! - `beacongw_discover_connectors`: Natural-language discovery across the 67+ built-in official MCP connectors
//! - `beacongw_manage_connections`: Inspect connected/unconnected accounts and return in-chat sign-in/connect links
//! - `beacongw_wait_for_connection`: Poll `ServerManager` until an account finishes OAuth and becomes `Connected`
//! - `beacongw_get_tool_schemas`: Batch-fetch full JSON `inputSchema` for multiple qualified tool names
//! - `beacongw_execute_tools`: Run multiple authorized backend tool calls in parallel or sequentially

use std::time::{Duration, Instant};

use async_trait::async_trait;
use beacongw_core::connector::{ConnectorCatalog, ConnectorFamily, SupportTier};
use beacongw_core::FeatureType;
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{json, Value};
use tokio::sync::Semaphore;

use super::registry::{MetaTool, MetaToolCall, MetaToolError};
use crate::pool::{ConnectionStatus, ServerKey};

fn text_result(v: Value) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(v.to_string())])
}

async fn resolve_space_id(call: &MetaToolCall<'_>) -> Result<uuid::Uuid, MetaToolError> {
    if let Some(raw) = call
        .args
        .get("space_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return uuid::Uuid::parse_str(raw)
            .map_err(|_| MetaToolError::InvalidArgument(format!("space_id is not a UUID: {raw}")));
    }
    let resolved = call
        .ctx
        .resolver
        .resolve(call.session_id, Some(call.client_id))
        .await?;
    resolved
        .space_id
        .ok_or_else(|| MetaToolError::Internal("No active Space resolved for this session".into()))
}

async fn effective_base_url(call: &MetaToolCall<'_>) -> String {
    if let Some(state_lock) = &call.ctx.gateway_state {
        let guard = state_lock.read().await;
        return guard
            .public_base_url
            .clone()
            .unwrap_or_else(|| guard.base_url.clone())
            .trim_end_matches('/')
            .to_string();
    }
    "http://127.0.0.1:45820".to_string()
}

// ============================================================================
// 1. beacongw_discover_connectors
// ============================================================================

pub struct DiscoverConnectorsTool;

#[async_trait]
impl MetaTool for DiscoverConnectorsTool {
    fn name(&self) -> &'static str {
        "beacongw_discover_connectors"
    }

    fn description(&self) -> &'static str {
        "Search BeaconGW's built-in catalog of 67+ official MCP servers and API connectors \
         (Google Workspace Gmail/Calendar/Drive/Docs/Sheets/Slides/Tasks/Contacts/Chat, \
         Linear, GitHub, InstaBox, Supabase, Cloudflare, Stripe, Slack, Notion, Playwright, etc.). \
         Returns matching connectors annotated with whether they are already installed/connected in this Space."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Natural-language search query (e.g. 'read emails', 'google calendar', 'linear issues', 'instabox sandbox', 'stripe payments'). Omit or leave empty to list featured connectors."
                },
                "family": {
                    "type": "string",
                    "enum": ["google_workspace", "development", "infrastructure", "communication", "knowledge", "business", "search_and_data", "personal"],
                    "description": "Optional product family filter."
                },
                "support_tier": {
                    "type": "string",
                    "enum": ["official_mcp", "api_connector", "local_helper", "community"],
                    "description": "Optional support tier filter."
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 50,
                    "description": "Maximum connectors to return (default 15)."
                },
                "space_id": {
                    "type": "string",
                    "description": "Optional Space UUID (defaults to the caller's active Space)."
                }
            }
        })
    }

    async fn call(&self, call: MetaToolCall<'_>) -> Result<CallToolResult, MetaToolError> {
        let query = call
            .args
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let family = call
            .args
            .get("family")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| serde_json::from_value::<ConnectorFamily>(Value::String(s.to_string())))
            .transpose()
            .map_err(|_| MetaToolError::InvalidArgument("Invalid family filter".into()))?;
        let support_tier = call
            .args
            .get("support_tier")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| serde_json::from_value::<SupportTier>(Value::String(s.to_string())))
            .transpose()
            .map_err(|_| MetaToolError::InvalidArgument("Invalid support_tier filter".into()))?;
        let limit = call
            .args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(15)
            .clamp(1, 50) as usize;

        let catalog = ConnectorCatalog::builtin();
        let matches = catalog.search(query, family, support_tier);

        let space_id = resolve_space_id(&call).await.ok();
        let installed = match (&call.ctx.installed_server_repo, space_id) {
            (Some(repo), Some(sid)) => repo
                .list_for_space(&sid.to_string())
                .await
                .unwrap_or_default(),
            _ => Vec::new(),
        };

        let mut items: Vec<Value> = Vec::new();
        for c in matches.into_iter().take(limit) {
            let prefix = format!("{}--", c.id.to_ascii_lowercase());
            let mut matching_accounts: Vec<Value> = Vec::new();
            for s in installed.iter().filter(|s| {
                s.server_id.eq_ignore_ascii_case(&c.id)
                    || s.server_id.to_ascii_lowercase().starts_with(&prefix)
            }) {
                let status = match (&call.ctx.server_manager, space_id) {
                    (Some(mgr), Some(sid)) => {
                        let key = ServerKey::new(sid, &s.server_id);
                        let st = mgr
                            .get_status(&key)
                            .await
                            .map(|(s, ..)| s)
                            .unwrap_or(ConnectionStatus::Disconnected);
                        format!("{st:?}").to_lowercase()
                    }
                    _ => if s.enabled { "enabled" } else { "disabled" }.to_string(),
                };
                matching_accounts.push(json!({
                    "server_id": s.server_id,
                    "name": s.display_name(),
                    "enabled": s.enabled,
                    "status": status,
                }));
            }
            let is_installed = !matching_accounts.is_empty();
            items.push(json!({
                "id": c.id,
                "name": c.name,
                "provider": c.provider,
                "family": c.family,
                "category": c.category,
                "support_tier": c.support_tier,
                "description": c.description,
                "auth_type": c.auth.auth_type,
                "requires_approval_protocol": c.auth.requires_approval_protocol,
                "default_permissions": c.default_permissions,
                "installed": is_installed,
                "installed_accounts": matching_accounts,
                "next_step": if is_installed {
                    "Already installed — use beacongw_search_tools or beacongw_manage_connections to inspect status."
                } else {
                    "Not connected yet — call beacongw_manage_connections with action='connect' and connector_id to get an in-chat sign-in link."
                }
            }));
        }

        Ok(text_result(json!({
            "catalog_version": catalog.version,
            "total_catalog_connectors": catalog.connectors.len(),
            "returned": items.len(),
            "connectors": items,
        })))
    }
}

// ============================================================================
// 2. beacongw_manage_connections
// ============================================================================

pub struct ManageConnectionsTool;

#[async_trait]
impl MetaTool for ManageConnectionsTool {
    fn name(&self) -> &'static str {
        "beacongw_manage_connections"
    }

    fn description(&self) -> &'static str {
        "List connected accounts and their live connection status in the Space, or generate an \
         in-chat connect / OAuth sign-in link for a connector or installed server that needs authentication."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "connect"],
                    "description": "'list' shows all installed servers/accounts and their connection status. 'connect' returns an interactive sign-in / setup link and instructions for a connector_id or server_id."
                },
                "connector_id": {
                    "type": "string",
                    "description": "Catalog connector ID (e.g. 'google-calendar', 'google-gmail', 'linear', 'instabox', 'github') when action='connect'."
                },
                "server_id": {
                    "type": "string",
                    "description": "Existing installed server_id to re-authenticate or check status when action='connect'."
                },
                "account_label": {
                    "type": "string",
                    "description": "Optional friendly account label (e.g. 'Personal', 'Work') when connecting a new account."
                },
                "space_id": {
                    "type": "string",
                    "description": "Optional Space UUID (defaults to the caller's active Space)."
                }
            },
            "required": ["action"]
        })
    }

    async fn call(&self, call: MetaToolCall<'_>) -> Result<CallToolResult, MetaToolError> {
        let action = call
            .args
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| MetaToolError::InvalidArgument("action is required".into()))?;
        let space_id = resolve_space_id(&call).await?;
        let base_url = effective_base_url(&call).await;

        match action {
            "list" => {
                let installed = match &call.ctx.installed_server_repo {
                    Some(repo) => repo.list_for_space(&space_id.to_string()).await?,
                    None => Vec::new(),
                };
                let mut accounts: Vec<Value> = Vec::with_capacity(installed.len());
                for s in installed {
                    let status = match &call.ctx.server_manager {
                        Some(m) => {
                            let key = ServerKey::new(space_id, &s.server_id);
                            m.get_status(&key)
                                .await
                                .map(|(s, ..)| s)
                                .unwrap_or(ConnectionStatus::Disconnected)
                        }
                        None => ConnectionStatus::Disconnected,
                    };
                    let needs_auth = matches!(status, ConnectionStatus::AuthRequired);
                    accounts.push(json!({
                        "server_id": s.server_id,
                        "name": s.display_name(),
                        "enabled": s.enabled,
                        "status": status,
                        "needs_auth": needs_auth,
                        "connect_url": if needs_auth {
                            Some(format!("{base_url}/#servers?server={}", s.server_id))
                        } else {
                            None
                        }
                    }));
                }
                Ok(text_result(json!({
                    "space_id": space_id,
                    "total": accounts.len(),
                    "accounts": accounts,
                })))
            }
            "connect" => {
                let connector_id = call
                    .args
                    .get("connector_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let server_id = call
                    .args
                    .get("server_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let account_label = call
                    .args
                    .get("account_label")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());

                if connector_id.is_none() && server_id.is_none() {
                    return Err(MetaToolError::InvalidArgument(
                        "connect requires either connector_id or server_id".into(),
                    ));
                }

                let catalog = ConnectorCatalog::builtin();
                let connector = connector_id
                    .and_then(|id| catalog.get(id))
                    .or_else(|| server_id.and_then(|id| catalog.get(id)));

                // Check if an existing installed server matches
                let existing = if let Some(repo) = &call.ctx.installed_server_repo {
                    let all = repo
                        .list_for_space(&space_id.to_string())
                        .await
                        .unwrap_or_default();
                    let target = server_id.or(connector_id).unwrap_or("");
                    all.into_iter().find(|s| {
                        s.server_id.eq_ignore_ascii_case(target)
                            || s.server_id
                                .to_ascii_lowercase()
                                .starts_with(&format!("{}--", target.to_ascii_lowercase()))
                    })
                } else {
                    None
                };

                if let Some(srv) = existing {
                    let status = match &call.ctx.server_manager {
                        Some(m) => {
                            let key = ServerKey::new(space_id, &srv.server_id);
                            m.get_status(&key)
                                .await
                                .map(|(s, ..)| s)
                                .unwrap_or(ConnectionStatus::Disconnected)
                        }
                        None => ConnectionStatus::Disconnected,
                    };
                    if status == ConnectionStatus::Connected {
                        return Ok(text_result(json!({
                            "status": "already_connected",
                            "server_id": srv.server_id,
                            "name": srv.display_name(),
                            "message": format!("{} is already connected and ready to use.", srv.display_name()),
                        })));
                    }
                    let connect_url = format!("{base_url}/#servers?server={}", srv.server_id);
                    return Ok(text_result(json!({
                        "status": "auth_required",
                        "server_id": srv.server_id,
                        "name": srv.display_name(),
                        "connection_status": status,
                        "connect_url": connect_url,
                        "instructions": format!(
                            "Ask the user to open {} to finish authenticating {}, then call beacongw_wait_for_connection(server_id='{}').",
                            connect_url, srv.display_name(), srv.server_id
                        ),
                    })));
                }

                let Some(conn) = connector else {
                    return Err(MetaToolError::InvalidArgument(format!(
                        "Unknown connector_id or server_id '{}'. Call beacongw_discover_connectors to find valid IDs.",
                        connector_id.or(server_id).unwrap_or("")
                    )));
                };

                let label_query = account_label
                    .map(|l| format!("&label={}", urlencoding::encode(l)))
                    .unwrap_or_default();
                let connect_url = format!(
                    "{base_url}/#marketplace?connect={}{label_query}",
                    urlencoding::encode(&conn.id)
                );

                Ok(text_result(json!({
                    "status": "install_and_connect_required",
                    "connector_id": conn.id,
                    "name": conn.name,
                    "provider": conn.provider,
                    "support_tier": conn.support_tier,
                    "auth_type": conn.auth.auth_type,
                    "scopes": conn.auth.scopes,
                    "requires_approval_protocol": conn.auth.requires_approval_protocol,
                    "obtain_url": conn.auth.obtain_url,
                    "connect_url": connect_url,
                    "default_permissions": conn.default_permissions,
                    "instructions": format!(
                        "{} is not connected yet. Share this link with the user to connect it in BeaconGW: {}. {}",
                        conn.name,
                        connect_url,
                        conn.auth.instructions.as_deref().unwrap_or("After the user completes authorization, call beacongw_wait_for_connection.")
                    ),
                })))
            }
            other => Err(MetaToolError::InvalidArgument(format!(
                "Unknown action '{other}'. Expected 'list' or 'connect'."
            ))),
        }
    }
}

// ============================================================================
// 3. beacongw_wait_for_connection
// ============================================================================

pub struct WaitForConnectionTool;

#[async_trait]
impl MetaTool for WaitForConnectionTool {
    fn name(&self) -> &'static str {
        "beacongw_wait_for_connection"
    }

    fn description(&self) -> &'static str {
        "Wait for a server or connector to finish authenticating and become Connected, \
         so the AI can seamlessly resume the user's task once sign-in completes."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "server_id": {
                    "type": "string",
                    "description": "Server ID or connector ID prefix to wait for (e.g. 'google-calendar' or 'google-gmail--work')."
                },
                "timeout_seconds": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 180,
                    "description": "Maximum seconds to wait before returning current status (default 60)."
                },
                "space_id": {
                    "type": "string",
                    "description": "Optional Space UUID (defaults to the caller's active Space)."
                }
            },
            "required": ["server_id"]
        })
    }

    async fn call(&self, call: MetaToolCall<'_>) -> Result<CallToolResult, MetaToolError> {
        let server_id = call
            .args
            .get("server_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| MetaToolError::InvalidArgument("server_id is required".into()))?;
        let timeout_secs = call
            .args
            .get("timeout_seconds")
            .and_then(Value::as_u64)
            .unwrap_or(60)
            .clamp(1, 180);
        let space_id = resolve_space_id(&call).await?;

        let Some(mgr) = &call.ctx.server_manager else {
            return Err(MetaToolError::Internal(
                "ServerManager is not wired into MetaToolContext".into(),
            ));
        };

        let start = Instant::now();
        let deadline = Duration::from_secs(timeout_secs);
        let key = ServerKey::new(space_id, server_id);

        loop {
            let last_status = mgr
                .get_status(&key)
                .await
                .map(|(s, ..)| s)
                .unwrap_or(ConnectionStatus::Disconnected);
            if last_status == ConnectionStatus::Connected {
                return Ok(text_result(json!({
                    "connected": true,
                    "server_id": server_id,
                    "status": last_status,
                    "waited_ms": start.elapsed().as_millis() as u64,
                })));
            }
            if start.elapsed() >= deadline {
                return Ok(text_result(json!({
                    "connected": false,
                    "server_id": server_id,
                    "status": last_status,
                    "waited_ms": start.elapsed().as_millis() as u64,
                    "message": "Timed out waiting for connection. Ask the user to complete sign-in and retry.",
                })));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
}

// ============================================================================
// 4. beacongw_get_tool_schemas
// ============================================================================

pub struct GetToolSchemasTool;

#[async_trait]
impl MetaTool for GetToolSchemasTool {
    fn name(&self) -> &'static str {
        "beacongw_get_tool_schemas"
    }

    fn description(&self) -> &'static str {
        "Retrieve full JSON input schemas and descriptions for one or more qualified tool names \
         in the current Space in a single batch call."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "tools": {
                    "type": "array",
                    "items": { "type": "string" },
                    "minItems": 1,
                    "maxItems": 25,
                    "description": "List of qualified tool names (e.g. ['google-gmail_search_messages', 'linear_list_issues'])."
                },
                "space_id": {
                    "type": "string",
                    "description": "Optional Space UUID (defaults to the caller's active Space)."
                }
            },
            "required": ["tools"]
        })
    }

    async fn call(&self, call: MetaToolCall<'_>) -> Result<CallToolResult, MetaToolError> {
        let requested: Vec<String> = call
            .args
            .get("tools")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default();

        if requested.is_empty() || requested.len() > 25 {
            return Err(MetaToolError::InvalidArgument(
                "tools must be a non-empty array of 1..25 tool names".into(),
            ));
        }

        let space_id = resolve_space_id(&call).await?;
        let features = call
            .ctx
            .server_feature_repo
            .list_for_space(&space_id.to_string())
            .await?;

        let mut schemas = Vec::new();
        let mut missing = Vec::new();

        for name in &requested {
            if let Some(f) = features.iter().find(|f| {
                f.feature_type == FeatureType::Tool
                    && (f.qualified_name() == *name || f.feature_name == *name)
            }) {
                let raw_tool = f.raw_json.as_ref();
                schemas.push(json!({
                    "name": f.qualified_name(),
                    "server_id": f.server_id,
                    "available": f.is_available,
                    "description": f.description,
                    "inputSchema": raw_tool.and_then(|v| v.get("inputSchema")).cloned(),
                    "annotations": raw_tool.and_then(|v| v.get("annotations")).cloned(),
                }));
            } else {
                missing.push(name.clone());
            }
        }

        Ok(text_result(json!({
            "space_id": space_id,
            "schemas": schemas,
            "missing": missing,
        })))
    }
}

// ============================================================================
// 5. beacongw_execute_tools
// ============================================================================

pub struct ExecuteToolsTool;

#[async_trait]
impl MetaTool for ExecuteToolsTool {
    fn name(&self) -> &'static str {
        "beacongw_execute_tools"
    }

    fn description(&self) -> &'static str {
        "Execute one or more authorized backend tools in parallel or sequentially. \
         Returns per-call results, errors, and execution durations."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "calls": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 20,
                    "items": {
                        "type": "object",
                        "properties": {
                            "tool": { "type": "string", "description": "Qualified tool name." },
                            "arguments": { "type": "object", "description": "JSON arguments object for the tool." }
                        },
                        "required": ["tool"]
                    },
                    "description": "Ordered list of tool calls to execute."
                },
                "parallel": {
                    "type": "boolean",
                    "description": "When true (default), execute calls concurrently up to max_concurrency."
                },
                "max_concurrency": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 10,
                    "description": "Maximum concurrent tool calls when parallel=true (default 5)."
                }
            },
            "required": ["calls"]
        })
    }

    async fn call(&self, call: MetaToolCall<'_>) -> Result<CallToolResult, MetaToolError> {
        let Some(routing) = call.ctx.routing_service.clone() else {
            return Err(MetaToolError::Internal(
                "RoutingService is not wired into MetaToolContext".into(),
            ));
        };

        let raw_calls = call
            .args
            .get("calls")
            .and_then(Value::as_array)
            .ok_or_else(|| MetaToolError::InvalidArgument("calls array is required".into()))?;
        if raw_calls.is_empty() || raw_calls.len() > 20 {
            return Err(MetaToolError::InvalidArgument(
                "calls must contain between 1 and 20 items".into(),
            ));
        }

        let mut parsed_calls = Vec::with_capacity(raw_calls.len());
        for (idx, entry) in raw_calls.iter().enumerate() {
            let tool = entry
                .get("tool")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    MetaToolError::InvalidArgument(format!("calls[{idx}].tool is required"))
                })?;
            if tool.starts_with("beacongw_") {
                return Err(MetaToolError::InvalidArgument(format!(
                    "calls[{idx}].tool cannot recursively invoke meta-tool '{tool}'"
                )));
            }
            let args = entry.get("arguments").cloned().unwrap_or_else(|| json!({}));
            parsed_calls.push((idx, tool.to_string(), args));
        }

        let parallel = call
            .args
            .get("parallel")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let max_concurrency = call
            .args
            .get("max_concurrency")
            .and_then(Value::as_u64)
            .unwrap_or(5)
            .clamp(1, 10) as usize;

        let resolved = call
            .ctx
            .resolver
            .resolve(call.session_id, Some(call.client_id))
            .await?;
        let space_id = resolved.space_id.ok_or_else(|| {
            MetaToolError::Internal("No active Space resolved for this session".into())
        })?;
        let feature_set_ids = resolved.feature_set_ids;

        let mut results: Vec<(usize, Value)> = Vec::with_capacity(parsed_calls.len());

        if parallel {
            let sem = std::sync::Arc::new(Semaphore::new(max_concurrency));
            let mut handles = Vec::with_capacity(parsed_calls.len());
            for (idx, tool, args) in parsed_calls {
                let permit =
                    sem.clone().acquire_owned().await.map_err(|_| {
                        MetaToolError::Internal("Concurrency semaphore closed".into())
                    })?;
                let routing = routing.clone();
                let fs_ids = feature_set_ids.clone();
                handles.push(tokio::spawn(async move {
                    let _permit = permit;
                    let started = Instant::now();
                    let out = match routing.call_tool(space_id, &fs_ids, &tool, args).await {
                        Ok(res) => json!({
                            "index": idx,
                            "tool": tool,
                            "server_id": res.server_id,
                            "ok": !res.is_error,
                            "is_error": res.is_error,
                            "duration_ms": started.elapsed().as_millis() as u64,
                            "content": res.content,
                            "structured_content": res.structured_content,
                        }),
                        Err(e) => json!({
                            "index": idx,
                            "tool": tool,
                            "ok": false,
                            "is_error": true,
                            "duration_ms": started.elapsed().as_millis() as u64,
                            "error": e.to_string(),
                        }),
                    };
                    (idx, out)
                }));
            }
            for h in handles {
                let item = h
                    .await
                    .map_err(|e| MetaToolError::Internal(format!("Tool task panicked: {e}")))?;
                results.push(item);
            }
            results.sort_by_key(|(idx, _)| *idx);
        } else {
            for (idx, tool, args) in parsed_calls {
                let started = Instant::now();
                let out = match routing
                    .call_tool(space_id, &feature_set_ids, &tool, args)
                    .await
                {
                    Ok(res) => json!({
                        "index": idx,
                        "tool": tool,
                        "server_id": res.server_id,
                        "ok": !res.is_error,
                        "is_error": res.is_error,
                        "duration_ms": started.elapsed().as_millis() as u64,
                        "content": res.content,
                        "structured_content": res.structured_content,
                    }),
                    Err(e) => json!({
                        "index": idx,
                        "tool": tool,
                        "ok": false,
                        "is_error": true,
                        "duration_ms": started.elapsed().as_millis() as u64,
                        "error": e.to_string(),
                    }),
                };
                results.push((idx, out));
            }
        }

        let ordered: Vec<Value> = results.into_iter().map(|(_, v)| v).collect();
        let succeeded = ordered
            .iter()
            .filter(|v| v.get("ok").and_then(Value::as_bool) == Some(true))
            .count();

        Ok(text_result(json!({
            "parallel": parallel,
            "total": ordered.len(),
            "succeeded": succeeded,
            "failed": ordered.len() - succeeded,
            "results": ordered,
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discover_connectors_tool_metadata_is_valid() {
        let tool = DiscoverConnectorsTool;
        assert_eq!(tool.name(), "beacongw_discover_connectors");
        assert!(!tool.is_write());
        let schema = tool.input_schema();
        assert_eq!(schema["type"], "object");
        assert!(schema["properties"]["query"].is_object());
    }

    #[test]
    fn manage_connections_tool_metadata_is_valid() {
        let tool = ManageConnectionsTool;
        assert_eq!(tool.name(), "beacongw_manage_connections");
        assert!(!tool.is_write());
        let schema = tool.input_schema();
        assert_eq!(schema["required"][0], "action");
    }

    #[test]
    fn execute_tools_schema_requires_calls() {
        let tool = ExecuteToolsTool;
        assert_eq!(tool.name(), "beacongw_execute_tools");
        let schema = tool.input_schema();
        assert_eq!(schema["required"][0], "calls");
    }
}
