export function metadata({ pathname, origin }) {
  const resource = origin + '/mcp';
  if (
    ['/.well-known/oauth-protected-resource/mcp', '/.well-known/oauth-protected-resource'].includes(
      pathname
    )
  )
    return {
      resource,
      authorization_servers: [origin],
      scopes_supported: ['mcp'],
      bearer_methods_supported: ['header'],
    };
  if (pathname === '/.well-known/oauth-authorization-server')
    return {
      issuer: origin,
      authorization_endpoint: origin + '/authorize',
      token_endpoint: origin + '/token',
      response_types_supported: ['code'],
      grant_types_supported: ['authorization_code'],
      token_endpoint_auth_methods_supported: ['none'],
      code_challenge_methods_supported: ['S256'],
      scopes_supported: ['mcp'],
    };
}

export function registered(env, id, uri) {
  if (!Object.hasOwn(env.OAUTH_CLIENTS ?? {}, id) || env.OAUTH_CLIENTS[id] !== uri) return false;
  const url = new URL(uri);
  return (
    !url.hash &&
    !url.username &&
    !url.password &&
    (url.protocol === 'https:' ||
      (url.protocol === 'http:' && ['127.0.0.1', '[::1]'].includes(url.hostname)))
  );
}

export function authorization(url, env) {
  const p = url.searchParams;
  if (new Set(p.keys()).size !== p.size) return;
  const {
    client_id,
    redirect_uri,
    response_type,
    resource,
    code_challenge,
    code_challenge_method,
    scope = 'mcp',
    state,
  } = Object.fromEntries(p);
  if (
    response_type !== 'code' ||
    resource !== url.origin + '/mcp' ||
    scope !== 'mcp' ||
    code_challenge_method !== 'S256' ||
    !/^[A-Za-z0-9_-]{43}$/.test(code_challenge ?? '') ||
    !registered(env, client_id, redirect_uri)
  )
    return;
  return { client_id, redirect_uri, resource, code_challenge, state };
}

export async function challenge(verifier) {
  if (!/^[a-zA-Z0-9._~-]{43,128}$/.test(verifier ?? '')) return;
  const bytes = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(verifier));
  return btoa(String.fromCharCode(...new Uint8Array(bytes)))
    .replaceAll('+', '-')
    .replaceAll('/', '_')
    .replace(/=+$/, '');
}
