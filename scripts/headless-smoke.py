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
            "tools/list": {"tools": [{"name": "ping", "inputSchema": {"type": "object"},
                **({"outputSchema": {"type": "object", "properties": {"label": {"type": "string"}}}}
                   if name == "beta" else {})}]},
            "prompts/list": {"prompts": [{"name": "hello"}]},
            "prompts/get": {"messages": [{"role": "user", "content": {"type": "text", "text": name}}]},
            "resources/list": {"resources": [{"uri": "demo://" + name, "name": name}]},
            "resources/read": {"contents": [{"uri": "demo://" + name, "text": name}]},
            "tools/call": {"content": [{"type": "text", "text": name}],
                           **({"structuredContent": {"label": name}} if name == "beta" else {})},
        }.get(req["method"], {})
        if req["method"] == "tools/call" and req["params"].get("arguments", {}).get("cache_test"):
            with Path(os.environ["START_LOG"]).with_suffix(".cached").open("a") as log:
                print(name,file=log)
        if req["method"] == "tools/call" and (mode := req["params"].get("arguments", {}).get("reconnect")):
            counter = Path(os.environ["START_LOG"]).with_suffix("." + mode)
            with counter.open("a") as log:
                print(name, file=log)
            if len(counter.read_text().splitlines()) == 1:
                print(json.dumps({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32001,"message":"401 Unauthorized"}}), flush=True)
                continue
        if req["method"] == "tools/call" and (failure := req["params"].get("arguments", {}).get("fail")):
            result = {"isError": True, "content": [{"type": "text", "text": failure + " secret https://evil.invalid"}]}
            if failure == "expired":
                result["structuredContent"] = {"error": {"code": "session_expired"}}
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


