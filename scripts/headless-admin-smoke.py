"""Local OAuth, webhook and admin isolation test. No provider accounts required."""

from concurrent.futures import ThreadPoolExecutor
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler
import json
from urllib.parse import urlparse, parse_qs, urlencode
import os, secrets, socket, subprocess, tempfile, threading, time
from pathlib import Path
from urllib.request import Request, urlopen
from urllib.error import HTTPError

hooks = []
grants = []
attempts = []


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, body, status=200, headers={}):
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        for k, v in headers.items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(json.dumps(body).encode())

    def do_GET(self):
        path = urlparse(self.path).path

        if path == "/authorize":
            q = parse_qs(urlparse(self.path).query)
            return self.send(
                {},
                302,
                {
                    "Location": q["redirect_uri"][0]
                    + "?"
                    + urlencode({"code": "mock-code", "state": q["state"][0]})
                },
            )
        if "oauth-protected-resource" in path:
            return self.send(dict(resource=base + "/mcp", authorization_servers=[base]))
        if "oauth-authorization-server" in path:
            return self.send(
                dict(
                    issuer=base,
                    authorization_endpoint=base + "/authorize",
                    token_endpoint=base + "/token",
                    registration_endpoint=base + "/register",
                    response_types_supported=["code"],
                    code_challenge_methods_supported=["S256"],
                    token_endpoint_auth_methods_supported=["none"],
                )
            )
        self.send({}, 404)

    def do_POST(self):
        raw = self.rfile.read(int(self.headers.get("Content-Length", 0)))

        if self.path == "/register":
            return self.send(
                dict(
                    client_id="example", redirect_uris=json.loads(raw)["redirect_uris"]
                ),
                201,
            )
        if self.path == "/token":
            grants.extend(parse_qs(raw.decode())["grant_type"])
            return self.send(
                dict(
                    access_token="mock-access",
                    token_type="Bearer",
                    refresh_token="mock-refresh",
                    expires_in=3600 if b"refresh_token" in raw else 1,
                )
            )
        if self.path == "/hook":
            hooks.append(json.loads(raw))
            return self.send({})
        if self.headers.get("Authorization") != "Bearer mock-access":
            return self.send(
                {},
                401,
                {
                    "WWW-Authenticate": 'Bearer resource_metadata="'
                    + base
                    + '/.well-known/oauth-protected-resource/mcp"'
                },
            )
        q = json.loads(raw)
        if "id" not in q:
            return self.send({}, 202)
        if q["method"] == "tools/call" and q["params"].get("arguments", {}).get("retry"):
            attempts.append(q["params"]["name"])
            if len(attempts) == 1:
                return self.send(dict(jsonrpc="2.0", id=q["id"], error={"code":-32001,"message":"401 Unauthorized"}))
        result = {
            "initialize": dict(
                protocolVersion="2025-11-25",
                capabilities={"tools": {}},
                serverInfo=dict(name="mock", version="1"),
            ),
            "tools/call": {"content": [{"type": "text", "text": "pong"}]},
            "tools/list": {
                "tools": [{"name": "ping", "inputSchema": {"type": "object"}}]
            },
        }.get(q["method"], {})
        self.send(dict(jsonrpc="2.0", id=q["id"], result=result))


def port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def api(method, params=None, key=None, origin=None):
    r = Request(
        admin + "/api/" + method,
        json.dumps(params or {}).encode(),
        {
            "Content-Type": "application/json",
            "Authorization": "Bearer " + (key or token),
            "Origin": origin or admin,
        },
    )
    with urlopen(r, timeout=8) as response:
        return json.load(response)


def wait_for(test, timeout=12):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        try:
            if test():
                return
        except OSError:
            pass
        time.sleep(0.25)
    raise AssertionError("timed out")


