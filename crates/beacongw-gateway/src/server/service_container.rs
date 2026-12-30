//! Service Container - holds all initialized services
//!
//! Follows Inversion of Control pattern - services are created once
//! and reused throughout the application lifecycle.

use std::sync::Arc;

use crate::pool::{PoolServices, ServerManager, ServiceFactory};
use crate::services::{
    meta_tools, ApprovalBroker, AuthorizationService, ClientMetadataService,
    FeatureSetResolverService, GrantService, MetaToolRegistry, PrefixCacheService,
    SessionRootsRegistry, SpaceResolverService,
};
use beacongw_core::DomainEvent;

use super::{dependencies::GatewayDependencies, GatewayState, StartupOrchestrator};

/// Container for all Gateway services
///
/// Follows Single Responsibility - only holds service references,
/// doesn't create or manage them.
/// Follows Dependency Injection - services are created once and injected
#[derive(Clone)]
pub struct ServiceContainer {
    /// All pool-related services
    pub pool_services: PoolServices,

    /// Server manager for event-driven connection orchestration
    pub server_manager: Arc<ServerManager>,

    /// Startup orchestrator for initialization tasks
    pub startup_orchestrator: Arc<StartupOrchestrator>,

    /// Authorization service for checking client permissions (SRP)
    pub authorization_service: Arc<AuthorizationService>,

    /// FeatureSet resolver v2 (pin > workspace > space-active).
    pub feature_set_resolver: Arc<FeatureSetResolverService>,

    /// Registry of per-session workspace roots (populated from MCP `roots/list`).
    pub session_roots: Arc<SessionRootsRegistry>,

    /// Broker that asks the desktop UI for user approval on meta-tool writes.
    /// Shared with the Tauri layer so it can attach a publisher + respond.
    pub approval_broker: Arc<ApprovalBroker>,

    /// Built-in `beacongw_*` meta tools advertised alongside backend tools.
    pub meta_tool_registry: Arc<MetaToolRegistry>,

    /// Space resolver for determining client's active space (SRP)
    pub space_resolver_service: Arc<SpaceResolverService>,

    /// Prefix cache service for tool name qualification (SRP)
    pub prefix_cache_service: Arc<PrefixCacheService>,

    /// Client metadata service for OAuth client information
    pub client_metadata_service: Arc<ClientMetadataService>,

    /// Grant service for centralized grant management with auto-notifications (SRP + DRY)
    pub grant_service: Arc<GrantService>,

    /// Gateway state (for accessing base_url, JWT secret, etc.)
    pub gateway_state: Arc<tokio::sync::RwLock<GatewayState>>,

    /// Gateway dependencies (for accessing repositories, etc.)
    pub dependencies: GatewayDependencies,
}

impl ServiceContainer {
    /// Initialize all services from dependencies
    ///
    /// Follows Dependency Injection - creates services by wiring dependencies together.
    pub fn initialize(
        deps: &GatewayDependencies,
        domain_event_tx: tokio::sync::broadcast::Sender<DomainEvent>,
        gateway_state: Arc<tokio::sync::RwLock<GatewayState>>,
    ) -> Self {
        // Create prefix cache service with dependencies
        let prefix_cache_service = Arc::new(PrefixCacheService::new().with_dependencies(
            deps.installed_server_repo.clone(),
            deps.server_discovery.clone(),
        ));

        // Create pool services using factory (pass event_tx and prefix_cache)
        let pool_services = ServiceFactory::create_pool_services(
            deps,
            domain_event_tx.clone(),
            prefix_cache_service.clone(),
        );

        // Extract server_manager before moving pool_services
        let server_manager = pool_services.server_manager.clone();

        // Create startup orchestrator
        let startup_orchestrator = Arc::new(StartupOrchestrator::new(
            pool_services.pool_service.clone(),
            server_manager.clone(),
            deps.clone(),
            prefix_cache_service.clone(),
        ));

        // Resolver — workspace-root-driven. AuthorizationService delegates
        // here; the old per-client pin path is gone (see v2 migration
        // journey in beacongw.space/diagrams/workppace-root-session/).
        let session_roots = SessionRootsRegistry::new();
        let feature_set_resolver = Arc::new(FeatureSetResolverService::new(
            deps.space_repo.clone(),
            deps.workspace_binding_repo.clone(),
            session_roots.clone(),
            deps.inbound_client_repo.clone(),
            deps.feature_set_repo.clone(),
            deps.space_base_dir_repo.clone(),
        ));

        // Authorization service is now a thin adapter over the resolver.
        let authorization_service =
            Arc::new(AuthorizationService::new(feature_set_resolver.clone()));

        // Approval broker for meta-tool writes. Publisher is attached later
        // by the Tauri layer; until then, writes return `approval_required`.
        let approval_broker = Arc::new(ApprovalBroker::new());

        // Registry of built-in `beacongw_*` meta tools (introspection + self-management +
        // in-chat connector discovery, connection links, and parallel execution).
        let meta_tool_registry =
            meta_tools::build_registry_with_context(meta_tools::MetaToolContext {
                client_repo: deps.inbound_mcp_client_repo.clone(),
                space_repo: deps.space_repo.clone(),
                feature_set_repo: deps.feature_set_repo.clone(),
                binding_repo: deps.workspace_binding_repo.clone(),
                server_feature_repo: deps.feature_repo.clone(),
                resolver: feature_set_resolver.clone(),
                feature_service: pool_services.feature_service.clone(),
                session_roots: session_roots.clone(),
                approval_broker: approval_broker.clone(),
                domain_event_tx: domain_event_tx.clone(),
                settings_repo: deps.settings_repo.clone(),
                builtin_config_repo: Some(deps.builtin_config_repo.clone()),
                installed_server_repo: Some(deps.installed_server_repo.clone()),
                server_manager: Some(server_manager.clone()),
                routing_service: Some(pool_services.routing_service.clone()),
                gateway_state: Some(gateway_state.clone()),
            });

        // Space resolver — currently just exposes the active Space, but
        // keeps a stable seam for future session-targeted routing.
        let space_resolver_service = Arc::new(SpaceResolverService::new(deps.space_repo.clone()));

        // Create client metadata service
        let client_metadata_service = deps.client_metadata_service.clone();

        // Feature-set change broadcaster — emits FeatureSetMembersChanged so
        // the MCP notifier can fan list_changed out to every peer that
        // resolves into the affected set.
        let grant_service = Arc::new(GrantService::new(
            deps.inbound_client_repo.clone(),
            deps.feature_set_repo.clone(),
            domain_event_tx.clone(),
        ));

        Self {
            pool_services,
            server_manager,
            startup_orchestrator,
            authorization_service,
            feature_set_resolver,
            session_roots,
            approval_broker,
            meta_tool_registry,
            space_resolver_service,
            prefix_cache_service,
            client_metadata_service,
            grant_service,
            gateway_state,
            dependencies: deps.clone(),
        }
    }
}
