# Code Mode

Use a workflow when the next steps are predictable and intermediate data is large. For a single lookup, keep calling the original tool. Code Mode is off by default. The MCP servers and existing client settings need no changes.

## Native Beacon Gateway

Build the daemon and CLI from this checkout with `cargo build --locked -p beacongw-server -p beacongw-cli`. In the local console, choose a dedicated compact portal and copy its space UUID. Generate its configuration using the IDs of the servers installed in that space.

```sh
python3 scripts/code-mode-profile.py --space "$SPACE_UUID" \
  weather=hongkong-weather-skill trains=hongkong-mtr-skill
```

Paste the output into the portal configuration, bind a dedicated client and connect it to `/portals/<id>/mcp`. The helper prints configuration only. It assumes the server IDs are also the tool prefixes. If a server uses an alias, adjust the qualified names in `tools` and `automatic`. Keep the original server IDs and raw operation names in `code_reads` and `code_writes`. Reconnect after editing. To disable execution, remove both maps and the optional `code_only` flag.

The helper limits the portal's ordinary tools too. Adding only the two maps to an existing compact portal keeps that portal's existing tool list. Search with `query_tools` and `{"query":"weather"}`. Use `{"query":"weather_hko_warnings","exact":true}` to get the authoritative input schema and a compact TypeScript signature. The signature shows up to 64 top-level properties. Only names marked `codeMode` are available inside a workflow.

### Two-tool portal

Use `--code-only` to expose just `query_tools` and `execute_code`. Add any installed MCP by specifying its exact server ID and reviewed read operation. For example, with two local demo servers, run

```sh
python3 scripts/code-mode-profile.py --space "$SPACE_UUID" --code-only \
  --read alpha:ping --read beta:ping
```

The generated JSON sets `code_only: true`. The portal rejects direct tool calls, including `call_tool`. Discovery excludes operations outside the execution catalog and ambiguous qualified names. If no eligible operations remain, the tool list is empty. Web search aggregation is unavailable in this mode. Optional eager tools appear as additional direct calls and use the same approval and routing checks. Keep the client bound to the portal to restrict access through other routes. The operator must verify that each `--read` is actually read-only.

### One connection for a client

Create a portal in the console, replace the sample space ID and bind a dedicated client under Clients. Connect it to `/mcp` or use `beacongw bridge --unified --key-file /path/to/private.key`. Other clients keep their existing routes.

```json
{
  "space_id": "00000000-0000-0000-0000-000000000001",
  "servers": ["*"],
  "mode": "compact",
  "code_only": true,
  "unified": true,
  "discover_all": true,
  "code_reads": {"docs": ["lookup"]},
  "automatic": ["docs_lookup"],
  "blocked_servers": [],
  "blocked_tools": [],
  "eager_tools": []
}
```

Discovery follows the resolved space, workspace feature sets, client limits and available server catalog on each query. Wildcard membership includes newly discovered operations. Explicit exclusions use server IDs or qualified tool names. A project can use its own client binding and a narrower portal. Space boundaries remain enforced.

Only reviewed `code_reads` may run in parallel or use automatic approval. Other operations require one-time approval with their arguments, even with `automatic_all`. Discovery labels unreviewed read hints as `review_read`, unknown operations as `review`, and declared writes as `write`. Review upstream behavior before making exceptions. Pins add schema tokens and retain the same authorization checks. Keep sensitive operations outside the catalog with the block lists or a feature set.

Stats shows process-wide estimates since restart. Tool definition counts compare authorized schemas with the projection for each list request. Workflow counters compare intermediate data with successful output and track JavaScript and discovery separately. Estimates divide serialized bytes by four and exclude provider caching, model inference and transport framing. No arguments, code or results are stored by these counters.

### Keeping results small

Keep ordinary MCP tools usable directly. Prefer paginated search with a small limit, stable identifiers, optional field selection and a separate detail lookup. Declare `outputSchema` for structured results and return matching `structuredContent`. No server changes are required for existing text results.

Use `{"query":"alpha_ping","exact":true,"includeOutputSchema":true}` with `query_tools` when you need to inspect a declared result shape. The gateway omits it by default. Apply supported filters in the upstream call first, then use JavaScript to join results and return only the fields the user needs. Filtering in JavaScript alone still transfers the full upstream response to Beacon Gateway.

### Running a workflow

Pass this JavaScript function body in the `code` field of `execute_code`, using the names returned by discovery.

```js
const [warnings, trains] = batch([
  { name: 'weather_hko_warnings', args: {} },
  { name: 'trains_mtr_status', args: {} },
]);
return { warnings, trains };
```

`call(name, args)` runs a single step. Use normal synchronous JavaScript for conditions, iteration, filtering and aggregation. Results prefer structured content, then a single text block parsed as JSON if possible, otherwise plain text or an array of content blocks. The final result is JSON text. An error stops the workflow. Parallel siblings may already have run. There is no rollback.

