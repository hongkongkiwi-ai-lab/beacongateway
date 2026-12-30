const PROTOCOL_VERSION = '2025-11-25';
const encoder = new TextEncoder();

function timingSafeEqual(a, b) {
  const ab = encoder.encode(a);
  const bb = encoder.encode(b);
  if (ab.length !== bb.length) return false;
  let diff = 0;
  for (let i = 0; i < ab.length; i++) diff |= ab[i] ^ bb[i];
  return diff === 0;
}

function isAuthorized(request, env) {
  if (!env?.MCP_TOKEN) return false;
  const auth = request.headers.get('authorization') ?? '';
  return timingSafeEqual(auth, 'Bearer ' + env.MCP_TOKEN);
}

function jsonRpcResult(id, result) {
  return Response.json({ jsonrpc: '2.0', id, result });
}

function jsonRpcError(id, code, message) {
  return Response.json({ jsonrpc: '2.0', id: id ?? null, error: { code, message } });
}

function textResult(data, isError = false) {
  return {
    content: [{ type: 'text', text: typeof data === 'string' ? data : JSON.stringify(data, null, 2) }],
    ...(isError ? { isError: true } : {}),
  };
}

const SERVERS = {
  brave: {
    info: { name: 'brave-search-worker', version: '1.0.0' },
    tools: [
      {
        name: 'brave_web_search',
        description: 'Search the web using the Brave Search API.',
        inputSchema: {
          type: 'object',
          properties: {
            query: { type: 'string', description: 'Search query' },
            count: { type: 'integer', minimum: 1, maximum: 20, default: 10 },
            offset: { type: 'integer', minimum: 0, maximum: 9, default: 0 },
          },
          required: ['query'],
        },
        async call(args, env, fetchImpl) {
          if (!env.BRAVE_API_KEY) throw new Error('BRAVE_API_KEY is not configured');
          const url = new URL('https://api.search.brave.com/res/v1/web/search');
          url.searchParams.set('q', String(args.query ?? ''));
          if (args.count) url.searchParams.set('count', String(Math.min(20, Math.max(1, Number(args.count)))));
          if (args.offset) url.searchParams.set('offset', String(Math.min(9, Math.max(0, Number(args.offset)))));
          const res = await fetchImpl(url, {
            headers: {
              Accept: 'application/json',
              'X-Subscription-Token': env.BRAVE_API_KEY,
            },
            signal: AbortSignal.timeout(15000),
          });
          if (!res.ok) throw new Error('Brave Search API error: HTTP ' + res.status);
          const data = await res.json();
          const results = (data.web?.results ?? []).map((r) => ({
            title: r.title,
            url: r.url,
            description: r.description,
          }));
          return textResult({ query: args.query, results });
        },
      },
      {
        name: 'brave_news_search',
        description: 'Search recent news articles using the Brave Search API.',
        inputSchema: {
          type: 'object',
          properties: {
            query: { type: 'string', description: 'News search query' },
            count: { type: 'integer', minimum: 1, maximum: 20, default: 10 },
          },
          required: ['query'],
        },
        async call(args, env, fetchImpl) {
          if (!env.BRAVE_API_KEY) throw new Error('BRAVE_API_KEY is not configured');
          const url = new URL('https://api.search.brave.com/res/v1/news/search');
          url.searchParams.set('q', String(args.query ?? ''));
          if (args.count) url.searchParams.set('count', String(Math.min(20, Math.max(1, Number(args.count)))));
          const res = await fetchImpl(url, {
            headers: {
              Accept: 'application/json',
              'X-Subscription-Token': env.BRAVE_API_KEY,
            },
            signal: AbortSignal.timeout(15000),
          });
          if (!res.ok) throw new Error('Brave News API error: HTTP ' + res.status);
          const data = await res.json();
          const results = (data.results ?? []).map((r) => ({
            title: r.title,
            url: r.url,
            description: r.description,
            age: r.age,
          }));
          return textResult({ query: args.query, results });
        },
      },
    ],
  },

  tavily: {
    info: { name: 'tavily-worker', version: '1.0.0' },
    tools: [
      {
        name: 'tavily_search',
        description: 'Search the web using Tavily AI Search API.',
        inputSchema: {
          type: 'object',
          properties: {
            query: { type: 'string', description: 'Search query' },
            search_depth: { type: 'string', enum: ['basic', 'advanced'], default: 'basic' },
            max_results: { type: 'integer', minimum: 1, maximum: 20, default: 5 },
            include_answer: { type: 'boolean', default: true },
          },
          required: ['query'],
        },
        async call(args, env, fetchImpl) {
          if (!env.TAVILY_API_KEY) throw new Error('TAVILY_API_KEY is not configured');
          const res = await fetchImpl('https://api.tavily.com/search', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
              api_key: env.TAVILY_API_KEY,
              query: String(args.query ?? ''),
              search_depth: args.search_depth ?? 'basic',
              max_results: args.max_results ?? 5,
              include_answer: args.include_answer ?? true,
            }),
            signal: AbortSignal.timeout(20000),
          });
          if (!res.ok) throw new Error('Tavily API error: HTTP ' + res.status);
          return textResult(await res.json());
        },
      },
      {
        name: 'tavily_extract',
        description: 'Extract clean content from one or more URLs via Tavily Extract API.',
        inputSchema: {
          type: 'object',
          properties: {
            urls: { type: 'array', items: { type: 'string' }, minItems: 1 },
          },
          required: ['urls'],
        },
        async call(args, env, fetchImpl) {
          if (!env.TAVILY_API_KEY) throw new Error('TAVILY_API_KEY is not configured');
          const res = await fetchImpl('https://api.tavily.com/extract', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
              api_key: env.TAVILY_API_KEY,
              urls: Array.isArray(args.urls) ? args.urls : [],
            }),
            signal: AbortSignal.timeout(20000),
          });
          if (!res.ok) throw new Error('Tavily Extract API error: HTTP ' + res.status);
          return textResult(await res.json());
        },
      },
    ],
  },

  'home-assistant': {
    info: { name: 'home-assistant-worker', version: '1.0.0' },
    tools: [
      {
        name: 'ha_list_states',
        description: 'List Home Assistant entity states, optionally filtered by domain prefix (e.g. light, switch, climate).',
        inputSchema: {
          type: 'object',
          properties: {
            domain: { type: 'string', description: 'Optional entity domain filter (e.g. light, sensor)' },
          },
        },
        async call(args, env, fetchImpl) {
          if (!env.HOME_ASSISTANT_URL || !env.HOME_ASSISTANT_TOKEN) {
            throw new Error('HOME_ASSISTANT_URL and HOME_ASSISTANT_TOKEN must be configured');
          }
          const base = env.HOME_ASSISTANT_URL.replace(/\/+$/, '');
          const res = await fetchImpl(base + '/api/states', {
            headers: {
              Authorization: 'Bearer ' + env.HOME_ASSISTANT_TOKEN,
              Accept: 'application/json',
            },
            signal: AbortSignal.timeout(15000),
          });
          if (!res.ok) throw new Error('Home Assistant API error: HTTP ' + res.status);
          let states = await res.json();
          if (args?.domain) {
            const prefix = String(args.domain).toLowerCase() + '.';
            states = states.filter((s) => String(s.entity_id ?? '').toLowerCase().startsWith(prefix));
          }
          return textResult(
            states.map((s) => ({
              entity_id: s.entity_id,
              state: s.state,
              friendly_name: s.attributes?.friendly_name,
            }))
          );
        },
      },
      {
        name: 'ha_get_state',
        description: 'Get full state and attributes of a single Home Assistant entity.',
        inputSchema: {
          type: 'object',
          properties: {
            entity_id: { type: 'string', description: 'Entity ID (e.g. light.living_room)' },
          },
          required: ['entity_id'],
        },
        async call(args, env, fetchImpl) {
          if (!env.HOME_ASSISTANT_URL || !env.HOME_ASSISTANT_TOKEN) {
            throw new Error('HOME_ASSISTANT_URL and HOME_ASSISTANT_TOKEN must be configured');
          }
          const entityId = String(args.entity_id ?? '').trim();
          if (!/^[a-z0-9_]+\.[a-z0-9_]+$/i.test(entityId)) throw new Error('Invalid entity_id');
          const base = env.HOME_ASSISTANT_URL.replace(/\/+$/, '');
          const res = await fetchImpl(base + '/api/states/' + encodeURIComponent(entityId), {
            headers: {
              Authorization: 'Bearer ' + env.HOME_ASSISTANT_TOKEN,
              Accept: 'application/json',
            },
            signal: AbortSignal.timeout(15000),
          });
          if (!res.ok) throw new Error('Home Assistant API error: HTTP ' + res.status);
          return textResult(await res.json());
        },
      },
      {
        name: 'ha_call_service',
        description: 'Call a Home Assistant service (e.g. domain="light", service="turn_on").',
        inputSchema: {
          type: 'object',
          properties: {
            domain: { type: 'string' },
            service: { type: 'string' },
            data: { type: 'object', description: 'Service payload (e.g. { entity_id: "light.kitchen" })' },
          },
          required: ['domain', 'service'],
        },
        async call(args, env, fetchImpl) {
          if (!env.HOME_ASSISTANT_URL || !env.HOME_ASSISTANT_TOKEN) {
            throw new Error('HOME_ASSISTANT_URL and HOME_ASSISTANT_TOKEN must be configured');
          }
          const domain = String(args.domain ?? '').trim();
          const service = String(args.service ?? '').trim();
          if (!/^[a-z0-9_]+$/i.test(domain) || !/^[a-z0-9_]+$/i.test(service)) {
            throw new Error('Invalid domain or service name');
          }
          const base = env.HOME_ASSISTANT_URL.replace(/\/+$/, '');
          const res = await fetchImpl(base + '/api/services/' + domain + '/' + service, {
            method: 'POST',
            headers: {
              Authorization: 'Bearer ' + env.HOME_ASSISTANT_TOKEN,
              'Content-Type': 'application/json',
            },
            body: JSON.stringify(args.data ?? {}),
            signal: AbortSignal.timeout(15000),
          });
          if (!res.ok) throw new Error('Home Assistant service error: HTTP ' + res.status);
          return textResult(await res.json());
        },
      },
    ],
  },

  'sequential-thinking': {
    info: { name: 'sequential-thinking-worker', version: '1.0.0' },
    tools: [
      {
        name: 'sequentialthinking',
        description: 'Record a structured step in a sequential thinking process.',
        inputSchema: {
          type: 'object',
          properties: {
            thought: { type: 'string' },
            thoughtNumber: { type: 'integer', minimum: 1 },
            totalThoughts: { type: 'integer', minimum: 1 },
            nextThoughtNeeded: { type: 'boolean' },
            isRevision: { type: 'boolean' },
            revisesThought: { type: 'integer', minimum: 1 },
            branchFromThought: { type: 'integer', minimum: 1 },
            branchId: { type: 'string' },
          },
          required: ['thought', 'thoughtNumber', 'totalThoughts', 'nextThoughtNeeded'],
        },
        async call(args) {
          return textResult({
            thoughtNumber: args.thoughtNumber,
            totalThoughts: args.totalThoughts,
            nextThoughtNeeded: Boolean(args.nextThoughtNeeded),
            ...(args.branchId ? { branchId: args.branchId } : {}),
            ...(args.isRevision ? { isRevision: true, revisesThought: args.revisesThought } : {}),
          });
        },
      },
    ],
  },
};

