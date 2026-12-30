//! Peer-to-peer multi-sync, content-addressed WASM artifact sync, tombstones,
//! deterministic LWW convergence, encrypted secret sync, placement policy, and peer proxy.

use super::*;
use crate::web::wasm_blobs::{self, WasmBlobInfo};
use beacongw_core::{
    FeatureType, InstallationSource, InstalledServer, ServerFeature, ServerFeatureRepository,
    WasmCapabilities,
};
use beacongw_gateway::mcp::portal::{Mode, Portal};
use beacongw_wasm::{WasmHookChain, WasmHookPlugin};
use chrono::{DateTime, Utc};
use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM},
    hkdf,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const KEY_IDENTITY: &str = "headless.peer.identity";
const KEY_PEERS: &str = "headless.peer.peers";
const KEY_PLACEMENT: &str = "headless.peer.placement";
const KEY_TOMBSTONES: &str = "headless.peer.tombstones";
const KEY_PORTAL_META: &str = "headless.peer.portal_meta";
const KEY_HOOKS: &str = "headless.peer.hooks";
const KEY_SETTINGS_STAMP: &str = "headless.peer.gateway_settings_stamp";
const KEY_PORTALS: &str = "headless.portals";
pub(super) const KEY_GATEWAY_SETTINGS: &str = "headless.gateway_settings";
const INVITE_TTL_SECS: i64 = 900; // 15 minutes
const TOMBSTONE_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000; // 30 days
const SYNC_PROTOCOL_VERSION: u32 = 2;
const PEER_SECRET_AAD: &[u8] = b"beacongw-peer-secrets-v1";
const HOOK_SECRET_AAD: &[u8] = b"beacongw-peer-hook-secrets-v1";

/// Deterministic Last-Write-Wins stamp with node_id tie-breaker so concurrent
/// mutations at the same millisecond always converge identically on all peers.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LwwStamp {
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub updated_by_node_id: String,
}

impl LwwStamp {
    pub fn now(node_id: &str) -> Self {
        Self {
            updated_at_ms: Utc::now().timestamp_millis(),
            updated_by_node_id: node_id.to_string(),
        }
    }

