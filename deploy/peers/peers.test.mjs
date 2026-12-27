import test from 'node:test';
import assert from 'node:assert/strict';
import { randomBytes } from 'node:crypto';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { once } from 'node:events';
import { edit, merge, observe, allowed, seal, open, canonical } from './engine.mjs';
import { publish, exchange, listen } from './transport.mjs';
import { reconcile } from './agent.mjs';
import relay from './relay.mjs';

const key = randomBytes(32).toString('base64');
const server = canonical(['server', 'Work', 'search']);
const enabled = canonical(['enabled', 'Work', 'search']);
const cfg = { id: 'ai' };
const empty = () => ({ records: {}, observed: {} });
const local = () => ({ current: {}, spaces: { Work: 'id' } });
const remote = { command: 'node', args: ['search.js'] };
const record = edit('other', null, remote);
test('offline edits merge and stale snapshots cannot resurrect deletions', () => {
  const base = edit('a', null, 1);
  const a = edit('a', base, null),
    b = edit('b', base, 2);
  assert.equal(merge(a, base).next.value, null);
  const { conflict } = merge(a, b);
  assert.ok(conflict);
  const resolved = edit('a', conflict, null);
  assert.deepEqual(merge(resolved, b).next, resolved);
  assert.equal(merge(base, a).next.value, null);
  assert.deepEqual(merge(a, edit('b', base, null)).next.clock, { a: 2, b: 1 });
});
test('local observation is idempotent, deletion needs prior presence', () => {
  const s = empty();
  for (const values of [{ [server]: remote }, { [server]: remote }, {}, {}])
    observe('ai', s.records, s.observed, values);
  assert.deepEqual(s.records[server], { clock: { ai: 2 }, value: null });
});
test('pair encryption authenticates channel, key and data', () => {
  const b = seal(key, 'a.b', remote);
  assert.deepEqual(open(key, 'a.b', b), remote);
  assert.throws(() => open(key, 'b.a', b));
  assert.throws(() => open(randomBytes(32).toString('base64'), 'a.b', b));
  b[13] ^= 1;
  assert.throws(() => open(key, 'a.b', b));
});
test('scope filters before publishing, including secrets', () => {
  const secret = canonical(['secret', 'Work', 'search']);
  const state = { records: { [server]: record, [secret]: record } };
  const peer = { id: 'other', key };
  const published = publish(cfg, peer, state);
  assert.deepEqual(Object.keys(open(key, 'ai.other', published).records), [server]);
  assert.equal(allowed({ scope: { search: ['third'] } }, server, 'other'), false);
  assert.equal(allowed({ localOnly: ['search'] }, server, 'other'), false);
  assert.equal(allowed({ shareInputs: ['search'] }, secret, 'other'), true);
  assert.equal(allowed({ scope: { search: 'all' } }, secret, 'other'), false);
});
test('preview performs no writes and imports only disabled definitions when live', async () => {
  const calls = [],
    call = async (...args) => calls.push(args);
  const incoming = [['other', { [server]: record, [enabled]: edit('other', null, true) }]];
  const s = empty();
  await reconcile({ ...cfg, preview: true }, s, local(), incoming, {}, call);
  assert.equal(calls.length, 0);
  const { pending } = await reconcile(cfg, s, local(), incoming, {}, call);
  assert.equal(calls.length, 1);
  assert.equal(calls[0][0], 'servers.create');
  assert.equal(calls[0][1].enable, false);
  assert.equal(Object.keys(pending).length, 1);
  const now = local();
  now.current = { [server]: remote, [enabled]: false };
  await reconcile(cfg, s, now, incoming, { [Object.keys(pending)[0]]: 'accept' }, call);
  assert.equal(calls[1][0], 'servers.enable');
});
test('conflicting installs preserved, review pinned to exact revision', async () => {
  const s = empty(),
    here = local();
  here.current[server] = { command: 'local' };
  const run = (r, d) =>
    reconcile(cfg, s, here, [['other', { [server]: r }]], d, () => assert.fail());
  const review = Object.keys((await run(record)).pending)[0];
  const newer = edit('other', record, null);
  assert.equal(Object.keys((await run(newer, { [review]: 'local' })).pending).length, 1);
  assert.equal(s.records[server].value.command, 'local');
});
test('loopback peer and folder both carry encrypted state', async (t) => {
  const folder = mkdtempSync(join(tmpdir(), 'beacongw-'));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  const peer = { id: 'other', key, address: '127.0.0.1', folder };
  const other = { id: 'other', bind: peer.address, port: 0, peers: [{ ...peer, id: 'ai' }] };
  const state = { records: { [server]: record } };
  const http = listen(other, () => state);
  t.after(() => http.close());
  await once(http, 'listening');
  peer.port = http.address().port;
  assert.deepEqual(await exchange(cfg, peer, empty(), 'direct'), state.records);
  await assert.rejects(exchange(other, other.peers[0], state, 'folder'));
  assert.deepEqual(await exchange(cfg, peer, empty(), 'folder'), state.records);
});
test('relay checks direction and refuses missing credentials', async () => {
  const token = 'a'.repeat(40),
    env = { DEVICES: JSON.stringify({ a: token, b: 'b'.repeat(40) }) };
  const request = (method, auth) =>
    relay.fetch(
      new Request('https://relay/a.b', { method, headers: { Authorization: 'Bearer ' + auth } }),
      env
    );
  assert.equal((await request('GET', token)).status, 403);
  assert.equal((await request('PUT', 'b'.repeat(40))).status, 403);
  assert.equal((await request('GET', '')).status, 403);
});

