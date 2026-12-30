//! Declarative Triggers, Webhooks, Scheduled Jobs, and Reusable Workflows.
//!
//! Provides the core data model, 5-field cron matcher, constant-time HMAC-SHA256
//! webhook verifier, template variable renderer, and persistent JSON store
//! (`AppSettingsRepository` under [`KEY_AUTOMATION_STORE`]).

use std::collections::BTreeMap;

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Datelike, Timelike, Utc};
use ring::hmac;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::repository::AppSettingsRepository;

/// Key used in [`AppSettingsRepository`] to persist triggers, workflows, and run history.
pub const KEY_AUTOMATION_STORE: &str = "beacongw_automation_store";

/// Maximum number of recent workflow/trigger run records retained in the store.
pub const MAX_RECENT_RUNS: usize = 100;

/// How a trigger is fired.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TriggerKind {
    /// Incoming HTTP POST to `/webhooks/{trigger_id}` (or `/webhooks/{path_token}`).
    Webhook {
        /// Secret path token or slug accepted by `/webhooks/{token}`.
        #[serde(default = "default_webhook_token")]
        path_token: String,
        /// Optional HMAC-SHA256 shared secret for signature verification.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hmac_secret: Option<String>,
        /// Optional header name carrying the HMAC signature (defaults to `X-Hub-Signature-256` / `X-Beacon-Signature-256`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature_header: Option<String>,
        /// Optional event name filter (matched against `X-GitHub-Event` / `X-Beacon-Event` or JSON `event`/`type`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter_event: Option<String>,
    },
    /// Fixed-interval background schedule (minimum 10 seconds).
    Interval { interval_secs: u64 },
    /// Standard 5-field UTC cron expression (`min hour dom month dow`).
    Cron { expression: String },
}

fn default_webhook_token() -> String {
    Uuid::new_v4().simple().to_string()
}

/// Action performed when a trigger fires.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TriggerAction {
    /// Execute a saved multi-step workflow by ID.
    RunWorkflow {
        workflow_id: String,
        #[serde(default)]
        input: Value,
    },
    /// Execute a single qualified MCP tool directly.
    CallTool {
        tool: String,
        #[serde(default)]
        arguments: Value,
    },
}

/// Saved trigger definition.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TriggerDefinition {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub kind: TriggerKind,
    pub action: TriggerAction,
    #[serde(default = "Utc::now")]
    pub created_at: DateTime<Utc>,
    #[serde(default = "Utc::now")]
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_fired_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_status: Option<String>,
    #[serde(default)]
    pub fire_count: u64,
}

fn default_true() -> bool {
    true
}

/// Single step in a reusable workflow.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkflowStep {
    /// Step identifier used for `{{steps.<id>.text}}` / `{{steps.<id>.json.*}}` references.
    pub id: String,
    /// Qualified MCP tool name (e.g. `google-gmail__list_messages`, `linear__create_issue`).
    pub tool: String,
    /// Tool arguments JSON (supports `{{input.*}}`, `{{trigger.*}}`, `{{steps.<id>.*}}` interpolation).
    #[serde(default = "default_empty_object")]
    pub arguments: Value,
    /// Continue executing remaining steps even if this step returns an error.
    #[serde(default)]
    pub continue_on_error: bool,
}

fn default_empty_object() -> Value {
    Value::Object(Map::new())
}

/// Saved multi-step workflow definition.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkflowDefinition {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub steps: Vec<WorkflowStep>,
    #[serde(default = "Utc::now")]
    pub created_at: DateTime<Utc>,
    #[serde(default = "Utc::now")]
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub run_count: u64,
}

/// Result of a single step execution inside a workflow run.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StepRunResult {
    pub step_id: String,
    pub tool: String,
    pub ok: bool,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Audit record of a workflow or trigger execution.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkflowRunRecord {
    pub run_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_id: Option<String>,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub ok: bool,
    #[serde(default)]
    pub steps: Vec<StepRunResult>,
}

