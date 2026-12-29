#!/usr/bin/env bash
set -euo pipefail

# Template for configuring Cloudflare Worker secrets for BeaconGW.
# Export the environment variables below (or source a local .env that is gitignored),
# then run: ./setup-secrets.example.sh -c wrangler.local.jsonc

CONFIG_ARGS=("$@")

put_secret() {
  local name="$1"
  local value="${!name:-}"
  if [[ -n "$value" ]]; then
    printf '%s' "$value" | npx wrangler secret put "$name" "${CONFIG_ARGS[@]}"
  else
    echo "Skipping $name (not set in environment)"
  fi
}

# Core BeaconGW Admin Auth (or Cloudflare Access)
put_secret ADMIN_KEY
put_secret TOTP_SECRET
put_secret CF_ACCESS_TEAM_DOMAIN
put_secret CF_ACCESS_AUD
put_secret CF_ACCESS_ADMIN_EMAILS

# Static Upstream API Keys / Bearer Tokens
put_secret UPSTREAM_context7
put_secret UPSTREAM_exa
put_secret UPSTREAM_huggingface
put_secret UPSTREAM_ref
put_secret UPSTREAM_github

# Service Binding Tokens (if your sub-workers enforce Bearer auth)
put_secret UPSTREAM_iherb
put_secret UPSTREAM_hk-powerbank
put_secret UPSTREAM_hk-property-valuation
put_secret UPSTREAM_openform
put_secret UPSTREAM_namecheap
put_secret UPSTREAM_brave-search
put_secret UPSTREAM_tavily
put_secret UPSTREAM_home-assistant
