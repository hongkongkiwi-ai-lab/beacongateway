import { createConnection } from 'node:net';
import { homedir } from 'node:os';
import { accessSync, constants } from 'node:fs';
import { join } from 'node:path';
import { runner, readModule } from './wasm.mjs';
import { canonical } from './engine.mjs';

export function rpc(method, params = {}) {
  return new Promise((resolve, reject) => {
    const socket = createConnection(
      process.env.BEACONGW_SOCKET ||
        join(homedir(), 'Library/Application Support/BeaconGateway/state/run/control.sock')
    );
    socket.setTimeout(30000, () => socket.destroy(new Error('gateway timeout')));
    socket.on('error', reject);
    socket.on('end', () => reject(new Error('gateway closed')));
    socket.write(JSON.stringify({ version: 1, request_id: 'peer', method, params }) + '\n');
    let buffer = '';
    socket.setEncoding('utf8').on('data', (chunk) => {
      buffer += chunk;
      if (!buffer.includes('\n')) return;
      socket.destroy();
      try {
        const res = JSON.parse(buffer.split('\n')[0]);
        if (!res.ok) return reject(new Error(method + ' failed ' + res.error?.code));
        resolve(res.data);
      } catch (e) {
        reject(e);
      }
    });
  });
}
const key = (...parts) => canonical(parts);
export async function inventory(call = rpc) {
  const current = {},
    spaces = {},
    setup = [];
  const rows = await call('servers.list');
  for (const { name, id: space_id, icon } of await call('spaces.list')) {
    if (Object.hasOwn(spaces, name) || Object.hasOwn(Object.prototype, name))
      throw Error('ambiguous space');
    spaces[name] = space_id;
    current[key('space', name)] = { icon };
    const doc = JSON.parse((await call('config.export-space', { space_id })).content);
    for (const row of rows.filter((r) => r.space_id === space_id)) {
      const id = row.server_id,
        def = doc.mcpServers[id];
      if (!def) throw Error('incomplete export ' + id);
      const k = key('server', name, id);
      if (def.command === runner) {
        try {
          def.wasm = readModule(def.args[0]).toString('base64');
        } catch {
          setup.push([name, id, 'WASM file missing or changed']);
        }
      }
      current[k] = portable(def);
      current[key('enabled', name, id)] = row.enabled;
      if (def.command && !executable(def.command)) setup.push([name, id, 'missing executable']);
      if (row.status === 'auth_required') setup.push([name, id, 'sign in']);
      if (row.status === 'error') setup.push([name, id, 'connection error']);
      if (row.enabled && JSON.stringify(def).includes('${input:')) {
        const inspect = (await call('servers.inspect', { server_id: id })).find(
          (r) => r.space_id === space_id
        );
        const missing = [...JSON.stringify(def).matchAll(/\$\{input:([^}]+)\}/g)]
          .map((m) => m[1])
          .filter((n) => !inspect?.configured_inputs.includes(n));
        if (missing.length) setup.push([name, id, 'missing inputs', missing]);
      }
    }
  }
  if (!Object.keys(spaces).length || rows.some((r) => !Object.values(spaces).includes(r.space_id)))
    throw Error('incomplete inventory');
  for (const def of await call('library.list')) current[key('library', '', def.id)] = portable(def);
  for (const set of await call('feature-sets.list')) {
    if (set.is_builtin || set.is_deleted) continue;
    const space = Object.keys(spaces).find((n) => spaces[n] === set.space_id);
    if (!space) throw Error('unknown Space');
    const detail = await call('feature-sets.get', { id: set.id });
    const members = [];
    const byId = new Map();
    if (detail.members.length) {
      for (const { server_id } of rows.filter((r) => r.space_id === set.space_id)) {
        for (const f of await call('servers.features', { space_id: set.space_id, server_id })) {
          byId.set(f.id, { server_id, feature_type: f.feature_type, name: f.feature_name });
        }
      }
    }
    for (const member of detail.members) {
      const feature = byId.get(member.member_id);
      members.push(feature ? { ...feature, mode: member.mode } : { unsupported: true });
    }
    current[key('features', space, set.name)] = {
      icon: set.icon,
      description: set.description,
      members: members.sort((a, b) => canonical(a).localeCompare(canonical(b))),
    };
  }
  return { current, spaces, setup };
}
function executable(command) {
  return (command.includes('/') ? [''] : process.env.PATH.split(':')).some((dir) => {
    try {
      accessSync(dir ? join(dir, command) : command, constants.X_OK);
      return true;
    } catch {
      return false;
    }
  });
}
function mapStrings(value, fn) {
  if (typeof value === 'string') return fn(value);
  if (Array.isArray(value)) return value.map((v) => mapStrings(v, fn));
  if (value && typeof value === 'object')
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, mapStrings(v, fn)]));
  return value;
}
function portable(v) {
  return mapStrings(v, (s) => s.replaceAll(homedir() + '/', '${HOME}/'));
}
export function expand(v) {
  return mapStrings(v, (s) => s.replaceAll('${HOME}/', homedir() + '/'));
}

// servers.create re-reads the whole Space. Refuse if that would silently add
// or remove any preexisting row (notably after a data-directory rename).
export async function preflight(
  space_id,
  call = rpc,
  folder = join(homedir(), 'Library/Application Support/BeaconGateway/state/spaces')
) {
  const file = join(folder, space_id + '.json');
  try {
    accessSync(file, constants.R_OK);
  } catch (e) {
    if (e.code === 'ENOENT') return;
    throw e;
  }
  const plan = await call('config.import', { file, space_id, dry_run: true });
  if (plan.dry_run !== true || plan.added.length || plan.removed.length)
    throw Error('Space file out of sync');
}
