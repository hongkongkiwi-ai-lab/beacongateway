//! Webhook HTTP endpoint, background cron/interval scheduler, and admin API
//! for BeaconGW Triggers & Workflows.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use beacongw_core::automation::{
    cron_matches, load_automation_store, save_automation_store, verify_webhook_hmac,
    AutomationStore, TriggerAction, TriggerDefinition, TriggerKind, WorkflowDefinition,
    WorkflowStep,
};
use beacongw_gateway::pool::RoutingService;
use beacongw_gateway::services::automation::{execute_trigger, execute_workflow};
use chrono::{Timelike, Utc};
use serde_json::{json, Value};
use tracing::{debug, info, warn};
use uuid::Uuid;

use super::Admin;

/// Build a [`RoutingService`] backed by the live daemon's pool and feature services.
fn build_routing_service(admin: &Admin) -> RoutingService {
    RoutingService::new(
        admin.control.feature_service.clone(),
        admin.control.pool_service.clone(),
        admin.control.runtime.server_log_manager.clone(),
    )
}

async fn resolve_default_space_id(admin: &Admin, requested: Option<&str>) -> Result<Uuid> {
    if let Some(raw) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        return Uuid::parse_str(raw).with_context(|| format!("Invalid space_id UUID: '{raw}'"));
    }
    let default_space = admin
        .control
        .runtime
        .repositories
        .space
        .get_default()
        .await?
        .context("No default Space found")?;
    Ok(default_space.id)
}

// ============================================================================
// Incoming Webhook HTTP Endpoint: `POST /webhooks/{token}`
// ============================================================================

/// Handle an incoming webhook POST request at `/webhooks/{token}`.
///
/// Looks up an enabled webhook trigger matching `id` or `path_token`, verifies
/// HMAC-SHA256 signature if `hmac_secret` is configured, applies optional
/// `filter_event`, and executes the trigger's action.
pub(super) async fn webhook_receive(
    State(admin): State<Arc<Admin>>,
    Path(token): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let settings_repo = &admin.control.runtime.repositories.app_settings;
    let store = match load_automation_store(settings_repo.as_ref()).await {
        Ok(s) => s,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("Failed to load automation store: {e}") })),
            );
        }
    };

    let Some(trigger) = store.find_webhook_trigger(&token).cloned() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Unknown or disabled webhook trigger" })),
        );
    };

    if let TriggerKind::Webhook {
        hmac_secret,
        signature_header,
        filter_event,
        ..
    } = &trigger.kind
    {
        if let Some(secret) = hmac_secret.as_deref().filter(|s| !s.is_empty()) {
            let sig = signature_header
                .as_deref()
                .and_then(|h| headers.get(h))
                .or_else(|| headers.get("x-hub-signature-256"))
                .or_else(|| headers.get("x-beacon-signature-256"))
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            if !verify_webhook_hmac(secret, &body, sig) {
                warn!(
                    trigger_id = %trigger.id,
                    "[Webhook] Rejected request with invalid HMAC signature"
                );
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({ "error": "Invalid webhook HMAC signature" })),
                );
            }
        }

        let payload: Value = if body.is_empty() {
            json!({})
        } else {
            serde_json::from_slice(&body)
                .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&body).into_owned() }))
        };

        if let Some(expected_event) = filter_event.as_deref().filter(|s| !s.is_empty()) {
            let actual_event = headers
                .get("x-github-event")
                .or_else(|| headers.get("x-beacon-event"))
                .and_then(|v| v.to_str().ok())
                .or_else(|| payload.get("event").and_then(|v| v.as_str()))
                .or_else(|| payload.get("type").and_then(|v| v.as_str()));
            if actual_event != Some(expected_event) {
                debug!(
                    trigger_id = %trigger.id,
                    expected = expected_event,
                    actual = ?actual_event,
                    "[Webhook] Event ignored by filter_event"
                );
                return (
                    StatusCode::ACCEPTED,
                    Json(json!({
                        "ignored": true,
                        "reason": "event did not match filter_event",
                        "trigger_id": trigger.id,
                    })),
                );
            }
        }

        let space_id = match resolve_default_space_id(&admin, trigger.space_id.as_deref()).await {
            Ok(id) => id,
            Err(e) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": e.to_string() })),
                );
            }
        };

        let routing = build_routing_service(&admin);
        let settings_arc = admin.control.runtime.repositories.app_settings.clone();
        match execute_trigger(&routing, &settings_arc, space_id, &[], &trigger, payload).await {
            Ok(record) => {
                let status = if record.ok {
                    StatusCode::OK
                } else {
                    StatusCode::BAD_GATEWAY
                };
                (status, Json(json!({ "ok": record.ok, "run": record })))
            }
            Err(e) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "ok": false, "error": e.to_string() })),
            ),
        }
    } else {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Trigger is not a webhook" })),
        )
    }
}

