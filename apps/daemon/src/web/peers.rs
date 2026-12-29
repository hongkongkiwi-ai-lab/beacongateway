//! Peer-to-peer multi-sync, encrypted secret sync, placement policy, and peer proxy.
use super::*;
use beacongw_core::{
    FeatureType, InstallationSource, InstalledServer, ServerFeature, ServerFeatureRepository,
};
use beacongw_gateway::mcp::portal::{Mode, Portal};
use chrono::{DateTime, Utc};
use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM},
    hkdf,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::Instant;
use uuid::Uuid;

const KEY_IDENTITY: &str = "headless.peer.identity";
const KEY_PEERS: &str = "headless.peer.peers";
const KEY_PLACEMENT: &str = "headless.peer.placement";
pub(crate) const KEY_GATEWAY_SETTINGS: &str = "headless.gateway_settings";
const INVITE_TTL_SECS: i64 = 900; // 15 minutes
const PEER_SECRET_AAD: &[u8] = b"beacongw-peer-secrets-v1";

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
    #[serde(default)]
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
}

fn default_true() -> bool {
    true
}
fn default_paired() -> String {
    "paired".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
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
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GatewaySettings {
    #[serde(default)]
    pub unified_mode: Mode,
    #[serde(default)]
    pub unified_eager_tools: Vec<String>,
    #[serde(default)]
    pub idle_timeout_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_proxy: Option<String>,
}

#[derive(Debug, Clone)]
struct PendingInvite {
    token: String,
    expires_at: i64,
}

#[derive(Default)]
pub(super) struct PeerRuntime {
    invites: Mutex<Vec<PendingInvite>>,
    http: reqwest::Client,
}

impl PeerRuntime {
    pub fn new() -> Self {
        let http = beacongw_core::proxy::apply_proxy(
            reqwest::Client::builder().timeout(Duration::from_secs(20)),
        )
        .and_then(|b| b.build().map_err(|e| e.to_string()))
        .unwrap_or_else(|e| {
            tracing::warn!(
                error = %e,
                "Failed to build peer HTTP client with proxy; falling back to default"
            );
            reqwest::Client::default()
        });
        Self {
            invites: Mutex::new(Vec::new()),
            http,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct EncryptedSecrets {
    nonce_hex: String,
    ciphertext_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct ServerSecretsPayload {
    input_values: HashMap<String, String>,
    env_overrides: HashMap<String, String>,
    extra_headers: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct SyncToolItem {
    feature_name: String,
    display_name: Option<String>,
    description: Option<String>,
    raw_json: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct SyncServerItem {
    server_id: String,
    server_name: Option<String>,
    cached_definition: Option<String>,
    args_append: Vec<String>,
    enabled: bool,
    updated_at_ms: i64,
    #[serde(default)]
    encrypted_secrets: Option<EncryptedSecrets>,
    #[serde(default)]
    cached_tools: Vec<SyncToolItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct SyncBundle {
    node_id: String,
    node_name: String,
    url: String,
    timestamp_ms: i64,
    servers: Vec<SyncServerItem>,
    portals: BTreeMap<String, Portal>,
    placement: BTreeMap<String, ServerPlacement>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PairRequest {
    invite_token: String,
    node_id: String,
    node_name: String,
    url: String,
    shared_secret: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PairResponse {
    node_id: String,
    node_name: String,
    url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct InviteBlob {
    v: u8,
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
        .map_err(|_| anyhow::anyhow!("CSPRNG failure"))?;
    Ok(hex::encode(buf))
}

fn derive_sync_key(shared_secret_hex: &str) -> Result<LessSafeKey> {
    let secret = hex::decode(shared_secret_hex).context("invalid shared secret hex")?;
    let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, b"beacongw-peer-hkdf-salt-v1");
    let prk = salt.extract(&secret);
    let okm = prk
        .expand(&[PEER_SECRET_AAD], &AES_256_GCM)
        .map_err(|_| anyhow::anyhow!("HKDF expand failed"))?;
    let mut key_bytes = [0u8; 32];
    okm.fill(&mut key_bytes)
        .map_err(|_| anyhow::anyhow!("HKDF fill failed"))?;
    let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes)
        .map_err(|_| anyhow::anyhow!("AES-256-GCM key init failed"))?;
    Ok(LessSafeKey::new(unbound))
}

fn encrypt_secrets(
    shared_secret_hex: &str,
    payload: &ServerSecretsPayload,
) -> Result<EncryptedSecrets> {
    let key = derive_sync_key(shared_secret_hex)?;
    let rng = SystemRandom::new();
    let mut nonce_bytes = [0u8; 12];
    rng.fill(&mut nonce_bytes)
        .map_err(|_| anyhow::anyhow!("nonce generation failed"))?;
    let mut data = serde_json::to_vec(payload)?;
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce_bytes),
        Aad::from(PEER_SECRET_AAD),
        &mut data,
    )
    .map_err(|_| anyhow::anyhow!("secret encryption failed"))?;
    Ok(EncryptedSecrets {
        nonce_hex: hex::encode(nonce_bytes),
        ciphertext_hex: hex::encode(data),
    })
}

fn decrypt_secrets(
    shared_secret_hex: &str,
    enc: &EncryptedSecrets,
) -> Result<ServerSecretsPayload> {
    let key = derive_sync_key(shared_secret_hex)?;
    let nonce_vec = hex::decode(&enc.nonce_hex).context("invalid nonce hex")?;
    ensure!(nonce_vec.len() == 12, "invalid nonce length");
    let mut nonce_bytes = [0u8; 12];
    nonce_bytes.copy_from_slice(&nonce_vec);
    let mut ct = hex::decode(&enc.ciphertext_hex).context("invalid ciphertext hex")?;
    let plain = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(PEER_SECRET_AAD),
            &mut ct,
        )
        .map_err(|_| anyhow::anyhow!("secret decryption failed"))?;
    Ok(serde_json::from_slice(plain)?)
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
    env::var("HOSTNAME")
        .or_else(|_| env::var("COMPUTERNAME"))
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
        if owner.is_empty() || owner == identity.node_id {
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

async fn build_sync_bundle(
    admin: &Admin,
    shared_secret: &str,
    include_secrets: bool,
) -> Result<SyncBundle> {
    let identity = load_or_create_identity(admin).await?;
    let placement = load_placement(admin).await?;
    let space_id = default_space_id(admin).await?;
    let space_str = space_id.to_string();
    let repos = &admin.control.runtime.repositories;
    let installed = repos.installed_server.list_for_space(&space_str).await?;
    let features = repos.server_feature.list_for_space(&space_str).await?;

    let mut tools_by_server: HashMap<String, Vec<SyncToolItem>> = HashMap::new();
    for feat in features {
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

    let mut servers = Vec::new();
    for srv in installed {
        if matches!(
            placement.get(&srv.server_id).map(|p| &p.mode),
            Some(PlacementMode::LocalOnly)
        ) {
            continue;
        }
        let encrypted_secrets = if include_secrets
            && (!srv.input_values.is_empty()
                || !srv.env_overrides.is_empty()
                || !srv.extra_headers.is_empty())
        {
            Some(encrypt_secrets(
                shared_secret,
                &ServerSecretsPayload {
                    input_values: srv.input_values.clone(),
                    env_overrides: srv.env_overrides.clone(),
                    extra_headers: srv.extra_headers.clone(),
                },
            )?)
        } else {
            None
        };
        servers.push(SyncServerItem {
            cached_tools: tools_by_server.remove(&srv.server_id).unwrap_or_default(),
            server_id: srv.server_id,
            server_name: srv.server_name,
            cached_definition: srv.cached_definition,
            args_append: srv.args_append,
            enabled: srv.enabled,
            updated_at_ms: srv.updated_at.timestamp_millis(),
            encrypted_secrets,
        });
    }

    let portals = admin.policy.read().expect("policy").portals.clone();
    Ok(SyncBundle {
        node_id: identity.node_id,
        node_name: identity.node_name,
        url: identity.advertise_url,
        timestamp_ms: Utc::now().timestamp_millis(),
        servers,
        portals,
        placement,
    })
}

async fn apply_sync_bundle(
    admin: &Admin,
    peer_secret: &str,
    accept_secrets: bool,
    bundle: &SyncBundle,
) -> Result<(usize, usize)> {
    let space_id = default_space_id(admin).await?;
    let space_str = space_id.to_string();
    let repos = &admin.control.runtime.repositories;

    // 1. Merge placement policies (LWW per server_id).
    let mut placement = load_placement(admin).await?;
    let mut placement_changed = false;
    for (srv_id, incoming) in &bundle.placement {
        let should_take = match placement.get(srv_id) {
            None => true,
            Some(existing) => incoming.updated_at_ms > existing.updated_at_ms,
        };
        if should_take {
            placement.insert(srv_id.clone(), incoming.clone());
            placement_changed = true;
        }
    }
    if placement_changed {
        save_placement(admin, &placement).await?;
    }

    // 2. Merge servers + cached tool schemas (LWW; never auto-spawns stdio/http servers).
    let mut merged_servers = 0usize;
    let mut merged_tools = 0usize;
    for item in &bundle.servers {
        if matches!(
            placement.get(&item.server_id).map(|p| &p.mode),
            Some(PlacementMode::LocalOnly)
        ) {
            continue;
        }
        let secrets = match (&item.encrypted_secrets, accept_secrets) {
            (Some(enc), true) => decrypt_secrets(peer_secret, enc).ok(),
            _ => None,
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
                    cached_definition: item.cached_definition.clone(),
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
            }
            Some(mut existing) => {
                if item.updated_at_ms > existing.updated_at.timestamp_millis() {
                    existing.server_name = item.server_name.clone();
                    existing.cached_definition = item.cached_definition.clone();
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
                }
            }
        }

        // Cache tool metadata from peer so lazy discovery works with zero upstream spawn.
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

    // 3. Merge portals (additive for unknown portal IDs).
    if !bundle.portals.is_empty() {
        let _lock = admin.lock.lock().await;
        let (mut portals, bindings) = {
            let guard = admin.policy.read().expect("policy");
            (guard.portals.clone(), guard.bindings.clone())
        };
        let mut changed = false;
        for (pid, portal) in &bundle.portals {
            if !portals.contains_key(pid) && portal.validate().is_ok() {
                portals.insert(pid.clone(), portal.clone());
                changed = true;
            }
        }
        if changed {
            repos
                .app_settings
                .set(
                    "headless.portals",
                    &serde_json::to_string(&(&portals, &bindings))?,
                )
                .await?;
            admin.policy.write().expect("policy").portals = portals;
        }
    }

    Ok((merged_servers, merged_tools))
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
    let valid = {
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
    if !valid {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "Invalid or expired pairing invite token"})),
        )
            .into_response();
    }
    if req.node_id.trim().is_empty()
        || req.shared_secret.len() < 32
        || valid_admin_origin(req.url.trim_end_matches('/')).is_err()
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "Invalid peer pairing request"})),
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
                .into_response()
        }
    };
    let mut peers = load_peers(&admin).await.unwrap_or_default();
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
    });
    if let Err(e) = save_peers(&admin, &peers).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": e.to_string()})),
        )
            .into_response();
    }
    Json(PairResponse {
        node_id: identity.node_id,
        node_name: identity.node_name,
        url: identity.advertise_url,
    })
    .into_response()
}

