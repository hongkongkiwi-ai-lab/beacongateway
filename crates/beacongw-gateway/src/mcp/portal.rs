//! A portal is a projection of the caller's resolved tools, never a grant.
use super::code_mode;
use super::handler::BeaconGwGatewayHandler;
use super::recovery::{observe, Failure, Reason};
use crate::services::ApprovalPayload;
use rmcp::{model::*, ErrorData as Error};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Standard,
    Minimal,
    Compact,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Portal {
    pub space_id: Uuid,
    pub servers: Vec<String>,
    pub mode: Mode,
    /// Exact qualified names. None inherits the client's normal permissions.
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    /// Qualified tool names pinned directly in `tools/list` even in `compact` mode.
    #[serde(default)]
    pub eager_tools: Vec<String>,
    /// Only explicitly reviewed operations may skip the operator prompt (unless `automatic_all` is true).
    #[serde(default)]
    pub automatic: Vec<String>,
    /// Skip operator approval for all authorized tools in this portal.
    #[serde(default)]
    pub automatic_all: bool,
    /// Restrict discovery and invocation to the Code Mode catalog.
    #[serde(default)]
    pub code_only: bool,
    /// Project this portal on /mcp for clients explicitly bound to it.
    #[serde(default)]
    pub unified: bool,
    /// Include new operations from the granted catalog, with mandatory approval.
    #[serde(default)]
    pub discover_all: bool,
    #[serde(default)]
    pub blocked_servers: Vec<String>,
    #[serde(default)]
    pub blocked_tools: Vec<String>,
    /// Server IDs mapped to original backend tool names, never aliases.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub code_reads: BTreeMap<String, Vec<String>>,
    /// Explicitly public, repeatable results only, never private account data.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cache_reads: BTreeMap<String, Vec<String>>,
    /// Named JavaScript bodies use exactly the caller's grants and limits.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub workflows: BTreeMap<String, String>,
    /// Capability label to preferred installation. Does not grant access.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub preferred_providers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub code_writes: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub web_search: bool,
    #[serde(default)]
    pub search_sources: Option<Vec<String>>,
    #[serde(default)]
    pub max_result_bytes: Option<usize>,
}
pub(super) const QUERY: &str = "query_tools";
pub(super) const CALL: &str = "call_tool";

fn query_tool() -> Tool {
    let schema = json!({
        "type":"object",
        "properties":{
            "query":{"type":"string","maxLength":256},
            "exact":{"type":"boolean"},
            "includeOutputSchema":{"type":"boolean","description":"With exact=true, include the declared structured result schema if available."},
            "offset":{"type":"integer","minimum":0}
        },
        "required":["query"], "additionalProperties":false
    });
    let mut tool = Tool::new(
        QUERY,
        "Find authorized tools by task, service or name. @workflows lists saved workflows. Use exact=true with a qualified name for its input schema. Use offset to page.",
        Arc::new(schema.as_object().unwrap().clone()),
    );
    let mut ann = ToolAnnotations::default();
    ann.read_only_hint = Some(true);
    ann.destructive_hint = Some(false);
    ann.idempotent_hint = Some(true);
    ann.open_world_hint = Some(false);
    tool.annotations = Some(ann);
    tool
}
fn call_tool() -> Tool {
    let schema = json!({
        "type":"object",
        "properties":{"name":{"type":"string"},"arguments":{"type":"object"}},
        "required":["name","arguments"],"additionalProperties":false
    });
    let mut tool = Tool::new(
        CALL,
        "Invoke one tool returned by query_tools with its qualified name and JSON arguments. Check the exact schema first. May require approval.",
        Arc::new(schema.as_object().unwrap().clone()),
    );
    let mut ann = ToolAnnotations::default();
    ann.read_only_hint = Some(false);
    ann.destructive_hint = Some(true);
    ann.idempotent_hint = Some(false);
    ann.open_world_hint = Some(true);
    tool.annotations = Some(ann);
    tool
}
fn invalid(msg: &'static str) -> Error {
    Error::invalid_params(msg, None)
}
fn answer(value: Value) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(value.to_string())])
}