/// Persistent collection of all triggers, workflows, and recent run logs.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AutomationStore {
    #[serde(default)]
    pub triggers: BTreeMap<String, TriggerDefinition>,
    #[serde(default)]
    pub workflows: BTreeMap<String, WorkflowDefinition>,
    #[serde(default)]
    pub recent_runs: Vec<WorkflowRunRecord>,
}

impl AutomationStore {
    /// Push a run record and trim history to [`MAX_RECENT_RUNS`].
    pub fn record_run(&mut self, record: WorkflowRunRecord) {
        self.recent_runs.push(record);
        if self.recent_runs.len() > MAX_RECENT_RUNS {
            let excess = self.recent_runs.len() - MAX_RECENT_RUNS;
            self.recent_runs.drain(0..excess);
        }
    }

    /// Find an enabled webhook trigger matching either its `id` or `path_token`.
    pub fn find_webhook_trigger(&self, token_or_id: &str) -> Option<&TriggerDefinition> {
        self.triggers.values().find(|t| {
            if !t.enabled {
                return false;
            }
            match &t.kind {
                TriggerKind::Webhook { path_token, .. } => {
                    t.id == token_or_id || path_token == token_or_id
                }
                _ => false,
            }
        })
    }

    /// Validate a trigger definition before saving.
    pub fn validate_trigger(trigger: &TriggerDefinition) -> Result<()> {
        if trigger.id.trim().is_empty() {
            bail!("trigger id must not be empty");
        }
        if trigger.name.trim().is_empty() {
            bail!("trigger name must not be empty");
        }
        match &trigger.kind {
            TriggerKind::Webhook { path_token, .. } => {
                if path_token.trim().is_empty() {
                    bail!("webhook path_token must not be empty");
                }
            }
            TriggerKind::Interval { interval_secs } => {
                if *interval_secs < 10 {
                    bail!("interval_secs must be at least 10 seconds");
                }
            }
            TriggerKind::Cron { expression } => {
                validate_cron_expression(expression)?;
            }
        }
        match &trigger.action {
            TriggerAction::RunWorkflow { workflow_id, .. } => {
                if workflow_id.trim().is_empty() {
                    bail!("workflow_id must not be empty");
                }
            }
            TriggerAction::CallTool { tool, .. } => {
                if tool.trim().is_empty() {
                    bail!("tool name must not be empty");
                }
                if tool.starts_with("beacongw_") {
                    bail!("triggers cannot recursively invoke meta-tool '{tool}'");
                }
            }
        }
        Ok(())
    }

    /// Validate a workflow definition before saving.
    pub fn validate_workflow(workflow: &WorkflowDefinition) -> Result<()> {
        if workflow.id.trim().is_empty() {
            bail!("workflow id must not be empty");
        }
        if workflow.name.trim().is_empty() {
            bail!("workflow name must not be empty");
        }
        if workflow.steps.is_empty() {
            bail!("workflow must contain at least one step");
        }
        let mut seen = std::collections::HashSet::new();
        for step in &workflow.steps {
            if step.id.trim().is_empty() {
                bail!("workflow step id must not be empty");
            }
            if !seen.insert(step.id.as_str()) {
                bail!("duplicate workflow step id '{}'", step.id);
            }
            if step.tool.trim().is_empty() {
                bail!("workflow step '{}' tool must not be empty", step.id);
            }
            if step.tool.starts_with("beacongw_") {
                bail!(
                    "workflow step '{}' cannot recursively invoke meta-tool '{}'",
                    step.id,
                    step.tool
                );
            }
        }
        Ok(())
    }
}

/// Load the [`AutomationStore`] from an [`AppSettingsRepository`].
pub async fn load_automation_store(repo: &dyn AppSettingsRepository) -> Result<AutomationStore> {
    let raw = repo.get(KEY_AUTOMATION_STORE).await?;
    Ok(raw
        .as_deref()
        .and_then(|s| serde_json::from_str::<AutomationStore>(s).ok())
        .unwrap_or_default())
}

