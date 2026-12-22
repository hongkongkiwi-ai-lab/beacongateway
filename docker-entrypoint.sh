#!/bin/sh
set -eu

DATA_DIR="${MCPMUX_DATA_DIR:-/data}"
export MCPMUX_KEY_PROVIDER="${MCPMUX_KEY_PROVIDER:-file}"
mkdir -p "$DATA_DIR" "${XDG_CACHE_HOME:-$DATA_DIR/.cache}"

# Allow passing MCPMUX_ADMIN_TOKEN via env var in container deployments
# (writes a 0600 token file and exports MCPMUX_ADMIN_TOKEN_FILE).
if [ -z "${MCPMUX_ADMIN_TOKEN_FILE:-}" ] && [ -n "${MCPMUX_ADMIN_TOKEN:-}" ]; then
    TOKEN_FILE="$DATA_DIR/admin.token"
    umask 077
    printf '%s\n' "$MCPMUX_ADMIN_TOKEN" > "$TOKEN_FILE"
    chmod 0600 "$TOKEN_FILE"
    export MCPMUX_ADMIN_TOKEN_FILE="$TOKEN_FILE"
fi
unset MCPMUX_ADMIN_TOKEN

exec /usr/local/bin/mcpmuxd "$@"
