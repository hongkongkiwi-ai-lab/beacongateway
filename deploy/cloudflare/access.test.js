import test from 'node:test';
import assert from 'node:assert/strict';
import { accessConfig, extractAccessJwt, verifyAccessJwtWithJwk } from './access.js';

function b64url(bytes) {
  let bin = '';
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

async function signJwt(privateKey, header, payload) {
  const head = b64url(new TextEncoder().encode(JSON.stringify(header)));
  const body = b64url(new TextEncoder().encode(JSON.stringify(payload)));
  const sig = new Uint8Array(
    await crypto.subtle.sign(
      { name: 'RSASSA-PKCS1-v1_5' },
      privateKey,
      new TextEncoder().encode(head + '.' + body)
    )
  );
  return head + '.' + body + '.' + b64url(sig);
}

test('verifies valid RS256 Cloudflare Access JWT and rejects bad aud/exp/email', async () => {
  const { publicKey, privateKey } = await crypto.subtle.generateKey(
    {
      name: 'RSASSA-PKCS1-v1_5',
      modulusLength: 2048,
      publicExponent: new Uint8Array([1, 0, 1]),
      hash: 'SHA-256',
    },
    true,
    ['sign', 'verify']
  );
  const jwk = await crypto.subtle.exportKey('jwk', publicKey);
  const now = Math.floor(Date.now() / 1000);
  const cfg = accessConfig({
    CF_ACCESS_TEAM_DOMAIN: 'myteam.cloudflareaccess.com',
    CF_ACCESS_AUD: 'aud-123',
    CF_ACCESS_ADMIN_EMAILS: 'andy@example.com',
  });
  assert.equal(cfg.teamUrl, 'https://myteam.cloudflareaccess.com');

  const validToken = await signJwt(
    privateKey,
    { alg: 'RS256', kid: 'k1' },
    { iss: 'https://myteam.cloudflareaccess.com', aud: ['aud-123'], email: 'andy@example.com', exp: now + 300 }
  );
  const ok = await verifyAccessJwtWithJwk(validToken, jwk, cfg);
  assert.equal(ok.email, 'andy@example.com');

  const wrongAud = await signJwt(
    privateKey,
    { alg: 'RS256', kid: 'k1' },
    { iss: 'https://myteam.cloudflareaccess.com', aud: ['other'], email: 'andy@example.com', exp: now + 300 }
  );
  assert.equal(await verifyAccessJwtWithJwk(wrongAud, jwk, cfg), null);

  const expired = await signJwt(
    privateKey,
    { alg: 'RS256', kid: 'k1' },
    { iss: 'https://myteam.cloudflareaccess.com', aud: ['aud-123'], email: 'andy@example.com', exp: now - 10 }
  );
  assert.equal(await verifyAccessJwtWithJwk(expired, jwk, cfg), null);

  const wrongEmail = await signJwt(
    privateKey,
    { alg: 'RS256', kid: 'k1' },
    { iss: 'https://myteam.cloudflareaccess.com', aud: ['aud-123'], email: 'intruder@example.com', exp: now + 300 }
  );
  assert.equal(await verifyAccessJwtWithJwk(wrongEmail, jwk, cfg), null);

  const req = new Request('https://beacongw.starship.nexus/admin/list', {
    headers: { 'Cf-Access-Jwt-Assertion': validToken },
  });
  assert.equal(extractAccessJwt(req), validToken);
});
