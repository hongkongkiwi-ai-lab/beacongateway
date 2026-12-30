//! Automation meta-tools for AI agents:
//!
//! - `beacongw_manage_triggers` — Create, list, update, delete, enable/disable, and manually fire webhook/interval/cron triggers.
//! - `beacongw_manage_workflows` — Create, list, update, delete, and run reusable multi-step tool workflows.

use async_trait::async_trait;
use beacongw_core::automation::{
    load_automation_store, save_automation_store, AutomationStore, TriggerAction,
    TriggerDefinition, TriggerKind, WorkflowDefinition, WorkflowStep,
};
use chrono::Utc;
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{json, Value};
use uuid::Uuid;

use super::registry::{MetaTool, MetaToolCall, MetaToolError};
use crate::services::automation::{execute_trigger, execute_workflow};

fn text_result(v: Value) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(v.to_string())])
}

async fn resolve_space_id(call: &MetaToolCall<'_>) -> Result<Uuid, MetaToolError> {
    if let Some(raw) = call
        .args
        .get("space_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Uuid::parse_str(raw).map_err(|_| {
            MetaToolError::InvalidArgument(format!("space_id is not a UUID: '{raw}'"))
        });
    }
    if let Ok(resolved) = call
        .ctx
        .resolver
        .resolve(call.session_id, Some(call.client_id))
        .await
    {
        if let Some(sid) = resolved.space_id {
            return Ok(sid);
        }
    }
    if let Ok(Some(default_space)) = call.ctx.space_repo.get_default().await {
        return Ok(default_space.id);
    }
    Err(MetaToolError::Internal(
        "No active Space resolved for this session".into(),
    ))
}