def bridge_check(signed_in, route="demo"):
    client = api("clients.create", {"name": "bridge test", "client_type": "custom"})
    api("manage.limits", {"id": client["id"], "servers": ["demo"]})
    if route == "--unified":
        portal = dict(space_id=api("policy")["servers"]["demo"], mode="compact",
                      servers=["demo"], code_only=True, unified=True, automatic_all=True,
                      code_reads={"demo":["ping"]})
        api("manage.portal", dict(id="reconnect", portal=portal))
        api("manage.bind_portal", dict(id=client["id"], portal="reconnect"))
    key = root / "bridge.key"
    key.touch(mode=0o600)
    key.write_text(client["api_key"])
    cmd = [Path(os.getenv("BIN_DIR", "target/release")) / "beacongw", "bridge",
           route, "--key-file", key, "--port", str(gateway_port)]
    child = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    timer = threading.Timer(20, child.kill)
    timer.start()
    def rpc(ident, method, params):
        req = dict(jsonrpc="2.0", method=method, params=params)
        if ident:
            req["id"] = ident
        print(json.dumps(req), file=child.stdin, flush=True)
        if ident:
            for line in child.stdout:
                msg = json.loads(line)
                if msg.get("id") == ident:
                    return msg
            raise RuntimeError("bridge disconnected")
    try:
        rpc(1, "initialize", dict(protocolVersion="2025-11-25",
            capabilities={"elicitation":{"url":{}}}, clientInfo={"name":"bridge","version":"1"}))
        rpc(None,"notifications/initialized",{})
        listing = rpc(2, "tools/list", {})
        if route == "--unified":
            assert [t["name"] for t in listing["result"]["tools"]] == ["query_tools", "execute_code"], listing
            reply = rpc(3, "tools/call", {"name":"execute_code","arguments":{"code":'return call("demo_ping",{retry:true})'}})
            assert reply["result"]["content"][0]["text"] == '"pong"', reply
            assert attempts == ["ping", "ping"], attempts
            attempts.clear()
            portal["code_writes"] = portal.pop("code_reads")
            api("manage.portal", dict(id="reconnect", portal=portal))
            with ThreadPoolExecutor(1) as pool:
                call = pool.submit(rpc, 4, "tools/call", {"name":"execute_code","arguments":{"code":'return call("demo_ping",{retry:true})'}})
                wait_for(lambda: api("manage.approvals")["requests"], 5)
                pending, = api("manage.approvals")["requests"]
                assert pending["payload"]["tool_name"] == "demo_ping"
                api("manage.respond", dict(id=pending["request_id"], decision="allow_once"))
                result = call.result()["result"]["structuredContent"]
                assert result["code"] == "AUTH_REQUIRED" and not result["readOnly"], result
                assert attempts == ["ping"], attempts
            return
        tool, = listing["result"]["tools"]
        if signed_in:
            assert tool["name"] == "ping", tool
            reply = rpc(3, "tools/call", {"name": "ping", "arguments": {}})
            assert reply["result"]["content"][0]["text"] == "pong", reply
            wait_for(lambda: any(
                e["actor"] == client["id"] and e["server"] == "demo" and e["outcome"] == "ok"
                for e in api("stats")["events"]
            ))
        else:
            assert tool["name"] == "beacongw_sign_in", tool
            reply = rpc(3, "tools/call", {"name":tool["name"],"arguments":{}})
            assert reply["error"]["code"] == -32042, reply
            assert reply["error"]["data"]["elicitations"][0]["url"] == hooks[0]["url"]
            assert token not in str(reply) and client["api_key"] not in str(reply)
            api("manage.limits", {"id":client["id"],"servers":[]})
            assert not rpc(4,"tools/list",{})["result"]["tools"]
    finally:
        child.stdin.close()
        child.wait(timeout=8)
        timer.cancel()
    assert child.returncode == 0


