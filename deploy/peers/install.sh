#!/bin/sh
set -eu
umask 077
cd "$(dirname "$0")"
dir="$HOME/Library/Application Support/BeaconGateway/peers"
label=lab.hongkongkiwi.beacongw.peers
plist="$HOME/Library/LaunchAgents/$label.plist"
mkdir -p "$dir" "$HOME/Library/LaunchAgents"
chmod 700 "$dir"
for file in wasm.mjs engine.mjs gateway.mjs transport.mjs agent.mjs; do
  cp "$file" "$dir/$file.new"
  mv "$dir/$file.new" "$dir/$file"
done
if [ "$#" -gt 0 ]; then
  node "$dir/agent.mjs" init "$@"
fi
test -f "$dir/config.json"
python3 - "$label" "$dir" "$plist" "$(command -v node)" <<'PY'
import plistlib,sys,os
label,root,plist,node=sys.argv[1:]
with open(plist,'wb') as f:
    plistlib.dump(dict(Label=label,ProgramArguments=[node,root+'/agent.mjs','run'],
      EnvironmentVariables=dict(PATH=os.environ['HOME']+'/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin'),
      RunAtLoad=True,KeepAlive=True,ThrottleInterval=30,StandardErrorPath=root+'/error.log'),f)
PY
mkdir -p "$HOME/.local/bin"
cat > "$HOME/.local/bin/beacongw-peers" <<WRAPPER
#!/bin/sh
exec "$(command -v node)" "$dir/agent.mjs" "\$@"
WRAPPER
chmod 700 "$HOME/.local/bin/beacongw-peers"
cat > "$HOME/.local/bin/beacongw-wasm" <<WRAPPER
#!/bin/sh
exec /usr/bin/env -i HOME="$HOME" "$(node -p 'process.execPath')" "$dir/wasm.mjs" "\$@"
WRAPPER
chmod 700 "$HOME/.local/bin/beacongw-wasm"
domain=gui/$(id -u)
if launchctl print "$domain/$label" >/dev/null 2>&1; then
  launchctl kickstart -k "$domain/$label"
else
  launchctl bootstrap "$domain" "$plist"
fi
