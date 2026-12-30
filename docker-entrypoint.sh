#!/bin/sh
set -eu

DATA_DIR="${BEACONGW_DATA_DIR:-/data}"
export BEACONGW_KEY_PROVIDER="${BEACONGW_KEY_PROVIDER:-file}"
mkdir -p "$DATA_DIR" "${XDG_CACHE_HOME:-$DATA_DIR/.cache}"

chown_if_root() {
    if [ "$(id -u)" -eq 0 ] && id beacongw >/dev/null 2>&1; then
        chown beacongw:beacongw "$1"
    fi
}

# Allow passing BEACONGW_ADMIN_TOKEN via env var in container deployments
# (writes a 0600 token file and exports BEACONGW_ADMIN_TOKEN_FILE).
if [ -z "${BEACONGW_ADMIN_TOKEN_FILE:-}" ] && [ -n "${BEACONGW_ADMIN_TOKEN:-}" ]; then
    TOKEN_FILE="$DATA_DIR/admin.token"
    umask 077
    printf '%s\n' "$BEACONGW_ADMIN_TOKEN" > "$TOKEN_FILE"
    chmod 0600 "$TOKEN_FILE"
    chown_if_root "$TOKEN_FILE"
    export BEACONGW_ADMIN_TOKEN_FILE="$TOKEN_FILE"
fi
unset BEACONGW_ADMIN_TOKEN

# Optional base64-encoded bootstrap configs for ephemeral container deployments
# (e.g. Cloudflare Containers where /data resets across sleeps).
if [ -n "${BEACONGW_SPACE_CONFIG_B64:-}" ] && [ ! -f "$DATA_DIR/.space-bootstrapped" ]; then
    BOOTSTRAP_FILE="$DATA_DIR/bootstrap-space.json"
    umask 077
    printf '%s' "$BEACONGW_SPACE_CONFIG_B64" | base64 -d > "$BOOTSTRAP_FILE"
    chmod 0600 "$BOOTSTRAP_FILE"
    chown_if_root "$BOOTSTRAP_FILE"
    (
        i=0
        while [ "$i" -lt 100 ]; do
            if /usr/local/bin/beacongw health >/dev/null 2>&1; then
                if /usr/local/bin/beacongw --yes config import "$BOOTSTRAP_FILE"; then
                    touch "$DATA_DIR/.space-bootstrapped"
                    rm -f "$BOOTSTRAP_FILE"
                else
                    echo "beacongw bootstrap config import failed" >&2
                fi
                exit 0
            fi
            i=$((i + 1))
            sleep 0.2
        done
        echo "beacongw bootstrap timed out waiting for daemon health" >&2
    ) &
fi
unset BEACONGW_SPACE_CONFIG_B64

if [ -n "${BEACONGW_GATEWAY_TOML_B64:-}" ]; then
    GATEWAY_FILE="$DATA_DIR/gateway.toml"
    if [ ! -f "$GATEWAY_FILE" ]; then
        umask 077
        printf '%s' "$BEACONGW_GATEWAY_TOML_B64" | base64 -d > "$GATEWAY_FILE"
        chmod 0600 "$GATEWAY_FILE"
        chown_if_root "$GATEWAY_FILE"
    fi
    export BEACONGW_CONFIG="$GATEWAY_FILE"
fi
unset BEACONGW_GATEWAY_TOML_B64

exec /usr/local/bin/beacongw-server "$@"
