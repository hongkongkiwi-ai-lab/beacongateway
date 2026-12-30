//! Beacon Gateway Gateway MCP Handler
//!
//! Implements the MCP ServerHandler trait to expose aggregated tools, prompts,
//! and resources from multiple backend MCP servers.

use anyhow::Result;
use rmcp::{
    model::*,
    service::{NotificationContext, RequestContext},
    ErrorData as McpError, RoleServer, ServerHandler,
};
use std::borrow::Cow;
use std::sync::Arc;
use tracing::{debug, info, warn};

use super::context::{extract_oauth_context, extract_session_id, OAuthContext};
use crate::consumers::MCPNotifier;
use crate::pool::match_feature;
use crate::server::ServiceContainer;
use beacongw_core::FeatureType;

/// Beacon Gateway Gateway Handler
///
/// Routes MCP requests to appropriate backend services:
/// - Authorization via FeatureService (grants, spaces)
/// - Tool/prompt/resource routing via PoolService
/// - Server management via ServerManager
#[derive(Clone)]
pub struct BeaconGwGatewayHandler {
    pub(super) search_cache: Arc<super::web_search::Cache>,
    pub(crate) policy: crate::server::LivePolicy,
    pub(crate) portal: Option<(String, super::portal::Portal)>,
    pub(crate) endpoint: Option<(uuid::Uuid, String)>,
    pub services: Arc<ServiceContainer>,
    pub notification_bridge: Arc<MCPNotifier>,
}

impl BeaconGwGatewayHandler {
    pub fn new(services: Arc<ServiceContainer>, notification_bridge: Arc<MCPNotifier>) -> Self {
        Self {
            search_cache: Default::default(),
            policy: Default::default(),
            portal: None,
            endpoint: None,
            services,
            notification_bridge,
        }
    }

    /// Extract OAuth context from request extensions, with session fallback
    ///
    /// Tries to get OAuth context from headers first (injected by middleware).
    /// If headers are missing (e.g., client reconnected without auth), falls back
    /// to session metadata stored during initialization.
    fn get_oauth_context(&self, extensions: &Extensions) -> Result<OAuthContext> {
        // Try to get from headers first (preferred path)
        match extract_oauth_context(extensions) {
            Ok(ctx) => Ok(ctx),
            Err(e) => {
                // OAuth headers missing - client may need to re-authenticate
                // Note: This path should not be reachable since oauth_middleware blocks
                // requests without valid Authorization header
                warn!("OAuth headers missing: {}", e);

                Err(anyhow::anyhow!(
                    "OAuth context not available: headers missing. \
                     This should not happen - oauth_middleware should have blocked this request."
                ))
            }
        }
    }

    /// Negotiate protocol version between client and server.
    /// Returns the highest version both parties support.
    fn negotiate_protocol_version(&self, client_version_str: &str) -> ProtocolVersion {
        let our_max_version = ProtocolVersion::LATEST_WITH_INITIALIZE;
        let our_max_str = our_max_version.to_string();

        if client_version_str > our_max_str.as_str() {
            // Client is newer - respond with our maximum
            debug!(
                client_version = %client_version_str,
                our_max = %our_max_str,
                "Client uses newer protocol, negotiating down"
            );
            our_max_version
        } else {
            // Client version is compatible - use their version
            // Deserialize client version into ProtocolVersion
            serde_json::from_value(serde_json::Value::String(client_version_str.to_string()))
                .unwrap_or(our_max_version)
        }
    }

    /// Log resolver decision, emit `WorkspaceNeedsBinding` when a session
    /// reports roots but no binding matched (`source=SpaceDefault` or `Deny`),
    /// and — when the session's resolved FS *flipped* from a prior value —
    /// fire a per-peer `list_changed` so the client re-pulls its tools. That
    /// flip is also what broadcasts the freshly-resolved tools the moment a
    /// root is reported: the resolution moves from `PendingRoots` (empty) to
    /// either the folder's binding or the Space default, the fingerprint
    /// changes, and the peer re-lists.
    ///
    /// `notifier` is optional: callers from contexts where peer notification
    /// doesn't apply (e.g. rootless init paths) can pass `None`.
    ///
    /// Rootless sessions never trigger the binding prompt — there's nothing
    /// to bind (caller passes `root_for_prompt = None`).
    async fn log_and_notify_resolution(
        services: &std::sync::Arc<crate::server::ServiceContainer>,
        notifier: Option<&MCPNotifier>,
        client_id: &str,
        session_id: Option<&str>,
        root_for_prompt: Option<&str>,
    ) {
        let resolver = &services.feature_set_resolver;
        match resolver.resolve(session_id, Some(client_id)).await {
            Ok(resolved) => {
                info!(
                    %client_id,
                    session_id = %session_id.map(beacongw_core::log_redact::id_for_log).unwrap_or_else(|| "<none>".into()),
                    feature_set_ids = ?resolved.feature_set_ids,
                    space_id = resolved.space_id.map(|u| u.to_string()).unwrap_or_else(|| "<none>".into()),
                    source = ?resolved.source,
                    "[FeatureSetResolver] resolved",
                );

                // Track the resolved FS fingerprint per session so we can
                // detect flips. The very first sighting (no prior entry)
                // counts as a flip — that's the case where the client's
                // `tools/list` at init saw an empty/pending list but roots
                // arriving later may have landed on a binding. Firing once
                // on first sight is safe (idempotent re-list); the dedup
                // protects against repeated identical resolutions.
                if let (Some(sid), Some(notifier)) = (session_id, notifier) {
                    let changed = services
                        .session_roots
                        .record_resolution(sid, resolved.fingerprint().as_deref());
                    if changed {
                        notifier.notify_peer_lists_changed(client_id).await;
                    }
                }

                // Prompt only when the session reported a root that has no
                // explicit binding — i.e. it fell back to the Space default
                // (`SpaceDefault`), or there was no default FS to fall back to
                // (`Deny`). Either way `root_for_prompt` is `Some(..)` for a
                // folder-reporting session and `None` for a rootless one, so
                // rootless defaults never prompt. PendingRoots / ClientGrant /
                // WorkspaceBinding never trigger the prompt. The folder still
                // works via the default FS meanwhile; the prompt just offers
                // an explicit mapping.
                let should_prompt = matches!(
                    resolved.source,
                    crate::services::ResolutionSource::Deny
                        | crate::services::ResolutionSource::SpaceDefault
                );
                if let (true, Some(sid), Some(space_id), Some(root)) = (
                    should_prompt,
                    session_id,
                    resolved.space_id,
                    root_for_prompt,
                ) {
                    // Lock the popup's Space field when the folder is scoped to
                    // a Space by base directory — the user shouldn't be able to
                    // bind it elsewhere.
                    let space_locked = resolver
                        .scoped_space_for_session(Some(sid))
                        .await
                        .unwrap_or(None)
                        .is_some();
                    services.gateway_state.read().await.emit_domain_event(
                        beacongw_core::DomainEvent::WorkspaceNeedsBinding {
                            client_id: client_id.to_string(),
                            session_id: sid.to_string(),
                            space_id,
                            workspace_root: root.to_string(),
                            space_locked,
                        },
                    );
                }
            }
            Err(e) => {
                warn!(
                    %client_id,
                    error = %e,
                    "[FeatureSetResolver] resolve failed",
                );
            }
        }
    }

