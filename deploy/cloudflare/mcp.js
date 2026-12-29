import { definition, execute, operations } from './code-mode.js';
import { CfWorkerJsonSchemaValidator } from '@modelcontextprotocol/sdk/validation/cfworker-provider.js';
import { Server } from '@modelcontextprotocol/sdk/server/index.js';
import { WebStandardStreamableHTTPServerTransport } from '@modelcontextprotocol/sdk/server/webStandardStreamableHttp.js';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {
  ListToolsRequestSchema,
  CallToolRequestSchema,
  McpError,
  ErrorCode,
} from '@modelcontextprotocol/sdk/types.js';

const identity = { name: 'beacongw', version: '1.0.0' };

const HEADER_NAME_RE = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]{1,64}$/;
const BINDING_NAME_RE = /^[A-Za-z_][A-Za-z0-9_]{0,63}$/;

function parseExtraHeaders(env, id) {
  const extra = {};
  const fromVar = env.UPSTREAM_EXTRA_HEADERS?.[id];
  if (fromVar && typeof fromVar === 'object') Object.assign(extra, fromVar);
  const fromSecret = env['UPSTREAM_HEADERS_JSON_' + id];
  if (typeof fromSecret === 'string' && fromSecret.trim()) {
    const parsed = JSON.parse(fromSecret);
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) throw Error();
    Object.assign(extra, parsed);
  }
  for (const [k, v] of Object.entries(extra)) {
    if (!HEADER_NAME_RE.test(k) || typeof v !== 'string') throw Error();
  }
  return extra;
}

function resolveUpstreamTarget(env, id) {
  const raw = env.SERVERS?.[id];
  if (typeof raw !== 'string') throw Error();
  if (raw.startsWith('service://')) {
    const parsed = new URL(raw);
    const bindingName = parsed.hostname;
    if (!BINDING_NAME_RE.test(bindingName) || parsed.username || parsed.password || parsed.hash) {
      throw Error();
    }
    const binding = env[bindingName];
    if (!binding || typeof binding.fetch !== 'function') throw Error();
    const internalUrl = new URL('https://service.internal' + (parsed.pathname || '/mcp') + parsed.search);
    return { url: internalUrl, fetcher: (u, init) => binding.fetch(u, init) };
  }
  const url = new URL(raw);
  if (url.protocol !== 'https:' || url.username || url.password || url.hash) throw Error();
  return { url, fetcher: (u, init) => fetch(u, init) };
}

async function upstream(env, id, run, { getUpstreamToken, timeoutMs = 25000 } = {}) {
  const { url, fetcher } = resolveUpstreamTarget(env, id);
  const staticToken = env['UPSTREAM_' + id];
  const headerName = env.UPSTREAM_HEADERS?.[id];
  if (headerName !== undefined && (typeof headerName !== 'string' || !HEADER_NAME_RE.test(headerName)))
    throw Error();
  const extraHeaders = parseExtraHeaders(env, id);
  const token = staticToken || (getUpstreamToken ? await getUpstreamToken(id) : null);
  const effectiveTimeout = Number(env.UPSTREAM_TIMEOUT_MS) > 0 ? Number(env.UPSTREAM_TIMEOUT_MS) : timeoutMs;
  const signal = AbortSignal.timeout(effectiveTimeout);
  const transport = new StreamableHTTPClientTransport(url, {
    fetch: (input, init) => {
      if (String(input) !== url.href) throw Error();
      const headers = new Headers(init.headers);
      for (const [k, v] of Object.entries(extraHeaders)) headers.set(k, v);
      if (token) headers.set(headerName || 'authorization', headerName ? token : 'Bearer ' + token);
      return fetcher(url, { ...init, headers, redirect: 'manual', signal }).then((response) => {
        if (response.status >= 300 && response.status < 400) throw Error();
        return response;
      });
    },
  });
  const client = new Client(identity, { jsonSchemaValidator: new CfWorkerJsonSchemaValidator() });
  try {
    await client.connect(transport);
    return await run(client);
  } finally {
    if (transport.sessionId) await transport.terminateSession().catch(() => {});
    await client.close();
  }
}

