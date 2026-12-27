# Independent BeaconGW gateways on macOS

Each Mac runs its existing gateway and an optional user LaunchAgent. A sync outage leaves
the local gateway running. The agent never forwards MCP traffic to the other Mac.
The agent polls every 30 seconds while logged in. Changes made during sleep converge
when both peers are reachable. A relay or synchronized folder lets them exchange snapshots
without being online simultaneously.

## Pair two trusted Macs

Use Node 24 or newer, Python 3 and the default BeaconGW data directory. Install the
required executables on each machine. The agent does not download or execute dependencies.
Use a private overlay such as Tailscale. Bind only to its IPv4 address. Do not expose
this port to the Internet. Peers must be trusted with shared definitions, including
command arguments, URLs and private library entries, which may contain sensitive data.

From this directory on each Mac, feed the same freshly generated 32-byte base64 key
through standard input from a password manager or an encrypted channel. Use a different
key for every pair. These example addresses must be replaced with your own.

```sh
# First Mac
./install.sh personal 100.64.0.1 ai 100.64.0.2 < "$PAIR_KEY_FILE"
# Second Mac
./install.sh ai 100.64.0.2 personal 100.64.0.1 < "$PAIR_KEY_FILE"
```

The installer writes to `~/Library/Application Support/BeaconGateway/peers`, creates
`~/.local/bin/beacongw-peers` and installs a LaunchAgent. Keep this directory private.
The agent stores local encryption keys alongside encrypted state under your user account.
Use FileVault for disk protection. Do not sync this directory.

Both agents start in preview. Preview publishes encrypted snapshots and records history.
Configure exclusions **before pairing** for sensitive inventories by running
`node agent.mjs init` with the same arguments and key in a precreated private peers
directory, editing its config, then running `./install.sh` without arguments.
Back up the gateway database and Space files before leaving preview.

- Run `beacongw-peers status` on each Mac. Check timestamps, links, setup and pending changes.
- Edit `config.json` in the peers directory. Set `preview` to false when ready.
- Restart after edits with `launchctl kickstart -k gui/$(id -u)/lab.hongkongkiwi.beacongw.peers`.
- Use `beacongw-peers review HASH` in a private terminal to inspect a pending definition.
  Use `accept HASH` to apply or `local HASH` to keep and publish your version. Decisions
  apply to the reviewed revision. Never accept executable changes without checking them.
- Run `./install.sh` without arguments to upgrade. Stop sync with
  `launchctl bootout gui/$(id -u)/lab.hongkongkiwi.beacongw.peers` and remove its
  plist from LaunchAgents to keep it stopped after login.
- Use `beacongw-peers revoke DEVICE` and restart on each remaining peer. Remove the
  corresponding relay and broker credentials and rotate any previously shared secrets.
  Revocation cannot erase copies already received.

## What moves

Space names identify Spaces across machines. Use unique names. Renames appear as a new
Space and removal of the old one. The agent adds missing Spaces, private library definitions
and disabled servers through local control RPC. It checks the Space import plan before
creating a server. Fix stale paths or inconsistent source rows before retrying a blocked import.
Home paths use `${HOME}/`. Environment, appended arguments and header overrides stay local.

The config accepts `localOnly` (server IDs), `localSpaces` (names), `localEnabled`
(server IDs with independent enablement) and `scope`, for example
`{"scope":{"search":"all","editor":[],"books":["ai"]}}`. Explicit scope takes precedence
over normal exclusions. Use reciprocal device IDs on the receiving side. Each additional
peer needs its own entry in `peers`. Scope is a per-link filter. A trusted recipient can
republish data, so configure exclusions on every device.

Each record has a version vector. Independent records merge, concurrent edits wait for
review, and deletion markers prevent old snapshots from restoring removed entries.
Enabling, disabling, input changes, permission changes and server removals require review.
Existing server definition replacements, Space removals, nested feature sets, ambiguous
feature matches and changes to populated permission sets need local edits. Built-in permissions,
OAuth sessions, processes, logs, browser data and client bindings remain local.
The old `beacongw sync` Git snapshot commands remain separate. Avoid importing legacy hub
snapshots while peer sync is active.

## Optional inputs

Both devices must opt in with `"shareInputs":["search"]`. Restart both agents.
Pass a JSON map of input names to values via stdin to
`beacongw-peers share 'My Space' search`. A null value removes the named input.
For file-key gateways the optional helper reads exactly the named fields through
BeaconGW's storage library. Run in a private shell with tracing disabled.

