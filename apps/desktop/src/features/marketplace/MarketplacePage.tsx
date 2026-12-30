/**
 * Application Marketplace & Per-Account Permissions UI.
 *
 * Lets users browse BeaconGW's built-in 67+ connector catalog (Google Workspace,
 * GitHub, Linear, Instabox, Phase Secrets, Cloudflare, Supabase, etc.), install
 * multiple accounts per connector (Personal / Work) with one-click setup,
 * configure per-account Read/Write/Delete permissions layered on top of OAuth
 * scopes, and import any OpenAPI 3.x REST API as a native MCP connector.
 */

import { useCallback, useEffect, useMemo, useState } from 'react';
import { Button, Input, PageHeader, ToastContainer, useToast } from '@beacongw/ui';
import {
  CheckCircle2,
  ExternalLink,
  FileCode2,
  Loader2,
  Plus,
  Search,
  Shield,
  ShieldAlert,
  ShieldCheck,
  ShieldOff,
  Store,
  X,
} from 'lucide-react';
import {
  type AccountScope,
  type CapabilityPermissions,
  type ImportOpenApiResponse,
  type InstalledAccountSummary,
  type MarketplaceCatalogResponse,
  type MarketplaceConnectorItem,
  type PermissionPolicy,
  type SupportTier,
  importOpenApiConnector,
  installConnectorFromCatalog,
  listConnectorCatalog,
  setConnectorPermissions,
} from '@/lib/api/marketplace';
import { useDefaultSpace, useViewSpace } from '@/stores';

const TIER_LABELS: Record<SupportTier, string> = {
  official_mcp: 'Official MCP',
  api_connector: 'API Connector',
  local_helper: 'Local Helper',
  community: 'Community',
};

const POLICY_OPTIONS: { value: PermissionPolicy; label: string }[] = [
  { value: 'allowed', label: 'Allowed' },
  { value: 'approval', label: 'Require Approval' },
  { value: 'disabled', label: 'Disabled' },
];

function policyBadgeClass(policy: PermissionPolicy): string {
  switch (policy) {
    case 'allowed':
      return 'bg-emerald-500/10 text-emerald-600 dark:text-emerald-400 border-emerald-500/20';
    case 'approval':
      return 'bg-amber-500/10 text-amber-600 dark:text-amber-400 border-amber-500/20';
    case 'disabled':
      return 'bg-rose-500/10 text-rose-600 dark:text-rose-400 border-rose-500/20';
  }
}

function PolicyIcon({ policy }: { policy: PermissionPolicy }) {
  if (policy === 'allowed') return <ShieldCheck className="h-3.5 w-3.5" />;
  if (policy === 'approval') return <ShieldAlert className="h-3.5 w-3.5" />;
  return <ShieldOff className="h-3.5 w-3.5" />;
}

function scopeToString(scope: AccountScope): 'personal' | 'work' {
  return scope === 'work' ? 'work' : 'personal';
}

