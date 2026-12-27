"""Check every published schema via the native bridge, without executing tools."""

import argparse
from collections import Counter
import json
from pathlib import Path
import subprocess
import threading

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--key-file", type=Path, required=True)
parser.add_argument("--binary", default="beacongw")
parser.add_argument("--port", type=int, default=45818)
parser.add_argument("--tokens", action="store_true", help="measure JSON with tiktoken")
args = parser.parse_args()
if args.tokens:
    import tiktoken

    encoder = tiktoken.get_encoding("o200k_base")

child = subprocess.Popen(
    [
        args.binary,
        "bridge",
        "--unified",
        "--key-file",
        str(args.key_file),
        "--port",
        str(args.port),
    ],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    text=True,
)
timer = threading.Timer(600, child.kill)
timer.start()
counter = 0


def rpc(method, params):
    global counter
    counter += 1
    req = dict(jsonrpc="2.0", method=method, params=params)
    if not method.startswith("notifications/"):
        req["id"] = counter
    print(json.dumps(req), file=child.stdin, flush=True)
    if "id" in req:
        for line in child.stdout:
            reply = json.loads(line)
            if reply.get("id") == counter:
                if "error" in reply:
                    raise RuntimeError(f"{method} failed ({reply['error']['code']})")
                return reply["result"]
        raise RuntimeError("bridge closed")


def query(**arguments):
    result = rpc("tools/call", dict(name="query_tools", arguments=arguments))
    if result.get("isError"):
        raise RuntimeError("discovery failed")
    return json.loads(result["content"][0]["text"])


def size(obj):
    return len(
        encoder.encode(
            json.dumps(obj, ensure_ascii=False, separators=(",", ":")),
            disallowed_special=(),
        )
    )


try:
    rpc(
        "initialize",
        dict(
            protocolVersion="2025-11-25",
            capabilities={},
            clientInfo=dict(name="catalog-audit", version="1"),
        ),
    )
    rpc("notifications/initialized", {})
    tools = rpc("tools/list", {})["tools"]
    assert {"query_tools", "execute_code"} <= {t["name"] for t in tools}
    matches = []
    while True:
        page = query(query="", offset=len(matches))
        matches.extend(page["matches"])
        if len(matches) >= page["total"]:
            break
        assert page["matches"], "pagination stopped early"
    assert len(matches) == len({m["name"] for m in matches}) == page["total"]
    modes = Counter()
    servers = Counter()
    problems = []
    detail_tokens = 0
    for m in matches:
        try:
            detail = query(query=m["name"], exact=True)
            assert detail["name"] == m["name"] and isinstance(
                detail["inputSchema"], dict
            )
            mode = detail["codeMode"]
            hints = detail.get("annotations") or {}
            if mode == "read" and (
                hints.get("destructiveHint") or hints.get("readOnlyHint") is False
            ):
                problems.append(m["name"])
            modes[mode] += 1
            servers[m["server"]] += 1
            if args.tokens:
                detail_tokens += size(detail)
        except (AssertionError, KeyError, RuntimeError):
            problems.append(m["name"])
    print(
        json.dumps(dict(servers=servers, access=modes, issues=problems), sort_keys=True)
    )
    if args.tokens:
        print(
            "o200k_base tokens, advertised tools",
            size(tools),
            "all exact discovery results",
            detail_tokens,
        )
    if problems:
        raise SystemExit(1)
finally:
    timer.cancel()
    child.stdin.close()
    child.wait(timeout=10)