### Reusing workflows and public results

In **Portals**, edit a native code-only portal and add a `workflows` map such as `{"check":"return call(\"alpha_ping\")"}`. Discover names with `query_tools({"query":"@workflows"})` and run one with `execute_code({"code":"@check"})`. Each operation still checks the current client's grants and approvals. Keep credentials out of workflow bodies. A portal accepts up to 64 named bodies, each up to 16 KiB.

To cache a public, repeatable lookup for five minutes, include it in both `code_reads` and `cache_reads`, for example `{"open-library":["get_work"]}`. Caching is opt-in. Only use public data and public arguments. Results stay in memory, scoped to space, client, session, grants, server, operation and arguments. Pinned direct calls, peer calls, errors, writes, keys over 4 KiB and results over 64 KiB skip this cache.

Run `uv run --with tiktoken scripts/audit-unified.py --key-file "$CLIENT_KEY_FILE" --tokens` to check discovery after installing or updating servers. It pages through the authorized catalog and validates each exact schema without executing tools. It measures advertised JSON and discovery payloads, excluding model messages and transport overhead.

### Recovering from a failed operation

The native gateway returns a short explanation and MCP `structuredContent` for backend failures in `execute_code` and pinned operations. Look for `code`, `server`, `tool`, `action`, `readOnly` and `retry`. Only an authorized server with pending gateway OAuth can supply a gateway-generated `authUrl`. Clients advertising URL elicitation receive MCP error `-32042` with the sign-in request. Other clients can show the text and link. A session managed by a local MCP may require its own login command.

| Code | Next step |
| --- | --- |
| `AUTH_REQUIRED`, `AUTH_EXPIRED` | Follow the trusted login instructions. Never send cookies or tokens in chat. |
| `ACCOUNT_REQUIRED`, `PERMISSION_DENIED`, `APPROVAL_REQUIRED` | Check the profile, grants or human decision before proceeding. |
| `CONFIG_REQUIRED`, `INVALID_REQUEST` | Check server settings or tool arguments. For example, Carousell's missing endpoint manifest needs configuration. |
| `RATE_LIMITED`, `UPSTREAM_BLOCKED` | Wait or complete provider verification. |
| `SERVER_OFFLINE`, `SERVICE_UNAVAILABLE` | Check connectivity and server logs. |

After a successful OAuth reconnect the gateway may repeat the failed reviewed read once. It never replays a workflow. After interactive login, run only the affected read. Check the outcome of earlier writes before requesting fresh approval.

In **Servers**, use **Needs attention** to find connection problems and recent service failures. The console checks for changes while the page is active. A successful call to the same operation clears its notice. The gateway keeps up to 256 notices in memory for 30 minutes. Request, permission and approval errors stay with the caller.


### Permissions and writes

- [Read profiles](code-mode-profiles.json) are examples for reviewed operation names. Check each installed server version and configuration. The operator controls classification. Discovery hints alone never enable execution. Audible needs its full catalog for these names.
- Reads follow normal portal approvals. To avoid repeated prompts for trusted reads, add just their qualified names to `automatic`. Avoid combining private notes, activity histories, account information or device inventory with operations that can submit data to a third party. Code can pass any result into the next allowed call. Partition by trust boundary.
- [Write profiles](code-mode-writes.json) require an explicit selection, for example `python3 scripts/code-mode-profile.py --space "$SPACE_UUID" tea=teaforthree --write tea:tea_update`. Tea revision checks and manual review remain upstream. Namecheap bundles reads and mutations behind the same tools, so both domains and DNS require approval. Prefer a read-only Namecheap instance. No vault, cookie extraction, OTP retrieval, remote input, unrestricted agent or shell tools are included.
- Each selected write requires a fresh one-time decision with its arguments, including when invoked directly through the portal. Parallel writes are rejected. A timeout can occur after a write completed. Verify state before retrying.
- Native execution uses a fresh in-process QuickJS runtime with no host filesystem, environment, module loader or network APIs exposed. This is not OS process isolation. Use trusted clients. The gateway checks portal scope, client grants and exact backend identity on nested calls. Only the gateway holds upstream credentials. Tools can still return sensitive data.

## Cloudflare Worker

The hosted gateway supports reads on authenticated `/mcp` only. Generate a fragment with `python3 scripts/code-mode-profile.py weather=hongkong-weather-skill trains=hongkong-mtr-skill`. Merge its `CODE_READS` into Wrangler's `vars` and add the following top-level binding to your deployment configuration.

```json
{ "worker_loaders": [{ "binding": "CODE_LOADER" }] }
```