export function MarketplacePage() {
  const { toasts, success, error, dismiss } = useToast();
  const viewSpace = useViewSpace();
  const defaultSpace = useDefaultSpace();
  const space = viewSpace ?? defaultSpace;
  const spaceId = space?.id ?? null;

  const [catalog, setCatalog] = useState<MarketplaceCatalogResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [query, setQuery] = useState('');
  const [family, setFamily] = useState<string>('all');
  const [tier, setTier] = useState<string>('all');
  const [connectedOnly, setConnectedOnly] = useState(false);

  // Modals
  const [connectTarget, setConnectTarget] = useState<MarketplaceConnectorItem | null>(null);
  const [permTarget, setPermTarget] = useState<{
    item: MarketplaceConnectorItem;
    account: InstalledAccountSummary;
  } | null>(null);
  const [showOpenApiModal, setShowOpenApiModal] = useState(false);

  const loadCatalog = useCallback(async () => {
    if (!spaceId) return;
    setLoading(true);
    try {
      const res = await listConnectorCatalog({
        spaceId,
        query: query.trim() || undefined,
        family,
        tier,
      });
      setCatalog(res);
    } catch (e) {
      error('Failed to load marketplace catalog', String(e));
    } finally {
      setLoading(false);
    }
  }, [spaceId, query, family, tier, error]);

  useEffect(() => {
    const t = setTimeout(() => {
      void loadCatalog();
    }, 150);
    return () => clearTimeout(t);
  }, [loadCatalog]);

  const visibleConnectors = useMemo(() => {
    const items = catalog?.connectors ?? [];
    return connectedOnly ? items.filter((c) => c.installed_count > 0) : items;
  }, [catalog, connectedOnly]);

  const totalConnectedAccounts = useMemo(
    () => (catalog?.connectors ?? []).reduce((acc, c) => acc + c.installed_count, 0),
    [catalog]
  );

  return (
    <div className="flex h-full flex-col overflow-hidden bg-[rgb(var(--bg))]">
      <ToastContainer toasts={toasts} onClose={dismiss} />

      <div className="border-b border-[rgb(var(--border))] px-6 py-4">
        <PageHeader
          title="App Marketplace"
          subtitle="Connect official MCP apps, REST APIs, and local tools with per-account Read / Write / Delete permissions."
          actions={
            <Button
              variant="secondary"
              size="sm"
              onClick={() => setShowOpenApiModal(true)}
              disabled={!spaceId}
            >
              <FileCode2 className="mr-1.5 h-4 w-4" />
              Import OpenAPI
            </Button>
          }
        />

        {/* Stats + Search + Tier Filter */}
        <div className="mt-4 flex flex-wrap items-center gap-3">
          <div className="relative min-w-[240px] flex-1">
            <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-[rgb(var(--muted))]" />
            <Input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Search apps or tasks (e.g. gmail, linear issues, secrets, postgres)…"
              className="pl-9"
            />
          </div>

          <select
            aria-label="Support tier"
            value={tier}
            onChange={(e) => setTier(e.target.value)}
            className="h-9 rounded-lg border border-[rgb(var(--border))] bg-[rgb(var(--surface))] px-3 text-xs text-[rgb(var(--foreground))]"
          >
            <option value="all">All tiers</option>
            <option value="official_mcp">Official MCP</option>
            <option value="api_connector">API Connector</option>
            <option value="local_helper">Local Helper</option>
            <option value="community">Community</option>
          </select>

          <button
            type="button"
            onClick={() => setConnectedOnly((v) => !v)}
            className={`h-9 rounded-lg border px-3 text-xs font-medium transition-colors ${
              connectedOnly
                ? 'border-[rgb(var(--accent))] bg-[rgb(var(--accent))]/10 text-[rgb(var(--accent))]'
                : 'border-[rgb(var(--border))] bg-[rgb(var(--surface))] text-[rgb(var(--muted))] hover:text-[rgb(var(--foreground))]'
            }`}
          >
            Connected ({totalConnectedAccounts})
          </button>
        </div>

        {/* Family pills */}
        <div className="mt-3 flex flex-wrap gap-1.5">
          <button
            type="button"
            onClick={() => setFamily('all')}
            className={`rounded-full px-3 py-1 text-xs font-medium transition-colors ${
              family === 'all'
                ? 'bg-[rgb(var(--foreground))] text-[rgb(var(--bg))]'
                : 'bg-[rgb(var(--surface))] text-[rgb(var(--muted))] hover:text-[rgb(var(--foreground))]'
            }`}
          >
            All ({catalog?.total ?? 0})
          </button>
          {(catalog?.families ?? []).map((f) => (
            <button
              key={f.id}
              type="button"
              onClick={() => setFamily(f.id)}
              className={`rounded-full px-3 py-1 text-xs font-medium transition-colors ${
                family === f.id
                  ? 'bg-[rgb(var(--foreground))] text-[rgb(var(--bg))]'
                  : 'bg-[rgb(var(--surface))] text-[rgb(var(--muted))] hover:text-[rgb(var(--foreground))]'
              }`}
            >
              {f.label}
            </button>
          ))}
        </div>
      </div>

      {/* Catalog Grid */}
      <div className="flex-1 overflow-y-auto px-6 py-5">
        {loading && !catalog ? (
          <div className="flex h-48 items-center justify-center text-sm text-[rgb(var(--muted))]">
            <Loader2 className="mr-2 h-4 w-4 animate-spin" />
            Loading connector catalog…
          </div>
        ) : visibleConnectors.length === 0 ? (
          <div className="flex h-48 flex-col items-center justify-center text-center text-sm text-[rgb(var(--muted))]">
            <Store className="mb-2 h-8 w-8 opacity-40" />
            <p>No connectors match your filters.</p>
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
            {visibleConnectors.map((item) => {
              const { connector, accounts, installed_count } = item;
              return (
                <div
                  key={connector.id}
                  className="flex flex-col justify-between rounded-xl border border-[rgb(var(--border))] bg-[rgb(var(--surface))] p-4 transition-colors hover:border-[rgb(var(--foreground))]/20"
                >
                  <div>
                    <div className="flex items-start justify-between gap-2">
                      <div className="min-w-0">
                        <div className="flex items-center gap-2">
                          <h3 className="truncate text-sm font-semibold text-[rgb(var(--foreground))]">
                            {connector.name}
                          </h3>
                          {installed_count > 0 && (
                            <span className="inline-flex items-center gap-1 rounded-full bg-emerald-500/10 px-2 py-0.5 text-[10px] font-medium text-emerald-600 dark:text-emerald-400">
                              <CheckCircle2 className="h-3 w-3" />
                              {installed_count}
                            </span>
                          )}
                        </div>
                        <p className="mt-0.5 text-xs text-[rgb(var(--muted))]">
                          {connector.provider} · {TIER_LABELS[connector.support_tier]} ·{' '}
                          {connector.transport.type.toUpperCase()}
                        </p>
                      </div>
                      <Button
                        size="sm"
                        variant={installed_count > 0 ? 'secondary' : 'primary'}
                        onClick={() => setConnectTarget(item)}
                      >
                        <Plus className="mr-1 h-3.5 w-3.5" />
                        {installed_count > 0 ? 'Add account' : 'Connect'}
                      </Button>
                    </div>

                    <p className="mt-2.5 line-clamp-2 text-xs leading-relaxed text-[rgb(var(--muted))]">
                      {connector.description}
                    </p>

                    {connector.capabilities.length > 0 && (
                      <div className="mt-3 flex flex-wrap gap-1">
                        {connector.capabilities.slice(0, 4).map((cap) => (
                          <span
                            key={cap}
                            className="rounded bg-[rgb(var(--bg))] px-1.5 py-0.5 text-[10px] text-[rgb(var(--muted))]"
                          >
                            {cap}
                          </span>
                        ))}
                      </div>
                    )}
                  </div>

                  {/* Connected Accounts + Per-Account Permissions */}
                  {accounts.length > 0 && (
                    <div className="mt-4 space-y-1.5 border-t border-[rgb(var(--border))] pt-3">
                      {accounts.map((acc) => (
                        <div
                          key={acc.server_id}
                          className="flex items-center justify-between gap-2 rounded-lg bg-[rgb(var(--bg))] px-2.5 py-1.5 text-xs"
                        >
                          <div className="min-w-0">
                            <div className="truncate font-medium text-[rgb(var(--foreground))]">
                              {acc.account_label || acc.server_id}
                              <span className="ml-1.5 rounded bg-[rgb(var(--surface))] px-1.5 py-0.5 text-[10px] capitalize text-[rgb(var(--muted))]">
                                {scopeToString(acc.account_scope)}
                              </span>
                            </div>
                            <div className="mt-1 flex flex-wrap gap-1">
                              {(['read', 'write', 'delete'] as const).map((k) => (
                                <span
                                  key={k}
                                  className={`inline-flex items-center gap-0.5 rounded border px-1.5 py-0.5 text-[10px] capitalize ${policyBadgeClass(
                                    acc.permissions[k]
                                  )}`}
                                >
                                  <PolicyIcon policy={acc.permissions[k]} />
                                  {k}: {acc.permissions[k]}
                                </span>
                              ))}
                            </div>
                          </div>
                          <Button
                            size="sm"
                            variant="ghost"
                            onClick={() => setPermTarget({ item, account: acc })}
                            title="Edit account permissions"
                          >
                            <Shield className="h-3.5 w-3.5" />
                          </Button>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* Connect / Add Account Modal */}
      {connectTarget && spaceId && (
        <ConnectModal
          spaceId={spaceId}
          item={connectTarget}
          onClose={() => setConnectTarget(null)}
          onSuccess={(msg) => {
            success('Connector installed', msg);
            setConnectTarget(null);
            void loadCatalog();
          }}
          onError={(msg) => error('Install failed', msg)}
        />
      )}

      {/* Edit Permissions Modal */}
      {permTarget && (
        <PermissionsModal
          item={permTarget.item}
          account={permTarget.account}
          onClose={() => setPermTarget(null)}
          onSuccess={(msg) => {
            success('Permissions updated', msg);
            setPermTarget(null);
            void loadCatalog();
          }}
          onError={(msg) => error('Failed to save permissions', msg)}
        />
      )}

      {/* Import OpenAPI Modal */}
      {showOpenApiModal && spaceId && (
        <OpenApiImportModal
          spaceId={spaceId}
          onClose={() => setShowOpenApiModal(false)}
          onSuccess={(msg) => {
            success('OpenAPI connector imported', msg);
            setShowOpenApiModal(false);
            void loadCatalog();
          }}
          onError={(msg) => error('OpenAPI import failed', msg)}
        />
      )}
    </div>
  );
}

function PermissionGrid({
  value,
  onChange,
}: {
  value: CapabilityPermissions;
  onChange: (next: CapabilityPermissions) => void;
}) {
  return (
    <div className="grid grid-cols-3 gap-2">
      {(['read', 'write', 'delete'] as const).map((cap) => (
        <label key={cap} className="block text-xs">
          <span className="mb-1 block font-medium capitalize text-[rgb(var(--foreground))]">
            {cap}
          </span>
          <select
            value={value[cap]}
            onChange={(e) =>
              onChange({ ...value, [cap]: e.target.value as PermissionPolicy })
            }
            className="w-full rounded-lg border border-[rgb(var(--border))] bg-[rgb(var(--bg))] px-2 py-1.5 text-xs text-[rgb(var(--foreground))]"
          >
            {POLICY_OPTIONS.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </select>
        </label>
      ))}
    </div>
  );
}

function ConnectModal({
  spaceId,
  item,
  onClose,
  onSuccess,
  onError,
}: {
  spaceId: string;
  item: MarketplaceConnectorItem;
  onClose: () => void;
  onSuccess: (msg: string) => void;
  onError: (msg: string) => void;
}) {
  const { connector } = item;
  const needsKey = ['api_key', 'bearer', 'basic'].includes(connector.auth.type);
  const [accountLabel, setAccountLabel] = useState(
    item.installed_count > 0 ? 'Work' : 'Personal'
  );
  const [accountScope, setAccountScope] = useState<'personal' | 'work'>(
    item.installed_count > 0 ? 'work' : 'personal'
  );
  const [credential, setCredential] = useState('');
  const [permissions, setPermissions] = useState<CapabilityPermissions>(
    connector.default_permissions
  );
  const [submitting, setSubmitting] = useState(false);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSubmitting(true);
    try {
      const res = await installConnectorFromCatalog({
        space_id: spaceId,
        connector_id: connector.id,
        account_label: accountLabel.trim() || undefined,
        credential: credential.trim() || undefined,
        account_scope: accountScope,
        permissions,
        enable: true,
      });
      onSuccess(`${connector.name} (${res.server_id}) is ready.`);
    } catch (err) {
      onError(String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
      <form
        onSubmit={handleSubmit}
        className="w-full max-w-md rounded-xl border border-[rgb(var(--border))] bg-[rgb(var(--surface))] p-5 shadow-xl"
      >
        <div className="flex items-start justify-between">
          <div>
            <h2 className="text-base font-semibold text-[rgb(var(--foreground))]">
              {item.installed_count > 0 ? 'Add account — ' : 'Connect '}
              {connector.name}
            </h2>
            <p className="mt-0.5 text-xs text-[rgb(var(--muted))]">
              {connector.provider} · {TIER_LABELS[connector.support_tier]}
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="text-[rgb(var(--muted))] hover:text-[rgb(var(--foreground))]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="mt-4 space-y-3">
          <div className="grid grid-cols-2 gap-3">
            <label className="block text-xs">
              <span className="mb-1 block font-medium text-[rgb(var(--foreground))]">
                Account Label
              </span>
              <Input
                value={accountLabel}
                onChange={(e) => setAccountLabel(e.target.value)}
                placeholder="Personal or Work"
              />
            </label>
            <label className="block text-xs">
              <span className="mb-1 block font-medium text-[rgb(var(--foreground))]">
                Account Scope
              </span>
              <select
                value={accountScope}
                onChange={(e) => setAccountScope(e.target.value as 'personal' | 'work')}
                className="h-9 w-full rounded-lg border border-[rgb(var(--border))] bg-[rgb(var(--bg))] px-2.5 text-xs text-[rgb(var(--foreground))]"
              >
                <option value="personal">Personal</option>
                <option value="work">Work</option>
              </select>
            </label>
          </div>

          {needsKey && (
            <label className="block text-xs">
              <div className="mb-1 flex items-center justify-between">
                <span className="font-medium text-[rgb(var(--foreground))]">
                  {connector.auth.header_name || connector.auth.env_var || 'API Key / Token'}
                </span>
                {connector.auth.obtain_url && (
                  <a
                    href={connector.auth.obtain_url}
                    target="_blank"
                    rel="noreferrer"
                    className="inline-flex items-center gap-1 text-[rgb(var(--accent))] hover:underline"
                  >
                    Get key <ExternalLink className="h-3 w-3" />
                  </a>
                )}
              </div>
              <Input
                type="password"
                value={credential}
                onChange={(e) => setCredential(e.target.value)}
                placeholder="Paste secret token…"
              />
            </label>
          )}

          {connector.auth.instructions && (
            <p className="rounded-lg bg-[rgb(var(--bg))] p-2.5 text-xs text-[rgb(var(--muted))]">
              {connector.auth.instructions}
            </p>
          )}

          <div className="pt-1">
            <p className="mb-2 text-xs font-medium text-[rgb(var(--foreground))]">
              Per-Account Permissions (enforced at gateway)
            </p>
            <PermissionGrid value={permissions} onChange={setPermissions} />
          </div>
        </div>

        <div className="mt-5 flex justify-end gap-2">
          <Button type="button" variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" disabled={submitting}>
            {submitting && <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" />}
            Install & Enable
          </Button>
        </div>
      </form>
    </div>
  );
}

function PermissionsModal({
  item,
  account,
  onClose,
  onSuccess,
  onError,
}: {
  item: MarketplaceConnectorItem;
  account: InstalledAccountSummary;
  onClose: () => void;
  onSuccess: (msg: string) => void;
  onError: (msg: string) => void;
}) {
  const [accountLabel, setAccountLabel] = useState(account.account_label || '');
  const [accountScope, setAccountScope] = useState<'personal' | 'work'>(
    scopeToString(account.account_scope)
  );
  const [permissions, setPermissions] = useState<CapabilityPermissions>(
    account.permissions
  );
  const [saving, setSaving] = useState(false);

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    try {
      await setConnectorPermissions({
        server_id: account.server_id,
        connector_id: item.connector.id,
        account_label: accountLabel.trim() || undefined,
        account_scope: accountScope,
        permissions,
      });
      onSuccess(`Saved permissions for ${account.server_id}.`);
    } catch (err) {
      onError(String(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
      <form
        onSubmit={handleSave}
        className="w-full max-w-md rounded-xl border border-[rgb(var(--border))] bg-[rgb(var(--surface))] p-5 shadow-xl"
      >
        <div className="flex items-start justify-between">
          <div>
            <h2 className="text-base font-semibold text-[rgb(var(--foreground))]">
              Permissions — {item.connector.name}
            </h2>
            <p className="mt-0.5 text-xs text-[rgb(var(--muted))]">
              Server ID: {account.server_id}
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="text-[rgb(var(--muted))] hover:text-[rgb(var(--foreground))]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="mt-4 space-y-3">
          <div className="grid grid-cols-2 gap-3">
            <label className="block text-xs">
              <span className="mb-1 block font-medium text-[rgb(var(--foreground))]">
                Account Label
              </span>
              <Input
                value={accountLabel}
                onChange={(e) => setAccountLabel(e.target.value)}
                placeholder="Personal or Work"
              />
            </label>
            <label className="block text-xs">
              <span className="mb-1 block font-medium text-[rgb(var(--foreground))]">
                Account Scope
              </span>
              <select
                value={accountScope}
                onChange={(e) => setAccountScope(e.target.value as 'personal' | 'work')}
                className="h-9 w-full rounded-lg border border-[rgb(var(--border))] bg-[rgb(var(--bg))] px-2.5 text-xs text-[rgb(var(--foreground))]"
              >
                <option value="personal">Personal</option>
                <option value="work">Work</option>
              </select>
            </label>
          </div>

          <PermissionGrid value={permissions} onChange={setPermissions} />

          <p className="text-[11px] text-[rgb(var(--muted))]">
            BeaconGW enforces these Read / Write / Delete policies on top of upstream OAuth
            scopes before any tool call executes.
          </p>
        </div>

        <div className="mt-5 flex justify-end gap-2">
          <Button type="button" variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" disabled={saving}>
            {saving && <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" />}
            Save Permissions
          </Button>
        </div>
      </form>
    </div>
  );
}

function OpenApiImportModal({
  spaceId,
  onClose,
  onSuccess,
  onError,
}: {
  spaceId: string;
  onClose: () => void;
  onSuccess: (msg: string) => void;
  onError: (msg: string) => void;
}) {
  const [specUrl, setSpecUrl] = useState('');
  const [specRaw, setSpecRaw] = useState('');
  const [baseUrl, setBaseUrl] = useState('');
  const [serverId, setServerId] = useState('');
  const [credential, setCredential] = useState('');
  const [headerName, setHeaderName] = useState('Authorization');
  const [headerPrefix, setHeaderPrefix] = useState('Bearer ');
  const [preview, setPreview] = useState<ImportOpenApiResponse | null>(null);
  const [busy, setBusy] = useState(false);

  const runImport = async (dryRun: boolean) => {
    setBusy(true);
    try {
      const res = await importOpenApiConnector({
        space_id: spaceId,
        spec_url: specUrl.trim() || undefined,
        spec: specRaw.trim() || undefined,
        base_url: baseUrl.trim() || undefined,
        server_id: serverId.trim() || undefined,
        credential: credential.trim() || undefined,
        header_name: headerName.trim() || undefined,
        header_prefix: headerPrefix,
        dry_run: dryRun,
      });
      if (dryRun) {
        setPreview(res);
      } else {
        onSuccess(
          `${res.title} (${res.server_id}) imported with ${res.operations_count} REST tools.`
        );
      }
    } catch (err) {
      onError(String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
      <div className="w-full max-w-lg rounded-xl border border-[rgb(var(--border))] bg-[rgb(var(--surface))] p-5 shadow-xl">
        <div className="flex items-start justify-between">
          <div>
            <h2 className="text-base font-semibold text-[rgb(var(--foreground))]">
              Import OpenAPI 3.x REST Connector
            </h2>
            <p className="mt-0.5 text-xs text-[rgb(var(--muted))]">
              Turns any OpenAPI 3.x JSON or YAML spec into a native in-process MCP server.
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="text-[rgb(var(--muted))] hover:text-[rgb(var(--foreground))]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="mt-4 space-y-3">
          <label className="block text-xs">
            <span className="mb-1 block font-medium text-[rgb(var(--foreground))]">
              OpenAPI Spec URL (optional if pasting below)
            </span>
            <Input
              value={specUrl}
              onChange={(e) => setSpecUrl(e.target.value)}
              placeholder="https://api.example.com/openapi.json"
            />
          </label>

          <label className="block text-xs">
            <span className="mb-1 block font-medium text-[rgb(var(--foreground))]">
              Or Paste OpenAPI 3.x JSON / YAML
            </span>
            <textarea
              rows={5}
              value={specRaw}
              onChange={(e) => setSpecRaw(e.target.value)}
              placeholder='{"openapi": "3.0.3", "info": {"title": "My API"}, ...}'
              className="w-full rounded-lg border border-[rgb(var(--border))] bg-[rgb(var(--bg))] p-2.5 font-mono text-xs text-[rgb(var(--foreground))]"
            />
          </label>

          <div className="grid grid-cols-2 gap-3">
            <label className="block text-xs">
              <span className="mb-1 block font-medium text-[rgb(var(--foreground))]">
                Base URL override (optional)
              </span>
              <Input
                value={baseUrl}
                onChange={(e) => setBaseUrl(e.target.value)}
                placeholder="https://api.example.com/v1"
              />
            </label>
            <label className="block text-xs">
              <span className="mb-1 block font-medium text-[rgb(var(--foreground))]">
                Server ID (optional)
              </span>
              <Input
                value={serverId}
                onChange={(e) => setServerId(e.target.value)}
                placeholder="my-internal-api"
              />
            </label>
          </div>

          <div className="grid grid-cols-3 gap-2">
            <label className="block text-xs">
              <span className="mb-1 block font-medium text-[rgb(var(--foreground))]">
                Auth Header
              </span>
              <Input
                value={headerName}
                onChange={(e) => setHeaderName(e.target.value)}
              />
            </label>
            <label className="block text-xs">
              <span className="mb-1 block font-medium text-[rgb(var(--foreground))]">
                Prefix
              </span>
              <Input
                value={headerPrefix}
                onChange={(e) => setHeaderPrefix(e.target.value)}
              />
            </label>
            <label className="block text-xs">
              <span className="mb-1 block font-medium text-[rgb(var(--foreground))]">
                API Key / Token
              </span>
              <Input
                type="password"
                value={credential}
                onChange={(e) => setCredential(e.target.value)}
                placeholder="Optional"
              />
            </label>
          </div>

          {preview && (
            <div className="rounded-lg border border-emerald-500/30 bg-emerald-500/10 p-3 text-xs text-emerald-700 dark:text-emerald-300">
              <div className="font-medium">
                Parsed &ldquo;{preview.title}&rdquo; — {preview.operations_count} tools ready
              </div>
              <div className="mt-0.5 text-[11px] opacity-80">Base URL: {preview.base_url}</div>
              {preview.warnings.length > 0 && (
                <ul className="mt-1 list-disc pl-4 text-[11px] text-amber-600 dark:text-amber-300">
                  {preview.warnings.map((w, i) => (
                    <li key={i}>{w}</li>
                  ))}
                </ul>
              )}
            </div>
          )}
        </div>

        <div className="mt-5 flex justify-end gap-2">
          <Button type="button" variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button
            type="button"
            variant="secondary"
            disabled={busy}
            onClick={() => void runImport(true)}
          >
            Preview Operations
          </Button>
          <Button type="button" disabled={busy} onClick={() => void runImport(false)}>
            {busy && <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" />}
            Import & Install
          </Button>
        </div>
      </div>
    </div>
  );
}
