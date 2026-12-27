import { createServer } from 'node:http';
import { readFileSync, writeFileSync, renameSync } from 'node:fs';
import { join } from 'node:path';
import { allowed, seal, open } from './engine.mjs';

export function atomic(path, data) {
  const tmp = path + '.' + process.pid + '.tmp';
  writeFileSync(tmp, data, { mode: 0o600 });
  renameSync(tmp, path);
}
export function channel(from, to) {
  if (![from, to].every((s) => /^[a-z0-9_-]{1,48}$/.test(s)) || from === to)
    throw Error('invalid device ID');
  return from + '.' + to;
}
export function publish(cfg, peer, state) {
  const records = Object.fromEntries(
    Object.entries(state.records).filter(([k]) => allowed(cfg, k, peer.id))
  );
  return seal(peer.key, channel(cfg.id, peer.id), { version: 1, records });
}
export function listen(cfg, getState) {
  const server = createServer((req, res) => {
    const peer = cfg.peers.find(
      (p) =>
        (p.methods || ['direct']).includes('direct') &&
        p.address === req.socket.remoteAddress &&
        req.url === '/' + channel(cfg.id, p.id)
    );
    if (!peer || req.method !== 'GET' || !getState()) {
      res.writeHead(404).end();
      return;
    }
    res.writeHead(200, { 'Cache-Control': 'no-store' }).end(publish(cfg, peer, getState()));
  });
  server.maxConnections = 8;
  server.listen(cfg.port, cfg.bind);
  return server;
}
export async function exchange(cfg, peer, state, method) {
  const incoming = channel(peer.id, cfg.id),
    outgoing = channel(cfg.id, peer.id);
  let bytes;
  if (method === 'folder') {
    atomic(join(peer.folder, outgoing), publish(cfg, peer, state));
    bytes = readFileSync(join(peer.folder, incoming));
  } else {
    const relay = method === 'cloudflare';
    if (relay && new URL(peer.relay).protocol !== 'https:') throw Error('HTTPS required');
    const base = relay ? peer.relay : 'http://' + peer.address + ':' + (peer.port || cfg.port);
    const options = () => ({
      headers: relay ? { Authorization: 'Bearer ' + peer.token } : {},
      signal: AbortSignal.timeout(8000),
      redirect: 'error',
    });
    if (relay) {
      const put = await fetch(base + '/' + outgoing, {
        ...options(),
        method: 'PUT',
        body: publish(cfg, peer, state),
      });
      if (!put.ok) throw Error('relay upload failed');
    }
    const res = await fetch(base + '/' + incoming, options());
    if (!res.ok) throw Error('no snapshot');
    const chunks = [];
    let length = 0;
    for await (const chunk of res.body) {
      if ((length += chunk.length) > (relay ? 1500000 : 16 * 1024 * 1024)) throw Error('oversized');
      chunks.push(chunk);
    }
    bytes = Buffer.concat(chunks);
  }
  const result = open(peer.key, incoming, bytes);
  if (result.version !== 1 || !result.records) throw Error('invalid snapshot');
  return result.records;
}