    /// Resolve the (Space, FeatureSet ids) the gateway should route a
    /// session through. The OAuth-context space is *not* used for routing
    /// — when a `WorkspaceBinding` matches, the binding's target space is
    /// authoritative and may differ from the OAuth-bound space (this is
    /// the whole point of workspace-root routing). Pass the returned
    /// `space_id` to every `feature_service.get_*_for_grants` /
    /// `routing_service.call_tool` invocation; otherwise the lookup queries
    /// the wrong space and returns 0 matches.
    pub(super) async fn resolve_routing(
        &self,
        session_id: Option<&str>,
        client_id: &str,
    ) -> Result<(uuid::Uuid, Vec<String>), McpError> {
        let resolved = self
            .services
            .authorization_service
            .resolve(session_id, Some(client_id))
            .await
            .map_err(|e| McpError::internal_error(format!("Failed to resolve: {e}"), None))?;
        let space_id = resolved.space_id.ok_or_else(|| {
            McpError::internal_error("No space resolved (no default space configured)", None)
        })?;
        if self
            .portal
            .as_ref()
            .is_some_and(|(_, p)| p.space_id != space_id)
            || self
                .endpoint
                .as_ref()
                .is_some_and(|(space, _)| *space != space_id)
        {
            return Err(McpError::invalid_params(
                "Endpoint outside resolved space",
                None,
            ));
        }
        Ok((space_id, resolved.feature_set_ids))
    }

    // The downstream key is still valid when the upstream needs consent.
    // Only expose status on a matching, explicitly scoped individual route.
    async fn sign_in(&self, client: &str) -> Option<(String, String)> {
        let (space, id) = self.endpoint.as_ref()?;
        if !self.scope(client)?.contains(id) {
            return None;
        }
        self.pending_login(*space, id).await
    }

    pub(super) async fn pending_login(
        &self,
        space: uuid::Uuid,
        id: &str,
    ) -> Option<(String, String)> {
        let pool = &self.services.pool_services;
        let callback = pool.oauth_manager.web_redirect.get()?;
        let key = crate::ServerKey::new(space, id);
        let pending = pool
            .server_manager
            .get_status(&key)
            .await
            .is_some_and(|s| s.0 == crate::ConnectionStatus::AuthRequired)
            || pool
                .pool_service
                .get_instance(space, id)
                .is_some_and(|i| i.state() == crate::InstanceState::OAuthPending);
        if !pending {
            return None;
        }
        let mut link = url::Url::parse(callback).ok()?;
        link.path_segments_mut().ok()?.clear().push("auth").push(id);
        link.query_pairs_mut()
            .append_pair("space", &space.to_string());
        Some((
            format!(
                "Sign in to {id} through Beacon Gateway, then refresh the tool list. Open {link}"
            ),
            link.to_string(),
        ))
    }

    pub(super) fn sign_in_response(
        peer: &rmcp::Peer<RoleServer>,
        (message, url): (String, String),
    ) -> Result<CallToolResponse, McpError> {
        if peer
            .peer_info()
            .and_then(|p| p.capabilities.elicitation.clone())
            .is_some_and(|e| e.url.is_some())
        {
            return Err(McpError::new(
                ErrorCode(-32042),
                message.clone(),
                Some(serde_json::json!({
                    "elicitations":[{"mode":"url","message":message,"url":url,"elicitationId":uuid::Uuid::new_v4().to_string()}]
                })),
            ));
        }
        Ok(CallToolResult::error(vec![ContentBlock::text(message)]).into())
    }

    fn cap_result(&self, result: CallToolResult) -> CallToolResult {
        if let Some(max) = self.portal.as_ref().and_then(|(_, p)| p.max_result_bytes) {
            if serde_json::to_vec(&result).map_or(true, |b| b.len() > max) {
                return CallToolResult::error(vec![ContentBlock::text(format!("Operation completed. Result exceeded {max} bytes and was withheld. Do not repeat writes. Narrow the query or use pagination."))]);
            }
        }
        result
    }
    // Resolve the binding on every request so revocation also affects open sessions.
    fn bound_unified(&self, client: &str) -> Option<Self> {
        if self.endpoint.is_some() || self.portal.is_some() {
            return None;
        }
        let policy = self.policy.read().unwrap_or_else(|e| e.into_inner());
        let id = policy.bindings.get(client)?;
        let portal = policy.portals.get(id)?;
        if !portal.unified {
            return None;
        }
        let mut handler = self.clone();
        handler.portal = Some((id.clone(), portal.clone()));
        Some(handler)
    }

    pub(super) fn scope(&self, client: &str) -> Option<Vec<String>> {
        let policy = self.policy.read().unwrap_or_else(|e| e.into_inner());
        let allowed = policy
            .clients
            .as_ref()
            .map(|clients| clients.get(client).cloned().unwrap_or_default())
            .filter(|ids| !ids.iter().any(|s| s == "*"));
        let allowed = match (allowed, policy.limits.get(client)) {
            (Some(mut ids), Some(limit)) => {
                ids.retain(|id| limit.contains(id));
                Some(ids)
            }
            (None, Some(limit)) => Some(limit.clone()),
            (configured, None) => configured,
        };
        if let Some(bound) = policy.bindings.get(client) {
            if self.portal.as_ref().map(|(id, _)| id) != Some(bound) {
                return Some(vec![]);
            }
        }
        if let Some((id, p)) = &self.portal {
            if policy.portals.get(id) != Some(p) {
                return Some(vec![]);
            }
            if p.is_wildcard() {
                return allowed;
            }
            return Some(
                p.servers
                    .iter()
                    .filter(|s| allowed.as_ref().is_none_or(|ids| ids.contains(s)))
                    .cloned()
                    .collect(),
            );
        }
        match &self.endpoint {
            None => allowed,
            Some((space, id))
                if policy.endpoints.get(id) == Some(space)
                    && allowed.as_ref().is_none_or(|ids| ids.contains(id)) =>
            {
                Some(vec![id.clone()])
            }
            Some(_) => Some(Vec::new()),
        }
    }

