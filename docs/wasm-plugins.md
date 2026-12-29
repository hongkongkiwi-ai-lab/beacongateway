# Beacon Gateway WASM Plugins

Beacon Gateway supports running **WebAssembly (WASM) plugins** in-process using **Wasmtime 38** with the **Component Model** and **WASI Preview 2**.

## Supported Plugin Modes

Beacon Gateway auto-detects the plugin mode from the compiled `.wasm` / `.wat` artifact's exports:

1. **Native WIT MCP Provider (`beacongw:mcp/provider@0.1.0`)** — *Recommended for new plugins*
   - Defined in [`crates/beacongw-wasm/wit/mcp-provider.wit`](../crates/beacongw-wasm/wit/mcp-provider.wit).
   - Compiled once and cached by SHA-256; instantiated fresh per tool/resource call via `InstancePre` (sub-millisecond isolation, zero memory leaks across calls).
   - Bridged directly to Beacon Gateway's `rmcp` client pool over an in-process duplex channel.
2. **WASI-stdio MCP Shim (`wasi:cli/run` / `_start`)** — *For existing MCP servers*
   - Supports existing Rust/Go/C/Python MCP servers compiled to `wasm32-wasip2` or `wasm32-wasip1`.
   - Wires `tokio::io::duplex` directly into the guest's WASI stdin/stdout without spawning OS subprocesses.
3. **Gateway Request/Response Hooks (`beacongw:gateway/hook@0.1.0`)**
   - Defined in [`crates/beacongw-wasm/wit/gateway-hook.wit`](../crates/beacongw-wasm/wit/gateway-hook.wit).
   - Runs ordered `before-call` (`Allow` / `Rewrite` / `Deny`) and `after-call` (`Pass` / `Rewrite`) middleware around every upstream MCP tool call.

## Configuration

### WASM MCP Server (`gateway.toml`)

```toml
[servers.my_plugin]
wasm = "/path/to/my_plugin.wasm"
sha256 = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855" # optional 64-char hex

[servers.my_plugin.env]
LOG_LEVEL = "info"

[servers.my_plugin.capabilities]
allowed_hosts = ["api.example.com"]
max_memory_mb = 64
timeout_ms = 10000

# Host-side secret injection: raw API keys stay on the host and are injected only on requests to matching hosts.
[servers.my_plugin.capabilities.host_headers."api.example.com"]
Authorization = "Bearer ${ENV_API_KEY}"
```

### WASM MCP Server (User Space `mcpServers` JSON)

```json
{
  "mcpServers": {
    "my-plugin": {
      "wasm": "/path/to/my_plugin.wasm",
      "sha256": "...",
      "capabilities": {
        "allowed_hosts": ["api.example.com"],
        "max_memory_mb": 64,
        "timeout_ms": 10000
      }
    }
  }
}
```

### Gateway Middleware Hooks (`gateway.toml`)

```toml
[[hooks]]
name = "pii-redactor"
wasm = "/path/to/pii_redactor.wasm"
sha256 = "..." # optional

[hooks.capabilities]
max_memory_mb = 32
timeout_ms = 2000
```

## Security Model (Deny-by-Default)

- **Zero network by default**: `allowed_hosts` is empty unless explicitly configured.
- **SSRF protection**: Loopback (`127.0.0.0/8`, `::1`), RFC1918 private networks (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`), link-local/cloud metadata (`169.254.169.254`), CGNAT, and `localhost`/`.local`/`.internal` are always blocked — both pre-DNS and post-DNS resolution.
- **Host-side secret injection**: Configure `capabilities.host_headers` so the WASM guest never sees raw API tokens and cannot exfiltrate them to other hosts.
- **Zero filesystem by default**: Only paths listed in `capabilities.preopened_dirs` are exposed (read-only unless `writable = true`).
- **Resource limits**: Linear memory is capped via `StoreLimits` (`max_memory_mb`, default 64 MiB), and runaway execution is terminated via Wasmtime epoch interruption (`timeout_ms`, default 10,000 ms).
- **Integrity verification**: Optional `sha256` digest is checked before compilation and used as the cache key.

## Do Existing MCP Servers Need to Change?

**No.** Existing `stdio` and `http` MCP servers (`amazon-mcp`, `hktvmall-mcp`, `iherb-mcp`, etc.) continue to work unchanged.

- **Keep as native `stdio`/`http`**: Servers that rely on OS-specific TLS fingerprints/anti-bot workarounds (`native-tls` + HTTP/2), local browser cookie/keychain access, or native OS tooling (`amazon-mcp`, `hktvmall-mcp`).
- **Great candidates for WASM**: Stateless API wrappers, data transformers, local sitemap/search tools (`iherb-mcp` search), and gateway policy/redaction hooks.

## Peer-to-Peer WASM & Mesh Sync

Beacon Gateway nodes paired via the **Peers** console automatically synchronize both MCP servers (including `wasm` servers) and dynamic WASM gateway hooks across the mesh:

- **Content-addressed WASM blob store**: Local `.wasm` binaries for synced servers and hooks are hashed (SHA-256), validated against the WebAssembly magic header (`\0asm`), and stored in `<data_dir>/wasm-blobs/<sha256>.wasm`.
- **Automatic binary transfer**: During peer sync (`POST /peer/v1/sync`), peers exchange their available blob inventories and automatically pull/push missing `.wasm` artifacts over `GET/POST /peer/v1/blobs/{sha256}` (up to 32 MiB, verified by SHA-256 before writing).
- **Encrypted secret isolation**: `capabilities.host_headers` and hook `env` variables are stripped from cleartext definitions and only transmitted inside HKDF-SHA256 + AES-256-GCM encrypted payloads when `sync_secrets` is enabled for that peer.
- **Deterministic mesh convergence**: Servers, portals, placement rules, WASM hooks, and gateway settings converge via Last-Write-Wins timestamps with `node_id` tie-breaking, tombstones for deletes (30-day TTL), and a canonical SHA-256 `state_hash` so every peer verifies convergence (`in_sync: true`).
- **Reactive + anti-entropy sync**: Local mutations trigger a debounced mesh sync wave (~1.5s), backed by a 15-second periodic anti-entropy loop with exponential backoff on peer failures.