async fn base_webhook_url(call: &MetaToolCall<'_>) -> String {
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
// 1. beacongw_manage_triggers
// ============================================================================

pub struct ManageTriggersTool;

#[async_trait]
impl MetaTool for ManageTriggersTool {
    fn name(&self) -> &'static str {
        "beacongw_manage_triggers"
    }

    fn is_write(&self) -> bool {
        true
    }

    fn description(&self) -> &'static str {
        "Create, list, update, delete, enable/disable, or manually fire event triggers (webhooks with HMAC verification, fixed-interval schedules, and 5-field UTC cron jobs)."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "upsert", "delete", "enable", "disable", "fire", "runs"],
                    "description": "Operation to perform on triggers."
                },
                "id": { "type": "string", "description": "Trigger identifier (slug, e.g. 'github-pr-webhook' or 'morning-digest')." },
                "name": { "type": "string", "description": "Human-readable trigger name." },
                "description": { "type": "string", "description": "Optional trigger description." },
                "space_id": { "type": "string", "description": "Optional target Space UUID." },
                "enabled": { "type": "boolean", "description": "Whether the trigger is active (default true)." },
                "kind": {
                    "type": "object",
                    "description": "Trigger schedule/source: {type:'webhook', path_token?, hmac_secret?, signature_header?, filter_event?} | {type:'interval', interval_secs} | {type:'cron', expression}."
                },
                "trigger_action": {
                    "type": "object",
                    "description": "Action when fired: {type:'run_workflow', workflow_id, input?} | {type:'call_tool', tool, arguments?}."
                },
                "payload": {
                    "type": "object",
                    "description": "Optional JSON payload when action='fire'."
                },
                "limit": {
                    "type": "integer",
                    "description": "Maximum number of recent run records to return when action='runs' (default 20)."
                }
            },
            "required": ["action"]
        })
    }

    async fn call(&self, call: MetaToolCall<'_>) -> Result<CallToolResult, MetaToolError> {
        let Some(settings_repo) = call.ctx.settings_repo.as_ref() else {
            return Err(MetaToolError::Internal(
                "AppSettingsRepository is not configured on this gateway".into(),
            ));
        };
        let action = call
            .args
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("list");

        let mut store = load_automation_store(settings_repo.as_ref())
            .await
            .map_err(|e| MetaToolError::Internal(e.to_string()))?;

        match action {
            "list" => {
                let base = base_webhook_url(&call).await;
                let items: Vec<Value> = store
                    .triggers
                    .values()
                    .map(|t| {
                        let webhook_url = match &t.kind {
                            TriggerKind::Webhook { path_token, .. } => {
                                Some(format!("{base}/webhooks/{path_token}"))
                            }
                            _ => None,
                        };
                        json!({
                            "trigger": t,
                            "webhook_url": webhook_url,
                        })
                    })
                    .collect();
                Ok(text_result(json!({
                    "total": items.len(),
                    "triggers": items,
                })))
            }
            "upsert" => {
                let id = call
                    .args
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        MetaToolError::InvalidArgument("id is required for upsert".into())
                    })?
                    .to_string();
                let existing = store.triggers.get(&id).cloned();
                let name = call
                    .args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .or_else(|| existing.as_ref().map(|t| t.name.clone()))
                    .unwrap_or_else(|| id.clone());
                let description = call
                    .args
                    .get("description")
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned)
                    .or_else(|| existing.as_ref().map(|t| t.description.clone()))
                    .unwrap_or_default();
                let enabled = call
                    .args
                    .get("enabled")
                    .and_then(|v| v.as_bool())
                    .or_else(|| existing.as_ref().map(|t| t.enabled))
                    .unwrap_or(true);
                let space_id = call
                    .args
                    .get("space_id")
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned)
                    .or_else(|| existing.as_ref().and_then(|t| t.space_id.clone()));

                let kind_val = call.args.get("kind").cloned().ok_or_else(|| {
                    MetaToolError::InvalidArgument("kind is required for upsert".into())
                })?;
                let kind: TriggerKind = serde_json::from_value(kind_val)
                    .map_err(|e| MetaToolError::InvalidArgument(format!("Invalid kind: {e}")))?;

                let action_val = call.args.get("trigger_action").cloned().ok_or_else(|| {
                    MetaToolError::InvalidArgument("trigger_action is required for upsert".into())
                })?;
                let trig_action: TriggerAction =
                    serde_json::from_value(action_val).map_err(|e| {
                        MetaToolError::InvalidArgument(format!("Invalid trigger_action: {e}"))
                    })?;

                let now = Utc::now();
                let trigger = TriggerDefinition {
                    id: id.clone(),
                    name,
                    description,
                    space_id,
                    enabled,
                    kind,
                    action: trig_action,
                    created_at: existing.as_ref().map(|t| t.created_at).unwrap_or(now),
                    updated_at: now,
                    last_fired_at: existing.as_ref().and_then(|t| t.last_fired_at),
                    last_status: existing.as_ref().and_then(|t| t.last_status.clone()),
                    fire_count: existing.as_ref().map(|t| t.fire_count).unwrap_or(0),
                };

                AutomationStore::validate_trigger(&trigger)
                    .map_err(|e| MetaToolError::InvalidArgument(e.to_string()))?;

                let webhook_url = match &trigger.kind {
                    TriggerKind::Webhook { path_token, .. } => {
                        let base = base_webhook_url(&call).await;
                        Some(format!("{base}/webhooks/{path_token}"))
                    }
                    _ => None,
                };

                store.triggers.insert(id.clone(), trigger.clone());
                save_automation_store(settings_repo.as_ref(), &store)
                    .await
                    .map_err(|e| MetaToolError::Internal(e.to_string()))?;

                Ok(text_result(json!({
                    "saved": true,
                    "trigger": trigger,
                    "webhook_url": webhook_url,
                })))
            }
            "delete" => {
                let id = call
                    .args
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        MetaToolError::InvalidArgument("id is required for delete".into())
                    })?;
                let removed = store.triggers.remove(id).is_some();
                save_automation_store(settings_repo.as_ref(), &store)
                    .await
                    .map_err(|e| MetaToolError::Internal(e.to_string()))?;
                Ok(text_result(json!({ "deleted": removed, "id": id })))
            }
            "enable" | "disable" => {
                let id = call
                    .args
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| MetaToolError::InvalidArgument("id is required".into()))?;
                let trig = store.triggers.get_mut(id).ok_or_else(|| {
                    MetaToolError::InvalidArgument(format!("Unknown trigger '{id}'"))
                })?;
                trig.enabled = action == "enable";
                trig.updated_at = Utc::now();
                let updated = trig.clone();
                save_automation_store(settings_repo.as_ref(), &store)
                    .await
                    .map_err(|e| MetaToolError::Internal(e.to_string()))?;
                Ok(text_result(json!({ "trigger": updated })))
            }
            "fire" => {
                let Some(routing) = call.ctx.routing_service.as_ref() else {
                    return Err(MetaToolError::Internal(
                        "RoutingService is not wired into MetaToolContext".into(),
                    ));
                };
                let id = call
                    .args
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        MetaToolError::InvalidArgument("id is required for fire".into())
                    })?;
                let trig = store.triggers.get(id).cloned().ok_or_else(|| {
                    MetaToolError::InvalidArgument(format!("Unknown trigger '{id}'"))
                })?;
                let space_id = resolve_space_id(&call).await?;
                let resolved = call
                    .ctx
                    .resolver
                    .resolve(call.session_id, Some(call.client_id))
                    .await
                    .map_err(|e| MetaToolError::Internal(e.to_string()))?;
                let payload = call
                    .args
                    .get("payload")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let record = execute_trigger(
                    routing,
                    settings_repo,
                    space_id,
                    &resolved.feature_set_ids,
                    &trig,
                    payload,
                )
                .await
                .map_err(|e| MetaToolError::Internal(e.to_string()))?;
                Ok(text_result(json!({ "run": record })))
            }
            "runs" => {
                let id_filter = call.args.get("id").and_then(|v| v.as_str());
                let limit = call
                    .args
                    .get("limit")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(20)
                    .clamp(1, 100) as usize;
                let runs: Vec<_> = store
                    .recent_runs
                    .iter()
                    .rev()
                    .filter(|r| id_filter.is_none_or(|id| r.trigger_id.as_deref() == Some(id)))
                    .take(limit)
                    .cloned()
                    .collect();
                Ok(text_result(json!({ "total": runs.len(), "runs": runs })))
            }
            other => Err(MetaToolError::InvalidArgument(format!(
                "Unknown action '{other}' (expected list|upsert|delete|enable|disable|fire|runs)"
            ))),
        }
    }
}

