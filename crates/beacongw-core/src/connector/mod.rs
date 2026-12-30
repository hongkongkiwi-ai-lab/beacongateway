//! Unified Connector Definitions, Built-in Official MCP Catalog, and Per-Account Permissions.
//!
//! This module provides a single declarative schema for integrations (remote MCP servers,
//! local stdio MCP servers, declarative REST/OpenAPI connectors, and WASM providers)
//! along with per-account capability permission policies (read/write/delete -> allowed/approval/disabled).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub mod openapi;
pub use openapi::{parse_openapi_spec, OpenApiImportResult};

/// High-level product family for organizing connectors in the marketplace and discovery.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorFamily {
    GoogleWorkspace,
    Development,
    Communication,
    Knowledge,
    Business,
    SearchAndData,
    Infrastructure,
    Personal,
}

impl ConnectorFamily {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::GoogleWorkspace => "Google Workspace",
            Self::Development => "Development",
            Self::Communication => "Communication",
            Self::Knowledge => "Knowledge & Productivity",
            Self::Business => "Business & Payments",
            Self::SearchAndData => "Search & Analytics",
            Self::Infrastructure => "Infrastructure & Cloud",
            Self::Personal => "Local & Personal",
        }
    }
}

/// Distinguishes official vendor-hosted MCP servers from API connectors and local helpers.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "snake_case")]
pub enum SupportTier {
    #[default]
    OfficialMcp,
    ApiConnector,
    LocalHelper,
    Limited,
}

/// Permission policy for a capability class or specific tool.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "snake_case")]
pub enum PermissionPolicy {
    /// Execute without prompting the user.
    #[default]
    Allowed,
    /// Require interactive user approval / elicitation before execution.
    Approval,
    /// Blocked for this account; never executed.
    Disabled,
}

/// Action class inferred from MCP tool annotations or naming conventions.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityClass {
    Read,
    Write,
    Delete,
}

/// Per-connector or per-account capability permissions layered on top of OAuth scopes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CapabilityPermissions {
    #[serde(default = "default_allowed")]
    pub read: PermissionPolicy,
    #[serde(default = "default_approval")]
    pub write: PermissionPolicy,
    #[serde(default = "default_disabled")]
    pub delete: PermissionPolicy,
    /// Exact tool-name or capability overrides (highest precedence).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: BTreeMap<String, PermissionPolicy>,
}

fn default_allowed() -> PermissionPolicy {
    PermissionPolicy::Allowed
}
fn default_approval() -> PermissionPolicy {
    PermissionPolicy::Approval
}
fn default_disabled() -> PermissionPolicy {
    PermissionPolicy::Disabled
}

impl Default for CapabilityPermissions {
    fn default() -> Self {
        Self {
            read: PermissionPolicy::Allowed,
            write: PermissionPolicy::Approval,
            delete: PermissionPolicy::Disabled,
            overrides: BTreeMap::new(),
        }
    }
}

impl CapabilityPermissions {
    /// Classify a tool operation into Read / Write / Delete using MCP annotations first,
    /// falling back to standard verb prefixes in the tool name.
    pub fn classify_tool(
        tool_name: &str,
        read_only_hint: Option<bool>,
        destructive_hint: Option<bool>,
    ) -> CapabilityClass {
        let lower = tool_name.to_ascii_lowercase();
        let bare = lower
            .rsplit_once("__")
            .or_else(|| lower.rsplit_once(':'))
            .map_or(lower.as_str(), |(_, op)| op);

        // Destructive check takes priority if explicitly marked or named
        if destructive_hint == Some(true)
            || bare.contains("delete")
            || bare.contains("remove")
            || bare.contains("destroy")
            || bare.contains("purge")
            || bare.contains("drop_")
            || bare.starts_with("drop")
            || bare.contains("revoke")
            || bare.contains("trash")
            || bare.contains("terminate")
        {
            return CapabilityClass::Delete;
        }

        if read_only_hint == Some(true) {
            return CapabilityClass::Read;
        }

        const READ_PREFIXES: &[&str] = &[
            "get_",
            "list_",
            "search_",
            "read_",
            "find_",
            "query_",
            "fetch_",
            "show_",
            "describe_",
            "check_",
            "lookup_",
            "count_",
            "inspect_",
            "view_",
            "export_",
            "resolve_",
            "whoami",
            "me",
        ];
        if READ_PREFIXES.iter().any(|p| bare.starts_with(p))
            || bare == "search"
            || bare == "query"
            || bare == "list"
            || bare == "get"
        {
            return CapabilityClass::Read;
        }

        CapabilityClass::Write
    }

