import { runner, identify, unpack, grant, storeModule, ungrant } from './wasm.mjs';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { homedir } from 'node:os';
import { pathToFileURL } from 'node:url';
import { randomBytes } from 'node:crypto';
import { allowed, canonical, digest, edit, merge, observe, open, seal } from './engine.mjs';
import { inventory, expand, rpc, preflight } from './gateway.mjs';
import { atomic, exchange, listen, channel } from './transport.mjs';

export async function apply(k, value, ctx, call = rpc) {
  const [kind, name, id] = JSON.parse(k);
  const { current, spaces, approved } = ctx;
  const space_id = spaces[name],
    target = { server_id: id, space_id };
  if (kind === 'space' && value && !space_id) {
    spaces[name] = (await call('spaces.create', { name, icon: value.icon })).id;
    return;
  }
  if (kind === 'library' && value && (!current[k] || approved)) {
    await call('library.save', { definition: expand(value) });
    return;
  }
  if (!space_id) throw Error('Space required');
  if (kind === 'server' && value && !current[k]) {
    const { command, args, env, url, headers, alias, name: label } = expand(value);
    if (command === runner || value.wasm) unpack(expand(value));
    if (call === rpc) await preflight(space_id);
    await call('servers.create', {
      ...target,
      command,
      args,
      env,
      url,
      headers,
      alias,
      name: label,
      enable: false,
    });
    return;
  }
  if (!approved) throw Error('review required');
  if (kind === 'server' && !value) {
    if (call === rpc) await preflight(space_id);
    await call('servers.remove', target);
  } else if (kind === 'enabled' && typeof value === 'boolean') {
    await call(value ? 'servers.enable' : 'servers.disable', target);
  } else if (kind === 'secret') {
    if (!current[canonical(['server', name, id])]) throw Error('server required');
    await call('servers.configure', { ...target, inputs: value });
  } else if (kind === 'features' && value) {
    await applyFeatures(space_id, id, value, call);
  } else if (kind === 'library' && !value) {
    await call('library.delete', { server_id: id });
  } else throw Error('edit locally to match');
}

async function applyFeatures(space_id, name, value, call) {
  const sets = await call('feature-sets.list', { space_id });
  let set = sets.find((s) => s.name === name && !s.is_deleted);
  if (set?.is_builtin) throw Error('built-in');
  const { description, icon, members } = value;
  const actions = [];
  for (const m of members) {
    if (m.unsupported) throw Error('nested or missing feature');
    const rows = await call('servers.features', { space_id, server_id: m.server_id });
    const matches = rows.filter(
      (f) => f.feature_type === m.feature_type && f.feature_name.includes(m.name)
    );
    if (matches.length !== 1 || matches[0].feature_name !== m.name)
      throw Error('ambiguous feature');
    actions.push(m);
  }
  if (set) {
    const detail = await call('feature-sets.get', { id: set.id });
    if (detail.members.length) throw Error('review existing permissions locally');
    await call('feature-sets.update', { id: set.id, description, icon });
  } else set = await call('feature-sets.create', { name, space_id, description, icon });
  for (const action of actions)
    await call('feature-sets.add-member', { ...action, space_id, feature_set_id: set.id });
}

