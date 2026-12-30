import { createHash } from 'node:crypto';
import { existsSync, readFileSync, rmSync, mkdirSync, lstatSync, realpathSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { atomic } from './transport.mjs';

export const runner = join(homedir(), '.local/bin/beacongw-wasm');
const root = join(homedir(), 'Library/Application Support/BeaconGateway/peers/wasm');
const limit = 768 * 1024;

export function identify(bytes) {
  if (
    bytes.length > limit ||
    !bytes.subarray(0, 8).equals(Buffer.from('0061736d01000000', 'hex')) ||
    !WebAssembly.validate(bytes)
  )
    throw Error('expected a valid core WASM module up to 768 KiB');
  return createHash('sha256').update(bytes).digest('hex');
}
function pathFor(hash, dir) {
  if (!/^[a-f0-9]{64}$/.test(hash)) throw Error('expected SHA-256');
  return join(dir, hash + '.wasm');
}
export function storeModule(bytes, expected, dir = root) {
  const hash = identify(bytes);
  if (expected !== hash) throw Error('plugin digest mismatch');
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  atomic(pathFor(hash, dir), bytes);
}
export function readModule(hash, dir = root) {
  const bytes = readFileSync(pathFor(hash, dir));
  if (identify(bytes) !== hash) throw Error('plugin digest mismatch');
  return bytes;
}
export function unpack(def, dir = root) {
  if (
    def.command !== runner ||
    def.args?.length !== 1 ||
    def.env ||
    def.url ||
    def.headers ||
    typeof def.wasm !== 'string'
  )
    throw Error('invalid WASM definition');
  storeModule(Buffer.from(def.wasm, 'base64'), def.args[0], dir);
}
export function grant(hash, scratch = false, dir = root) {
  readModule(hash, dir);
  atomic(join(dir, hash + '.json'), JSON.stringify({ scratch }));
}
export function ungrant(hash, dir = root) {
  pathFor(hash, dir);
  rmSync(join(dir, hash + '.json'), { force: true });
}
export function options(hash, dir = root) {
  readModule(hash, dir);
  const policy = join(dir, hash + '.json');
  if (!existsSync(policy)) throw Error('local WASM approval required');
  const { scratch } = JSON.parse(readFileSync(policy));
  const args = [
    'run',
    '-C',
    'cache=n',
    '-W',
    'fuel=1000000000,max-memory-size=67108864,max-memories=1,max-tables=1,max-table-elements=100000,max-instances=1',
    '-S',
    'inherit-network=n,tcp=n,udp=n,allow-ip-name-lookup=n,http=n,inherit-env=n,max-io-size=1048576',
  ];
  if (scratch === true) {
    const folder = join(dir, hash + '.data');
    mkdirSync(folder, { recursive: true, mode: 0o700 });
    if (
      lstatSync(folder).isSymbolicLink() ||
      realpathSync(folder) !== join(realpathSync(dir), hash + '.data')
    )
      throw Error('invalid scratch directory');
    args.push('--dir', folder + '::/data');
  }
  return [...args, pathFor(hash, dir)];
}
export function resolveWasmtime() {
  if (process.env.WASMTIME_BIN) return process.env.WASMTIME_BIN;
  for (const candidate of ['/opt/homebrew/bin/wasmtime', '/usr/local/bin/wasmtime']) {
    if (existsSync(candidate)) return candidate;
  }
  for (const dir of (process.env.PATH || '').split(':')) {
    if (!dir) continue;
    const candidate = join(dir, 'wasmtime');
    if (existsSync(candidate)) return candidate;
  }
  return 'wasmtime';
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  if (process.argv.length !== 3) throw Error('expected a single WASM digest');
  const runtime = resolveWasmtime();
  process.execve(runtime, [runtime, ...options(process.argv[2])], {});
}