// ============================================================================
// 2. beacongw_manage_workflows
// ============================================================================

pub struct ManageWorkflowsTool;

#[async_trait]
impl MetaTool for ManageWorkflowsTool {
    fn name(&self) -> &'static str {
        "beacongw_manage_workflows"
    }

    fn is_write(&self) -> bool {
        true
    }

    fn description(&self) -> &'static str {
        "Create, list, update, delete, and execute reusable multi-step tool workflows with {{input.*}} and {{steps.<id>.*}} data piping."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "upsert", "delete", "run", "runs"],
                    "description": "Operation to perform on workflows."
                },
                "id": { "type": "string", "description": "Workflow identifier (slug, e.g. 'daily-email-triage')." },
                "name": { "type": "string", "description": "Human-readable workflow name." },
                "description": { "type": "string", "description": "Optional workflow description." },
                "space_id": { "type": "string", "description": "Optional target Space UUID." },
                "enabled": { "type": "boolean", "description": "Whether the workflow is enabled (default true)." },
                "steps": {
                    "type": "array",
                    "description": "Ordered steps to execute sequentially.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "id": { "type": "string" },
                            "tool": { "type": "string" },
                            "arguments": { "type": "object" },
                            "continue_on_error": { "type": "boolean" }
                        },
                        "required": ["id", "tool"]
                    }
                },
                "input": {
                    "type": "object",
                    "description": "Input JSON object passed as {{input.*}} when action='run'."
                },
                "limit": {
                    "type": "integer",
                    "description": "Maximum number of recent run records to return when action='runs' (default 20)."
                }
            },
            "required": ["action"]
        })
    }

    async fn call(&self, call: MetaToolCall<'_>) -> Result<CallToolResult, MetaToolError> {
        let Some(settings_repo) = call.ctx.settings_repo.as_ref() else {
            return Err(MetaToolError::Internal(
                "AppSettingsRepository is not configured on this gateway".into(),
            ));
        };
        let action = call
            .args
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("list");

        let mut store = load_automation_store(settings_repo.as_ref())
            .await
            .map_err(|e| MetaToolError::Internal(e.to_string()))?;

        match action {
            "list" => {
                let items: Vec<_> = store.workflows.values().cloned().collect();
                Ok(text_result(json!({
                    "total": items.len(),
                    "workflows": items,
                })))
            }
            "upsert" => {
                let id = call
                    .args
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        MetaToolError::InvalidArgument("id is required for upsert".into())
                    })?
                    .to_string();
                let existing = store.workflows.get(&id).cloned();
                let name = call
                    .args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .or_else(|| existing.as_ref().map(|w| w.name.clone()))
                    .unwrap_or_else(|| id.clone());
                let description = call
                    .args
                    .get("description")
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned)
                    .or_else(|| existing.as_ref().map(|w| w.description.clone()))
                    .unwrap_or_default();
                let enabled = call
                    .args
                    .get("enabled")
                    .and_then(|v| v.as_bool())
                    .or_else(|| existing.as_ref().map(|w| w.enabled))
                    .unwrap_or(true);
                let space_id = call
                    .args
                    .get("space_id")
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned)
                    .or_else(|| existing.as_ref().and_then(|w| w.space_id.clone()));

                let steps_val = call.args.get("steps").cloned().ok_or_else(|| {
                    MetaToolError::InvalidArgument("steps array is required for upsert".into())
                })?;
                let steps: Vec<WorkflowStep> = serde_json::from_value(steps_val)
                    .map_err(|e| MetaToolError::InvalidArgument(format!("Invalid steps: {e}")))?;

                let now = Utc::now();
                let workflow = WorkflowDefinition {
                    id: id.clone(),
                    name,
                    description,
                    space_id,
                    enabled,
                    steps,
                    created_at: existing.as_ref().map(|w| w.created_at).unwrap_or(now),
                    updated_at: now,
                    last_run_at: existing.as_ref().and_then(|w| w.last_run_at),
                    run_count: existing.as_ref().map(|w| w.run_count).unwrap_or(0),
                };

                AutomationStore::validate_workflow(&workflow)
                    .map_err(|e| MetaToolError::InvalidArgument(e.to_string()))?;

                store.workflows.insert(id.clone(), workflow.clone());
                save_automation_store(settings_repo.as_ref(), &store)
                    .await
                    .map_err(|e| MetaToolError::Internal(e.to_string()))?;

                Ok(text_result(json!({
                    "saved": true,
                    "workflow": workflow,
                })))
            }
            "delete" => {
                let id = call
                    .args
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        MetaToolError::InvalidArgument("id is required for delete".into())
                    })?;
                let removed = store.workflows.remove(id).is_some();
                save_automation_store(settings_repo.as_ref(), &store)
                    .await
                    .map_err(|e| MetaToolError::Internal(e.to_string()))?;
                Ok(text_result(json!({ "deleted": removed, "id": id })))
            }
            "run" => {
                let Some(routing) = call.ctx.routing_service.as_ref() else {
                    return Err(MetaToolError::Internal(
                        "RoutingService is not wired into MetaToolContext".into(),
                    ));
                };
                let id = call
                    .args
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        MetaToolError::InvalidArgument("id is required for run".into())
                    })?;
                let wf = store.workflows.get(id).cloned().ok_or_else(|| {
                    MetaToolError::InvalidArgument(format!("Unknown workflow '{id}'"))
                })?;
                if !wf.enabled {
                    return Err(MetaToolError::InvalidArgument(format!(
                        "Workflow '{id}' is disabled"
                    )));
                }
                let space_id = resolve_space_id(&call).await?;
                let resolved = call
                    .ctx
                    .resolver
                    .resolve(call.session_id, Some(call.client_id))
                    .await
                    .map_err(|e| MetaToolError::Internal(e.to_string()))?;
                let input = call.args.get("input").cloned().unwrap_or_else(|| json!({}));
                let record = execute_workflow(
                    routing,
                    settings_repo,
                    space_id,
                    &resolved.feature_set_ids,
                    &wf,
                    input,
                    None,
                    None,
                )
                .await
                .map_err(|e| MetaToolError::Internal(e.to_string()))?;
                Ok(text_result(json!({ "run": record })))
            }
            "runs" => {
                let id_filter = call.args.get("id").and_then(|v| v.as_str());
                let limit = call
                    .args
                    .get("limit")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(20)
                    .clamp(1, 100) as usize;
                let runs: Vec<_> = store
                    .recent_runs
                    .iter()
                    .rev()
                    .filter(|r| id_filter.is_none_or(|id| r.workflow_id.as_deref() == Some(id)))
                    .take(limit)
                    .cloned()
                    .collect();
                Ok(text_result(json!({ "total": runs.len(), "runs": runs })))
            }
            other => Err(MetaToolError::InvalidArgument(format!(
                "Unknown action '{other}' (expected list|upsert|delete|run|runs)"
            ))),
        }
    }
}
