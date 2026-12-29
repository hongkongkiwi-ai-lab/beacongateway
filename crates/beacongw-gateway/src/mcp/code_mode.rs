//! Per-request QuickJS context. Only JSON crosses the boundary. Routing and
//! approvals stay on the async side so dropping the request cancels dispatch.
use futures::future::try_join_all;
use rmcp::model::{CallToolResult, ContentBlock, Tool};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    future::Future,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot, Semaphore};

pub(super) const EXECUTE: &str = "execute_code";
const INPUT: usize = 16 * 1024;
const OUTPUT: usize = 64 * 1024;
const CALLS: usize = 12;
const BATCH: usize = 4;
static SLOTS: Semaphore = Semaphore::const_new(4);
type Result<T> = std::result::Result<T, &'static str>;

pub(super) fn definition() -> Tool {
    let schema = json!({"type":"object","properties":{"code":{"type":"string","maxLength":INPUT},"input":{"type":"object","description":"Parameters for @workflow"}},
        "required":["code"],"additionalProperties":false});
    Tool::new(EXECUTE,
        "Run @workflow with input or a synchronous JavaScript function body. Return JSON. Use query_tools (exact=true for schema) to find codeMode operations. call(name,args) returns data, batch([{name,args}]) runs up to 4 reads in parallel. 12 calls total. Writes require individual approval. No network, files or async JS.",
        Arc::new(schema.as_object().unwrap().clone()))
}

