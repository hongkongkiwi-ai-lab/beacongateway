# Run Beacon Gateway headless

This fork builds two Rust executables. The daemon owns SQLite and the gateway.
The CLI uses a local control socket. You can run both without Tauri, Node, a
desktop keyring or a registry account.

## Cloudflare Workers

For a hosted web console and remote HTTP tools, see the
[Workers deployment guide](../deploy/cloudflare/README.md). The Worker has its own
client keys and configuration. Local process management stays in the daemon.

## Linux with Docker Compose

```sh
cp gateway.example.toml gateway.toml
# Edit gateway.toml and uncomment the servers you use.
docker compose up -d --build
docker compose exec gateway beacongw-cli health
docker compose exec gateway beacongw-cli servers list
docker compose exec gateway beacongw-cli clients create "My laptop"
```

Save the printed API key in your client's secret store. Each client gets its
own key. Revoke one with `beacongw-cli clients delete <client-id>`.

Compose uses Linux host networking so the gateway and its OAuth callback
stay on host loopback. The image runs as UID 10001. Its named volume holds
the database **and** encryption keys. Protect backups of the entire volume.
Use only trusted stdio commands. They run with the daemon's permissions and
network access. The image includes no JS or Python runtime. Extend the image
with any stdio binaries you need. The daemon uses the service PATH. It skips
interactive shell startup files. Set PATH on the service or use absolute paths.

## Native installation

```sh
cargo build --release --locked -p beacongw-server -p beacongw-cli
export PATH="$PWD/target/release:$PATH"
export BEACONGW_DATA_DIR="$HOME/.local/state/beacongw-headless"
beacongw-server --config "$PWD/gateway.toml" --key-provider file
```

Use the same data directory for CLI commands. On Linux you can append
`service install` to the daemon command to install a systemd user service.
See the [operations guide](manual/headless-daemon-operations.md).

## Local web console

The optional console runs inside `beacongw-server`. Its HTML, JavaScript and CSS are
embedded in the binary. It listens on **127.0.0.1:45820** separately from MCP.
An administrator can launch commands as the daemon user. Only give the token
to trusted operators. MCP API keys cannot sign in to the console.

For Compose, create a new secret once in a private directory. The file inside
is readable by the container's UID 10001. Keep the directory private.

```sh
mkdir -m 700 .beacongw-secrets &&
  openssl rand -hex 32 > .beacongw-secrets/admin.token &&
  chmod 444 .beacongw-secrets/admin.token
docker compose -f compose.yaml -f compose.web.yaml up -d --build
```

For a native daemon, create the same secret and set these before starting it.

```sh
export BEACONGW_ADMIN_TOKEN_FILE="$PWD/.beacongw-secrets/admin.token"
export BEACONGW_WEB_CALLBACK=1
```