    // Roots is deprecated by SEP-2577, but clients and servers still use it.
    #[allow(deprecated)]
    /// On-demand `roots/list` probe for sessions that initialized as
    /// roots-capable but have no roots yet — typically because the first
    /// `list_roots()` from `on_initialized` raced this request, or its
    /// retries are still mid-backoff after a transient failure.
    ///
    /// Without this, a roots-capable client that fires `tools/list`
    /// immediately after `notifications/initialized` resolves to
    /// `PendingRoots` and gets only the meta tools — even though we'd
    /// have the right answer milliseconds later. The 300 ms timeout
    /// caps the latency cost of bridging that gap; in steady state
    /// (`session_roots.get(sid)` already populated) this is a no-op
    /// early-return.
    ///
    /// Rate-limited per session to once per second so a burst of
    /// `tools/list` + `prompts/list` + `resources/list` doesn't fan out
    /// three parallel `peer.list_roots()` calls.
    async fn ensure_roots_probed(
        &self,
        peer: &rmcp::service::Peer<RoleServer>,
        session_id: Option<&str>,
        client_id: &str,
    ) {
        let Some(sid) = session_id else { return };
        // Fast path: already have a definitive answer (Some(roots),
        // possibly empty). No probe needed.
        if self.services.session_roots.get(sid).is_some() {
            return;
        }
        // Skip the probe only when we *know* this session is rootless
        // (`Some(false)`). When capability is unknown (`None` — we
        // haven't observed `notifications/initialized` for this session
        // yet, e.g. tools/list racing in before the notification's
        // handler completed), still try to probe: the worst case is one
        // wasted call on a genuinely rootless client where peer.list_roots()
        // returns method-not-found, vs. a stuck PendingRoots / empty
        // response on a client that *would* report roots if asked.
        if self.services.session_roots.is_roots_capable(sid) == Some(false) {
            return;
        }
        // Cool-down after a recent failed probe so we don't hammer a
        // peer whose previous list_roots() errored. Doesn't apply
        // when a probe is currently *running* — that's the
        // probe_lock's job below.
        if self
            .services
            .session_roots
            .should_throttle_probe(sid, std::time::Duration::from_secs(1))
        {
            return;
        }

        // Single-flight: serialize concurrent probes per session so a
        // burst of three list calls (tools/list + prompts/list +
        // resources/list within milliseconds) doesn't fan out three
        // upstream `peer.list_roots()` calls. The first request enters
        // the critical section, fires the probe, populates
        // session_roots; the second and third await the same lock,
        // then re-check session_roots and exit early.
        //
        // Without this, the followers used to skip the probe entirely
        // (boolean `claim_probe` flag) and resolve to PendingRoots —
        // exactly the empty-tools-list bug Claude Code's VS Code
        // extension was hitting.
        let lock = self.services.session_roots.probe_lock(sid);
        let _guard = lock.lock().await;

        // Recheck after acquiring the lock — the predecessor probe may
        // have already populated the registry.
        if self.services.session_roots.get(sid).is_some() {
            return;
        }

        const PROBE_BUDGET: std::time::Duration = std::time::Duration::from_millis(300);
        let outcome = tokio::time::timeout(PROBE_BUDGET, peer.list_roots()).await;
        // Stamp completion regardless of success/failure so the
        // sequential cool-down kicks in for the next caller.
        self.services.session_roots.mark_probe_completed(sid);
        match outcome {
            Ok(Ok(result)) => {
                let uris: Vec<String> = result.roots.iter().map(|r| r.uri.to_string()).collect();
                self.services
                    .session_roots
                    .set(sid, uris.iter().map(|s| s.as_str()));
                debug!(
                    %client_id,
                    session_id = %beacongw_core::log_redact::id_for_log(sid),
                    roots = ?uris,
                    "[FeatureSetResolver] on-demand probe populated roots",
                );
                // Notify the UI / re-emit `WorkspaceNeedsBinding` if the
                // session now resolves to Deny because of an unbound
                // root. Fire-and-forget so the request itself isn't
                // blocked on the desktop event bus.
                let services = self.services.clone();
                let notifier = self.notification_bridge.clone();
                let client_id = client_id.to_string();
                let session_id = sid.to_string();
                let root_for_prompt = uris
                    .into_iter()
                    .filter(|r| !r.is_empty())
                    .max_by_key(|r| r.len());
                tokio::spawn(async move {
                    services
                        .gateway_state
                        .read()
                        .await
                        .emit_domain_event(beacongw_core::DomainEvent::SessionRootsChanged);
                    Self::log_and_notify_resolution(
                        &services,
                        Some(&notifier),
                        &client_id,
                        Some(&session_id),
                        root_for_prompt.as_deref(),
                    )
                    .await;
                });
            }
            Ok(Err(e)) => {
                debug!(
                    %client_id,
                    session_id = %beacongw_core::log_redact::id_for_log(sid),
                    error = %e,
                    "[FeatureSetResolver] on-demand probe failed (will retry on next request after throttle)",
                );
            }
            Err(_elapsed) => {
                debug!(
                    %client_id,
                    session_id = %beacongw_core::log_redact::id_for_log(sid),
                    budget_ms = PROBE_BUDGET.as_millis(),
                    "[FeatureSetResolver] on-demand probe timed out (will retry on next request after throttle)",
                );
            }
        }
    }

    /// Build InitializeResult with negotiated protocol version
    fn build_initialize_result(
        &self,
        protocol_version: ProtocolVersion,
        client: &str,
    ) -> InitializeResult {
        let info = self.get_info();
        let mut result = InitializeResult::new(info.capabilities);
        result.protocol_version = protocol_version;
        result.server_info = info.server_info;
        if let Some((_, id)) = &self.endpoint {
            if self
                .scope(client)
                .is_some_and(|allowed| allowed.contains(id))
            {
                result
                    .meta
                    .get_or_insert_default()
                    .0
                    .insert("beacongw.dev/serverId".into(), serde_json::json!(id));
            }
        }
        // Scoped clients cannot see or invoke the management tools. Avoid
        // advertising them repeatedly when an IDE opens several endpoints.
        if self.scope(client).is_none() {
            result.instructions = info.instructions;
        }
        result
    }
}