    /// Evaluate the effective permission policy for a tool call.
    pub fn evaluate(
        &self,
        tool_name: &str,
        read_only_hint: Option<bool>,
        destructive_hint: Option<bool>,
    ) -> PermissionPolicy {
        if let Some(policy) = self.overrides.get(tool_name) {
            return *policy;
        }
        if let Some((_, bare)) = tool_name.rsplit_once("__") {
            if let Some(policy) = self.overrides.get(bare) {
                return *policy;
            }
        }
        match Self::classify_tool(tool_name, read_only_hint, destructive_hint) {
            CapabilityClass::Read => self.read,
            CapabilityClass::Write => self.write,
            CapabilityClass::Delete => self.delete,
        }
    }
}

/// Account scope for separating personal, work, and custom accounts.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AccountScope {
    #[default]
    Personal,
    Work,
    Custom(String),
}

/// Stored permission & metadata policy for an installed account/server instance.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccountPermissionConfig {
    /// Installed server ID (e.g. "google-gmail--personal" or "linear").
    pub server_id: String,
    /// Optional catalog connector ID this installation originated from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_id: Option<String>,
    /// Human-friendly account label (e.g. "Personal", "Work").
    #[serde(default = "default_account_label")]
    pub account_label: String,
    #[serde(default)]
    pub account_scope: AccountScope,
    #[serde(default)]
    pub permissions: CapabilityPermissions,
    pub updated_at: DateTime<Utc>,
}

fn default_account_label() -> String {
    "Default".to_string()
}

/// Authentication mechanism for a connector.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorAuthType {
    #[default]
    None,
    Oauth2,
    ApiKey,
    OptionalApiKey,
    Bearer,
    Basic,
}

/// Declarative authentication metadata for a connector.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ConnectorAuth {
    #[serde(rename = "type", default)]
    pub auth_type: ConnectorAuthType,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
    /// HTTP header name when sending an API key or bearer token (e.g. "X-API-Key", "Authorization").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_name: Option<String>,
    /// Optional prefix before the credential value (e.g. "Bearer ").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_prefix: Option<String>,
    /// Environment variable name for stdio MCP servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_var: Option<String>,
    /// URL where the user can create or copy an API key / token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obtain_url: Option<String>,
    /// Concise instructions for connecting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// Whether this connector uses interactive approval/elicitation (e.g. Google official MCPs).
    #[serde(default)]
    pub requires_approval_protocol: bool,
}

/// Declarative REST operation for REST/OpenAPI connectors.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RestOperation {
    /// Tool name exposed to MCP clients (e.g. "list_issues").
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// HTTP method: GET, POST, PUT, PATCH, DELETE.
    pub method: String,
    /// Path template relative to base_url (e.g. "/v1/items/{id}").
    pub path: String,
    /// JSON Schema for tool input parameters.
    #[serde(default)]
    pub input_schema: serde_json::Value,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub destructive: bool,
}

/// Transport configuration for a connector definition.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConnectorTransport {
    /// Remote Streamable HTTP / SSE MCP server.
    Mcp {
        url: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        headers: BTreeMap<String, String>,
    },
    /// Local stdio MCP process.
    LocalMcp {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        env: BTreeMap<String, String>,
    },
    /// Declarative REST/OpenAPI connector executed natively by BeaconGW.
    Rest {
        base_url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spec_url: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        operations: Vec<RestOperation>,
    },
    /// Sandboxed WASM MCP provider plugin.
    Wasm { module_ref: String },
}