    pub fn is_newer_than(&self, other: &Self) -> bool {
        (self.updated_at_ms, self.updated_by_node_id.as_str())
            > (other.updated_at_ms, other.updated_by_node_id.as_str())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum TombstoneKind {
    Server,
    Portal,
    Hook,
}

impl TombstoneKind {
    fn prefix(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Portal => "portal",
            Self::Hook => "hook",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TombstoneEntry {
    pub kind: TombstoneKind,
    pub entity_id: String,
    pub deleted_at_ms: i64,
    #[serde(default)]
    pub deleted_by_node_id: String,
}

impl TombstoneEntry {
    pub fn key(&self) -> String {
        format!("{}:{}", self.kind.prefix(), self.entity_id)
    }

    pub fn stamp(&self) -> LwwStamp {
        LwwStamp {
            updated_at_ms: self.deleted_at_ms,
            updated_by_node_id: self.deleted_by_node_id.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeIdentity {
    pub node_id: String,
    pub node_name: String,
    pub advertise_url: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerRecord {
    pub node_id: String,
    pub name: String,
    pub url: String,
    pub shared_secret: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub sync_secrets: bool,
    pub last_sync_at: Option<i64>,
    #[serde(default = "default_paired")]
    pub last_status: String,
    #[serde(default)]
    pub last_latency_ms: Option<u64>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub remote_servers: Vec<String>,
    #[serde(default)]
    pub remote_tool_count: usize,
    #[serde(default)]
    pub remote_state_hash: Option<String>,
    #[serde(default)]
    pub in_sync: bool,
    #[serde(default)]
    pub clock_skew_ms: Option<i64>,
    #[serde(default)]
    pub consecutive_failures: u32,
    #[serde(default)]
    pub next_retry_at: Option<i64>,
    #[serde(default)]
    pub synced_blob_count: usize,
}

fn default_true() -> bool {
    true
}
fn default_paired() -> String {
    "paired".to_string()
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PlacementMode {
    #[default]
    Everywhere,
    Pinned,
    LocalOnly,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ServerPlacement {
    #[serde(default)]
    pub mode: PlacementMode,
    #[serde(default)]
    pub owner_node_id: Option<String>,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub updated_by_node_id: String,
}

impl ServerPlacement {
    fn stamp(&self) -> LwwStamp {
        LwwStamp {
            updated_at_ms: self.updated_at_ms,
            updated_by_node_id: self.updated_by_node_id.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GatewaySettings {
    #[serde(default)]
    pub unified_mode: Mode,
    #[serde(default)]
    pub unified_eager_tools: Vec<String>,
    #[serde(default)]
    pub idle_timeout_secs: Option<u64>,
    #[serde(default)]
    pub proxy: Option<String>,
    #[serde(default)]
    pub no_proxy: Option<String>,
}

/// Subset of GatewaySettings synced across peers (machine-local proxy settings stay local).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncGatewaySettings {
    #[serde(default)]
    pub unified_mode: Mode,
    #[serde(default)]
    pub unified_eager_tools: Vec<String>,
    #[serde(default)]
    pub idle_timeout_secs: Option<u64>,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub updated_by_node_id: String,
}

impl SyncGatewaySettings {
    fn stamp(&self) -> LwwStamp {
        LwwStamp {
            updated_at_ms: self.updated_at_ms,
            updated_by_node_id: self.updated_by_node_id.clone(),
        }
    }
}

/// Persisted dynamic WASM gateway hook (synced across peers with encrypted secrets).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedHook {
    pub name: String,
    pub wasm_sha256: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default)]
    pub capabilities: WasmCapabilities,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub updated_by_node_id: String,
}

impl PersistedHook {
    fn stamp(&self) -> LwwStamp {
        LwwStamp {
            updated_at_ms: self.updated_at_ms,
            updated_by_node_id: self.updated_by_node_id.clone(),
        }
    }
}

#[derive(Debug, Clone)]
struct PendingInvite {
    token: String,
    expires_at: i64,
}

static LATEST_STATIC_HOOKS: std::sync::RwLock<Option<Vec<WasmHookPlugin>>> =
    std::sync::RwLock::new(None);

/// Update the cached static TOML hooks when `gateway.toml` is hot-reloaded.
pub(crate) fn update_static_hooks(hooks: Vec<WasmHookPlugin>) {
    *LATEST_STATIC_HOOKS.write().expect("latest static hooks") = Some(hooks);
}

fn build_peer_http_client() -> reqwest::Client {
    beacongw_core::proxy::apply_proxy(
        reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none()),
    )
    .map_err(|e| anyhow::anyhow!(e))
    .and_then(|b| b.build().map_err(anyhow::Error::from))
    .unwrap_or_else(|e| {
        tracing::warn!(error = %e, "Failed to build peer HTTP client with proxy; falling back to default");
        reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::default())
    })
}

pub(super) struct PeerRuntime {
    invites: Mutex<Vec<PendingInvite>>,
    http: std::sync::RwLock<reqwest::Client>,
    sync_lock: tokio::sync::Mutex<()>,
    state_lock: tokio::sync::Mutex<()>,
    notify: Arc<tokio::sync::Notify>,
    static_hooks: std::sync::RwLock<Option<Vec<WasmHookPlugin>>>,
}

impl PeerRuntime {
    pub fn new() -> Self {
        Self {
            invites: Mutex::new(Vec::new()),
            http: std::sync::RwLock::new(build_peer_http_client()),
            sync_lock: tokio::sync::Mutex::new(()),
            state_lock: tokio::sync::Mutex::new(()),
            notify: Arc::new(tokio::sync::Notify::new()),
            static_hooks: std::sync::RwLock::new(None),
        }
    }

    pub fn http_client(&self) -> reqwest::Client {
        self.http.read().expect("peer http").clone()
    }

    pub fn rebuild_http_client(&self) {
        *self.http.write().expect("peer http") = build_peer_http_client();
    }

    #[allow(dead_code)]
    pub fn set_static_hooks(&self, hooks: Vec<WasmHookPlugin>) {
        *self.static_hooks.write().expect("static hooks") = Some(hooks);
    }

    pub fn notify_change(&self) {
        self.notify.notify_one();
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub(super) struct EncryptedSecrets {
    pub nonce_hex: String,
    pub ciphertext_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub(super) struct ServerSecretsPayload {
    #[serde(default)]
    pub input_values: HashMap<String, String>,
    #[serde(default)]
    pub env_overrides: HashMap<String, String>,
    #[serde(default)]
    pub extra_headers: HashMap<String, String>,
    #[serde(default)]
    pub wasm_host_headers: HashMap<String, HashMap<String, String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub(super) struct HookSecretsPayload {
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default)]
    pub host_headers: HashMap<String, HashMap<String, String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct SyncToolItem {
    pub feature_name: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub raw_json: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct SyncServerItem {
    pub server_id: String,
    pub server_name: Option<String>,
    pub cached_definition: Option<String>,
    pub args_append: Vec<String>,
    pub enabled: bool,
    pub updated_at_ms: i64,
    #[serde(default)]
    pub updated_by_node_id: String,
    #[serde(default)]
    pub encrypted_secrets: Option<EncryptedSecrets>,
    #[serde(default)]
    pub cached_tools: Vec<SyncToolItem>,
    #[serde(default)]
    pub wasm_sha256: Option<String>,
    #[serde(default)]
    pub wasm_size_bytes: Option<u64>,
}

impl SyncServerItem {
    fn stamp(&self, fallback_node_id: &str) -> LwwStamp {
        let node = if self.updated_by_node_id.is_empty() {
            fallback_node_id.to_string()
        } else {
            self.updated_by_node_id.clone()
        };
        LwwStamp {
            updated_at_ms: self.updated_at_ms,
            updated_by_node_id: node,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct SyncHookItem {
    pub name: String,
    pub wasm_sha256: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub capabilities: WasmCapabilities,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub updated_by_node_id: String,
    #[serde(default)]
    pub encrypted_secrets: Option<EncryptedSecrets>,
}

impl SyncHookItem {
    fn stamp(&self, fallback_node_id: &str) -> LwwStamp {
        let node = if self.updated_by_node_id.is_empty() {
            fallback_node_id.to_string()
        } else {
            self.updated_by_node_id.clone()
        };
        LwwStamp {
            updated_at_ms: self.updated_at_ms,
            updated_by_node_id: node,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct SyncBundle {
    #[serde(default = "default_protocol_version")]
    pub protocol_version: u32,
    pub node_id: String,
    pub node_name: String,
    pub url: String,
    pub timestamp_ms: i64,
    pub servers: Vec<SyncServerItem>,
    pub portals: BTreeMap<String, Portal>,
    #[serde(default)]
    pub portal_meta: BTreeMap<String, LwwStamp>,
    pub placement: BTreeMap<String, ServerPlacement>,
    #[serde(default)]
    pub tombstones: Vec<TombstoneEntry>,
    #[serde(default)]
    pub hooks: Vec<SyncHookItem>,
    #[serde(default)]
    pub gateway_settings: Option<SyncGatewaySettings>,
    #[serde(default)]
    pub wasm_blobs: Vec<WasmBlobInfo>,
    #[serde(default)]
    pub missing_blobs: Vec<String>,
    #[serde(default)]
    pub state_hash: String,
}

fn default_protocol_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PairRequest {
    pub invite_token: String,
    pub node_id: String,
    pub node_name: String,
    pub url: String,
    pub shared_secret: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PairResponse {
    pub node_id: String,
    pub node_name: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct InviteBlob {
    url: String,
    token: String,
    node_id: String,
    node_name: String,
    expires_at: i64,
}

fn random_hex(len: usize) -> Result<String> {
    let rng = SystemRandom::new();
    let mut buf = vec![0u8; len];
    rng.fill(&mut buf)
        .map_err(|_| anyhow::anyhow!("CSPRNG failed"))?;
    Ok(hex::encode(buf))
}

fn derive_sync_key(shared_secret_hex: &str, info: &[u8]) -> Result<LessSafeKey> {
    let secret = hex::decode(shared_secret_hex).context("invalid shared secret hex")?;
    let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, b"beacongw-peer-hkdf-salt-v1");
    let prk = salt.extract(&secret);
    let info_slice = [info];
    let okm = prk
        .expand(&info_slice, hkdf::HKDF_SHA256)
        .map_err(|_| anyhow::anyhow!("HKDF expand failed"))?;
    let mut key_bytes = [0u8; 32];
    okm.fill(&mut key_bytes)
        .map_err(|_| anyhow::anyhow!("HKDF fill failed"))?;
    let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes)
        .map_err(|_| anyhow::anyhow!("AES-256-GCM key init failed"))?;
    Ok(LessSafeKey::new(unbound))
}

fn encrypt_json<T: Serialize>(
    shared_secret_hex: &str,
    aad: &[u8],
    payload: &T,
) -> Result<EncryptedSecrets> {
    let key = derive_sync_key(shared_secret_hex, aad)?;
    let rng = SystemRandom::new();
    let mut nonce_bytes = [0u8; 12];
    rng.fill(&mut nonce_bytes)
        .map_err(|_| anyhow::anyhow!("nonce generation failed"))?;
    let mut data = serde_json::to_vec(payload)?;
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce_bytes),
        Aad::from(aad),
        &mut data,
    )
    .map_err(|_| anyhow::anyhow!("secret encryption failed"))?;
    Ok(EncryptedSecrets {
        nonce_hex: hex::encode(nonce_bytes),
        ciphertext_hex: hex::encode(data),
    })
}

fn decrypt_json<T: for<'de> Deserialize<'de>>(
    shared_secret_hex: &str,
    aad: &[u8],
    enc: &EncryptedSecrets,
) -> Result<T> {
    let key = derive_sync_key(shared_secret_hex, aad)?;
    let nonce_vec = hex::decode(&enc.nonce_hex).context("invalid nonce hex")?;
    ensure!(nonce_vec.len() == 12, "invalid nonce length");
    let mut nonce_bytes = [0u8; 12];
    nonce_bytes.copy_from_slice(&nonce_vec);
    let mut ct = hex::decode(&enc.ciphertext_hex).context("invalid ciphertext hex")?;
    let plain = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(aad),
            &mut ct,
        )
        .map_err(|_| anyhow::anyhow!("secret decryption failed"))?;
    Ok(serde_json::from_slice(plain)?)
}

fn encrypt_secrets(
    shared_secret_hex: &str,
    payload: &ServerSecretsPayload,
) -> Result<EncryptedSecrets> {
    encrypt_json(shared_secret_hex, PEER_SECRET_AAD, payload)
}

fn decrypt_secrets(
    shared_secret_hex: &str,
    enc: &EncryptedSecrets,
) -> Result<ServerSecretsPayload> {
    decrypt_json(shared_secret_hex, PEER_SECRET_AAD, enc)
}

fn encrypt_hook_secrets(
    shared_secret_hex: &str,
    payload: &HookSecretsPayload,
) -> Result<EncryptedSecrets> {
    encrypt_json(shared_secret_hex, HOOK_SECRET_AAD, payload)
}

fn decrypt_hook_secrets(
    shared_secret_hex: &str,
    enc: &EncryptedSecrets,
) -> Result<HookSecretsPayload> {
    decrypt_json(shared_secret_hex, HOOK_SECRET_AAD, enc)
}

fn encode_invite(blob: &InviteBlob) -> Result<String> {
    let json = serde_json::to_vec(blob)?;
    Ok(format!("beacon-pair://{}", hex::encode(json)))
}

fn decode_invite(raw: &str) -> Result<InviteBlob> {
    let trimmed = raw.trim();
    if let Some(hex_part) = trimmed.strip_prefix("beacon-pair://") {
        let bytes = hex::decode(hex_part).context("invalid invite hex")?;
        return serde_json::from_slice(&bytes).context("invalid invite payload");
    }
    serde_json::from_str(trimmed).context("invalid invite JSON")
}

fn default_hostname() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "beacongw-node".to_string())
}

pub(super) async fn load_or_create_identity(admin: &Admin) -> Result<NodeIdentity> {
    let settings = &admin.control.runtime.repositories.app_settings;
    if let Some(raw) = settings.get(KEY_IDENTITY).await? {
        if let Ok(id) = serde_json::from_str::<NodeIdentity>(&raw) {
            return Ok(id);
        }
    }
    let identity = NodeIdentity {
        node_id: Uuid::new_v4().to_string(),
        node_name: default_hostname(),
        advertise_url: admin.origin.clone(),
        created_at: Utc::now().timestamp(),
    };
    settings
        .set(KEY_IDENTITY, &serde_json::to_string(&identity)?)
        .await?;
    Ok(identity)
}

async fn load_peers(admin: &Admin) -> Result<Vec<PeerRecord>> {
    let settings = &admin.control.runtime.repositories.app_settings;
    match settings.get(KEY_PEERS).await? {
        Some(raw) => Ok(serde_json::from_str(&raw)?),
        None => Ok(Vec::new()),
    }
}

async fn save_peers(admin: &Admin, peers: &[PeerRecord]) -> Result<()> {
    admin
        .control
        .runtime
        .repositories
        .app_settings
        .set(KEY_PEERS, &serde_json::to_string(peers)?)
        .await?;
    let _ = sync_pinned_policy(admin).await;
    Ok(())
}

async fn load_placement(admin: &Admin) -> Result<BTreeMap<String, ServerPlacement>> {
    let settings = &admin.control.runtime.repositories.app_settings;
    match settings.get(KEY_PLACEMENT).await? {
        Some(raw) => Ok(serde_json::from_str(&raw)?),
        None => Ok(BTreeMap::new()),
    }
}

async fn save_placement(
    admin: &Admin,
    placement: &BTreeMap<String, ServerPlacement>,
) -> Result<()> {
    admin
        .control
        .runtime
        .repositories
        .app_settings
        .set(KEY_PLACEMENT, &serde_json::to_string(placement)?)
        .await?;
    let _ = sync_pinned_policy(admin).await;
    Ok(())
}

async fn load_tombstones(admin: &Admin) -> Result<BTreeMap<String, TombstoneEntry>> {
    let settings = &admin.control.runtime.repositories.app_settings;
    match settings.get(KEY_TOMBSTONES).await? {
        Some(raw) => Ok(serde_json::from_str(&raw)?),
        None => Ok(BTreeMap::new()),
    }
}

async fn save_tombstones(
    admin: &Admin,
    tombstones: &BTreeMap<String, TombstoneEntry>,
) -> Result<()> {
    admin
        .control
        .runtime
        .repositories
        .app_settings
        .set(KEY_TOMBSTONES, &serde_json::to_string(tombstones)?)
        .await?;
    Ok(())
}

async fn load_portal_meta(admin: &Admin) -> Result<BTreeMap<String, LwwStamp>> {
    let settings = &admin.control.runtime.repositories.app_settings;
    match settings.get(KEY_PORTAL_META).await? {
        Some(raw) => Ok(serde_json::from_str(&raw)?),
        None => Ok(BTreeMap::new()),
    }
}

async fn save_portal_meta(admin: &Admin, meta: &BTreeMap<String, LwwStamp>) -> Result<()> {
    admin
        .control
        .runtime
        .repositories
        .app_settings
        .set(KEY_PORTAL_META, &serde_json::to_string(meta)?)
        .await?;
    Ok(())
}

async fn load_hooks(admin: &Admin) -> Result<BTreeMap<String, PersistedHook>> {
    let settings = &admin.control.runtime.repositories.app_settings;
    match settings.get(KEY_HOOKS).await? {
        Some(raw) => Ok(serde_json::from_str(&raw)?),
        None => Ok(BTreeMap::new()),
    }
}

async fn save_hooks(admin: &Admin, hooks: &BTreeMap<String, PersistedHook>) -> Result<()> {
    admin
        .control
        .runtime
        .repositories
        .app_settings
        .set(KEY_HOOKS, &serde_json::to_string(hooks)?)
        .await?;
    Ok(())
}

async fn load_settings_stamp(admin: &Admin) -> Result<LwwStamp> {
    let settings = &admin.control.runtime.repositories.app_settings;
    match settings.get(KEY_SETTINGS_STAMP).await? {
        Some(raw) => Ok(serde_json::from_str(&raw)?),
        None => Ok(LwwStamp::default()),
    }
}

async fn save_settings_stamp(admin: &Admin, stamp: &LwwStamp) -> Result<()> {
    admin
        .control
        .runtime
        .repositories
        .app_settings
        .set(KEY_SETTINGS_STAMP, &serde_json::to_string(stamp)?)
        .await?;
    Ok(())
}

/// Record a deletion tombstone for an entity and trigger reactive peer sync.
pub(super) async fn record_tombstone(
    admin: &Admin,
    kind: TombstoneKind,
    entity_id: &str,
) -> Result<()> {
    let identity = load_or_create_identity(admin).await?;
    {
        let _state_guard = admin.peers.state_lock.lock().await;
        let mut tombstones = load_tombstones(admin).await?;
        let now_ms = Utc::now().timestamp_millis();
        tombstones.retain(|_, t| now_ms.saturating_sub(t.deleted_at_ms) <= TOMBSTONE_TTL_MS);
        let entry = TombstoneEntry {
            kind,
            entity_id: entity_id.to_string(),
            deleted_at_ms: now_ms,
            deleted_by_node_id: identity.node_id,
        };
        tombstones.insert(entry.key(), entry);
        save_tombstones(admin, &tombstones).await?;
    }
    admin.peers.notify_change();
    Ok(())
}

/// Clear any existing tombstone when an entity is explicitly recreated locally, and notify peers.
pub(super) async fn record_portal_upsert(admin: &Admin, portal_id: &str) -> Result<()> {
    let identity = load_or_create_identity(admin).await?;
    let stamp = LwwStamp::now(&identity.node_id);
    {
        let _state_guard = admin.peers.state_lock.lock().await;
        let mut meta = load_portal_meta(admin).await?;
        meta.insert(portal_id.to_string(), stamp);
        save_portal_meta(admin, &meta).await?;
        let mut tombstones = load_tombstones(admin).await?;
        if tombstones
            .remove(&format!("{}:{}", TombstoneKind::Portal.prefix(), portal_id))
            .is_some()
        {
            save_tombstones(admin, &tombstones).await?;
        }
    }
    admin.peers.notify_change();
    Ok(())
}

/// Clear any server tombstone when a server is re-installed locally, and notify peers.
pub(super) async fn notify_server_mutation(admin: &Admin, server_id: Option<&str>) {
    if let Some(id) = server_id {
        let _state_guard = admin.peers.state_lock.lock().await;
        if let Ok(mut tombstones) = load_tombstones(admin).await {
            if tombstones
                .remove(&format!("{}:{}", TombstoneKind::Server.prefix(), id))
                .is_some()
            {
                let _ = save_tombstones(admin, &tombstones).await;
            }
        }
    }
    admin.peers.notify_change();
}

/// Rebuild `GatewayPolicy::pinned_remote_servers` from persisted identity, peers, and placement.
pub(super) async fn sync_pinned_policy(admin: &Admin) -> Result<()> {
    let identity = load_or_create_identity(admin).await?;
    let peers = load_peers(admin).await?;
    let placement = load_placement(admin).await?;
    let mut pinned = BTreeMap::new();
    for (server_id, rule) in placement {
        if rule.mode != PlacementMode::Pinned {
            continue;
        }
        let Some(owner) = rule.owner_node_id.as_deref() else {
            continue;
        };
        if owner == identity.node_id {
            continue;
        }
        if let Some(peer) = peers.iter().find(|p| p.enabled && p.node_id == owner) {
            pinned.insert(
                server_id,
                beacongw_gateway::RemotePeerProxy {
                    peer_node_id: peer.node_id.clone(),
                    peer_url: peer.url.clone(),
                    local_node_id: identity.node_id.clone(),
                    shared_secret: peer.shared_secret.clone(),
                },
            );
        }
    }
    admin.policy.write().expect("policy").pinned_remote_servers = pinned;
    Ok(())
}

/// Compile and install all enabled persisted WASM hooks (preserving static TOML hooks).
pub(super) async fn reload_wasm_hooks(admin: &Admin) -> Result<usize> {
    let static_hooks = if let Some(latest) = LATEST_STATIC_HOOKS
        .read()
        .expect("latest static hooks")
        .clone()
    {
        *admin.peers.static_hooks.write().expect("static hooks") = Some(latest.clone());
        latest
    } else {
        let existing = admin
            .peers
            .static_hooks
            .read()
            .expect("static hooks")
            .clone();
        match existing {
            Some(hooks) => hooks,
            None => {
                let initial = admin
                    .policy
                    .read()
                    .expect("policy")
                    .wasm_hooks
                    .hooks()
                    .to_vec();
                *admin.peers.static_hooks.write().expect("static hooks") = Some(initial.clone());
                initial
            }
        }
    };

    let persisted = load_hooks(admin).await?;
    let data_dir = admin.control.runtime.data_dir.clone();
    let mut combined = static_hooks;
    let mut loaded_synced = 0usize;

    let enabled_hooks: Vec<PersistedHook> = persisted.into_values().filter(|h| h.enabled).collect();
    if !enabled_hooks.is_empty() {
        let engine = beacongw_gateway::pool::transport::shared_wasm_engine()
            .map_err(|e| anyhow::anyhow!("initializing shared WASM engine for hooks: {e}"))?;
        for hook in enabled_hooks {
            let Ok(path) = wasm_blobs::blob_path(&data_dir, &hook.wasm_sha256) else {
                continue;
            };
            if !path.is_file() {
                tracing::debug!(
                    hook = %hook.name,
                    sha256 = %hook.wasm_sha256,
                    "Skipping synced WASM hook until blob is downloaded"
                );
                continue;
            }
            let engine_clone = engine.clone();
            let sha_clone = hook.wasm_sha256.clone();
            let path_clone = path.clone();
            let loaded = tokio::task::spawn_blocking(move || {
                engine_clone.load_file(&path_clone, Some(&sha_clone))
            })
            .await
            .map_err(|e| anyhow::anyhow!("WASM hook compile task panicked: {e}"))?;

            let artifact = match loaded {
                Ok(a) => a,
                Err(e) => {
                    tracing::warn!(hook = %hook.name, error = %e, "Failed to load synced WASM hook");
                    continue;
                }
            };
            let beacongw_wasm::CompiledArtifact::Component { component, .. } = artifact else {
                tracing::warn!(hook = %hook.name, "Synced WASM hook is not a Component Model binary");
                continue;
            };
            match WasmHookPlugin::new(
                engine.clone(),
                &component,
                hook.name.clone(),
                hook.env.clone(),
                hook.capabilities.clone(),
            ) {
                Ok(plugin) => {
                    combined.push(plugin);
                    loaded_synced += 1;
                }
                Err(e) => {
                    tracing::warn!(hook = %hook.name, error = %e, "Failed to initialize synced WASM hook");
                }
            }
        }
    }

    admin.policy.write().expect("policy").wasm_hooks = Arc::new(WasmHookChain::new(combined));
    Ok(loaded_synced)
}

async fn default_space_id(admin: &Admin) -> Result<Uuid> {
    let space = admin
        .control
        .runtime
        .repositories
        .space
        .get_default()
        .await?
        .context("no default space")?;
    Ok(space.id)
}

fn compute_state_hash(
    servers: &[SyncServerItem],
    portals: &BTreeMap<String, Portal>,
    placement: &BTreeMap<String, ServerPlacement>,
    hooks: &[SyncHookItem],
    gateway_settings: Option<&SyncGatewaySettings>,
    tombstones: &[TombstoneEntry],
) -> String {
    #[derive(Serialize)]
    struct CanonicalServer<'a> {
        id: &'a str,
        name: Option<&'a str>,
        enabled: bool,
        wasm_sha256: Option<&'a str>,
        args_append: &'a [String],
    }
    #[derive(Serialize)]
    struct CanonicalPlacement<'a> {
        mode: &'a PlacementMode,
        owner_node_id: Option<&'a str>,
    }
    #[derive(Serialize)]
    struct CanonicalHook<'a> {
        name: &'a str,
        wasm_sha256: &'a str,
        enabled: bool,
    }
    #[derive(Serialize)]
    struct CanonicalGatewaySettings<'a> {
        unified_mode: &'a Mode,
        unified_eager_tools: &'a [String],
        idle_timeout_secs: Option<u64>,
    }
    #[derive(Serialize)]
    struct CanonicalState<'a> {
        servers: Vec<CanonicalServer<'a>>,
        portals: &'a BTreeMap<String, Portal>,
        placement: BTreeMap<&'a str, CanonicalPlacement<'a>>,
        hooks: Vec<CanonicalHook<'a>>,
        gateway_settings: Option<CanonicalGatewaySettings<'a>>,
        tombstones: Vec<String>,
    }

    let mut srv: Vec<CanonicalServer<'_>> = servers
        .iter()
        .map(|s| CanonicalServer {
            id: &s.server_id,
            name: s.server_name.as_deref(),
            enabled: s.enabled,
            wasm_sha256: s.wasm_sha256.as_deref(),
            args_append: &s.args_append,
        })
        .collect();
    srv.sort_by(|a, b| a.id.cmp(b.id));

    let pl: BTreeMap<&str, CanonicalPlacement<'_>> = placement
        .iter()
        .map(|(k, v)| {
            (
                k.as_str(),
                CanonicalPlacement {
                    mode: &v.mode,
                    owner_node_id: v.owner_node_id.as_deref(),
                },
            )
        })
        .collect();

    let mut hk: Vec<CanonicalHook<'_>> = hooks
        .iter()
        .map(|h| CanonicalHook {
            name: &h.name,
            wasm_sha256: &h.wasm_sha256,
            enabled: h.enabled,
        })
        .collect();
    hk.sort_by(|a, b| a.name.cmp(b.name));

    let mut tombs: Vec<String> = tombstones.iter().map(|t| t.key()).collect();
    tombs.sort();

    let gs = gateway_settings.map(|g| CanonicalGatewaySettings {
        unified_mode: &g.unified_mode,
        unified_eager_tools: &g.unified_eager_tools,
        idle_timeout_secs: g.idle_timeout_secs,
    });

    let canonical = CanonicalState {
        servers: srv,
        portals,
        placement: pl,
        hooks: hk,
        gateway_settings: gs,
        tombstones: tombs,
    };
    let bytes = serde_json::to_vec(&canonical).unwrap_or_default();
    wasm_blobs::sha256_hex(&bytes)
}

async fn build_sync_bundle(
    admin: &Admin,
    shared_secret: &str,
    include_secrets: bool,
    missing_blobs: Vec<String>,
) -> Result<SyncBundle> {
    let identity = load_or_create_identity(admin).await?;
    let placement = load_placement(admin).await?;
    let space_id = default_space_id(admin).await?;
    let space_str = space_id.to_string();
    let repos = &admin.control.runtime.repositories;
    let data_dir = admin.control.runtime.data_dir.clone();

    let installed = repos.installed_server.list_for_space(&space_str).await?;
    let all_features = repos.server_feature.list_for_space(&space_str).await?;
    let mut tools_by_server: HashMap<String, Vec<SyncToolItem>> = HashMap::new();
    for feat in all_features {
        if feat.feature_type == FeatureType::Tool && feat.is_available {
            tools_by_server
                .entry(feat.server_id.clone())
                .or_default()
                .push(SyncToolItem {
                    feature_name: feat.feature_name,
                    display_name: feat.display_name,
                    description: feat.description,
                    raw_json: feat.raw_json,
                });
        }
    }

    let mut blob_map: BTreeMap<String, u64> = BTreeMap::new();
    for b in wasm_blobs::list_blobs(&data_dir) {
        blob_map.insert(b.sha256, b.size_bytes);
    }

    let mut servers = Vec::new();
    for srv in installed {
        if matches!(
            placement.get(&srv.server_id).map(|p| p.mode),
            Some(PlacementMode::LocalOnly)
        ) {
            continue;
        }
        let (sanitized_def, wasm_host_headers, wasm_blob) =
            if let Some(ref raw_def) = srv.cached_definition {
                let prepared = wasm_blobs::prepare_definition_for_sync(&data_dir, raw_def);
                (
                    Some(prepared.definition_json),
                    prepared.host_headers,
                    prepared.blob,
                )
            } else {
                (None, HashMap::new(), None)
            };

        if let Some(ref b) = wasm_blob {
            blob_map.insert(b.sha256.clone(), b.size_bytes);
        }

        let has_secrets = !srv.input_values.is_empty()
            || !srv.env_overrides.is_empty()
            || !srv.extra_headers.is_empty()
            || !wasm_host_headers.is_empty();
        let encrypted_secrets = if include_secrets && has_secrets {
            Some(encrypt_secrets(
                shared_secret,
                &ServerSecretsPayload {
                    input_values: srv.input_values.clone(),
                    env_overrides: srv.env_overrides.clone(),
                    extra_headers: srv.extra_headers.clone(),
                    wasm_host_headers,
                },
            )?)
        } else {
            None
        };

        servers.push(SyncServerItem {
            server_id: srv.server_id.clone(),
            server_name: srv.server_name.clone(),
            cached_definition: sanitized_def,
            args_append: srv.args_append.clone(),
            enabled: srv.enabled,
            updated_at_ms: srv.updated_at.timestamp_millis(),
            updated_by_node_id: identity.node_id.clone(),
            encrypted_secrets,
            cached_tools: tools_by_server.remove(&srv.server_id).unwrap_or_default(),
            wasm_sha256: wasm_blob.as_ref().map(|b| b.sha256.clone()),
            wasm_size_bytes: wasm_blob.as_ref().map(|b| b.size_bytes),
        });
    }

    // Build synced hooks (stripping host_headers into encrypted_secrets)
    let persisted_hooks = load_hooks(admin).await?;
    let mut hooks = Vec::new();
    for hook in persisted_hooks.into_values() {
        let mut clean_caps = hook.capabilities.clone();
        let host_headers = std::mem::take(&mut clean_caps.host_headers);
        let has_secrets = !hook.env.is_empty() || !host_headers.is_empty();
        let encrypted_secrets = if include_secrets && has_secrets {
            Some(encrypt_hook_secrets(
                shared_secret,
                &HookSecretsPayload {
                    env: hook.env.clone(),
                    host_headers,
                },
            )?)
        } else {
            None
        };
        if let Ok(path) = wasm_blobs::blob_path(&data_dir, &hook.wasm_sha256) {
            if let Ok(meta) = std::fs::metadata(&path) {
                blob_map.insert(hook.wasm_sha256.clone(), meta.len());
            }
        }
        hooks.push(SyncHookItem {
            name: hook.name,
            wasm_sha256: hook.wasm_sha256,
            enabled: hook.enabled,
            capabilities: clean_caps,
            updated_at_ms: hook.updated_at_ms,
            updated_by_node_id: if hook.updated_by_node_id.is_empty() {
                identity.node_id.clone()
            } else {
                hook.updated_by_node_id
            },
            encrypted_secrets,
        });
    }

    let portals = admin.policy.read().expect("policy").portals.clone();
    let portal_meta = load_portal_meta(admin).await?;

    let persisted_settings = repos
        .app_settings
        .get(KEY_GATEWAY_SETTINGS)
        .await?
        .and_then(|s| serde_json::from_str::<GatewaySettings>(&s).ok())
        .unwrap_or_default();
    let settings_stamp = load_settings_stamp(admin).await?;
    let gateway_settings = if settings_stamp.updated_at_ms > 0 {
        Some(SyncGatewaySettings {
            unified_mode: persisted_settings.unified_mode,
            unified_eager_tools: persisted_settings.unified_eager_tools,
            idle_timeout_secs: persisted_settings.idle_timeout_secs,
            updated_at_ms: settings_stamp.updated_at_ms,
            updated_by_node_id: settings_stamp.updated_by_node_id,
        })
    } else {
        None
    };

    let now_ms = Utc::now().timestamp_millis();
    let tombstones: Vec<TombstoneEntry> = load_tombstones(admin)
        .await?
        .into_values()
        .filter(|t| now_ms.saturating_sub(t.deleted_at_ms) <= TOMBSTONE_TTL_MS)
        .collect();

    let wasm_blobs: Vec<WasmBlobInfo> = blob_map
        .into_iter()
        .map(|(sha256, size_bytes)| WasmBlobInfo { sha256, size_bytes })
        .collect();

    let state_hash = compute_state_hash(
        &servers,
        &portals,
        &placement,
        &hooks,
        gateway_settings.as_ref(),
        &tombstones,
    );

    Ok(SyncBundle {
        protocol_version: SYNC_PROTOCOL_VERSION,
        node_id: identity.node_id,
        node_name: identity.node_name,
        url: identity.advertise_url,
        timestamp_ms: now_ms,
        servers,
        portals,
        portal_meta,
        placement,
        tombstones,
        hooks,
        gateway_settings,
        wasm_blobs,
        missing_blobs,
        state_hash,
    })
}

struct SyncApplyOutcome {
    merged_servers: usize,
    merged_tools: usize,
    deleted_servers: usize,
    merged_portals: usize,
    merged_hooks: usize,
    settings_updated: bool,
    missing_blobs: Vec<String>,
    changed_server_ids: Vec<String>,
}

async fn apply_sync_bundle(
    admin: &Admin,
    peer_secret: &str,
    accept_secrets: bool,
    bundle: &SyncBundle,
) -> Result<SyncApplyOutcome> {
    let _sync_guard = admin.peers.sync_lock.lock().await;
    let _state_guard = admin.peers.state_lock.lock().await;
    let space_id = default_space_id(admin).await?;
    let space_str = space_id.to_string();
    let repos = &admin.control.runtime.repositories;
    let data_dir = admin.control.runtime.data_dir.clone();
    let now_ms = Utc::now().timestamp_millis();

    // 1. Merge tombstones (LWW) and prune expired entries (>30 days)
    let mut tombstones = load_tombstones(admin).await?;
    let mut tombstones_changed = false;
    tombstones.retain(|_, t| now_ms.saturating_sub(t.deleted_at_ms) <= TOMBSTONE_TTL_MS);
    for incoming in &bundle.tombstones {
        if now_ms.saturating_sub(incoming.deleted_at_ms) > TOMBSTONE_TTL_MS {
            continue;
        }
        let key = incoming.key();
        let should_take = match tombstones.get(&key) {
            None => true,
            Some(existing) => incoming.stamp().is_newer_than(&existing.stamp()),
        };
        if should_take {
            tombstones.insert(key, incoming.clone());
            tombstones_changed = true;
        }
    }

    // 2. Merge placement policies (deterministic LWW per server_id)
    let mut placement = load_placement(admin).await?;
    let mut placement_changed = false;
    for (srv_id, incoming) in &bundle.placement {
        let should_take = match placement.get(srv_id) {
            None => true,
            Some(existing) => incoming.stamp().is_newer_than(&existing.stamp()),
        };
        if should_take {
            placement.insert(srv_id.clone(), incoming.clone());
            placement_changed = true;
        }
    }
    if placement_changed {
        save_placement(admin, &placement).await?;
    }

    // 3. Apply server tombstones (skip LocalOnly)
    let mut deleted_servers = 0usize;
    let mut changed_server_ids = Vec::new();
    for tomb in tombstones.values() {
        if tomb.kind != TombstoneKind::Server {
            continue;
        }
        if matches!(
            placement.get(&tomb.entity_id).map(|p| p.mode),
            Some(PlacementMode::LocalOnly)
        ) {
            continue;
        }
        if let Some(existing) = repos
            .installed_server
            .get_by_server_id(&space_str, &tomb.entity_id)
            .await?
        {
            let existing_stamp = LwwStamp {
                updated_at_ms: existing.updated_at.timestamp_millis(),
                updated_by_node_id: String::new(),
            };
            if tomb.stamp().is_newer_than(&existing_stamp) {
                repos.installed_server.uninstall(&existing.id).await?;
                let _ = repos
                    .server_feature
                    .delete_for_server(&space_str, &tomb.entity_id)
                    .await;
                let key = beacongw_gateway::ServerKey::new(space_id, tomb.entity_id.clone());
                admin
                    .control
                    .pool_service
                    .remove_instance(space_id, &tomb.entity_id);
                admin.control.server_manager.set_disconnected(&key).await;
                deleted_servers += 1;
                changed_server_ids.push(tomb.entity_id.clone());
            }
        }
    }

    // 4. Merge servers + cached tool schemas + WASM definitions
    let mut merged_servers = 0usize;
    let mut merged_tools = 0usize;
    let mut missing_blob_set: BTreeSet<String> = BTreeSet::new();

    for item in &bundle.servers {
        if matches!(
            placement.get(&item.server_id).map(|p| p.mode),
            Some(PlacementMode::LocalOnly)
        ) {
            continue;
        }
        let item_stamp = item.stamp(&bundle.node_id);
        let tomb_key = format!("{}:{}", TombstoneKind::Server.prefix(), item.server_id);
        if let Some(tomb) = tombstones.get(&tomb_key) {
            if !item_stamp.is_newer_than(&tomb.stamp()) {
                continue;
            }
            // Item is strictly newer than tombstone -> resurrect
            tombstones.remove(&tomb_key);
            tombstones_changed = true;
        }

        let secrets = match (&item.encrypted_secrets, accept_secrets) {
            (Some(enc), true) => decrypt_secrets(peer_secret, enc).ok(),
            _ => None,
        };

        let (materialized_def, needed_sha) = if let Some(ref raw_def) = item.cached_definition {
            wasm_blobs::materialize_definition_from_sync(
                &data_dir,
                raw_def,
                secrets.as_ref().map(|s| s.wasm_host_headers.clone()),
            )
        } else {
            (String::new(), None)
        };
        let effective_sha = needed_sha.or_else(|| {
            item.wasm_sha256
                .as_deref()
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| wasm_blobs::is_valid_sha256(s))
        });
        if let Some(ref sha) = effective_sha {
            if !wasm_blobs::has_blob(&data_dir, sha) {
                missing_blob_set.insert(sha.clone());
            }
        }

        let cached_def_opt = if item.cached_definition.is_some() {
            Some(materialized_def)
        } else {
            None
        };

        let incoming_ts =
            DateTime::from_timestamp_millis(item.updated_at_ms).unwrap_or_else(Utc::now);
        match repos
            .installed_server
            .get_by_server_id(&space_str, &item.server_id)
            .await?
        {
            None => {
                let mut srv = InstalledServer {
                    id: Uuid::new_v4(),
                    space_id: space_str.clone(),
                    server_id: item.server_id.clone(),
                    server_name: item.server_name.clone(),
                    cached_definition: cached_def_opt,
                    input_values: HashMap::new(),
                    credential_profile_id: None,
                    enabled: item.enabled,
                    env_overrides: HashMap::new(),
                    args_append: item.args_append.clone(),
                    extra_headers: HashMap::new(),
                    oauth_connected: false,
                    source: InstallationSource::default(),
                    created_at: incoming_ts,
                    updated_at: incoming_ts,
                };
                if let Some(sec) = secrets {
                    srv.input_values = sec.input_values;
                    srv.env_overrides = sec.env_overrides;
                    srv.extra_headers = sec.extra_headers;
                }
                repos.installed_server.install(&srv).await?;
                merged_servers += 1;
                changed_server_ids.push(item.server_id.clone());
            }
            Some(mut existing) => {
                let existing_stamp = LwwStamp {
                    updated_at_ms: existing.updated_at.timestamp_millis(),
                    updated_by_node_id: String::new(),
                };
                if item_stamp.is_newer_than(&existing_stamp) {
                    existing.server_name = item.server_name.clone();
                    existing.cached_definition = cached_def_opt;
                    existing.args_append = item.args_append.clone();
                    existing.enabled = item.enabled;
                    existing.updated_at = incoming_ts;
                    if let Some(sec) = secrets {
                        existing.input_values = sec.input_values;
                        existing.env_overrides = sec.env_overrides;
                        existing.extra_headers = sec.extra_headers;
                    }
                    repos.installed_server.update(&existing).await?;
                    merged_servers += 1;
                    changed_server_ids.push(item.server_id.clone());
                }
            }
        }

        // Cache tool metadata from peer so lazy discovery works with zero upstream spawn
        if !item.cached_tools.is_empty() {
            let now = Utc::now();
            let features: Vec<ServerFeature> = item
                .cached_tools
                .iter()
                .map(|t| ServerFeature {
                    id: Uuid::new_v4(),
                    space_id: space_str.clone(),
                    server_id: item.server_id.clone(),
                    server_alias: None,
                    feature_type: FeatureType::Tool,
                    feature_name: t.feature_name.clone(),
                    display_name: t.display_name.clone(),
                    description: t.description.clone(),
                    raw_json: t.raw_json.clone(),
                    discovered_at: now,
                    last_seen_at: now,
                    is_available: true,
                })
                .collect();
            merged_tools += features.len();
            let _ = repos.server_feature.upsert_many(&features).await;
        }
    }

    // Evict stale pool instances for modified servers so next call picks up new config/WASM
    for srv_id in &changed_server_ids {
        admin.control.pool_service.remove_instance(space_id, srv_id);
    }

    // 5. Merge portals with LWW stamps + tombstones
    let mut merged_portals = 0usize;
    {
        let _lock = admin.lock.lock().await;
        let (mut portals, mut bindings) = {
            let guard = admin.policy.read().expect("policy");
            (guard.portals.clone(), guard.bindings.clone())
        };
        let mut portal_meta = load_portal_meta(admin).await?;
        let mut portals_changed = false;

        // Apply portal tombstones
        for tomb in tombstones.values() {
            if tomb.kind != TombstoneKind::Portal {
                continue;
            }
            let existing_stamp = portal_meta
                .get(&tomb.entity_id)
                .cloned()
                .unwrap_or_default();
            if portals.contains_key(&tomb.entity_id) && tomb.stamp().is_newer_than(&existing_stamp)
            {
                portals.remove(&tomb.entity_id);
                portal_meta.remove(&tomb.entity_id);
                bindings.retain(|_, v| v != &tomb.entity_id);
                portals_changed = true;
            }
        }

        // Apply incoming portals
        for (pid, portal) in &bundle.portals {
            if portal.validate().is_err() {
                continue;
            }
            let incoming_stamp = bundle.portal_meta.get(pid).cloned().unwrap_or(LwwStamp {
                updated_at_ms: bundle.timestamp_ms,
                updated_by_node_id: bundle.node_id.clone(),
            });
            let tomb_key = format!("{}:{}", TombstoneKind::Portal.prefix(), pid);
            if let Some(tomb) = tombstones.get(&tomb_key) {
                if !incoming_stamp.is_newer_than(&tomb.stamp()) {
                    continue;
                }
                tombstones.remove(&tomb_key);
                tombstones_changed = true;
            }
            let should_take = match (portals.get(pid), portal_meta.get(pid)) {
                (None, _) => true,
                (Some(_), None) => true,
                (Some(_), Some(existing_stamp)) => incoming_stamp.is_newer_than(existing_stamp),
            };
            if should_take {
                portals.insert(pid.clone(), portal.clone());
                portal_meta.insert(pid.clone(), incoming_stamp);
                portals_changed = true;
                merged_portals += 1;
            }
        }

        if portals_changed {
            repos
                .app_settings
                .set(KEY_PORTALS, &serde_json::to_string(&(&portals, &bindings))?)
                .await?;
            save_portal_meta(admin, &portal_meta).await?;
            let mut guard = admin.policy.write().expect("policy");
            guard.portals = portals;
            guard.bindings = bindings;
        }
    }

    // 6. Merge synced WASM gateway hooks + tombstones
    let mut merged_hooks = 0usize;
    let mut hooks_changed = false;
    {
        let mut hooks = load_hooks(admin).await?;

        // Apply hook tombstones
        for tomb in tombstones.values() {
            if tomb.kind != TombstoneKind::Hook {
                continue;
            }
            if let Some(existing) = hooks.get(&tomb.entity_id) {
                if tomb.stamp().is_newer_than(&existing.stamp()) {
                    hooks.remove(&tomb.entity_id);
                    hooks_changed = true;
                }
            }
        }

        // Apply incoming hooks
        for item in &bundle.hooks {
            if !wasm_blobs::is_valid_sha256(&item.wasm_sha256) {
                continue;
            }
            let item_stamp = item.stamp(&bundle.node_id);
            let tomb_key = format!("{}:{}", TombstoneKind::Hook.prefix(), item.name);
            if let Some(tomb) = tombstones.get(&tomb_key) {
                if !item_stamp.is_newer_than(&tomb.stamp()) {
                    continue;
                }
                tombstones.remove(&tomb_key);
                tombstones_changed = true;
            }
            let should_take = match hooks.get(&item.name) {
                None => true,
                Some(existing) => item_stamp.is_newer_than(&existing.stamp()),
            };
            if should_take {
                let mut caps = item.capabilities.clone();
                let mut env = HashMap::new();
                if accept_secrets {
                    if let Some(ref enc) = item.encrypted_secrets {
                        if let Ok(sec) = decrypt_hook_secrets(peer_secret, enc) {
                            env = sec.env;
                            caps.host_headers = sec.host_headers;
                        }
                    }
                }
                if !wasm_blobs::has_blob(&data_dir, &item.wasm_sha256) {
                    missing_blob_set.insert(item.wasm_sha256.clone());
                }
                hooks.insert(
                    item.name.clone(),
                    PersistedHook {
                        name: item.name.clone(),
                        wasm_sha256: item.wasm_sha256.clone(),
                        enabled: item.enabled,
                        env,
                        capabilities: caps,
                        updated_at_ms: item_stamp.updated_at_ms,
                        updated_by_node_id: item_stamp.updated_by_node_id,
                    },
                );
                hooks_changed = true;
                merged_hooks += 1;
            }
        }

        if hooks_changed {
            save_hooks(admin, &hooks).await?;
        }
    }

    // 7. Merge synced GatewaySettings (preserving machine-local proxy/no_proxy)
    let mut settings_updated = false;
    if let Some(ref incoming) = bundle.gateway_settings {
        let local_stamp = load_settings_stamp(admin).await?;
        if incoming.stamp().is_newer_than(&local_stamp) {
            let mut settings = repos
                .app_settings
                .get(KEY_GATEWAY_SETTINGS)
                .await?
                .and_then(|s| serde_json::from_str::<GatewaySettings>(&s).ok())
                .unwrap_or_default();
            settings.unified_mode = incoming.unified_mode;
            settings.unified_eager_tools = incoming.unified_eager_tools.clone();
            settings.idle_timeout_secs = incoming.idle_timeout_secs;
            repos
                .app_settings
                .set(KEY_GATEWAY_SETTINGS, &serde_json::to_string(&settings)?)
                .await?;
            save_settings_stamp(admin, &incoming.stamp()).await?;
            let mut policy = admin.policy.write().expect("policy");
            policy.unified_mode = settings.unified_mode;
            policy.unified_eager_tools = settings.unified_eager_tools;
            policy.idle_timeout_secs = settings.idle_timeout_secs;
            settings_updated = true;
        }
    }

    if tombstones_changed {
        save_tombstones(admin, &tombstones).await?;
    }

    if hooks_changed {
        let _ = reload_wasm_hooks(admin).await;
    }

    Ok(SyncApplyOutcome {
        merged_servers,
        merged_tools,
        deleted_servers,
        merged_portals,
        merged_hooks,
        settings_updated,
        missing_blobs: missing_blob_set.into_iter().collect(),
        changed_server_ids,
    })
}

async fn authenticate_peer(admin: &Admin, headers: &HeaderMap) -> Option<PeerRecord> {
    let node_id = headers.get("x-beacon-node-id")?.to_str().ok()?.trim();
    let token = headers
        .get("authorization")?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")?;
    let peers = load_peers(admin).await.ok()?;
    peers.into_iter().find(|p| {
        p.enabled
            && p.node_id == node_id
            && bool::from(p.shared_secret.as_bytes().ct_eq(token.as_bytes()))
    })
}

/// Public peer-to-peer pairing endpoint: redeems a single-use invite token.
pub(super) async fn peer_pair(
    State(admin): State<Arc<Admin>>,
    Json(req): Json<PairRequest>,
) -> Response {
    let now = Utc::now().timestamp();
    let valid_token = {
        let mut invites = admin.peers.invites.lock().expect("invites");
        invites.retain(|i| i.expires_at > now);
        if let Some(pos) = invites
            .iter()
            .position(|i| bool::from(i.token.as_bytes().ct_eq(req.invite_token.as_bytes())))
        {
            invites.remove(pos);
            true
        } else {
            false
        }
    };
    if !valid_token {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "invalid or expired pairing invite token"})),
        )
            .into_response();
    }
    if req.node_id.trim().is_empty()
        || req.shared_secret.len() < 32
        || valid_admin_origin(req.url.trim_end_matches('/')).is_err()
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid peer pairing request"})),
        )
            .into_response();
    }
    let identity = match load_or_create_identity(&admin).await {
        Ok(id) => id,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": e.to_string()})),
            )
                .into_response();
        }
    };
    let _state_guard = admin.peers.state_lock.lock().await;
    let mut peers = load_peers(&admin).await.unwrap_or_default();
    if let Some(existing) = peers.iter().find(|p| p.node_id == req.node_id) {
        let same_secret = bool::from(
            existing
                .shared_secret
                .as_bytes()
                .ct_eq(req.shared_secret.as_bytes()),
        );
        if !same_secret {
            return (
                StatusCode::CONFLICT,
                Json(json!({"error": "peer node_id already paired with a different secret"})),
            )
                .into_response();
        }
    }
    peers.retain(|p| p.node_id != req.node_id);
    peers.push(PeerRecord {
        node_id: req.node_id,
        name: req.node_name,
        url: req.url.trim_end_matches('/').to_string(),
        shared_secret: req.shared_secret,
        enabled: true,
        sync_secrets: true,
        last_sync_at: None,
        last_status: "paired".to_string(),
        last_latency_ms: None,
        last_error: None,
        remote_servers: Vec::new(),
        remote_tool_count: 0,
        remote_state_hash: None,
        in_sync: false,
        clock_skew_ms: None,
        consecutive_failures: 0,
        next_retry_at: None,
        synced_blob_count: 0,
    });
    if let Err(e) = save_peers(&admin, &peers).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": e.to_string()})),
        )
            .into_response();
    }
    admin.peers.notify_change();
    Json(PairResponse {
        node_id: identity.node_id,
        node_name: identity.node_name,
        url: identity.advertise_url,
    })
    .into_response()
}