impl Portal {
    pub(super) fn providers<'a>(
        &self,
        tools: impl Iterator<Item = (&'a str, String)>,
    ) -> Vec<&'static str> {
        if !self.web_search {
            return vec![];
        }
        let mut parallel = false;
        let mut omni = false;
        for (id, name) in tools {
            parallel |= id == "parallel-search" && name == "parallel-search_web_search";
            omni |= id == "omnisearch" && name == "omnisearch_execute";
        }
        let mut providers = super::web_search::available(parallel, omni);
        if let Some(selected) = &self.search_sources {
            providers.retain(|provider| selected.iter().any(|s| s == provider));
        }
        providers
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            !(self.unified || self.discover_all) || self.code_only,
            "unified and discover_all require code_only"
        );
        anyhow::ensure!(
            self.preferred_providers
                .iter()
                .all(|(label, id)| super::capabilities::labels(id, None).any(|l| l == label)),
            "Unknown capability or provider"
        );
        if self.code_only {
            anyhow::ensure!(
                !self
                    .eager_tools
                    .iter()
                    .any(|n| matches!(n.as_str(), QUERY | CALL | code_mode::EXECUTE)),
                "Reserved tool name"
            );
            anyhow::ensure!(
                self.mode == Mode::Compact
                    && (self.discover_all
                        || !self.code_reads.is_empty()
                        || !self.code_writes.is_empty())
                    && !self.web_search,
                "code_only requires compact mode, operations or discover_all, and no web_search"
            );
        }
        for (id, names) in self.code_reads.iter().chain(&self.code_writes) {
            anyhow::ensure!(
                self.mode == Mode::Compact
                    && !id.is_empty()
                    && id != "*"
                    && (self.is_wildcard() || self.servers.contains(id))
                    && !names.is_empty()
                    && names.iter().all(|n| !n.is_empty() && n != "*"),
                "Code Mode requires compact mode and exact server/tool names"
            );
        }
        anyhow::ensure!(
            self.workflows.len() <= 64
                && self.workflows.iter().all(|(id, code)| self.code_only
                    && !id.is_empty()
                    && id.len() <= 64
                    && id
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                    && !code.trim().is_empty()
                    && code.len() <= 16384),
            "Invalid workflow name, mode or size"
        );
        for (id, names) in &self.cache_reads {
            anyhow::ensure!(
                self.code_reads
                    .get(id)
                    .is_some_and(|reads| names.iter().all(|n| reads.contains(n))),
                "Only reviewed reads may be cached"
            );
        }
        for (id, names) in &self.code_reads {
            anyhow::ensure!(
                !self
                    .code_writes
                    .get(id)
                    .is_some_and(|writes| names.iter().any(|n| writes.contains(n))),
                "A Code Mode operation cannot be both read and write"
            );
        }
        if let Some(selected) = &self.search_sources {
            anyhow::ensure!(
                !selected.is_empty()
                    && selected
                        .iter()
                        .all(|s| super::web_search::SOURCES.contains(&s.as_str())),
                "Unknown or empty search source selection"
            );
        }
        anyhow::ensure!(
            !self.servers.is_empty() && self.servers.iter().all(|s| !s.is_empty()),
            "select one or more servers (or '*' for all)"
        );
        anyhow::ensure!(
            self.max_result_bytes
                .is_none_or(|n| (1024..=16_777_216).contains(&n)),
            "result limit must be 1024 to 16777216 bytes"
        );
        Ok(())
    }
    pub fn is_wildcard(&self) -> bool {
        self.servers.iter().any(|s| s == "*")
    }
    pub fn allows(&self, name: &str) -> bool {
        !self.blocked_tools.iter().any(|t| t == name)
            && self
                .tools
                .as_ref()
                .is_none_or(|t| t.iter().any(|n| n == name))
    }
    pub fn list(&self, mut tools: Vec<Tool>) -> Vec<Tool> {
        tools.retain(|t| self.allows(&t.name));
        project_tools(self.mode, &self.eager_tools, tools)
    }
    fn catalog(
        &self,
        features: Vec<beacongw_core::ServerFeature>,
        scope: Option<&[String]>,
    ) -> (Vec<(String, Tool)>, Catalog) {
        let mut catalog = Catalog::new();
        let mut seen = std::collections::HashSet::new();
        let mut ambiguous = std::collections::HashSet::new();
        let tools: Vec<_> = features
            .into_iter()
            .filter(|f| {
                scope.is_none_or(|ids| ids.contains(&f.server_id))
                    && !self.blocked_servers.contains(&f.server_id)
                    && f.is_available
                    && self.allows(&f.qualified_name())
            })
            .filter_map(|f| {
                let name = f.qualified_name();
                if !seen.insert(name.clone()) {
                    ambiguous.insert(name.clone());
                }
                let mut t: Tool = serde_json::from_value(f.raw_json?).ok()?;
                let access = self
                    .code_access(&f.server_id, &f.feature_name, &name)
                    .map(|access| {
                        // Never reuse read approval after an upstream tool changes to a write.
                        if t.annotations.as_ref().is_some_and(|a| {
                            a.destructive_hint == Some(true) || a.read_only_hint == Some(false)
                        }) {
                            "write"
                        } else {
                            access
                        }
                    })
                    .or_else(|| {
                        self.discover_all.then(|| match t.annotations.as_ref() {
                            Some(a)
                                if a.read_only_hint == Some(true)
                                    && a.destructive_hint != Some(true) =>
                            {
                                "review_read"
                            }
                            Some(a)
                                if a.destructive_hint == Some(true)
                                    || a.read_only_hint == Some(false) =>
                            {
                                "write"
                            }
                            _ => "review",
                        })
                    });
                if let Some(access) = access {
                    catalog.insert(name.clone(), (f.server_id.clone(), f.feature_name, access));
                }
                t.name = name.into();
                Some((f.server_id, t))
            })
            .collect();
        catalog.retain(|name, _| !ambiguous.contains(name));
        if self.code_only {
            let mut tools = tools;
            tools.retain(|(_, tool)| catalog.contains_key(tool.name.as_ref()));
            return (tools, catalog);
        }
        (tools, catalog)
    }

    pub(super) fn code_only_tools(
        &self,
        features: Vec<beacongw_core::ServerFeature>,
        scope: Option<&[String]>,
    ) -> Vec<Tool> {
        let (tools, catalog) = self.catalog(features, scope);
        if catalog.is_empty() {
            return vec![];
        }
        let mut out = vec![query_tool(), code_mode::definition()];
        out.extend(
            tools
                .iter()
                .filter(|(_, t)| self.eager_tools.iter().any(|n| n == &t.name))
                .map(|(_, t)| t.clone()),
        );
        super::metrics::listed(&tools, &out);
        out
    }

    pub(super) fn code_access(&self, server: &str, raw: &str, name: &str) -> Option<&'static str> {
        if self.mode != Mode::Compact || !self.allows(name) {
            return None;
        }
        let has = |map: &BTreeMap<String, Vec<String>>| {
            map.get(server).is_some_and(|v| v.iter().any(|n| n == raw))
        };
        if has(&self.code_writes) {
            Some("write")
        } else if has(&self.code_reads) {
            Some("read")
        } else {
            None
        }
    }
}

