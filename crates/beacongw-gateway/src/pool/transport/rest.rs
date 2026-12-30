//! Declarative REST / OpenAPI transport.
//!
//! Turns a list of [`RestOperation`]s + `base_url` + `headers` into an
//! in-process MCP server over `tokio::io::duplex` so any REST or OpenAPI
//! service works as a first-class MCP server with zero external processes.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use beacongw_core::connector::RestOperation;
use beacongw_core::{LogLevel, LogSource, ServerLog, ServerLogManager};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData as McpError, ServerHandler};
use serde_json::{Map, Value};
use tracing::{debug, error, info, warn};
use uuid::Uuid;

use super::{create_client_handler, Transport, TransportConnectResult, TransportType};

const MAX_RESPONSE_BYTES: usize = 256 * 1024;
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Declarative REST / OpenAPI transport backed by an in-process MCP server.
pub struct RestTransport {
    base_url: String,
    headers: HashMap<String, String>,
    operations: Vec<RestOperation>,
    space_id: Uuid,
    server_id: String,
    log_manager: Option<Arc<ServerLogManager>>,
    connect_timeout: Duration,
    event_tx: Option<tokio::sync::broadcast::Sender<beacongw_core::DomainEvent>>,
    redact: Arc<Vec<String>>,
    proxy: Option<String>,
    no_proxy: Option<String>,
}

impl RestTransport {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        base_url: String,
        headers: HashMap<String, String>,
        operations: Vec<RestOperation>,
        space_id: Uuid,
        server_id: String,
        log_manager: Option<Arc<ServerLogManager>>,
        connect_timeout: Duration,
        event_tx: Option<tokio::sync::broadcast::Sender<beacongw_core::DomainEvent>>,
    ) -> Self {
        Self {
            base_url,
            headers,
            operations,
            space_id,
            server_id,
            log_manager,
            connect_timeout,
            event_tx,
            redact: Arc::new(Vec::new()),
            proxy: None,
            no_proxy: None,
        }
    }

    pub fn with_redacted_values(mut self, redact: Vec<String>) -> Self {
        self.redact = Arc::new(redact);
        self
    }

    pub fn with_proxy(mut self, proxy: Option<String>, no_proxy: Option<String>) -> Self {
        self.proxy = proxy;
        self.no_proxy = no_proxy;
        self
    }

    async fn log(&self, level: LogLevel, message: impl Into<String>) {
        if let Some(lm) = &self.log_manager {
            let log = ServerLog::new(level, LogSource::App, message.into());
            let _ = lm
                .append(&self.space_id.to_string(), &self.server_id, log)
                .await;
        }
    }

    fn build_http_client(&self) -> Result<reqwest::Client, String> {
        let mut builder = reqwest::Client::builder()
            .timeout(DEFAULT_REQUEST_TIMEOUT)
            .user_agent(concat!("BeaconGW/", env!("CARGO_PKG_VERSION")));

        if let Some(ref proxy_url) = self.proxy {
            let trimmed = proxy_url.trim();
            if trimmed.eq_ignore_ascii_case("direct") {
                builder = builder.no_proxy();
            } else if !trimmed.is_empty() {
                let mut proxy = reqwest::Proxy::all(trimmed)
                    .map_err(|e| format!("Invalid proxy URL '{trimmed}': {e}"))?;
                if let Some(ref np) = self.no_proxy {
                    proxy = proxy.no_proxy(reqwest::NoProxy::from_string(np));
                }
                builder = builder.proxy(proxy);
            }
        }

        builder
            .build()
            .map_err(|e| format!("Failed to construct HTTP client: {e}"))
    }
}