/// Authenticated bi-directional peer sync endpoint.
pub(super) async fn peer_sync(
    State(admin): State<Arc<Admin>>,
    headers: HeaderMap,
    Json(incoming): Json<SyncBundle>,
) -> Response {
    let Some(peer) = authenticate_peer(&admin, &headers).await else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if let Err(e) =
        apply_sync_bundle(&admin, &peer.shared_secret, peer.sync_secrets, &incoming).await
    {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": e.to_string()})),
        )
            .into_response();
    }
    let remote_servers: Vec<String> = incoming
        .servers
        .iter()
        .map(|s| s.server_id.clone())
        .collect();
    let remote_tool_count: usize = incoming.servers.iter().map(|s| s.cached_tools.len()).sum();
    if let Ok(mut peers) = load_peers(&admin).await {
        if let Some(p) = peers.iter_mut().find(|p| p.node_id == peer.node_id) {
            p.name = incoming.node_name.clone();
            p.last_sync_at = Some(Utc::now().timestamp());
            p.last_status = "online".to_string();
            p.last_error = None;
            p.remote_servers = remote_servers;
            p.remote_tool_count = remote_tool_count;
            let _ = save_peers(&admin, &peers).await;
        }
    }
    match build_sync_bundle(&admin, &peer.shared_secret, peer.sync_secrets).await {
        Ok(bundle) => Json(bundle).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": e.to_string()})),
        )
            .into_response(),
    }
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
    let Some(tool_name) = body["tool"].as_str() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "missing tool field"})),
        )
            .into_response();
    };
    let Ok(space_id) = default_space_id(&admin).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let args = body.get("arguments").cloned().unwrap_or_else(|| json!({}));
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
            "ok": !result.is_error,
            "content": result.content,
            "structured_content": result.structured_content,
            "is_error": result.is_error,
        }))
        .into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({"ok": false, "error": e.to_string()})),
        )
            .into_response(),
    }
}

