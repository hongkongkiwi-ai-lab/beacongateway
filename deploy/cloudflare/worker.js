import { authorization, challenge, metadata, registered } from './oauth.js';
import { DurableObject } from 'cloudflare:workers';
import { TOTP } from 'otpauth';
import { mcp } from './mcp.js';
import { verifyCloudflareAccess } from './access.js';
import html from './.assets/index.html.txt';
import common from './.assets/common.js.txt';
import css from './.assets/app.css.txt';
import script from './console.txt';

const describe = ({ label, id }) => label + ' · ' + id.slice(0, 8);
const random = () => crypto.getRandomValues(new Uint8Array(32)).toHex();
const digest = async (value) =>
  new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(value))).toHex();
const reply = (status, data = {}, headers = {}) => Response.json(data, { status, headers });
const cookie = (value, seconds) => ({
  'Set-Cookie':
    '__Host-mux=' + value + '; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=' + seconds,
});

export class Gateway extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.db = ctx.storage.sql;
    this.db.exec(
      'CREATE TABLE IF NOT EXISTS sessions(hash TEXT PRIMARY KEY, expires INTEGER, generation TEXT)'
    );
    this.db.exec(
      'CREATE TABLE IF NOT EXISTS clients(id TEXT PRIMARY KEY, label TEXT, hash TEXT UNIQUE, grants TEXT, expires INTEGER)'
    );
    this.db.exec('CREATE TABLE IF NOT EXISTS login(step INTEGER)');
    const columns = this.db.exec('PRAGMA table_info(clients)').toArray();
    for (const [name, type] of [
      ['kind', "TEXT DEFAULT 'key'"],
      ['owner', 'TEXT'],
      ['binding', 'TEXT'],
    ]) {
      if (!columns.some((c) => c.name === name))
        this.db.exec('ALTER TABLE clients ADD COLUMN ' + name + ' ' + type);
    }
    this.db.exec('CREATE INDEX IF NOT EXISTS owned ON clients(owner)');
  }
  record(actor, credential, action, server = '', outcome = 'ok') {
    this.ctx.waitUntil(
      this.env.USAGE.prepare(
        'INSERT INTO gateway_events(at,actor,credential,action,server,outcome) VALUES(?,?,?,?,?,?)'
      )
        .bind(Date.now(), actor, credential, action, server, outcome)
        .run()
        .catch(() => console.error('Usage write failed'))
    );
  }
  grants(client) {
    return JSON.parse(client.grants)
      .filter(([id, url]) => this.env.SERVERS[id] === url)
      .map(([id]) => id);
  }
  permits(id, kind) {
    const modes = this.env.SERVER_AUTH?.[id] ?? ['key', 'oauth'];
    return Array.isArray(modes) && modes.includes(kind);
  }
  authorize(hash, origin) {
    const [client] = this.db
      .exec(
        "SELECT * FROM clients WHERE hash=? AND expires>? AND kind IN ('key','oauth')",
        hash,
        Date.now()
      )
      .toArray();
    if (!client) return null;
    if (client.kind === 'oauth') {
      const b = JSON.parse(client.binding);
      if (b.resource !== origin + '/mcp' || !registered(this.env, b.client_id, b.redirect_uri))
        return null;
    }
    const [owner] = this.db
      .exec(
        "SELECT * FROM clients WHERE id=? AND kind='member' AND expires>?",
        client.owner,
        Date.now()
      )
      .toArray();
    if (client.owner && !owner) return null;
    return {
      actor: owner ? describe(owner) : 'Administrator',
      credential: describe(client),
      rateKey: client.id,
      ids: this.grants(client).filter(
        (id) => this.permits(id, client.kind) && (!owner || this.grants(owner).includes(id))
      ),
    };
  }
  async exchange(request) {
    const invalid = () => reply(400, { error: 'invalid_grant' });
    const p = new URLSearchParams(await request.text());
    const { grant_type, client_id, redirect_uri, resource, code, code_verifier } =
      Object.fromEntries(p);
    if (
      new Set(p.keys()).size !== p.size ||
      grant_type !== 'authorization_code' ||
      resource !== new URL(request.url).origin + '/mcp' ||
      !registered(this.env, client_id, redirect_uri) ||
      !code
    )
      return invalid();
    const proof = await challenge(code_verifier);
    const token = 'mux_' + random();
    const tokenHash = await digest(token);
    const codeHash = await digest(code);
    const [row] = this.db
      .exec(
        "SELECT * FROM clients WHERE hash=? AND kind='code' AND expires>?",
        codeHash,
        Date.now()
      )
      .toArray();
    if (!row) return invalid();
    const b = JSON.parse(row.binding);
    if (
      !proof ||
      b.code_challenge !== proof ||
      b.resource !== resource ||
      b.client_id !== client_id ||
      b.redirect_uri !== redirect_uri
    )
      return invalid();
    const [member] = row.owner
      ? this.db
          .exec(
            "SELECT * FROM clients WHERE id=? AND kind='member' AND expires>?",
            row.owner,
            Date.now()
          )
          .toArray()
      : [];
    if (row.owner && !member) return invalid();
    const expires = Math.min(member?.expires ?? Infinity, Date.now() + 3600000);
    this.db.exec(
      "UPDATE clients SET kind='oauth',hash=?,expires=?,binding=? WHERE id=?",
      tokenHash,
      expires,
      JSON.stringify({ resource, client_id, redirect_uri }),
      row.id
    );
    this.record(member ? describe(member) : 'Administrator', describe(row), 'OAuth issued');
    return reply(200, {
      access_token: token,
      token_type: 'Bearer',
      scope: 'mcp',
      expires_in: Math.floor((expires - Date.now()) / 1000),
    });
  }
  async fetch(request) {
    const action = new URL(request.url).pathname;
    if (action === '/token') return this.exchange(request);
    const { ADMIN_KEY, TOTP_SECRET, SERVERS } = this.env;
    const cfAccess = await verifyCloudflareAccess(request, this.env);
    if (cfAccess.enabled && !cfAccess.user && this.env.CF_ACCESS_REQUIRED !== '0')
      return reply(403);
    if (!cfAccess.user && (!ADMIN_KEY || ADMIN_KEY.length < 32 || !TOTP_SECRET)) return reply(503);
    const generation =
      ADMIN_KEY && TOTP_SECRET ? await digest(ADMIN_KEY + ':' + TOTP_SECRET) : '';
    let body;
    try {
      body = await request.json();
    } catch {
      return reply(400);
    }
    if (!body || typeof body !== 'object') return reply(400);
    if (action === '/admin/login') {
      if (cfAccess.user) return reply(200, { actor: 'Access (' + cfAccess.user.email + ')' });
      if (!ADMIN_KEY || ADMIN_KEY.length < 32 || !TOTP_SECRET) return reply(503);
      const match = crypto.subtle.timingSafeEqual(
        new TextEncoder().encode(await digest(String(body.key))),
        new TextEncoder().encode(await digest(ADMIN_KEY))
      );
      if (!match || typeof body.code !== 'string' || !/^\d{6}$/.test(body.code)) return reply(401);
      const minute = Math.floor(Date.now() / 60000);
      const attempts = this.ctx.storage.kv.get('otp-attempts');
      const count = attempts?.minute === minute ? attempts.count : 0;
      if (count >= 6) return reply(429);
      this.ctx.storage.kv.put('otp-attempts', { minute, count: count + 1 });
      const totp = new TOTP({ secret: TOTP_SECRET });
      const timestamp = Date.now();
      const delta = totp.validate({ token: body.code, timestamp, window: 1 });
      if (delta === null) return reply(401);
      const step = Math.floor(timestamp / 30000) + delta;
      const session = random();
      const hash = await digest(session);
      if (this.db.exec('SELECT step FROM login WHERE step>=?', step).toArray().length)
        return reply(401);
      this.ctx.storage.kv.delete('otp-attempts');
      this.db.exec('DELETE FROM login');
      this.db.exec('INSERT INTO login VALUES(?)', step);
      this.db.exec(
        'DELETE FROM sessions WHERE expires<=? OR generation!=?',
        Date.now(),
        generation
      );
      this.db.exec('INSERT INTO sessions VALUES(?,?,?)', hash, Date.now() + 1800000, generation);
      this.record('Administrator', 'Console', 'Signed in');
      return reply(200, {}, cookie(session, 1800));
    }
    const memberRoute = action.startsWith('/member/');
    const session = memberRoute
      ? request.headers.get('authorization')?.match(/^Bearer (usr_[a-f0-9]{64})$/)?.[1]
      : request.headers.get('cookie')?.match(/(?:^|; *)__Host-mux=([a-f0-9]{64})(?:;|$)/)?.[1];
    const accessAdmin = Boolean(cfAccess.user && (!memberRoute || !session));
    if (!session && !accessAdmin) return reply(401);
    const hash = session ? await digest(session) : '';
    const kind =
      memberRoute && action === '/member/approve'
        ? 'code'
        : !memberRoute && body.kind === 'member'
          ? 'member'
          : 'key';
    const key = (kind === 'member' ? 'usr_' : kind === 'key' ? 'mux_' : '') + random();
    const keyHash = await digest(key);
    const [member] =
      memberRoute && session
        ? this.db
            .exec(
              "SELECT * FROM clients WHERE kind='member' AND hash=? AND expires>?",
              hash,
              Date.now()
            )
            .toArray()
        : [];
    if (
      !accessAdmin &&
      (memberRoute
        ? !member
        : !this.db
            .exec(
              'SELECT 1 FROM sessions WHERE hash=? AND expires>? AND generation=?',
              hash,
              Date.now(),
              generation
            )
            .toArray().length)
    )
      return reply(401);
    const actor = member
      ? describe(member)
      : accessAdmin
        ? 'Access (' + cfAccess.user.email + ')'
        : 'Administrator';
    const available = member ? this.grants(member) : Object.keys(SERVERS);
    switch (action) {
      case '/admin/logout':
        if (hash) this.db.exec('DELETE FROM sessions WHERE hash=?', hash);
        return reply(200, {}, cookie('', 0));
      case '/admin/stats':
        return reply(200, {
          events: (
            await this.env.USAGE.prepare(
              'SELECT at,actor,credential,action,server,outcome FROM gateway_events ORDER BY seq DESC LIMIT 5000'
            ).all()
          ).results,
        });
      case '/member/list':
      case '/admin/list': {
        const fields =
          "SELECT c.id,c.label,c.kind,c.grants,c.expires,m.label AS owner FROM clients c LEFT JOIN clients m ON c.owner=m.id WHERE c.kind!='code'";
        const rows = member
          ? this.db.exec(fields + ' AND c.owner=? ORDER BY c.expires DESC', member.id)
          : this.db.exec(fields + ' ORDER BY c.expires DESC');
        return reply(200, {
          actor,
          servers: available,
          keyServers: available.filter((id) => this.permits(id, 'key')),
          oauthServers: available.filter((id) => this.permits(id, 'oauth')),
          publicServers: available.filter(
            (id) => this.env.PUBLIC_SERVERS?.[id] === SERVERS[id] && !this.env['UPSTREAM_' + id]
          ),
          clients: rows.toArray().map((c) => ({
            ...c,
            grants: JSON.parse(c.grants).map(([id, url]) =>
              SERVERS[id] === url ? id : id + ' (disabled)'
            ),
          })),
        });
      }
      case '/member/approve':
      case '/member/create':
      case '/admin/create': {
        const auth =
          kind === 'code'
            ? authorization(
                new URL('/authorize?' + body.query, new URL(request.url).origin),
                this.env
              )
            : null;
        if (kind === 'code' && !auth) return reply(400);
        const label = auth ? auth.client_id : body.label;
        const { servers, days } = body;
        if (
          typeof label !== 'string' ||
          !label.trim() ||
          label.length > 60 ||
          !Array.isArray(servers) ||
          !servers.length ||
          !servers.every(
            (id) =>
              available.includes(id) &&
              (kind === 'member' || this.permits(id, auth ? 'oauth' : 'key')) &&
              /^[a-z][a-z0-9_-]{0,31}$/.test(id)
          ) ||
          (!auth && ![1, 7, 30, 90].includes(days))
        )
          return reply(400);
        this.db.exec(
          "DELETE FROM clients WHERE kind IN ('code','oauth') AND expires<=?",
          Date.now()
        );
        if (
          member &&
          this.db.exec('SELECT count(*) AS total FROM clients WHERE owner=?', member.id).one()
            .total >= 100
        )
          return reply(429);
        const grants = [...new Set(servers)].map((id) => [id, SERVERS[id]]);
        const expires = Math.min(
          member?.expires ?? Infinity,
          Date.now() + (auth ? 60000 : days * 86400000)
        );
        const id = crypto.randomUUID();
        this.db.exec(
          'INSERT INTO clients(id,label,hash,grants,expires,kind,owner,binding) VALUES(?,?,?,?,?,?,?,?)',
          id,
          label.trim(),
          keyHash,
          JSON.stringify(grants),
          expires,
          kind,
          member?.id ?? null,
          auth ? JSON.stringify({ ...auth, state: undefined }) : null
        );
        this.record(
          actor,
          describe({ id, label: label.trim() }),
          'Created ' + kind,
          grants.map(([id]) => id).join(', ')
        );
        if (auth) {
          const redirect = new URL(auth.redirect_uri);
          redirect.searchParams.set('code', key);
          if (auth.state !== undefined) redirect.searchParams.set('state', auth.state);
          redirect.searchParams.set('iss', new URL(request.url).origin);
          return reply(201, { redirect: redirect.href });
        }
        return reply(201, { key });
      }
      case '/member/revoke':
      case '/admin/revoke': {
        if (typeof body.id !== 'string') return reply(400);
        const [target] = this.db.exec('SELECT * FROM clients WHERE id=?', body.id).toArray();
        if (!target || (member && target.owner !== member.id)) return reply(404);
        this.db.exec('DELETE FROM clients WHERE id=? OR owner=?', body.id, body.id);
        this.record(actor, describe(target), 'Revoked ' + target.kind);
        return reply(200);
      }
      default:
        return reply(404);
    }
  }
}
async function route(request, env) {
  const url = new URL(request.url);
  const origin = request.headers.get('origin');
  const path = url.pathname;
  if (
    url.protocol !== 'https:' ||
    (url.search && path !== '/authorize') ||
    (origin !== null && origin !== url.origin)
  )
    return reply(403);
  if (request.method === 'GET') {
    const info = metadata(url);
    if (info) return reply(200, info);
    if (path === '/authorize' && (!authorization(url, env) || url.search.length > 3000))
      return reply(400, { error: 'invalid_request' });
    if (['/', '/account', '/authorize', '/app.js', '/app.css'].includes(path)) {
      const js = path === '/app.js';
      if (path === '/app.css')
        return new Response(css, { headers: { 'Content-Type': 'text/css' } });
      return new Response(js ? common + '\n' + script : html, {
        headers: {
          'Content-Type': js ? 'text/javascript; charset=utf-8' : 'text/html; charset=utf-8',
        },
      });
    }
  }
  const admin = path.startsWith('/admin/') || path.startsWith('/member/');
  if (!admin && !['/mcp', '/public/mcp', '/token'].includes(path)) return reply(404);
  if (request.method !== 'POST') return reply(405, {}, { Allow: 'POST' });
  const ip = request.headers.get('cf-connecting-ip') ?? 'local';
  if (!(await env.TRAFFIC.limit({ key: ip })).success) return reply(429);
  const state = env.STATE.getByName('main');
  if (admin || path === '/token') {
    if (path === '/token') {
      if (
        request.headers.get('content-type')?.split(';')[0] !== 'application/x-www-form-urlencoded'
      )
        return reply(400);
    } else if (origin !== url.origin || request.headers.get('content-type') !== 'application/json')
      return reply(403);
    if (
      ['/admin/login', '/token', '/member/list'].includes(path) &&
      !(await env.LOGIN.limit({ key: path + ':' + ip })).success
    )
      return reply(429);
    if (Number(request.headers.get('content-length') ?? Infinity) > 8192) return reply(413);
    return state.fetch(request);
  }
  let access;
  if (path === '/public/mcp') {
    const ids = Object.entries(env.PUBLIC_SERVERS ?? {})
      .filter(([id, url]) => env.SERVERS[id] === url && !env['UPSTREAM_' + id])
      .map(([id]) => id);
    if (!ids.length || request.headers.has('authorization')) return reply(403);
    access = { ids, actor: 'Anonymous', credential: 'Public' };
  } else {
    const token = request.headers.get('authorization')?.match(/^Bearer (mux_[a-f0-9]{64})$/i)?.[1];
    access = token && (await state.authorize(await digest(token), url.origin));
    if (!access)
      return reply(
        401,
        {},
        {
          'WWW-Authenticate':
            'Bearer realm="beacongw", resource_metadata="' +
            url.origin +
            '/.well-known/oauth-protected-resource/mcp", scope="mcp"',
        }
      );
    if (!access.ids.length) return reply(403);
  }
  if (!(await env.TRAFFIC.limit({ key: access.rateKey ?? 'public' })).success) return reply(429);
  if (Number(request.headers.get('content-length') ?? Infinity) > 1048576) return reply(413);
  return mcp(request, env, access.ids, (server, outcome) =>
    state.record(access.actor, access.credential, 'Tool call', server, outcome)
  );
}
export default {
  async fetch(request, env) {
    let response;
    try {
      response = await route(request, env);
    } catch {
      response = reply(500);
    }
    const out = new Response(response.body, response);
    out.headers.set('Cache-Control', 'no-store');
    out.headers.set('X-Content-Type-Options', 'nosniff');
    out.headers.set('Referrer-Policy', 'no-referrer');
    out.headers.set('Permissions-Policy', 'camera=(), microphone=(), geolocation=()');
    out.headers.set('Cross-Origin-Resource-Policy', 'same-origin');
    out.headers.set('Strict-Transport-Security', 'max-age=31536000');
    out.headers.set(
      'Content-Security-Policy',
      "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"
    );
    return out;
  },
};