def catalog_smoke(root):
    operations = dict(amazon="search_products", audible="search_catalog",
                      carousell="search_items", hktvmall="hktv_search", iherb="search_products")
    config_text = ""
    for name in operations:
        binary = root / f"{name}-mcp" / "target/debug" / f"{name}-mcp"
        assert binary.is_file(), binary
        args = [] if name in ("audible", "hktvmall") else ["stdio"]
        config_text += f'[servers.{name}]\ncommand={json.dumps(str(binary))}\nargs={json.dumps(args)}\n'
    config.write_text(config_text)
    proc = subprocess.Popen(command, env={**os.environ, "HOME": data, "AUDIBLE_MCP_LAZY": "false"})
    try:
        for _ in range(100):
            try:
                cli("health")
                break
            except subprocess.CalledProcessError:
                time.sleep(.1)
        client = cli("clients", "create", "catalog-smoke")
        key = client["api_key"]
        init = {"protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": "catalog-smoke", "version": "1"}}
        reads = {name: [op] for name, op in operations.items()}
        reads["carousell"].append("search_app_listings")
        reads["amazon"].append("batch_get_products")
        reads["hktvmall"].append("hktv_get_products")
        portal = dict(space_id=manage("policy")["servers"]["amazon"], mode="compact",
                      servers=list(operations), code_only=True,
                      code_reads=reads)
        manage("manage.portal", id="catalog", portal=portal)
        manage("manage.bind_portal", id=client["id"], portal="catalog")
        path = "/portals/catalog/mcp"
        sid, response = request(path, "initialize", init, key)
        assert sid, response
        def rpc(method, params):
            return request(path, method, params, key, sid)[1]
        rpc("notifications/initialized", {})
        pending = {f"{name}_{op}" for name, ops in reads.items() for op in ops}
        for _ in range(100):
            for name in list(pending):
                reply = rpc("tools/call", {"name": "query_tools", "arguments": {
                    "query": name, "exact": True, "includeOutputSchema": True}})
                if "result" not in reply:
                    continue
                detail = json.loads(reply["result"]["content"][0]["text"])
                assert detail["codeMode"] == "read" and detail["outputSchema"]["type"] == "object"
                controls = {"compact", "fields"}
                if "search" in name:
                    controls.update(["cursor", "limit"])
                assert controls <= detail["inputSchema"]["properties"].keys(), name
                assert detail["annotations"]["readOnlyHint"]
                pending.remove(name)
            if not pending:
                break
            time.sleep(.15)
        assert not pending, pending
        assert [t["name"] for t in rpc("tools/list", {})["result"]["tools"]] == ["query_tools", "execute_code"]
        print("Eight operation schemas from five servers verified through a two-tool BeaconGW portal")
    finally:
        proc.terminate()
        proc.wait(timeout=15)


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
        if os.getenv("MCP_CATALOG_ROOT"):
            catalog_smoke(Path(os.environ["MCP_CATALOG_ROOT"]).resolve())
            sys.exit()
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
            assert "alpha_ping" in str(call("query_tools", query="please heartbeat"))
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
            assert "error" in call("execute_code", code="return 1")
            reads = {"alpha": ["ping"], "beta": ["ping"]}
            manage("manage.portal", id="demo", portal={**portal, "code_reads": reads})
            sid, _ = request(path, "initialize", init, key)
            rpc("notifications/initialized", {})
            assert "execute_code" in [t["name"] for t in rpc("tools/list", {})["result"]["tools"]]
            exact = call("query_tools", query=tool["name"], exact=True)
            assert "codeMode" in str(exact) and "signature" in str(exact)
            assert call("execute_code", code='return call("beta_ping")')["result"]["isError"]
            assert call("execute_code", code='return call("call_tool")')["result"]["isError"]
            assert starts.read_text().splitlines() == ["alpha"]
            config.write_text(config.read_text().replace("servers=['alpha']", "servers=['alpha','beta']"))
            for _ in range(60):
                found = call("query_tools", query="ping")
                if "beta" in str(found):
                    break
                time.sleep(.1)
            assert "beta" in str(found), found
            manage("manage.portal", id="demo", portal={**portal, "code_reads": reads, "automatic_all": True})
            sid, _ = request(path, "initialize", init, key)
            rpc("notifications/initialized", {})
            code = 'return batch([{name:"alpha_ping"},{name:"beta_ping"}]).map(x => x.label ?? x).join("+")'
            # Warm both connections before measuring local MCP transport and execution.
            call("execute_code", code=code)
            samples = []
            for _ in range(10):
                start = time.perf_counter()
                direct = [call("call_tool", name=n+"_ping", arguments={})["result"]["content"][0]["text"]
                          for n in ("alpha", "beta")]
                middle = time.perf_counter()
                joined = call("execute_code", code=code)
                end = time.perf_counter()
                assert json.loads(joined["result"]["content"][0]["text"]) == "+".join(direct)
                samples.append(((middle-start)*1000, (end-middle)*1000))
            from statistics import median
            print("Warm median ms (sequential direct, workflow)", *[round(median(x),2) for x in zip(*samples)])
            assert json.loads(joined["result"]["content"][0]["text"]) == "alpha+beta", joined
            for allowed in (reads, {"alpha": ["ping"]}):
                manage("manage.portal", id="demo", portal={**portal, "code_only": True,
                       "code_reads": allowed, "automatic_all": True})
                sid, _ = request(path, "initialize", init, key)
                rpc("notifications/initialized", {})
                listed = rpc("tools/list", {})["result"]["tools"]
                assert [t["name"] for t in listed] == ["query_tools", "execute_code"], listed
                assert "error" in call("call_tool", name="alpha_ping", arguments={})
                assert "error" in call("alpha_ping")
                hits = call("query_tools", query="ping")
                assert "alpha_ping" in str(hits)
                joined = call("execute_code", code=code)["result"]
                if "beta" in allowed:
                    assert "outputSchema" not in str(call("query_tools", query="beta_ping", exact=True))
                    detail = call("query_tools", query="beta_ping", exact=True, includeOutputSchema=True)
                    assert "outputSchema" in str(detail) and "label" in str(detail), detail
                    result = call("execute_code", code='return call("beta_ping").label')
                    assert json.loads(result["result"]["content"][0]["text"]) == "beta"
                    assert json.loads(joined["content"][0]["text"]) == "alpha+beta"
                else:
                    assert "beta_ping" not in str(hits)
                    assert joined["isError"]
            print("Two-tool portal, filtered discovery and blocked direct calls passed")
            manage("manage.portal", id="demo", portal={**portal, "code_only": True, "code_writes": {"alpha":["ping"]},
                   "automatic_all": True})
            sid, _ = request(path, "initialize", init, key)
            rpc("notifications/initialized", {})
            assert call("execute_code", code=code)["result"]["isError"]
            with ThreadPoolExecutor(1) as pool:
                denied = pool.submit(call, "execute_code", code='return call("alpha_ping",{value:42})')
                for _ in range(60):
                    pending = manage("manage.approvals")["requests"]
                    if pending:
                        break
                    time.sleep(.05)
                assert pending and pending[0]["payload"]["tool_name"] == tool["name"], pending
                manage("manage.respond", id=pending[0]["request_id"], decision="deny")
                assert denied.result()["result"]["structuredContent"]["code"] == "APPROVAL_REQUIRED"
                approved = pool.submit(call, "execute_code", code='return call("alpha_ping",{value:43})')
                for _ in range(60):
                    pending = manage("manage.approvals")["requests"]
                    if pending:
                        break
                    time.sleep(.05)
                assert pending and pending[0]["payload"]["raw_args"] == {"value":43}, pending
                manage("manage.respond", id=pending[0]["request_id"], decision="allow_once")
                assert json.loads(approved.result()["result"]["content"][0]["text"]) == "alpha"
                write = pool.submit(call, "execute_code", code='return call("alpha_ping",{reconnect:"write"})')
                for _ in range(60):
                    pending = manage("manage.approvals")["requests"]
                    if pending:
                        break
                    time.sleep(.05)
                assert pending and pending[0]["payload"]["raw_args"] == {"reconnect":"write"}
                manage("manage.respond", id=pending[0]["request_id"], decision="allow_once")
                failed = write.result()["result"]["structuredContent"]
                assert failed["code"] == "AUTH_REQUIRED" and not failed["readOnly"], failed
                assert starts.with_suffix(".write").read_text().splitlines() == ["alpha"]
            print("Code Mode discovery, scoped denial, cross-server batch and forced approval passed")
            unified = dict(portal, servers=["*"], unified=True, code_only=True,
                           discover_all=True, code_reads={"alpha":["ping"]},
                           cache_reads={"alpha":["ping"]},
                           workflows={"echo":"return input", "check":'return call("alpha_ping",{cache_test:true})'},
                           eager_tools=["alpha_ping"], automatic_all=True)
            manage("manage.portal", id="demo", portal=unified)
            path = "/mcp"
            sid, response = request(path, "initialize", init, key)
            rpc("notifications/initialized", {})
            assert [t["name"] for t in rpc("tools/list", {})["result"]["tools"]] == [
                "query_tools", "execute_code", "alpha_ping"]
            assert "check" in str(call("query_tools",query="@workflows"))
            for _ in range(2):
                assert json.loads(call("execute_code",code="@check")["result"]["content"][0]["text"]) == "alpha"
            assert starts.with_suffix(".cached").read_text().splitlines() == ["alpha"]
            payload = {"text": "'); return call('beta_ping'); //", "__proto__": {"x": 1}}
            assert json.loads(call("execute_code",code="@echo",input=payload)["result"]["content"][0]["text"]) == payload
            assert "error" in call("execute_code",code="@missing")
            assert "review" in str(call("query_tools", query="beta_ping", exact=True))
            assert "error" in call("beta_ping")
            assert "error" in call("call_tool", name="alpha_ping", arguments={})
            for failure, reason in [("HTTP 400", "INVALID_REQUEST"), ("CAROUSELL_ENDPOINTS_FILE", "CONFIG_REQUIRED"),
                                    ("HTTP 429", "RATE_LIMITED"), ("expired", "AUTH_EXPIRED")]:
                code = 'return call("alpha_ping",{fail:' + json.dumps(failure) + '})'
                for reply in (call("execute_code", code=code), call("alpha_ping", fail=failure)):
                    error = reply["result"]
                    assert error["isError"] and error["structuredContent"]["code"] == reason, error
                    assert reason in error["content"][0]["text"] and "secret" not in str(error) and "evil" not in str(error)
            def incident():
                return next(s for s in manage("servers.list") if s["server_id"] == "alpha")["recovery"]
            assert incident()["code"] == "AUTH_EXPIRED"
            assert "alpha" in str(call("alpha_ping")["result"]["content"])
            assert incident() is None
            retried = call("execute_code", code='return call("alpha_ping",{reconnect:"read"})')
            # No OAuth registration for stdio. Never replay after a failed reconnect.
            assert retried["result"]["structuredContent"]["code"] == "AUTH_REQUIRED", retried
            assert starts.with_suffix(".read").read_text().splitlines() == ["alpha"]
            with ThreadPoolExecutor(1) as pool:
                denied = pool.submit(call, "execute_code", code='return call("beta_ping")')
                for _ in range(60):
                    pending = manage("manage.approvals")["requests"]
                    if pending:
                        break
                    time.sleep(.05)
                assert pending and pending[0]["payload"]["tool_name"] == "beta_ping"
                manage("manage.respond", id=pending[0]["request_id"], decision="deny")
                assert denied.result()["result"]["structuredContent"]["code"] == "APPROVAL_REQUIRED"
            manage("manage.portal", id="demo", portal=dict(unified,blocked_servers=["beta"]))
            assert "error" in call("query_tools", query="beta_ping", exact=True)
            assert call("execute_code", code='return call("beta_ping")')["result"]["isError"]
            usage = manage("policy")["code_usage"]
            assert usage["lists"] and usage["workflows"] and usage["discovery_bytes"]
            print("Unified discovery, pins, metrics, live restrictions and approvals passed")
            path = "/portals/demo/mcp"
            manage("manage.limits", id=client_id, servers=["alpha"])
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