/// Persist the [`AutomationStore`] into an [`AppSettingsRepository`].
pub async fn save_automation_store(
    repo: &dyn AppSettingsRepository,
    store: &AutomationStore,
) -> Result<()> {
    let json = serde_json::to_string(store).context("Failed to serialize AutomationStore")?;
    repo.set(KEY_AUTOMATION_STORE, &json).await
}

// ============================================================================
// Constant-time HMAC-SHA256 webhook verification
// ============================================================================

/// Compute hex-encoded HMAC-SHA256 signature (`sha256=<hex>`).
pub fn sign_webhook_hmac(secret: &str, body: &[u8]) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let tag = hmac::sign(&key, body);
    format!("sha256={}", bytes_to_hex(tag.as_ref()))
}

/// Verify an incoming webhook HMAC-SHA256 signature in constant time.
///
/// Accepts `sha256=<hex>`, `sha256:<hex>`, or bare `<hex>`.
pub fn verify_webhook_hmac(secret: &str, body: &[u8], signature_header: &str) -> bool {
    let trimmed = signature_header.trim();
    let hex_part = trimmed
        .strip_prefix("sha256=")
        .or_else(|| trimmed.strip_prefix("sha256:"))
        .unwrap_or(trimmed);
    let Some(sig_bytes) = hex_to_bytes(hex_part) else {
        return false;
    };
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    hmac::verify(&key, body, &sig_bytes).is_ok()
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn hex_to_bytes(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) || hex.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    for chunk in hex.as_bytes().as_chunks::<2>().0 {
        let s = std::str::from_utf8(chunk).ok()?;
        let byte = u8::from_str_radix(s, 16).ok()?;
        out.push(byte);
    }
    Some(out)
}

// ============================================================================
// Standard 5-field UTC Cron parser & matcher (`min hour dom month dow`)
// ============================================================================

/// Validate a standard 5-field cron expression (`minute hour day_of_month month day_of_week`).
pub fn validate_cron_expression(expr: &str) -> Result<()> {
    let fields: Vec<&str> = expr.split_whitespace().collect();
    if fields.len() != 5 {
        bail!(
            "cron expression must have 5 whitespace-separated fields (min hour dom month dow), got {}",
            fields.len()
        );
    }
    parse_cron_field(fields[0], 0, 59)?;
    parse_cron_field(fields[1], 0, 23)?;
    parse_cron_field(fields[2], 1, 31)?;
    parse_cron_field(fields[3], 1, 12)?;
    parse_cron_field(fields[4], 0, 7)?;
    Ok(())
}

/// Return `true` if `dt` (in UTC, minute granularity) matches the 5-field cron expression.
pub fn cron_matches(expr: &str, dt: &DateTime<Utc>) -> Result<bool> {
    let fields: Vec<&str> = expr.split_whitespace().collect();
    if fields.len() != 5 {
        bail!("cron expression must have 5 fields");
    }
    let mins = parse_cron_field(fields[0], 0, 59)?;
    let hours = parse_cron_field(fields[1], 0, 23)?;
    let doms = parse_cron_field(fields[2], 1, 31)?;
    let months = parse_cron_field(fields[3], 1, 12)?;
    let mut dows = parse_cron_field(fields[4], 0, 7)?;
    // Normalize Sunday: both 0 and 7 mean Sunday.
    if dows.contains(&7) && !dows.contains(&0) {
        dows.push(0);
    }

    let minute = dt.minute() as u8;
    let hour = dt.hour() as u8;
    let dom = dt.day() as u8;
    let month = dt.month() as u8;
    let dow = dt.weekday().num_days_from_sunday() as u8;

    Ok(mins.contains(&minute)
        && hours.contains(&hour)
        && doms.contains(&dom)
        && months.contains(&month)
        && dows.contains(&dow))
}

