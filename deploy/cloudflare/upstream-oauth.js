function base64UrlEncode(bytes) {
  return btoa(String.fromCharCode(...bytes))
    .replaceAll('+', '-')
    .replaceAll('/', '_')
    .replace(/=+$/, '');
}

export async function generatePkce() {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  const verifier = base64UrlEncode(bytes);
  const digest = new Uint8Array(
    await crypto.subtle.digest('SHA-256', new TextEncoder().encode(verifier))
  );
  const challenge = base64UrlEncode(digest);
  return { verifier, challenge, method: 'S256' };
}

export function randomState() {
  return base64UrlEncode(crypto.getRandomValues(new Uint8Array(24)));
}

async function fetchJson(url, init = {}, fetchImpl = fetch) {
  const res = await fetchImpl(url, {
    ...init,
    headers: { Accept: 'application/json', ...(init.headers ?? {}) },
    redirect: 'manual',
    signal: AbortSignal.timeout(15000),
  });
  if (!res.ok) throw new Error('OAuth HTTP ' + res.status + ' from ' + url);
  return res.json();
}

function assertHttpsUrl(value, label) {
  let parsed;
  try {
    parsed = new URL(value);
  } catch {
    throw new Error(`Invalid ${label} URL`);
  }
  if (parsed.protocol !== 'https:') {
    throw new Error(`${label} must use HTTPS`);
  }
  return value;
}

export async function discoverOAuthMetadata(mcpUrl, fetchImpl = fetch) {
  const target = new URL(mcpUrl);
  if (target.protocol !== 'https:') throw new Error('Upstream OAuth requires HTTPS URL');
  const origin = target.origin;
  const path = target.pathname === '/' ? '' : target.pathname.replace(/\/+$/, '');

  let resourceMeta = null;
  const prCandidates = [
    origin + '/.well-known/oauth-protected-resource' + path,
    origin + '/.well-known/oauth-protected-resource',
  ];
  for (const candidate of prCandidates) {
    try {
      resourceMeta = await fetchJson(candidate, {}, fetchImpl);
      if (resourceMeta?.authorization_servers?.length) break;
    } catch {
      // Try next well-known location
    }
  }

  let issuer = origin;
  let issuerPath = '';
  if (resourceMeta?.authorization_servers?.[0]) {
    const asUrl = new URL(
      assertHttpsUrl(resourceMeta.authorization_servers[0], 'OAuth authorization_server')
    );
    issuer = asUrl.origin;
    issuerPath = asUrl.pathname.replace(/\/+$/, '');
  }

  const asCandidates = [
    issuer + '/.well-known/oauth-authorization-server' + issuerPath,
    issuer + '/.well-known/oauth-authorization-server',
    issuer + '/.well-known/openid-configuration',
  ];
  let asMeta = null;
  for (const candidate of asCandidates) {
    try {
      asMeta = await fetchJson(candidate, {}, fetchImpl);
      if (asMeta?.authorization_endpoint && asMeta?.token_endpoint) break;
    } catch {
      // Try next well-known location
    }
  }
  if (!asMeta?.authorization_endpoint || !asMeta?.token_endpoint) {
    throw new Error('Could not discover OAuth authorization/token endpoints for ' + mcpUrl);
  }
  return {
    issuer: assertHttpsUrl(asMeta.issuer ?? issuer, 'OAuth issuer'),
    authorization_endpoint: assertHttpsUrl(
      asMeta.authorization_endpoint,
      'OAuth authorization_endpoint'
    ),
    token_endpoint: assertHttpsUrl(asMeta.token_endpoint, 'OAuth token_endpoint'),
    registration_endpoint: asMeta.registration_endpoint
      ? assertHttpsUrl(asMeta.registration_endpoint, 'OAuth registration_endpoint')
      : null,
    scopes_supported: resourceMeta?.scopes_supported ?? asMeta.scopes_supported ?? [],
  };
}

export async function registerDynamicClient(
  registrationEndpoint,
  { clientName = 'BeaconGW Worker', redirectUri },
  fetchImpl = fetch
) {
  const data = await fetchJson(
    registrationEndpoint,
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        client_name: clientName,
        redirect_uris: [redirectUri],
        grant_types: ['authorization_code', 'refresh_token'],
        response_types: ['code'],
        token_endpoint_auth_method: 'none',
      }),
    },
    fetchImpl
  );
  if (!data?.client_id) throw new Error('Dynamic client registration missing client_id');
  return {
    client_id: data.client_id,
    client_secret: data.client_secret ?? null,
  };
}

export function buildAuthorizeUrl({
  authorizationEndpoint,
  clientId,
  redirectUri,
  scope,
  state,
  codeChallenge,
  resource,
}) {
  const url = new URL(authorizationEndpoint);
  url.searchParams.set('response_type', 'code');
  url.searchParams.set('client_id', clientId);
  url.searchParams.set('redirect_uri', redirectUri);
  url.searchParams.set('state', state);
  url.searchParams.set('code_challenge', codeChallenge);
  url.searchParams.set('code_challenge_method', 'S256');
  if (scope) url.searchParams.set('scope', scope);
  if (resource) url.searchParams.set('resource', resource);
  return url.href;
}

export async function exchangeCodeForToken(
  { tokenEndpoint, code, redirectUri, clientId, clientSecret, codeVerifier, resource },
  fetchImpl = fetch
) {
  const form = new URLSearchParams({
    grant_type: 'authorization_code',
    code,
    redirect_uri: redirectUri,
    client_id: clientId,
    code_verifier: codeVerifier,
  });
  if (clientSecret) form.set('client_secret', clientSecret);
  if (resource) form.set('resource', resource);
  const data = await fetchJson(
    tokenEndpoint,
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
      body: form.toString(),
    },
    fetchImpl
  );
  if (!data?.access_token) throw new Error('Token exchange missing access_token');
  return {
    access_token: data.access_token,
    refresh_token: data.refresh_token ?? null,
    expires_at:
      typeof data.expires_in === 'number' && data.expires_in > 0
        ? Date.now() + data.expires_in * 1000
        : null,
    scope: data.scope ?? null,
  };
}

export async function refreshAccessToken(
  { tokenEndpoint, refreshToken, clientId, clientSecret, scope, resource },
  fetchImpl = fetch
) {
  const form = new URLSearchParams({
    grant_type: 'refresh_token',
    refresh_token: refreshToken,
    client_id: clientId,
  });
  if (clientSecret) form.set('client_secret', clientSecret);
  if (scope) form.set('scope', scope);
  if (resource) form.set('resource', resource);
  const data = await fetchJson(
    tokenEndpoint,
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
      body: form.toString(),
    },
    fetchImpl
  );
  if (!data?.access_token) throw new Error('Token refresh missing access_token');
  return {
    access_token: data.access_token,
    refresh_token: data.refresh_token ?? refreshToken,
    expires_at:
      typeof data.expires_in === 'number' && data.expires_in > 0
        ? Date.now() + data.expires_in * 1000
        : null,
    scope: data.scope ?? scope ?? null,
  };
}