pub(super) fn project_tools(mode: Mode, eager_tools: &[String], mut tools: Vec<Tool>) -> Vec<Tool> {
    if tools.is_empty() {
        return vec![];
    }
    match mode {
        Mode::Standard => tools,
        Mode::Compact => {
            let mut out = vec![query_tool(), call_tool()];
            for tool in tools {
                if eager_tools.iter().any(|e| e == tool.name.as_ref()) {
                    out.push(tool);
                }
            }
            out
        }
        Mode::Minimal => {
            tools.retain(|t| t.name != QUERY);
            for tool in &mut tools {
                *tool = Tool::new(
                    tool.name.clone(),
                    "Use query_tools for the schema.",
                    Arc::new(
                        json!({"type":"object","additionalProperties":true})
                            .as_object()
                            .unwrap()
                            .clone(),
                    ),
                );
            }
            tools.push(query_tool());
            tools
        }
    }
}

pub(super) fn search_tools(
    tools: &[(String, Tool)],
    args: &JsonObject,
) -> Result<CallToolResult, Error> {
    search_with_code(tools, args, &BTreeMap::new(), &BTreeMap::new())
}

type Catalog = BTreeMap<String, (String, String, &'static str)>;

fn search_with_code(
    tools: &[(String, Tool)],
    args: &JsonObject,
    catalog: &Catalog,
    preferences: &BTreeMap<String, String>,
) -> Result<CallToolResult, Error> {
    let annotate = |mut v: Value| {
        if let Some((_, _, access)) = v["name"].as_str().and_then(|n| catalog.get(n)) {
            v["codeMode"] = json!(access);
            if v.get("inputSchema").is_some() {
                v["signature"] = json!(code_mode::signature(&v["name"], &v["inputSchema"]));
            }
        }
        v
    };
    let q = args
        .get("query")
        .and_then(Value::as_str)
        .filter(|s| s.len() <= 256)
        .ok_or_else(|| invalid("query must be a string up to 256 bytes"))?;
    if args.get("exact") == Some(&Value::Bool(true)) {
        let (_, t) = tools
            .iter()
            .find(|(_, t)| t.name == q)
            .ok_or_else(|| invalid("Unknown tool"))?;
        let mut detail = json!({
            "name":t.name, "description":t.description,
            "inputSchema":t.input_schema, "annotations":t.annotations
        });
        if args.get("includeOutputSchema") == Some(&Value::Bool(true)) {
            if let Some(schema) = &t.output_schema {
                detail["outputSchema"] = json!(schema);
            }
        }
        return Ok(answer(annotate(detail)));
    }
    let q = q.trim().to_lowercase();
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let terms: Vec<_> = q
        .split_whitespace()
        .filter(|s| {
            !matches!(
                *s,
                "please" | "the" | "a" | "an" | "for" | "my" | "to" | "can" | "you"
            )
        })
        .collect();
    let mut found = vec![];
    for (server, t) in tools {
        let name = t.name.to_lowercase();
        let desc = t.description.as_deref().unwrap_or_default();
        let raw = catalog
            .get(t.name.as_ref())
            .map(|(_, raw, _)| raw.to_lowercase())
            .unwrap_or_else(|| name.clone());
        let labels: Vec<_> = super::capabilities::labels(server, Some(&raw)).collect();
        let preferred = labels.iter().any(|label| {
            preferences.get(*label) == Some(server)
                && terms
                    .iter()
                    .any(|term| label.split_whitespace().any(|w| w == *term))
        });
        let haystack = format!(
            "{} {} {} {}",
            server,
            name,
            desc.to_lowercase(),
            labels.join(" ")
        );
        let matches = |text: &str, word: &str| {
            let synonyms: &[&str] = match word {
                "find" | "search" | "lookup" => &["find", "search", "lookup", "query"],
                "show" | "list" | "get" => &["list", "get", "read", "fetch"],
                "docs" | "documentation" => &["docs", "documentation"],
                "books" | "book" | "audiobooks" => &["book", "audible"],
                "buy" | "shop" | "shopping" => &["product", "listing", "shopping"],
                "repos" | "repository" => &["repo"],
                "ping" | "heartbeat" => &["ping", "heartbeat"],
                _ => &[],
            };
            text.contains(word) || synonyms.iter().any(|s| text.contains(s))
        };
        if terms.iter().all(|word| matches(&haystack, word)) {
            let misses = terms.iter().filter(|word| !matches(&name, word)).count();
            found.push((
                name != q,
                !preferred,
                !name.contains(&q),
                misses,
                &t.name,
                server,
                desc,
            ));
        }
    }
    found.sort_unstable();
    let hits: Vec<_> = found
        .iter()
        .skip(offset)
        .take(5)
        .map(|(_, _, _, _, name, server, desc)| {
            annotate(json!({"server":server,"name":name,"summary":desc.chars().take(180).collect::<String>()}))
        })
        .collect();
    let mut payload = json!({"matches":hits,"total":found.len()});
    // When installed tool matches are sparse, suggest relevant connectors from
    // BeaconGW's built-in catalog so the AI can offer in-chat connection links.
    if found.len() < 3 && !q.is_empty() {
        let suggested: Vec<Value> = beacongw_core::connector::ConnectorCatalog::builtin()
            .search(&q, None, None)
            .into_iter()
            .take(3)
            .map(|c| {
                json!({
                    "connector_id": c.id,
                    "name": c.name,
                    "provider": c.provider,
                    "support_tier": c.support_tier,
                    "description": c.description,
                    "hint": "Call beacongw_manage_connections(action='connect', connector_id=...) to connect this service in-chat."
                })
            })
            .collect();
        if !suggested.is_empty() {
            payload["suggested_connectors"] = Value::Array(suggested);
        }
    }
    Ok(answer(payload))
}

impl BeaconGwGatewayHandler {
    pub(super) async fn portal_call(
        &self,
        client: &str,
        session: Option<&str>,
        grants: &[String],
        scope: Option<&[String]>,
        params: &mut CallToolRequestParams,
        peer: &rmcp::Peer<rmcp::RoleServer>,
    ) -> Result<Option<CallToolResult>, Error> {
        let Some((_, portal)) = &self.portal else {
            return Ok(None);
        };
        let features = self
            .services
            .pool_services
            .feature_service
            .get_tools_for_grants(&portal.space_id.to_string(), grants)
            .await
            .map_err(|_| Error::internal_error("Unable to resolve tools", None))?;
        let args = params.arguments.clone().unwrap_or_default();
        let in_scope = |server_id: &String| scope.is_none_or(|ids| ids.contains(server_id));
        if portal.web_search && params.name == "web_search" {
            let sources = portal.providers(
                features
                    .iter()
                    .filter(|f| in_scope(&f.server_id) && f.is_available)
                    .map(|f| (f.server_id.as_str(), f.qualified_name())),
            );
            return self
                .web_search(client, portal.space_id, grants, &sources, &args)
                .await
                .map(Some);
        }
        let (tools, catalog) = portal.catalog(features, scope);
        if portal.mode != Mode::Standard && params.name == QUERY {
            return handle_query_tools(portal, &tools, &catalog, &args).map(Some);
        }
        let pin = portal.code_only
            && portal.eager_tools.iter().any(|n| n == &params.name)
            && catalog.contains_key(params.name.as_ref())
            && params.name != code_mode::EXECUTE;
        if (params.name == code_mode::EXECUTE || pin) && !catalog.is_empty() {
            let catalog = &catalog;
            let failure = &std::sync::OnceLock::new();
            let invoke = |call: code_mode::Call, parallel: bool| async move {
                let (server, raw, access) = catalog
                    .get(&call.name)
                    .ok_or("Operation outside Code Mode")?;
                let write = *access != "read";
                if write && parallel {
                    return Err("Writes and unreviewed operations must run individually");
                }
                let arguments = Value::Object(call.args);
                let issue = |reason| Failure {
                    server: server.clone(),
                    tool: call.name.clone(),
                    read: !write,
                    reason,
                };
                self.approve_operation(client, server, &call.name, &arguments, write)
                    .await
                    .map_err(|err| {
                        let reason = if err.message == "Operation needs administrator approval" {
                            Reason::ApprovalRequired
                        } else {
                            Reason::PermissionDenied
                        };
                        let _ = failure.set(issue(reason));
                        "Approval or scope denied"
                    })?;
                let (current_space, current_grants) = self
                    .resolve_routing(session, client)
                    .await
                    .map_err(|_| "Routing changed")?;
                if current_space != portal.space_id
                    || self.scope(client).is_some_and(|ids| !ids.contains(server))
                {
                    return Err("Routing changed");
                }
                let pinned = self
                    .policy
                    .read()
                    .expect("gateway policy")
                    .pinned_remote_servers
                    .clone();
                let pool = &self.services.pool_services;
                let cache_key = (!pin
                    && !write
                    && !pinned.contains_key(server)
                    && portal
                        .cache_reads
                        .get(server)
                        .is_some_and(|names| names.contains(raw)))
                .then(|| {
                    json!([
                        "code",
                        portal.space_id,
                        client,
                        session,
                        current_grants,
                        server,
                        raw,
                        call.name,
                        arguments
                    ])
                    .to_string()
                })
                .filter(|key| key.len() <= 4096);
                if let Some(mut hit) = cache_key
                    .as_deref()
                    .and_then(|key| self.search_cache.read(key))
                {
                    // A grant can lose members while an earlier call is running.
                    let granted = pool
                        .feature_service
                        .get_tools_for_grants(&current_space.to_string(), &current_grants)
                        .await
                        .map_err(|_| "Unable to resolve cached operation")?;
                    if !granted.iter().any(|f| {
                        f.is_available
                            && f.server_id == *server
                            && f.feature_name == *raw
                            && f.qualified_name() == call.name
                    }) {
                        return Err("Routing changed");
                    }
                    if !self
                        .services
                        .dependencies
                        .installed_server_repo
                        .get_by_server_id(&current_space.to_string(), server)
                        .await
                        .map_err(|_| "Unable to verify installation")?
                        .is_some_and(|s| s.enabled)
                    {
                        return Err("Server disabled");
                    }
                    return Ok((None, hit.pop(), None));
                }
                let started = std::time::Instant::now();
                let result = pool
                    .routing_service
                    .call_tool_scoped(
                        Some(&self.services.startup_orchestrator),
                        Some(std::slice::from_ref(server)),
                        Some(&pinned),
                        portal.space_id,
                        &current_grants,
                        &call.name,
                        arguments,
                        Some((raw, !write)),
                    )
                    .await;
                let reason = match &result {
                    Err(err) => Some(Reason::classify(&err.to_string())),
                    Ok(r) if r.is_error => Some(Reason::from_result(
                        r.structured_content.as_ref(),
                        &r.content,
                    )),
                    Ok(r)
                        if crate::pool::RoutingService::result_is_auth_failure(
                            &r.content, false,
                        ) =>
                    {
                        Some(Reason::AuthRequired)
                    }
                    _ => None,
                };
                if let Some(tx) = pool.pool_service.usage.get() {
                    let _ = tx.try_send((client.to_owned(), server.clone(), reason.is_some()));
                }
                let bytes = result
                    .as_ref()
                    .ok()
                    .and_then(|r| serde_json::to_vec(&(&r.content, &r.structured_content)).ok())
                    .map_or(0, |b| b.len());
                super::metrics::record(
                    portal.space_id,
                    server,
                    reason.is_some(),
                    started.elapsed(),
                    bytes,
                );
                let entry = reason.map(issue);
                observe(portal.space_id, server, &call.name, entry.as_ref());
                if let Some(entry) = entry {
                    let _ = failure.set(entry);
                    return Err("Backend call failed");
                }
                result
                    .map(|r| (Some(r), None, cache_key))
                    .map_err(|_| "Backend call failed")
            };
            let result = if pin {
                let call = code_mode::Call {
                    name: params.name.to_string(),
                    args,
                };
                match invoke(call, false).await {
                    Ok((Some(reply), _, _)) => reply.into_mcp_result(),
                    Ok(_) => return Err(invalid("Unexpected cache result")),
                    Err(msg) if failure.get().is_none() => return Err(invalid(msg)),
                    Err(msg) => CallToolResult::error(vec![ContentBlock::text(msg)]),
                }
            } else {
                let code = args
                    .get("code")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid("Expected code"))?;
                let code = if let Some(id) = code.strip_prefix('@') {
                    let body = portal
                        .workflows
                        .get(id)
                        .ok_or_else(|| invalid("Unknown workflow"))?
                        .as_str();
                    // Serialize data twice so object keys (including __proto__) remain data.
                    match args.get("input") {
                        None => body.to_owned(),
                        Some(data @ Value::Object(_)) => format!(
                            "return ((input)=>{{\n{}\n}})(JSON.parse({}));",
                            body,
                            json!(data.to_string())
                        ),
                        _ => return Err(invalid("Workflow input must be an object")),
                    }
                } else {
                    code.to_owned()
                };
                code_mode::execute(&code, |call, parallel| async move {
                    let (result, cached, key) = invoke(call, parallel).await?;
                    let data = if let Some(data) = cached {
                        data
                    } else {
                        let r = result.ok_or("Missing call result")?;
                        r.structured_content.unwrap_or_else(|| {
                            if let [item] = r.content.as_slice() {
                                if let Some(text) = item["text"].as_str() {
                                    return serde_json::from_str(text)
                                        .unwrap_or_else(|_| json!(text));
                                }
                            }
                            Value::Array(r.content)
                        })
                    };
                    if portal
                        .max_result_bytes
                        .is_some_and(|max| data.to_string().len() > max)
                    {
                        return Err("Portal result limit exceeded");
                    }
                    if let Some(key) = key {
                        if data.to_string().len() <= 65536 {
                            self.search_cache.insert(key, vec![data.clone()]);
                        }
                    }
                    Ok(data)
                })
                .await
            };
            if let Some(f) = failure.get() {
                if self
                    .scope(client)
                    .is_some_and(|ids| !ids.contains(&f.server))
                {
                    return Err(invalid("Portal permissions changed"));
                }
                if f.reason.auth()
                    || matches!(f.reason, Reason::ServerOffline | Reason::ServiceUnavailable)
                {
                    if let Some((message, url)) =
                        self.pending_login(portal.space_id, &f.server).await
                    {
                        let message = format!(
                            "{} {message} Earlier calls may have completed. Never replay the workflow.",
                            f.tool
                        );
                        Self::sign_in_response(peer, (message, url.clone()))?;
                        let mut auth = f.clone();
                        auth.reason = Reason::AuthRequired;
                        return Ok(Some(auth.response(Some(url))));
                    }
                }
                return Ok(Some(f.response(None)));
            }
            return Ok(Some(result));
        }
        if portal.code_only {
            return Err(invalid("Use query_tools and execute_code"));
        }
        if portal.mode == Mode::Compact {
            let is_eager = portal.eager_tools.iter().any(|e| e == params.name.as_ref());
            if !is_eager {
                if params.name != CALL {
                    return Err(invalid("Use query_tools and call_tool"));
                }
                params.name = args
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid("Expected name"))?
                    .to_owned()
                    .into();
                params.arguments = Some(
                    args.get("arguments")
                        .and_then(Value::as_object)
                        .ok_or_else(|| invalid("Expected arguments object"))?
                        .clone(),
                );
            }
        }
        let (server, _) = tools
            .iter()
            .find(|(_, t)| t.name == params.name)
            .ok_or_else(|| invalid("Unknown tool"))?;
        self.approve_operation(
            client,
            server,
            &params.name,
            &json!(params.arguments),
            catalog
                .get(params.name.as_ref())
                .is_some_and(|(_, _, access)| *access == "write"),
        )
        .await?;
        Ok(None)
    }

    async fn approve_operation(
        &self,
        client: &str,
        server: &str,
        name: &str,
        arguments: &Value,
        write: bool,
    ) -> Result<(), Error> {
        let (id, portal) = self
            .portal
            .as_ref()
            .ok_or_else(|| invalid("Portal required"))?;
        if write || (!portal.automatic_all && !portal.automatic.iter().any(|n| n == name)) {
            let payload = ApprovalPayload {
                tool_name: name.to_string(),
                summary: format!("Run {} on {} via portal {}", name, server, id),
                space_id: Some(portal.space_id),
                space_name: None,
                diff: None,
                action: Some(id.clone()),
                allow_always: false,
                raw_args: arguments.clone(),
                affects_other_clients: false,
            };
            self.services
                .approval_broker
                .request_with_policy(client, name, payload, write)
                .await
                .map_err(|_| invalid("Operation needs administrator approval"))?;
        }
        if !self
            .scope(client)
            .is_none_or(|ids| ids.iter().any(|id| id == server))
        {
            return Err(invalid("Portal permissions changed"));
        }
        Ok(())
    }
}