```sh
cargo build --locked --manifest-path inputs/Cargo.toml
inputs/target/debug/beacongw-pair-inputs "$SPACE_ID" search API_KEY |
  beacongw-peers share 'My Space' search
```

Review the receiving definition and accept the input change there. Reconnect the
server to pick up new inputs. To end a one-time transfer run
`beacongw-peers forget-inputs 'My Space' search` on the sender, remove the ID from
`shareInputs` on both Macs and restart both. This leaves the installed input intact.
Do not pipe OAuth refresh tokens through this mechanism.

## Optional transports

Set `methods` inside a peer entry. The default is `["direct"]` on port 45919. Each
direction has a separate AES-256-GCM authenticated channel. Only encrypted snapshots
travel over the overlay. Traffic timing, device IDs and size are visible.

- `["folder"]` needs `folder`, an existing absolute path synchronized by your own file service.
- `["direct","cloudflare"]` also uploads to the relay on each tick, even while direct works.
  Use `["cloudflare"]` for relay only. Set `relay` to the HTTPS Worker origin and `token`
  to the local device credential. The relay retains the latest ciphertext per direction.
  Polling consumes Worker requests and D1 reads and writes. Snapshots are limited to 1.5 MB.

To provision the relay, create the D1 database named in wrangler.jsonc, add its database ID,
apply schema.sql remotely and set the Worker secret DEVICES to a JSON object mapping device
IDs to independent random tokens of at least 32 bytes. Deploy with Wrangler from this directory.
The relay never needs the pair keys.

## Optional shared Linear login

The separate broker is a single-account, read-only Linear integration. It can see provider
tokens and MCP traffic. It requires Internet access and does not depend on either Mac.
Use broker.jsonc, configure ORIGIN as its exact HTTPS origin, set a random ADMIN secret
and a separate DEVICES map with fresh credentials, then deploy that Worker. Keep ADMIN
off client machines. POST /start with the admin bearer credential and open the returned
authorization URL privately. The Worker registers a public PKCE client and stores the
resulting session in a Durable Object. Configure a separate local HTTP server on each
Mac pointing at /mcp with its own device bearer header. Exclude that server from sync.
POST /disconnect as admin to clear broker state. Revoke the grant at Linear as needed.
Other OAuth providers use independent local authorizations.

## Checks

Run `node --test peers.test.mjs`, `sh -n install.sh`, `cargo clippy --locked --manifest-path inputs/Cargo.toml -- -D warnings`
and Wrangler deploy dry runs with each config. Broker tests use a simulated provider.

## Portable WASM plugins

Install Wasmtime 52 using Homebrew on Apple Silicon and run the installer on each Mac.
Use a core WASI Preview 1 command module that implements newline-delimited MCP over stdio.
The gateway launches the local runner through its existing stdio transport. Each plugin
runs in its own Wasmtime process. The same module bytes travel inside the encrypted server
record. Native binaries and arbitrary npm packages require a WASI port before they can run
this way.

```sh
rustup target add wasm32-wasip1
cargo build --locked --manifest-path example/Cargo.toml --release --target wasm32-wasip1
module=example/target/wasm32-wasip1/release/beacongw-wasi-example.wasm
shasum -a 256 "$module"
beacongw-peers wasm-install 'My Space' wasm-word-count "$module"
```

Compare the printed SHA-256 with a trusted build. On each Mac use
`beacongw-peers wasm-approve HASH` and enable the server in BeaconGW. The approval is
local to the hash and applies to all instances of those bytes on the device. Stop the
plugin and use `beacongw-peers wasm-revoke HASH` to block subsequent launches.
Keep Wasmtime updated.

- The default grants stdio, clocks and randomness. Host environment variables, network
  access and host directory mounts are disabled. Treat all MCP input and output as data
  the plugin can see or return, including sensitive prompts.
- `wasm-approve HASH --scratch` grants a persistent, writable directory at /data.
  It is shared across local instances of that digest. There is no disk quota.
- Set `wasmOnly` to true in the receiving agent config and restart to reject incoming
  native server and library changes. This is an import policy. Existing native servers
  and manual local installs remain under the gateway's normal controls.
- Each launch has one billion Wasmtime fuel units and one linear memory limited to 64 MiB.
  Fuel is cumulative for that instance. Blocking I/O and compilation have separate costs.
  The module size limit is 768 KiB. Direct snapshots have a 16 MiB aggregate limit and
  D1 snapshots a 1.5 MB limit. Large inventories should use folder sync.
- Run `sh example/probe.sh` to verify actual filesystem, networking, environment and
  scratch behavior with the local runtime.