// ============================================================================
// Background Cron & Interval Scheduler Loop
// ============================================================================

/// Spawn the background scheduler task that evaluates enabled `Interval` and
/// `Cron` triggers every 15 seconds.
pub(super) fn spawn_scheduler(admin: Arc<Admin>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(15));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Track last fired minute key for cron triggers so a cron expression
        // fires at most once per matching UTC minute.
        let mut last_cron_minute: HashMap<String, i64> = HashMap::new();

        info!("[Automation] Background trigger scheduler started (15s tick)");
        loop {
            ticker.tick().await;
            let settings_repo = &admin.control.runtime.repositories.app_settings;
            let Ok(store) = load_automation_store(settings_repo.as_ref()).await else {
                continue;
            };
            let now = Utc::now();
            let minute_bucket = now.timestamp() / 60;

            let mut due: Vec<TriggerDefinition> = Vec::new();
            for trig in store.triggers.values() {
                if !trig.enabled {
                    continue;
                }
                match &trig.kind {
                    TriggerKind::Webhook { .. } => {}
                    TriggerKind::Interval { interval_secs } => {
                        let is_due = match trig.last_fired_at {
                            None => true,
                            Some(last) => {
                                now.signed_duration_since(last).num_seconds()
                                    >= (*interval_secs as i64)
                            }
                        };
                        if is_due {
                            due.push(trig.clone());
                        }
                    }
                    TriggerKind::Cron { expression } => {
                        if last_cron_minute.get(&trig.id).copied() == Some(minute_bucket) {
                            continue;
                        }
                        if now.second() < 45 && cron_matches(expression, &now).unwrap_or(false) {
                            last_cron_minute.insert(trig.id.clone(), minute_bucket);
                            due.push(trig.clone());
                        }
                    }
                }
            }

            if due.is_empty() {
                continue;
            }

            let Ok(default_space) = resolve_default_space_id(&admin, None).await else {
                continue;
            };
            let routing = Arc::new(build_routing_service(&admin));
            let settings_arc = admin.control.runtime.repositories.app_settings.clone();

            for trig in due {
                let routing = routing.clone();
                let settings_arc = settings_arc.clone();
                tokio::spawn(async move {
                    info!(
                        trigger_id = %trig.id,
                        trigger_name = %trig.name,
                        "[Automation] Firing scheduled trigger"
                    );
                    if let Err(e) = execute_trigger(
                        &routing,
                        &settings_arc,
                        default_space,
                        &[],
                        &trig,
                        json!({ "scheduled": true }),
                    )
                    .await
                    {
                        warn!(
                            trigger_id = %trig.id,
                            error = %e,
                            "[Automation] Scheduled trigger execution failed"
                        );
                    }
                });
            }
        }
    });
}

// ============================================================================
// Admin Console API Actions (`triggers-*`, `workflows-*`, `automation-runs`)
// ============================================================================

