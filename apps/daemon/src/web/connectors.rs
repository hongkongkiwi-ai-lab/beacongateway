//! Built-in Connector Catalog, one-click installation, and per-account permission APIs.

use super::*;
use beacongw_core::connector::{
    AccountPermissionConfig, AccountScope, CapabilityPermissions, ConnectorCatalog,
    ConnectorFamily, SupportTier,
};
use std::collections::{BTreeMap, HashMap};

const KEY_CONNECTOR_PERMISSIONS: &str = "headless.connector_permissions";

pub type PermissionStore = BTreeMap<String, AccountPermissionConfig>;

pub(super) async fn load_permissions(admin: &Admin) -> Result<PermissionStore> {
    let raw = admin
        .control
        .runtime
        .repositories
        .app_settings
        .get(KEY_CONNECTOR_PERMISSIONS)
        .await?;
    Ok(raw
        .as_deref()
        .and_then(|s| serde_json::from_str::<PermissionStore>(s).ok())
        .unwrap_or_default())
}

async fn save_permissions(admin: &Admin, store: &PermissionStore) -> Result<()> {
    admin
        .control
        .runtime
        .repositories
        .app_settings
        .set(KEY_CONNECTOR_PERMISSIONS, &serde_json::to_string(store)?)
        .await?;
    admin.policy.write().expect("policy").connector_permissions = store.clone();
    Ok(())
}

pub(super) async fn manage_action(admin: &Admin, action: &str, p: &Value) -> Result<Value> {
    match action {
        "connectors-catalog" => catalog_list(admin, p).await,
        "connectors-install" => catalog_install(admin, p).await,
        "connectors-permissions-list" => {
            let store = load_permissions(admin).await?;
            Ok(json!({ "permissions": store }))
        }
        "connectors-permissions-get" => {
            let server_id = p["server_id"].as_str().context("Missing server_id")?.trim();
            let store = load_permissions(admin).await?;
            let config = store.get(server_id).cloned();
            Ok(json!({ "server_id": server_id, "config": config }))
        }
        "connectors-permissions-set" => permissions_set(admin, p).await,
        "connectors-permissions-delete" => permissions_delete(admin, p).await,
        _ => anyhow::bail!("Unknown connector action: {action}"),
    }
}

async fn catalog_list(admin: &Admin, p: &Value) -> Result<Value> {
    let catalog = ConnectorCatalog::builtin();
    let query = p["query"].as_str().unwrap_or("");
    let family: Option<ConnectorFamily> = p["family"]
        .as_str()
        .filter(|s| !s.is_empty() && *s != "all")
        .map(|s| serde_json::from_value(Value::String(s.to_owned())))
        .transpose()
        .context("Invalid connector family")?;
    let tier: Option<SupportTier> = p["support_tier"]
        .as_str()
        .filter(|s| !s.is_empty() && *s != "all")
        .map(|s| serde_json::from_value(Value::String(s.to_owned())))
        .transpose()
        .context("Invalid support_tier")?;

    let matches = catalog.search(query, family, tier);

    // Enrich with installed servers and saved per-account permission configs.
    let repos = &admin.control.runtime.repositories;
    let space_id = resolve_space_id(admin, p["space_id"].as_str()).await?;
    let installed = repos.installed_server.list_for_space(&space_id).await?;
    let perm_store = load_permissions(admin).await?;

    let mut items = Vec::with_capacity(matches.len());
    for connector in matches {
        let prefix = format!("{}--", connector.id);
        let accounts: Vec<Value> = installed
            .iter()
            .filter(|srv| {
                srv.server_id.eq_ignore_ascii_case(&connector.id)
                    || srv.server_id.to_ascii_lowercase().starts_with(&prefix)
                    || perm_store
                        .get(&srv.server_id)
                        .and_then(|c| c.connector_id.as_deref())
                        .is_some_and(|cid| cid.eq_ignore_ascii_case(&connector.id))
            })
            .map(|srv| {
                let perm = perm_store.get(&srv.server_id);
                json!({
                    "server_id": srv.server_id,
                    "name": srv.display_name(),
                    "enabled": srv.enabled,
                    "account_label": perm.map(|c| c.account_label.clone()).filter(|s| !s.is_empty()),
                    "account_scope": perm.map(|c| c.account_scope.clone()).unwrap_or_default(),
                    "permissions": perm.map(|c| c.permissions.clone()),
                })
            })
            .collect();

        items.push(json!({
            "connector": connector,
            "installed_count": accounts.len(),
            "accounts": accounts,
        }));
    }

    let families: Vec<Value> = [
        ConnectorFamily::GoogleWorkspace,
        ConnectorFamily::Development,
        ConnectorFamily::Infrastructure,
        ConnectorFamily::Communication,
        ConnectorFamily::Knowledge,
        ConnectorFamily::Business,
        ConnectorFamily::SearchAndData,
        ConnectorFamily::Personal,
    ]
    .into_iter()
    .map(|f| {
        json!({
            "id": f,
            "label": f.display_name(),
        })
    })
    .collect();

    Ok(json!({
        "version": catalog.version,
        "total": items.len(),
        "space_id": space_id,
        "families": families,
        "connectors": items,
    }))
}

