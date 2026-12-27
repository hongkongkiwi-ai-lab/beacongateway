import { createCipheriv, createDecipheriv, randomBytes, createHash } from 'node:crypto';

export function canonical(value) {
  return JSON.stringify(value, (_, v) =>
    v && typeof v === 'object' && !Array.isArray(v)
      ? Object.fromEntries(
          Object.keys(v)
            .sort()
            .map((k) => [k, v[k]])
        )
      : v
  );
}
export const digest = (v) => createHash('sha256').update(canonical(v)).digest('hex');

export function seal(key, channel, value) {
  const nonce = randomBytes(12);
  const cipher = createCipheriv('aes-256-gcm', Buffer.from(key, 'base64'), nonce);
  cipher.setAAD(Buffer.from(channel));
  return Buffer.concat([
    nonce,
    cipher.update(JSON.stringify(value)),
    cipher.final(),
    cipher.getAuthTag(),
  ]);
}
export function open(key, channel, bytes) {
  const cipher = createDecipheriv('aes-256-gcm', Buffer.from(key, 'base64'), bytes.subarray(0, 12));
  cipher.setAAD(Buffer.from(channel));
  cipher.setAuthTag(bytes.subarray(-16));
  return JSON.parse(Buffer.concat([cipher.update(bytes.subarray(12, -16)), cipher.final()]));
}

function join(a, b) {
  return Object.fromEntries(
    [...new Set([...Object.keys(a), ...Object.keys(b)])].map((k) => [
      k,
      Math.max(a[k] || 0, b[k] || 0),
    ])
  );
}
function covers(a, b) {
  return Object.entries(b).every(([k, n]) => (a[k] || 0) >= n);
}
export function edit(id, prior, value) {
  const clock = { ...prior?.clock };
  clock[id] = (clock[id] || 0) + 1;
  return { clock, value };
}

// A missing entry means "never seen or outside scope". Only an explicit null deletes.
export function merge(local, remote) {
  if (!local) return { next: remote };
  const clock = join(local.clock, remote.clock);
  if (digest(local.value) === digest(remote.value)) return { next: { clock, value: local.value } };
  if (covers(local.clock, remote.clock)) return { next: local };
  if (covers(remote.clock, local.clock)) return { next: remote };
  return { conflict: { clock, local, remote } };
}

export function observe(id, records, observed, current) {
  for (const k of new Set([...Object.keys(observed), ...Object.keys(current)])) {
    const value = current[k] ?? null;
    if (observed[k] !== digest(value)) {
      records[k] = edit(id, records[k], value);
      observed[k] = digest(value);
    }
  }
}

export function allowed(policy, k, peer) {
  const [type, space, id] = JSON.parse(k);
  if (type === 'enabled' && policy.localEnabled?.includes(id)) return false;
  if (type === 'secret' && !policy.shareInputs?.includes(id)) return false;
  const scope = policy.scope?.[k] ?? policy.scope?.[id];
  if (scope !== undefined) return scope === 'all' || (Array.isArray(scope) && scope.includes(peer));
  if (policy.localSpaces?.includes(space) || policy.localOnly?.includes(id)) return false;
  return true;
}