#[async_trait]
impl Transport for RestTransport {
    async fn connect(&self) -> TransportConnectResult {
        let base_url = self.base_url.trim().trim_end_matches('/').to_string();
        if base_url.is_empty()
            || !(base_url.starts_with("http://") || base_url.starts_with("https://"))
        {
            let msg = format!(
                "Invalid REST connector base_url '{}': must start with http:// or https://",
                self.base_url
            );
            self.log(LogLevel::Error, &msg).await;
            return TransportConnectResult::Failed(msg);
        }

        if self.operations.is_empty() {
            let msg = "REST connector has no operations configured".to_string();
            self.log(LogLevel::Error, &msg).await;
            return TransportConnectResult::Failed(msg);
        }

        let http_client = match self.build_http_client() {
            Ok(c) => c,
            Err(e) => {
                self.log(LogLevel::Error, &e).await;
                return TransportConnectResult::Failed(e);
            }
        };

        let server_handler = RestMcpServerHandler {
            server_id: self.server_id.clone(),
            base_url: base_url.clone(),
            headers: self.headers.clone(),
            operations: self.operations.clone(),
            http_client,
        };

        let (client_io, server_io) = tokio::io::duplex(64 * 1024);
        let server_id_bg = self.server_id.clone();
        tokio::spawn(async move {
            match rmcp::service::serve_server(server_handler, server_io).await {
                Ok(running) => {
                    let _ = running.waiting().await;
                }
                Err(e) => {
                    warn!(
                        server_id = %server_id_bg,
                        error = %e,
                        "In-process REST MCP server bridge exited with error"
                    );
                }
            }
        });

        let client_handler = create_client_handler(
            &self.server_id,
            self.space_id,
            self.event_tx.clone(),
            self.log_manager.clone(),
            self.redact.clone(),
        );

        match tokio::time::timeout(
            self.connect_timeout,
            rmcp::service::serve_client(client_handler, client_io),
        )
        .await
        {
            Ok(Ok(client)) => {
                info!(
                    server_id = %self.server_id,
                    base_url = %base_url,
                    operations = self.operations.len(),
                    "[RestTransport] Connected to declarative REST MCP connector"
                );
                self.log(
                    LogLevel::Info,
                    format!(
                        "Connected to declarative REST connector ({} operations)",
                        self.operations.len()
                    ),
                )
                .await;
                TransportConnectResult::Connected(client)
            }
            Ok(Err(e)) => {
                let msg = format!("MCP handshake failed for REST connector: {e}");
                error!(server_id = %self.server_id, error = %msg, "[RestTransport] Handshake failed");
                self.log(LogLevel::Error, &msg).await;
                TransportConnectResult::Failed(msg)
            }
            Err(_) => {
                let msg = "REST connector MCP handshake timed out".to_string();
                error!(server_id = %self.server_id, "[RestTransport] Timeout");
                self.log(LogLevel::Error, &msg).await;
                TransportConnectResult::Failed(msg)
            }
        }
    }

    fn transport_type(&self) -> TransportType {
        TransportType::Rest
    }

    fn description(&self) -> String {
        format!("rest:{}", self.base_url)
    }
}

#[derive(Clone)]
struct RestMcpServerHandler {
    server_id: String,
    base_url: String,
    headers: HashMap<String, String>,
    operations: Vec<RestOperation>,
    http_client: reqwest::Client,
}

impl ServerHandler for RestMcpServerHandler {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::default();
        info.capabilities = ServerCapabilities::builder().enable_tools().build();
        info.server_info = rmcp::model::Implementation::new(
            format!("beacongw-rest-{}", self.server_id),
            env!("CARGO_PKG_VERSION"),
        );
        info
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let tools: Vec<Tool> = self
            .operations
            .iter()
            .map(|op| {
                let schema_map = normalize_object_schema(&op.input_schema);
                let mut tool = Tool::new(
                    op.name.clone(),
                    op.description.clone(),
                    Arc::new(schema_map),
                );
                let mut annotations = ToolAnnotations::new();
                annotations.read_only_hint = Some(op.read_only);
                annotations.destructive_hint = Some(op.destructive);
                annotations.open_world_hint = Some(true);
                tool.annotations = Some(annotations);
                tool
            })
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let op_name = request.name.as_ref();
        let Some(op) = self.operations.iter().find(|o| o.name == op_name) else {
            return Err(McpError::invalid_params(
                format!("Unknown REST operation '{op_name}'"),
                None,
            ));
        };

        let args = request.arguments.unwrap_or_default();
        let (resolved_path, consumed_path_keys) = substitute_path_params(&op.path, &args)
            .map_err(|e| McpError::invalid_params(e, None))?;

        let mut full_url = join_base_and_path(&self.base_url, &resolved_path);
        let method = reqwest::Method::from_bytes(op.method.trim().to_ascii_uppercase().as_bytes())
            .map_err(|e| {
                McpError::internal_error(format!("Invalid HTTP method '{}': {e}", op.method), None)
            })?;

        let mut remaining: Map<String, Value> = Map::new();
        for (k, v) in args {
            if !consumed_path_keys.contains(&k) {
                remaining.insert(k, v);
            }
        }

        let sends_body = matches!(
            method,
            reqwest::Method::POST | reqwest::Method::PUT | reqwest::Method::PATCH
        );
        if !sends_body && !remaining.is_empty() {
            let query_pairs = flatten_query_params(&remaining);
            if !query_pairs.is_empty() {
                let qs = query_pairs
                    .iter()
                    .map(|(k, v)| format!("{}={}", urlencoding::encode(k), urlencoding::encode(v)))
                    .collect::<Vec<_>>()
                    .join("&");
                let sep = if full_url.contains('?') { '&' } else { '?' };
                full_url.push(sep);
                full_url.push_str(&qs);
            }
        }