async fn catalog_install(admin: &Admin, p: &Value) -> Result<Value> {
    let connector_id = p["connector_id"]
        .as_str()
        .context("Missing connector_id")?
        .trim();
    let account_label = p["account_label"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let credential = p["credential"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let extra_headers: BTreeMap<String, String> = if p["headers"].is_object() {
        serde_json::from_value(p["headers"].clone()).context("Invalid headers map")?
    } else {
        BTreeMap::new()
    };

    let catalog = ConnectorCatalog::builtin();
    let spec =
        catalog.build_install_spec(connector_id, account_label, credential, extra_headers)?;

    let space_id = resolve_space_id(admin, p["space_id"].as_str()).await?;
    let enable = p["enable"].as_bool().unwrap_or(true);

    let env_map: HashMap<String, String> = spec.env.into_iter().collect();
    let headers_map: HashMap<String, String> = spec.headers.into_iter().collect();

    let params = beacongw_control::ServersCreateParams {
        server_id: spec.server_id.clone(),
        space_id: Some(space_id.clone()),
        name: Some(spec.name.clone()),
        description: Some(spec.description.clone()),
        alias: None,
        icon: spec.icon.clone(),
        command: spec.command,
        args: spec.args,
        env: env_map,
        url: spec.url,
        headers: headers_map,
        inputs: HashMap::new(),
        enable,
    };

    let created = handlers::servers_create(&admin.control, params)
        .await
        .map_err(|e| anyhow::anyhow!(e.message))?;

    // Persist per-account permissions (either caller-provided or connector defaults).
    let permissions: CapabilityPermissions = if !p["permissions"].is_null() {
        serde_json::from_value(p["permissions"].clone()).context("Invalid permissions")?
    } else {
        spec.default_permissions
    };
    let account_scope: AccountScope = if !p["account_scope"].is_null() {
        serde_json::from_value(p["account_scope"].clone()).context("Invalid account_scope")?
    } else {
        AccountScope::default()
    };

    {
        let _lock = admin.lock.lock().await;
        let mut store = load_permissions(admin).await?;
        store.insert(
            spec.server_id.clone(),
            AccountPermissionConfig {
                server_id: spec.server_id.clone(),
                connector_id: Some(spec.connector_id.clone()),
                account_label: account_label.unwrap_or_default().to_owned(),
                account_scope,
                permissions,
                updated_at: chrono::Utc::now(),
            },
        );
        save_permissions(admin, &store).await?;
    }

    refresh_routes(admin).await?;
    admin.peers.notify_change();

    Ok(json!({
        "installed": created,
        "server_id": spec.server_id,
        "connector_id": spec.connector_id,
        "space_id": space_id,
    }))
}

async fn permissions_set(admin: &Admin, p: &Value) -> Result<Value> {
    let server_id = p["server_id"]
        .as_str()
        .context("Missing server_id")?
        .trim()
        .to_owned();
    anyhow::ensure!(!server_id.is_empty(), "server_id must not be empty");

    let permissions: CapabilityPermissions =
        serde_json::from_value(p["permissions"].clone()).context("Invalid permissions")?;
    let account_scope: AccountScope = if !p["account_scope"].is_null() {
        serde_json::from_value(p["account_scope"].clone()).context("Invalid account_scope")?
    } else {
        AccountScope::default()
    };
    let connector_id = p["connector_id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let account_label = p["account_label"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let config = AccountPermissionConfig {
        server_id: server_id.clone(),
        connector_id,
        account_label: account_label.unwrap_or_default(),
        account_scope,
        permissions,
        updated_at: chrono::Utc::now(),
    };

    let _lock = admin.lock.lock().await;
    let mut store = load_permissions(admin).await?;
    store.insert(server_id.clone(), config.clone());
    save_permissions(admin, &store).await?;

    Ok(json!({
        "server_id": server_id,
        "config": config,
    }))
}

async fn permissions_delete(admin: &Admin, p: &Value) -> Result<Value> {
    let server_id = p["server_id"].as_str().context("Missing server_id")?.trim();
    let _lock = admin.lock.lock().await;
    let mut store = load_permissions(admin).await?;
    let removed = store.remove(server_id).is_some();
    if removed {
        save_permissions(admin, &store).await?;
    }
    Ok(json!({
        "server_id": server_id,
        "removed": removed,
    }))
}

async fn resolve_space_id(admin: &Admin, requested: Option<&str>) -> Result<String> {
    if let Some(id) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(id.to_owned());
    }
    let spaces = admin
        .control
        .runtime
        .repositories
        .space
        .get_default()
        .await?
        .context("No default space found")?;
    Ok(spaces.id.to_string())
}