import broker, { LinearAccount } from './broker.mjs';
test('broker uses separate administrative and device credentials', async () => {
  const env = {
    ORIGIN: 'https://account.example',
    ADMIN: 'a'.repeat(40),
    DEVICES: JSON.stringify({ ai: 'b'.repeat(40) }),
  };
  const req = (path, t) =>
    broker.fetch(
      new Request(env.ORIGIN + path, { method: 'POST', headers: { Authorization: 'Bearer ' + t } }),
      env
    );
  assert.equal((await req('/start', 'b'.repeat(40))).status, 403);
  assert.equal((await req('/mcp', env.ADMIN)).status, 403);
  assert.equal((await req('/mcp', '')).status, 403);
});
test('Linear login is single use and refresh replaces provider token without forwarding device credentials', async (t) => {
  const storage = new Map();
  const account = new LinearAccount(
    {
      storage: {
        get: (k) => storage.get(k),
        put: (k, v) => storage.set(k, v),
        delete: (k) => storage.delete(k),
      },
      blockConcurrencyWhile: (f) => f(),
    },
    { ORIGIN: 'https://account.example' }
  );
  const original = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = original;
  });
  let tokenCalls = 0;
  globalThis.fetch = async (url, opts) => {
    if (url.endsWith('/register')) return Response.json({ client_id: 'test' });
    if (url.endsWith('/token')) {
      tokenCalls++;
      if (tokenCalls === 2) assert.equal(opts.body.get('refresh_token'), 'refresh1');
      return Response.json({
        access_token: 'access' + tokenCalls,
        refresh_token: 'refresh' + tokenCalls,
        expires_in: 3600,
      });
    }
    assert.equal(url, 'https://mcp.linear.app/mcp');
    assert.equal(opts.headers.get('Authorization'), 'Bearer access2');
    assert.equal(opts.headers.get('Cookie'), null);
    return new Response('ok');
  };
  const login = new URL(await (await account.start()).text());
  const url = new URL('https://account.example/callback?code=code');
  assert.equal((await account.callback(url)).status, 400);
  url.searchParams.set('state', login.searchParams.get('state'));
  assert.equal((await account.callback(url)).status, 200);
  assert.equal((await account.callback(url)).status, 400);
  storage.get('session').expires = 0;
  const res = await account.fetch(
    new Request('https://account.example/mcp', {
      headers: { Authorization: 'Bearer device', Cookie: 'private' },
    })
  );
  assert.equal(await res.text(), 'ok');
  assert.equal(storage.get('session').refresh, 'refresh2');
});
test('relay stores an opaque snapshot and only recipient can read it', async () => {
  const db = new Map();
  const env = {
    DEVICES: JSON.stringify({ a: 'a'.repeat(40), b: 'b'.repeat(40) }),
    DB: {
      prepare: () => ({ bind: (k, v) => ({ run: () => db.set(k, v), first: () => db.get(k) }) }),
    },
  };
  const b = seal(key, 'a.b', remote);
  const req = (id, method, body) =>
    relay.fetch(
      new Request('https://relay/a.b', {
        method,
        body,
        headers: {
          Authorization: 'Bearer ' + id.repeat(40),
          'content-length': String(body?.length || 0),
        },
      }),
      env
    );
  assert.equal((await req('a', 'PUT', b)).status, 204);
  const res = await req('b', 'GET');
  assert.deepEqual(open(key, 'a.b', Buffer.from(await res.arrayBuffer())), remote);
});
test('credential approval is pinned to a matching server and never starts it', async () => {
  const k = canonical(['secret', 'Work', 'search']);
  const policy = { ...cfg, shareInputs: ['search'] },
    s = empty(),
    here = local();
  here.current[server] = remote;
  const entries = { [server]: record, [k]: edit('other', null, { API_KEY: 'example' }) };
  const calls = [],
    call = async (...args) => calls.push(args);
  const run = (d) => reconcile(policy, s, here, [['other', entries]], d, call);
  const id = Object.keys((await run({})).pending)[0];
  assert.equal(calls.length, 0);
  here.current[server] = { command: 'different' };
  await run({ [id]: 'accept' });
  assert.equal(calls.length, 0);
  here.current[server] = remote;
  await run({ [id]: 'accept' });
  assert.equal(calls.length, 1);
  assert.equal(calls[0][0], 'servers.configure');
});
test('daemon preflight refuses unrelated removals', async () => {
  const { preflight } = await import('./gateway.mjs');
  const folder = mkdtempSync(join(tmpdir(), 'peer-check-'));
  const { writeFileSync } = await import('node:fs');
  writeFileSync(join(folder, 'id.json'), '{}');
  try {
    await assert.rejects(
      preflight(
        'id',
        async (_, p) => ({ dry_run: p.dry_run, removed: ['existing'], added: [] }),
        folder
      ),
      /out of sync/
    );
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});
test('peer offline leaves local state usable and a later reconnect imports a new server once', async () => {
  const s = empty(),
    here = local(),
    calls = [];
  const call = async (...args) => calls.push(args);
  await reconcile(cfg, s, here, [], {}, call);
  assert.equal(calls.length, 0);
  const incoming = [['other', { [server]: record }]];
  await reconcile(cfg, s, here, incoming, {}, call);
  here.current = { [server]: remote, [enabled]: false };
  await reconcile(cfg, s, here, [], {}, call);
  await reconcile(cfg, s, here, incoming, {}, call);
  assert.equal(calls.length, 1);
  assert.equal(calls[0][0], 'servers.create');
});

import { identify, storeModule, options, grant, unpack, runner } from './wasm.mjs';
import { writeFileSync } from 'node:fs';
test('WASM approval stays local, requires the exact module and never grants network or host environment', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'wasi-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const bytes = Buffer.from('0061736d01000000', 'hex'),
    hash = identify(bytes);
  const def = { command: runner, args: [hash], wasm: bytes.toString('base64') };
  assert.throws(() => unpack({ ...def, env: { NODE_OPTIONS: 'bad' } }, dir));
  assert.throws(() => unpack({ ...def, args: [hash, '--dir=/'] }, dir));
  assert.throws(() => storeModule(bytes, 'a'.repeat(64), dir));
  assert.throws(() => identify(Buffer.from('not wasm')));
  unpack(def, dir);
  assert.throws(() => options(hash, dir), /approval/);
  grant(hash, false, dir);
  const flags = options(hash, dir);
  assert.ok(flags.some((v) => v.includes('inherit-network=n') && v.includes('inherit-env=n')));
  assert.ok(flags.some((v) => v.includes('fuel=') && v.includes('max-memory-size=')));
  assert.ok(!flags.includes('--dir'));
  grant(hash, true, dir);
  assert.ok(options(hash, dir).includes('--dir'));
  writeFileSync(join(dir, hash + '.wasm'), Buffer.from('0061736d01000000000100', 'hex'));
  assert.throws(() => options(hash, dir), /digest/);
});
test('WASM-only sync refuses native additions even after review', async () => {
  const policy = { ...cfg, wasmOnly: true },
    s = empty(),
    here = local();
  const calls = [];
  const run = (d) =>
    reconcile(policy, s, here, [['other', { [server]: record }]], d, async (...args) =>
      calls.push(args)
    );
  const review = Object.keys((await run({})).pending)[0];
  await run({ [review]: 'accept' });
  assert.equal(calls.length, 0);
});