        let mut req_builder = self.http_client.request(method.clone(), &full_url);
        for (hname, hval) in &self.headers {
            req_builder = req_builder.header(hname, hval);
        }

        if sends_body {
            if remaining.len() == 1 && remaining.contains_key("body") {
                if let Some(body_val) = remaining.remove("body") {
                    req_builder = req_builder.json(&body_val);
                }
            } else if !remaining.is_empty() {
                req_builder = req_builder.json(&Value::Object(remaining));
            }
        }

        debug!(
            server_id = %self.server_id,
            operation = %op.name,
            method = %method,
            url = %full_url,
            "[RestTransport] Executing REST operation"
        );

        let response = match req_builder.send().await {
            Ok(resp) => resp,
            Err(e) => {
                return Ok(CallToolResponse::Complete(CallToolResult::error(vec![
                    ContentBlock::text(format!("HTTP request failed: {e}")),
                ])));
            }
        };

        let status = response.status();
        let raw_bytes = match response.bytes().await {
            Ok(b) => b,
            Err(e) => {
                return Ok(CallToolResponse::Complete(CallToolResult::error(vec![
                    ContentBlock::text(format!(
                        "Failed to read HTTP response body (status {}): {e}",
                        status.as_u16()
                    )),
                ])));
            }
        };

        let truncated = raw_bytes.len() > MAX_RESPONSE_BYTES;
        let slice = if truncated {
            &raw_bytes[..MAX_RESPONSE_BYTES]
        } else {
            &raw_bytes[..]
        };
        let body_str = String::from_utf8_lossy(slice);
        let formatted_body = if let Ok(json_val) = serde_json::from_str::<Value>(&body_str) {
            serde_json::to_string_pretty(&json_val).unwrap_or_else(|_| body_str.into_owned())
        } else {
            body_str.into_owned()
        };

        let mut output = if formatted_body.is_empty() {
            format!(
                "HTTP {} {}",
                status.as_u16(),
                status.canonical_reason().unwrap_or("")
            )
            .trim()
            .to_string()
        } else {
            formatted_body
        };
        if truncated {
            output.push_str("\n...[response truncated at 256 KiB]");
        }

        if status.is_success() {
            Ok(CallToolResponse::Complete(CallToolResult::success(vec![
                ContentBlock::text(output),
            ])))
        } else {
            Ok(CallToolResponse::Complete(CallToolResult::error(vec![
                ContentBlock::text(format!("HTTP {} Error:\n{}", status.as_u16(), output)),
            ])))
        }
    }
}

fn normalize_object_schema(val: &Value) -> Map<String, Value> {
    let mut map = val.as_object().cloned().unwrap_or_default();
    map.entry("type".to_string())
        .or_insert_with(|| Value::String("object".to_string()));
    map.entry("properties".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    map
}

fn substitute_path_params(
    template: &str,
    args: &Map<String, Value>,
) -> Result<(String, HashSet<String>), String> {
    let mut out = String::with_capacity(template.len());
    let mut consumed = HashSet::new();
    let mut chars = template.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '{' {
            let mut key = String::new();
            let mut closed = false;
            for next_ch in chars.by_ref() {
                if next_ch == '}' {
                    closed = true;
                    break;
                }
                key.push(next_ch);
            }
            if !closed || key.is_empty() {
                out.push('{');
                out.push_str(&key);
                continue;
            }
            let Some(val) = args.get(&key) else {
                return Err(format!("Missing required path parameter '{key}'"));
            };
            let raw_str = value_to_scalar_string(val)
                .ok_or_else(|| format!("Path parameter '{key}' must be a scalar value"))?;
            out.push_str(&urlencoding::encode(&raw_str));
            consumed.insert(key);
        } else {
            out.push(ch);
        }
    }

    Ok((out, consumed))
}

fn join_base_and_path(base_url: &str, path: &str) -> String {
    let base = base_url.trim_end_matches('/');
    if path.is_empty() || path == "/" {
        base.to_string()
    } else if path.starts_with('/') {
        format!("{base}{path}")
    } else {
        format!("{base}/{path}")
    }
}

fn flatten_query_params(map: &Map<String, Value>) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for (k, v) in map {
        match v {
            Value::Null => {}
            Value::Array(arr) => {
                for item in arr {
                    if let Some(s) = value_to_scalar_string(item) {
                        pairs.push((k.clone(), s));
                    }
                }
            }
            other => {
                if let Some(s) = value_to_scalar_string(other) {
                    pairs.push((k.clone(), s));
                }
            }
        }
    }
    pairs
}

