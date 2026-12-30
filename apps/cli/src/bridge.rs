//! A single stdio session backed by an individually scoped local Beacon Gateway route.
use anyhow::{ensure, Context, Result};
use rmcp::transport::{
    streamable_http_client::StreamableHttpClientTransportConfig, StreamableHttpClientTransport,
    Transport,
};
use serde_json::Value;
use std::{
    io::{BufRead, Write},
    path::Path,
};

fn qualify(msg: &mut Value, prefix: &str) {
    if matches!(msg["method"].as_str(), Some("tools/call" | "prompts/get")) {
        if let Some(Value::String(name)) = msg.pointer_mut("/params/name") {
            if name != "beacongw_sign_in" {
                name.insert_str(0, prefix);
            }
        }
    }
}

fn unqualify(msg: &mut Value, prefix: &str) {
    for path in ["/result/tools", "/result/prompts"] {
        if let Some(Value::Array(items)) = msg.pointer_mut(path) {
            for item in items {
                if let Some(Value::String(name)) = item.get_mut("name") {
                    if let Some(raw) = name.strip_prefix(prefix) {
                        *name = raw.to_owned();
                    }
                }
            }
        }
    }
}

pub enum BridgeTarget<'a> {
    Server(&'a str),
    Portal(&'a str),
    Unified,
}

fn validate_id(id: &str, label: &str) -> Result<()> {
    ensure!(
        !id.is_empty()
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
            && !matches!(id, "." | ".."),
        "invalid {label} ID"
    );
    Ok(())
}

pub async fn run(target: BridgeTarget<'_>, key_file: &Path, port: u16) -> Result<()> {
    let (uri, mut prefix) = match target {
        BridgeTarget::Server(server) => {
            validate_id(server, "server")?;
            (
                format!("http://127.0.0.1:{port}/servers/{server}/mcp"),
                Some(format!("{server}_")),
            )
        }
        BridgeTarget::Portal(portal) => {
            validate_id(portal, "portal")?;
            (
                format!("http://127.0.0.1:{port}/portals/{portal}/mcp"),
                None,
            )
        }
        BridgeTarget::Unified => (format!("http://127.0.0.1:{port}/mcp"), None),
    };
    let file = std::fs::File::open(key_file).context("open scoped client key")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            file.metadata()?.permissions().mode() & 0o077 == 0,
            "client key must be private (chmod 600)"
        );
    }
    let key = std::io::read_to_string(file)?;
    ensure!(!key.trim().is_empty(), "empty key");
    let cfg = StreamableHttpClientTransportConfig::with_uri(uri)
        .auth_header(key.trim())
        .max_concurrent_requests(8);
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(120))
        .build()?;
    let mut transport = StreamableHttpClientTransport::with_client(client, cfg);
    // Blocking stdin must not keep the Tokio runtime alive after disconnection.
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            if tx.blocking_send(line).is_err() {
                break;
            }
        }
    });
    let mut stdout = std::io::stdout().lock();
    loop {
        tokio::select! {
            line=rx.recv()=>{
                let Some(line)=line else{break};
                let mut msg:Value=serde_json::from_str(&line?)?;
                if let Some(p) = prefix.as_deref() {
                    qualify(&mut msg, p);
                }
                transport.send(serde_json::from_value(msg)?).await.context("sending to local Beacon Gateway")?;
            }
            response=transport.receive()=>{
                let Some(response)=response else{anyhow::bail!("Beacon Gateway closed the session. Check the local daemon and client access.")};
                let mut msg=serde_json::to_value(response)?;
                if prefix.is_some() && msg.pointer("/result/protocolVersion").is_some() {
                    if let Some(id) = msg.pointer("/result/_meta/beacongw.dev~1serverId").and_then(Value::as_str) {
                        prefix = Some(format!("{id}_"));
                    }
                }
                if let Some(p) = prefix.as_deref() {
                    unqualify(&mut msg, p);
                }
                serde_json::to_writer(&mut stdout,&msg)?;
                writeln!(stdout)?;
                stdout.flush()?;
            }
        }
    }
    transport.close().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn translate_names_only() {
        let mut call =
            json!({"method":"tools/call","params":{"name":"list","arguments":{"name":"list"}}});
        qualify(&mut call, "demo_");
        assert_eq!(call["params"]["name"], "demo_list");
        assert_eq!(call["params"]["arguments"]["name"], "list");
        let mut result = json!({"result":{"tools":[{"name":"demo_demo_list","annotations":{"readOnlyHint":true}},{"name":"beacongw_sign_in"}]}});
        unqualify(&mut result, "demo_");
        assert_eq!(result["result"]["tools"][0]["name"], "demo_list");
        assert_eq!(result["result"]["tools"][1]["name"], "beacongw_sign_in");
        assert_eq!(
            result["result"]["tools"][0]["annotations"]["readOnlyHint"],
            true
        );
    }
}
