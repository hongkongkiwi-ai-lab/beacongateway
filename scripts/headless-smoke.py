"""Exercise a real daemon against two disposable stdio MCP servers (Python 3)."""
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
    return json.loads(subprocess.check_output([bin_dir / "mcpmux-cli", "--data-dir", data,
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
    key = cli("clients", "create", "smoke")["api_key"]
    init = {"protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "smoke", "version": "1"}}
    sessions = {}
    for name in ["alpha", "beta"]:
        path = f"/servers/{name}/mcp"
        assert request(path, "initialize", init)[1] == 401
        sid, reply = request(path, "initialize", init, key)
        assert sid, reply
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
    print("Scoped listing, invocation, auth and cross-server rejection passed")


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
        config.write_text("".join(
            f'[servers.{n}]\ncommand={json.dumps(sys.executable)}\nargs={json.dumps([str(Path(__file__).resolve()), n])}\n'
            for n in ("alpha", "beta")))
        proc = subprocess.Popen([bin_dir / "mcpmuxd", "--config", config, "--data-dir", data,
                                 "--key-provider", "file", "--port", str(port)])
        try:
            time.sleep(1)
            check()
        finally:
            proc.terminate()
            proc.wait(timeout=15)