pub(super) async fn manage_action(admin: &Admin, action: &str, p: &Value) -> Result<Value> {
    let settings_repo = &admin.control.runtime.repositories.app_settings;
    let mut store = load_automation_store(settings_repo.as_ref()).await?;

    match action {
        "triggers-list" => {
            let base = admin.origin.trim_end_matches('/');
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
                    json!({ "trigger": t, "webhook_url": webhook_url })
                })
                .collect();
            Ok(json!({ "total": items.len(), "triggers": items }))
        }
        "triggers-upsert" => {
            let id = p["id"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("Missing trigger id")?
                .to_string();
            let existing = store.triggers.get(&id).cloned();
            let name = p["name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .or_else(|| existing.as_ref().map(|t| t.name.clone()))
                .unwrap_or_else(|| id.clone());
            let description = p["description"]
                .as_str()
                .map(ToOwned::to_owned)
                .or_else(|| existing.as_ref().map(|t| t.description.clone()))
                .unwrap_or_default();
            let enabled = p["enabled"]
                .as_bool()
                .or_else(|| existing.as_ref().map(|t| t.enabled))
                .unwrap_or(true);
            let space_id = p["space_id"]
                .as_str()
                .map(ToOwned::to_owned)
                .or_else(|| existing.as_ref().and_then(|t| t.space_id.clone()));
            let kind: TriggerKind =
                serde_json::from_value(p["kind"].clone()).context("Invalid trigger kind")?;
            let trig_action: TriggerAction = serde_json::from_value(p["trigger_action"].clone())
                .context("Invalid trigger_action")?;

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
            AutomationStore::validate_trigger(&trigger)?;

            let webhook_url = match &trigger.kind {
                TriggerKind::Webhook { path_token, .. } => Some(format!(
                    "{}/webhooks/{path_token}",
                    admin.origin.trim_end_matches('/')
                )),
                _ => None,
            };

            let _lock = admin.lock.lock().await;
            store.triggers.insert(id, trigger.clone());
            save_automation_store(settings_repo.as_ref(), &store).await?;
            Ok(json!({ "saved": true, "trigger": trigger, "webhook_url": webhook_url }))
        }
        "triggers-delete" => {
            let id = p["id"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("Missing trigger id")?;
            let _lock = admin.lock.lock().await;
            let removed = store.triggers.remove(id).is_some();
            save_automation_store(settings_repo.as_ref(), &store).await?;
            Ok(json!({ "deleted": removed, "id": id }))
        }
        "triggers-fire" => {
            let id = p["id"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("Missing trigger id")?;
            let trig = store
                .triggers
                .get(id)
                .cloned()
                .with_context(|| format!("Unknown trigger '{id}'"))?;
            let space_id = resolve_default_space_id(admin, trig.space_id.as_deref()).await?;
            let routing = build_routing_service(admin);
            let payload = p.get("payload").cloned().unwrap_or_else(|| json!({}));
            let record = execute_trigger(
                &routing,
                &admin.control.runtime.repositories.app_settings,
                space_id,
                &[],
                &trig,
                payload,
            )
            .await?;
            Ok(json!({ "run": record }))
        }
        "workflows-list" => {
            let items: Vec<_> = store.workflows.values().cloned().collect();
            Ok(json!({ "total": items.len(), "workflows": items }))
        }
        "workflows-upsert" => {
            let id = p["id"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("Missing workflow id")?
                .to_string();
            let existing = store.workflows.get(&id).cloned();
            let name = p["name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .or_else(|| existing.as_ref().map(|w| w.name.clone()))
                .unwrap_or_else(|| id.clone());
            let description = p["description"]
                .as_str()
                .map(ToOwned::to_owned)
                .or_else(|| existing.as_ref().map(|w| w.description.clone()))
                .unwrap_or_default();
            let enabled = p["enabled"]
                .as_bool()
                .or_else(|| existing.as_ref().map(|w| w.enabled))
                .unwrap_or(true);
            let space_id = p["space_id"]
                .as_str()
                .map(ToOwned::to_owned)
                .or_else(|| existing.as_ref().and_then(|w| w.space_id.clone()));
            let steps: Vec<WorkflowStep> =
                serde_json::from_value(p["steps"].clone()).context("Invalid workflow steps")?;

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
            AutomationStore::validate_workflow(&workflow)?;

            let _lock = admin.lock.lock().await;
            store.workflows.insert(id, workflow.clone());
            save_automation_store(settings_repo.as_ref(), &store).await?;
            Ok(json!({ "saved": true, "workflow": workflow }))
        }
        "workflows-delete" => {
            let id = p["id"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("Missing workflow id")?;
            let _lock = admin.lock.lock().await;
            let removed = store.workflows.remove(id).is_some();
            save_automation_store(settings_repo.as_ref(), &store).await?;
            Ok(json!({ "deleted": removed, "id": id }))
        }
        "workflows-run" => {
            let id = p["id"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("Missing workflow id")?;
            let wf = store
                .workflows
                .get(id)
                .cloned()
                .with_context(|| format!("Unknown workflow '{id}'"))?;
            if !wf.enabled {
                bail!("Workflow '{id}' is disabled");
            }
            let space_id = resolve_default_space_id(admin, wf.space_id.as_deref()).await?;
            let routing = build_routing_service(admin);
            let input = p.get("input").cloned().unwrap_or_else(|| json!({}));
            let record = execute_workflow(
                &routing,
                &admin.control.runtime.repositories.app_settings,
                space_id,
                &[],
                &wf,
                input,
                None,
                None,
            )
            .await?;
            Ok(json!({ "run": record }))
        }
        "automation-runs" => {
            let limit = p["limit"].as_u64().unwrap_or(30).clamp(1, 100) as usize;
            let runs: Vec<_> = store
                .recent_runs
                .iter()
                .rev()
                .take(limit)
                .cloned()
                .collect();
            Ok(json!({ "total": runs.len(), "runs": runs }))
        }
        other => bail!("Unknown automation action: {other}"),
    }
}
