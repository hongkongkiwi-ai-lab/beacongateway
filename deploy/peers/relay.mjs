// Per-device high entropy bearer credentials live only in the DEVICES Worker secret.
const encoder = new TextEncoder();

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

export default {
  async fetch(request, env) {
    const [from, to, ...extra] = new URL(request.url).pathname.slice(1).split('.');
    const write = request.method === 'PUT';
    const devices = JSON.parse(env.DEVICES);
    const token = devices[write ? from : to];
    if (
      extra.length ||
      !Object.hasOwn(devices, from) ||
      !Object.hasOwn(devices, to) ||
      from === to ||
      typeof token !== 'string' ||
      token.length < 32 ||
      !(await tokenMatches(request.headers.get('Authorization'), 'Bearer ' + token))
    )
      return new Response(null, { status: 403 });
    const id = from + '.' + to;
    if (write) {
      const rawLength = request.headers.get('content-length');
      const length = rawLength === null ? NaN : Number(rawLength);
      if (!Number.isInteger(length) || length < 28 || length > 1500000)
        return new Response(null, { status: 413 });
      const data = await request.arrayBuffer();
      if (data.byteLength !== length) return new Response(null, { status: 400 });
      await env.DB.prepare('INSERT OR REPLACE INTO snapshots(channel,body) VALUES(?,?)')
        .bind(id, data)
        .run();
      return new Response(null, { status: 204 });
    }
    if (request.method !== 'GET') return new Response(null, { status: 405 });
    const data = await env.DB.prepare('SELECT body FROM snapshots WHERE channel=?')
      .bind(id)
      .first('body');
    return new Response(data ? new Uint8Array(data) : null, {
      status: data ? 200 : 404,
      headers: { 'Cache-Control': 'no-store' },
    });
  },
};