pub(super) async fn sync_single_peer(admin: &Admin, node_id: &str) -> Result<Value> {
    let identity = load_or_create_identity(admin).await?;
    let mut peers = load_peers(admin).await?;
    let peer = peers
        .iter()
        .find(|p| p.node_id == node_id)
        .cloned()
        .context("unknown peer")?;
    let bundle = build_sync_bundle(admin, &peer.shared_secret, peer.sync_secrets).await?;
    let started = Instant::now();
    let endpoint = format!("{}/peer/v1/sync", peer.url.trim_end_matches('/'));
    let resp = admin
        .peers
        .http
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
            let (merged_servers, merged_tools) =
                apply_sync_bundle(admin, &peer.shared_secret, peer.sync_secrets, &remote).await?;
            let remote_servers: Vec<String> =
                remote.servers.iter().map(|s| s.server_id.clone()).collect();
            let remote_tool_count: usize =
                remote.servers.iter().map(|s| s.cached_tools.len()).sum();
            if let Some(p) = peers.iter_mut().find(|p| p.node_id == node_id) {
                p.name = remote.node_name;
                p.last_sync_at = Some(Utc::now().timestamp());
                p.last_status = "online".to_string();
                p.last_latency_ms = Some(latency);
                p.last_error = None;
                p.remote_servers = remote_servers;
                p.remote_tool_count = remote_tool_count;
            }
            save_peers(admin, &peers).await?;
            Ok(json!({
                "node_id": node_id,
                "status": "online",
                "latency_ms": latency,
                "merged_servers": merged_servers,
                "merged_tools": merged_tools,
            }))
        }
        Ok(r) => {
            let err = format!("HTTP {}", r.status());
            if let Some(p) = peers.iter_mut().find(|p| p.node_id == node_id) {
                p.last_status = "error".to_string();
                p.last_latency_ms = Some(latency);
                p.last_error = Some(err.clone());
            }
            save_peers(admin, &peers).await?;
            anyhow::bail!("Peer sync failed: {err}")
        }
        Err(e) => {
            let err = e.to_string();
            if let Some(p) = peers.iter_mut().find(|p| p.node_id == node_id) {
                p.last_status = "offline".to_string();
                p.last_latency_ms = None;
                p.last_error = Some(err.clone());
            }
            save_peers(admin, &peers).await?;
            anyhow::bail!("Peer unreachable: {err}")
        }
    }
}

