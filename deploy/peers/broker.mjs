// Separate, opt-in OAuth trust boundary. This Worker never sees sync keys.
const issuer = 'https://mcp.linear.app';
const resource = issuer + '/mcp';
const encoder = new TextEncoder();
const random = () => crypto.randomUUID().replaceAll('-', '');

async function tokenMatches(header, expected) {
  if (typeof header !== 'string' || typeof expected !== 'string') return false;
  const [a, b] = await Promise.all([
    crypto.subtle.digest('SHA-256', encoder.encode(header)),
    crypto.subtle.digest('SHA-256', encoder.encode(expected)),
  ]);
  const ab = new Uint8Array(a);
  const bb = new Uint8Array(b);
  if (typeof crypto.subtle.timingSafeEqual === 'function') {
    return crypto.subtle.timingSafeEqual(ab, bb);
  }
  let diff = 0;
  for (let i = 0; i < ab.length; i++) diff |= ab[i] ^ bb[i];
  return diff === 0;
}
function response(status, message = '') {
  return new Response(message, {
    status,
    headers: { 'Cache-Control': 'no-store', 'Referrer-Policy': 'no-referrer' },
  });
}
async function post(path, params) {
  const json = path === '/register';
  const res = await fetch(issuer + path, {
    method: 'POST',
    redirect: 'error',
    headers: json ? { 'content-type': 'application/json' } : {},
    body: json ? JSON.stringify(params) : new URLSearchParams(params),
  });
  if (!res.ok) throw Error('provider rejected request');
  return res.json();
}

export class LinearAccount {
  constructor(ctx, env) {
    this.ctx = ctx;
    this.storage = ctx.storage;
    this.redirect = env.ORIGIN + '/callback';
  }
  async start() {
    const { client_id } = await post('/register', {
      client_name: 'BeaconGW personal broker',
      redirect_uris: [this.redirect],
      token_endpoint_auth_method: 'none',
      grant_types: ['authorization_code', 'refresh_token'],
      response_types: ['code'],
    });
    if (!client_id) throw Error('missing client');
    const code_verifier = random() + random(),
      state = random();
    const bytes = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(code_verifier));
    const challenge = btoa(String.fromCharCode(...new Uint8Array(bytes)))
      .replaceAll('+', '-')
      .replaceAll('/', '_')
      .replaceAll('=', '');
    await this.storage.put('login', {
      state,
      client_id,
      code_verifier,
      until: Date.now() + 600000,
    });
    const params = new URLSearchParams({
      response_type: 'code',
      client_id,
      redirect_uri: this.redirect,
      resource,
      state,
      scope: 'read',
      code_challenge_method: 'S256',
      code_challenge: challenge,
    });
    return response(200, issuer + '/authorize?' + params);
  }
  async exchange(params) {
    const data = await post('/token', { ...params, resource });
    if (
      !data.access_token ||
      !Number.isFinite(Number(data.expires_in)) ||
      Number(data.expires_in) <= 0
    )
      throw Error('invalid token');
    const session = {
      client_id: params.client_id,
      access: data.access_token,
      refresh: data.refresh_token || params.refresh_token,
      expires: Date.now() + Number(data.expires_in) * 1000,
    };
    await this.storage.put('session', session);
    return session;
  }
  async callback(url) {
    const p = url.searchParams,
      login = await this.storage.get('login');
    if (
      !login ||
      !p.get('code') ||
      p.get('state') !== login.state ||
      login.until < Date.now() ||
      (p.has('iss') && p.get('iss') !== issuer)
    )
      return response(400, 'Invalid or expired authorization');
    await this.storage.delete('login');
    await this.exchange({
      grant_type: 'authorization_code',
      client_id: login.client_id,
      code_verifier: login.code_verifier,
      redirect_uri: this.redirect,
      code: p.get('code'),
    });
    return response(200, 'Linear connected. You can close this tab.');
  }
  async fetch(req) {
    const url = new URL(req.url);
    if (url.pathname === '/start') return this.start();
    if (url.pathname === '/callback')
      return this.ctx.blockConcurrencyWhile(() => this.callback(url));
    if (url.pathname === '/disconnect')
      return this.ctx.blockConcurrencyWhile(async () => {
        await this.storage.delete(['session', 'login']);
        return response(200, 'Disconnected');
      });
    const session = await this.ctx.blockConcurrencyWhile(async () => {
      const current = await this.storage.get('session');
      if (!current || current.expires > Date.now() + 60000) return current;
      if (!current.refresh) return null;
      return this.exchange({
        grant_type: 'refresh_token',
        client_id: current.client_id,
        refresh_token: current.refresh,
      });
    });
    if (!session) return response(401, 'Connect Linear first');
    const headers = new Headers({ Authorization: 'Bearer ' + session.access });
    for (const k of [
      'accept',
      'content-type',
      'mcp-session-id',
      'mcp-protocol-version',
      'last-event-id',
    ]) {
      if (req.headers.has(k)) headers.set(k, req.headers.get(k));
    }
    const upstream = await fetch(resource, {
      method: req.method,
      body: req.body,
      headers,
      redirect: 'error',
    });
    const out = new Headers({ 'Cache-Control': 'no-store', 'X-Content-Type-Options': 'nosniff' });
    for (const k of ['content-type', 'mcp-session-id', 'mcp-protocol-version']) {
      if (upstream.headers.has(k)) out.set(k, upstream.headers.get(k));
    }
    return new Response(upstream.body, { status: upstream.status, headers: out });
  }
}

export default {
  async fetch(req, env) {
    const url = new URL(req.url);
    if (url.origin !== env.ORIGIN || url.protocol !== 'https:') return response(404);
    const auth = req.headers.get('Authorization');
    const matches = async (t) =>
      typeof t === 'string' && t.length >= 32 && (await tokenMatches(auth, 'Bearer ' + t));
    switch (url.pathname) {
      case '/start':
      case '/disconnect':
        if (req.method !== 'POST' || !(await matches(env.ADMIN))) return response(403);
        break;
      case '/callback':
        if (req.method !== 'GET') return response(405);
        break;
      case '/mcp': {
        let authorized = false;
        for (const token of Object.values(JSON.parse(env.DEVICES))) {
          if (await matches(token)) {
            authorized = true;
            break;
          }
        }
        if (!['GET', 'POST', 'DELETE'].includes(req.method) || !authorized) return response(403);
        break;
      }
      default:
        return response(404);
    }
    try {
      return await env.ACCOUNT.getByName('linear').fetch(req);
    } catch {
      return response(502, 'Linear connection unavailable');
    }
  },
};
