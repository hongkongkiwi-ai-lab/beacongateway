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

async function upstream(env, id, run) {
  const url = new URL(env.SERVERS[id]);
  if (url.protocol !== 'https:' || url.username || url.password || url.hash)
    throw Error();
  const token = env['UPSTREAM_' + id];
  const headerName = env.UPSTREAM_HEADERS?.[id];
  if (
    headerName !== undefined &&
    (typeof headerName !== 'string' || !/^[!#$%&'*+\-.^_`|~0-9A-Za-z]{1,64}$/.test(headerName))
  )
    throw Error();
  const signal = AbortSignal.timeout(25000);
  const transport = new StreamableHTTPClientTransport(url, {
    fetch: (input, init) => {
      if (String(input) !== url.href) throw Error();
      const headers = new Headers(init.headers);
      if (token) headers.set(headerName || 'authorization', headerName ? token : 'Bearer ' + token);
      return fetch(url, { ...init, headers, redirect: 'manual', signal }).then((response) => {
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

export async function mcp(request, env, ids, record = async () => {}) {
  const server = new Server(identity, { capabilities: { tools: {} } });
  server.setRequestHandler(ListToolsRequestSchema, async () => {
    const groups = await Promise.all(
      ids.map(async (id) => {
        try {
          return await upstream(env, id, async (client) => {
            const tools = [];
            let cursor;
            for (let page = 0; page < 10; page++) {
              const result = await client.listTools({ cursor });
              for (const tool of result.tools) {
                const name = id + '.' + tool.name;
                if (!/^[a-zA-Z0-9_.-]{1,128}$/.test(name)) throw Error();
                tools.push({ ...tool, name });
              }
              cursor = result.nextCursor;
              if (!cursor) return tools;
            }
            throw Error();
          });
        } catch {
          throw new McpError(ErrorCode.InternalError, 'Cannot list tools on ' + id);
        }
      })
    );
    return { tools: groups.flat() };
  });
  server.setRequestHandler(CallToolRequestSchema, async ({ params }) => {
    const id = ids.find((key) => params.name.startsWith(key + '.'));
    if (!id || !/^[a-zA-Z0-9_.-]{1,128}$/.test(params.name)) {
      await record('—', 'denied');
      throw new McpError(ErrorCode.InvalidParams, 'Unknown tool');
    }
    let result;
    try {
      result = await upstream(env, id, (client) =>
        client.callTool({
          name: params.name.slice(id.length + 1),
          arguments: params.arguments ?? {},
        })
      );
    } catch {
      await record(id, 'failed').catch(() => {});
      throw new McpError(ErrorCode.InternalError, 'Upstream call failed');
    }
    await record(id, result.isError ? 'failed' : 'ok').catch(() => {});
    return result;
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
