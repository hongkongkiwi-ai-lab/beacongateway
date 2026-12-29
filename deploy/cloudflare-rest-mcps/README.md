# BeaconGW REST MCPs Worker (`beacongw-rest-mcps`)

Lightweight, zero-dependency Cloudflare Worker hosting pure-REST MCP servers for private Service Binding into BeaconGW (`deploy/cloudflare`):

| Endpoint | Tools | Required Secrets |
| --- | --- | --- |
| `POST /brave/mcp` | `brave_web_search`, `brave_news_search` | `BRAVE_API_KEY` |
| `POST /tavily/mcp` | `tavily_search`, `tavily_extract` | `TAVILY_API_KEY` |
| `POST /home-assistant/mcp` | `ha_list_states`, `ha_get_state`, `ha_call_service` | `HOME_ASSISTANT_URL`, `HOME_ASSISTANT_TOKEN` |
| `POST /sequential-thinking/mcp` | `sequentialthinking` | *(none)* |
| `GET /health` | Health check | *(none)* |

## Local Verification

```bash
npm test
../cloudflare/node_modules/.bin/wrangler deploy --dry-run
```

## When Ready to Deploy

1. Set secrets:
   ```bash
   npx wrangler secret put BRAVE_API_KEY
   npx wrangler secret put TAVILY_API_KEY
   npx wrangler secret put HOME_ASSISTANT_URL
   npx wrangler secret put HOME_ASSISTANT_TOKEN
   npx wrangler secret put MCP_TOKEN   # optional Bearer auth
   ```
2. Deploy: `npx wrangler deploy`
3. Bind to `beacongw` via `services` in `deploy/cloudflare/wrangler.local.jsonc` (`REST_MCPS_WORKER`).