export async function reconcile(
  cfg,
  state,
  local,
  incoming,
  decisions = {},
  call = rpc,
  reviews = {}
) {
  const { current, spaces } = local;
  const { records, observed } = state;
  observe(cfg.id, records, observed, current);
  const pending = {},
    applied = [];
  const order = ['space', 'library', 'server', 'secret', 'enabled', 'features'];
  const rank = (k) => order.indexOf(JSON.parse(k)[0]);
  for (const [peer, entries] of incoming) {
    for (const k of Object.keys(entries).sort((a, b) => rank(a) - rank(b))) {
      if (!allowed(cfg, k, peer)) continue;
      const remote = entries[k],
        prior = records[k];
      const { next, conflict } = merge(prior, remote);
      if (next && prior && digest(next.value) === digest(prior.value)) {
        records[k] = next;
        continue;
      }
      const [kind, name, id] = JSON.parse(k);
      const review = digest([
        peer,
        k,
        prior,
        remote,
        entries[canonical(['server', name, id])]?.value,
      ]);
      const definition = entries[canonical(['server', name, id])]?.value;
      reviews[review] = {
        value: kind === 'secret' ? Object.keys(remote.value || {}) : remote.value,
        definition,
      };
      const decision = decisions[review];
      if (decision === 'local') {
        records[k] = edit(
          cfg.id,
          { clock: conflict?.clock || remote.clock },
          prior?.value ?? current[k] ?? null
        );
        continue;
      }
      const approved = decision === 'accept';
      const value = remote.value;
      const defer = (reason) =>
        (pending[review] = {
          peer,
          k,
          reason,
          action:
            value === null
              ? 'remove'
              : kind === 'enabled'
                ? value
                  ? 'enable'
                  : 'disable'
                : 'sync',
        });
      if (
        cfg.wasmOnly &&
        (kind === 'library' ||
          kind === 'features' ||
          kind === 'secret' ||
          (['server', 'enabled'].includes(kind) &&
            (!definition?.wasm || expand(definition.command) !== runner)))
      ) {
        defer('WASM-only policy');
        continue;
      }
      if (conflict && !approved) {
        defer('concurrent edits');
        continue;
      }
      if (kind === 'enabled' && cfg.localEnabled?.includes(id)) continue;
      if (
        (kind === 'secret' || (kind === 'enabled' && value === true)) &&
        digest(current[canonical(['server', name, id])] ?? null) !==
          digest(entries[canonical(['server', name, id])]?.value ?? null)
      ) {
        defer('definition mismatch');
        continue;
      }
      if (kind === 'enabled' && value === true && !current[canonical(['server', name, id])]) {
        defer('server required');
        continue;
      }
      if (kind === 'enabled' && value === current[k] && !conflict) {
        records[k] = remote;
        observed[k] = digest(value);
        continue;
      }
      if (value === null && current[k] === undefined && kind !== 'secret') {
        records[k] = remote;
        observed[k] = digest(null);
        continue;
      }
      if (cfg.preview) {
        defer('preview');
        continue;
      }
      try {
        await apply(k, value, { current, spaces, approved }, call);
        records[k] = conflict ? edit(cfg.id, conflict, value) : remote;
        if (kind !== 'secret') {
          observed[k] = digest(value);
          if (kind === 'server' && value && !current[k]) {
            observed[canonical(['enabled', name, id])] = digest(false);
          }
        }
        applied.push(k);
      } catch (e) {
        defer(e.message);
      }
    }
  }
  return { pending, applied };
}

const dir =
  process.env.BEACONGW_PEERS || join(homedir(), 'Library/Application Support/BeaconGateway/peers');
const path = (file) => join(dir, file);
const read = (file, fallback) =>
  existsSync(path(file)) ? JSON.parse(readFileSync(path(file), 'utf8')) : fallback;