fn parse_cron_field(field: &str, min: u8, max: u8) -> Result<Vec<u8>> {
    let mut values = Vec::new();
    for part in field.split(',') {
        let part = part.trim();
        if part.is_empty() {
            bail!("empty cron field segment in '{field}'");
        }
        let (range_part, step) = if let Some((lhs, rhs)) = part.split_once('/') {
            let step: u8 = rhs
                .parse()
                .with_context(|| format!("invalid cron step '{rhs}'"))?;
            if step == 0 {
                bail!("cron step must be > 0");
            }
            (lhs, step)
        } else {
            (part, 1)
        };

        let (start, end) = if range_part == "*" {
            (min, max)
        } else if let Some((a, b)) = range_part.split_once('-') {
            let a: u8 = a
                .parse()
                .with_context(|| format!("invalid cron range start '{a}'"))?;
            let b: u8 = b
                .parse()
                .with_context(|| format!("invalid cron range end '{b}'"))?;
            if a < min || b > max || a > b {
                bail!("cron range {a}-{b} out of bounds ({min}..={max})");
            }
            (a, b)
        } else {
            let v: u8 = range_part
                .parse()
                .with_context(|| format!("invalid cron value '{range_part}'"))?;
            if v < min || v > max {
                bail!("cron value {v} out of bounds ({min}..={max})");
            }
            if step == 1 {
                (v, v)
            } else {
                (v, max)
            }
        };

        let mut cur = start;
        while cur <= end {
            if !values.contains(&cur) {
                values.push(cur);
            }
            match cur.checked_add(step) {
                Some(next) => cur = next,
                None => break,
            }
        }
    }
    Ok(values)
}

// ============================================================================
// Workflow argument template rendering (`{{input.x}}`, `{{steps.s1.json.y}}`)
// ============================================================================