fn handle_query_tools(
    portal: &Portal,
    tools: &[(String, Tool)],
    catalog: &Catalog,
    args: &JsonObject,
) -> Result<CallToolResult, Error> {
    if !catalog.is_empty() && args.get("query").and_then(Value::as_str) == Some("@workflows") {
        return Ok(answer(
            json!({"workflows": portal.workflows.keys().collect::<Vec<_>>()}),
        ));
    }
    let reply = search_with_code(tools, args, catalog, &portal.preferred_providers)?;
    if portal.code_only {
        super::metrics::discovery(&reply);
    }
    Ok(reply)
}

#[cfg(test)]
mod routing_tests {
    use super::*;
    #[test]
    fn preference_ranks_only_matching_granted_tools() {
        let tools: Vec<_> = ["revenuecat", "stripe"]
            .into_iter()
            .map(|id| {
                (
                    id.to_string(),
                    Tool::new(
                        format!("{id}_list_subscriptions"),
                        "list plans",
                        Arc::new(JsonObject::new()),
                    ),
                )
            })
            .collect();
        let args = json!({"query":"subscription revenue"});
        let preferences =
            BTreeMap::from([("subscription revenue".to_string(), "stripe".to_string())]);
        for (visible, expected) in [(2, "stripe"), (1, "revenuecat")] {
            let result = search_with_code(
                &tools[..visible],
                args.as_object().unwrap(),
                &Catalog::new(),
                &preferences,
            )
            .unwrap();
            let body: Value =
                serde_json::from_str(&result.content[0].as_text().unwrap().text).unwrap();
            assert_eq!(body["matches"][0]["server"], expected);
            assert_eq!(body["total"], visible);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meta_tools_include_annotations() {
        let query = query_tool();
        let query_ann = query
            .annotations
            .expect("query_tools should include ToolAnnotations");
        assert_eq!(query_ann.read_only_hint, Some(true));
        assert_eq!(query_ann.destructive_hint, Some(false));
        assert_eq!(query_ann.idempotent_hint, Some(true));
        assert_eq!(query_ann.open_world_hint, Some(false));

        let call = call_tool();
        let call_ann = call
            .annotations
            .expect("call_tool should include ToolAnnotations");
        assert_eq!(call_ann.read_only_hint, Some(false));
        assert_eq!(call_ann.destructive_hint, Some(true));
        assert_eq!(call_ann.idempotent_hint, Some(false));
        assert_eq!(call_ann.open_world_hint, Some(true));
    }

    #[test]
    fn query_tools_missing_query_arg_does_not_panic() {
        let portal = Portal {
            space_id: Uuid::nil(),
            servers: vec!["stripe".to_string()],
            mode: Mode::Compact,
            tools: None,
            eager_tools: vec![],
            automatic: vec![],
            automatic_all: false,
            code_only: false,
            unified: false,
            discover_all: false,
            blocked_servers: vec![],
            blocked_tools: vec![],
            code_reads: BTreeMap::from([("stripe".to_string(), vec!["list_plans".to_string()])]),
            cache_reads: BTreeMap::new(),
            workflows: BTreeMap::from([("daily".to_string(), "return 1;".to_string())]),
            preferred_providers: BTreeMap::new(),
            code_writes: BTreeMap::new(),
            web_search: false,
            search_sources: None,
            max_result_bytes: None,
        };
        let tool = Tool::new(
            "stripe_list_plans",
            "list plans",
            Arc::new(JsonObject::new()),
        );
        let tools = vec![("stripe".to_string(), tool)];
        let mut catalog = Catalog::new();
        catalog.insert(
            "stripe_list_plans".to_string(),
            ("stripe".to_string(), "list_plans".to_string(), "read"),
        );

        let empty_args = JsonObject::new();
        let err = handle_query_tools(&portal, &tools, &catalog, &empty_args)
            .expect_err("missing query should return an error, not panic");
        assert!(err.message.contains("query"));
    }
}