export async function handleRequest(request, env = {}, fetchImpl = fetch) {
  const url = new URL(request.url);
  if (request.method === 'GET' && url.pathname === '/health') {
    return Response.json({ ok: true, servers: Object.keys(SERVERS) });
  }
  const match = url.pathname.match(/^\/([a-z0-9-]+)\/mcp$/);
  if (!match || !SERVERS[match[1]]) {
    return Response.json({ error: 'Not found' }, { status: 404 });
  }
  if (!isAuthorized(request, env)) {
    return Response.json({ error: 'Unauthorized' }, { status: 401 });
  }
  if (request.method === 'GET') {
    return new Response(null, { status: 405, headers: { Allow: 'POST' } });
  }
  if (request.method !== 'POST') {
    return new Response(null, { status: 405, headers: { Allow: 'POST' } });
  }

  let body;
  try {
    body = await request.json();
  } catch {
    return jsonRpcError(null, -32700, 'Parse error');
  }

  const server = SERVERS[match[1]];
  const { id, method, params } = body ?? {};

  if (method === 'notifications/initialized') {
    return new Response(null, { status: 202 });
  }
  if (method === 'initialize') {
    return jsonRpcResult(id, {
      protocolVersion: PROTOCOL_VERSION,
      capabilities: { tools: {} },
      serverInfo: server.info,
    });
  }
  if (method === 'tools/list') {
    return jsonRpcResult(id, {
      tools: server.tools.map(({ name, description, inputSchema }) => ({
        name,
        description,
        inputSchema,
      })),
    });
  }
  if (method === 'tools/call') {
    const tool = server.tools.find((t) => t.name === params?.name);
    if (!tool) return jsonRpcError(id, -32602, 'Unknown tool: ' + params?.name);
    try {
      const result = await tool.call(params?.arguments ?? {}, env, fetchImpl);
      return jsonRpcResult(id, result);
    } catch (err) {
      return jsonRpcResult(id, textResult(err?.message || 'Tool execution failed', true));
    }
  }
  return jsonRpcError(id, -32601, 'Method not found: ' + method);
}

export default {
  fetch(request, env) {
    return handleRequest(request, env);
  },
};
