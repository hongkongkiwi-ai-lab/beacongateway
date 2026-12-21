import { spawn, execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync, rmSync } from 'node:fs';
import { TOTP } from 'otpauth';
import assert from 'node:assert/strict';
import { chromium } from '@playwright/test';
import { challenge } from './oauth.js';
import { setTimeout as wait } from 'node:timers/promises';
const origin = 'https://127.0.0.1:8797';
import './build.mjs';
const state = '.assets/state-' + crypto.randomUUID();
const config = '.assets/test.jsonc';
const key = crypto.randomUUID();
const otp = new TOTP();
const redirect_uri = 'https://client.example/callback';
writeFileSync(
  config,
  readFileSync('wrangler.jsonc', 'utf8')
    .replace('"worker.js"', '"../worker.js"')
    .replace(/"build":.*\n/, '')
    .replace('"SERVER_AUTH": {}', '"SERVER_AUTH":{"context7":["oauth"]}')
    .replace('"OAUTH_CLIENTS": {}', '"OAUTH_CLIENTS":{"test":"' + redirect_uri + '"}')
    .replace(
      '"PUBLIC_SERVERS": {}',
      '"PUBLIC_SERVERS":{"cloudflare":"https://docs.mcp.cloudflare.com/mcp"}'
    )
);
execFileSync('wrangler', ['d1', 'migrations', 'apply', 'USAGE', '--local', '--persist-to', state], {
  stdio: 'ignore',
});
writeFileSync(
  '.assets/.dev.vars',
  'ADMIN_KEY=' + key + '\nTOTP_SECRET=' + otp.secret.base32 + '\n',
  { mode: 0o600 }
);
const worker = spawn(
  'wrangler',
  [
    'dev',
    '--local',
    '--config',
    config,
    '--port',
    '8797',
    '--local-protocol',
    'https',
    '--persist-to',
    state,
  ],
  { stdio: 'inherit' }
);
let browser;
try {
  browser = await chromium.launch();
  const page = await browser.newPage({ ignoreHTTPSErrors: true });
  page.setDefaultTimeout(15000);
  page.on('pageerror', (e) => console.error(e.message));
  const http = page.request;
  for (let i = 0; i < 60; i++) {
    if (
      await http
        .get(origin)
        .then((r) => r.ok())
        .catch(() => false)
    )
      break;
    await wait(500);
  }
  await page.goto(origin);
  await page.getByLabel('Administrator key').fill(key);
  await page.getByLabel('Authenticator code').fill(otp.generate());
  await page.getByText('Sign in', { exact: true }).click();
  await page.getByText('Members', { exact: true }).click();
  await page.getByText('Add member', { exact: true }).first().click();
  await page.getByLabel('Member name').fill('Test');
  await page.getByLabel('cloudflare').check();
  await page.getByText('Create member').click();
  const member = await page.locator('pre').innerText();
  await page.getByText('I saved it').click();
  const post = async (path, data, status, auth, form = false) => {
    const headers = { origin, ...(auth ? { authorization: 'Bearer ' + auth } : {}) };
    const r = await http.post(origin + path, { headers, ...(form ? { form: data } : { data }) });
    assert.equal(r.status(), status, path + ' ' + r.status());
    return r.json();
  };
  const admin = await post('/admin/list', {}, 200);
  await post('/admin/create', { label: 'OAuth-only', days: 1, servers: ['context7'] }, 400);
  const direct = await post(
    '/admin/create',
    { label: 'Direct', days: 1, servers: ['cloudflare'] },
    201
  );
  const [directRow] = (await post('/admin/list', {}, 200)).clients.filter(
    (c) => c.label === 'Direct'
  );
  await post('/member/revoke', { id: directRow.id }, 404, member);
  await post('/admin/revoke', { id: directRow.id }, 200);
  await post('/mcp', {}, 401, direct.key);
  const owner = admin.clients.find((c) => c.kind === 'member');
  await post('/member/create', { servers: ['context7'], label: 'test', days: 1 }, 400, member);
  await post('/member/revoke', { id: owner.id }, 404, member);
  const issued = await post(
    '/member/create',
    { servers: ['cloudflare'], label: 'test', days: 1 },
    201,
    member
  );
  await post('/mcp', {}, 401, member);
  await post('/mcp', {}, 401);
  await post('/public/mcp', {}, 403, issued.key);
  const verifier = 'a'.repeat(64);
  const params = { client_id: 'test', resource: origin + '/mcp', redirect_uri };
  const query = new URLSearchParams({
    ...params,
    response_type: 'code',
    state: 'check',
    code_challenge_method: 'S256',
    code_challenge: await challenge(verifier),
  }).toString();
  const consentPage = await browser.newPage({ ignoreHTTPSErrors: true });
  await consentPage.goto(origin + '/authorize?' + query);
  await consentPage.getByLabel('Member sign-in key').fill(member);
  await consentPage.getByText('Sign in', { exact: true }).click();
  await consentPage.getByRole('heading', { name: 'Authorize test' }).waitFor();
  assert.equal(await consentPage.getByRole('checkbox').count(), 1);
  await consentPage.close();
  const { redirect } = await post(
    '/member/approve',
    { query, servers: ['cloudflare'] },
    201,
    member
  );
  assert.equal(new URL(redirect).searchParams.get('state'), 'check');
  await post(
    '/member/approve',
    { query: query.replace('client.example', 'other.example'), servers: ['cloudflare'] },
    400,
    member
  );
  const grant = {
    ...params,
    code: new URL(redirect).searchParams.get('code'),
    grant_type: 'authorization_code',
    code_verifier: verifier,
  };
  await post('/token', { ...grant, code_verifier: 'b'.repeat(64) }, 400, null, true);
  await post('/token', { ...grant, resource: 'https://other.example/mcp' }, 400, null, true);
  const result = await post('/token', grant, 200, null, true);
  await post('/token', grant, 400, null, true);
  for (const auth of [result.access_token, issued.key, null]) {
    const r = await http.post(origin + (auth ? '/mcp' : '/public/mcp'), {
      headers: {
        origin,
        accept: 'application/json, text/event-stream',
        ...(auth ? { authorization: 'Bearer ' + auth } : {}),
      },
      data: { jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'context7.denied' } },
    });
    assert.equal((await r.json()).error?.code, -32602);
  }
  await page.getByText('Stats', { exact: true }).click();
  await page.locator('.stat').filter({ hasText: 'Failed or denied' }).waitFor();
  assert.equal(await page.locator('.bars button').count(), 24);
  await page.getByLabel('Reporting period').selectOption('7');
  assert.equal(await page.locator('.bars button').count(), 7);
  await page.getByLabel('Group calls by').selectOption('actor');
  await page.locator('.row').filter({ hasText: 'Anonymous' }).waitFor();
  assert.ok(
    (await post('/admin/stats', {}, 200)).events.some(
      (e) => e.outcome === 'denied' && e.actor.startsWith('Test')
    )
  );
  const account = await browser.newPage({ ignoreHTTPSErrors: true });
  await account.setViewportSize({ width: 390, height: 844 });
  await account.goto(origin + '/account');
  await account.getByLabel('Member sign-in key').fill(member);
  await account.getByText('Sign in', { exact: true }).click();
  await account.getByText('New API key').click();
  assert.equal(await account.getByRole('checkbox').count(), 1);
  await account.getByLabel('Client name').fill('Mobile');
  await account.getByLabel('cloudflare').check();
  await account.getByText('Issue key').click();
  await account.getByText('I saved it').click();
  assert.equal(
    await account.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
    true
  );
  await post('/admin/revoke', { id: owner.id }, 200);
  for (const auth of [issued.key, result.access_token]) await post('/mcp', {}, 401, auth);
  console.log('Local console, scope, OAuth, usage and revocation passed');
} finally {
  await browser?.close();
  worker.kill();
  rmSync(config, { force: true });
  rmSync('.assets/.dev.vars', { force: true });
  rmSync(state, { recursive: true, force: true });
}