impl ServerHandler for BeaconGwGatewayHandler {
    /// Stays on protocol revisions that open a session with `initialize`.
    /// From 2026-07-28 requests are served statelessly, with no session for
    /// `on_initialized`, the roots probe or list_changed over SSE, all of which
    /// the gateway relies on.
    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Borrowed(ProtocolVersion::known_up_to(
            &ProtocolVersion::LATEST_WITH_INITIALIZE,
        ))
    }

    /// Answers `server/discover` as a server from before 2026-07-28 does, so
    /// clients that probe with it fall back to `initialize` and a session.
    /// Answering it would let a client pick an older version and still send
    /// sessionless requests. Over HTTP `discover_guard` answers first; this
    /// covers the requests rmcp lets through its version check.
    async fn discover(
        &self,
        _context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, McpError> {
        Err(McpError::method_not_found::<DiscoverRequestMethod>())
    }

    fn get_info(&self) -> ServerConfig {
        // Note: get_info is called frequently, no logging needed

        let capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_tool_list_changed()
            .enable_prompts()
            .enable_prompts_list_changed()
            .enable_resources()
            .enable_resources_list_changed()
            .build();
        let mut server_info = Implementation::new("beacongw-gateway", env!("CARGO_PKG_VERSION"));
        server_info.title = Some("Beacon Gateway".to_string());
        let mut info = ServerConfig::new(capabilities);
        info.server_info = server_info;
        info.instructions = Some(
            "Beacon Gateway aggregates multiple MCP servers. Use tools/prompts/resources \
             from your authorized backend servers to do the user's work.\n\n\
             The `beacongw_*` tools are different: they are Beacon Gateway's own \
             self-management / tool-optimization controls, NOT tools for the \
             user's task. Use them ONLY when the user is explicitly managing \
             their Beacon Gateway setup — discovering available tools, composing or \
             editing FeatureSets, listing Spaces, or routing (binding) a \
             workspace to a FeatureSet. The trigger word is `@mux`: when a user \
             message contains `@mux` (e.g. \"@mux build a minimal toolset for \
             this repo\"), treat it as a Beacon Gateway tool-optimization request and use \
             the `beacongw_*` tools to fulfill it. Otherwise do not call them. \
             Reads (beacongw_list_spaces / list_all_tools / search_tools / \
             list_feature_sets) are safe to call freely once the user has opted \
             in; writes (manage_feature_set, bind_current_workspace) prompt the \
             user for approval. Most operations accept an optional `space_id` \
             (from beacongw_list_spaces) to target a specific Space. When \
             optimizing, start minimal: search for the few tools the task needs, \
             compose a small set, then expand it later as needs arise rather than \
             dumping the whole catalog upfront."
                .to_string(),
        );
        info
    }

    async fn initialize(
        &self,
        params: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, McpError> {
        let oauth_ctx = self
            .get_oauth_context(&context.extensions)
            .map_err(|e| McpError::invalid_params(e.to_string(), None))?;

        // Negotiate protocol version
        let client_version_str = params.protocol_version.to_string();
        let negotiated_version = self.negotiate_protocol_version(&client_version_str);

        // Client initialization - log once
        debug!(
            client_id = %oauth_ctx.client_id,
            space_id = %oauth_ctx.space_id,
            protocol_version = %negotiated_version,
            "Client initializing"
        );

        Ok(self.build_initialize_result(negotiated_version, &oauth_ctx.client_id))
    }

    // Roots is deprecated by SEP-2577, but clients and servers still use it.
    #[allow(deprecated)]
    async fn on_initialized(&self, context: NotificationContext<RoleServer>) {
        let oauth_ctx = match self.get_oauth_context(&context.extensions) {
            Ok(ctx) => ctx,
            Err(e) => {
                warn!("Failed to extract OAuth context on_initialized: {}", e);
                return;
            }
        };

        let peer = std::sync::Arc::new(context.peer);
        let session_id_for_register = extract_session_id(&context.extensions);

        // CRITICAL: stamp the roots capability **before any await** so the
        // resolver / probe paths see the right answer if a request from
        // this session arrives while we're still partway through this
        // handler. The race we hit before this reordering:
        //
        //     on_initialized starts
        //     register_session ✓
        //     await prime_hashes_for_space ← yields ~5ms
        //                                    tools/list races in here,
        //                                    is_roots_capable() == None,
        //                                    → resolver falls to "no roots
        //                                    + no grants — deny" (Tier 2),
        //                                    returns 4 meta tools
        //     await returns, now set_roots_capable(true) — too late
        //
        // Stamping synchronously up front guarantees that whatever else
        // tokio decides to schedule between here and the spawned
        // list_roots() task at the bottom, the resolver has the right
        // capability flag.
        if let Some(sid) = session_id_for_register.as_deref() {
            let declares_roots = peer
                .peer_info()
                .map(|info| info.capabilities.roots.is_some())
                .unwrap_or(false);
            self.services
                .session_roots
                .set_roots_capable(sid, declares_roots);
        }

        // Register the *session* with MCPNotifier so subsequent fanout can
        // re-resolve per session (a single OAuth client can hold multiple
        // sessions on different folders, each routing independently).
        if let Some(sid) = session_id_for_register.as_deref() {
            self.notification_bridge.register_session(
                sid.to_string(),
                oauth_ctx.client_id.clone(),
                peer.clone(),
            );
            // Mark the SSE stream as active immediately — RMCP's session
            // transport handles streaming + message caching internally.
            self.notification_bridge.mark_session_stream_active(sid);
        } else {
            warn!(
                client_id = %oauth_ctx.client_id,
                "[on_initialized] no mcp-session-id; skipping notifier registration (rare — stateless transport?)"
            );
        }

        // Pre-populate feature hashes to prevent spurious first notifications
        self.notification_bridge
            .prime_hashes_for_space(oauth_ctx.space_id)
            .await;

        // If the peer advertised the `roots` capability, fetch its reported
        // workspace roots into the session registry so the resolver can pick
        // a binding. Then log + (if no binding matched) prompt the UI.
        if let Some(session_id) = extract_session_id(&context.extensions) {
            // Capability already stamped at the top of this handler — read
            // it back rather than re-deriving so we stay consistent if the
            // peer_info() ever flapped during the await above.
            let declares_roots = self
                .services
                .session_roots
                .is_roots_capable(&session_id)
                .unwrap_or(false);
            // Persist the bit on the client row, *always* — the Clients UI
            // needs to distinguish "never observed" from "explicitly
            // rootless" so its capability badge isn't misleading on
            // newly-approved clients. The repo applies sticky-positive
            // semantics on `reports_roots` so a one-off rootless reconnect
            // doesn't bounce the badge.
            {
                let repo = self.services.dependencies.inbound_client_repo.clone();
                let cid = oauth_ctx.client_id.clone();
                tokio::spawn(async move {
                    if let Err(e) = repo.mark_roots_capability(&cid, declares_roots).await {
                        debug!(
                            client_id = %cid,
                            error = %e,
                            "[on_initialized] mark_roots_capability failed (non-fatal)"
                        );
                    }
                });
            }
            if declares_roots {
                let peer_for_roots = peer.clone();
                let session_roots = self.services.session_roots.clone();
                let services = self.services.clone();
                let notifier = self.notification_bridge.clone();
                let client_id_str = oauth_ctx.client_id.clone();
                let session_id_for_task = session_id.clone();
                tokio::spawn(async move {
                    // Retry list_roots() on transport errors with bounded
                    // backoff. Without roots a roots-capable session is
                    // useless (resolver returns PendingRoots → empty
                    // tools list), so it's worth being aggressive about
                    // recovering from transient failures. Empty results
                    // (`Ok([])`) are NOT retried — that's a valid answer
                    // ("client has no folder open right now") and the
                    // client will notify us via `roots/list_changed` if
                    // they open one.
                    //
                    // Total budget ≈ 8.2 s wall-clock if every attempt
                    // hits a transport error before timing out.
                    const BACKOFFS_MS: &[u64] = &[100, 300, 800, 2000, 5000];
                    let max_attempts = BACKOFFS_MS.len() + 1; // 6 total = 1 initial + 5 retries
                    let mut attempt: usize = 0;
                    let result = loop {
                        match peer_for_roots.list_roots().await {
                            Ok(r) => break Some(r),
                            Err(e) => {
                                attempt += 1;
                                if attempt >= max_attempts {
                                    warn!(
                                        client_id = %client_id_str,
                                        session_id = %beacongw_core::log_redact::id_for_log(&session_id_for_task),
                                        attempts = attempt,
                                        error = %e,
                                        "[FeatureSetResolver] peer.list_roots() exhausted retries; session left unresolved (next list/get request will re-probe)",
                                    );
                                    break None;
                                }
                                let backoff = BACKOFFS_MS[attempt - 1];
                                warn!(
                                    client_id = %client_id_str,
                                    session_id = %beacongw_core::log_redact::id_for_log(&session_id_for_task),
                                    attempt,
                                    max_attempts,
                                    next_backoff_ms = backoff,
                                    error = %e,
                                    "[FeatureSetResolver] peer.list_roots() failed; retrying after backoff",
                                );
                                tokio::time::sleep(std::time::Duration::from_millis(backoff)).await;
                            }
                        }
                    };

                    let Some(result) = result else { return };

                    let uris: Vec<String> =
                        result.roots.iter().map(|r| r.uri.to_string()).collect();
                    session_roots.set(&session_id_for_task, uris.iter().map(|s| s.as_str()));
                    debug!(
                        client_id = %client_id_str,
                        session_id = %beacongw_core::log_redact::id_for_log(&session_id_for_task),
                        roots = ?uris,
                        attempts = attempt + 1,
                        "[FeatureSetResolver] fetched MCP roots",
                    );

                    // Tell the desktop UI the detected-roots list may
                    // have grown so the Workspaces tab refreshes
                    // without waiting for a polling cycle.
                    services
                        .gateway_state
                        .read()
                        .await
                        .emit_domain_event(beacongw_core::DomainEvent::SessionRootsChanged);

                    // Pick the longest (most specific) normalized
                    // root for the sheet. The resolver has already
                    // normalized them on insert. Passing `Some(root)`
                    // lets log_and_notify_resolution emit
                    // `WorkspaceNeedsBinding` if the resolver ended
                    // up at `source = Deny` (i.e. no binding yet).
                    let root_for_prompt =
                        session_roots.get(&session_id_for_task).and_then(|roots| {
                            roots
                                .into_iter()
                                .filter(|r| !r.is_empty())
                                .max_by_key(|r| r.len())
                        });

                    Self::log_and_notify_resolution(
                        &services,
                        Some(&notifier),
                        &client_id_str,
                        Some(&session_id_for_task),
                        root_for_prompt.as_deref(),
                    )
                    .await;
                });
            } else {
                // No roots declared — silent default, never prompt
                // (root_for_prompt = None suppresses the emit).
                Self::log_and_notify_resolution(
                    &self.services,
                    Some(&self.notification_bridge),
                    &oauth_ctx.client_id,
                    Some(&session_id),
                    None,
                )
                .await;
            }
        }

        info!(
            client_id = %oauth_ctx.client_id,
            space_id = %oauth_ctx.space_id,
            "Client initialized - peer registered for notifications"
        );
    }

    // Roots is deprecated by SEP-2577, but clients and servers still use it.
    #[allow(deprecated)]
    /// The client told us its roots list changed (e.g. VS Code added a
    /// folder to a multi-root workspace). Re-fetch via `list_roots`,
    /// update the session registry, and re-run the resolver — if any root
    /// is still unbound, `log_and_notify_resolution` fires a fresh
    /// `WorkspaceNeedsBinding` so the sheet pops for the newly-surfaced
    /// folder.
    async fn on_roots_list_changed(&self, context: NotificationContext<RoleServer>) {
        let oauth_ctx = match self.get_oauth_context(&context.extensions) {
            Ok(ctx) => ctx,
            Err(e) => {
                warn!(
                    "Failed to extract OAuth context on_roots_list_changed: {}",
                    e
                );
                return;
            }
        };
        let Some(session_id) = extract_session_id(&context.extensions) else {
            debug!("[FeatureSetResolver] roots/list_changed with no session id — skipping");
            return;
        };
        let peer = std::sync::Arc::new(context.peer);
        let session_roots = self.services.session_roots.clone();
        let services = self.services.clone();
        let notifier = self.notification_bridge.clone();
        let client_id_str = oauth_ctx.client_id.clone();
        let session_id_for_task = session_id.clone();
        tokio::spawn(async move {
            match peer.list_roots().await {
                Ok(result) => {
                    let uris: Vec<String> =
                        result.roots.iter().map(|r| r.uri.to_string()).collect();
                    session_roots.set(&session_id_for_task, uris.iter().map(|s| s.as_str()));
                    debug!(
                        client_id = %client_id_str,
                        session_id = %beacongw_core::log_redact::id_for_log(&session_id_for_task),
                        roots = ?uris,
                        "[FeatureSetResolver] refreshed MCP roots (roots/list_changed)",
                    );
                    services
                        .gateway_state
                        .read()
                        .await
                        .emit_domain_event(beacongw_core::DomainEvent::SessionRootsChanged);

                    let root_for_prompt =
                        session_roots.get(&session_id_for_task).and_then(|roots| {
                            roots
                                .into_iter()
                                .filter(|r| !r.is_empty())
                                .max_by_key(|r| r.len())
                        });
                    Self::log_and_notify_resolution(
                        &services,
                        Some(&notifier),
                        &client_id_str,
                        Some(&session_id_for_task),
                        root_for_prompt.as_deref(),
                    )
                    .await;
                }
                Err(e) => {
                    debug!(
                        client_id = %client_id_str,
                        session_id = %beacongw_core::log_redact::id_for_log(&session_id_for_task),
                        error = %e,
                        "[FeatureSetResolver] refresh list_roots failed — silent",
                    );
                }
            }
        });
    }

    async fn list_tools(
        &self,
        _params: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let oauth_ctx = self
            .get_oauth_context(&context.extensions)
            .map_err(|e| McpError::invalid_params(e.to_string(), None))?;
        let bound = self.bound_unified(&oauth_ctx.client_id);
        let handler = bound.as_ref().unwrap_or(self);
        let session_id_owned = extract_session_id(&context.extensions);
        // Bridge the init race: roots-capable sessions whose first
        // `list_roots()` raced this request get a one-shot 300 ms probe
        // here so they end up at the right routing decision instead of
        // empty (PendingRoots). Throttled per session.
        handler
            .ensure_roots_probed(
                &context.peer,
                session_id_owned.as_deref(),
                &oauth_ctx.client_id,
            )
            .await;
        // Resolve routing once: the resolver returns the authoritative
        // (Space, FS) for this session — this may differ from oauth_ctx
        // when a WorkspaceBinding redirects to another space.
        let scope = handler.scope(&oauth_ctx.client_id);
        let (space_id, feature_set_ids) = handler
            .resolve_routing(session_id_owned.as_deref(), &oauth_ctx.client_id)
            .await?;

        if let Some((message, _)) = handler.sign_in(&oauth_ctx.client_id).await {
            let schema = serde_json::json!({
                "type": "object", "properties": {}, "additionalProperties": false
            });
            let action = Tool::new(
                "beacongw_sign_in",
                message,
                Arc::new(schema.as_object().expect("object literal").clone()),
            );
            return Ok(ListToolsResult::with_all_items(vec![action]));
        }
        // Get tools via FeatureService — using the *resolved* space.
        let tools = handler
            .services
            .pool_services
            .feature_service
            .get_tools_for_grants(&space_id.to_string(), &feature_set_ids)
            .await
            .map_err(|e| McpError::internal_error(format!("Failed to get tools: {}", e), None))?;

        if let Some((_, portal)) = &handler.portal {
            if portal.code_only {
                return Ok(ListToolsResult::with_all_items(
                    portal.code_only_tools(tools, scope.as_deref()),
                ));
            }
        }

        // Convert to MCP Tool types with qualified names (prefix.tool_name)
        let mut mcp_tools: Vec<Tool> = tools
            .iter()
            .filter(|f| scope.as_ref().is_none_or(|ids| ids.contains(&f.server_id)))
            .filter_map(|f| {
                f.raw_json.as_ref().and_then(|json| {
                    let mut tool: Tool = serde_json::from_value(json.clone()).ok()?;
                    // Replace name with qualified name (prefix.tool_name)
                    tool.name = f.qualified_name().into();
                    Some(tool)
                })
            })
            .collect();

        if let Some((_, p)) = &handler.portal {
            let sources = p.providers(
                tools
                    .iter()
                    .filter(|f| {
                        scope.as_ref().is_none_or(|ids| ids.contains(&f.server_id))
                            && f.is_available
                    })
                    .map(|f| (f.server_id.as_str(), f.qualified_name())),
            );
            let mut projected = p.list(mcp_tools);
            if tools.iter().any(|f| {
                f.is_available
                    && scope.as_ref().is_none_or(|ids| ids.contains(&f.server_id))
                    && p.code_access(&f.server_id, &f.feature_name, &f.qualified_name())
                        .is_some()
                    && f.raw_json
                        .as_ref()
                        .is_some_and(|raw| serde_json::from_value::<Tool>(raw.clone()).is_ok())
            }) {
                projected.push(super::code_mode::definition());
            }
            if !sources.is_empty() {
                projected.push(super::web_search::definition(&sources));
            }
            return Ok(ListToolsResult::with_all_items(projected));
        }
        // Append the resolved Space's built-in `beacongw_*` (Tool Optimization)
        // tools. The set is empty when that built-in server is disabled for the
        // Space, and any individual tools the Space has turned off are filtered
        // out — all configured per Space via the Built-in Servers tab.
        if scope.is_none() {
            mcp_tools.extend(
                handler
                    .services
                    .meta_tool_registry
                    .list_as_tools_for_space(&space_id)
                    .await,
            );
        }
        if handler.endpoint.is_none() {
            let (unified_mode, unified_eager) = {
                let p = handler.policy.read().unwrap_or_else(|e| e.into_inner());
                (p.unified_mode, p.unified_eager_tools.clone())
            };
            if unified_mode != super::portal::Mode::Standard {
                let projected =
                    super::portal::project_tools(unified_mode, &unified_eager, mcp_tools);
                return Ok(ListToolsResult::with_all_items(projected));
            }
        }

        // Log tool names at DEBUG level for visibility
        let tool_names: Vec<String> = mcp_tools.iter().map(|t| t.name.to_string()).collect();
        debug!(
            count = mcp_tools.len(),
            tools = ?tool_names,
            "list_tools"
        );

        Ok(ListToolsResult::with_all_items(mcp_tools))
    }

    async fn call_tool(
        &self,
        params: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let oauth_ctx = self
            .get_oauth_context(&context.extensions)
            .map_err(|e| McpError::invalid_params(e.to_string(), None))?;
        let bound = self.bound_unified(&oauth_ctx.client_id);
        let handler = bound.as_ref().unwrap_or(self);

        // Tool calls are important - log at INFO
        info!(
            tool = %params.name,
            client = %crate::logging::trace_context::truncate_utf8(&oauth_ctx.client_id, 12),
            "call_tool"
        );

        let session_id_owned = extract_session_id(&context.extensions);
        let session_id = session_id_owned.as_deref();

        // Bridge the init race on the call side too: a tools/call can land
        // while a roots-capable session is still PendingRoots (client
        // resumed and immediately invoked a tool it listed on a previous
        // connection). Without the probe it resolves to empty FS ids and
        // fails "not allowed by the current grants" — breaking the
        // list==call invariant the list handlers already uphold.
        handler
            .ensure_roots_probed(&context.peer, session_id, &oauth_ctx.client_id)
            .await;

        // Resolve routing once — the binding's target space is authoritative
        // (may differ from oauth_ctx.space_id). Needed both to gate the
        // per-Space meta tools below and to route a normal tool call.
        let scope = handler.scope(&oauth_ctx.client_id);
        let (space_id, feature_set_ids) = handler
            .resolve_routing(session_id, &oauth_ctx.client_id)
            .await?;

        if let Some(login) = handler.sign_in(&oauth_ctx.client_id).await {
            return Self::sign_in_response(&context.peer, login);
        }
        let mut params = params;
        if let Some(reply) = handler
            .portal_call(
                &oauth_ctx.client_id,
                session_id,
                &feature_set_ids,
                scope.as_deref(),
                &mut params,
                &context.peer,
            )
            .await?
        {
            return Ok(handler.cap_result(reply).into());
        }
        // Unified `/mcp` progressive disclosure when `unified_mode` is Compact or Minimal.
        if handler.portal.is_none() && handler.endpoint.is_none() {
            let unified_mode = handler
                .policy
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .unified_mode;
            if unified_mode != super::portal::Mode::Standard {
                if params.name == super::portal::QUERY {
                    let features = handler
                        .services
                        .pool_services
                        .feature_service
                        .get_tools_for_grants(&space_id.to_string(), &feature_set_ids)
                        .await
                        .map_err(|_| McpError::internal_error("Unable to resolve tools", None))?;
                    let tools: Vec<(String, Tool)> = features
                        .into_iter()
                        .filter(|f| {
                            scope.as_ref().is_none_or(|ids| ids.contains(&f.server_id))
                                && f.is_available
                        })
                        .filter_map(|f| {
                            let name = f.qualified_name();
                            let mut t: Tool = serde_json::from_value(f.raw_json?).ok()?;
                            t.name = name.into();
                            Some((f.server_id, t))
                        })
                        .collect();
                    let args = params.arguments.clone().unwrap_or_default();
                    let reply = super::portal::search_tools(&tools, &args)?;
                    return Ok(handler.cap_result(reply).into());
                }
                if unified_mode == super::portal::Mode::Compact
                    && params.name == super::portal::CALL
                {
                    let args = params.arguments.clone().unwrap_or_default();
                    params.name = args
                        .get("name")
                        .and_then(serde_json::Value::as_str)
                        .ok_or_else(|| McpError::invalid_params("Expected name", None))?
                        .to_owned()
                        .into();
                    params.arguments = Some(
                        args.get("arguments")
                            .and_then(serde_json::Value::as_object)
                            .ok_or_else(|| {
                                McpError::invalid_params("Expected arguments object", None)
                            })?
                            .clone(),
                    );
                }
            }
        }
        // Intercept meta tools (beacongw_*) BEFORE feature-set filtering, gated
        // by the resolved Space's built-in config. When the Tool Optimization
        // server (or this specific tool) is disabled for the Space we fall
        // through to the feature-set path, where the tool misses and surfaces a
        // normal "not found" error.
        if scope.is_none()
            && crate::services::is_meta_tool(&params.name)
            && handler.services.meta_tool_registry.contains(&params.name)
            && handler
                .services
                .meta_tool_registry
                .is_tool_enabled_for_space(&space_id, &params.name)
                .await
        {
            // Note: client_id is the OAuth client identity (a URL for DCR-
            // registered clients like Claude, a UUID for others). The meta-
            // tool registry treats it as an opaque string identity key.
            let args: serde_json::Value = params
                .arguments
                .map(|a| serde_json::to_value(a).unwrap_or(serde_json::Value::Null))
                .unwrap_or(serde_json::Value::Null);
            return match handler
                .services
                .meta_tool_registry
                .call(&params.name, &oauth_ctx.client_id, session_id, args)
                .await
            {
                Ok(result) => Ok(result.into()),
                Err(e) => Ok(e.into_call_tool_result().into()),
            };
        }

        // Call tool via routing service (handles auth, pinned peer proxying, and routing)
        let perm_server_id = params
            .name
            .split_once("__")
            .or_else(|| params.name.split_once('_'))
            .map(|(prefix, _)| prefix.to_string())
            .unwrap_or_else(|| params.name.to_string());
        let (pinned_remote, wasm_hooks, perm_config) = {
            let guard = handler.policy.read().unwrap_or_else(|e| e.into_inner());
            let pinned = if guard.pinned_remote_servers.is_empty() {
                None
            } else {
                Some(guard.pinned_remote_servers.clone())
            };
            let perm = guard.connector_permissions.get(&perm_server_id).cloned();
            (pinned, Arc::clone(&guard.wasm_hooks), perm)
        };
        let mut call_args =
            serde_json::to_value(params.arguments.unwrap_or_default()).unwrap_or_default();

        // Enforce per-account capability permissions (read / write / delete -> allowed / approval / disabled)
        if let Some(ref cfg) = perm_config {
            let account_display = if cfg.account_label.is_empty() {
                cfg.server_id.as_str()
            } else {
                cfg.account_label.as_str()
            };
            match cfg.permissions.evaluate(&params.name, None, None) {
                beacongw_core::connector::PermissionPolicy::Allowed => {}
                beacongw_core::connector::PermissionPolicy::Disabled => {
                    let class = beacongw_core::connector::CapabilityPermissions::classify_tool(
                        &params.name,
                        None,
                        None,
                    );
                    return Ok(rmcp::model::CallToolResult::error(vec![
                        rmcp::model::ContentBlock::text(format!(
                            "Blocked by BeaconGW account permissions for '{}' ({}): tool '{}' requires {:?} access, which is disabled. Update permissions in the BeaconGW Marketplace or console.",
                            cfg.server_id, account_display, params.name, class
                        )),
                    ])
                    .into());
                }
                beacongw_core::connector::PermissionPolicy::Approval => {
                    let class = beacongw_core::connector::CapabilityPermissions::classify_tool(
                        &params.name,
                        None,
                        None,
                    );
                    let payload = crate::services::ApprovalPayload {
                        tool_name: params.name.to_string(),
                        summary: format!(
                            "Allow {:?} tool '{}' on '{}' ({})",
                            class, params.name, cfg.server_id, account_display
                        ),
                        space_id: Some(space_id),
                        space_name: None,
                        diff: None,
                        action: Some(format!("connector_permission:{:?}", class)),
                        allow_always: false,
                        raw_args: call_args.clone(),
                        affects_other_clients: false,
                    };
                    if let Err(err) = handler
                        .services
                        .approval_broker
                        .request_with_policy(&oauth_ctx.client_id, &params.name, payload, true)
                        .await
                    {
                        return Ok(rmcp::model::CallToolResult::error(vec![
                            rmcp::model::ContentBlock::text(format!(
                                "Approval required by BeaconGW account permissions for '{}' ({}): tool '{}' requires {:?} approval ({}).",
                                cfg.server_id, account_display, params.name, class, err
                            )),
                        ])
                        .into());
                    }
                }
            }
        }
        let hook_server_id = params
            .name
            .split_once('_')
            .map(|(prefix, _)| prefix.to_string())
            .unwrap_or_default();
        if !wasm_hooks.is_empty() {
            let before_ctx = beacongw_wasm::CallContext {
                space_id: space_id.to_string(),
                server_id: hook_server_id.clone(),
                tool_name: params.name.to_string(),
                arguments_json: serde_json::to_string(&call_args).unwrap_or_else(|_| "{}".into()),
            };
            match wasm_hooks.run_before(before_ctx).await {
                Ok(beacongw_wasm::BeforeDecision::Allow) => {}
                Ok(beacongw_wasm::BeforeDecision::Rewrite(new_args_json)) => {
                    match serde_json::from_str::<serde_json::Value>(&new_args_json) {
                        Ok(v) => call_args = v,
                        Err(e) => {
                            warn!(error = %e, "WASM before-call hook returned invalid JSON; keeping original arguments");
                        }
                    }
                }
                Ok(beacongw_wasm::BeforeDecision::Deny(reason)) => {
                    return Ok(rmcp::model::CallToolResult::error(vec![
                        rmcp::model::ContentBlock::text(reason),
                    ])
                    .into());
                }
                Err(e) => {
                    return Err(McpError::internal_error(
                        format!("WASM before-call hook failed: {}", e),
                        None,
                    ));
                }
            }
        }
        let tool_result = handler
            .services
            .pool_services
            .routing_service
            .call_tool_scoped(
                Some(&handler.services.startup_orchestrator),
                scope.as_deref(),
                pinned_remote.as_ref(),
                space_id,
                &feature_set_ids,
                &params.name,
                call_args,
                None,
            )
            .await;
        if let Some(tx) = handler.services.pool_services.pool_service.usage.get() {
            let (server, failed) = tool_result
                .as_ref()
                .map(|r| (r.server_id.clone(), r.is_error))
                .unwrap_or_else(|_| ("Unresolved".into(), true));
            let _ = tx.try_send((oauth_ctx.client_id.clone(), server, failed));
        }
        if tool_result.is_err() {
            if let Some(login) = handler.sign_in(&oauth_ctx.client_id).await {
                return Self::sign_in_response(&context.peer, login);
            }
        }
        let tool_result = tool_result
            .map_err(|e| McpError::internal_error(format!("Tool call failed: {}", e), None))?;
        let resolved_server_id = tool_result.server_id.clone();

        // Convert ToolCallResult to MCP CallToolResult without dropping
        // structuredContent or protocol-level _meta from the upstream server.
        let mut result = tool_result.into_mcp_result();
        if !wasm_hooks.is_empty() {
            let combined_text = result
                .content
                .iter()
                .filter_map(|c| {
                    serde_json::to_value(c)
                        .ok()
                        .and_then(|v| v.get("text").and_then(|t| t.as_str()).map(str::to_string))
                })
                .collect::<Vec<_>>()
                .join("\n");
            let after_ctx = beacongw_wasm::ResponseContext {
                space_id: space_id.to_string(),
                server_id: resolved_server_id,
                tool_name: params.name.to_string(),
                content: combined_text,
                is_error: result.is_error.unwrap_or(false),
            };
            match wasm_hooks.run_after(after_ctx).await {
                Ok(beacongw_wasm::AfterDecision::Pass) => {}
                Ok(beacongw_wasm::AfterDecision::Rewrite(new_content)) => {
                    result.content = vec![rmcp::model::ContentBlock::text(new_content)];
                    result.structured_content = None;
                }
                Err(e) => {
                    warn!(error = %e, "WASM after-call hook failed; returning original response");
                }
            }
        }

        let result = handler.cap_result(result);
        // Log result summary - show content types and approximate sizes
        let content_summary: Vec<String> = result
            .content
            .iter()
            .map(|c| {
                // Content is Annotated<RawContent>, serialize to inspect type
                if let Ok(json) = serde_json::to_value(c) {
                    let content_type = json
                        .get("type")
                        .and_then(|t| t.as_str())
                        .unwrap_or("unknown");
                    match content_type {
                        "text" => {
                            let len = json
                                .get("text")
                                .and_then(|t| t.as_str())
                                .map(|s| s.len())
                                .unwrap_or(0);
                            format!("text({}c)", len)
                        }
                        "image" => {
                            let mime = json.get("mimeType").and_then(|m| m.as_str()).unwrap_or("?");
                            format!("image({})", mime)
                        }
                        "resource" => {
                            let uri = json
                                .get("resource")
                                .and_then(|r| r.get("uri"))
                                .and_then(|u| u.as_str())
                                .unwrap_or("?");
                            format!("resource({})", uri)
                        }
                        _ => content_type.to_string(),
                    }
                } else {
                    "?".to_string()
                }
            })
            .collect();
        debug!(
            tool = %params.name,
            is_error = result.is_error.unwrap_or(false),
            content = ?content_summary,
            "call_tool result"
        );

        Ok(result.into())
    }

    async fn list_prompts(
        &self,
        _params: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, McpError> {
        let oauth_ctx = self
            .get_oauth_context(&context.extensions)
            .map_err(|e| McpError::invalid_params(e.to_string(), None))?;
        let session_id_owned = extract_session_id(&context.extensions);
        self.ensure_roots_probed(
            &context.peer,
            session_id_owned.as_deref(),
            &oauth_ctx.client_id,
        )
        .await;
        let scope = if self.portal.is_some() {
            Some(vec![])
        } else {
            self.scope(&oauth_ctx.client_id)
        };
        let (space_id, feature_set_ids) = self
            .resolve_routing(session_id_owned.as_deref(), &oauth_ctx.client_id)
            .await?;

        let prompts = self
            .services
            .pool_services
            .feature_service
            .get_prompts_for_grants(&space_id.to_string(), &feature_set_ids)
            .await
            .map_err(|e| McpError::internal_error(format!("Failed to get prompts: {}", e), None))?;

        // Convert to MCP Prompt types with qualified names (prefix.prompt_name)
        let mcp_prompts: Vec<Prompt> = prompts
            .iter()
            .filter(|f| scope.as_ref().is_none_or(|ids| ids.contains(&f.server_id)))
            .filter_map(|f| {
                f.raw_json.as_ref().and_then(|json| {
                    let mut prompt: Prompt = serde_json::from_value(json.clone()).ok()?;
                    // Replace name with qualified name (prefix.prompt_name)
                    prompt.name = f.qualified_name();
                    Some(prompt)
                })
            })
            .collect();

        // Log prompt names at DEBUG level
        let prompt_names: Vec<String> = mcp_prompts.iter().map(|p| p.name.to_string()).collect();
        debug!(
            count = mcp_prompts.len(),
            prompts = ?prompt_names,
            "list_prompts"
        );

        Ok(ListPromptsResult::with_all_items(mcp_prompts))
    }

    async fn get_prompt(
        &self,
        params: GetPromptRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, McpError> {
        let oauth_ctx = self
            .get_oauth_context(&context.extensions)
            .map_err(|e| McpError::invalid_params(e.to_string(), None))?;
        let session_id_owned = extract_session_id(&context.extensions);
        // Same init-race bridge as call_tool — keep list==get symmetric.
        self.ensure_roots_probed(
            &context.peer,
            session_id_owned.as_deref(),
            &oauth_ctx.client_id,
        )
        .await;
        let scope = if self.portal.is_some() {
            Some(vec![])
        } else {
            self.scope(&oauth_ctx.client_id)
        };
        let (space_id, feature_set_ids) = self
            .resolve_routing(session_id_owned.as_deref(), &oauth_ctx.client_id)
            .await?;

        // Authorize + route by matching the requested qualified name against
        // the resolved prompt set — the SAME encoding the list path uses
        // (ServerFeature::qualified_name). Guarantees "if it lists, it's
        // callable"; no dependency on the prefix-cache reverse lookup (which
        // could be stale and reject a listed prompt). Mirrors call_tool.
        let authorized_prompts = self
            .services
            .pool_services
            .feature_service
            .get_prompts_for_grants(&space_id.to_string(), &feature_set_ids)
            .await
            .map_err(|e| {
                McpError::internal_error(format!("Failed to verify authorization: {}", e), None)
            })?;

        let mut authorized_prompts = authorized_prompts;
        authorized_prompts.retain(|f| scope.as_ref().is_none_or(|ids| ids.contains(&f.server_id)));
        let matched = match_feature(&authorized_prompts, FeatureType::Prompt, &params.name)
            .map_err(|e| McpError::invalid_params(e.to_string(), None))?;
        let (server_id, prompt_name) = match matched {
            Some(p) => (p.server_id.clone(), p.feature_name.clone()),
            None => {
                return Err(McpError::invalid_params(
                    format!("Prompt '{}' not authorized", params.name),
                    None,
                ));
            }
        };

        self.services
            .startup_orchestrator
            .wake(space_id, &server_id)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        let result_value = self
            .services
            .pool_services
            .pool_service
            .get_prompt(space_id, &server_id, &prompt_name, params.arguments)
            .await
            .map_err(|e| McpError::internal_error(format!("Get prompt failed: {}", e), None))?;

        // Deserialize the Value into GetPromptResult
        let result: GetPromptResult = serde_json::from_value(result_value).map_err(|e| {
            McpError::internal_error(format!("Failed to parse prompt result: {}", e), None)
        })?;

        Ok(result.into())
    }

    async fn list_resources(
        &self,
        _params: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        let oauth_ctx = self
            .get_oauth_context(&context.extensions)
            .map_err(|e| McpError::invalid_params(e.to_string(), None))?;
        let session_id_owned = extract_session_id(&context.extensions);
        self.ensure_roots_probed(
            &context.peer,
            session_id_owned.as_deref(),
            &oauth_ctx.client_id,
        )
        .await;
        let scope = if self.portal.is_some() {
            Some(vec![])
        } else {
            self.scope(&oauth_ctx.client_id)
        };
        let (space_id, feature_set_ids) = self
            .resolve_routing(session_id_owned.as_deref(), &oauth_ctx.client_id)
            .await?;

        let resources = self
            .services
            .pool_services
            .feature_service
            .get_resources_for_grants(&space_id.to_string(), &feature_set_ids)
            .await
            .map_err(|e| {
                McpError::internal_error(format!("Failed to get resources: {}", e), None)
            })?;

        let mcp_resources: Vec<Resource> = resources
            .iter()
            .filter(|f| scope.as_ref().is_none_or(|ids| ids.contains(&f.server_id)))
            .filter_map(|f| {
                f.raw_json
                    .as_ref()
                    .and_then(|json| serde_json::from_value(json.clone()).ok())
            })
            .collect();

        // Log resource URIs at DEBUG level
        let resource_uris: Vec<String> = mcp_resources.iter().map(|r| r.uri.to_string()).collect();
        debug!(
            count = mcp_resources.len(),
            resources = ?resource_uris,
            "list_resources"
        );

        Ok(ListResourcesResult::with_all_items(mcp_resources))
    }

    async fn read_resource(
        &self,
        params: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        let oauth_ctx = self
            .get_oauth_context(&context.extensions)
            .map_err(|e| McpError::invalid_params(e.to_string(), None))?;
        let session_id_owned = extract_session_id(&context.extensions);
        // Same init-race bridge as call_tool — keep list==read symmetric.
        self.ensure_roots_probed(
            &context.peer,
            session_id_owned.as_deref(),
            &oauth_ctx.client_id,
        )
        .await;
        let scope = if self.portal.is_some() {
            Some(vec![])
        } else {
            self.scope(&oauth_ctx.client_id)
        };
        let (space_id, feature_set_ids) = self
            .resolve_routing(session_id_owned.as_deref(), &oauth_ctx.client_id)
            .await?;

        // Authorize + route by matching the requested URI against the resolved
        // resource set (resources are namespaced by URI, so qualified_name ==
        // feature_name == uri). The server_id comes from the matched feature,
        // so a listed resource is always readable. Mirrors call_tool / get_prompt.
        let authorized_resources = self
            .services
            .pool_services
            .feature_service
            .get_resources_for_grants(&space_id.to_string(), &feature_set_ids)
            .await
            .map_err(|e| {
                McpError::internal_error(format!("Failed to verify authorization: {}", e), None)
            })?;

        let mut authorized_resources = authorized_resources;
        authorized_resources
            .retain(|f| scope.as_ref().is_none_or(|ids| ids.contains(&f.server_id)));
        let matched = match_feature(&authorized_resources, FeatureType::Resource, &params.uri)
            .map_err(|e| McpError::invalid_params(e.to_string(), None))?;
        let server_id = match matched {
            Some(r) => r.server_id.clone(),
            None => {
                return Err(McpError::invalid_params(
                    format!("Resource '{}' not authorized", params.uri),
                    None,
                ));
            }
        };

        self.services
            .startup_orchestrator
            .wake(space_id, &server_id)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        let contents_values = self
            .services
            .pool_services
            .pool_service
            .read_resource(space_id, &server_id, &params.uri)
            .await
            .map_err(|e| McpError::internal_error(format!("Read resource failed: {}", e), None))?;

        // Convert Vec<Value> to Vec<ResourceContents>
        let contents: Vec<ResourceContents> = contents_values
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect();

        Ok(ReadResourceResult::new(contents).into())
    }

    /// Override on_custom_request to handle "initialize" with flexible protocol negotiation
    ///
    /// Clients may send newer protocol versions with capability structures we don't recognize.
    /// Instead of failing deserialization, we extract only the required fields and respond
    /// with our maximum supported version, allowing graceful protocol negotiation.
    async fn on_custom_request(
        &self,
        request: CustomRequest,
        context: RequestContext<RoleServer>,
    ) -> Result<CustomResult, McpError> {
        if request.method == "initialize" {
            warn!("[MCP] ⚠️  Initialize came as CustomRequest - protocol version mismatch likely");

            let oauth_ctx = self
                .get_oauth_context(&context.extensions)
                .map_err(|e| McpError::invalid_params(e.to_string(), None))?;

            let params_value = request.params.ok_or_else(|| {
                McpError::invalid_params("Initialize request missing params".to_string(), None)
            })?;

            // Extract client version and info from raw JSON
            let client_version_str = params_value
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");

            let client_info: Option<Implementation> = params_value
                .get("clientInfo")
                .and_then(|v| serde_json::from_value(v.clone()).ok());

            // Use shared negotiation logic
            let negotiated_version = self.negotiate_protocol_version(client_version_str);

            info!(
                client_id = %oauth_ctx.client_id,
                space_id = %oauth_ctx.space_id,
                client_info = ?client_info,
                protocol_version = %negotiated_version,
                "[MCP] 🔌 Client initializing with flexible negotiation"
            );

            // Build response using shared logic
            let result = self.build_initialize_result(negotiated_version, &oauth_ctx.client_id);

            match serde_json::to_value(result) {
                Ok(json) => return Ok(CustomResult::new(json)),
                Err(e) => {
                    return Err(McpError::internal_error(
                        format!("Failed to serialize initialize result: {}", e),
                        None,
                    ))
                }
            }
        }

        // For other custom requests, return method not found
        Err(McpError::new(
            ErrorCode::METHOD_NOT_FOUND,
            request.method,
            None,
        ))
    }
}