/// Render `{{path.to.value}}` placeholders recursively inside a JSON value.
///
/// - If a string is *exactly* `{{path}}`, it resolves to the target JSON value
///   directly (preserving numbers, booleans, arrays, objects).
/// - If a string embeds one or more `{{path}}` placeholders inside surrounding
///   text, each placeholder is stringified and substituted inline.
pub fn render_template_value(template: &Value, context: &Value) -> Value {
    match template {
        Value::String(s) => render_template_string(s, context),
        Value::Array(arr) => Value::Array(
            arr.iter()
                .map(|v| render_template_value(v, context))
                .collect(),
        ),
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(k.clone(), render_template_value(v, context));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn render_template_string(s: &str, context: &Value) -> Value {
    let trimmed = s.trim();
    if trimmed.starts_with("{{")
        && trimmed.ends_with("}}")
        && !trimmed[2..trimmed.len() - 2].contains("{{")
    {
        let path = trimmed[2..trimmed.len() - 2].trim();
        if let Some(val) = lookup_path(context, path) {
            return val.clone();
        }
    }

    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("}}") {
            let path = after[..end].trim();
            if let Some(val) = lookup_path(context, path) {
                match val {
                    Value::String(v) => out.push_str(v),
                    Value::Null => {}
                    other => out.push_str(&other.to_string()),
                }
            } else {
                // Leave unresolved placeholder intact so callers can see what was missing.
                out.push_str("{{");
                out.push_str(path);
                out.push_str("}}");
            }
            rest = &after[end + 2..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    Value::String(out)
}

fn lookup_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = root;
    for segment in path.split('.') {
        let seg = segment.trim();
        if seg.is_empty() {
            return None;
        }
        match current {
            Value::Object(map) => current = map.get(seg)?,
            Value::Array(arr) => {
                let idx: usize = seg.parse().ok()?;
                current = arr.get(idx)?;
            }
            _ => return None,
        }
    }
    Some(current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use serde_json::json;

    #[test]
    fn webhook_hmac_round_trip_and_tamper_detection() {
        let secret = "whsec_test_12345";
        let payload = br#"{"event":"push","repo":"beacongateway"}"#;
        let sig = sign_webhook_hmac(secret, payload);
        assert!(sig.starts_with("sha256="));
        assert!(verify_webhook_hmac(secret, payload, &sig));
        assert!(verify_webhook_hmac(
            secret,
            payload,
            sig.strip_prefix("sha256=").unwrap()
        ));
        assert!(!verify_webhook_hmac(secret, b"tampered", &sig));
        assert!(!verify_webhook_hmac("wrong_secret", payload, &sig));
        assert!(!verify_webhook_hmac(secret, payload, "sha256=not-hex"));
    }

    #[test]
    fn cron_expression_matches_expected_timestamps() {
        // Every 15 minutes on weekdays during 9-17 UTC
        let expr = "*/15 9-17 * * 1-5";
        validate_cron_expression(expr).unwrap();

        let mon_09_30 = Utc.with_ymd_and_hms(2026, 12, 28, 9, 30, 0).unwrap(); // Monday
        let mon_09_31 = Utc.with_ymd_and_hms(2026, 12, 28, 9, 31, 0).unwrap();
        let sun_09_30 = Utc.with_ymd_and_hms(2026, 12, 27, 9, 30, 0).unwrap(); // Sunday

        assert!(cron_matches(expr, &mon_09_30).unwrap());
        assert!(!cron_matches(expr, &mon_09_31).unwrap());
        assert!(!cron_matches(expr, &sun_09_30).unwrap());

        // Sunday as 7
        assert!(cron_matches("30 9 * * 7", &sun_09_30).unwrap());
        assert!(validate_cron_expression("bad cron").is_err());
        assert!(validate_cron_expression("60 * * * *").is_err());
    }

    #[test]
    fn template_renderer_preserves_types_and_interpolates_strings() {
        let ctx = json!({
            "input": { "repo": "beacongateway", "limit": 25 },
            "steps": {
                "fetch": {
                    "text": "ok",
                    "json": { "items": [{ "id": "ISSUE-42" }] }
                }
            }
        });
        let tmpl = json!({
            "limit": "{{input.limit}}",
            "title": "Sync {{input.repo}} ({{steps.fetch.json.items.0.id}})",
            "nested": ["{{steps.fetch.text}}"]
        });
        let rendered = render_template_value(&tmpl, &ctx);
        assert_eq!(rendered["limit"], json!(25));
        assert_eq!(rendered["title"], json!("Sync beacongateway (ISSUE-42)"));
        assert_eq!(rendered["nested"][0], json!("ok"));
    }

    #[test]
    fn store_validates_triggers_and_workflows() {
        let bad_interval = TriggerDefinition {
            id: "t1".into(),
            name: "Too fast".into(),
            description: String::new(),
            space_id: None,
            enabled: true,
            kind: TriggerKind::Interval { interval_secs: 5 },
            action: TriggerAction::CallTool {
                tool: "linear__list_issues".into(),
                arguments: json!({}),
            },
            created_at: Utc::now(),
            updated_at: Utc::now(),
            last_fired_at: None,
            last_status: None,
            fire_count: 0,
        };
        assert!(AutomationStore::validate_trigger(&bad_interval).is_err());

        let valid_wf = WorkflowDefinition {
            id: "daily-digest".into(),
            name: "Daily Digest".into(),
            description: "Fetch emails and summarize".into(),
            space_id: None,
            enabled: true,
            steps: vec![WorkflowStep {
                id: "list".into(),
                tool: "google-gmail__list_messages".into(),
                arguments: json!({ "q": "is:unread" }),
                continue_on_error: false,
            }],
            created_at: Utc::now(),
            updated_at: Utc::now(),
            last_run_at: None,
            run_count: 0,
        };
        AutomationStore::validate_workflow(&valid_wf).unwrap();
    }
}
