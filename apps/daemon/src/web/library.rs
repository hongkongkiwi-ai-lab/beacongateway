//! Admin-only index. Never copy transport arguments, headers or credentials.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

type Tags = BTreeMap<Uuid, BTreeSet<String>>;

// Product families are matched on installation IDs, never command lines or secrets.
fn suggested(id: &str) -> &'static [&'static str] {
    let base = id.split("--").next().unwrap_or(id);
    match base {
        "google-docs" | "google-sheets" | "drive-google-local" | "calendar-google-local" => {
            &["google", "productivity"]
        }
        "google-analytics" | "search-console" | "posthog" => &["analytics", "marketing"],
        "revenuecat" | "stripe" => &["payments", "subscriptions"],
        "expo" | "app-store-connect" | "google-play" => &["mobile", "releases"],
        "github-actions" => &["development", "ci"],
        "slack" | "whatsapp" => &["messaging", "communication"],
        "notion" | "lumen" => &["knowledge", "notes"],
        "supabase" => &["database", "cloud"],
        "youtube" => &["video", "research"],
        "hk-powerbank" | "hk-property" => &["hong-kong", "location"],
        "google-maps" => &["google", "location"],
        "openform" => &["forms", "productivity"],
        "home-assistant" => &["home", "automation"],
        "password-manager" => &["security", "secrets"],
        "agent-screen" | "com.trycua-driver" => &["automation", "desktop"],
        "amazon" | "carousell" | "hktvmall" | "iherb" => &["shopping", "search"],
        "audible" | "audible-official" => &["books", "audio"],
        "book-charts" | "goodreads" | "hardcover" | "open-library" => &["books", "research"],
        "aws-docs" => &["cloud", "documentation"],
        "context7" => &["development", "documentation"],
        "basic-memory" | "memory" => &["memory", "knowledge"],
        "brave-search" | "ddg-search" | "omnisearch" | "parallel-search" | "tavily"
        | "web-search-prime" => &["web", "search"],
        "chrome-devtools" | "local.t3-browser" | "playwright" => {
            &["browser", "automation", "testing"]
        }
        "cloudflare-docs" => &["cloudflare", "documentation", "cloud"],
        "cloudflare-observability" => &["cloudflare", "monitoring", "cloud"],
        "cloudflare" | "cloudflare-worker-bindings" | "cloudflare-worker-builds" => {
            &["cloudflare", "infrastructure", "cloud"]
        }
        "digitalocean" | "railway" | "terraform" => &["infrastructure", "cloud"],
        "composio" => &["integrations", "automation"],
        "context-mode" | "sequential-thinking" => &["ai", "productivity"],
        "figma" | "shadcn" => &["design", "development"],
        "inspo" | "mobbin" => &["design", "research"],
        "firebase" => &["cloud", "database", "mobile"],
        "github-mcp-repos" | "octocode-mcp" => &["git", "development", "search"],
        "gmail-google-local" => &["email", "productivity"],
        "infisical" | "phase" => &["security", "secrets"],
        "itsaplan" | "linear" => &["projects", "issues"],
        "metro-mcp" | "mobile-mcp" => &["development", "mobile"],
        "namecheap" => &["domains", "dns"],
        "opendata" => &["research", "data"],
        "osv" | "semgrep" => &["security", "development"],
        "planetscale" => &["database", "cloud"],
        "reddit" => &["social", "research"],
        "rustrak" => &["monitoring", "issues"],
        "tailscale" => &["networking", "security"],
        "trigger" => &["automation", "development"],
        "text-editor" | "wasm-word-count" => &["text", "productivity"],
        name if name.starts_with("t3-code") => &["development", "automation"],
        _ => &[],
    }
}

fn normalize(tags: Vec<String>) -> Result<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    for raw in tags {
        let tag = raw.trim().to_lowercase();
        ensure!(
            !tag.is_empty()
                && tag.chars().count() <= 40
                && !tag.contains([',', '#'])
                && !tag.chars().any(char::is_control),
            "Use 1–40 characters per tag, without commas or #"
        );
        out.insert(tag);
    }
    ensure!(out.len() <= 32, "Use at most 32 tags per server");
    Ok(out)
}

