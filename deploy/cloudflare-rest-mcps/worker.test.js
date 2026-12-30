import assert from 'node:assert/strict';
import test from 'node:test';
import { handleRequest } from './worker.js';

async function rpc(
  path,
  method,
  params = {},
  env = { MCP_TOKEN: 'test-token' },
  fetchImpl = fetch,
  headers = null
) {
  const effectiveEnv = Object.hasOwn(env, 'MCP_TOKEN') ? env : { MCP_TOKEN: 'test-token', ...env };
  const effectiveHeaders =
    headers ?? (effectiveEnv.MCP_TOKEN ? { authorization: 'Bearer ' + effectiveEnv.MCP_TOKEN } : {});
  const req = new Request('https://rest-mcps.internal' + path, {
    method: 'POST',
    headers: { 'content-type': 'application/json', ...effectiveHeaders },
    body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params }),
  });
  const res = await handleRequest(req, effectiveEnv, fetchImpl);
  return { status: res.status, body: res.status === 202 ? null : await res.json() };
}

test('health endpoint lists all hosted REST MCP servers', async () => {
  const res = await handleRequest(new Request('https://rest-mcps.internal/health'));
  assert.equal(res.status, 200);
  const data = await res.json();
  assert.equal(data.ok, true);
  assert.deepEqual(data.servers, ['brave', 'tavily', 'home-assistant', 'sequential-thinking']);
});

test('enforces MCP_TOKEN bearer auth and fails closed when unset', async () => {
  const unset = await rpc('/brave/mcp', 'tools/list', {}, { MCP_TOKEN: undefined }, fetch, {});
  assert.equal(unset.status, 401);
  const env = { MCP_TOKEN: 'secret-123' };
  const unauth = await rpc('/brave/mcp', 'tools/list', {}, env, fetch, {});
  assert.equal(unauth.status, 401);
  const authed = await rpc('/brave/mcp', 'tools/list', {}, env, fetch, {
    authorization: 'Bearer secret-123',
  });
  assert.equal(authed.status, 200);
  assert.equal(authed.body.result.tools.length, 2);
});

test('brave_web_search calls Brave API and returns normalized results', async () => {
  const fakeFetch = async (url, init) => {
    assert.match(String(url), /api\.search\.brave\.com\/res\/v1\/web\/search/);
    assert.equal(init.headers['X-Subscription-Token'], 'bk_test');
    return Response.json({
      web: { results: [{ title: 'Cloudflare', url: 'https://cloudflare.com', description: 'Edge' }] },
    });
  };
  const { body } = await rpc(
    '/brave/mcp',
    'tools/call',
    { name: 'brave_web_search', arguments: { query: 'cloudflare', count: 5 } },
    { BRAVE_API_KEY: 'bk_test' },
    fakeFetch
  );
  const parsed = JSON.parse(body.result.content[0].text);
  assert.equal(parsed.results[0].title, 'Cloudflare');
});

test('tavily_search posts to Tavily API', async () => {
  const fakeFetch = async (url, init) => {
    assert.equal(url, 'https://api.tavily.com/search');
    const payload = JSON.parse(init.body);
    assert.equal(payload.api_key, 'tv_test');
    assert.equal(payload.query, 'mcp');
    return Response.json({ answer: 'Model Context Protocol', results: [] });
  };
  const { body } = await rpc(
    '/tavily/mcp',
    'tools/call',
    { name: 'tavily_search', arguments: { query: 'mcp' } },
    { TAVILY_API_KEY: 'tv_test' },
    fakeFetch
  );
  const parsed = JSON.parse(body.result.content[0].text);
  assert.equal(parsed.answer, 'Model Context Protocol');
});

test('home-assistant ha_list_states filters by domain', async () => {
  const fakeFetch = async (url, init) => {
    assert.equal(url, 'https://ha.example.com/api/states');
    assert.equal(init.headers.Authorization, 'Bearer ha_tok');
    return Response.json([
      { entity_id: 'light.desk', state: 'on', attributes: { friendly_name: 'Desk Light' } },
      { entity_id: 'switch.fan', state: 'off', attributes: { friendly_name: 'Fan' } },
    ]);
  };
  const { body } = await rpc(
    '/home-assistant/mcp',
    'tools/call',
    { name: 'ha_list_states', arguments: { domain: 'light' } },
    { HOME_ASSISTANT_URL: 'https://ha.example.com', HOME_ASSISTANT_TOKEN: 'ha_tok' },
    fakeFetch
  );
  const parsed = JSON.parse(body.result.content[0].text);
  assert.equal(parsed.length, 1);
  assert.equal(parsed[0].entity_id, 'light.desk');
});

test('sequentialthinking echoes structured thought metadata', async () => {
  const { body } = await rpc('/sequential-thinking/mcp', 'tools/call', {
    name: 'sequentialthinking',
    arguments: { thought: 'Step 1', thoughtNumber: 1, totalThoughts: 3, nextThoughtNeeded: true },
  });
  const parsed = JSON.parse(body.result.content[0].text);
  assert.equal(parsed.thoughtNumber, 1);
  assert.equal(parsed.nextThoughtNeeded, true);
});