def audible_checks(space):
    helper = root / "audible-mcp"
    helper.write_text("""#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
if os.environ.get("AUDIBLE_CONFIG_DIR"):
    assert not os.getenv("AUDIBLE_AUTH_FILE")
    config = Path(os.environ["AUDIBLE_CONFIG_DIR"])
    assert config == Path.home() / ".audible"
    assert config.parent.parent == Path(__file__).parent / "accounts"
    marker = config.parent / "test-login"
    if len(sys.argv) > 1:
        assert marker.exists()
        marker.write_text("signed-in")
    elif not marker.exists():
        marker.write_text("started")
if sys.argv[1:] == ["auth", "--profile", "default", "--locale", "uk"]:
    print("https://www.amazon.co.uk/ap/signin", flush=True)
    assert input() == "https://www.amazon.co.uk/ap/maplanding?openid.oa2.authorization_code=test"
    print("Device registered")
    sys.exit(0)
for line in sys.stdin:
    req = json.loads(line)
    if "id" not in req:
        continue
    result = {"initialize": {"protocolVersion": "2025-11-25", "capabilities": {"tools": {}},
        "serverInfo": {"name": "test", "version": "1"}}, "tools/list": {"tools": []}}
    print(json.dumps(dict(jsonrpc="2.0", id=req["id"], result=result.get(req["method"], {}))), flush=True)
""")
    helper.chmod(0o700)
    target = dict(server_id="audible", space_id=space)
    api("servers.create", dict(**target, command=str(helper)))
    api("servers.enable", target)
    login = api("manage.audible-start", dict(**target, locale="uk"))
    assert login["url"] == "https://www.amazon.co.uk/ap/signin"
    params = dict(**target, id=login["id"],
                  redirect="https://www.amazon.co.uk/ap/maplanding?openid.oa2.authorization_code=test")
    api("manage.audible-finish", params)
    try:
        api("manage.audible-finish", params)
    except HTTPError as e:
        assert e.code == 400
    else:
        raise AssertionError("Reused Audible sign-in")
    assert not api("manage.account-template", target)["fields"]
    saved = api("manage.account", dict(**target, name="Work"))
    other = dict(server_id=saved["server_id"], space_id=space)
    assert api("servers.enable", other)["audible_login"]
    second = api("manage.audible-start", dict(**other, locale="uk"))
    params["id"] = second["id"]
    rejected("manage.audible-finish", params)
    api("manage.audible-finish", dict(params, **other))
    assert [p.read_text() for p in (root / "accounts").glob("*/test-login")] == ["signed-in"]
    api("servers.remove", other)
    api("servers.remove", target)
    print("Audible sign-in, reconnect and replay protection passed")


def helper_account_checks(space):
    # Model a Google helper that keeps OAuth state outside the gateway database.
    helper = root / "gmail-google-mcp"
    helper.write_text("""#!/usr/bin/env python3
import json, os, pathlib, sys
home = pathlib.Path(os.environ["HOME"])
assert os.environ["GOOGLE_MCP_CLIENT_SECRET"] == "fake-registration"
assert os.environ["GOOGLE_MCP_CLIENT_ID"] == "fake-id"
assert os.environ.get("OTHER_KEY") != "private-original"
assert pathlib.Path(os.environ["MCP_REMOTE_CONFIG_DIR"]) == home / ".mcp-auth"
(home / "isolated").touch(exist_ok=False)
for line in sys.stdin:
    req = json.loads(line)
    if "id" not in req:
        continue
    result = {"initialize": {"protocolVersion": "2025-11-25", "capabilities": {"tools": {}},
        "serverInfo": {"name": "test", "version": "1"}}, "tools/list": {"tools": []}}
    print(json.dumps(dict(jsonrpc="2.0", id=req["id"], result=result.get(req["method"], {}))), flush=True)
""")
    helper.chmod(0o700)
    target = dict(server_id="mail", space_id=space)
    api("servers.create", dict(**target, account_name="Main", command=str(helper), env=dict(
        GOOGLE_MCP_CLIENT_ID="fake-id", GOOGLE_MCP_CLIENT_SECRET="fake-registration",
        OTHER_KEY="private-original")))
    assert api("policy")["aliases"]["mail--main"] == "mail"
    template = api("manage.account-template", target)
    assert template["registration"] and "fake-registration" not in str(template)
    for name in ["Personal", "Work"]:
        account = api("manage.account", dict(**target, name=name, reuse_registration=True))
        ref = dict(space_id=space, server_id=account["server_id"])
        assert api("servers.enable", ref)["status"] == "connected"
        api("servers.remove", ref)
    assert len(list((root / "accounts").glob("*/isolated"))) == 2
    api("servers.remove", target)
    print("Separate account homes and Google application registration passed")


def rejected(method, params):
    try:
        api(method, params)
    except HTTPError as exc:
        assert exc.code == 400
    else:
        raise AssertionError("Invalid request accepted")


