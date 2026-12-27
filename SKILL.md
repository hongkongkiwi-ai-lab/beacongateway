---
name: beacongateway
description: Local and headless MCP gateway daemon (beacongw-server) and operator CLI (beacongw) for multiplexing upstream MCP servers, OAuth, spaces, feature sets, workspace routing, and stdio bridging. Use when managing Beacon Gateway servers, spaces, workspaces, clients, or connecting AI clients to a unified MCP endpoint.
license: GPL-3.0-or-later
---

# Beacon Gateway

Beacon Gateway multiplexes multiple upstream MCP servers behind a single Streamable HTTP gateway (`beacongw-server`) with encrypted credential storage, OAuth 2.1, Spaces, Feature Sets, workspace-based tool routing, a local web console, and an operator CLI + stdio bridge (`beacongw`).

## Install

Build the headless daemon and operator CLI from source (Rust 1.88+):

```bash
cargo build --release -p beacongw-server -p beacongw-cli
# binaries at ./target/release/beacongw-server and ./target/release/beacongw
```

Or run via Docker / Apple Container:

```bash
docker build -t beacongateway .
docker run -d --name beacongateway \
  -p 45818:45818 -p 45820:45820 \
  -v beacongw-data:/data \
  beacongateway
curl -fsS http://127.0.0.1:45818/health
```

## Daemon (`beacongw-server`)

Starts the Streamable HTTP MCP gateway (default `http://127.0.0.1:45818/mcp`, per-server `/s/<id>/mcp`, health at `/health`) and embedded management web console (port `45820`).

```bash
# Default local daemon
beacongw-server

# Declarative TOML config + custom data dir
beacongw-server --config ./gateway.toml --data-dir /var/lib/beacongw

# Cloud / container mode (file key provider, auth enforced, stdio children disabled by default)
beacongw-server --cloud-mode --host 0.0.0.0 --port 45818 --public-base-url https://mcp.example.com

# Linux systemd user service
beacongw-server service install
```

### Daemon Flags & Environment Variables

| CLI Flag | Environment Variable | Default | Purpose |
|---|---|---|---|
| `--host` | `BEACONGW_HOST` | `127.0.0.1` | Bind IP (`0.0.0.0` / `::` for container/LAN) |
| `--port` | `BEACONGW_PORT` | `45818` | Gateway HTTP port |
| `--data-dir` | `BEACONGW_DATA_DIR` | `$XDG_STATE_HOME/beacongw` | Persistent SQLite, keys, and state directory |
| `--config` | `BEACONGW_CONFIG` | *(none)* | Declarative TOML file for default-space servers |
| `--registry-url` | `BEACONGW_REGISTRY_URL` | `https://api.beacongateway.dev` | Server discovery registry URL |
| `--key-provider` | `BEACONGW_KEY_PROVIDER` | `auto` | Master key storage: `auto`, `keychain`, or `file` |
| `--public-base-url` | `BEACONGW_PUBLIC_BASE_URL` | `http://localhost:<port>` | Public URL advertised in OAuth / MCP metadata |
| `--cloud-mode` | `BEACONGW_CLOUD_MODE` | `false` | Forces `file` key provider, forbids `--auth-disabled`, disables stdio child servers unless `BEACONGW_ALLOW_STDIO=1` |
| `--disable-stdio` | `BEACONGW_DISABLE_STDIO` | `false` | Disallow spawning local stdio MCP child processes |
| `--auth-disabled` | — | `false` | Loopback-only convenience; refused with `--cloud-mode`, `--public-base-url`, or non-loopback `--host` |
| `--proxy` / `--no-proxy` | `MCP_PROXY` / `NO_PROXY` | *(none)* | Outbound HTTP/HTTPS/SOCKS4/5 proxy for upstream MCP, OAuth, and registry requests (CLI flags override env vars) |
| `--log-filter` | `RUST_LOG` | `info` | Tracing filter |

## Operator CLI (`beacongw`)

`beacongw` talks to a running `beacongw-server` over its local control socket. Global flags: `--data-dir <PATH>`, `--socket <PATH>`, `--output <human|json>`, `--yes`, `--proxy <URL>`, `--no-proxy <LIST>`.

```bash
# Health, status & diagnostics
beacongw health
beacongw daemon status
beacongw daemon restart
beacongw doctor
beacongw logs --server <id> --limit 100 --follow

# Manage servers, spaces, feature sets, workspaces & clients
beacongw servers list
beacongw spaces list
beacongw feature-sets list
beacongw workspaces list
beacongw clients list
beacongw registry search <query>
beacongw config export
```

## MCP Client Setup

### Streamable HTTP (Recommended)

```json
{
  "mcpServers": {
    "beacongw": {
      "type": "http",
      "url": "http://127.0.0.1:45818/mcp"
    }
  }
}
```

Per-server routes are available at `http://127.0.0.1:45818/s/<server-id>/mcp`.

### Stdio Bridge (`beacongw bridge`)

For MCP clients that only support stdio transport, bridge to the running gateway:

```json
{
  "mcpServers": {
    "beacongw": {
      "command": "/path/to/beacongw",
      "args": ["bridge", "--unified", "--key-file", "/path/to/client.key", "--port", "45818"]
    }
  }
}
```

Use `beacongw bridge <server-id> --key-file <path>` for a single server or `beacongw bridge --portal <id> --key-file <path>` for a named portal.

### Built-In Tool Optimization Meta-Tools

When using `@mux` in a connected client, Beacon Gateway exposes self-management tools: `beacongw_list_spaces`, `beacongw_list_all_tools`, `beacongw_search_tools`, `beacongw_manage_feature_set`, and `beacongw_bind_current_workspace` (writes require approval).

## Cautions

- `beacongw` requires a running `beacongw-server` and never opens the SQLite database directly.
- Never use `--auth-disabled` on non-loopback addresses or behind a public reverse proxy; `beacongw-server` refuses that combination.
- Proxy override warnings print to `stderr` with embedded credentials redacted, keeping `beacongw bridge` stdio framing clean.