fn value_to_scalar_string(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

#[cfg(test)]
impl TransportConnectResult {
    fn status_label(&self) -> &'static str {
        match self {
            TransportConnectResult::Connected(_) => "Connected",
            TransportConnectResult::OAuthRequired { .. } => "OAuthRequired",
            TransportConnectResult::Failed(_) => "Failed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Path, Query};
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, post};
    use axum::{Json, Router};

    #[tokio::test]
    async fn rest_transport_lists_and_executes_operations_over_http() {
        let app = Router::new()
            .route(
                "/items/{id}",
                get(
                    |Path(id): Path<String>,
                     Query(q): Query<HashMap<String, String>>,
                     headers: HeaderMap| async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        Json(serde_json::json!({
                            "id": id,
                            "expand": q.get("expand").cloned(),
                            "auth": auth,
                        }))
                    },
                ),
            )
            .route(
                "/items",
                post(|Json(body): Json<Value>| async move {
                    (
                        StatusCode::CREATED,
                        Json(serde_json::json!({ "created": body })),
                    )
                }),
            )
            .route(
                "/fail",
                get(|| async { (StatusCode::BAD_REQUEST, "bad request payload") }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test server");
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let ops = vec![
            RestOperation {
                name: "get_item".into(),
                description: "Fetch an item".into(),
                method: "GET".into(),
                path: "/items/{id}".into(),
                input_schema: serde_json::json!({
                    "type": "object",
                    "required": ["id"],
                    "properties": {
                        "id": { "type": "string" },
                        "expand": { "type": "string" }
                    }
                }),
                read_only: true,
                destructive: false,
            },
            RestOperation {
                name: "create_item".into(),
                description: "Create an item".into(),
                method: "POST".into(),
                path: "/items".into(),
                input_schema: serde_json::json!({
                    "type": "object",
                    "properties": { "title": { "type": "string" } }
                }),
                read_only: false,
                destructive: false,
            },
            RestOperation {
                name: "fail_op".into(),
                description: "Always fails".into(),
                method: "GET".into(),
                path: "/fail".into(),
                input_schema: serde_json::json!({ "type": "object", "properties": {} }),
                read_only: true,
                destructive: false,
            },
        ];

        let mut headers = HashMap::new();
        headers.insert("Authorization".into(), "Bearer test-token".into());

        let transport = RestTransport::new(
            format!("http://{addr}"),
            headers,
            ops,
            Uuid::new_v4(),
            "test-rest".into(),
            None,
            Duration::from_secs(5),
            None,
        );

        let client = match transport.connect().await {
            TransportConnectResult::Connected(c) => c,
            other => panic!("expected Connected, got {:?}", other.status_label()),
        };

        let listed = client.list_tools(None).await.expect("list_tools");
        assert_eq!(listed.tools.len(), 3);
        let get_tool = listed.tools.iter().find(|t| t.name == "get_item").unwrap();
        assert_eq!(
            get_tool.annotations.as_ref().and_then(|a| a.read_only_hint),
            Some(true)
        );

        let mut get_args = Map::new();
        get_args.insert("id".into(), Value::String("abc 123".into()));
        get_args.insert("expand".into(), Value::String("full".into()));
        let get_res = client
            .call_tool(CallToolRequestParams::new("get_item").with_arguments(get_args))
            .await
            .expect("call get_item");
        assert_ne!(get_res.is_error, Some(true));
        let text = get_res.content[0].as_text().unwrap().text.as_str();
        let parsed: Value = serde_json::from_str(text).unwrap();
        assert_eq!(parsed["id"], "abc 123");
        assert_eq!(parsed["expand"], "full");
        assert_eq!(parsed["auth"], "Bearer test-token");

        let mut post_args = Map::new();
        post_args.insert("title".into(), Value::String("Ship PR 3".into()));
        let post_res = client
            .call_tool(CallToolRequestParams::new("create_item").with_arguments(post_args))
            .await
            .expect("call create_item");
        assert_ne!(post_res.is_error, Some(true));
        let post_text = post_res.content[0].as_text().unwrap().text.as_str();
        assert!(post_text.contains("Ship PR 3"));

        let fail_res = client
            .call_tool(CallToolRequestParams::new("fail_op"))
            .await
            .expect("call fail_op");
        assert_eq!(fail_res.is_error, Some(true));
        let fail_text = fail_res.content[0].as_text().unwrap().text.as_str();
        assert!(fail_text.contains("400"));
        assert!(fail_text.contains("bad request payload"));

        let _ = client.cancel().await;
    }
}