/// Authenticated peer-to-peer bidirectional sync endpoint.
pub(super) async fn peer_sync(
    State(admin): State<Arc<Admin>>,
    headers: HeaderMap,
    Json(incoming): Json<SyncBundle>,
) -> Response {
    let Some(peer) = authenticate_peer(&admin, &headers).await else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let outcome =
        match apply_sync_bundle(&admin, &peer.shared_secret, peer.sync_secrets, &incoming).await {
            Ok(o) => o,
            Err(e) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({"error": e.to_string()})),
                )
                    .into_response();
            }
        };
    let remote_servers: Vec<String> = incoming
        .servers
        .iter()
        .map(|s| s.server_id.clone())
        .collect();
    let remote_tool_count: usize = incoming.servers.iter().map(|s| s.cached_tools.len()).sum();
    let now_ms = Utc::now().timestamp_millis();
    let skew_ms = incoming.timestamp_ms.saturating_sub(now_ms);

    let bundle = match build_sync_bundle(
        &admin,
        &peer.shared_secret,
        peer.sync_secrets,
        outcome.missing_blobs,
    )
    .await
    {
        Ok(b) => b,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": e.to_string()})),
            )
                .into_response();
        }
    };

    {
        let _state_guard = admin.peers.state_lock.lock().await;
        if let Ok(mut peers) = load_peers(&admin).await {
            if let Some(p) = peers.iter_mut().find(|p| p.node_id == peer.node_id) {
                p.name = incoming.node_name.clone();
                p.last_sync_at = Some(Utc::now().timestamp());
                p.last_status = "online".to_string();
                p.last_error = None;
                p.remote_servers = remote_servers;
                p.remote_tool_count = remote_tool_count;
                p.remote_state_hash = if incoming.state_hash.is_empty() {
                    None
                } else {
                    Some(incoming.state_hash.clone())
                };
                p.in_sync =
                    !incoming.state_hash.is_empty() && incoming.state_hash == bundle.state_hash;
                p.clock_skew_ms = Some(skew_ms);
                p.consecutive_failures = 0;
                p.next_retry_at = None;
                p.synced_blob_count = incoming.wasm_blobs.len();
                let _ = save_peers(&admin, &peers).await;
            }
        }
    }

    Json(bundle).into_response()
}

