//! Desktop Tauri commands for the Built-in Connector Marketplace, per-account
//! Read/Write/Delete permission editor, and OpenAPI 3.x REST connector importer.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use beacongw_core::application::ServerAppService;
use beacongw_core::connector::{
    parse_openapi_spec, AccountPermissionConfig, AccountScope, CapabilityPermissions,
    ConnectorCatalog, ConnectorFamily, ConnectorInstallSpec, SupportTier,
};
use beacongw_core::domain::{
    HostingType, InstalledServer, ServerDefinition, ServerSource, TransportConfig,
    TransportMetadata,
};
use serde::{Deserialize, Serialize};
use tauri::State;
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::state::AppState;

/// Shared AppSettings key matching `apps/daemon/src/web/connectors.rs` so desktop
/// and headless daemon read/write the exact same per-account permission store.
const KEY_CONNECTOR_PERMISSIONS: &str = "headless.connector_permissions";

type PermissionStore = BTreeMap<String, AccountPermissionConfig>;

async fn load_permissions(state: &AppState) -> Result<PermissionStore, String> {
    let raw = state
        .settings_repository
        .get(KEY_CONNECTOR_PERMISSIONS)
        .await
        .map_err(|e| e.to_string())?;
    Ok(raw
        .as_deref()
        .and_then(|s| serde_json::from_str::<PermissionStore>(s).ok())
        .unwrap_or_default())
}

async fn save_permissions(state: &AppState, store: &PermissionStore) -> Result<(), String> {
    let json = serde_json::to_string(store).map_err(|e| e.to_string())?;
    state
        .settings_repository
        .set(KEY_CONNECTOR_PERMISSIONS, &json)
        .await
        .map_err(|e| e.to_string())
}