export async function mcp(request, env, ids, record = async () => {}, options = {}) {
  const { getUpstreamToken } = options;
  const allowed = new URL(request.url).pathname === '/mcp' ? operations(env, ids) : new Map();
  const server = new Server(identity, { capabilities: { tools: {} } });
  async function list() {
    const settled = await Promise.allSettled(
      ids.map(async (id) => {
        return await upstream(
          env,
          id,
          async (client) => {
            const tools = [];
            let cursor;
            for (let page = 0; page < 10; page++) {
              const result = await client.listTools({ cursor });
              for (const tool of result.tools) {
                const name = id + '.' + tool.name;
                if (!/^[a-zA-Z0-9_.-]{1,128}$/.test(name)) throw Error();
                const meta = { ...tool._meta };
                delete meta['beacongw.dev/codeMode'];
                if (allowed.has(name)) meta['beacongw.dev/codeMode'] = 'read';
                tools.push({ ...tool, name, _meta: Object.keys(meta).length ? meta : undefined });
              }
              cursor = result.nextCursor;
              if (!cursor) return tools;
            }
            throw Error();
          },
          { getUpstreamToken, timeoutMs: 15000 }
        );
      })
    );
    const tools = [];
    const failed = [];
    settled.forEach((res, idx) => {
      if (res.status === 'fulfilled') {
        tools.push(...res.value);
      } else {
        failed.push(ids[idx]);
      }
    });
    if (failed.length) {
      await Promise.all(failed.map((id) => record(id, 'list_failed').catch(() => {})));
      if (failed.length === ids.length) {
        throw new McpError(ErrorCode.InternalError, 'Cannot list tools on ' + failed.join(', '));
      }
    }
    return tools;
  }
  server.setRequestHandler(ListToolsRequestSchema, async () => {
    const tools = await list();
    if (!allowed.size) return { tools };
    return {
      tools: [
        ...tools.filter((t) => !allowed.has(t.name)),
        {
          name: 'query_tools',
          description:
            'Search Code Mode reads by name or description. Use exact=true for the schema.',
          inputSchema: {
            type: 'object',
            properties: {
              query: { type: 'string' },
              exact: { type: 'boolean' },
              offset: { type: 'integer', minimum: 0 },
            },
            required: ['query'],
          },
        },
        definition,
      ],
    };
  });
  async function invoke(id, name, args) {
    let result;
    try {
      result = await upstream(
        env,
        id,
        (client) => client.callTool({ name, arguments: args }),
        { getUpstreamToken }
      );
    } catch {
      await record(id, 'failed').catch(() => {});
      throw new McpError(ErrorCode.InternalError, 'Upstream call failed');
    }
    await record(id, result.isError ? 'failed' : 'ok').catch(() => {});
    return result;
  }
  server.setRequestHandler(CallToolRequestSchema, async ({ params }) => {
    if (params.name === 'query_tools' && allowed.size) {
      const { query, exact, offset = 0 } = params.arguments ?? {};
      if (
        typeof query !== 'string' ||
        query.length > 256 ||
        !Number.isSafeInteger(offset) ||
        offset < 0
      )
        throw new McpError(ErrorCode.InvalidParams, 'Invalid query or offset');
      const tools = (await list()).filter((t) => allowed.has(t.name));
      const words = query.toLowerCase().split(/\s+/);
      const matches = tools.filter((t) =>
        words.every((w) => (t.name + ' ' + (t.description ?? '')).toLowerCase().includes(w))
      );
      const data = exact
        ? tools.find((t) => t.name === query)
        : {
            total: matches.length,
            matches: matches
              .slice(offset, offset + 5)
              .map((t) => ({ name: t.name, summary: t.description?.slice(0, 180) })),
          };
      if (!data) throw new McpError(ErrorCode.InvalidParams, 'Unknown tool');
      return { content: [{ type: 'text', text: JSON.stringify(data) }] };
    }
    if (params.name === definition.name && allowed.size) {
      try {
        return await execute(env.CODE_LOADER, allowed, params.arguments?.code, invoke);
      } catch {
        return {
          isError: true,
          content: [{ type: 'text', text: 'Workflow denied, failed or exceeded limits' }],
        };
      }
    }
    const id = ids.find((key) => params.name.startsWith(key + '.'));
    if (!id || !/^[a-zA-Z0-9_.-]{1,128}$/.test(params.name)) {
      await record('—', 'denied');
      throw new McpError(ErrorCode.InvalidParams, 'Unknown tool');
    }
    return invoke(id, params.name.slice(id.length + 1), params.arguments ?? {});
  });
  const transport = new WebStandardStreamableHTTPServerTransport({
    enableJsonResponse: true,
    sessionIdGenerator: undefined,
  });
  await server.connect(transport);
  try {
    return await transport.handleRequest(request);
  } finally {
    await server.close();
  }
}
