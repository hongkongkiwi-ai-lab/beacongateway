//! Named accounts are ordinary installations with independent routing and credentials.
use super::*;
use beacongw_core::TransportConfig;
use std::collections::HashMap;

pub(super) fn account_id(base: &str, label: &str) -> Result<String> {
    let suffix = label
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase();
    ensure!(
        !suffix.is_empty() && label.len() <= 64,
        "Use a name up to 64 bytes with letters or numbers"
    );
    let base = beacongw_core::UserServerEntry::normalize_server_id(base);
    ensure!(
        !base.is_empty() && base.is_ascii(),
        "Choose an ASCII server ID first"
    );
    Ok(format!("{base}--{suffix}"))
}

fn reusable_remote_args(args: &[String]) -> bool {
    let Some((first, flags)) = args.split_first() else {
        return false;
    };
    let Ok(endpoint) = url::Url::parse(first) else {
        return false;
    };
    endpoint.scheme() == "https"
        && endpoint.query().is_none()
        && endpoint.fragment().is_none()
        && endpoint.username().is_empty()
        && endpoint.password().is_none()
        && !first.contains("${")
        && flags.chunks(2).all(|pair| match pair {
            [flag, value] if flag == "--transport" => matches!(
                value.as_str(),
                "http-only" | "sse-only" | "http-first" | "sse-first"
            ),
            [flag, value] if flag == "--auth-timeout" => value.parse::<u32>().is_ok(),
            _ => false,
        })
}