/// Authenticated peer-to-peer WASM blob download endpoint (`GET /peer/v1/blobs/{sha256}`).
pub(super) async fn peer_blob_get(
    State(admin): State<Arc<Admin>>,
    headers: HeaderMap,
    Path(sha256): Path<String>,
) -> Response {
    if authenticate_peer(&admin, &headers).await.is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let normalized = sha256.trim().to_ascii_lowercase();
    if !wasm_blobs::is_valid_sha256(&normalized) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid sha256 digest"})),
        )
            .into_response();
    }
    match wasm_blobs::read_blob(&admin.control.runtime.data_dir, &normalized) {
        Ok(bytes) => ([(header::CONTENT_TYPE, "application/wasm")], bytes).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Authenticated peer-to-peer WASM blob upload endpoint (`POST /peer/v1/blobs/{sha256}`).
/// Allows peers behind asymmetric NATs to push missing `.wasm` artifacts directly.
pub(super) async fn peer_blob_put(
    State(admin): State<Arc<Admin>>,
    headers: HeaderMap,
    Path(sha256): Path<String>,
    body: axum::body::Bytes,
) -> Response {
    if authenticate_peer(&admin, &headers).await.is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let normalized = sha256.trim().to_ascii_lowercase();
    if let Err(e) =
        wasm_blobs::write_blob_verified(&admin.control.runtime.data_dir, &normalized, &body)
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": e.to_string()})),
        )
            .into_response();
    }
    // Reload hooks in case a synced hook was waiting for this blob
    let _ = reload_wasm_hooks(&admin).await;
    Json(json!({"ok": true, "sha256": normalized, "size_bytes": body.len()})).into_response()
}