pub(super) async fn run(admin: &Admin, action: &str, p: Value) -> Result<Value> {
    let space: Uuid = serde_json::from_value(p["space_id"].clone())?;
    let repos = &admin.control.runtime.repositories;
    let key = format!("headless.tags.{space}");
    let servers = repos
        .installed_server
        .list_for_space(&space.to_string())
        .await?;
    let lock = admin.lock.lock().await;
    let mut tags: Tags = serde_json::from_str(
        &repos
            .app_settings
            .get(&key)
            .await?
            .unwrap_or_else(|| "{}".into()),
    )?;
    if matches!(action, "auto-tags" | "onboard") {
        let target = if action == "onboard" {
            Some(serde_json::from_value::<Uuid>(p["id"].clone())?)
        } else {
            None
        };
        let mut changed = 0;
        for server in &servers {
            if target.is_some_and(|id| id != server.id) {
                continue;
            }
            let values = tags.entry(server.id).or_default();
            let before = values.len();
            for tag in suggested(&server.server_id) {
                if values.len() < 32 {
                    values.insert((*tag).to_owned());
                }
            }
            if values.is_empty() {
                if let Some(d) = server.get_definition() {
                    for category in d.categories.into_iter().take(4) {
                        if let Ok(valid) = normalize(vec![category]) {
                            values.extend(valid);
                        }
                    }
                }
            }
            if values.len() != before {
                changed += 1;
            }
        }
        repos
            .app_settings
            .set(&key, &serde_json::to_string(&tags)?)
            .await?;
        return Ok(json!({"changed":changed}));
    }
    if action == "tags" {
        let id: Uuid = serde_json::from_value(p["id"].clone())?;
        ensure!(servers.iter().any(|s| s.id == id), "Unknown installation");
        let values = normalize(serde_json::from_value(p["tags"].clone())?)?;
        if values.is_empty() {
            tags.remove(&id);
        } else {
            tags.insert(id, values);
        }
        repos
            .app_settings
            .set(&key, &serde_json::to_string(&tags)?)
            .await?;
        return Ok(json!({"saved":true}));
    }
    drop(lock);
    let mut tools: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for f in repos
        .server_feature_core
        .list_for_space(&space.to_string())
        .await?
    {
        if f.feature_type == beacongw_core::FeatureType::Tool && f.is_available {
            tools.entry(f.server_id).or_default().push(f.feature_name);
        }
    }
    let expiry = repos.credential.oauth_expirations(&space).await?;
    let mut out = BTreeMap::new();
    for s in servers {
        let definition = s.get_definition();
        let transport = definition.as_ref().map(|d| match d.transport {
            beacongw_core::domain::TransportConfig::Stdio { .. } => "stdio",
            beacongw_core::domain::TransportConfig::Http { .. } => "http",
            beacongw_core::domain::TransportConfig::Wasm { .. } => "wasm",
            beacongw_core::domain::TransportConfig::Rest { .. } => "rest",
        });
        let mut names = tools.remove(&s.server_id).unwrap_or_default();
        names.sort();
        let capabilities: BTreeSet<_> = names
            .iter()
            .flat_map(|name| {
                let op = name.to_lowercase();
                beacongw_gateway::mcp::capabilities::labels(&s.server_id, Some(&op))
                    .collect::<Vec<_>>()
            })
            .collect();
        let mut configured: BTreeSet<_> = s
            .input_values
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, _)| k.clone())
            .collect();
        if let Some(id) = s.credential_profile_id {
            if let Some(profile) = repos.credential_profile.get_summary(&id).await? {
                configured.extend(profile.input_keys);
            }
        }
        let missing: Vec<_> = definition
            .iter()
            .flat_map(|d| &d.transport.metadata().inputs)
            .filter(|i| i.required && i.default.is_none() && !configured.contains(&i.id))
            .map(|i| &i.id)
            .collect();
        let categories = definition.as_ref().map(|d| &d.categories);
        out.insert(
            s.id,
            json!({
                "tags":tags.get(&s.id).cloned().unwrap_or_default(),
                "missing_inputs":missing,"capabilities":capabilities,"categories":categories,"transport":transport,"source":json!(s.source)["type"],
                "created":s.created_at,"updated":s.updated_at,"tools":names,
                "expires":expiry.get(&s.server_id),
                "activity":beacongw_gateway::mcp::metrics::activity(space,&s.server_id),
            }),
        );
    }
    Ok(json!(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validate_tags() {
        assert_eq!(suggested("composio--work"), suggested("composio"));
        assert_eq!(suggested("audible"), &["books", "audio"]);
        assert_eq!(
            normalize(vec!["  Books ".into(), "BOOKS".into(), "中文".into()])
                .unwrap()
                .len(),
            2
        );
        for bad in ["", "  ", "a,b", "b#c", "a\nb"] {
            assert!(normalize(vec![bad.into()]).is_err());
        }
        assert!(normalize((0..33).map(|n| n.to_string()).collect()).is_err());
    }
}
