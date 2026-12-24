# Beacon Gateway on Cloudflare Containers

Run the full native `beacongw-server` headless daemon inside [Cloudflare Containers](https://developers.cloudflare.com/containers/) using the repository root [`Dockerfile`](../../Dockerfile) (Rust `beacongw-server` + `beacongw-cli` + Node.js 22 `npx` + Python 3 `uv`/`uvx`).

Unlike the stateless Worker in [`deploy/cloudflare/`](../cloudflare/), this target runs the real `beacongw-server` binary with:

- Streamable HTTP MCP gateway (`/mcp`, `/servers/:id/mcp`, `/portals/:id/mcp`, `/health`, `/.well-known/*`, `/oauth/*`) on container port `45818`
- Opt-in web management console (`/`, `/api/*`, `/oauth2redirect`) on container port `45820`
- Cloud-hardened defaults (`BEACONGW_CLOUD_MODE=1`): forces file-backed key provider (no OS keychain), forbids `--auth-disabled` and local `service install`, and disables local `stdio` MCP child processes by default (set `BEACONGW_ALLOW_STDIO=1` if you explicitly want `npx`/`uvx` stdio servers inside the container)

## Ephemeral Storage Note

Cloudflare Container filesystems reset whenever the container sleeps (`sleepAfter = '10m'`). To bootstrap server definitions and admin auth automatically on cold start:

- Set `BEACONGW_ADMIN_TOKEN` (Worker secret, 32+ printable ASCII chars) to enable the web console and management API.
- Optionally set `BEACONGW_SPACE_CONFIG_B64` (Worker secret: base64-encoded `{"mcpServers": {...}}` JSON) to pre-populate `/data/spaces/00000000-0000-0000-0000-000000000001.json` on startup.
- Optionally set `BEACONGW_GATEWAY_TOML_B64` (Worker secret: base64-encoded `gateway.toml`) for TOML gateway policy/server config.
- Set `BEACONGW_PUBLIC_BASE_URL` and `BEACONGW_ADMIN_ORIGIN` in your private Wrangler config to your deployed Worker origin (e.g. `https://beacongw-container.<subdomain>.workers.dev`).

For persistent SQLite/OAuth state that survives restarts, run the same container image on a persistent host (such as TrueNAS SCALE, Docker Compose, or a VPS).

## Deploy

From `deploy/cloudflare-container/` with Docker running locally (for `linux/amd64` container builds) and an authenticated Wrangler CLI:

```bash
npm install
wrangler secret put BEACONGW_ADMIN_TOKEN
wrangler deploy --config <your-private-wrangler.jsonc>
```