fn is_server_pinned_to_self(
    placement: &BTreeMap<String, ServerPlacement>,
    local_node_id: &str,
    server_id: &str,
) -> bool {
    placement.get(server_id).is_some_and(|rule| {
        rule.mode == PlacementMode::Pinned && rule.owner_node_id.as_deref() == Some(local_node_id)
    })
}

/// Authenticated peer-to-peer tool call proxy for pinned servers.
pub(super) async fn peer_proxy_call(
    State(admin): State<Arc<Admin>>,
    Path(server_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if authenticate_peer(&admin, &headers).await.is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let (Ok(identity), Ok(placement)) = (
        load_or_create_identity(&admin).await,
        load_placement(&admin).await,
    ) else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "failed to load node identity or placement"})),
        )
            .into_response();
    };
    if !is_server_pinned_to_self(&placement, &identity.node_id, &server_id) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error": "server is not pinned to this node"})),
        )
            .into_response();
    }
    let Some(tool_name) = body["tool"].as_str() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "missing tool field"})),
        )
            .into_response();
    };
    let args = body.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let Ok(space_id) = default_space_id(&admin).await else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "no default space"})),
        )
            .into_response();
    };
    if let Err(e) = admin.control.startup.wake(space_id, &server_id).await {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({"ok": false, "error": e.to_string()})),
        )
            .into_response();
    }
    let routing = beacongw_gateway::pool::RoutingService::new(
        admin.control.feature_service.clone(),
        admin.control.pool_service.clone(),
        admin.control.runtime.server_log_manager.clone(),
    );
    match routing
        .call_tool_direct(space_id, &server_id, tool_name, args)
        .await
    {
        Ok(result) => Json(json!({
            "ok": true,
            "is_error": result.is_error,
            "content": result.content,
        }))
        .into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({"ok": false, "error": e.to_string()})),
        )
            .into_response(),
    }
}

async fn pull_blob_from_peer(
    admin: &Admin,
    identity: &NodeIdentity,
    peer: &PeerRecord,
    sha256: &str,
) -> Result<usize> {
    let endpoint = format!("{}/peer/v1/blobs/{sha256}", peer.url.trim_end_matches('/'));
    let resp = admin
        .peers
        .http_client()
        .get(&endpoint)
        .header("X-Beacon-Node-Id", &identity.node_id)
        .header("Authorization", format!("Bearer {}", peer.shared_secret))
        .send()
        .await
        .with_context(|| format!("fetching wasm blob {sha256} from {}", peer.name))?;
    ensure!(
        resp.status().is_success(),
        "peer {} returned HTTP {} for wasm blob {sha256}",
        peer.name,
        resp.status()
    );
    let bytes = resp.bytes().await?;
    wasm_blobs::write_blob_verified(&admin.control.runtime.data_dir, sha256, &bytes)?;
    Ok(bytes.len())
}

async fn push_blob_to_peer(
    admin: &Admin,
    identity: &NodeIdentity,
    peer: &PeerRecord,
    sha256: &str,
) -> Result<usize> {
    let bytes = wasm_blobs::read_blob(&admin.control.runtime.data_dir, sha256)?;
    let len = bytes.len();
    let endpoint = format!("{}/peer/v1/blobs/{sha256}", peer.url.trim_end_matches('/'));
    let resp = admin
        .peers
        .http_client()
        .post(&endpoint)
        .header("X-Beacon-Node-Id", &identity.node_id)
        .header("Authorization", format!("Bearer {}", peer.shared_secret))
        .header(header::CONTENT_TYPE, "application/wasm")
        .body(bytes)
        .send()
        .await
        .with_context(|| format!("pushing wasm blob {sha256} to {}", peer.name))?;
    ensure!(
        resp.status().is_success(),
        "peer {} rejected wasm blob {sha256} with HTTP {}",
        peer.name,
        resp.status()
    );
    Ok(len)
}