/// A compact TypeScript hint for discovery. The exact JSON Schema remains authoritative.
pub(super) fn signature(name: &Value, schema: &Value) -> String {
    let required = schema["required"].as_array();
    let fields = schema["properties"]
        .as_object()
        .into_iter()
        .flatten()
        .take(64)
        .map(|(key, value)| {
            let optional = if required.is_some_and(|r| r.iter().any(|k| k == key)) {
                ""
            } else {
                "?"
            };
            let ty = match value["type"].as_str() {
                Some("number" | "integer") => "number",
                Some("boolean") => "boolean",
                Some("string") => "string",
                Some("array") => "unknown[]",
                Some("object") => "Record<string, unknown>",
                _ => "unknown",
            };
            format!("{}{optional}: {ty}", json!(key))
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("call(name: {name}, args: {{ {fields} }}): unknown")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Call {
    pub name: String,
    #[serde(default)]
    pub args: serde_json::Map<String, Value>,
}
struct Request {
    calls: Vec<Call>,
    reply: oneshot::Sender<String>,
}

fn evaluate(code: String, tx: mpsc::Sender<Request>, deadline: Instant) -> Result<String> {
    use rquickjs::{Context, Function, Runtime};
    let rt = Runtime::new().map_err(|_| "Runtime unavailable")?;
    rt.set_memory_limit(16 << 20);
    rt.set_max_stack_size(256 << 10);
    let cancel = tx.clone();
    rt.set_interrupt_handler(Some(Box::new(move || {
        cancel.is_closed() || Instant::now() >= deadline
    })));
    let context = Context::full(&rt).map_err(|_| "Context unavailable")?;
    context
        .with(|ctx| -> rquickjs::Result<String> {
            let send = Function::new(
                ctx.clone(),
                move |input: String| -> rquickjs::Result<String> {
                    let fail = || rquickjs::Error::Exception;
                    if input.len() > INPUT || Instant::now() >= deadline {
                        return Err(fail());
                    }
                    let calls = serde_json::from_str(&input).map_err(|_| fail())?;
                    let (reply, rx) = oneshot::channel();
                    tx.blocking_send(Request { calls, reply })
                        .map_err(|_| fail())?;
                    rx.blocking_recv().map_err(|_| fail())
                },
            )?;
            ctx.globals().set("__dispatch", send)?;
            ctx.eval(format!(
                r#"
            (() => {{
                "use strict";
                const batch = calls => JSON.parse(__dispatch(JSON.stringify(calls)));
                const call = (name, args = {{}}) => batch([{{ name, args }}])[0];
                const result = (() => {{
                    {code}
                }})();
                if (result instanceof Promise) throw Error();
                return JSON.stringify(result);
            }})()
        "#
            ))
        })
        .map_err(|_| "JavaScript failed or exceeded limits. Return a JSON value.")
}

async fn run<F, Fut>(code: &str, duration: Duration, invoke: F) -> Result<String>
where
    F: Fn(Call, bool) -> Fut,
    Fut: Future<Output = Result<Value>>,
{
    if code.is_empty() || code.len() > INPUT {
        return Err("Expected 1–16384 bytes of JavaScript");
    }
    let slot = SLOTS.try_acquire().map_err(|_| "Code Mode busy")?;
    let deadline = Instant::now() + duration;
    let (tx, mut rx) = mpsc::channel::<Request>(1);
    let code_bytes = code.len();
    let code = code.to_owned();
    let worker = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        evaluate(code, tx, deadline)
    });
    tokio::time::timeout(duration, async {
        let mut remaining = CALLS;
        let mut intermediate = 0;
        while let Some(Request { calls, reply }) = rx.recv().await {
            let n = calls.len();
            if n == 0 || n > BATCH || n > remaining {
                return Err("Call or batch limit exceeded");
            }
            remaining -= n;
            let values = try_join_all(calls.into_iter().map(|c| invoke(c, n > 1))).await?;
            let encoded = serde_json::to_string(&values).map_err(|_| "Invalid tool result")?;
            if encoded.len() > 512 * 1024 {
                return Err("Intermediate result too large");
            }
            intermediate += encoded.len().saturating_sub(2);
            reply.send(encoded).map_err(|_| "Execution cancelled")?;
        }
        let result = worker.await.map_err(|_| "Runtime stopped")??;
        if result.len() > OUTPUT || serde_json::from_str::<Value>(&result).is_err() {
            return Err("Expected JSON result up to 64 KiB");
        }
        super::metrics::workflow(code_bytes, intermediate, result.len());
        Ok(result)
    })
    .await
    .map_err(|_| "Workflow timed out")?
}

pub(super) async fn execute<F, Fut>(code: &str, invoke: F) -> CallToolResult
where
    F: Fn(Call, bool) -> Fut,
    Fut: Future<Output = Result<Value>>,
{
    match run(code, Duration::from_secs(60), invoke).await {
        Ok(out) => CallToolResult::success(vec![ContentBlock::text(out)]),
        Err(msg) => CallToolResult::error(vec![ContentBlock::text(format!(
            "{msg} Earlier calls may have completed. Check state before retrying writes."
        ))]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn workflow_limits_and_benchmark() {
        let duration = Duration::from_secs(3);
        let products: Vec<_> = (0..100)
            .map(|i| json!({"id":i,"price":100-i,"title":"Example product"}))
            .collect();
        let raw = serde_json::to_vec(&products).unwrap().len();
        let fixture = |c: Call, _: bool| {
            let rows = products.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(10)).await;
                match c.name.as_str() {
                    "a_find" | "b_find" => Ok(Value::Array(rows)),
                    "a_get" => Ok(c.args.get("id").cloned().unwrap_or(Value::Null)),
                    _ => Err("Denied"),
                }
            }
        };
        let start = Instant::now();
        let result = run(
            r#"
            const rows = batch([{name:"a_find"},{name:"b_find"}]).flat();
            const best = rows.sort((a,b)=>a.price-b.price)[0];
            return call("a_get", {id:best.id});
        "#,
            duration,
            fixture,
        )
        .await
        .unwrap();
        assert_eq!(result, "99");
        println!(
            "Fixture: 3 calls in 1 workflow, {} raw list bytes, {} output bytes, {:?} elapsed",
            raw * 2,
            result.len(),
            start.elapsed()
        );
        for invalid in [
            "return process.env",
            "return fetch('https://example.org')",
            "return import('fs')",
            "return 'a'.repeat(65537)",
            "return 'a'.repeat(32000000)",
            "return undefined",
            "return batch(Array(5).fill({name:'a_find'}))",
            "return call('unlisted')",
            "for(let i=0;i<13;i++)call('a_get',{id:i});return 1;",
            "return call('a_get', {id:'a'.repeat(17000)})",
        ] {
            assert!(run(invalid, duration, fixture).await.is_err(), "{invalid}");
        }
        assert!(run("while(true){}", Duration::from_millis(40), fixture)
            .await
            .is_err());
        assert!(run(
            "return call('a_get')",
            Duration::from_millis(5),
            |_: Call, _: bool| async {
                tokio::time::sleep(Duration::from_millis(200)).await;
                Ok(Value::Null)
            }
        )
        .await
        .is_err());
        assert_eq!(run("return 42", duration, fixture).await.unwrap(), "42");
    }
}
