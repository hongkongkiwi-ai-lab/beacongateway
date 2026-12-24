//! A portal is a projection of the caller's resolved tools, never a grant.
use super::handler::BeaconGwGatewayHandler;
use crate::services::ApprovalPayload;
use rmcp::{model::*, ErrorData as Error};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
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
    /// Only explicitly reviewed operations may skip the operator prompt.
    #[serde(default)]
    pub automatic: Vec<String>,
    #[serde(default)]
    pub web_search: bool,
    #[serde(default)]
    pub search_sources: Option<Vec<String>>,
    #[serde(default)]
    pub max_result_bytes: Option<usize>,
}
const QUERY: &str = "query_tools";
const CALL: &str = "call_tool";

fn query_tool() -> Tool {
    let schema = json!({
        "type":"object",
        "properties":{
            "query":{"type":"string","maxLength":256},
            "exact":{"type":"boolean"},
            "offset":{"type":"integer","minimum":0}
        },
        "required":["query"], "additionalProperties":false
    });
    Tool::new(QUERY,
        "Find authorized tools by task, service or name. Use exact=true with a qualified name for its input schema. Use offset to page.",
        Arc::new(schema.as_object().unwrap().clone()))
}
fn call_tool() -> Tool {
    let schema = json!({
        "type":"object",
        "properties":{"name":{"type":"string"},"arguments":{"type":"object"}},
        "required":["name","arguments"],"additionalProperties":false
    });
    Tool::new(CALL,
        "Invoke one tool returned by query_tools with its qualified name and JSON arguments. Check the exact schema first. May require approval.",
        Arc::new(schema.as_object().unwrap().clone()))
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
            !self.servers.is_empty() && self.servers.iter().all(|s| !s.is_empty() && s != "*"),
            "select specific servers"
        );
        anyhow::ensure!(
            self.max_result_bytes
                .is_none_or(|n| (1024..=16_777_216).contains(&n)),
            "result limit must be 1024 to 16777216 bytes"
        );
        Ok(())
    }
    pub fn allows(&self, name: &str) -> bool {
        self.tools
            .as_ref()
            .is_none_or(|t| t.iter().any(|n| n == name))
    }
    pub fn list(&self, mut tools: Vec<Tool>) -> Vec<Tool> {
        tools.retain(|t| self.allows(&t.name));
        if tools.is_empty() {
            return vec![];
        }
        match self.mode {
            Mode::Standard => tools,
            Mode::Compact => vec![query_tool(), call_tool()],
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
    fn search(&self, tools: &[(String, Tool)], args: &JsonObject) -> Result<CallToolResult, Error> {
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
            return Ok(answer(
                json!({"name":t.name,"description":t.description,"inputSchema":t.input_schema,"annotations":t.annotations}),
            ));
        }
        let q = q.trim().to_lowercase();
        let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
        let mut found = vec![];
        for (server, t) in tools {
            let name = t.name.to_lowercase();
            let desc = t.description.as_deref().unwrap_or_default();
            let haystack = format!("{} {} {}", server, name, desc.to_lowercase());
            if q.split_whitespace().all(|word| haystack.contains(word)) {
                found.push((name != q, !name.contains(&q), &t.name, server, desc));
            }
        }
        found.sort_unstable();
        let hits: Vec<_> = found.iter().skip(offset).take(5).map(|(_,_,name,server,desc)| {
            json!({"server":server,"name":name,"summary":desc.chars().take(180).collect::<String>()})
        }).collect();
        Ok(answer(json!({"matches":hits,"total":found.len()})))
    }
}

impl BeaconGwGatewayHandler {
    pub(super) async fn portal_call(
        &self,
        client: &str,
        grants: &[String],
        scope: &[String],
        params: &mut CallToolRequestParams,
    ) -> Result<Option<CallToolResult>, Error> {
        let Some((id, portal)) = &self.portal else {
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
        if portal.web_search && params.name == "web_search" {
            let sources = portal.providers(
                features
                    .iter()
                    .filter(|f| scope.contains(&f.server_id) && f.is_available)
                    .map(|f| (f.server_id.as_str(), f.qualified_name())),
            );
            return self
                .web_search(client, portal.space_id, grants, &sources, &args)
                .await
                .map(Some);
        }
        let tools: Vec<_> = features
            .into_iter()
            .filter(|f| {
                scope.contains(&f.server_id) && f.is_available && portal.allows(&f.qualified_name())
            })
            .filter_map(|f| {
                let name = f.qualified_name();
                let mut t: Tool = serde_json::from_value(f.raw_json?).ok()?;
                t.name = name.into();
                Some((f.server_id, t))
            })
            .collect();
        if portal.mode != Mode::Standard && params.name == QUERY {
            return portal.search(&tools, &args).map(Some);
        }
        if portal.mode == Mode::Compact {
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
        let (server, _) = tools
            .iter()
            .find(|(_, t)| t.name == params.name)
            .ok_or_else(|| invalid("Unknown tool"))?;
        if !portal.automatic.iter().any(|name| name == &params.name) {
            let payload = ApprovalPayload {
                tool_name: params.name.to_string(),
                summary: format!("Run {} on {} via portal {}", params.name, server, id),
                space_id: Some(portal.space_id),
                space_name: None,
                diff: None,
                action: Some(id.clone()),
                allow_always: false,
                raw_args: json!(params.arguments),
                affects_other_clients: false,
            };
            self.services
                .approval_broker
                .request_approval(client, &params.name, payload)
                .await
                .map_err(|_| invalid("Operation needs administrator approval"))?;
        }
        if !self.scope(client).is_some_and(|ids| ids.contains(server)) {
            return Err(invalid("Portal permissions changed"));
        }
        Ok(None)
    }
}