/// Convert a [`ConnectorInstallSpec`] from the built-in catalog into a canonical
/// [`ServerDefinition`] ready for [`ServerAppService::install`].
pub fn build_definition_from_install_spec(spec: &ConnectorInstallSpec) -> ServerDefinition {
    let (transport, hosting_type) = if let Some(ref cmd) = spec.command {
        (
            TransportConfig::Stdio {
                command: cmd.clone(),
                args: spec.args.clone(),
                env: spec.env.clone().into_iter().collect(),
                metadata: TransportMetadata::default(),
            },
            HostingType::Local,
        )
    } else if !spec.operations.is_empty() {
        (
            TransportConfig::Rest {
                base_url: spec.url.clone().unwrap_or_default(),
                headers: spec.headers.clone().into_iter().collect(),
                operations: spec.operations.clone(),
                metadata: TransportMetadata::default(),
            },
            HostingType::Remote,
        )
    } else {
        (
            TransportConfig::Http {
                url: spec.url.clone().unwrap_or_default(),
                headers: spec.headers.clone().into_iter().collect(),
                metadata: TransportMetadata::default(),
            },
            HostingType::Remote,
        )
    };

    ServerDefinition {
        id: spec.server_id.clone(),
        name: spec.name.clone(),
        description: Some(spec.description.clone()),
        alias: None,
        auth: None,
        icon: spec.icon.clone(),
        transport,
        categories: vec![],
        publisher: None,
        source: ServerSource::Registry {
            url: "builtin://marketplace".to_owned(),
            name: "BeaconGW Marketplace".to_owned(),
        },
        badges: vec![],
        hosting_type,
        license: None,
        license_url: None,
        installation: None,
        capabilities: None,
        sponsored: None,
        media: None,
        changelog_url: None,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct FamilyOption {
    pub id: ConnectorFamily,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstalledAccountSummary {
    pub server_id: String,
    pub name: String,
    pub enabled: bool,
    pub oauth_connected: bool,
    pub account_label: Option<String>,
    pub account_scope: AccountScope,
    pub permissions: CapabilityPermissions,
}

#[derive(Debug, Clone, Serialize)]
pub struct MarketplaceConnectorItem {
    pub connector: beacongw_core::connector::ConnectorDefinition,
    pub installed_count: usize,
    pub accounts: Vec<InstalledAccountSummary>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MarketplaceCatalogResponse {
    pub version: String,
    pub total: usize,
    pub space_id: String,
    pub families: Vec<FamilyOption>,
    pub connectors: Vec<MarketplaceConnectorItem>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InstallConnectorRequest {
    pub space_id: String,
    pub connector_id: String,
    pub account_label: Option<String>,
    pub credential: Option<String>,
    #[serde(default)]
    pub extra_headers: BTreeMap<String, String>,
    pub account_scope: Option<AccountScope>,
    pub permissions: Option<CapabilityPermissions>,
    #[serde(default = "default_true")]
    pub enable: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallConnectorResponse {
    pub installed: InstalledServer,
    pub server_id: String,
    pub connector_id: String,
    pub permissions: AccountPermissionConfig,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetConnectorPermissionsRequest {
    pub server_id: String,
    pub connector_id: Option<String>,
    pub account_label: Option<String>,
    pub account_scope: Option<AccountScope>,
    pub permissions: CapabilityPermissions,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImportOpenApiRequest {
    pub space_id: String,
    pub spec: Option<String>,
    pub spec_url: Option<String>,
    pub base_url: Option<String>,
    pub server_id: Option<String>,
    pub name: Option<String>,
    pub credential: Option<String>,
    pub header_name: Option<String>,
    pub header_prefix: Option<String>,
    pub account_label: Option<String>,
    pub account_scope: Option<AccountScope>,
    pub permissions: Option<CapabilityPermissions>,
    pub max_operations: Option<usize>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportOpenApiResponse {
    pub dry_run: bool,
    pub title: String,
    pub base_url: String,
    pub operations_count: usize,
    pub warnings: Vec<String>,
    pub server_id: Option<String>,
    pub installed: Option<InstalledServer>,
}

/// List built-in catalog connectors filtered by query/family/tier and enriched
/// with installed accounts and saved per-account permissions for `space_id`.
#[tauri::command]
pub async fn list_connector_catalog(
    state: State<'_, AppState>,
    app_service: State<'_, Arc<RwLock<Option<ServerAppService>>>>,
    space_id: String,
    query: Option<String>,
    family: Option<String>,
    tier: Option<String>,
) -> Result<MarketplaceCatalogResponse, String> {
    let catalog = ConnectorCatalog::builtin();

    let family_filter: Option<ConnectorFamily> = family
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all")
        .map(|s| serde_json::from_value(serde_json::Value::String(s.to_owned())))
        .transpose()
        .map_err(|e| format!("Invalid connector family: {e}"))?;

    let tier_filter: Option<SupportTier> = tier
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all")
        .map(|s| serde_json::from_value(serde_json::Value::String(s.to_owned())))
        .transpose()
        .map_err(|e| format!("Invalid support tier: {e}"))?;

    let matches = catalog.search(query.as_deref().unwrap_or(""), family_filter, tier_filter);

    let installed = {
        let lock = app_service.read().await;
        if let Some(service) = lock.as_ref() {
            service
                .list_for_space(&space_id)
                .await
                .map_err(|e| e.to_string())?
        } else {
            Vec::new()
        }
    };

    let perm_store = load_permissions(&state).await?;

    let mut connectors = Vec::with_capacity(matches.len());
    for connector in matches {
        let prefix = format!("{}--", connector.id);
        let accounts: Vec<InstalledAccountSummary> = installed
            .iter()
            .filter(|srv| {
                let perm = perm_store.get(&srv.server_id);
                let by_perm = perm
                    .and_then(|c| c.connector_id.as_deref())
                    .is_some_and(|cid| cid.eq_ignore_ascii_case(&connector.id));
                by_perm
                    || srv.server_id.eq_ignore_ascii_case(&connector.id)
                    || srv.server_id.to_ascii_lowercase().starts_with(&prefix)
            })
            .map(|srv| {
                let perm = perm_store.get(&srv.server_id);
                InstalledAccountSummary {
                    server_id: srv.server_id.clone(),
                    name: srv.display_name().to_owned(),
                    enabled: srv.enabled,
                    oauth_connected: srv.oauth_connected,
                    account_label: perm
                        .map(|c| c.account_label.clone())
                        .filter(|s| !s.is_empty()),
                    account_scope: perm
                        .map(|c| c.account_scope.clone())
                        .unwrap_or(AccountScope::Personal),
                    permissions: perm
                        .map(|c| c.permissions.clone())
                        .unwrap_or_else(|| connector.default_permissions.clone()),
                }
            })
            .collect();

        connectors.push(MarketplaceConnectorItem {
            installed_count: accounts.len(),
            accounts,
            connector: connector.clone(),
        });
    }

    let families = vec![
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
    .map(|f| FamilyOption {
        label: f.display_name().to_owned(),
        id: f,
    })
    .collect();

    Ok(MarketplaceCatalogResponse {
        version: catalog.version.clone(),
        total: connectors.len(),
        space_id,
        families,
        connectors,
    })
}

/// One-click install of a built-in catalog connector into a Space with optional
/// account label, credential, and per-account Read/Write/Delete permissions.
#[tauri::command]
pub async fn install_connector_from_catalog(
    state: State<'_, AppState>,
    app_service: State<'_, Arc<RwLock<Option<ServerAppService>>>>,
    request: InstallConnectorRequest,
) -> Result<InstallConnectorResponse, String> {
    let space_uuid = Uuid::parse_str(&request.space_id).map_err(|e| e.to_string())?;
    let catalog = ConnectorCatalog::builtin();
    let spec = catalog
        .build_install_spec(
            request.connector_id.trim(),
            request.account_label.as_deref(),
            request.credential.as_deref(),
            request.extra_headers,
        )
        .map_err(|e| e.to_string())?;

    let definition = build_definition_from_install_spec(&spec);

    let installed = {
        let lock = app_service.read().await;
        let service = lock.as_ref().ok_or("ServerAppService not initialized")?;
        let srv = service
            .install(space_uuid, &spec.server_id, &definition, HashMap::new())
            .await
            .map_err(|e| e.to_string())?;
        if request.enable && !srv.enabled {
            let _ = service.enable(space_uuid, &spec.server_id).await;
        }
        srv
    };

    let perm_config = AccountPermissionConfig {
        server_id: spec.server_id.clone(),
        connector_id: Some(spec.connector_id.clone()),
        account_label: request
            .account_label
            .unwrap_or_else(|| "Default".to_owned()),
        account_scope: request.account_scope.unwrap_or_default(),
        permissions: request.permissions.unwrap_or(spec.default_permissions),
        updated_at: chrono::Utc::now(),
    };

    let mut store = load_permissions(&state).await?;
    store.insert(spec.server_id.clone(), perm_config.clone());
    save_permissions(&state, &store).await?;

    Ok(InstallConnectorResponse {
        installed,
        server_id: spec.server_id,
        connector_id: spec.connector_id,
        permissions: perm_config,
    })
}

/// Update per-account Read/Write/Delete permissions and account scope for an
/// installed server.
#[tauri::command]
pub async fn set_connector_permissions(
    state: State<'_, AppState>,
    request: SetConnectorPermissionsRequest,
) -> Result<AccountPermissionConfig, String> {
    let server_id = request.server_id.trim();
    if server_id.is_empty() {
        return Err("server_id must not be empty".to_owned());
    }

    let mut store = load_permissions(&state).await?;
    let existing = store.get(server_id).cloned();

    let config = AccountPermissionConfig {
        server_id: server_id.to_owned(),
        connector_id: request
            .connector_id
            .or_else(|| existing.as_ref().and_then(|e| e.connector_id.clone())),
        account_label: request
            .account_label
            .filter(|s| !s.trim().is_empty())
            .or_else(|| existing.as_ref().map(|e| e.account_label.clone()))
            .unwrap_or_else(|| "Default".to_owned()),
        account_scope: request
            .account_scope
            .or_else(|| existing.as_ref().map(|e| e.account_scope.clone()))
            .unwrap_or_default(),
        permissions: request.permissions,
        updated_at: chrono::Utc::now(),
    };

    store.insert(server_id.to_owned(), config.clone());
    save_permissions(&state, &store).await?;
    Ok(config)
}

/// Delete saved per-account permission overrides for a server (reverts to defaults).
#[tauri::command]
pub async fn delete_connector_permissions(
    state: State<'_, AppState>,
    server_id: String,
) -> Result<bool, String> {
    let mut store = load_permissions(&state).await?;
    let removed = store.remove(server_id.trim()).is_some();
    if removed {
        save_permissions(&state, &store).await?;
    }
    Ok(removed)
}

/// Import an OpenAPI 3.x JSON or YAML spec (from raw text or URL) as a native
/// declarative REST connector (`TransportConfig::Rest`). Supports `dry_run: true`
/// to preview parsed operations before installing.
#[tauri::command]
pub async fn import_openapi_connector(
    state: State<'_, AppState>,
    app_service: State<'_, Arc<RwLock<Option<ServerAppService>>>>,
    request: ImportOpenApiRequest,
) -> Result<ImportOpenApiResponse, String> {
    let spec_raw = if let Some(raw) = request
        .spec
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        raw.to_owned()
    } else if let Some(spec_url) = request
        .spec_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !spec_url.starts_with("http://") && !spec_url.starts_with("https://") {
            return Err("spec_url must start with http:// or https://".to_owned());
        }
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent(concat!("BeaconGW/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .get(spec_url)
            .send()
            .await
            .map_err(|e| format!("Failed to fetch OpenAPI spec from {spec_url}: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("OpenAPI spec URL returned HTTP {}", resp.status()));
        }
        resp.text().await.map_err(|e| e.to_string())?
    } else {
        return Err("Provide either `spec` (JSON/YAML) or `spec_url`".to_owned());
    };

    let base_url_override = request
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let parsed = parse_openapi_spec(&spec_raw, base_url_override, request.max_operations)
        .map_err(|e| e.to_string())?;

    if request.dry_run {
        return Ok(ImportOpenApiResponse {
            dry_run: true,
            title: parsed.title,
            base_url: parsed.base_url,
            operations_count: parsed.operations.len(),
            warnings: parsed.warnings,
            server_id: None,
            installed: None,
        });
    }

    let space_uuid = Uuid::parse_str(&request.space_id).map_err(|e| e.to_string())?;

    let raw_id = request
        .server_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            let slug: String = parsed
                .title
                .to_ascii_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect();
            let trimmed = slug.trim_matches('-');
            if trimmed.is_empty() {
                "openapi-rest".to_owned()
            } else {
                trimmed.to_owned()
            }
        });

    let server_id = beacongw_core::UserServerEntry::normalize_server_id(&raw_id);
    if server_id.is_empty() {
        return Err("Resolved server_id must not be empty".to_owned());
    }

    let mut headers = HashMap::new();
    if let Some(secret) = request
        .credential
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let header_name = request
            .header_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Authorization");
        let prefix = request.header_prefix.as_deref().unwrap_or("Bearer ");
        let val = if prefix.is_empty() || secret.starts_with(prefix) {
            secret.to_owned()
        } else {
            format!("{prefix}{secret}")
        };
        headers.insert(header_name.to_owned(), val);
    }

    let display_name = request
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&parsed.title)
        .to_owned();

    let definition = ServerDefinition {
        id: server_id.clone(),
        name: display_name,
        description: parsed.description.clone(),
        alias: None,
        auth: None,
        icon: None,
        transport: TransportConfig::Rest {
            base_url: parsed.base_url.clone(),
            headers,
            operations: parsed.operations.clone(),
            metadata: TransportMetadata::default(),
        },
        categories: vec!["rest".to_owned(), "openapi".to_owned()],
        publisher: None,
        source: ServerSource::Registry {
            url: "builtin://marketplace".to_owned(),
            name: "BeaconGW Marketplace".to_owned(),
        },
        badges: vec![],
        hosting_type: HostingType::Remote,
        license: None,
        license_url: None,
        installation: None,
        capabilities: None,
        sponsored: None,
        media: None,
        changelog_url: None,
    };

    let installed = {
        let lock = app_service.read().await;
        let service = lock.as_ref().ok_or("ServerAppService not initialized")?;
        let srv = service
            .install(space_uuid, &server_id, &definition, HashMap::new())
            .await
            .map_err(|e| e.to_string())?;
        if !srv.enabled {
            let _ = service.enable(space_uuid, &server_id).await;
        }
        srv
    };

    let perm_config = AccountPermissionConfig {
        server_id: server_id.clone(),
        connector_id: Some(server_id.clone()),
        account_label: request
            .account_label
            .unwrap_or_else(|| "Default".to_owned()),
        account_scope: request.account_scope.unwrap_or_default(),
        permissions: request.permissions.unwrap_or_default(),
        updated_at: chrono::Utc::now(),
    };
    let mut store = load_permissions(&state).await?;
    store.insert(server_id.clone(), perm_config);
    save_permissions(&state, &store).await?;

    Ok(ImportOpenApiResponse {
        dry_run: false,
        title: parsed.title,
        base_url: parsed.base_url,
        operations_count: parsed.operations.len(),
        warnings: parsed.warnings,
        server_id: Some(server_id),
        installed: Some(installed),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_http_rest_and_stdio_definitions_from_catalog() {
        let catalog = ConnectorCatalog::builtin();

        // HTTP MCP connector (Instabox)
        let http_spec = catalog
            .build_install_spec("instabox", Some("Work"), Some("ib_key"), BTreeMap::new())
            .expect("instabox spec");
        let http_def = build_definition_from_install_spec(&http_spec);
        assert_eq!(http_def.id, "instabox--work");
        assert!(matches!(http_def.transport, TransportConfig::Http { .. }));

        // Declarative REST connector (Phase Secrets)
        let rest_spec = catalog
            .build_install_spec("phase", None, Some("pss_123"), BTreeMap::new())
            .expect("phase spec");
        let rest_def = build_definition_from_install_spec(&rest_spec);
        match rest_def.transport {
            TransportConfig::Rest {
                base_url,
                operations,
                ..
            } => {
                assert!(base_url.contains("phase.dev"));
                assert!(!operations.is_empty());
            }
            other => panic!("expected Rest transport, got {other:?}"),
        }
    }
}
