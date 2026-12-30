//! Workflow & Trigger Execution Engine.
//!
//! Executes saved [`WorkflowDefinition`] pipelines and [`TriggerDefinition`]
//! actions against the live [`RoutingService`], rendering `{{input.*}}`,
//! `{{trigger.*}}`, and `{{steps.<id>.*}}` templates between steps and
//! recording audit history in [`AutomationStore`].

use std::sync::Arc;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use beacongw_core::automation::{
    load_automation_store, render_template_value, save_automation_store, StepRunResult,
    TriggerAction, TriggerDefinition, WorkflowDefinition, WorkflowRunRecord,
};
use beacongw_core::repository::AppSettingsRepository;
use chrono::Utc;
use serde_json::{json, Map, Value};
use tracing::{debug, warn};
use uuid::Uuid;

use crate::pool::RoutingService;

/// Execute a single qualified or server-prefixed tool via [`RoutingService`].
///
/// When `feature_set_ids` is non-empty, routes through normal client feature-set
/// grants via [`RoutingService::call_tool`]. When `feature_set_ids` is empty
/// (background webhooks / scheduled jobs), splits `server__tool` and invokes
/// [`RoutingService::call_tool_direct`].
async fn invoke_step_tool(
    routing: &RoutingService,
    space_id: Uuid,
    feature_set_ids: &[String],
    qualified_tool: &str,
    arguments: Value,
) -> Result<(bool, String, Option<Value>)> {
    let result = if !feature_set_ids.is_empty() {
        routing
            .call_tool(space_id, feature_set_ids, qualified_tool, arguments)
            .await?
    } else if let Some((server_id, raw_tool)) = qualified_tool.split_once("__") {
        routing
            .call_tool_direct(space_id, server_id, raw_tool, arguments)
            .await?
    } else {
        routing
            .call_tool(space_id, feature_set_ids, qualified_tool, arguments)
            .await?
    };

    let text = extract_result_text(&result.content);
    let parsed_json = result
        .structured_content
        .clone()
        .or_else(|| serde_json::from_str::<Value>(&text).ok());
    Ok((!result.is_error, text, parsed_json))
}

fn extract_result_text(content: &[Value]) -> String {
    let mut parts = Vec::new();
    for item in content {
        if let Some(t) = item.get("text").and_then(|v| v.as_str()) {
            parts.push(t.to_string());
        } else if !item.is_null() {
            parts.push(item.to_string());
        }
    }
    parts.join("\n")
}

/// Run a [`WorkflowDefinition`] sequentially and persist its [`WorkflowRunRecord`].
#[allow(clippy::too_many_arguments)]
pub async fn execute_workflow(
    routing: &RoutingService,
    settings_repo: &Arc<dyn AppSettingsRepository>,
    space_id: Uuid,
    feature_set_ids: &[String],
    workflow: &WorkflowDefinition,
    input: Value,
    trigger_context: Option<Value>,
    trigger_id: Option<String>,
) -> Result<WorkflowRunRecord> {
    let run_id = Uuid::new_v4().to_string();
    let started_at = Utc::now();
    let mut steps_ctx = Map::new();
    let mut step_results = Vec::with_capacity(workflow.steps.len());
    let mut all_ok = true;

    for step in &workflow.steps {
        let ctx_val = json!({
            "input": input,
            "trigger": trigger_context.clone().unwrap_or(Value::Null),
            "steps": Value::Object(steps_ctx.clone()),
        });
        let rendered_args = render_template_value(&step.arguments, &ctx_val);
        let t0 = Instant::now();
        debug!(
            workflow_id = %workflow.id,
            step_id = %step.id,
            tool = %step.tool,
            "[Automation] Executing workflow step"
        );

        match invoke_step_tool(
            routing,
            space_id,
            feature_set_ids,
            &step.tool,
            rendered_args,
        )
        .await
        {
            Ok((ok, text, parsed_json)) => {
                let duration_ms = t0.elapsed().as_millis() as u64;
                steps_ctx.insert(
                    step.id.clone(),
                    json!({
                        "ok": ok,
                        "text": text,
                        "json": parsed_json.unwrap_or(Value::Null),
                    }),
                );
                step_results.push(StepRunResult {
                    step_id: step.id.clone(),
                    tool: step.tool.clone(),
                    ok,
                    duration_ms,
                    output_text: Some(truncate_preview(&text, 4096)),
                    error: if ok {
                        None
                    } else {
                        Some(truncate_preview(&text, 1024))
                    },
                });
                if !ok {
                    all_ok = false;
                    if !step.continue_on_error {
                        break;
                    }
                }
            }
            Err(e) => {
                let duration_ms = t0.elapsed().as_millis() as u64;
                let err_msg = e.to_string();
                warn!(
                    workflow_id = %workflow.id,
                    step_id = %step.id,
                    error = %err_msg,
                    "[Automation] Workflow step failed"
                );
                steps_ctx.insert(
                    step.id.clone(),
                    json!({
                        "ok": false,
                        "error": err_msg,
                    }),
                );
                step_results.push(StepRunResult {
                    step_id: step.id.clone(),
                    tool: step.tool.clone(),
                    ok: false,
                    duration_ms,
                    output_text: None,
                    error: Some(truncate_preview(&err_msg, 1024)),
                });
                all_ok = false;
                if !step.continue_on_error {
                    break;
                }
            }
        }
    }

    let finished_at = Utc::now();
    let record = WorkflowRunRecord {
        run_id,
        workflow_id: Some(workflow.id.clone()),
        trigger_id,
        started_at,
        finished_at,
        ok: all_ok,
        steps: step_results,
    };

    // Update workflow stats and append run history
    if let Ok(mut store) = load_automation_store(settings_repo.as_ref()).await {
        if let Some(wf) = store.workflows.get_mut(&workflow.id) {
            wf.last_run_at = Some(finished_at);
            wf.run_count = wf.run_count.saturating_add(1);
        }
        store.record_run(record.clone());
        let _ = save_automation_store(settings_repo.as_ref(), &store).await;
    }

    Ok(record)
}