pub(super) async fn run(admin: &Admin, p: Value, preview: bool) -> Result<Value> {
    let space = p["space_id"].as_str().context("Missing space")?;
    let id = p["server_id"].as_str().context("Missing server")?;
    let source = admin
        .control
        .runtime
        .repositories
        .installed_server
        .get_by_server_id(space, id)
        .await?
        .context("Server not found")?;
    let definition = source
        .get_definition()
        .context("Missing server definition")?;
    let mut fields = std::collections::BTreeSet::new();
    let mut needs_args = false;
    let mut needs_url = false;
    let mut registration = false;
    let mut params = beacongw_control::ServersCreateParams {
        server_id: String::new(),
        space_id: Some(space.into()),
        name: None,
        description: None,
        alias: None,
        icon: None,
        command: None,
        args: vec![],
        env: HashMap::new(),
        url: None,
        headers: HashMap::new(),
        rest_operations: vec![],
        inputs: HashMap::new(),
        enable: false,
    };
    let stdio = matches!(definition.transport, TransportConfig::Stdio { .. });
    match definition.transport {
        TransportConfig::Http { url, headers, .. } => {
            fields.extend(headers.into_keys());
            fields.extend(source.extra_headers.keys().cloned());
            // Never duplicate query credentials, userinfo or unresolved input references.
            needs_url = url.contains("${")
                || url::Url::parse(&url).map_or(true, |u| {
                    u.query().is_some()
                        || !u.username().is_empty()
                        || u.password().is_some()
                        || u.fragment().is_some()
                });
            if !needs_url {
                params.url = Some(url);
            }
        }
        TransportConfig::Stdio {
            command, args, env, ..
        } => {
            ensure!(
                !command.contains("${"),
                "Use Add server to supply a new executable"
            );
            fields.extend(env.into_keys());
            fields.extend(source.env_overrides.keys().cloned());
            // Only reuse the fixed, credential-free mcp-remote invocation.
            let remote = std::path::Path::new(&command)
                .file_name()
                .is_some_and(|s| s == "mcp-remote")
                && reusable_remote_args(&args);
            if remote {
                params.args = args;
            } else {
                needs_args = !args.is_empty();
            }
            needs_args |= !source.args_append.is_empty();
            registration = std::path::Path::new(&command)
                .file_name()
                .is_some_and(|s| s == "gmail-google-mcp")
                && ["GOOGLE_MCP_CLIENT_ID", "GOOGLE_MCP_CLIENT_SECRET"]
                    .iter()
                    .all(|k| source.input_values.contains_key(*k));
            params.command = Some(command);
            for key in [
                "HOME",
                "MCP_REMOTE_CONFIG_DIR",
                "XDG_CONFIG_HOME",
                "XDG_DATA_HOME",
                "XDG_CACHE_HOME",
                "MCP_STATE_DIR",
            ] {
                fields.remove(key);
            }
        }
        TransportConfig::Wasm { env, .. } => {
            fields.extend(env.into_keys());
            fields.extend(source.env_overrides.keys().cloned());
        }
        TransportConfig::Rest {
            base_url,
            headers,
            operations,
            ..
        } => {
            fields.extend(headers.into_keys());
            fields.extend(source.extra_headers.keys().cloned());
            needs_url = base_url.contains("${")
                || url::Url::parse(&base_url).map_or(true, |u| {
                    u.query().is_some()
                        || !u.username().is_empty()
                        || u.password().is_some()
                        || u.fragment().is_some()
                });
            if !needs_url {
                params.url = Some(base_url);
            }
            params.rest_operations = operations;
        }
    }
    let audible = audible::supported(&source, &admin.control.runtime.data_dir);
    if audible {
        fields.remove("AUDIBLE_MCP_LAZY");
    }
    if preview {
        return Ok(
            json!({"fields":fields,"stdio":stdio,"needs_args":needs_args,"needs_url":needs_url,"registration":registration}),
        );
    }
    let label = p["name"].as_str().context("Missing name")?.trim();
    params.server_id = account_id(id, label)?;
    if admin
        .policy
        .read()
        .expect("policy")
        .endpoints
        .get(id)
        .is_some_and(|v| v.to_string() == space)
    {
        routes::available(admin, "", &params.server_id)?;
    }
    params.name = Some(format!("{} · {}", source.display_name(), label));
    if needs_url {
        params.url = Some(
            p["url"]
                .as_str()
                .context("Enter the new endpoint")?
                .to_owned(),
        );
    }
    if needs_args {
        params.args = serde_json::from_value(p["args"].clone())
            .context("Enter the command arguments as a JSON array")?;
    }
    for key in fields {
        let value = if registration
            && p["reuse_registration"] == true
            && matches!(
                key.as_str(),
                "GOOGLE_MCP_CLIENT_ID" | "GOOGLE_MCP_CLIENT_SECRET"
            ) {
            source.input_values.get(&key).map(String::as_str)
        } else {
            p["values"][&key].as_str()
        };
        if let Some(value) = value.filter(|s| !s.is_empty()) {
            ensure!(!value.contains("${"), "Enter a literal value for {key}");
            if stdio {
                params.env.insert(key, value.into());
            } else {
                params.headers.insert(key, value.into());
            }
        }
    }
    let mut created_home = None;
    if stdio {
        // A new private directory even if a deleted account name is reused.
        let home = admin
            .control
            .runtime
            .data_dir
            .join("accounts")
            .join(uuid::Uuid::new_v4().to_string());
        let mut dir = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.recursive(true).create(&home)?;
        for (key, child) in [
            ("HOME", ""),
            ("MCP_REMOTE_CONFIG_DIR", ".mcp-auth"),
            ("XDG_CONFIG_HOME", ".config"),
            ("XDG_DATA_HOME", ".local/share"),
            ("XDG_CACHE_HOME", ".cache"),
            ("MCP_STATE_DIR", "state"),
        ] {
            params
                .env
                .insert(key.into(), home.join(child).to_string_lossy().into_owned());
        }
        if audible {
            // An inherited auth file or JSON would override the private profile.
            for key in audible::HOST_SETTINGS {
                params.env.insert(key.into(), String::new());
            }
            params.env.insert(
                "AUDIBLE_CONFIG_DIR".into(),
                home.join(".audible").to_string_lossy().into_owned(),
            );
            params.env.insert("AUDIBLE_MCP_LAZY".into(), "true".into());
        }
        created_home = Some(home);
    }
    let result = handlers::servers_create(&admin.control, params)
        .await
        .map_err(|e| {
            if let Some(home) = created_home {
                let _ = std::fs::remove_dir(home);
            }
            anyhow::anyhow!(e.message)
        })?;
    refresh_routes(admin).await?;
    Ok(result)
}
