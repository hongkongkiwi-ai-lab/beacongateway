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

# Optional base64-encoded bootstrap configs for ephemeral container deployments
# (e.g. Cloudflare Containers where /data resets across sleeps).
if [ -n "${MCPMUX_SPACE_CONFIG_B64:-}" ] && [ ! -f "$DATA_DIR/.space-bootstrapped" ]; then
    BOOTSTRAP_FILE="$DATA_DIR/bootstrap-space.json"
    umask 077
    printf '%s' "$MCPMUX_SPACE_CONFIG_B64" | base64 -d > "$BOOTSTRAP_FILE"
    chmod 0600 "$BOOTSTRAP_FILE"
    (
        i=0
        while [ "$i" -lt 100 ]; do
            if /usr/local/bin/mcpmux health >/dev/null 2>&1; then
                if /usr/local/bin/mcpmux --yes config import "$BOOTSTRAP_FILE"; then
                    touch "$DATA_DIR/.space-bootstrapped"
                    rm -f "$BOOTSTRAP_FILE"
                else
                    echo "mcpmux bootstrap config import failed" >&2
                fi
                exit 0
            fi
            i=$((i + 1))
            sleep 0.2
        done
        echo "mcpmux bootstrap timed out waiting for daemon health" >&2
    ) &
fi
unset MCPMUX_SPACE_CONFIG_B64

if [ -n "${MCPMUX_GATEWAY_TOML_B64:-}" ]; then
    GATEWAY_FILE="$DATA_DIR/gateway.toml"
    if [ ! -f "$GATEWAY_FILE" ]; then
        umask 077
        printf '%s' "$MCPMUX_GATEWAY_TOML_B64" | base64 -d > "$GATEWAY_FILE"
        chmod 0600 "$GATEWAY_FILE"
    fi
    export MCPMUX_CONFIG="$GATEWAY_FILE"
fi
unset MCPMUX_GATEWAY_TOML_B64

exec /usr/local/bin/mcpmuxd "$@"
