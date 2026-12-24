"""Exercise a real daemon against two disposable stdio MCP servers (Python 3)."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
from urllib.error import HTTPError
from urllib.request import Request, urlopen


def serve(name):
    with Path(os.environ["START_LOG"]).open("a") as log:
        print(name, file=log)
    assert os.environ["FROM_FILE"] == "test-file-secret"
    assert os.environ["FROM_ENV"] == "prefix-test-env-secret"
    for line in sys.stdin:
        req = json.loads(line)
        if "id" not in req:
            continue
        result = {
            "initialize": {"protocolVersion": "2025-11-25", "capabilities": {"tools": {}, "prompts": {}, "resources": {}},
                           "serverInfo": {"name": name, "version": "1"}},
            "tools/list": {"tools": [{"name": "ping", "inputSchema": {"type": "object"}}]},
            "prompts/list": {"prompts": [{"name": "hello"}]},
            "prompts/get": {"messages": [{"role": "user", "content": {"type": "text", "text": name}}]},
            "resources/list": {"resources": [{"uri": "demo://" + name, "name": name}]},
            "resources/read": {"contents": [{"uri": "demo://" + name, "text": name}]},
            "tools/call": {"content": [{"type": "text", "text": name}]},
        }.get(req["method"], {})
        print(json.dumps({"jsonrpc": "2.0", "id": req["id"], "result": result}), flush=True)


def request(path, method, params, token=None, session=None):
    headers = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
    if token:
        headers["Authorization"] = "Bearer " + token
    if session:
        headers.update({"Mcp-Session-Id": session, "MCP-Protocol-Version": "2025-11-25"})
    body = {"jsonrpc": "2.0", "method": method, "params": params}
    if not method.startswith("notifications/"):
        body["id"] = 1
    try:
        with urlopen(Request(base + path, json.dumps(body).encode(), headers), timeout=8) as res:
            sid = res.headers.get("Mcp-Session-Id")
            for line in res:
                if line.startswith(b"data:") and line[5:].strip():
                    return sid, json.loads(line[5:])
                if line.startswith(b"{"):
                    return sid, json.loads(line)
            return sid, {}
    except HTTPError as e:
        return None, e.code


def cli(*args):
    return json.loads(subprocess.check_output([bin_dir / "beacongw", "--data-dir", data,
                                               "--output", "json", *args]))


def check():
    for _ in range(100):
        try:
            cli("health")
            break
        except subprocess.CalledProcessError:
            time.sleep(.1)
    else:
        raise RuntimeError("daemon unavailable")
    client = cli("clients", "create", "smoke")
    key = client["api_key"]
    init = {"protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "smoke", "version": "1"}}
    sessions = {}
    for name in ["alpha", "beta"]:
        path = f"/servers/{name}/mcp"
        assert request(path, "initialize", init)[1] == 401
        sid, reply = request(path, "initialize", init, key)
        assert sid, reply
        assert not reply["result"].get("instructions")
        sessions[name] = sid
        request(path, "notifications/initialized", {}, key, sid)
        for _ in range(150):
            _, reply = request(path, "tools/list", {}, key, sid)
            tools = reply["result"]["tools"]
            if tools:
                break
            time.sleep(.2)
        assert len(tools) == 1, tools
        tool = tools[0]["name"]
        _, answer = request(path, "tools/call", {"name": tool, "arguments": {}}, key, sid)
        assert answer["result"]["content"][0]["text"] == name, answer
        _, reply = request(path, "prompts/list", {}, key, sid)
        prompt, = reply["result"]["prompts"]
        _, answer = request(path, "prompts/get", {"name": prompt["name"]}, key, sid)
        assert answer["result"]["messages"][0]["content"]["text"] == name, answer
        _, reply = request(path, "resources/list", {}, key, sid)
        resource, = reply["result"]["resources"]
        _, answer = request(path, "resources/read", {"uri": resource["uri"]}, key, sid)
        assert answer["result"]["contents"][0]["text"] == name, answer
    path = "/servers/alpha/mcp"
    for method, params in [("prompts/get", {"name": prompt["name"]}),
                           ("resources/read", {"uri": resource["uri"]})]:
        _, denied = request(path, method, params, key, sessions["alpha"])
        assert "error" in denied, denied
    assert request(path, "tools/list", {}, key, sessions["beta"])[1] in (400, 404)
    _, denied = request(path, "tools/call", {"name": tool}, key, sessions["alpha"])
    assert "error" in denied, denied
    config.write_text(config.read_text() + f"\n[clients.{client['id']}]\nservers=['alpha']\n")
    for _ in range(50):
        _, response = request("/servers/beta/mcp", "tools/list", {}, key, sessions["beta"])
        if not response["result"]["tools"]:
            break
        time.sleep(.2)
    assert response["result"]["tools"] == [], response
    _, denied = request("/servers/beta/mcp", "tools/call", {"name": tool}, key, sessions["beta"])
    assert "error" in denied, denied
    for token, count in [(key, 1), (cli("clients", "create", "unlisted")["api_key"], 0)]:
        sid, _ = request("/mcp", "initialize", init, token)
        request("/mcp", "notifications/initialized", {}, token, sid)
        _, response = request("/mcp", "tools/list", {}, token, sid)
        assert len(response["result"]["tools"]) == count, response
    print("Scoped listing, invocation, session isolation and live client limits passed")
    return key, init, client["id"]


if __name__ == "__main__":
    if len(sys.argv) > 1:
        serve(sys.argv[1])
        sys.exit()
    bin_dir = Path(os.environ.get("BIN_DIR", "target/release"))
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    base = f"http://127.0.0.1:{port}"
    with tempfile.TemporaryDirectory() as data:
        config = Path(data) / "gateway.toml"
        secret = Path(data) / "demo-token"
        secret.write_text("test-file-secret\n")
        os.environ["SMOKE_INPUT"] = "test-env-secret"
        config.write_text("".join(
            f'[servers.{n}]\ncommand={json.dumps(sys.executable)}\nargs={json.dumps([str(Path(__file__).resolve()), n])}\n'
            f'env={{ FROM_FILE="${{file:{secret}}}", FROM_ENV="prefix-${{SMOKE_INPUT}}" }}\n'
            for n in ("alpha", "beta")))
        starts = Path(data) / "starts"
        os.environ["START_LOG"] = str(starts)
        config.write_text("lazy_start=true\n" + config.read_text())
        command = [bin_dir / "beacongw-server", "--config", config, "--data-dir", data,
                                 "--key-provider", "file", "--port", str(port)]
        with socket.socket() as admin:
            admin.bind(("127.0.0.1", 0))
            admin_port = admin.getsockname()[1]
        origin = f"http://127.0.0.1:{admin_port}"
        admin_key = Path(data) / "admin"
        admin_key.write_text("smoke" * 10)
        os.environ.update(BEACONGW_ADMIN_PORT=str(admin_port), BEACONGW_ADMIN_TOKEN_FILE=str(admin_key))
        def manage(method, **params):
            req = Request(origin + "/api/" + method, json.dumps(params).encode(),
                          {"Origin": origin, "Authorization": "Bearer " + admin_key.read_text(),
                           "Content-Type": "application/json"})
            with urlopen(req, timeout=5) as res:
                return json.load(res)
        proc = subprocess.Popen(command)
        try:
            time.sleep(1)
            key, init, client_id = check()
            managed = (Path(data) / "managed-servers.json").read_text()
            assert "test-file-secret" not in managed and "test-env-secret" not in managed
        finally:
            proc.terminate()
            proc.wait(timeout=15)

        starts.write_text("")
        proc = subprocess.Popen(command)
        try:
            time.sleep(1)
            path = "/mcp"
            sid, response = request(path, "initialize", init, key)
            assert sid, response
            assert not response["result"].get("instructions")
            assert all(s["deferred"] for s in cli("servers", "list"))
            request(path, "notifications/initialized", {}, key, sid)
            def rpc(method, params):
                return request(path, method, params, key, sid)[1]
            tool, = rpc("tools/list", {})["result"]["tools"]
            assert rpc("prompts/list", {})["result"]["prompts"]
            assert rpc("resources/list", {})["result"]["resources"]
            assert "error" in rpc("resources/read", {"uri": "demo://beta"})
            assert not starts.read_text()
            portal = dict(space_id=manage("policy")["servers"]["alpha"], mode="compact",
                          servers=["alpha", "beta"], automatic=[tool["name"]])
            manage("manage.portal", id="demo", portal=portal)
            manage("manage.bind_portal", id=client_id, portal="demo")
            assert not rpc("tools/list", {})["result"]["tools"]
            assert "error" in rpc("tools/call", {"name": tool["name"]})
            path = "/portals/demo/mcp"
            sid, response = request(path, "initialize", init, key)
            assert sid, response
            rpc("notifications/initialized", {})
            assert [t["name"] for t in rpc("tools/list", {})["result"]["tools"]] == ["query_tools", "call_tool"]
            def call(op, **args):
                return rpc("tools/call", {"name": op, "arguments": args})
            hits = call("query_tools", query="ping")
            assert "alpha" in str(hits) and "beta" not in str(hits), hits
            assert "inputSchema" in str(call("query_tools", query=tool["name"], exact=True))
            assert "error" in call(tool["name"])
            assert "error" in call("call_tool", **{"name":"beta_ping","arguments":{}})
            assert not starts.read_text()
            for _ in range(2):
                result = call("call_tool", name=tool["name"], arguments={})
                assert result["result"]["content"][0]["text"] == "alpha", result
            assert starts.read_text().splitlines() == ["alpha"]
            manage("manage.portal", id="demo", portal={**portal, "automatic": [], "mode":"minimal"})
            sid, response = request(path, "initialize", init, key)
            rpc("notifications/initialized", {})
            assert len(rpc("tools/list", {})["result"]["tools"]) == 2
            assert not rpc("resources/list", {})["result"]["resources"]
            with ThreadPoolExecutor(1) as pool:
                denied = pool.submit(call, tool["name"])
                for _ in range(50):
                    pending = manage("manage.approvals")["requests"]
                    if pending:
                        break
                    time.sleep(.05)
                assert pending and pending[0]["payload"]["tool_name"] == tool["name"]
                manage("manage.respond", id=pending[0]["request_id"], decision="deny")
                assert "error" in denied.result()
            manage("manage.limits", id=client_id, servers=[])
            assert not rpc("tools/list", {})["result"]["tools"]
            assert "error" in call(tool["name"])
            print("Portal discovery, invocation, approvals and revocation passed")
            print("Warm restart, cached discovery, denied access and single lazy launch passed")
        finally:
            proc.terminate()
            proc.wait(timeout=15)
