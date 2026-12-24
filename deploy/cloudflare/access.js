const jwksCache = new Map();
const CACHE_TTL_MS = 5 * 60 * 1000;

function base64UrlToBytes(input) {
  const padded = input.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat((4 - (input.length % 4)) % 4);
  const bin = atob(padded);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  return bytes;
}

function decodeJsonPart(part) {
  return JSON.parse(new TextDecoder().decode(base64UrlToBytes(part)));
}

export function accessConfig(env) {
  const team = env?.CF_ACCESS_TEAM_DOMAIN?.trim().replace(/\/+$/, '');
  const audRaw = env?.CF_ACCESS_AUD?.trim();
  if (!team || !audRaw) return null;
  const teamUrl = team.startsWith('https://') ? team : 'https://' + team;
  const auds = audRaw
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);
  if (!auds.length) return null;
  const emails = (env?.CF_ACCESS_ADMIN_EMAILS ?? '')
    .split(',')
    .map((s) => s.trim().toLowerCase())
    .filter(Boolean);
  return { teamUrl, auds, emails };
}

export function extractAccessJwt(request) {
  const header = request.headers.get('cf-access-jwt-assertion')?.trim();
  if (header) return header;
  const cookie = request.headers
    .get('cookie')
    ?.match(/(?:^|; *)CF_Authorization=([^;]+)/)?.[1]
    ?.trim();
  return cookie || null;
}

export async function verifyAccessJwtWithJwk(token, jwk, { teamUrl, auds, emails, now = Date.now() }) {
  const parts = token.split('.');
  if (parts.length !== 3) return null;
  const header = decodeJsonPart(parts[0]);
  if (header.alg !== 'RS256') return null;
  const payload = decodeJsonPart(parts[1]);
  const nowSec = Math.floor(now / 1000);
  if (typeof payload.exp !== 'number' || payload.exp <= nowSec) return null;
  if (typeof payload.nbf === 'number' && payload.nbf > nowSec + 60) return null;
  if (payload.iss?.replace(/\/+$/, '') !== teamUrl) return null;
  const tokenAud = Array.isArray(payload.aud) ? payload.aud : [payload.aud];
  if (!auds.some((a) => tokenAud.includes(a))) return null;
  const key = await crypto.subtle.importKey(
    'jwk',
    jwk,
    { name: 'RSASSA-PKCS1-v1_5', hash: 'SHA-256' },
    false,
    ['verify']
  );
  const valid = await crypto.subtle.verify(
    'RSASSA-PKCS1-v1_5',
    key,
    base64UrlToBytes(parts[2]),
    new TextEncoder().encode(parts[0] + '.' + parts[1])
  );
  if (!valid) return null;
  const email = typeof payload.email === 'string' ? payload.email.trim().toLowerCase() : '';
  if (emails?.length && (!email || !emails.includes(email))) return null;
  return {
    email: email || (typeof payload.sub === 'string' ? payload.sub : 'cloudflare-access'),
    sub: payload.sub ?? '',
  };
}

async function fetchJwks(teamUrl, forceRefresh = false) {
  const cached = jwksCache.get(teamUrl);
  if (!forceRefresh && cached && Date.now() - cached.at < CACHE_TTL_MS) return cached.keys;
  const res = await fetch(teamUrl + '/cdn-cgi/access/certs', {
    headers: { Accept: 'application/json' },
  });
  if (!res.ok) return null;
  const data = await res.json();
  const keys = Array.isArray(data?.keys) ? data.keys : [];
  jwksCache.set(teamUrl, { keys, at: Date.now() });
  return keys;
}

export async function verifyCloudflareAccess(request, env) {
  const cfg = accessConfig(env);
  if (!cfg) return { enabled: false, user: null };
  const token = extractAccessJwt(request);
  if (!token) return { enabled: true, user: null };
  try {
    const parts = token.split('.');
    if (parts.length !== 3) return { enabled: true, user: null };
    const header = decodeJsonPart(parts[0]);
    if (header.alg !== 'RS256' || typeof header.kid !== 'string')
      return { enabled: true, user: null };
    let keys = await fetchJwks(cfg.teamUrl, false);
    let jwk = keys?.find((k) => k.kid === header.kid);
    if (!jwk) {
      keys = await fetchJwks(cfg.teamUrl, true);
      jwk = keys?.find((k) => k.kid === header.kid);
    }
    if (!jwk) return { enabled: true, user: null };
    const user = await verifyAccessJwtWithJwk(token, jwk, cfg);
    return { enabled: true, user };
  } catch {
    return { enabled: true, user: null };
  }
}
