import test from 'node:test';
import assert from 'node:assert/strict';
import { mcp } from './mcp.js';

const url = 'https://server.example/mcp';
async function rpc(method, params = {}, endpoint = url, record) {
  const request = new Request('https://gateway.example/mcp', {
    method: 'POST',
    headers: {
      authorization: 'Bearer downstream',
      cookie: 'session=private',
      accept: 'application/json, text/event-stream',
      'content-type': 'application/json',
    },
    body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params }),
  });
  return (
    await mcp(request, { SERVERS: { docs: endpoint }, UPSTREAM_docs: 'private' }, ['docs'], record)
  ).json();
}

test('ungranted server is rejected before any fetch', async (t) => {
  const fetch = t.mock.method(globalThis, 'fetch', () => {
    throw Error();
  });
  const result = await rpc('tools/call', { name: 'other.lookup' });
  assert.equal(result.error.code, -32602);
  assert.equal(fetch.mock.callCount(), 0);
});

test('no HTTP, redirects, or forwarding of client credentials', async (t) => {
  const fetch = t.mock.method(globalThis, 'fetch', () =>
    Response.redirect('https://other.example')
  );
  assert.equal((await rpc('tools/list', {}, 'http://server.example')).error.code, -32603);
  assert.equal(fetch.mock.callCount(), 0);
  assert.equal((await rpc('tools/list')).error.code, -32603);
  assert.equal(fetch.mock.callCount(), 1);
  const [target, init] = fetch.mock.calls[0].arguments;
  assert.equal(String(target), url);
  assert.equal(init.redirect, 'manual');
  assert.equal(init.headers.get('authorization'), 'Bearer private');
  assert.equal(init.headers.has('cookie'), false);
});

test('lists qualified tools and strips only the server prefix on calls', async (t) => {
  const seen = [];
  t.mock.method(globalThis, 'fetch', async (_, init) => {
    if (init.method === 'GET') return new Response(null, { status: 405 });
    const { method, params, id } = JSON.parse(init.body);
    if (method === 'notifications/initialized') return new Response(null, { status: 202 });
    const results = {
      initialize: {
        protocolVersion: '2025-11-25',
        capabilities: { tools: {} },
        serverInfo: { name: 'docs', version: '1' },
      },
      'tools/list': { tools: [{ name: 'search.v1', inputSchema: { type: 'object' } }] },
      'tools/call': { content: [{ type: 'text', text: 'ok' }] },
    };
    if (method === 'tools/call') seen.push(params.name);
    return Response.json({ jsonrpc: '2.0', id, result: results[method] });
  });
  assert.equal((await rpc('tools/list')).result.tools[0].name, 'docs.search.v1');
  assert.equal((await rpc('tools/call', { name: 'docs.search.v1' })).result.content[0].text, 'ok');
  assert.deepEqual(seen, ['search.v1']);
  const events = [];
  await rpc(
    'tools/call',
    { name: 'docs.search.v1', arguments: { query: 'private' } },
    url,
    async (...e) => events.push(e)
  );
  assert.deepEqual(events, [['docs', 'ok']]);
});
