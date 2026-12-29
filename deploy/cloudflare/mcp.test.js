import test from 'node:test';
import assert from 'node:assert/strict';
import { mcp } from './mcp.js';

const url = 'https://server.example/mcp';
async function rpc(method, params = {}, endpoint = url, record, extraEnv = {}, path = '/mcp') {
  const request = new Request('https://gateway.example' + path, {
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
    await mcp(
      request,
      { SERVERS: { docs: endpoint }, UPSTREAM_docs: 'private', ...extraEnv },
      ['docs'],
      record
    )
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
  const env = { CODE_LOADER: {}, CODE_READS: { docs: ['search.v1'], other: ['hidden'] } };
  const publicList = await rpc('tools/list', {}, url, undefined, env, '/public/mcp');
  assert.deepEqual(
    publicList.result.tools.map((t) => t.name),
    ['docs.search.v1']
  );
  const denied = await rpc(
    'tools/call',
    { name: 'execute_code', arguments: { code: 'return 1' } },
    url,
    undefined,
    env,
    '/public/mcp'
  );
  assert.equal(denied.error.code, -32602);
  const compact = await rpc('tools/list', {}, url, undefined, env);
  assert.deepEqual(
    compact.result.tools.map((t) => t.name),
    ['query_tools', 'execute_code']
  );
  const query = (query) =>
    rpc(
      'tools/call',
      { name: 'query_tools', arguments: { query, exact: true } },
      url,
      undefined,
      env
    );
  assert.equal(
    JSON.parse((await query('docs.search.v1')).result.content[0].text).inputSchema.type,
    'object'
  );
  assert.equal((await query('other.hidden')).error.code, -32602);
  const events = [];
  await rpc(
    'tools/call',
    { name: 'docs.search.v1', arguments: { query: 'private' } },
    url,
    async (...e) => events.push(e)
  );
  assert.deepEqual(events, [['docs', 'ok']]);
});

test('allows pinned query strings and custom upstream auth headers', async (t) => {
  const fetch = t.mock.method(globalThis, 'fetch', async (_, init) => {
    if (init.method === 'GET') return new Response(null, { status: 405 });
    const { method, id } = JSON.parse(init.body);
    if (method === 'notifications/initialized') return new Response(null, { status: 202 });
    const results = {
      initialize: {
        protocolVersion: '2025-11-25',
        capabilities: { tools: {} },
        serverInfo: { name: 'docs', version: '1' },
      },
      'tools/list': { tools: [{ name: 'ping', inputSchema: { type: 'object' } }] },
    };
    return Response.json({ jsonrpc: '2.0', id, result: results[method] });
  });
  const queryUrl = 'https://server.example/mcp?tools=catalog';
  const res = await rpc('tools/list', {}, queryUrl, undefined, {
    UPSTREAM_HEADERS: { docs: 'CONTEXT7_API_KEY' },
  });
  assert.equal(res.result.tools[0].name, 'docs.ping');
  const [target, init] = fetch.mock.calls[0].arguments;
  assert.equal(String(target), queryUrl);
  assert.equal(init.headers.get('context7_api_key'), 'private');
  assert.equal(init.headers.has('authorization'), false);

  assert.equal((await rpc('tools/list', {}, 'https://server.example/mcp#frag')).error.code, -32603);
  assert.equal(
    (await rpc('tools/list', {}, url, undefined, { UPSTREAM_HEADERS: { docs: 'bad header\r\n' } }))
      .error.code,
    -32603
  );
});

test('service bindings, extra headers, dynamic OAuth token, and resilient multi-upstream listTools', async (t) => {
  const seenHeaders = [];
  const fakeBinding = {
    async fetch(url, init) {
      if (init.method === 'GET') return new Response(null, { status: 405 });
      seenHeaders.push(Object.fromEntries(new Headers(init.headers).entries()));
      const { method, id } = JSON.parse(init.body);
      if (method === 'notifications/initialized') return new Response(null, { status: 202 });
      const results = {
        initialize: {
          protocolVersion: '2025-11-25',
          capabilities: { tools: {} },
          serverInfo: { name: 'svc', version: '1' },
        },
        'tools/list': {
          tools: [{ name: 'search', inputSchema: { type: 'object' } }],
        },
      };
      return Response.json({ jsonrpc: '2.0', id, result: results[method] });
    },
  };
  t.mock.method(globalThis, 'fetch', async () => {
    throw new Error('upstream down');
  });

  const env = {
    SERVERS: {
      svc: 'service://MY_MCP_WORKER/mcp',
      broken: 'https://down.example.com/mcp',
    },
    MY_MCP_WORKER: fakeBinding,
    UPSTREAM_HEADERS_JSON_svc: JSON.stringify({
      'CF-Access-Client-Id': 'cid',
      'CF-Access-Client-Secret': 'csec',
    }),
  };
  const events = [];
  const req = new Request('https://gateway.example/mcp', {
    method: 'POST',
    headers: { 'content-type': 'application/json', accept: 'application/json, text/event-stream' },
    body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/list', params: {} }),
  });
  const res = await mcp(
    req,
    env,
    ['svc', 'broken'],
    async (server, outcome) => {
      events.push([server, outcome]);
    },
    { getUpstreamToken: async (id) => (id === 'svc' ? 'oauth_tok_xyz' : null) }
  );
  const body = await res.json();
  assert.deepEqual(
    body.result.tools.map((tool) => tool.name),
    ['svc.search']
  );
  assert.deepEqual(events, [['broken', 'list_failed']]);
  assert.equal(seenHeaders[0]['authorization'], 'Bearer oauth_tok_xyz');
  assert.equal(seenHeaders[0]['cf-access-client-id'], 'cid');
  assert.equal(seenHeaders[0]['cf-access-client-secret'], 'csec');
});
