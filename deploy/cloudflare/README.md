# Beacon Gateway on Cloudflare Workers

See [Code Mode](../../docs/code-mode.md#cloudflare-worker) for optional read-only workflows with Dynamic Workers.

This deployment runs a stateless Streamable HTTP **tools** gateway
at `/mcp` and a console at `/` with a member portal at `/account`. A SQLite-backed Durable
Object holds client grants, key hashes, sessions and TOTP replay state. D1 stores usage and access history.
Wrangler runs `build.mjs` to bundle the daemon's HTML, CSS and shared console
code with the Worker adapter. Run from a full repository checkout.
No desktop profile, local server definitions or existing credentials are uploaded.

## Authentication and client setup

The administrator signs in at `/` with either:
- **Cloudflare Access (recommended)** — protect `/` and `/admin/*` (and `/authorize`) behind a Cloudflare Zero Trust self-hosted Access application, and configure Bypass rules for `/mcp`, `/token`, and `/.well-known/*` so MCP clients can authenticate via OAuth 2.1 + PKCE or scoped Bearer keys. Set Worker vars/secrets:
  - `CF_ACCESS_TEAM_DOMAIN` — your Zero Trust team domain (e.g. `myteam.cloudflareaccess.com`)
  - `CF_ACCESS_AUD` — comma-separated Application Audience (AUD) tag(s)
  - `CF_ACCESS_ADMIN_EMAILS` — optional comma-separated allowlist of admin emails
  - `CF_ACCESS_REQUIRED` — optional (`"1"` by default when Access is configured; set `"0"` to also allow fallback `ADMIN_KEY` + TOTP sign-in)
- **Admin Key + TOTP** — sign in at `/` with `ADMIN_KEY` and a 6-digit TOTP code (SHA-1, 30-second period) derived from `TOTP_SECRET`. Each TOTP code works once. Keep the TOTP seed in a dedicated authenticator and out of the login form.

Create one key per client and save it when shown. Configure Streamable HTTP
at `https://<your-worker-host>/mcp` with an `Authorization`
header containing `Bearer ` followed by that key. Use the client's secret
store. Keys expire after 1, 7, 30 or 90 days. Revoking a key stops new
requests. In-flight operations can still complete.

## Downstream access

The administrator signs in with a key and TOTP. Create a separate **Member**
for each person, select their servers and expiry, and deliver the one-time
displayed sign-in key privately. A member signs in with this reusable secret
at `/account`. It is single-factor and cannot call MCP directly. Members can
issue and revoke their own keys and approve OAuth clients for a subset of
their servers. Use a distinct key per integration. Member expiry caps every
child credential. Revoke a member to remove all their keys, pending codes
and OAuth tokens. To change their grants, revoke and reprovision the member.

Configure these maps in Wrangler under `vars` before deployment.

- `SERVER_AUTH` maps server IDs to permitted modes, for example
  `{"cloudflare":["oauth"],"context7":["key"]}`. Omitted servers allow both
  methods on `/mcp`. An empty array disables both. Changes apply on the next
  request even for previously issued credentials.
- `OAUTH_CLIENTS` maps pre-registered public client IDs to exact HTTPS or
  loopback IP callback URLs. For example, `{"editor":"http://127.0.0.1:8231/callback"}`.
  Register only trusted callbacks. The default empty map blocks all clients.
  Configure the client ID in your MCP client. Discovery advertises the
  authorization code flow with S256 PKCE and scope `mcp`. Send the absolute
  `/mcp` resource on both requests. Codes last 60 seconds and are single use.
  Access tokens last at most one hour. Reauthorize after expiry. Dynamic
  registration, refresh tokens and third-party browser origins are unsupported.
- `PUBLIC_SERVERS` independently allows anonymous access at `/public/mcp`.
  Leave it empty unless every tool is safe for the internet. Map each public
  ID to the exact URL in SERVERS. Endpoints with upstream secrets are excluded.
  Anonymous usage is grouped together and cannot identify a person.

**Stats** shows the latest 5,000 events across all servers. Calls are grouped by
server, member and credential. Activity includes successful administrator
sign-ins, credential changes and tool outcomes. No arguments, results or
bearer values are recorded. Use non-sensitive labels. Writes are best effort,
so these figures are unsuitable for billing or compliance auditing.

## Operations

From this directory with Node 24, Wrangler 4 and an authenticated Cloudflare
account, run `npm ci`, `npm test` and `wrangler deploy --dry-run`.
Confirm the account with `wrangler whoami`. Keep account-specific Wrangler
configs (`database_id`, custom domains, `OAUTH_CLIENTS`, `SERVER_AUTH`) in a
separate private deployment repository rather than committing them here.

- Before the first rollout create the database with `wrangler d1 create beacongw-usage`
  and put its returned `database_id` in your private Wrangler config's `USAGE`
  binding. Apply `wrangler d1 migrations apply USAGE --remote` before deploying.
  These are the same usage migrations that the native SQLite store applies. Keep
  the Durable Object binding and name unchanged to preserve existing credentials.
- For ordinary code or catalog changes run `wrangler deploy --config <your-config.jsonc>`.
- Run `npm run test:local` with Chromium and the root Playwright dependency
  installed. It uses disposable local secrets and storage on port 8797.
- Set secrets with `wrangler secret put ADMIN_KEY` and
  `wrangler secret put TOTP_SECRET` using a random 256-bit hex key and a
  random 160-bit Base32 seed. Sign-in is disabled until configured.
- Rotate either secret with the same Wrangler command and update your secure
  copy. Changing either invalidates console sessions. Revoke compromised
  client keys separately. If an administrator credential was compromised,
  review all grants and revoke any unrecognized keys.

## Trust boundary and limitations

Edit `vars.SERVERS` in your Wrangler configuration to add trusted HTTPS MCP
endpoints. IDs must start with a lowercase letter and contain at most 32
lowercase letters, digits, underscores or hyphens. Use HTTPS endpoints without
redirects, credentials, or fragments (pinned query strings are allowed). For
optional upstream bearer authentication set a Worker secret named
`UPSTREAM_<id>`. For upstream servers that expect a custom API-key header
instead of `Authorization: Bearer`, also map the server ID in
`vars.UPSTREAM_HEADERS` (for example `{"context7": "CONTEXT7_API_KEY"}`), which
sends the raw `UPSTREAM_<id>` secret value under that header name. Remove or
replace that secret **before** changing an endpoint. Never reuse a credential
across providers. Existing grants only work while both ID and URL match.

Every grant includes all present and future tools on that server, acting
with the same upstream identity. Tool names use `server.tool`. Only enable
providers trusted with the client's arguments. Cloudflare Docs and Context7
are configured initially. No server receives traffic until a client uses it.
Listing tools contacts all granted servers and fails if one fails or exceeds
ten pages. Each call opens a new upstream session with a 25-second timeout.
Check whether a write succeeded before retrying.

Use the native daemon for stdio, persistent upstream sessions, upstream OAuth,
resources, prompts, spaces, per-tool policies, approvals and local process
management.

## Outbound OAuth 2.1, Service Bindings & Extra Headers

- **Service Bindings (`service://`)**: Bind private Cloudflare Workers in `wrangler.local.jsonc` under `"services"` (see `wrangler.production.example.jsonc`) and point `SERVERS.<id>` to `"service://BINDING_NAME/mcp"`.
- **Outbound OAuth 2.1 + PKCE**: For OAuth-protected upstreams (Cloudflare, Figma, Linear, PlanetScale, Mobbin), call `POST /admin/upstream-oauth/start` with `{"server_id":"<id>"}`, open the returned `authorizeUrl` to complete consent via `/oauth2redirect`, and BeaconGW automatically stores and refreshes access tokens in the `Gateway` Durable Object SQLite database. Check status via `POST /admin/upstream-oauth/status` or remove via `POST /admin/upstream-oauth/disconnect`.
- **Extra Upstream Headers**: Set `UPSTREAM_EXTRA_HEADERS.<id>` (non-secret) or Wrangler secret `UPSTREAM_HEADERS_JSON_<id>` (JSON object, e.g. `{"CF-Access-Client-Id":"...","CF-Access-Client-Secret":"..."}` for Cloudflare Access-protected tunnels).
- **Resilient `tools/list`**: When multiple upstreams are granted, a single unreachable or timed-out upstream (`UPSTREAM_TIMEOUT_MS`, default 15s) is logged as `list_failed` without breaking `tools/list` for healthy upstreams.
- **Ready-to-Deploy Templates**: Copy `wrangler.production.example.jsonc` to `wrangler.local.jsonc` and use `setup-secrets.example.sh` to upload secrets when ready to deploy.
