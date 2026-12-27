use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

fn main() {
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(request) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(id) = request.get("id") else {
            continue;
        };
        let result = match request["method"].as_str() {
            Some("initialize") => {
                json!({"protocolVersion":request["params"]["protocolVersion"],"capabilities":{"tools":{}},"serverInfo":{"name":"WASI text tools","version":"1.0.0"}})
            }
            Some("tools/list") => {
                json!({"tools":[{"name":"word_count","description":"Count words locally in a WebAssembly sandbox","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}}]})
            }
            Some("tools/call") if request["params"]["name"] == "word_count" => {
                let Some(text) = request["params"]["arguments"]["text"].as_str() else {
                    println!(
                        "{}",
                        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"Missing text"}})
                    );
                    continue;
                };
                json!({"content":[{"type":"text","text":text.split_whitespace().count().to_string()}]})
            }
            Some("ping") => json!({}),
            _ => {
                println!(
                    "{}",
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unknown method"}})
                );
                continue;
            }
        };
        println!("{}", json!({"jsonrpc":"2.0","id":id,"result":result}));
        if io::stdout().flush().is_err() {
            break;
        }
    }
}