fn backoff_secs(failures: u32) -> i64 {
    let shift = failures.min(5);
    (15i64 << shift).min(300)
}

pub(super) async fn sync_single_peer(admin: &Admin, node_id: &str) -> Result<Value> {
    let identity = load_or_create_identity(admin).await?;
    let peers = load_peers(admin).await?;
    let peer = peers
        .iter()
        .find(|p| p.node_id == node_id)
        .cloned()
        .context("unknown peer")?;

    let bundle =
        build_sync_bundle(admin, &peer.shared_secret, peer.sync_secrets, Vec::new()).await?;
    let started = Instant::now();
    let endpoint = format!("{}/peer/v1/sync", peer.url.trim_end_matches('/'));
    let resp = admin
        .peers
        .http_client()
        .post(&endpoint)
        .header("X-Beacon-Node-Id", &identity.node_id)
        .header("Authorization", format!("Bearer {}", peer.shared_secret))
        .json(&bundle)
        .send()
        .await;
    let latency = started.elapsed().as_millis() as u64;

    match resp {
        Ok(r) if r.status().is_success() => {
            let remote: SyncBundle = r.json().await.context("invalid peer sync response")?;
            let now_ms = Utc::now().timestamp_millis();
            let skew_ms = remote
                .timestamp_ms
                .saturating_sub(now_ms)
                .saturating_add((latency / 2) as i64);

            // Push any WASM blobs the remote peer told us it is missing
            let mut pushed_blobs = 0usize;
            for missing_sha in &remote.missing_blobs {
                if wasm_blobs::has_blob(&admin.control.runtime.data_dir, missing_sha) {
                    match push_blob_to_peer(admin, &identity, &peer, missing_sha).await {
                        Ok(_) => pushed_blobs += 1,
                        Err(e) => tracing::warn!(
                            peer = %peer.name,
                            sha256 = %missing_sha,
                            error = %e,
                            "Failed to push missing WASM blob to peer"
                        ),
                    }
                }
            }

            let outcome =
                apply_sync_bundle(admin, &peer.shared_secret, peer.sync_secrets, &remote).await?;

            // Pull any WASM blobs we are missing from the remote peer
            let mut pulled_blobs = 0usize;
            for missing_sha in &outcome.missing_blobs {
                match pull_blob_from_peer(admin, &identity, &peer, missing_sha).await {
                    Ok(_) => pulled_blobs += 1,
                    Err(e) => tracing::warn!(
                        peer = %peer.name,
                        sha256 = %missing_sha,
                        error = %e,
                        "Failed to pull missing WASM blob from peer"
                    ),
                }
            }
            if pulled_blobs > 0 {
                let _ = reload_wasm_hooks(admin).await;
                if let Ok(space_id) = default_space_id(admin).await {
                    for srv_id in &outcome.changed_server_ids {
                        admin.control.pool_service.remove_instance(space_id, srv_id);
                    }
                }
            }

            // Recompute local state hash after applying remote bundle to check convergence
            let post_bundle =
                build_sync_bundle(admin, &peer.shared_secret, peer.sync_secrets, Vec::new())
                    .await?;
            let in_sync =
                !remote.state_hash.is_empty() && post_bundle.state_hash == remote.state_hash;

            let remote_servers: Vec<String> =
                remote.servers.iter().map(|s| s.server_id.clone()).collect();
            let remote_tool_count: usize =
                remote.servers.iter().map(|s| s.cached_tools.len()).sum();

            {
                let _state_guard = admin.peers.state_lock.lock().await;
                let mut peers = load_peers(admin).await?;
                if let Some(p) = peers.iter_mut().find(|p| p.node_id == node_id) {
                    p.name = remote.node_name.clone();
                    p.last_sync_at = Some(Utc::now().timestamp());
                    p.last_status = "online".to_string();
                    p.last_latency_ms = Some(latency);
                    p.last_error = None;
                    p.remote_servers = remote_servers;
                    p.remote_tool_count = remote_tool_count;
                    p.remote_state_hash = if remote.state_hash.is_empty() {
                        None
                    } else {
                        Some(remote.state_hash.clone())
                    };
                    p.in_sync = in_sync;
                    p.clock_skew_ms = Some(skew_ms);
                    p.consecutive_failures = 0;
                    p.next_retry_at = None;
                    p.synced_blob_count = remote.wasm_blobs.len();
                }
                save_peers(admin, &peers).await?;
            }
            Ok(json!({
                "node_id": node_id,
                "status": "online",
                "latency_ms": latency,
                "in_sync": in_sync,
                "clock_skew_ms": skew_ms,
                "merged_servers": outcome.merged_servers,
                "deleted_servers": outcome.deleted_servers,
                "merged_tools": outcome.merged_tools,
                "merged_portals": outcome.merged_portals,
                "merged_hooks": outcome.merged_hooks,
                "settings_updated": outcome.settings_updated,
                "pulled_blobs": pulled_blobs,
                "pushed_blobs": pushed_blobs,
            }))
        }
        Ok(r) => {
            let err = format!("HTTP {}", r.status());
            {
                let _state_guard = admin.peers.state_lock.lock().await;
                let mut peers = load_peers(admin).await?;
                if let Some(p) = peers.iter_mut().find(|p| p.node_id == node_id) {
                    p.last_status = "error".to_string();
                    p.last_latency_ms = Some(latency);
                    p.last_error = Some(err.clone());
                    p.in_sync = false;
                    p.consecutive_failures = p.consecutive_failures.saturating_add(1);
                    p.next_retry_at =
                        Some(Utc::now().timestamp() + backoff_secs(p.consecutive_failures));
                }
                save_peers(admin, &peers).await?;
            }
            anyhow::bail!("Peer sync failed: {err}")
        }
        Err(e) => {
            let err = e.to_string();
            {
                let _state_guard = admin.peers.state_lock.lock().await;
                let mut peers = load_peers(admin).await?;
                if let Some(p) = peers.iter_mut().find(|p| p.node_id == node_id) {
                    p.last_status = "offline".to_string();
                    p.last_latency_ms = None;
                    p.last_error = Some(err.clone());
                    p.in_sync = false;
                    p.consecutive_failures = p.consecutive_failures.saturating_add(1);
                    p.next_retry_at =
                        Some(Utc::now().timestamp() + backoff_secs(p.consecutive_failures));
                }
                save_peers(admin, &peers).await?;
            }
            anyhow::bail!("Peer unreachable: {err}")
        }
    }
}

/// Garbage-collect WASM blobs not referenced by any installed server or persisted hook.
async fn gc_unreferenced_wasm_blobs(admin: &Admin) {
    let mut referenced = HashSet::new();
    if let Ok(space_id) = default_space_id(admin).await {
        if let Ok(installed) = admin
            .control
            .runtime
            .repositories
            .installed_server
            .list_for_space(&space_id.to_string())
            .await
        {
            for srv in installed {
                if let Some(raw_def) = srv.cached_definition.as_deref() {
                    if let Ok(def) =
                        serde_json::from_str::<beacongw_core::ServerDefinition>(raw_def)
                    {
                        if let beacongw_core::TransportConfig::Wasm {
                            sha256: Some(s), ..
                        } = def.transport
                        {
                            referenced.insert(s.trim().to_ascii_lowercase());
                        }
                    }
                }
            }
        }
    }
    if let Ok(hooks) = load_hooks(admin).await {
        for hook in hooks.values() {
            referenced.insert(hook.wasm_sha256.trim().to_ascii_lowercase());
        }
    }
    let removed = wasm_blobs::gc_unreferenced_blobs(&admin.control.runtime.data_dir, &referenced);
    if removed > 0 {
        tracing::info!(removed, "Garbage-collected unreferenced WASM blobs");
    }
}

/// Spawn reactive + periodic anti-entropy peer sync loop.
///
/// - Reacts to local mutations (`admin.peers.notify_change()`) with a 1.5s debounce window.
/// - Runs periodic anti-entropy every 15s with per-peer exponential backoff on failures.
pub(super) fn spawn_sync_loop(admin: Arc<Admin>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(15));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        interval.tick().await; // skip immediate tick on startup
        loop {
            let reactive = tokio::select! {
                _ = interval.tick() => false,
                _ = admin.peers.notify.notified() => {
                    // Debounce rapid bursts of local mutations into a single mesh sync wave
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                    true
                }
            };
            if !reactive {
                gc_unreferenced_wasm_blobs(&admin).await;
            }
            let Ok(peers) = load_peers(&admin).await else {
                continue;
            };
            let now = Utc::now().timestamp();
            for peer in peers.into_iter().filter(|p| p.enabled) {
                if !reactive {
                    if let Some(next_retry) = peer.next_retry_at {
                        if now < next_retry {
                            continue;
                        }
                    }
                }
                if let Err(err) = sync_single_peer(&admin, &peer.node_id).await {
                    tracing::debug!(peer = %peer.name, error = %err, "Peer sync failed");
                }
            }
        }
    });
}

fn redact_peer(p: &PeerRecord) -> Value {
    json!({
        "node_id": p.node_id,
        "name": p.name,
        "url": p.url,
        "enabled": p.enabled,
        "sync_secrets": p.sync_secrets,
        "last_sync_at": p.last_sync_at,
        "last_status": p.last_status,
        "last_latency_ms": p.last_latency_ms,
        "last_error": p.last_error,
        "remote_servers": p.remote_servers,
        "remote_tool_count": p.remote_tool_count,
        "remote_state_hash": p.remote_state_hash,
        "in_sync": p.in_sync,
        "clock_skew_ms": p.clock_skew_ms,
        "consecutive_failures": p.consecutive_failures,
        "synced_blob_count": p.synced_blob_count,
    })
}

fn redact_hook(h: &PersistedHook, data_dir: &std::path::Path) -> Value {
    let mut caps = h.capabilities.clone();
    let host_header_hosts: Vec<String> = caps.host_headers.keys().cloned().collect();
    caps.host_headers.clear();
    json!({
        "name": h.name,
        "wasm_sha256": h.wasm_sha256,
        "enabled": h.enabled,
        "blob_present": wasm_blobs::has_blob(data_dir, &h.wasm_sha256),
        "env_keys": h.env.keys().cloned().collect::<Vec<_>>(),
        "host_header_hosts": host_header_hosts,
        "capabilities": caps,
        "updated_at_ms": h.updated_at_ms,
        "updated_by_node_id": h.updated_by_node_id,
    })
}