pub(super) fn spawn_sync_loop(admin: Arc<Admin>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        interval.tick().await; // skip immediate tick on startup
        loop {
            interval.tick().await;
            let Ok(peers) = load_peers(&admin).await else {
                continue;
            };
            for peer in peers.into_iter().filter(|p| p.enabled) {
                if let Err(e) = sync_single_peer(&admin, &peer.node_id).await {
                    tracing::debug!(peer = %peer.name, error = %e, "[peers] periodic sync failed");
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
    })
}

pub(super) async fn manage_action(admin: &Admin, action: &str, p: Value) -> Result<Value> {
    match action {
        "peers" => {
            let identity = load_or_create_identity(admin).await?;
            let peers: Vec<Value> = load_peers(admin).await?.iter().map(redact_peer).collect();
            let placement = load_placement(admin).await?;
            let persisted_settings: GatewaySettings = admin
                .control
                .runtime
                .repositories
                .app_settings
                .get(KEY_GATEWAY_SETTINGS)
                .await?
                .and_then(|s| serde_json::from_str(&s).ok())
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
                    json!({
                        "server_id": s.server_id,
                        "name": s.server_name.unwrap_or_else(|| s.server_id.clone()),
                        "enabled": s.enabled,
                    })
                })
                .collect();
            Ok(json!({
                "identity": identity,
                "peers": peers,
                "placement": placement,
                "gateway_settings": gateway_settings,
                "local_servers": local_servers,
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
            Ok(json!({ "identity": identity }))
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
                v: 1,
                url: identity.advertise_url.clone(),
                token,
                node_id: identity.node_id.clone(),
                node_name: identity.node_name.clone(),
                expires_at,
            };
            let invite_code = encode_invite(&blob)?;
            Ok(json!({
                "invite_code": invite_code,
                "expires_at": expires_at,
                "node_id": identity.node_id,
                "node_name": identity.node_name,
                "url": identity.advertise_url,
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
                .http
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
            });
            save_peers(admin, &peers).await?;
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
            Ok(json!({ "results": results }))
        }
        "peer-toggle" => {
            let node_id = p["node_id"].as_str().context("missing node_id")?;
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
            Ok(json!({ "peer": out }))
        }
        "peer-remove" => {
            let node_id = p["node_id"].as_str().context("missing node_id")?;
            let mut peers = load_peers(admin).await?;
            peers.retain(|x| x.node_id != node_id);
            save_peers(admin, &peers).await?;
            Ok(json!({ "removed": node_id }))
        }
        "peer-placement" => {
            let server_id = p["server_id"].as_str().context("missing server_id")?;
            let mode: PlacementMode = serde_json::from_value(p["mode"].clone())?;
            let owner_node_id = p["owner_node_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let mut placement = load_placement(admin).await?;
            placement.insert(
                server_id.to_string(),
                ServerPlacement {
                    mode,
                    owner_node_id,
                    updated_at_ms: Utc::now().timestamp_millis(),
                },
            );
            save_placement(admin, &placement).await?;
            Ok(json!({ "placement": placement }))
        }
        "gateway-settings" => {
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
            if let Some(v) = p.get("unified_mode") {
                settings.unified_mode = serde_json::from_value(v.clone())?;
            }
            if let Some(v) = p.get("unified_eager_tools") {
                settings.unified_eager_tools = serde_json::from_value(v.clone())?;
            }
            if let Some(v) = p.get("idle_timeout_secs") {
                settings.idle_timeout_secs = serde_json::from_value(v.clone())?;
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
            beacongw_core::proxy::set_runtime_overrides(
                settings.proxy.clone(),
                settings.no_proxy.clone(),
            );
            {
                let mut policy = admin.policy.write().expect("policy");
                policy.unified_mode = settings.unified_mode;
                policy.unified_eager_tools = settings.unified_eager_tools.clone();
                policy.idle_timeout_secs = settings.idle_timeout_secs;
            }
            let mut safe = settings.clone();
            safe.proxy = safe
                .proxy
                .as_deref()
                .map(beacongw_core::proxy::redact_proxy_url);
            Ok(json!({ "gateway_settings": safe }))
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
        assert!(decrypt_secrets(&other, &enc).is_err());
    }

    #[test]
    fn invite_blob_encode_decode_roundtrip() {
        let blob = InviteBlob {
            v: 1,
            url: "https://mac.tailnet.ts.net".into(),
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
}
