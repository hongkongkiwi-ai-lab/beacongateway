# Start beacongw-server at boot on macOS

A system LaunchDaemon can start before the first GUI login. It runs the
gateway as the chosen account. FileVault still requires disk unlock.
Use one daemon per data directory. Avoid sharing a port with the desktop app.

Build the daemon and CLI, then copy them outside the source checkout.

```sh
cargo build --locked --release -p beacongw-server -p beacongw-cli
root="$HOME/Library/Application Support/BeaconGatewayHeadless"
mkdir -p "$root/bin" "$root/logs"
chmod 700 "$root"
install -m 755 target/release/beacongw-server target/release/beacongw-cli "$root/bin/"
```

Save the following as `org.beacongw.daemon.plist`. Replace `alice` and
`/Users/alice` with the account and absolute home directory. Include any
directories your stdio commands need in PATH. The daemon inherits the
service environment and skips interactive shell startup files.

```xml
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>Label</key><string>org.beacongw.daemon</string>
  <key>UserName</key><string>alice</string>
  <key>ProgramArguments</key><array>
    <string>/Users/alice/Library/Application Support/BeaconGatewayHeadless/bin/beacongw-server</string>
    <string>--data-dir</string><string>/Users/alice/Library/Application Support/BeaconGatewayHeadless/state</string>
    <string>--key-provider</string><string>file</string>
    <string>--log-dir</string><string>/Users/alice/Library/Application Support/BeaconGatewayHeadless/logs</string>
  </array>
  <key>EnvironmentVariables</key><dict>
    <key>HOME</key><string>/Users/alice</string>
    <key>PATH</key><string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
  </dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ThrottleInterval</key><integer>10</integer>
  <key>Umask</key><integer>63</integer>
</dict></plist>
```

The file provider works without unlocking a login keychain. Protect the
entire state directory, which contains both the database and its keys.
Only install a plist you trust. Confirm UserName is an unprivileged account.

```sh
job=/Library/LaunchDaemons/org.beacongw.daemon.plist
plutil -lint org.beacongw.daemon.plist
sudo install -o root -g wheel -m 644 org.beacongw.daemon.plist "$job"
sudo launchctl bootstrap system "$job"
launchctl print system/org.beacongw.daemon
"$root/bin/beacongw-cli" --data-dir "$root/state" health
```

To stop and remove automatic startup while keeping the data, run

```sh
sudo launchctl bootout system/org.beacongw.daemon
sudo rm /Library/LaunchDaemons/org.beacongw.daemon.plist
```