/// Fire a [`TriggerDefinition`] with an optional payload (webhook body or manual input).
pub async fn execute_trigger(
    routing: &RoutingService,
    settings_repo: &Arc<dyn AppSettingsRepository>,
    default_space_id: Uuid,
    feature_set_ids: &[String],
    trigger: &TriggerDefinition,
    payload: Value,
) -> Result<WorkflowRunRecord> {
    let space_id = trigger
        .space_id
        .as_deref()
        .and_then(|s| Uuid::parse_str(s).ok())
        .unwrap_or(default_space_id);

    let trigger_ctx = json!({
        "id": trigger.id,
        "name": trigger.name,
        "payload": payload,
        "fired_at": Utc::now().to_rfc3339(),
    });

    let record = match &trigger.action {
        TriggerAction::RunWorkflow { workflow_id, input } => {
            let store = load_automation_store(settings_repo.as_ref()).await?;
            let wf = store.workflows.get(workflow_id).cloned().with_context(|| {
                format!(
                    "Trigger '{}' references unknown workflow '{workflow_id}'",
                    trigger.id
                )
            })?;
            if !wf.enabled {
                bail!("Workflow '{workflow_id}' is disabled");
            }
            let rendered_input = render_template_value(input, &json!({ "trigger": trigger_ctx }));
            execute_workflow(
                routing,
                settings_repo,
                space_id,
                feature_set_ids,
                &wf,
                rendered_input,
                Some(trigger_ctx),
                Some(trigger.id.clone()),
            )
            .await?
        }
        TriggerAction::CallTool { tool, arguments } => {
            let started_at = Utc::now();
            let t0 = Instant::now();
            let rendered_args = render_template_value(
                arguments,
                &json!({ "input": payload, "trigger": trigger_ctx }),
            );
            let step_res =
                match invoke_step_tool(routing, space_id, feature_set_ids, tool, rendered_args)
                    .await
                {
                    Ok((ok, text, _)) => StepRunResult {
                        step_id: "trigger_tool".into(),
                        tool: tool.clone(),
                        ok,
                        duration_ms: t0.elapsed().as_millis() as u64,
                        output_text: Some(truncate_preview(&text, 4096)),
                        error: if ok {
                            None
                        } else {
                            Some(truncate_preview(&text, 1024))
                        },
                    },
                    Err(e) => StepRunResult {
                        step_id: "trigger_tool".into(),
                        tool: tool.clone(),
                        ok: false,
                        duration_ms: t0.elapsed().as_millis() as u64,
                        output_text: None,
                        error: Some(truncate_preview(&e.to_string(), 1024)),
                    },
                };
            let ok = step_res.ok;
            let finished_at = Utc::now();
            let rec = WorkflowRunRecord {
                run_id: Uuid::new_v4().to_string(),
                workflow_id: None,
                trigger_id: Some(trigger.id.clone()),
                started_at,
                finished_at,
                ok,
                steps: vec![step_res],
            };
            if let Ok(mut store) = load_automation_store(settings_repo.as_ref()).await {
                store.record_run(rec.clone());
                let _ = save_automation_store(settings_repo.as_ref(), &store).await;
            }
            rec
        }
    };

    // Update trigger last_fired_at / status / fire_count
    if let Ok(mut store) = load_automation_store(settings_repo.as_ref()).await {
        if let Some(t) = store.triggers.get_mut(&trigger.id) {
            t.last_fired_at = Some(record.finished_at);
            t.last_status = Some(if record.ok {
                "ok".into()
            } else {
                "error".into()
            });
            t.fire_count = t.fire_count.saturating_add(1);
        }
        let _ = save_automation_store(settings_repo.as_ref(), &store).await;
    }

    Ok(record)
}

fn truncate_preview(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...[truncated]", &s[..end])
}