Use only trusted HTTPS servers and dedicated read-only credentials. The allowlist intersects the request's server grants. It controls workflow calls, not existing direct access. The Worker keeps unselected tools visible and replaces selected schemas with `query_tools` and `execute_code`. Use dotted names such as `weather.hko_warnings` and **await** both `call` and `batch`. A fresh [Dynamic Worker](https://developers.cloudflare.com/dynamic-workers/) receives only an RPC callback. Direct outbound network access is disabled. There is no hosted approval broker for writes. Remove the binding or allowlist to disable Code Mode.

| Limit                             | Native                                 | Worker                               |
| --------------------------------- | -------------------------------------- | ------------------------------------ |
| Workflow duration                 | 60 seconds including approvals         | 30 seconds, 50 ms child CPU budget   |
| Calls and parallelism             | 12 calls, 4 per batch                  | 12 calls, 4 in flight                |
| Source and each request batch     | 16 KiB each                            | 16 KiB each                          |
| Intermediate batch and final JSON | 512 KiB and 64 KiB                     | 512 KiB and 64 KiB                   |
| Runtime                           | 16 MiB JS heap, 4 concurrent workflows | Dynamic Worker, 16 child subrequests |

Native portal result limits also apply. Upstream timeouts and usage charges still apply to each operation.

## Reproduce the checks

From the repository root after building the native binaries, run the following.

```sh
cargo test --locked -p beacongw-gateway --lib
BIN_DIR=target/debug python3 scripts/headless-smoke.py
uv run --with tiktoken scripts/code-mode-tokens.py
cd deploy/cloudflare
npm test
wrangler dev --local --config wrangler.code-test.json --port 18738
# In a second shell
curl --fail http://127.0.0.1:18738/
```

The daemon smoke test compares ten warm pairs of sequential local requests against a single parallel workflow and verifies equal results. The token fixture compares two synthetic 100-product lists and one detail lookup. On the development machine the median was 4.14 ms direct and 3.30 ms batched for the two local pings. The product example used 2,631 versus 68 JSON payload tokens with o200k_base. These fixtures exclude model inference, initial discovery and protocol framing. They do not predict production costs or latency.

## Shopping and audiobook searches

After building the five sibling MCP projects with `cargo build --locked`, run the following from Beacon Gateway to check their advertised schemas in a temporary portal. This starts local stdio processes and makes no customer searches.

```sh
MCP_CATALOG_ROOT=.. BIN_DIR=target/debug python3 scripts/headless-smoke.py
```

For an installed space, substitute the actual server IDs in this example. It keeps approvals enabled. Audible needs full discovery. Leave iHerb out of routine workflows until its site transport is implemented.

```sh
python3 scripts/code-mode-profile.py --space "$SPACE_UUID" --code-only \
  --read amazon:search_products --read amazon:batch_get_products \
  --read audible:search_catalog --read carousell:search_app_listings \
  --read hktvmall:hktv_search --read hktvmall:hktv_get_products
```

This native workflow compares two sources without sending one service's results to the other. It preserves each source's currency and units. Use the exact names returned by discovery.

```js
const [amazon, hktv] = batch([
  { name: "amazon_search_products", args: {
    query: "oat milk", limit: 3, fields: ["asin", "title", "price", "currency"]
  }},
  { name: "hktvmall_hktv_search", args: {
    queries: ["oat milk"], limit: 3, compact: true
  }}
]);
return {
  amazon: { items: amazon.results, next: amazon.next_cursor },
  hktv: { groups: hktv.results, next: hktv.next_cursor }
};
```

Pass each returned `next_cursor` as `cursor` with the same search parameters. Audible and Carousell app search use provider pagination. Amazon offsets apply within one upstream page. Carousell manifest search covers the first 50 hits and HKTVmall covers the first 20 per query. These windows are recalculated on each request and may change as ranking changes.

### Onboarding and preferred providers

In **Feature sets**, create an automatic set only for clients that should
discover all available features, including future additions. Assign it to the
client ID in **Workspaces**. The default for new custom sets remains manual.
The first manual membership change freezes an automatic set. Keep sensitive
servers outside a wildcard portal with `blocked_servers`. Review new operations
before listing them in `code_reads` or `automatic`.

The web console tags recognized installations when added. In **Servers**, use
**Overlapping providers** and **Compare providers** to prioritize one provider
for a task. This writes a portal setting such as
`"preferred_providers":{"subscription revenue":"revenuecat"}`. Labels are
curated by provider and tool name. Ranking applies after grant filtering.
Exact lookup still resolves only the requested qualified name.

Run `query_tools` with `{"query":"@workflows"}` to list saved names. A saved
workflow can read a JSON object called `input` when supplied. For example, save
`return call("docs_lookup",{query:input.query})` as `lookup`, then send
`{"code":"@lookup","input":{"query":"routing"}}` to `execute_code`.
The combined script and serialized input must fit the 16 KiB execution limit.
Each nested call uses the current client's permissions and approval rules.