Open [the console](http://127.0.0.1:45820) and enter the administrator token.
The browser exchanges it for an in-memory session lasting up to eight hours.
Set `BEACONGW_ADMIN_PORT` to change the listener port. To disable the console,
unset `BEACONGW_ADMIN_AUTH`, `BEACONGW_ADMIN_TOKEN_FILE` and `BEACONGW_WEB_CALLBACK`.

### Remember a browser or use a passkey

Use **Remember this browser for 30 days** only in a private browser profile on a
trusted computer. The browser stores a non-extractable signing key in IndexedDB.
The daemon stores the public key and checks a new challenge on each return.
Browser trust ends after 30 days even with regular use. The administrator token
is never saved by the console in browser storage. Anyone who can use that
browser profile can administer the daemon during this time.

For passkeys, open [localhost](http://localhost:45820) on the daemon host
or use the configured HTTPS domain. Sign in, select **Trusted devices**,
then **Add passkey**, name it and confirm your administrator token.
Use **Sign in with a passkey** on the same origin. Your browser and
authenticator choose how to verify you, for example with Touch ID. Use a
browser with WebAuthn JSON support. IP addresses cannot be passkey domains.
Remembered browsers are separate for localhost and 127.0.0.1. Both features
require loopback or HTTPS. Avoid sending administrator tokens over plain LAN HTTP.

**Trusted devices** lists registered browsers and passkeys. **Revoke**
removes a registration and ends its active sessions. **Sign out** ends the
current session and forgets the current remembered browser. Signing out of
a passkey session leaves the passkey registered. Restarting the daemon ends
in-memory sessions. To invalidate every local registration, replace the
administrator token with a fresh random value and restart. Never reuse
a retired token. Existing local API clients can continue sending the token
as a bearer credential.

### Use one external identity provider

Set `BEACONGW_ADMIN_AUTH` explicitly to **cloudflare**, **google** or **oidc**
and restart. These modes replace local sign-in, including local bearer tokens,
remembered browsers and passkeys. Set `BEACONGW_ADMIN_EMAILS` to a comma-separated
list of exact administrator email addresses. Every listed identity has full
console access. Keep the list small, require MFA at the provider and protect
the console listener from direct public access. Configure the provider in
the daemon environment, outside the web console. Keep MCP client credentials,
tool approvals and peer authentication separate.

For Cloudflare Access, protect the entire console hostname with a self-hosted
application. Forward the public Host header and Access assertion to the daemon.
Configure the following values using your own Access application.

```sh
export BEACONGW_ADMIN_AUTH=cloudflare
export BEACONGW_ADMIN_ORIGIN=https://gateway.example.com
export BEACONGW_ADMIN_EMAILS=admin@example.com
export BEACONGW_ACCESS_ISSUER=https://your-team.cloudflareaccess.com
export BEACONGW_ACCESS_AUD=your-application-audience
```

The console verifies the RS256 signature, issuer, application audience, expiry,
subject and allowlisted email on every management request. It rejects an email
header alone. Access handles sign-in and sign-out. Signing keys are cached for
five minutes. Use a dedicated hostname and restrict any other reverse proxy
routes, including peer endpoints, to their intended clients.

For Google, create a web OAuth client and register the exact callback
`http://127.0.0.1:45820/console/callback` for a local daemon. For a remote
console, use the configured HTTPS origin plus `/console/callback`. Store the
client secret in a file readable only by the daemon user.

```sh
export BEACONGW_ADMIN_AUTH=google
export BEACONGW_ADMIN_ORIGIN=http://127.0.0.1:45820
export BEACONGW_ADMIN_EMAILS=admin@example.com
export BEACONGW_OIDC_CLIENT_ID=your-web-client-id
export BEACONGW_OIDC_SECRET_FILE=/path/to/private/oidc-secret
```

For another OpenID Connect provider use `BEACONGW_ADMIN_AUTH=oidc` and set
`BEACONGW_OIDC_ISSUER` to its exact HTTPS issuer. Discovery, authorization
code with PKCE, and a verified email claim in the ID token are required.
The console checks the browser binding, single-use state, nonce, signature,
issuer and audience. Sessions end at ID token expiry or eight hours, whichever
comes first. Sign-out ends the console session. The provider may still have
its own active session. Restart the daemon after changing the allowlist.

### Console sections

- **Servers, Catalog, Library and Built-ins** manage installations, features,
  credentials, restarts and upstream sign-in. Configure TOML definitions in
  the file itself. In the default space, conventional server IDs added in the
  console also get individual routes.
- **Stats** groups routed tool calls by client ID and server across spaces.
  The daemon records the latest 5,000 events in SQLite while the console is
  enabled. This is best effort. It excludes built-in and portal shortcuts.
  Failed routing can appear as Unresolved. Keys for one client share its ID.
- **Clients, Credentials and Approvals** manage keys, limits, space locks,
  reusable credential profiles, tool requests and incoming OAuth consent.
  Review the client ID and callback before approving a request you initiated.
  Follow the return link in the browser on the client machine. The web
  console supports HTTPS and loopback HTTP callbacks.
  Under **Approvals**, **Missed requests** shows the last 50 tool prompts
  that expired or lost their waiting client since the daemon started.
  The history keeps only the client ID, tool name, time and outcome in memory.
  **Retry with client** prepares a message to copy to the original client.
  Close the dialog and review the fresh request. The console never replays a call.
- **Spaces, Feature sets and Workspaces** manage routing and grants.
  **Logs, Configuration and Diagnostics** cover troubleshooting, retention,
  import and export. Paste JSON to preview changes before applying them, or
  supply a path on the daemon host or inside its container.

Desktop tray, native file dialogs, OS integration and desktop updates remain
in Tauri. Manage process startup, deployment secrets and listener settings
on the host. This is a single-operator console with no per-admin roles.

### Finding installed servers

Open **Servers** and choose a space. **Auto-tag servers** adds suggested tags to recognized installations in that space, including disabled servers. Suggestions use the server ID and fall back to registry categories. Existing tags stay intact. Choose **Edit tags** to rename or remove tags on one installation. Tags are local to the installation and do not grant access or change MCP client configuration.

Click tags to require all of them. Combine them with a status, transport or source filter, or choose **Untagged**. Search accepts plain terms, quoted phrases and the fields `name:`, `id:`, `alias:`, `tag:`, `tool:`, `category:`, `source:`, `transport:` and `status:`. Try `tag:books tool:search` or `name:"open library"`. **Reset** clears filters and returns to account grouping.

**Newest installed** uses the installation date. **Recently updated** uses the server record's modification date. Activity sorts cover native Code Mode backend calls and pinned calls since startup. Average bytes measure serialized content and structured results. Cache hits do not add backend calls. **OAuth expiring** shows known deadlines within 24 hours, including past dates. A refresh token without an expiry suppresses warnings for short-lived access tokens.

### Idle connections

With `idle_timeout_secs` set to a positive value, the daemon checks every 30 seconds for idle transports. An idle server appears as **On demand**. Its OAuth credentials and cached tools remain available. The next authorized tool call opens the connection again. Explicit logout still clears credentials and removes the tools from discovery.

### Browser sign-in and notifications

Select **Authenticate** or open `/auth/linear` on the console. With
`BEACONGW_WEB_CALLBACK=1` the upstream redirect is
`http://127.0.0.1:45820/oauth2redirect`. The daemon reconnects after
authorization and refreshes expiring tokens when the provider permits it.
Providers may require registering the exact callback. For a remote host
forward port 45820, or put the console behind a private HTTPS reverse proxy
and set `BEACONGW_ADMIN_ORIGIN` to its exact origin, e.g.
`https://admin.example.com` without a trailing slash. Preserve the browser
Origin header, keep query strings out of access logs and restrict access to
operators. Keep the management listener separate from the public MCP proxy.

Keep the sign-in dialog open while approving access in the other tab. The
callback page checks for a completed MCP connection. The console also checks
every two seconds for up to five minutes and closes the dialog on success.
If the browser cannot reach the callback listener, select **Paste a callback
URL instead** and paste the complete address after approval. The console
checks the redirect address and state, then submits the response to the
local admin API. Treat that URL as a secret and never send it in chat.

Set `BEACONGW_AUTH_WEBHOOK` to an HTTPS or loopback receiver to get JSON POSTs
with `event` (`auth_required`), `space_id`, `server_id` and `url` (null without
the console). The daemon polls every 15 seconds, retries failed delivery
and suppresses repeat alerts during the same observed sign-in episode.
Restarting resets deduplication. The signal depends on the server entering
the auth-required state. It cannot predict provider revocations.

### Named accounts

On **Add server** or **Install**, enter an optional account name. Leaving it
blank uses **Default**. The server ID stays permanent for credentials,
permissions, tool prefixes and existing client URLs.

Choose **Add account** on the source row in **Servers** or **Catalog**.
The same setup form keeps the server ID and connection type fixed. Enter
each command argument in its own row, including arguments containing spaces.
Existing access tokens are never filled in. Enter a name such as
Personal or Work, supply any new credentials, then connect or save disabled.
For example, adding Work to `gmail` creates `gmail--work`. Its default-space
route is `/servers/gmail--work/mcp`. Give clients a separate key limited to
that ID. Existing unrestricted aggregate clients may see the new account
after it connects. Review their permissions before enabling it.

For the standard local `audible` installation, choose **Connect now** to
open the same marketplace and Amazon sign-in dialog for each account.
New accounts store their Audible profile in a private directory. The
original installation continues to use the host’s default profile.

Under **Manage → Account name and aliases**, rename an account or add
another path. For example, renaming Personal to Work makes
`/servers/gmail--work/mcp` the preferred path while the previous path still
works. An alias such as `inbox` adds `/servers/inbox/mcp` for the same account.
Each path resolves directly to the same server without an HTTP redirect.
You can remove extra aliases after switching clients to the preferred path.
Removing a path breaks connections that use it. The permanent server ID
always works. Only the default space has individual server paths.

Each entry has its own OAuth state, token storage and server settings.
The original entry is unchanged. Local commands get fresh home, XDG, MCP
state and mcp-remote directories. The helpers still run as the daemon user. A helper that uses system credentials or hardcoded files
may still share a login. Check the provider identity before using it.
External helpers control their own callbacks. For `gmail-google-mcp`, the
form offers to reuse the Google application ID and secret with a fresh login.
Account directories under `accounts/` can contain helper credentials and
remain on disk after removing a server. A new account gets a new directory.

## Configuration and access

```toml
registry = false

[servers.linear]
url = "https://mcp.linear.app/mcp"

[servers.local]
command = "/usr/local/bin/my-mcp-server"
args = ["--stdio"]
env = { KEY = "${file:/run/secrets/local_key}" }

[clients.mcp_abcd1234]
servers = ["linear"]
```

Use lowercase ASCII IDs starting with a letter, followed by letters, digits
or hyphens. Each server accepts an optional tool prefix via `alias`.
Keep credentials out of the file and command arguments. Use OAuth for
protected remote servers. URLs must be HTTP(S) without user info, query or
fragment. Use HTTPS outside loopback.

Use `${NAME}` or `${file:/absolute/path}` inside header and environment values.
Make those variables and files available to the daemon. File contents have
trailing line endings stripped. Resolved values go into the encrypted input
store. The daemon checks TOML and referenced files every three seconds.
Invalid syntax or missing secrets skip the reload. Restart to change registry
mode or process environment. If an editor replaces a single bind-mounted
file by renaming it, recreate the container to pick up the new inode.
Use a new server ID when switching providers to avoid reusing credentials.

At startup the daemon syncs these definitions to the default Space. Removing
an entry uninstalls that managed server. Use an empty `[servers]` table to
remove all managed servers. CLI-created entries are separate. Keep the
configuration path and default Space stable. Starting without `--config`
keeps installed definitions, restores upstream registry defaults and serves
only the aggregate route when the console is disabled. Set `registry = true`
to enable catalog discovery with a config file.

Send `Authorization: Bearer <client-key>` on every Streamable HTTP request.

| Path | Visible features |
| --- | --- |
| `/mcp` | All features granted by the resolved workspace |
| `/servers/linear/mcp` | Granted Linear tools, prompts and resources |
| `/servers/local/mcp` | Granted local features |

Paths have independent MCP sessions and retain qualified tool names. A path
restricts the request, **not the key**. The same key can use other paths
within its grants unless you set client limits.

Use the exact client ID shown in Clients. With a `[clients]` table, unlisted
clients have no servers, `servers = []` denies all and `servers = ["*"]`
preserves normal grants. Removing the entire table lifts that restriction.
Console limits persist independently and can only narrow the configured
access. These limits apply to existing sessions on both types of URL.
Server IDs apply across spaces, so pin a client to a space when needed.

Check the Starter feature set before sharing a key.
New profiles may include every tool automatically. For manual grants, run
`beacongw-cli feature-sets list` and then
`beacongw-cli feature-sets include <set-id> --server linear` after discovery.

## On-demand startup and client context

Set `lazy_start = true` at the top of the TOML file, before any tables,
and restart the daemon. The default is false. On first enable, or when no
available features are cached, the gateway connects to discover schemas.
On subsequent starts it serves cached discovery and shows **on demand**
in the console. Listing tools, prompts or resources does not launch those
servers. The first authorized tool call, prompt retrieval or resource read
connects the selected server. Concurrent calls share the pool connection.
Connections stay open for reuse. OAuth refresh runs independently at startup.
Restart a server from the console to refresh an outdated catalog immediately.

Lazy startup saves processes and network connections. A client that lists
tools still receives schemas for every tool its grants and URL allow.

- In T3 Code, register each service once at `/servers/<id>/mcp`. Enable the
  common ones globally and use project overrides for the others. Keep
  repository-bound stdio servers in the client when they depend on its
  current working directory.
- For a client with a single gateway registration, use `/mcp` with a
  separate, restricted client key and a small feature set. A server URL
  alone does not restrict the key. Use separate credentials when projects
  must have different access. Avoid registering the same tools through
  both routes in a single session.
- Server-specific routes and clients with a server allowlist omit the
  management tool schemas and instructions. Unrestricted aggregate
  clients can use the optional management tools. Their catalog search
  can see beyond the current feature set.

## CLI OAuth without the console

From your workstation, connect to the Linux host with both loopback forwards.

```sh
ssh -o ExitOnForwardFailure=yes -L 45818:127.0.0.1:45818 -L 45819:127.0.0.1:45819 user@host
# In that remote shell, from the Compose directory
docker compose exec gateway beacongw-cli servers auth linear
```

Open the printed authorization link locally while SSH stays connected.
Check the URL's redirect_uri. If the daemon chose a different callback port
because 45819 was busy, forward that port on both sides before opening the link.
The client can now use `http://127.0.0.1:45818/servers/linear/mcp` over SSH.
The daemon stores upstream credentials and uses refresh tokens when available.
When consent is revoked or the provider refuses refresh, run the auth command
again. Treat the printed URL as sensitive.

## Verification

```sh
cargo test --locked -p tests --test oauth
cargo test --locked -p beacongw-server -p beacongw-cli -p beacongw-gateway -p beacongw-runtime
python3 scripts/headless-smoke.py
python3 scripts/headless-admin-smoke.py
```

The smoke tests use disposable data directories. One exercises two local
stdio servers and changes permissions on a live session. The other runs
a local OAuth provider and webhook receiver, including two notification
intervals. Both use the release binaries above. Set `BIN_DIR` for a different build.

## macOS service and background updates

See [macOS boot setup](manual/macos-daemon.md) for a basic daemon.
The optional fork updater runs as the same unprivileged account from
`~/Library/Application Support/BeaconGatewayHeadless/update.py`. It requires
Python 3.10+, Git, Cargo, the macOS build tools and a release layout with
`current` pointing at `releases/<full commit SHA>`. It expects the console
on the default port and a private `admin.token` file in that directory.
It never needs administrator privileges.

The updater follows fast-forward changes to `hongkongkiwi-ai-lab/beacongateway`
on `main`. Enable it only if you trust write access to that branch.
A change triggers a local build with the committed lockfile and two
isolated smoke tests. The updater switches both binaries, asks the daemon
to exit and checks the replacement through the control socket and console.
An update briefly interrupts active sessions. Failed activation restores
the previous binary link. This cannot undo a database migration. Keep
independent backups of the state directory.

The installed launchd job checks on boot and every six hours. Inspect
`update.log` in the service directory for the latest result. Create an
empty `pause-updates` file there to pause automatic installation, then
remove it to resume. The updater itself and launchd settings are maintained
separately. The build cache is kept under `~/Library/Caches/BeaconGatewayHeadless`.

### Choosing an update source

Before enabling the macOS updater, pin its source in the service directory.
This file controls which code runs as your user. Keep it private. A missing
or malformed file stops the check without falling back to another repository.

```sh
umask 077
printf '%s\n' hongkongkiwi-ai-lab/beacongateway > "$HOME/Library/Application Support/BeaconGatewayHeadless/update-repository"
```

Desktop builds embed their feed at compile time. Both startup and manual
checks default to this fork's latest stable GitHub release. GitHub ignores
the prerelease channel header. To use another feed or a different signing
key, pass a Tauri merge configuration at build time, for example
`pnpm -C apps/desktop exec tauri build --config /absolute/path/to/updates.json`.
Set `plugins.updater.endpoints` to the complete list of trusted manifest URLs
and `plugins.updater.pubkey` to the matching public key. A desktop release
needs a published `latest.json` and signed artifacts. The headless updater
does not use Tauri releases.

## Project portals

[Code Mode](code-mode.md) adds bounded JavaScript workflows across approved tools in compact portals.

In the local console open **Portals**, create a portal and select specific
server IDs in its space. Connect a Streamable HTTP client to
`http://127.0.0.1:45818/portals/<id>/mcp`. Bind a dedicated client under
**Clients → Portal** before handing out its key. Unbound clients retain
their existing aggregate and direct routes. A binding restricts every key
of that client. Portal settings and bindings persist in the daemon database.

Portals expose tools only. Access is intersected with the active space,
feature grants and client limits. Set `tools` to an array of exact qualified
names or use `null` to inherit all granted tools on those servers. Each
invocation goes to **Approvals** unless the name is listed in `automatic`.
Review that list carefully, particularly for tools capable of running code.
A result over `max_result_bytes` is withheld after execution. Avoid retrying
writes. Reconnect clients after changing a portal.

- `standard` keeps full tool schemas and per-tool client controls.
- `minimal` keeps tool names with open argument objects and adds `query_tools`.
- `compact` advertises `query_tools` and `call_tool`. Search with
  `{"query":"projects"}`, then request the schema using
  `{"query":"example_list_projects","exact":true}`. Pass the selected
  name and an arguments object to `call_tool`. Discovery reads the cached
  catalog, returns five summaries at a time and accepts an offset.

### Optional federated search

Setting `web_search` to true separately enables a dedicated public web
search operation even if `tools` is empty. It requires the caller to have
access to `parallel-search_web_search` on `parallel-search` or
`omnisearch_execute` on `omnisearch` with Code Mode enabled. Keep the raw
execute tool out of a search-only portal. Public searches run automatically.
The default is Parallel when available, followed in preference by Brave.
Select multiple providers explicitly with an argument such as
`{"query":"Rust releases","sources":["parallel","brave","exa","kagi","tavily"]}`.
Restrict providers with the optional portal field `search_sources`, an array
of provider names. Provider availability depends on upstream accounts. Each selected provider
receives the query and may charge for it. Keep private data out of searches.

The gateway merges up to ten links, skips duplicate URLs, and reports the
number of usable hits per source. A failed provider can yield zero hits.
Up to 128 nonempty provider responses are cached in memory for five minutes,
scoped by client, portal, space, grants, source and query. Use `refresh:true`
to bypass reads. Restarting clears the cache.