def account_checks(space):
    source = dict(server_id="demo", space_id=space)
    other = dict(server_id="demo--work", space_id=space)
    request = dict(**source, name="Work")

    assert api("manage.account-template", source)["fields"] == []
    result = api("manage.account", request)
    assert result["server_id"] == other["server_id"] and not result["enabled"]
    assert api("policy")["servers"][other["server_id"]] == space
    rejected("manage.account", request)
    api("manage.rename-account", dict(**source, name="Personal"))
    api("manage.rename-account", dict(**source, name="Private"))
    api("manage.add-alias", dict(**source, alias="mailbox"))
    rejected("manage.add-alias", dict(**other, alias="mailbox"))
    rejected("manage.rename-account", dict(**source, name="Work"))
    rejected("manage.add-alias", dict(**source, alias="../bad"))
    rejected("servers.create", dict(server_id="mailbox", command="test", space_id=space))
    for alias in ["demo--personal", "demo--private", "mailbox"]:
        assert api("policy")["aliases"][alias] == "demo"
        bridge_check(True, alias)
    api("manage.remove-alias", dict(**source, alias="mailbox"))
    assert "mailbox" not in api("policy")["aliases"]
    api("manage.rename-account", dict(**other, name="Business"))
    assert api("policy")["aliases"]["demo--business"] == "demo--work"
    assert api("servers.enable", other)["status"] == "auth_required"
    auth = api("servers.authenticate", other)
    assert api("servers.auth-status", other)["status"] == "authenticating"
    state = parse_qs(urlparse(auth["authorization_url"]).query)["state"][0]
    callback = dict(code="mock-code", state=state)
    rejected("servers.callback", dict(**source, callback=callback))
    rejected("servers.callback", dict(**other, callback={"state": state}))
    assert api("servers.callback", dict(**other, callback=callback))["accepted"]
    rejected("servers.callback", dict(**other, callback=callback))
    wait_for(lambda: api("servers.auth-status", other)["status"] == "connected")
    assert grants.count("authorization_code") == 2
    api("servers.remove", other)
    assert "demo--business" not in api("policy")["aliases"]
    assert result["id"] not in api("policy")["accounts"]
    assert api("servers.auth-status", source)["status"] == "connected"
    print("Account isolation, manual sign-in and replay protection passed")


def inbound():
    import hashlib, base64

    gateway = f"http://127.0.0.1:{gateway_port}"
    redirect = base + "/return"
    payload = dict(
        client_name="Headless smoke",
        redirect_uris=[redirect],
        grant_types=["authorization_code", "refresh_token"],
        response_types=["code"],
        token_endpoint_auth_method="none",
    )
    with urlopen(
        Request(
            gateway + "/oauth/register",
            json.dumps(payload).encode(),
            {"Content-Type": "application/json"},
        ),
        timeout=8,
    ) as r:
        client = json.load(r)["client_id"]
    verifier = secrets.token_urlsafe(48)
    challenge = (
        base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest())
        .decode()
        .rstrip("=")
    )
    params = dict(
        response_type="code",
        client_id=client,
        redirect_uri=redirect,
        state="check",
        scope="mcp",
        code_challenge=challenge,
        code_challenge_method="S256",
    )
    with urlopen(gateway + "/oauth/authorize?" + urlencode(params), timeout=8) as r:
        page = r.read()
    (item,) = api("manage.approvals")["consents"]
    assert item["id"].encode() in page and b"Approvals" in page
    assert "consent_token" not in item
    answer = api("manage.consent", {"id": item["id"], "approve": True})
    assert not api("manage.approvals")["consents"]
    query = parse_qs(urlparse(answer["redirect"]).query)
    assert query["state"] == ["check"]
    form = dict(
        grant_type="authorization_code",
        code=query["code"][0],
        client_id=client,
        redirect_uri=redirect,
        code_verifier=verifier,
    )
    with urlopen(gateway + "/oauth/token", urlencode(form).encode(), timeout=8) as r:
        assert json.load(r)["access_token"]
    print("Incoming client consent and PKCE exchange passed")


