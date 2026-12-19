//! Friendly paths are keyed by installation UUID. Routing and grants always use
//! the original server ID. A replacement installation never inherits aliases.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const KEY: &str = "headless.account_paths";

#[derive(serde::Serialize, serde::Deserialize, Default)]
pub(super) struct Paths {
    label: String,
    preferred: String,
    aliases: BTreeSet<String>,
}
type Table = BTreeMap<Uuid, Paths>;

pub(super) async fn load(admin: &Admin) -> Result<Table> {
    let raw = admin
        .control
        .runtime
        .repositories
        .app_settings
        .get(KEY)
        .await?;
    Ok(serde_json::from_str(raw.as_deref().unwrap_or("{}"))?)
}

pub(super) async fn forget(admin: &Admin, id: Uuid) -> Result<()> {
    let _guard = admin.lock.lock().await;
    let mut table = load(admin).await?;
    if table.remove(&id).is_some() {
        admin
            .control
            .runtime
            .repositories
            .app_settings
            .set(KEY, &serde_json::to_string(&table)?)
            .await?;
    }
    refresh_locked(admin, &table).await
}

pub(super) fn path(label: &str, id: &str) -> Result<String> {
    let base = id.split_once("--").map_or(id, |(base, _)| base);
    if label.eq_ignore_ascii_case("Default") && id == base {
        Ok(base.into())
    } else {
        accounts::account_id(base, label)
    }
}

pub(super) fn available(admin: &Admin, id: &str, candidate: &str) -> Result<()> {
    let policy = admin.policy.read().expect("policy");
    ensure!(
        (candidate == id || !policy.endpoints.contains_key(candidate))
            && policy
                .aliases
                .get(candidate)
                .is_none_or(|target| target == id),
        "That path already belongs to a different server or account"
    );
    Ok(())
}

pub(super) async fn edit(admin: &Admin, action: &str, params: &Value) -> Result<Value> {
    let _guard = admin.lock.lock().await;
    let space = params["space_id"].as_str().context("Missing space")?;
    let id = params["server_id"].as_str().context("Missing server ID")?;
    let installed = admin
        .control
        .runtime
        .repositories
        .installed_server
        .get_by_server_id(space, id)
        .await?
        .context("Unknown account")?;
    let scoped = admin
        .policy
        .read()
        .expect("policy")
        .endpoints
        .get(id)
        .is_some_and(|v| v.to_string() == space);
    let mut table = load(admin).await?;
    let paths = table.entry(installed.id).or_insert_with(|| Paths {
        preferred: id.into(),
        label: installed
            .display_name()
            .rsplit_once(" · ")
            .map_or("Default", |(_, s)| s)
            .into(),
        ..Default::default()
    });
    if action == "rename-account" {
        let label = params["name"].as_str().unwrap_or_default().trim();
        let label = if label.is_empty() { "Default" } else { label };
        let next = path(label, id)?;
        if scoped {
            available(admin, id, &next)?;
            if paths.preferred != id {
                paths.aliases.insert(paths.preferred.clone());
            }
            paths.aliases.remove(&next);
            paths.preferred = next;
        }
        paths.label = label.into();
    } else {
        ensure!(scoped, "This space has no individual server path");
        let alias = params["alias"].as_str().context("Missing alias")?.trim();
        ensure!(
            !alias.is_empty()
                && alias.len() <= 128
                && alias
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                && !alias.contains("..")
                && alias != ".",
            "Enter a single path segment using letters, digits, dots, underscores or hyphens"
        );
        ensure!(
            alias != id && alias != paths.preferred,
            "The permanent and preferred paths cannot be removed or added as aliases"
        );
        if action == "add-alias" {
            available(admin, id, alias)?;
            ensure!(paths.aliases.insert(alias.into()), "Alias already exists");
        } else {
            ensure!(paths.aliases.remove(alias), "Unknown alias");
        }
    }
    admin
        .control
        .runtime
        .repositories
        .app_settings
        .set(KEY, &serde_json::to_string(&table)?)
        .await?;
    refresh_locked(admin, &table).await?;
    Ok(json!({"saved":true}))
}

pub(super) async fn refresh_locked(admin: &Admin, paths: &Table) -> Result<()> {
    let repos = &admin.control.runtime.repositories;
    let space = repos
        .space
        .get_default()
        .await?
        .context("no default space")?
        .id;
    let rows = repos
        .installed_server
        .list_for_space(&space.to_string())
        .await?;
    let mut policy = admin.policy.write().expect("gateway policy");
    let managed = policy.managed_ids.clone();
    policy.endpoints.retain(|id, _| managed.contains(id));
    policy.aliases.clear();
    for row in &rows {
        let id = &row.server_id;
        if !matches!(id.as_str(), "" | "." | "..")
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            policy.endpoints.entry(id.clone()).or_insert(space);
        }
    }
    for row in rows {
        let Some(entry) = paths.get(&row.id) else {
            continue;
        };
        if policy.endpoints.get(&row.server_id) != Some(&space) {
            continue;
        }
        for alias in entry.aliases.iter().chain([&entry.preferred]) {
            if alias == &row.server_id {
                continue;
            }
            if policy.endpoints.contains_key(alias) {
                // An out-of-band import must not silently redirect existing clients.
                policy.endpoints.remove(alias);
                tracing::warn!(%alias,"Duplicate server path disabled");
            } else {
                policy.aliases.insert(alias.clone(), row.server_id.clone());
            }
        }
    }
    Ok(())
}
