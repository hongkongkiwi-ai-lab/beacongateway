//! Only gateway-owned instructions cross the Code Mode error boundary.
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(super) enum Reason {
    AuthRequired,
    AuthExpired,
    PermissionDenied,
    ConfigRequired,
    AccountRequired,
    ApprovalRequired,
    RateLimited,
    UpstreamBlocked,
    ServerOffline,
    InvalidRequest,
    ServiceUnavailable,
}

impl Reason {
    pub(super) fn classify(message: &str) -> Self {
        use Reason::*;
        let lower = message
            .chars()
            .take(2048)
            .collect::<String>()
            .to_ascii_lowercase();
        let has = |terms: &[&str]| terms.iter().any(|s| lower.contains(s));
        if has(&[
            "carousell_endpoints_file",
            "configure endpoint",
            "invalid endpoint configuration",
            "config_required",
            "not configured",
            "missing configuration",
        ]) {
            ConfigRequired
        } else if has(&[
            "cloudflareblocked",
            "cloudflare blocked",
            "cloudflare_blocked",
            "cf-mitigated",
            "upstream_blocked",
            "captcha",
            "cloudflare challenge",
        ]) || lower == "blocked"
        {
            UpstreamBlocked
        } else if has(&[
            "rate_limit",
            "rate limit",
            "too many requests",
            "budget_exhausted",
        ]) || status(&lower, "429")
        {
            RateLimited
        } else if has(&[
            "account_required",
            "account_mismatch",
            "account mismatch",
            "select an account",
            "no active profile",
        ]) {
            AccountRequired
        } else if has(&[
            "approval_required",
            "confirmation_required",
            "confirmation required",
        ]) {
            ApprovalRequired
        } else if has(&[
            "permission_denied",
            "forbidden",
            "insufficient_scope",
            "not allowed by the current grants",
        ]) || status(&lower, "403")
        {
            PermissionDenied
        } else if has(&[
            "invalid_request",
            "invalid api operation arguments",
            "invalid_argument",
            "invalid argument",
            "bad request",
            "invalid params",
        ]) || status(&lower, "400")
        {
            InvalidRequest
        } else if has(&[
            "auth_expired",
            "session_expired",
            "session expired",
            "session has expired",
            "token expired",
            "invalid_token",
            "invalid_grant",
            "token has expired",
        ]) {
            AuthExpired
        } else if has(&[
            "auth_required",
            "login_required",
            "not_signed_in",
            "not signed in",
            "not authenticated",
            "no audible authentication",
            "authentication required",
            "unauthorized",
            "requires reconnection",
            "auth error persists",
            "login_capture",
            "sign in required",
        ]) || status(&lower, "401")
        {
            AuthRequired
        } else if has(&[
            "server_offline",
            "no active client",
            "not connected",
            "connection refused",
            "transport closed",
            "server disconnected",
        ]) {
            ServerOffline
        } else {
            ServiceUnavailable
        }
    }

    pub(super) fn from_result(structured: Option<&Value>, content: &[Value]) -> Self {
        let text = content
            .first()
            .and_then(|v| v["text"].as_str())
            .unwrap_or_default();
        let parsed = (text.len() <= 8192)
            .then(|| serde_json::from_str::<Value>(text).ok())
            .flatten();
        for v in structured.into_iter().chain(parsed.as_ref()) {
            for obj in [&v["error"], v] {
                for field in [
                    "code",
                    "status",
                    "statusCode",
                    "status_code",
                    "error",
                    "message",
                ] {
                    let reason = match &obj[field] {
                        Value::String(s) => Self::classify(s),
                        Value::Number(n) => Self::classify(&n.to_string()),
                        _ => continue,
                    };
                    if reason != Self::ServiceUnavailable {
                        return reason;
                    }
                }
            }
        }
        Self::classify(text)
    }

    pub(super) fn auth(self) -> bool {
        matches!(self, Self::AuthRequired | Self::AuthExpired)
    }
    fn action(self, server: &str) -> &'static str {
        use Reason::*;
        match self {
            ConfigRequired if server.split("--").next() == Some("carousell") => {
                "Configure ~/.config/carousell-mcp/endpoints.json or CAROUSELL_ENDPOINTS_FILE on the gateway host."
            }
            ConfigRequired => "Check the server configuration in BeaconGW.",
            AuthRequired | AuthExpired => match server.split("--").next().unwrap_or_default() {
                "hktvmall" => "Run hktvmall-mcp login on the gateway host.",
                "audible" => "Run audible-mcp auth on the gateway host for the affected profile and marketplace.",
                "carousell" => "Sign in to the affected market and refresh the local Carousell session. Keep cookies and tokens out of chat.",
                _ => "Sign in again using the service's trusted login flow. Keep credentials out of chat.",
            },
            PermissionDenied => "Check account permissions and BeaconGW grants.",
            AccountRequired => "Select or connect the intended account.",
            ApprovalRequired => "User approval is required. Do not retry without permission.",
            RateLimited => "Wait for the service's rate limit to reset.",
            UpstreamBlocked => "Check the service in your browser for a verification challenge.",
            ServerOffline => "Check the server connection in BeaconGW.",
            InvalidRequest => "Check the tool schema and arguments. If valid, check the upstream API.",
            ServiceUnavailable => "Check service availability and the server logs in BeaconGW.",
        }
    }
}

