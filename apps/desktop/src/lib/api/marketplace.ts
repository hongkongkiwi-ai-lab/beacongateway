import { invoke } from '@tauri-apps/api/core';

export type PermissionPolicy = 'allowed' | 'approval' | 'disabled';

export type AccountScope = 'personal' | 'work' | { custom: string };

export type ConnectorFamily =
  | 'google_workspace'
  | 'development'
  | 'infrastructure'
  | 'communication'
  | 'knowledge'
  | 'business'
  | 'search_and_data'
  | 'personal';

export type SupportTier =
  | 'official_mcp'
  | 'api_connector'
  | 'local_helper'
  | 'community';

export interface CapabilityPermissions {
  read: PermissionPolicy;
  write: PermissionPolicy;
  delete: PermissionPolicy;
  overrides?: Record<string, PermissionPolicy>;
}

export interface ConnectorAuth {
  type: 'none' | 'oauth2' | 'api_key' | 'bearer' | 'basic';
  scopes?: string[];
  header_name?: string;
  header_prefix?: string;
  env_var?: string;
  obtain_url?: string;
  instructions?: string;
  requires_approval_protocol?: boolean;
}

export interface ConnectorDefinition {
  id: string;
  name: string;
  provider: string;
  family: ConnectorFamily;
  category: string;
  description: string;
  icon?: string;
  support_tier: SupportTier;
  transport: {
    type: 'mcp' | 'local_mcp' | 'rest' | 'wasm';
    url?: string;
    base_url?: string;
    command?: string;
  };
  auth: ConnectorAuth;
  capabilities: string[];
  default_permissions: CapabilityPermissions;
  homepage_url?: string;
  tags: string[];
  featured: boolean;
}

export interface InstalledAccountSummary {
  server_id: string;
  name: string;
  enabled: boolean;
  oauth_connected: boolean;
  account_label?: string;
  account_scope: AccountScope;
  permissions: CapabilityPermissions;
}

export interface MarketplaceConnectorItem {
  connector: ConnectorDefinition;
  installed_count: number;
  accounts: InstalledAccountSummary[];
}

export interface FamilyOption {
  id: ConnectorFamily;
  label: string;
}

export interface MarketplaceCatalogResponse {
  version: string;
  total: number;
  space_id: string;
  families: FamilyOption[];
  connectors: MarketplaceConnectorItem[];
}

export interface InstallConnectorRequest {
  space_id: string;
  connector_id: string;
  account_label?: string;
  credential?: string;
  extra_headers?: Record<string, string>;
  account_scope?: AccountScope;
  permissions?: CapabilityPermissions;
  enable?: boolean;
}

export interface SetConnectorPermissionsRequest {
  server_id: string;
  connector_id?: string;
  account_label?: string;
  account_scope?: AccountScope;
  permissions: CapabilityPermissions;
}

export interface ImportOpenApiRequest {
  space_id: string;
  spec?: string;
  spec_url?: string;
  base_url?: string;
  server_id?: string;
  name?: string;
  credential?: string;
  header_name?: string;
  header_prefix?: string;
  account_label?: string;
  account_scope?: AccountScope;
  permissions?: CapabilityPermissions;
  max_operations?: number;
  dry_run?: boolean;
}

export interface ImportOpenApiResponse {
  dry_run: boolean;
  title: string;
  base_url: string;
  operations_count: number;
  warnings: string[];
  server_id?: string;
}

export async function listConnectorCatalog(params: {
  spaceId: string;
  query?: string;
  family?: string;
  tier?: string;
}): Promise<MarketplaceCatalogResponse> {
  return invoke('list_connector_catalog', {
    spaceId: params.spaceId,
    query: params.query || null,
    family: params.family && params.family !== 'all' ? params.family : null,
    tier: params.tier && params.tier !== 'all' ? params.tier : null,
  });
}

export async function installConnectorFromCatalog(
  request: InstallConnectorRequest
): Promise<{ server_id: string; connector_id: string }> {
  return invoke('install_connector_from_catalog', { request });
}

export async function setConnectorPermissions(
  request: SetConnectorPermissionsRequest
): Promise<void> {
  return invoke('set_connector_permissions', { request });
}

export async function deleteConnectorPermissions(serverId: string): Promise<boolean> {
  return invoke('delete_connector_permissions', { serverId });
}

export async function importOpenApiConnector(
  request: ImportOpenApiRequest
): Promise<ImportOpenApiResponse> {
  return invoke('import_openapi_connector', { request });
}