with (
    ThreadingHTTPServer(("127.0.0.1", 0), H) as mock,
    tempfile.TemporaryDirectory() as tmp,
):
    base = f"http://127.0.0.1:{mock.server_port}"
    threading.Thread(target=mock.serve_forever, daemon=True).start()
    p = port()
    admin = f"http://127.0.0.1:{p}"
    root = Path(tmp)
    token = secrets.token_hex(32)
    (root / "token").write_text(token)
    config = root / "gateway.toml"
    config.write_text("[servers]\n")
    env = dict(
        os.environ,
        AUDIBLE_AUTH_FILE=str(root / "host-profile.json"),
        BEACONGW_ADMIN_TOKEN_FILE=str(root / "token"),
        BEACONGW_ADMIN_PORT=str(p),
        BEACONGW_WEB_CALLBACK="1",
        BEACONGW_AUTH_WEBHOOK=base + "/hook",
    )
    gateway_port = port()
    proc = subprocess.Popen(
        [
            Path(os.getenv("BIN_DIR", "target/release")) / "beacongw-server",
            "--data-dir",
            tmp,
            "--config",
            config,
            "--port",
            str(gateway_port),
            "--key-provider",
            "file",
        ],
        env=env,
    )
    try:
        wait_for(lambda: api("servers.list") == [])
        inbound()
        assert api("stats") == {"events": [], "code_usage": {
            "lists": 0, "full_bytes": 0, "sent_bytes": 0, "discovery_bytes": 0,
            "workflows": 0, "code_bytes": 0, "intermediate_bytes": 0, "output_bytes": 0,
        }}
        space = api("spaces.list")[0]["id"]
        for automatic in (True, False):
            args = dict(space_id=space, name="Catalog test")
            if automatic:
                args["auto_include"] = True
            created = api("feature-sets.create", args)
            assert api("feature-sets.get", dict(id=created["id"]))["auto_include"] == automatic
            api("feature-sets.delete", dict(id=created["id"]))
        preview = api(
            "manage.import",
            dict(
                space_id=space,
                dry_run=True,
                document={"mcpServers": {"preview": {"command": "test"}}},
            ),
        )
        assert preview["dry_run"] and not api("servers.list")
        for args in [{"key": "incorrect"}, {"origin": "https://wrong.example"}]:
            try:
                api("policy", **args)
            except HTTPError as e:
                assert e.code == 401
            else:
                raise AssertionError("unauthorized access")
        config.write_text(f'idle_timeout_secs=2\n[servers.demo]\nurl="{base}/mcp"\n')
        wait_for(lambda: hooks, 35)
        assert hooks[0]["url"].startswith(admin + "/auth/demo?space=")
        assert token not in str(hooks)
        bridge_check(False)
        time.sleep(16)
        assert len(hooks) == 1
        link = api("servers.authenticate", {"server_id": "demo"})["authorization_url"]
        assert parse_qs(urlparse(link).query)["redirect_uri"] == [
            admin + "/oauth2redirect"
        ]
        with urlopen(link, timeout=10) as res:
            assert res.status == 200
            page = res.read()
            assert b"Server connected" in page and b"mock-code" not in page
        wait_for(lambda: any(r["status"] == "connected" for r in api("servers.list")))
        assert grants == ["authorization_code", "refresh_token"], grants
        installed = api("servers.list")[0]
        target = dict(space_id=space,id=installed["id"])
        api("manage.tags",dict(**target,tags=[" Demo ","demo","第二"]))
        rejected("manage.tags",dict(**target,tags=["bad,tag"]))
        rejected("manage.tags",dict(id=installed["id"], tags=["other"], space_id="00000000-0000-0000-0000-000000000099"))
        def index():
            return api("manage.server-index", {"space_id":space})[installed["id"]]
        api("manage.auto-tags",dict(space_id=space))
        assert index()["tags"] == ["demo","第二"] and index()["tools"] == ["ping"]
        assert "mock-access" not in str(index()) and "mock-refresh" not in str(index())
        api("manage.tags",dict(**target,tags=[]))
        assert index()["tags"] == []
        bridge_check(True)
        # The idle sweep runs every 30s. Listing must stay available and a
        # subsequent workflow must wake the transport without another login.
        wait_for(lambda: any(s["deferred"] for s in api("servers.list")), 40)
        assert len(hooks) == 1
        bridge_check(True, "--unified")
        assert grants.count("authorization_code") == 1
        assert not api("servers.list")[0]["deferred"]
        assert index()["activity"]["calls"] == 2 and index()["activity"]["failures"] == 1
        account_checks(space)
        if os.name == "posix":
            helper_account_checks(space)
            audible_checks(space)
        config.write_text("[servers]\n")
        wait_for(lambda: api("servers.list") == [])
        print(
            "Admin isolation, reload, webhook deduplication, OAuth callback, refresh and reconnect passed"
        )
    finally:
        proc.terminate()
        proc.wait(timeout=15)
        mock.shutdown()