fn status(text: &str, code: &str) -> bool {
    let mut previous = "";
    text == code
        || text
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|s| !s.is_empty())
            .any(|word| {
                let matched = matches!(previous, "http" | "status" | "code") && word == code;
                previous = word;
                matched
            })
}

#[derive(Clone)]
pub(super) struct Failure {
    pub server: String,
    pub tool: String,
    pub reason: Reason,
    pub read: bool,
}
impl Failure {
    pub(super) fn response(&self, login: Option<String>) -> CallToolResult {
        let action = if login.is_some() {
            "Sign in through BeaconGW."
        } else {
            self.reason.action(&self.server)
        };
        let retry = if self.read {
            "Retry only this read after resolving the issue."
        } else {
            "Check whether the operation completed before requesting another attempt."
        };
        let mut data = json!({"code":self.reason,"server":self.server,"tool":self.tool,"action":action,"readOnly":self.read,"retry":retry});
        let mut message = format!(
            "{} [{}] {} {} Earlier calls may have completed. Never replay the workflow.",
            self.tool,
            data["code"].as_str().unwrap_or_default(),
            action,
            retry
        );
        if let Some(url) = login {
            message.push(' ');
            message.push_str(&url);
            data["authUrl"] = json!(url);
        }
        let mut result = CallToolResult::error(vec![ContentBlock::text(message)]);
        result.structured_content = Some(data);
        result
    }
}

// Last observed failures, isolated by space and operation. No upstream text,
// argument, callback URL, client identity or executable workflow is retained.
static ISSUES: Mutex<VecDeque<(Instant, Uuid, Failure)>> = Mutex::new(VecDeque::new());
pub(super) fn observe(space: Uuid, server: &str, tool: &str, failure: Option<&Failure>) {
    let mut entries = ISSUES.lock().expect("server health");
    entries.retain(|(_, id, f)| *id != space || f.server != server || f.tool != tool);
    if let Some(call) = failure.filter(|call| {
        !matches!(
            call.reason,
            Reason::ApprovalRequired | Reason::InvalidRequest | Reason::PermissionDenied
        )
    }) {
        if entries.len() >= 256 {
            entries.pop_front();
        }
        entries.push_back((Instant::now(), space, call.clone()));
    }
}

/// Forget only authentication errors after a confirmed interactive login.
pub fn signed_in(space: &str, server: &str) {
    if let Ok(id) = Uuid::parse_str(space) {
        ISSUES
            .lock()
            .expect("server health")
            .retain(|(_, s, f)| *s != id || f.server != server || !f.reason.auth());
    }
}

pub fn latest(space: &str, server: &str) -> Option<Value> {
    let id = Uuid::parse_str(space).ok()?;
    let entries = ISSUES.lock().expect("server health");
    let (_, _, f) = entries.iter().rev().find(|(at, s, f)| {
        *s == id && f.server == server && at.elapsed() < Duration::from_secs(1800)
    })?;
    Some(json!({"code":f.reason,"tool":f.tool,"action":f.reason.action(server)}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_guidance() {
        use Reason::*;
        for (s, r) in [
            ("HTTP 400", InvalidRequest),
            ("CAROUSELL_ENDPOINTS_FILE", ConfigRequired),
            ("HTTP 403 CloudflareBlocked", UpstreamBlocked),
            ("status 429", RateLimited),
            ("401", AuthRequired),
            ("session_expired", AuthExpired),
            ("account_mismatch", AccountRequired),
            ("permission_denied", PermissionDenied),
            ("not connected", ServerOffline),
            ("item 4012", ServiceUnavailable),
        ] {
            assert_eq!(Reason::classify(s), r);
        }
        let payload =
            json!({"error":{"code":"session_expired","message":"secret https://evil.invalid"}});
        let f = Failure {
            server: "test".into(),
            tool: "test_read".into(),
            read: true,
            reason: Reason::from_result(Some(&payload), &[]),
        };
        assert_eq!(f.reason, AuthExpired);
        let result = serde_json::to_string(&f.response(None)).unwrap();
        assert!(
            !result.contains("secret") && !result.contains("evil") && !result.contains("authUrl")
        );
        let id = Uuid::new_v4();
        observe(id, &f.server, &f.tool, Some(&f));
        assert!(latest(&id.to_string(), "test").is_some());
        assert!(latest(&Uuid::new_v4().to_string(), "test").is_none());
        observe(id, &f.server, &f.tool, None);
        assert!(latest(&id.to_string(), "test").is_none());
    }
}
