"""Run with uv run --with tiktoken scripts/code-mode-tokens.py."""
import json
import tiktoken

encoding = tiktoken.get_encoding("o200k_base")
def tokens(value):
    return len(encoding.encode(json.dumps(value, separators=(",", ":"))))

# Same synthetic input as the Rust workflow test. Count JSON payloads only.
rows = [{"id": i, "price": 100-i, "title": "Example product"} for i in range(100)]
direct = [{"name": "a_find"}, rows, {"name": "b_find"}, rows, {"name":"a_get","args":{"id":99}}, 99]
workflow = [{"name":"execute_code", "arguments":{"code": """
const rows = batch([{name:"a_find"},{name:"b_find"}]).flat();
const best = rows.sort((a,b)=>a.price-b.price)[0];
return call("a_get", {id:best.id});
"""}}, 99]
print("Synthetic JSON tokens (o200k_base), including arguments and results")
print("Direct", sum(map(tokens, direct)), "Code Mode", sum(map(tokens, workflow)))