/// Declarative connector definition in the BeaconGW catalog.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConnectorDefinition {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub family: ConnectorFamily,
    pub category: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub support_tier: SupportTier,
    pub transport: ConnectorTransport,
    #[serde(default)]
    pub auth: ConnectorAuth,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub default_permissions: CapabilityPermissions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docs_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage_url: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub featured: bool,
}

/// Ready-to-install server parameters derived from a [`ConnectorDefinition`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConnectorInstallSpec {
    pub connector_id: String,
    pub server_id: String,
    pub name: String,
    pub description: String,
    pub icon: Option<String>,
    pub url: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub operations: Vec<RestOperation>,
    pub default_permissions: CapabilityPermissions,
}

/// Embedded + extensible catalog of official MCP servers and connectors.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectorCatalog {
    pub version: String,
    pub connectors: Vec<ConnectorDefinition>,
}

const BUILTIN_CATALOG_JSON: &str = include_str!("catalog.json");
static BUILTIN_CATALOG: OnceLock<ConnectorCatalog> = OnceLock::new();

impl ConnectorCatalog {
    /// Returns the built-in connector catalog bundled with BeaconGW.
    pub fn builtin() -> &'static Self {
        BUILTIN_CATALOG.get_or_init(|| {
            serde_json::from_str(BUILTIN_CATALOG_JSON)
                .expect("built-in connector catalog.json must be valid JSON")
        })
    }

    /// Look up a connector by exact ID (case-insensitive).
    pub fn get(&self, id: &str) -> Option<&ConnectorDefinition> {
        let needle = id.trim();
        self.connectors
            .iter()
            .find(|c| c.id.eq_ignore_ascii_case(needle))
    }

    /// Group all connectors by product family.
    pub fn by_family(&self) -> BTreeMap<ConnectorFamily, Vec<&ConnectorDefinition>> {
        let mut grouped: BTreeMap<ConnectorFamily, Vec<&ConnectorDefinition>> = BTreeMap::new();
        for connector in &self.connectors {
            grouped.entry(connector.family).or_default().push(connector);
        }
        grouped
    }

    /// Natural-language search across connector IDs, names, providers, categories,
    /// capabilities, tags, and descriptions.
    pub fn search(
        &self,
        query: &str,
        family: Option<ConnectorFamily>,
        support_tier: Option<SupportTier>,
    ) -> Vec<&ConnectorDefinition> {
        let tokens: Vec<String> = query
            .to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
            .filter(|t| t.len() >= 2)
            .map(ToOwned::to_owned)
            .collect();

        let mut scored: Vec<(u32, &ConnectorDefinition)> = self
            .connectors
            .iter()
            .filter(|c| family.is_none_or(|f| c.family == f))
            .filter(|c| support_tier.is_none_or(|t| c.support_tier == t))
            .filter_map(|c| {
                if tokens.is_empty() {
                    let base = if c.featured { 10 } else { 1 };
                    return Some((base, c));
                }
                let id_l = c.id.to_ascii_lowercase();
                let name_l = c.name.to_ascii_lowercase();
                let prov_l = c.provider.to_ascii_lowercase();
                let cat_l = c.category.to_ascii_lowercase();
                let desc_l = c.description.to_ascii_lowercase();
                let caps_l: Vec<String> = c
                    .capabilities
                    .iter()
                    .map(|s| s.to_ascii_lowercase())
                    .collect();
                let tags_l: Vec<String> = c.tags.iter().map(|s| s.to_ascii_lowercase()).collect();

                let mut score = 0u32;
                let mut matched_tokens = 0usize;
                for tok in &tokens {
                    let mut tok_score = 0u32;
                    if id_l == *tok || name_l == *tok || prov_l == *tok {
                        tok_score += 20;
                    } else if id_l.contains(tok) || name_l.contains(tok) || prov_l.contains(tok) {
                        tok_score += 12;
                    }
                    if cat_l.contains(tok) {
                        tok_score += 8;
                    }
                    if caps_l.iter().any(|cap| cap.contains(tok)) {
                        tok_score += 10;
                    }
                    if tags_l.iter().any(|tag| tag.contains(tok)) {
                        tok_score += 8;
                    }
                    if desc_l.contains(tok) {
                        tok_score += 4;
                    }
                    if tok_score > 0 {
                        matched_tokens += 1;
                        score += tok_score;
                    }
                }
                if matched_tokens == 0 {
                    return None;
                }
                // Bonus for matching all query tokens
                if matched_tokens == tokens.len() {
                    score += 15;
                }
                if c.featured {
                    score += 2;
                }
                Some((score, c))
            })
            .collect();

        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
        scored.into_iter().map(|(_, c)| c).collect()
    }

    /// Build concrete installation parameters from a connector definition.
    pub fn build_install_spec(
        &self,
        connector_id: &str,
        account_label: Option<&str>,
        credential: Option<&str>,
        extra_headers: BTreeMap<String, String>,
    ) -> anyhow::Result<ConnectorInstallSpec> {
        let def = self
            .get(connector_id)
            .ok_or_else(|| anyhow::anyhow!("Unknown connector '{connector_id}'"))?;

        let label = account_label.map(str::trim).filter(|s| !s.is_empty());
        let server_id = match label {
            Some(l) if !l.eq_ignore_ascii_case("default") => {
                let suffix: String = l
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("-")
                    .to_ascii_lowercase();
                anyhow::ensure!(
                    !suffix.is_empty(),
                    "Account label must contain letters or digits"
                );
                format!("{}--{suffix}", def.id)
            }
            _ => def.id.clone(),
        };
        let display_name = match label {
            Some(l) if !l.eq_ignore_ascii_case("default") => format!("{} · {l}", def.name),
            _ => def.name.clone(),
        };

        let mut url = None;
        let mut headers = BTreeMap::new();
        let mut command = None;
        let mut args = Vec::new();
        let mut env = BTreeMap::new();
        let mut operations = Vec::new();

        match &def.transport {
            ConnectorTransport::Mcp {
                url: u,
                headers: default_headers,
            } => {
                url = Some(u.clone());
                headers.extend(default_headers.clone());
                if let Some(secret) = credential.map(str::trim).filter(|s| !s.is_empty()) {
                    let header_name = def
                        .auth
                        .header_name
                        .clone()
                        .unwrap_or_else(|| "Authorization".to_string());
                    let value = match &def.auth.header_prefix {
                        Some(prefix) if !secret.starts_with(prefix) => format!("{prefix}{secret}"),
                        _ => secret.to_string(),
                    };
                    headers.insert(header_name, value);
                }
                headers.extend(extra_headers);
            }
            ConnectorTransport::LocalMcp {
                command: cmd,
                args: default_args,
                env: default_env,
            } => {
                command = Some(cmd.clone());
                args = default_args.clone();
                env.extend(default_env.clone());
                if let Some(secret) = credential.map(str::trim).filter(|s| !s.is_empty()) {
                    if let Some(var) = &def.auth.env_var {
                        env.insert(var.clone(), secret.to_string());
                    }
                }
            }
            ConnectorTransport::Rest {
                base_url,
                operations: rest_ops,
                ..
            } => {
                url = Some(base_url.clone());
                operations = rest_ops.clone();
                if let Some(secret) = credential.map(str::trim).filter(|s| !s.is_empty()) {
                    let header_name = def
                        .auth
                        .header_name
                        .clone()
                        .unwrap_or_else(|| "Authorization".to_string());
                    let value = match &def.auth.header_prefix {
                        Some(prefix) if !secret.starts_with(prefix) => format!("{prefix}{secret}"),
                        _ => secret.to_string(),
                    };
                    headers.insert(header_name, value);
                }
                headers.extend(extra_headers);
            }
            ConnectorTransport::Wasm { module_ref } => {
                url = Some(module_ref.clone());
            }
        }

        Ok(ConnectorInstallSpec {
            connector_id: def.id.clone(),
            server_id,
            name: display_name,
            description: def.description.clone(),
            icon: def.icon.clone(),
            url,
            headers,
            command,
            args,
            env,
            operations,
            default_permissions: def.default_permissions.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_catalog_loads_and_has_unique_ids() {
        let catalog = ConnectorCatalog::builtin();
        assert!(
            catalog.connectors.len() >= 45,
            "expected rich built-in catalog, got {}",
            catalog.connectors.len()
        );
        let mut seen = std::collections::HashSet::new();
        for c in &catalog.connectors {
            assert!(!c.id.is_empty(), "connector id must not be empty");
            assert!(
                seen.insert(c.id.as_str()),
                "duplicate connector id: {}",
                c.id
            );
            assert!(!c.name.is_empty());
            assert!(
                !c.capabilities.is_empty(),
                "connector {} needs capabilities",
                c.id
            );
        }
        // Verify key requested connectors are present
        for required in [
            "google-gmail",
            "google-calendar",
            "google-drive",
            "google-sheets",
            "linear",
            "instabox",
            "github",
            "slack",
            "notion",
            "stripe",
            "sentry",
            "supabase",
            "cloudflare-bindings",
            "vercel",
            "figma",
            "posthog",
            "revenuecat",
            "expo",
        ] {
            assert!(
                catalog.get(required).is_some(),
                "missing required catalog connector: {required}"
            );
        }
    }

    #[test]
    fn natural_language_search_discovers_connectors() {
        let catalog = ConnectorCatalog::builtin();
        let email_hits = catalog.search("read unread emails inbox", None, None);
        assert_eq!(
            email_hits.first().map(|c| c.id.as_str()),
            Some("google-gmail")
        );

        let vm_hits = catalog.search("firecracker microvm sandbox linux", None, None);
        assert_eq!(vm_hits.first().map(|c| c.id.as_str()), Some("instabox"));

        let issue_hits = catalog.search("linear issues sprint", None, None);
        assert_eq!(issue_hits.first().map(|c| c.id.as_str()), Some("linear"));
    }

    #[test]
    fn capability_permissions_evaluate_correctly() {
        let mut perms = CapabilityPermissions::default();
        assert_eq!(
            perms.evaluate("list_messages", Some(true), Some(false)),
            PermissionPolicy::Allowed
        );
        assert_eq!(
            perms.evaluate("send_email", Some(false), Some(false)),
            PermissionPolicy::Approval
        );
        assert_eq!(
            perms.evaluate("delete_message", Some(false), Some(true)),
            PermissionPolicy::Disabled
        );
        // Heuristic fallback without hints
        assert_eq!(
            perms.evaluate("gmail__search_threads", None, None),
            PermissionPolicy::Allowed
        );
        assert_eq!(
            perms.evaluate("gmail__create_draft", None, None),
            PermissionPolicy::Approval
        );
        assert_eq!(
            perms.evaluate("gmail__trash_message", None, None),
            PermissionPolicy::Disabled
        );
        // Explicit override wins
        perms
            .overrides
            .insert("send_email".to_string(), PermissionPolicy::Allowed);
        assert_eq!(
            perms.evaluate("gmail__send_email", Some(false), Some(false)),
            PermissionPolicy::Allowed
        );
    }

    #[test]
    fn build_install_spec_for_instabox_and_named_account() {
        let catalog = ConnectorCatalog::builtin();
        let spec = catalog
            .build_install_spec(
                "instabox",
                Some("Work"),
                Some("ib_live_123"),
                BTreeMap::new(),
            )
            .expect("instabox install spec");
        assert_eq!(spec.server_id, "instabox--work");
        assert_eq!(spec.name, "InstaBox · Work");
        assert_eq!(spec.url.as_deref(), Some("https://api.instabox.sh/mcp"));
        assert_eq!(
            spec.headers.get("X-API-Key").map(String::as_str),
            Some("ib_live_123")
        );
    }
}