async function main() {
  process.umask(0o077);
  const [cmd = 'status', arg, ...args] = process.argv.slice(2);
  if (cmd === 'wasm-install') {
    const [server_id, file] = args;
    const bytes = readFileSync(file);
    const hash = identify(bytes);
    const { spaces } = await inventory();
    const space_id = spaces[arg];
    if (!space_id) throw Error('unknown Space');
    await preflight(space_id);
    storeModule(bytes, hash);
    await rpc('servers.create', {
      server_id,
      space_id,
      command: runner,
      args: [hash],
      enable: false,
    });
    console.log(hash);
    return;
  }
  if (cmd === 'wasm-revoke') {
    ungrant(arg);
    return;
  }
  if (cmd === 'wasm-approve') {
    if (args.length > 1 || (args.length === 1 && args[0] !== '--scratch'))
      throw Error('unsupported permission');
    grant(arg, args.length === 1);
    return;
  }
  if (cmd === 'init') {
    if (existsSync(path('config.json'))) throw Error('already paired');
    const [bind, peerId, address] = args;
    channel(arg, peerId);
    const key = readFileSync(0, 'utf8').trim();
    if (Buffer.from(key, 'base64').length !== 32) throw Error('expected base64 pair key on stdin');
    const cfg = {
      id: arg,
      bind,
      port: 45919,
      preview: true,
      localKey: randomBytes(32).toString('base64'),
      localOnly: [
        'agent-screen',
        'com.trycua-driver',
        'local.t3-browser',
        't3-browser',
        't3-codeandysmac',
        'text-editor',
      ],
      peers: [{ id: peerId, address, key }],
    };
    atomic(path('config.json'), JSON.stringify(cfg, null, 2));
    return;
  }
  if (cmd === 'status') {
    console.log(JSON.stringify(read('status.json', {}), null, 2));
    return;
  }
  if (['accept', 'local'].includes(cmd)) {
    if (!Object.hasOwn(read('status.json', {}).pending || {}, arg)) throw Error('unknown review');
    atomic(path('decisions.json'), JSON.stringify({ ...read('decisions.json', {}), [arg]: cmd }));
    return;
  }
  const cfg = read('config.json');
  if (cmd === 'forget-inputs') {
    const values = inputs();
    delete values[canonical(['secret', arg, args[0]])];
    atomic(path('inputs.enc'), seal(cfg.localKey, 'inputs', values));
    return;
  }
  if (cmd === 'revoke') {
    if (!cfg.peers.some((p) => p.id === arg)) throw Error('unknown device');
    cfg.peers = cfg.peers.filter((p) => p.id !== arg);
    atomic(path('config.json'), JSON.stringify(cfg, null, 2));
    console.log('Restart the agent on this Mac and rotate any relay or broker credentials.');
    return;
  }
  if (cmd === 'review') {
    const review = read('status.json', {}).pending?.[arg];
    if (!review) throw Error('unknown review');
    const snapshot = open(cfg.localKey, 'review', readFileSync(path('review.enc')));
    if (!Object.hasOwn(snapshot, arg)) throw Error('snapshot unavailable');
    console.log(
      JSON.stringify(
        snapshot[arg],
        (k, v) =>
          k === 'wasm' && typeof v === 'string' ? { bytes: Buffer.byteLength(v, 'base64') } : v,
        2
      )
    );
    return;
  }
  if (cmd === 'share') {
    const k = canonical(['secret', arg, args[0]]);
    if (!cfg.shareInputs?.includes(args[0])) throw Error('enable shareInputs first');
    const secret = JSON.parse(readFileSync(0, 'utf8'));
    if (
      !secret ||
      typeof secret !== 'object' ||
      Array.isArray(secret) ||
      Object.values(secret).some((v) => v !== null && typeof v !== 'string')
    )
      throw Error('expected input map');
    atomic(path('inputs.enc'), seal(cfg.localKey, 'inputs', { ...inputs(), [k]: secret }));
    return;
  }
  function inputs() {
    return existsSync(path('inputs.enc'))
      ? open(cfg.localKey, 'inputs', readFileSync(path('inputs.enc')))
      : {};
  }
  if (!['once', 'run'].includes(cmd)) throw Error('unknown command');
  for (const p of cfg.peers) {
    if (p.methods?.some((m) => !['direct', 'cloudflare', 'folder'].includes(m)))
      throw Error('bad transport');
    channel(cfg.id, p.id);
    if (Buffer.from(p.key, 'base64').length !== 32) throw Error('bad key');
  }
  let state = existsSync(path('state.enc'))
    ? open(cfg.localKey, cfg.id, readFileSync(path('state.enc')))
    : { records: {}, observed: {} };
  const methods = (p) => p.methods || ['direct'];
  if (cmd === 'run' && cfg.peers.some((p) => methods(p).includes('direct'))) {
    if (!cfg.bind || ['0.0.0.0', '::'].includes(cfg.bind)) throw Error('specific address required');
    function start() {
      const server = listen(cfg, () => state);
      server.once('error', (e) => {
        if (e.code !== 'EADDRNOTAVAIL') throw e;
        setTimeout(start, 30000);
      });
    }
    start();
  }
  async function tick() {
    const local = await inventory();
    const next = structuredClone(state);
    // Removing consent also removes cached outbound secrets from the next snapshot.
    for (const k of Object.keys(next.records)) {
      const [kind, , id] = JSON.parse(k);
      if (kind === 'secret' && !cfg.shareInputs?.includes(id)) {
        delete next.records[k];
        if (next.sent) delete next.sent[k];
      }
    }
    const secrets = inputs();
    for (const [k, value] of Object.entries(secrets)) {
      if (!cfg.shareInputs?.includes(JSON.parse(k)[2])) continue;
      if (next.sent?.[k] !== digest(value)) {
        next.records[k] = edit(cfg.id, next.records[k], value);
        (next.sent ??= {})[k] = digest(value);
      }
    }
    observe(cfg.id, next.records, next.observed, local.current);
    const incoming = [],
      links = {};
    for (const peer of cfg.peers) {
      for (const method of methods(peer)) {
        const link = peer.id + '/' + method;
        try {
          const records = await exchange(cfg, peer, next, method);
          incoming.push([peer.id, records]);
          links[link] = 'connected';
        } catch {
          links[link] = 'unavailable';
        }
      }
    }
    const reviews = {};
    const result = await reconcile(
      cfg,
      next,
      local,
      incoming,
      read('decisions.json', {}),
      rpc,
      reviews
    );
    atomic(
      path('review.enc'),
      seal(
        cfg.localKey,
        'review',
        Object.fromEntries(Object.keys(result.pending).map((id) => [id, reviews[id]]))
      )
    );
    atomic(path('state.enc'), seal(cfg.localKey, cfg.id, next));
    state = next;
    const report = {
      id: cfg.id,
      preview: cfg.preview,
      at: new Date(),
      links,
      setup: local.setup,
      ...result,
    };
    atomic(path('status.json'), JSON.stringify(report, null, 2));
    if (cmd === 'once') console.log(JSON.stringify(report, null, 2));
  }
  if (cmd === 'once') return tick();
  for (;;) {
    try {
      await tick();
    } catch (e) {
      console.error(new Date(), e.message);
    }
    await new Promise((resolve) => setTimeout(resolve, 30000));
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
