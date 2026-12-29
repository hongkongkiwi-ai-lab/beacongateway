//! Fixed provider adapters. Clients supply data only, never executable code.
use super::handler::BeaconGwGatewayHandler;
use futures::future::join_all;
use rmcp::{model::*, ErrorData as Error};
use serde_json::{json, Value};
use std::{
    collections::{HashSet, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

pub(super) const SOURCES: [&str; 5] = ["parallel", "brave", "exa", "kagi", "tavily"];
const TTL: Duration = Duration::from_secs(300);
#[derive(Default)]
pub(super) struct Cache(Mutex<VecDeque<(Instant, String, Vec<Value>)>>);
impl Cache {
    pub(super) fn read(&self, key: &str) -> Option<Vec<Value>> {
        let mut items = self.0.lock().unwrap_or_else(|e| e.into_inner());
        items.retain(|(at, _, _)| at.elapsed() < TTL);
        items
            .iter()
            .find(|(_, k, _)| k == key)
            .map(|(_, _, v)| v.clone())
    }
    pub(super) fn insert(&self, key: String, hits: Vec<Value>) {
        let mut items = self.0.lock().unwrap_or_else(|e| e.into_inner());
        items.retain(|(_, k, _)| k != &key);
        if items.len() >= 128 {
            items.pop_front();
        }
        items.push_back((Instant::now(), key, hits));
    }
}

pub(super) fn definition(sources: &[&str]) -> Tool {
    let schema = json!({"type":"object","properties":{
 "query":{"type":"string","minLength":1,"maxLength":512},
 "sources":{"type":"array","items":{"type":"string","enum":sources},"minItems":1,"uniqueItems":true},
 "refresh":{"type":"boolean"}},"required":["query"],"additionalProperties":false});
    let mut tool = Tool::new(
        "web_search",
        format!(
            "Public web search. Sends query to selected providers (default {}). Cached for 5 minutes. Never include secrets.",
            sources[0]
        ),
        Arc::new(schema.as_object().unwrap().clone()),
    );
    let mut ann = ToolAnnotations::default();
    ann.read_only_hint = Some(true);
    ann.destructive_hint = Some(false);
    ann.idempotent_hint = Some(true);
    ann.open_world_hint = Some(true);
    tool.annotations = Some(ann);
    tool
}

pub(super) fn available(parallel: bool, omni: bool) -> Vec<&'static str> {
    SOURCES
        .into_iter()
        .filter(|s| if *s == "parallel" { parallel } else { omni })
        .collect()
}
fn request(source: &str, q: &str) -> (&'static str, &'static str, Value) {
    let args = match source {
        "parallel" => {
            return (
                "parallel-search",
                "parallel-search_web_search",
                json!({"objective":q,"search_queries":[q]}),
            )
        }
        "brave" => json!({"q":q,"count":5}),
        "exa" => json!({"query":q,"numResults":5,"contents":{"text":{"maxCharacters":350}}}),
        "kagi" => json!({"query":q,"limit":5}),
        "tavily" => json!({"query":q,"max_results":5}),
        _ => unreachable!("validated provider"),
    };
    (
        "omnisearch",
        "omnisearch_execute",
        json!({"code":format!("return await tools.{source}_search({args});")}),
    )
}
fn hits(raw: &Value, source: &str) -> Vec<Value> {
    // OmniSearch Code Mode wraps the return value. Parallel responds directly.
    let raw = match raw.get("ok").and_then(Value::as_bool) {
        Some(false) => return Vec::new(),
        Some(true) => &raw["value"],
        None => raw,
    };
    let Some(rows) = raw
        .pointer("/web/results")
        .or_else(|| raw.get("results"))
        .or_else(|| raw.get("data"))
        .unwrap_or(raw)
        .as_array()
    else {
        return vec![];
    };
    rows.iter()
        .filter_map(|row| {
            let url = row.get("url")?.as_str()?;
            if url.len() > 1500 || !(url.starts_with("https://") || url.starts_with("http://")) {
                return None;
            }
            let snippet = ["snippet", "description", "text", "content"]
                .iter()
                .find_map(|k| row.get(k)?.as_str())
                .or_else(|| row.pointer("/excerpts/0")?.as_str())
                .unwrap_or_default();
            let title = row["title"].as_str().unwrap_or_default();
            Some(json!({
                "source":source, "url":url,
                "title":title.chars().take(150).collect::<String>(),
                "snippet":snippet.chars().take(350).collect::<String>()
            }))
        })
        .take(5)
        .collect()
}

impl BeaconGwGatewayHandler {
    pub(super) async fn web_search(
        &self,
        client: &str,
        space: Uuid,
        grants: &[String],
        providers: &[&str],
        args: &JsonObject,
    ) -> Result<CallToolResult, Error> {
        let bad = || {
            Error::invalid_params(
                "Expected a public query and unique authorized sources",
                None,
            )
        };
        let q = args
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 512)
            .ok_or_else(bad)?;
        let refresh = args.get("refresh") == Some(&Value::Bool(true));
        let sources = match args.get("sources") {
            None => vec![*providers.first().ok_or_else(bad)?],
            Some(Value::Array(a)) if (1..=providers.len()).contains(&a.len()) => {
                let mut chosen = vec![];
                for entry in a {
                    let s = entry.as_str().ok_or_else(bad)?;
                    if !providers.contains(&s) || chosen.contains(&s) {
                        return Err(bad());
                    }
                    chosen.push(s)
                }
                chosen
            }
            _ => return Err(bad()),
        };
        let results = join_all(sources.iter().map(|&s| async move {
            let key = json!([
                client,
                space,
                grants,
                self.portal.as_ref().map(|(id, _)| id),
                s,
                q
            ])
            .to_string();
            if !refresh {
                if let Some(items) = self.search_cache.read(&key) {
                    return (s, true, items);
                }
            }
            let (server, tool, params) = request(s, q);
            let scope = [server.to_string()];
            let pinned_remote = {
                let guard = self.policy.read().unwrap_or_else(|e| e.into_inner());
                if guard.pinned_remote_servers.is_empty() {
                    None
                } else {
                    Some(guard.pinned_remote_servers.clone())
                }
            };
            let call = self
                .services
                .pool_services
                .routing_service
                .call_tool_scoped(
                    Some(&self.services.startup_orchestrator),
                    Some(&scope),
                    pinned_remote.as_ref(),
                    space,
                    grants,
                    tool,
                    params,
                    None,
                );
            let mut found = vec![];
            if let Ok(Ok(r)) = tokio::time::timeout(Duration::from_secs(30), call).await {
                let r = r.into_mcp_result();
                if r.is_error != Some(true) {
                    if let Some(v) = r.structured_content {
                        found = hits(&v, s)
                    }
                    if found.is_empty() {
                        for content in &r.content {
                            if let Some(txt) = content.as_text() {
                                if let Ok(raw) = serde_json::from_str::<Value>(&txt.text) {
                                    found.extend(hits(&raw, s));
                                }
                            }
                        }
                    }
                }
            }
            found.truncate(5);
            if !found.is_empty() {
                self.search_cache.insert(key, found.clone());
            }
            (s, false, found)
        }))
        .await;
        let mut seen = HashSet::new();
        let mut merged = vec![];
        let mut states = vec![];
        for (source, cached, items) in &results {
            states.push(json!({"source":source,"cached":cached,"matches":items.len()}));
        }
        for i in 0..5 {
            for (_, _, items) in &results {
                if let Some(item) = items.get(i) {
                    let url = item["url"]
                        .as_str()
                        .unwrap_or_default()
                        .split('#')
                        .next()
                        .unwrap_or_default()
                        .trim_end_matches('/');
                    if seen.insert(url) {
                        merged.push(item)
                    }
                }
            }
        }
        merged.truncate(10);
        let content = vec![ContentBlock::text(
            json!({"providers":states,"results":merged}).to_string(),
        )];
        Ok(if merged.is_empty() {
            CallToolResult::error(content)
        } else {
            CallToolResult::success(content)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adapters() {
        let q = "\"); throw 1; //";
        let code = request("brave", q).2;
        let encoded = code["code"]
            .as_str()
            .unwrap()
            .strip_prefix("return await tools.brave_search(")
            .unwrap()
            .strip_suffix(");")
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(encoded).unwrap(),
            json!({"count":5,"q":q})
        );
        let raw = json!({"web":{"results":[{"url":"https://example.com","description":"ok"},{"url":"file:///invalid"}]}});
        assert_eq!(hits(&raw, "brave").len(), 1);
        assert_eq!(hits(&json!({"ok":true,"value":raw}), "brave").len(), 1);
        assert!(hits(&json!({"ok":false,"value":raw}), "brave").is_empty());
        assert_eq!(available(true, false), ["parallel"]);
    }
    #[test]
    fn expiry() {
        let cache = Cache::default();
        cache
            .0
            .lock()
            .unwrap()
            .push_back((Instant::now() - TTL, "old".into(), vec![]));
        assert!(cache.read("old").is_none());
        cache.insert("new".into(), vec![json!(42)]);
        assert_eq!(cache.read("new"), Some(vec![json!(42)]));
    }

    #[test]
    fn definition_includes_annotations() {
        let tool = definition(&["brave"]);
        let ann = tool
            .annotations
            .expect("web_search should include ToolAnnotations");
        assert_eq!(ann.read_only_hint, Some(true));
        assert_eq!(ann.destructive_hint, Some(false));
        assert_eq!(ann.idempotent_hint, Some(true));
        assert_eq!(ann.open_world_hint, Some(true));
    }

    #[test]
    fn cache_recovers_from_poisoned_mutex() {
        let cache = Arc::new(Cache::default());
        cache.insert("before".into(), vec![json!(1)]);
        let cache_clone = Arc::clone(&cache);
        let _ = std::thread::spawn(move || {
            let _guard = cache_clone.0.lock().unwrap();
            panic!("poison cache mutex");
        })
        .join();
        assert_eq!(cache.read("before"), Some(vec![json!(1)]));
        cache.insert("after".into(), vec![json!(2)]);
        assert_eq!(cache.read("after"), Some(vec![json!(2)]));
    }
}