pub(super) async fn manage_action(admin: &Admin, action: &str, p: &Value) -> Result<Value> {
    match action {
        "peers" => {
            let identity = load_or_create_identity(admin).await?;
            let peers: Vec<Value> = load_peers(admin).await?.iter().map(redact_peer).collect();
            let placement = load_placement(admin).await?;
            let persisted_settings = admin
                .control
                .runtime
                .repositories
                .app_settings
                .get(KEY_GATEWAY_SETTINGS)
                .await?
                .and_then(|s| serde_json::from_str::<GatewaySettings>(&s).ok())
                .unwrap_or_default();
            let gateway_settings = {
                let policy = admin.policy.read().expect("policy");
                let proxy_redacted = persisted_settings
                    .proxy
                    .as_deref()
                    .map(beacongw_core::proxy::redact_proxy_url);
                json!({
                    "unified_mode": policy.unified_mode,
                    "unified_eager_tools": policy.unified_eager_tools,
                    "idle_timeout_secs": policy.idle_timeout_secs,
                    "lazy_start": policy.lazy_start,
                    "proxy": proxy_redacted,
                    "no_proxy": persisted_settings.no_proxy,
                })
            };
            let space_id = default_space_id(admin).await?;
            let local_servers: Vec<Value> = admin
                .control
                .runtime
                .repositories
                .installed_server
                .list_for_space(&space_id.to_string())
                .await?
                .into_iter()
                .map(|s| {
                    let is_wasm = s
                        .cached_definition
                        .as_deref()
                        .and_then(|d| {
                            serde_json::from_str::<beacongw_core::ServerDefinition>(d).ok()
                        })
                        .is_some_and(|d| {
                            matches!(d.transport, beacongw_core::TransportConfig::Wasm { .. })
                        });
                    json!({
                        "server_id": s.server_id,
                        "server_name": s.server_name.unwrap_or_else(|| s.server_id.clone()),
                        "enabled": s.enabled,
                        "is_wasm": is_wasm,
                        "placement": placement.get(&s.server_id).cloned().unwrap_or_default(),
                    })
                })
                .collect();
            let data_dir = &admin.control.runtime.data_dir;
            let blobs = wasm_blobs::list_blobs(data_dir);
            let hooks: Vec<Value> = load_hooks(admin)
                .await?
                .values()
                .map(|h| redact_hook(h, data_dir))
                .collect();
            let tombstones_count = load_tombstones(admin).await?.len();
            let local_state_hash = build_sync_bundle(admin, "", false, Vec::new())
                .await
                .map(|b| b.state_hash)
                .unwrap_or_default();
            Ok(json!({
                "identity": identity,
                "peers": peers,
                "placement": placement,
                "local_servers": local_servers,
                "gateway_settings": gateway_settings,
                "wasm_blobs": blobs,
                "hooks": hooks,
                "tombstones_count": tombstones_count,
                "local_state_hash": local_state_hash,
                "protocol_version": SYNC_PROTOCOL_VERSION,
            }))
        }
        "peer-identity" => {
            let mut identity = load_or_create_identity(admin).await?;
            if let Some(name) = p["node_name"].as_str() {
                let trimmed = name.trim();
                ensure!(
                    !trimmed.is_empty() && trimmed.len() <= 64,
                    "invalid node name"
                );
                identity.node_name = trimmed.to_string();
            }
            if let Some(url) = p["advertise_url"].as_str() {
                let trimmed = url.trim().trim_end_matches('/');
                valid_admin_origin(trimmed)?;
                identity.advertise_url = trimmed.to_string();
            }
            admin
                .control
                .runtime
                .repositories
                .app_settings
                .set(KEY_IDENTITY, &serde_json::to_string(&identity)?)
                .await?;
            admin.peers.notify_change();
            Ok(json!({"identity": identity}))
        }
        "peer-invite" => {
            let identity = load_or_create_identity(admin).await?;
            let token = random_hex(32)?;
            let expires_at = Utc::now().timestamp() + INVITE_TTL_SECS;
            {
                let mut invites = admin.peers.invites.lock().expect("invites");
                invites.retain(|i| i.expires_at > Utc::now().timestamp());
                invites.push(PendingInvite {
                    token: token.clone(),
                    expires_at,
                });
            }
            let blob = InviteBlob {
                url: identity.advertise_url.clone(),
                token: token.clone(),
                node_id: identity.node_id.clone(),
                node_name: identity.node_name.clone(),
                expires_at,
            };
            let invite_code = encode_invite(&blob)?;
            Ok(json!({
                "invite_code": invite_code,
                "token": token,
                "url": identity.advertise_url,
                "node_id": identity.node_id,
                "node_name": identity.node_name,
                "expires_at": expires_at,
            }))
        }
        "peer-pair" => {
            let identity = load_or_create_identity(admin).await?;
            let (target_url, invite_token) = if let Some(code) = p["invite_code"].as_str() {
                let blob = decode_invite(code)?;
                ensure!(
                    blob.node_id != identity.node_id,
                    "Cannot pair a node with itself"
                );
                (blob.url, blob.token)
            } else {
                let url = p["url"].as_str().context("missing url or invite_code")?;
                let tok = p["invite_token"].as_str().context("missing invite_token")?;
                (url.to_string(), tok.to_string())
            };
            let target_url = target_url.trim().trim_end_matches('/').to_string();
            valid_admin_origin(&target_url)?;
            let shared_secret = random_hex(32)?;
            let req = PairRequest {
                invite_token,
                node_id: identity.node_id.clone(),
                node_name: identity.node_name.clone(),
                url: identity.advertise_url.clone(),
                shared_secret: shared_secret.clone(),
            };
            let resp = admin
                .peers
                .http_client()
                .post(format!("{target_url}/peer/v1/pair"))
                .json(&req)
                .send()
                .await
                .context("could not reach peer for pairing")?;
            if !resp.status().is_success() {
                let msg = resp.text().await.unwrap_or_default();
                anyhow::bail!("Peer rejected pairing: {msg}");
            }
            let remote: PairResponse = resp.json().await.context("invalid peer pair response")?;
            ensure!(
                remote.node_id != identity.node_id,
                "Cannot pair a node with itself"
            );
            {
                let _state_guard = admin.peers.state_lock.lock().await;
                let mut peers = load_peers(admin).await?;
                peers.retain(|existing| existing.node_id != remote.node_id);
                peers.push(PeerRecord {
                    node_id: remote.node_id.clone(),
                    name: remote.node_name.clone(),
                    url: target_url,
                    shared_secret,
                    enabled: true,
                    sync_secrets: p["sync_secrets"].as_bool().unwrap_or(true),
                    last_sync_at: None,
                    last_status: "paired".to_string(),
                    last_latency_ms: None,
                    last_error: None,
                    remote_servers: Vec::new(),
                    remote_tool_count: 0,
                    remote_state_hash: None,
                    in_sync: false,
                    clock_skew_ms: None,
                    consecutive_failures: 0,
                    next_retry_at: None,
                    synced_blob_count: 0,
                });
                save_peers(admin, &peers).await?;
            }
            let sync_result = sync_single_peer(admin, &remote.node_id).await.ok();
            Ok(json!({
                "paired": {
                    "node_id": remote.node_id,
                    "name": remote.node_name,
                },
                "initial_sync": sync_result,
            }))
        }
        "peer-sync" => {
            if let Some(node_id) = p["node_id"].as_str().filter(|s| !s.is_empty()) {
                return sync_single_peer(admin, node_id).await;
            }
            let peers = load_peers(admin).await?;
            let mut results = Vec::new();
            for peer in peers.into_iter().filter(|x| x.enabled) {
                match sync_single_peer(admin, &peer.node_id).await {
                    Ok(v) => results.push(v),
                    Err(e) => results.push(json!({
                        "node_id": peer.node_id,
                        "status": "error",
                        "error": e.to_string(),
                    })),
                }
            }
            Ok(json!({"results": results}))
        }
        "peer-toggle" => {
            let node_id = p["node_id"].as_str().context("missing node_id")?;
            let _state_guard = admin.peers.state_lock.lock().await;
            let mut peers = load_peers(admin).await?;
            let peer = peers
                .iter_mut()
                .find(|x| x.node_id == node_id)
                .context("unknown peer")?;
            if let Some(enabled) = p["enabled"].as_bool() {
                peer.enabled = enabled;
            }
            if let Some(sync_secrets) = p["sync_secrets"].as_bool() {
                peer.sync_secrets = sync_secrets;
            }
            let out = redact_peer(peer);
            save_peers(admin, &peers).await?;
            Ok(json!({"peer": out}))
        }
        "peer-remove" => {
            let node_id = p["node_id"].as_str().context("missing node_id")?;
            let _state_guard = admin.peers.state_lock.lock().await;
            let mut peers = load_peers(admin).await?;
            peers.retain(|x| x.node_id != node_id);
            save_peers(admin, &peers).await?;
            Ok(json!({"removed": node_id}))
        }
        "peer-placement" => {
            let identity = load_or_create_identity(admin).await?;
            let server_id = p["server_id"].as_str().context("missing server_id")?;
            let mode: PlacementMode = serde_json::from_value(p["mode"].clone())?;
            let owner_node_id = p["owner_node_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let placement = {
                let _state_guard = admin.peers.state_lock.lock().await;
                let mut placement = load_placement(admin).await?;
                placement.insert(
                    server_id.to_string(),
                    ServerPlacement {
                        mode,
                        owner_node_id,
                        updated_at_ms: Utc::now().timestamp_millis(),
                        updated_by_node_id: identity.node_id,
                    },
                );
                save_placement(admin, &placement).await?;
                placement
            };
            admin.peers.notify_change();
            Ok(json!({"placement": placement}))
        }
        "peer-hooks" => {
            let data_dir = &admin.control.runtime.data_dir;
            let hooks: Vec<Value> = load_hooks(admin)
                .await?
                .values()
                .map(|h| redact_hook(h, data_dir))
                .collect();
            let blobs = wasm_blobs::list_blobs(data_dir);
            Ok(json!({"hooks": hooks, "wasm_blobs": blobs}))
        }
        "peer-hook-upsert" => {
            let identity = load_or_create_identity(admin).await?;
            let name = p["name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 64)
                .context("invalid hook name")?
                .to_string();
            let data_dir = admin.control.runtime.data_dir.clone();
            let wasm_sha256 =
                if let Some(path_str) = p["wasm_path"].as_str().filter(|s| !s.trim().is_empty()) {
                    let expected = p["sha256"].as_str();
                    let (digest, _, _) =
                        wasm_blobs::ingest_file(&data_dir, &PathBuf::from(path_str), expected)?;
                    digest
                } else if let Some(sha) = p["wasm_sha256"].as_str() {
                    let norm = sha.trim().to_ascii_lowercase();
                    ensure!(
                        wasm_blobs::is_valid_sha256(&norm),
                        "invalid wasm_sha256 digest"
                    );
                    ensure!(
                        wasm_blobs::has_blob(&data_dir, &norm),
                        "wasm blob {norm} is not present in local store"
                    );
                    norm
                } else {
                    anyhow::bail!("provide wasm_path or wasm_sha256");
                };
            let enabled = p["enabled"].as_bool().unwrap_or(true);
            let env: HashMap<String, String> = p
                .get("env")
                .cloned()
                .map(serde_json::from_value)
                .transpose()?
                .unwrap_or_default();
            let capabilities: WasmCapabilities = p
                .get("capabilities")
                .cloned()
                .map(serde_json::from_value)
                .transpose()?
                .unwrap_or_default();
            let hook = PersistedHook {
                name: name.clone(),
                wasm_sha256,
                enabled,
                env,
                capabilities,
                updated_at_ms: Utc::now().timestamp_millis(),
                updated_by_node_id: identity.node_id,
            };
            {
                let _state_guard = admin.peers.state_lock.lock().await;
                let mut hooks = load_hooks(admin).await?;
                hooks.insert(name.clone(), hook.clone());
                save_hooks(admin, &hooks).await?;
                let mut tombstones = load_tombstones(admin).await?;
                if tombstones
                    .remove(&format!("{}:{}", TombstoneKind::Hook.prefix(), name))
                    .is_some()
                {
                    save_tombstones(admin, &tombstones).await?;
                }
            }
            let loaded = reload_wasm_hooks(admin).await?;
            admin.peers.notify_change();
            Ok(json!({
                "hook": redact_hook(&hook, &data_dir),
                "loaded_synced_hooks": loaded,
            }))
        }
        "peer-hook-remove" => {
            let name = p["name"].as_str().context("missing hook name")?;
            {
                let _state_guard = admin.peers.state_lock.lock().await;
                let mut hooks = load_hooks(admin).await?;
                hooks.remove(name);
                save_hooks(admin, &hooks).await?;
            }
            record_tombstone(admin, TombstoneKind::Hook, name).await?;
            let loaded = reload_wasm_hooks(admin).await?;
            Ok(json!({"removed": name, "loaded_synced_hooks": loaded}))
        }
        "gateway-settings" => {
            let identity = load_or_create_identity(admin).await?;
            let existing: GatewaySettings = admin
                .control
                .runtime
                .repositories
                .app_settings
                .get(KEY_GATEWAY_SETTINGS)
                .await?
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            let mut settings = existing.clone();
            let mut synced_field_changed = false;
            if let Some(v) = p.get("unified_mode") {
                settings.unified_mode = serde_json::from_value(v.clone())?;
                synced_field_changed = true;
            }
            if let Some(v) = p.get("unified_eager_tools") {
                settings.unified_eager_tools = serde_json::from_value(v.clone())?;
                synced_field_changed = true;
            }
            if let Some(v) = p.get("idle_timeout_secs") {
                settings.idle_timeout_secs = serde_json::from_value(v.clone())?;
                synced_field_changed = true;
            }
            if let Some(v) = p.get("proxy") {
                let raw: Option<String> = serde_json::from_value(v.clone())?;
                let cleaned = raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                let existing_redacted = existing
                    .proxy
                    .as_deref()
                    .map(beacongw_core::proxy::redact_proxy_url);
                if cleaned.is_some() && cleaned == existing_redacted {
                    settings.proxy = existing.proxy.clone();
                } else {
                    settings.proxy = cleaned;
                }
            }
            if let Some(v) = p.get("no_proxy") {
                let raw: Option<String> = serde_json::from_value(v.clone())?;
                settings.no_proxy = raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            }
            // Validate proxy settings before persisting
            if settings.proxy.is_some() || settings.no_proxy.is_some() {
                let _ = beacongw_core::proxy::apply_proxy_for_account(
                    reqwest::Client::builder(),
                    settings.proxy.as_deref(),
                    settings.no_proxy.as_deref(),
                )
                .map_err(|e| anyhow::anyhow!("Invalid proxy configuration: {e}"))?;
            }
            admin
                .control
                .runtime
                .repositories
                .app_settings
                .set(KEY_GATEWAY_SETTINGS, &serde_json::to_string(&settings)?)
                .await?;
            if synced_field_changed {
                save_settings_stamp(admin, &LwwStamp::now(&identity.node_id)).await?;
                admin.peers.notify_change();
            }
            beacongw_core::proxy::set_runtime_overrides(
                settings.proxy.clone(),
                settings.no_proxy.clone(),
            );
            admin.peers.rebuild_http_client();
            let mut policy = admin.policy.write().expect("policy");
            policy.unified_mode = settings.unified_mode;
            policy.unified_eager_tools = settings.unified_eager_tools.clone();
            policy.idle_timeout_secs = settings.idle_timeout_secs;
            let mut safe_settings = settings.clone();
            safe_settings.proxy = safe_settings
                .proxy
                .as_deref()
                .map(beacongw_core::proxy::redact_proxy_url);
            Ok(json!({"gateway_settings": safe_settings}))
        }
        _ => anyhow::bail!("Unknown peer action: {action}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_secrets_roundtrip_and_wrong_key_fails() {
        let secret = random_hex(32).unwrap();
        let other = random_hex(32).unwrap();
        let mut payload = ServerSecretsPayload::default();
        payload
            .env_overrides
            .insert("API_KEY".into(), "super-secret-value".into());
        payload
            .extra_headers
            .insert("Authorization".into(), "Bearer tok".into());
        let mut host_hdr = HashMap::new();
        host_hdr.insert("X-Token".into(), "wasm-secret".into());
        payload
            .wasm_host_headers
            .insert("api.example.com".into(), host_hdr);

        let enc = encrypt_secrets(&secret, &payload).unwrap();
        let dec = decrypt_secrets(&secret, &enc).unwrap();
        assert_eq!(
            dec.env_overrides.get("API_KEY").unwrap(),
            "super-secret-value"
        );
        assert_eq!(
            dec.extra_headers.get("Authorization").unwrap(),
            "Bearer tok"
        );
        assert_eq!(
            dec.wasm_host_headers["api.example.com"]["X-Token"],
            "wasm-secret"
        );
        assert!(decrypt_secrets(&other, &enc).is_err());
    }

    #[test]
    fn encrypted_hook_secrets_roundtrip_and_domain_separation() {
        let secret = random_hex(32).unwrap();
        let mut payload = HookSecretsPayload::default();
        payload.env.insert("REDACT_SALT".into(), "salt123".into());
        let enc = encrypt_hook_secrets(&secret, &payload).unwrap();
        let dec = decrypt_hook_secrets(&secret, &enc).unwrap();
        assert_eq!(dec.env["REDACT_SALT"], "salt123");
        // Cross-AAD decryption must fail
        assert!(decrypt_secrets(&secret, &enc).is_err());
    }

    #[test]
    fn invite_blob_encode_decode_roundtrip() {
        let blob = InviteBlob {
            url: "https://mac.tailnet.ts.net:45820".into(),
            token: "abc123".into(),
            node_id: "node-1".into(),
            node_name: "Mac Studio".into(),
            expires_at: 9999999999,
        };
        let encoded = encode_invite(&blob).unwrap();
        assert!(encoded.starts_with("beacon-pair://"));
        let decoded = decode_invite(&encoded).unwrap();
        assert_eq!(decoded.url, blob.url);
        assert_eq!(decoded.token, blob.token);
        assert_eq!(decoded.node_id, blob.node_id);
    }

    #[test]
    fn lww_stamp_breaks_same_ms_ties_deterministically() {
        let a = LwwStamp {
            updated_at_ms: 1_700_000_000_000,
            updated_by_node_id: "node-a".into(),
        };
        let b = LwwStamp {
            updated_at_ms: 1_700_000_000_000,
            updated_by_node_id: "node-b".into(),
        };
        assert!(b.is_newer_than(&a));
        assert!(!a.is_newer_than(&b));
        assert!(!a.is_newer_than(&a));
    }

    #[test]
    fn state_hash_is_order_independent_and_deterministic() {
        let s1 = SyncServerItem {
            server_id: "alpha".into(),
            server_name: Some("Alpha".into()),
            cached_definition: None,
            args_append: vec![],
            enabled: true,
            updated_at_ms: 100,
            updated_by_node_id: "n1".into(),
            encrypted_secrets: None,
            cached_tools: vec![],
            wasm_sha256: Some("a".repeat(64)),
            wasm_size_bytes: Some(128),
        };
        let s2 = SyncServerItem {
            server_id: "beta".into(),
            server_name: Some("Beta".into()),
            cached_definition: None,
            args_append: vec![],
            enabled: true,
            updated_at_ms: 200,
            updated_by_node_id: "n1".into(),
            encrypted_secrets: None,
            cached_tools: vec![],
            wasm_sha256: None,
            wasm_size_bytes: None,
        };
        let h1 = compute_state_hash(
            &[s1.clone(), s2.clone()],
            &BTreeMap::new(),
            &BTreeMap::new(),
            &[],
            None,
            &[],
        );
        let h2 = compute_state_hash(
            &[s2, s1],
            &BTreeMap::new(),
            &BTreeMap::new(),
            &[],
            None,
            &[],
        );
        assert_eq!(h1, h2);
        assert!(wasm_blobs::is_valid_sha256(&h1));
    }

    #[test]
    fn backoff_increases_and_caps_at_300s() {
        assert_eq!(backoff_secs(1), 30);
        assert_eq!(backoff_secs(2), 60);
        assert_eq!(backoff_secs(3), 120);
        assert_eq!(backoff_secs(4), 240);
        assert_eq!(backoff_secs(5), 300);
        assert_eq!(backoff_secs(99), 300);
    }

    #[test]
    fn is_server_pinned_to_self_enforces_pinned_owner() {
        let mut placement = BTreeMap::new();
        placement.insert(
            "local-srv".to_string(),
            ServerPlacement {
                mode: PlacementMode::LocalOnly,
                owner_node_id: Some("self-node".to_string()),
                updated_at_ms: 1,
                updated_by_node_id: "self-node".to_string(),
            },
        );
        placement.insert(
            "everywhere-srv".to_string(),
            ServerPlacement {
                mode: PlacementMode::Everywhere,
                owner_node_id: Some("self-node".to_string()),
                updated_at_ms: 1,
                updated_by_node_id: "self-node".to_string(),
            },
        );
        placement.insert(
            "other-pinned".to_string(),
            ServerPlacement {
                mode: PlacementMode::Pinned,
                owner_node_id: Some("other-node".to_string()),
                updated_at_ms: 1,
                updated_by_node_id: "other-node".to_string(),
            },
        );
        placement.insert(
            "self-pinned".to_string(),
            ServerPlacement {
                mode: PlacementMode::Pinned,
                owner_node_id: Some("self-node".to_string()),
                updated_at_ms: 1,
                updated_by_node_id: "self-node".to_string(),
            },
        );

        assert!(!is_server_pinned_to_self(
            &placement,
            "self-node",
            "missing"
        ));
        assert!(!is_server_pinned_to_self(
            &placement,
            "self-node",
            "local-srv"
        ));
        assert!(!is_server_pinned_to_self(
            &placement,
            "self-node",
            "everywhere-srv"
        ));
        assert!(!is_server_pinned_to_self(
            &placement,
            "self-node",
            "other-pinned"
        ));
        assert!(is_server_pinned_to_self(
            &placement,
            "self-node",
            "self-pinned"
        ));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn peer_proxy_call_rejects_local_only_and_non_pinned_with_403() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = beacongw_runtime::RuntimeBuilder::new()
            .with_data_dir(dir.path().to_path_buf())
            .with_key_provider_policy(beacongw_runtime::KeyProviderPolicy::File)
            .build()
            .await
            .unwrap();
        let gw_config = beacongw_gateway::GatewayConfig {
            host: "127.0.0.1".to_string(),
            port: 0,
            public_base_url: None,
            enable_cors: true,
        };
        let policy: beacongw_gateway::server::LivePolicy = Arc::new(std::sync::RwLock::new(
            beacongw_gateway::server::GatewayPolicy::default(),
        ));
        let server = runtime
            .build_gateway_server(gw_config)
            .await
            .unwrap()
            .with_policy(policy.clone());
        let broker = server.approval_broker();
        let gateway_state = server.state();
        let control = Arc::new(crate::control::ControlState {
            runtime: runtime.clone(),
            gateway_state: gateway_state.clone(),
            gateway_events: beacongw_core::EventSender::from_broadcast(
                gateway_state.read().await.domain_event_sender(),
            ),
            startup: server.startup_orchestrator(),
            pool_service: server.pool_service(),
            feature_service: server.feature_service(),
            server_manager: server.server_manager(),
            pid: std::process::id(),
            version: "test",
            gateway_origin: "http://127.0.0.1:45818".to_string(),
            port: 45818,
        });
        let admin = Arc::new(super::Admin {
            control,
            policy,
            auth: super::sessions::Auth::new(
                super::identity::Provider::Local(zeroize::Zeroizing::new("tok".into())),
                "http://127.0.0.1:45820",
            )
            .unwrap(),
            origin: "http://127.0.0.1:45820".to_string(),
            peers: PeerRuntime::new(),
            audible: Default::default(),
            pending: Default::default(),
            broker,
            lock: Default::default(),
        });

        let identity = load_or_create_identity(&admin).await.unwrap();
        let peer_secret = random_hex(32).unwrap();
        save_peers(
            &admin,
            &[PeerRecord {
                node_id: "peer-1".to_string(),
                name: "Peer 1".to_string(),
                url: "http://127.0.0.1:45821".to_string(),
                shared_secret: peer_secret.clone(),
                enabled: true,
                sync_secrets: false,
                last_sync_at: None,
                last_status: "paired".to_string(),
                last_latency_ms: None,
                last_error: None,
                remote_servers: vec![],
                remote_tool_count: 0,
                remote_state_hash: None,
                in_sync: false,
                clock_skew_ms: None,
                consecutive_failures: 0,
                next_retry_at: None,
                synced_blob_count: 0,
            }],
        )
        .await
        .unwrap();

        let mut placement = BTreeMap::new();
        placement.insert(
            "secret-local".to_string(),
            ServerPlacement {
                mode: PlacementMode::LocalOnly,
                owner_node_id: Some(identity.node_id.clone()),
                updated_at_ms: 1,
                updated_by_node_id: identity.node_id.clone(),
            },
        );
        placement.insert(
            "everywhere-srv".to_string(),
            ServerPlacement {
                mode: PlacementMode::Everywhere,
                owner_node_id: None,
                updated_at_ms: 1,
                updated_by_node_id: identity.node_id.clone(),
            },
        );
        placement.insert(
            "pinned-other".to_string(),
            ServerPlacement {
                mode: PlacementMode::Pinned,
                owner_node_id: Some("peer-1".to_string()),
                updated_at_ms: 1,
                updated_by_node_id: "peer-1".to_string(),
            },
        );
        save_placement(&admin, &placement).await.unwrap();

        let mut headers = HeaderMap::new();
        headers.insert("X-Beacon-Node-Id", "peer-1".parse().unwrap());
        headers.insert(
            "Authorization",
            format!("Bearer {peer_secret}").parse().unwrap(),
        );

        for srv_id in ["secret-local", "everywhere-srv", "pinned-other", "unlisted"] {
            let resp = peer_proxy_call(
                State(admin.clone()),
                Path(srv_id.to_string()),
                headers.clone(),
                Json(json!({"tool": "ping", "arguments": {}})),
            )
            .await;
            assert_eq!(
                resp.status(),
                StatusCode::FORBIDDEN,
                "expected 403 for server {srv_id}"
            );
        }
    }
}
