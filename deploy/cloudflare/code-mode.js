// A fresh Dynamic Worker receives only one RPC function. No inherited env,
// credentials, storage, fetch or sockets. All enforcement lives in the parent.
const bytes = (s) => new TextEncoder().encode(s).length;
export function operations(env, ids) {
  const names = new Map();
  if (!env.CODE_LOADER) return names;
  for (const id of ids) {
    const reads = env.CODE_READS?.[id];
    if (!Array.isArray(reads) || !/^[\w-]+$/.test(id)) continue;
    for (const name of reads) {
      if (typeof name === 'string' && /^[\w.-]+$/.test(name) && id.length + name.length < 128)
        names.set(id + '.' + name, { id, name });
    }
  }
  return names;
}

export const definition = {
  name: 'execute_code',
  description:
    'Return JSON from an async JS body. Use await call(name,args) or await batch([{name,args}]) for up to four parallel reads. Use query_tools to find permitted operations and exact schemas. Max 12 calls.',
  inputSchema: {
    type: 'object',
    properties: { code: { type: 'string', maxLength: 16384 } },
    required: ['code'],
    additionalProperties: false,
  },
};

export async function execute(loader, allowed, code, invoke) {
  if (typeof code !== 'string' || !code || bytes(code) > 16384) throw Error();
  let remaining = 12;
  let active = 0;
  let closed = false;
  const dispatch = async (text) => {
    if (closed || typeof text !== 'string' || bytes(text) > 16384) throw Error();
    const calls = JSON.parse(text);
    if (
      !Array.isArray(calls) ||
      !calls.length ||
      calls.length > remaining ||
      active + calls.length > 4
    )
      throw Error();
    remaining -= calls.length;
    const plan = calls.map(({ name, args = {} }) => {
      if (!allowed.has(name) || !args || Array.isArray(args) || typeof args !== 'object')
        throw Error();
      return { ...allowed.get(name), args };
    });
    active += plan.length;
    const values = await Promise.all(
      plan.map(async ({ id, name, args }) => {
        try {
          const r = await invoke(id, name, args);
          if (r.isError) throw Error();
          if (r.structuredContent !== undefined) return r.structuredContent;
          if (r.content?.length === 1 && r.content[0].type === 'text') {
            const text = r.content[0].text;
            try {
              return JSON.parse(text);
            } catch {
              return text;
            }
          }
          return r.content;
        } finally {
          active--;
        }
      })
    );
    const result = JSON.stringify(values);
    if (bytes(result) > 524288) throw Error();
    return result;
  };
  const worker = loader.load({
    compatibilityDate: '2026-09-01',
    mainModule: 'workflow.js',
    modules: {
      'workflow.js': `
        import { WorkerEntrypoint } from 'cloudflare:workers';
        export default class Workflow extends WorkerEntrypoint {
          async run(dispatch) {
            const batch = async calls => JSON.parse(await dispatch(JSON.stringify(calls)));
            const call = async (name,args={}) => (await batch([{name,args}]))[0];
            return JSON.stringify(await (async () => {
              ${code}
            })());
          }
        }`,
    },
    globalOutbound: null,
    limits: { cpuMs: 50, subRequests: 16 },
  });
  let timer;
  try {
    const result = await Promise.race([
      worker.getEntrypoint().run(dispatch),
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(Error()), 30000);
      }),
    ]);
    if (typeof result !== 'string' || bytes(result) > 65536) throw Error();
    JSON.parse(result);
    return { content: [{ type: 'text', text: result }] };
  } finally {
    closed = true;
    clearTimeout(timer);
  }
}
