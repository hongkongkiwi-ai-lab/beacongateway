use super::*;
use beacongw_core::service::CredentialProfileService;
use uuid::Uuid;

pub(super) async fn reconnect(
    state: &ControlState,
    server: beacongw_core::InstalledServer,
    revoke: bool,
) -> Result<()> {
    let space = Uuid::parse_str(&server.space_id)?;
    state.pool_service.remove_instance(space, &server.server_id);
    if revoke || !server.enabled {
        state
            .server_manager
            .set_disconnected(&ServerKey::new(space, &server.server_id))
            .await;
    } else {
        handlers::enable_and_connect_server(state, space, &server)
            .await
            .map_err(|e| anyhow::anyhow!(e.message))?;
    }
    Ok(())
}

pub(super) async fn run(admin: &Admin, action: &str, p: Value) -> Result<Value> {
    let state = &admin.control;
    let repos = &state.runtime.repositories;
    let profiles = CredentialProfileService::new(
        repos.credential_profile.clone(),
        repos.installed_server.clone(),
    );
    let clients = state.inbound_client_repo();
    let text = |key: &str| p[key].as_str().context("missing field");
    let id = || text("id");
    let space = || text("space_id");
    let server = || text("server_id");
    let name = || Ok::<_, anyhow::Error>(text("name")?.to_owned());
    match action {
        "server-index" | "tags" | "auto-tags" => return library::run(admin, action, p).await,
        "rename-account" | "add-alias" | "remove-alias" => {
            return routes::edit(admin, action, &p).await
        }
        "peers" | "peer-identity" | "peer-invite" | "peer-pair" | "peer-sync" | "peer-toggle"
        | "peer-remove" | "peer-placement" | "peer-hooks" | "peer-hook-upsert"
        | "peer-hook-remove" | "gateway-settings" => {
            return peers::manage_action(admin, action, &p).await
        }
        "connectors-catalog"
        | "connectors-install"
        | "connectors-permissions-list"
        | "connectors-permissions-get"
        | "connectors-permissions-set"
        | "connectors-permissions-delete"
        | "connectors-import-openapi" => return connectors::manage_action(admin, action, &p).await,
        "triggers-list" | "triggers-upsert" | "triggers-delete" | "triggers-fire"
        | "workflows-list" | "workflows-upsert" | "workflows-delete" | "workflows-run"
        | "automation-runs" => return automation::manage_action(admin, action, &p).await,
        "account" | "account-template" => {
            return accounts::run(admin, p, action == "account-template").await
        }
        "import" => {
            let params = beacongw_control::ConfigImportParams {
                file: "Browser input".into(),
                space_id: Some(space()?.to_owned()),
                dry_run: p["dry_run"] != false,
            };
            let res = handlers::config_import_raw(state, params, p["document"].to_string())
                .await
                .map_err(|err| anyhow::anyhow!(err.message))?;
            if p["dry_run"] == false {
                admin.peers.notify_change();
            }
            return Ok(res);
        }
        "portal" | "bind_portal" => {
            let _lock = admin.lock.lock().await;
            let (mut portals, mut bindings) = {
                let policy = admin.policy.read().expect("policy");
                (policy.portals.clone(), policy.bindings.clone())
            };
            let key = id()?.to_owned();
            let portal_id_for_sync = key.clone();
            if action == "portal" {
                anyhow::ensure!(
                    !key.is_empty()
                        && key.len() <= 64
                        && key
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                    "invalid portal ID"
                );
                if p["portal"].is_null() {
                    anyhow::ensure!(
                        !bindings.values().any(|v| v == &key),
                        "Unbind clients first"
                    );
                    portals.remove(&key);
                } else {
                    let portal: beacongw_gateway::mcp::portal::Portal =
                        serde_json::from_value(p["portal"].clone())?;
                    portal.validate()?;
                    portals.insert(key, portal);
                }
            } else if p["portal"].is_null() {
                bindings.remove(&key);
            } else {
                let name = text("portal")?;
                anyhow::ensure!(portals.contains_key(name), "Unknown portal");
                bindings.insert(key, name.to_owned());
            }
            repos
                .app_settings
                .set(
                    "headless.portals",
                    &serde_json::to_string(&(&portals, &bindings))?,
                )
                .await?;
            {
                let mut policy = admin.policy.write().expect("policy");
                policy.portals = portals;
                policy.bindings = bindings;
            }
            if action == "portal" {
                if p["portal"].is_null() {
                    let _ = peers::record_tombstone(
                        admin,
                        peers::TombstoneKind::Portal,
                        &portal_id_for_sync,
                    )
                    .await;
                } else {
                    let _ = peers::record_portal_upsert(admin, &portal_id_for_sync).await;
                }
            }
        }
        "limits" => {
            let _lock = admin.lock.lock().await;
            let mut limits = admin.policy.read().expect("policy").limits.clone();
            if p["servers"].is_null() {
                limits.remove(id()?);
            } else {
                limits.insert(
                    id()?.to_owned(),
                    serde_json::from_value(p["servers"].clone())?,
                );
            }
            repos
                .app_settings
                .set("headless.limits", &serde_json::to_string(&limits)?)
                .await?;
            admin.policy.write().expect("policy").limits = limits;
        }
        "keys" => return Ok(json!(clients.list_api_keys(id()?).await?)),
        "issue" => {
            ensure!(
                clients.is_client_approved(id()?).await?,
                "unapproved client"
            );
            let (key, plain, prefix) = handlers::generate_api_key();
            clients
                .create_api_key(&key, id()?, &plain, &prefix, Some(text("label")?), None)
                .await?;
            return Ok(json!({"api_key":plain}));
        }
        "revoke" => clients.revoke_api_key(id()?).await?,
        "lock" => {
            clients
                .set_locked_space(id()?, p["space_id"].as_str())
                .await?
        }
        "rename" => {
            state
                .runtime
                .space_service
                .rename(&id()?.parse()?, name()?)
                .await?;
        }
        "clear" => {
            let key = server()?;
            ensure!(
                !key.is_empty() && !key.contains(['/', '\\']) && !key.contains(".."),
                "invalid server"
            );
            let sid = space()?.parse::<Uuid>()?;
            state
                .runtime
                .server_log_manager
                .clear_logs(&sid.to_string(), key)
                .await?;
        }
        "retention" => {
            let days = serde_json::from_value::<u32>(p["days"].clone())?;
            state
                .runtime
                .app_settings_service
                .set_log_retention_days(days)
                .await?;
            if days > 0 {
                state
                    .runtime
                    .server_log_manager
                    .cleanup_logs_older_than(days)
                    .await?;
            }
        }
        "consent" => {
            let mut gateway = state.gateway_state.write().await;
            let pending = gateway
                .lookup_pending_consent(id()?)
                .map_err(|_| anyhow::anyhow!("Expired request"))?;
            let pending = gateway
                .take_pending_consent(
                    id()?,
                    pending
                        .consent_token
                        .as_deref()
                        .context("Missing consent")?,
                )
                .map_err(|_| anyhow::anyhow!("Invalid consent"))?;
            ensure!(
                beacongw_gateway::oauth::is_valid_registered_redirect_uri(&pending.redirect_uri),
                "Invalid redirect"
            );
            let mut url = valid_origin(&pending.redirect_uri)?;
            if p["approve"] == true {
                clients.approve_client(&pending.client_id).await?;
                gateway.emit_domain_event(beacongw_core::DomainEvent::ClientRegistered {
                    client_id: pending.client_id.clone(),
                    client_name: pending
                        .client_name
                        .clone()
                        .unwrap_or_else(|| pending.client_id.clone()),
                    registration_type: None,
                });
                let code = gateway.issue_authorization_code(&pending);
                url.query_pairs_mut().append_pair("code", &code);
            } else {
                url.query_pairs_mut().append_pair("error", "access_denied");
            }
            if let Some(value) = pending.state {
                url.query_pairs_mut().append_pair("state", &value);
            }
            return Ok(json!({"redirect":url.to_string()}));
        }
        "audible-start" | "audible-finish" | "audible-cancel" => {
            return audible::handle(admin, action, &p).await
        }
        "pending-count" => {
            let consents = state.gateway_state.read().await.consent_summaries();
            return Ok(json!(
                consents.len() + admin.broker.list_pending_ids().len()
            ));
        }
        "approvals" => {
            let consents = state.gateway_state.read().await.consent_summaries();
            let mut pending = admin.pending.lock().expect("pending");
            let active = admin.broker.list_pending_ids();
            pending.retain(|v| active.contains(&v.request_id));
            return Ok(json!({
                "consents": consents,
                "requests": *pending,
                "grants": admin.broker.list_always_allow(),
                "missed": admin.broker.missed_approvals(),
            }));
        }
        "respond" => {
            let entries = admin.pending.lock().expect("pending");
            let request_id = id()?;
            let item = entries
                .iter()
                .find(|r| r.request_id == request_id)
                .context("request expired")?;
            ensure!(
                admin.broker.respond(
                    request_id,
                    &item.client_id,
                    &item.payload.tool_name,
                    serde_json::from_value(p["decision"].clone())?
                ),
                "request expired"
            );
        }
        "forget" => {
            admin
                .broker
                .revoke_always_allow(&serde_json::from_value(p["grant"].clone())?);
        }
        "dismiss-missed" => {
            let removed = admin.broker.dismiss_missed(
                p["client_id"].as_str(),
                p["tool_name"].as_str(),
                p["ended_at"].as_i64(),
            );
            return Ok(json!({ "removed": removed }));
        }
        "builtins" => {
            let r = &repos.space_builtin_config;
            let mut rows = vec![];
            for d in beacongw_core::builtin_servers() {
                let enabled = r
                    .server_enabled_override(space()?, d.id)
                    .await?
                    .unwrap_or(d.default_enabled);
                let disabled = r.disabled_tools(space()?, d.id).await?;
                let tools=d.tools.iter().map(|t|json!({"name":t.name,"description":t.description,"enabled":!disabled.iter().any(|key|key==t.name)})).collect::<Vec<_>>();
                rows.push(json!({"id":d.id,"name":d.name,"description":d.description,"enabled":enabled,"tools":tools}));
            }
            return Ok(json!(rows));
        }
        "toggle" => {
            let enabled = p["enabled"].as_bool().context("missing enabled")?;
            let r = &repos.space_builtin_config;
            if let Some(tool) = p["tool"].as_str() {
                r.set_tool_enabled(space()?, server()?, tool, enabled)
                    .await?;
            } else {
                r.set_server_enabled(space()?, server()?, enabled).await?;
            }
            state
                .gateway_events
                .emit(beacongw_core::DomainEvent::BuiltinServerConfigChanged {
                    space_id: space()?.parse()?,
                });
        }
        "profiles" => return Ok(json!(profiles.list_summaries().await?)),
        "profile-create" => {
            return Ok(json!(
                profiles
                    .create(
                        name()?,
                        server()?,
                        None,
                        serde_json::from_value(p["values"].clone())?
                    )
                    .await?
            ))
        }
        "profile-rename" => return Ok(json!(profiles.rename(&id()?.parse()?, name()?).await?)),
        "profile-update" | "profile-delete" => {
            let revoke = action == "profile-delete";
            let affected = if revoke {
                profiles.delete(&id()?.parse()?).await?
            } else {
                profiles
                    .update(
                        &id()?.parse()?,
                        name()?,
                        serde_json::from_value(p["values"].clone())?,
                    )
                    .await?
                    .affected_servers
            };
            let mut failed = 0;
            for item in affected {
                if reconnect(state, item, revoke).await.is_err() {
                    failed += 1;
                }
            }
            ensure!(
                failed == 0,
                "Profile saved. Check {failed} server connections."
            );
        }
        "link" | "restart" => {
            let mut row = repos
                .installed_server
                .get_by_server_id(space()?, server()?)
                .await?
                .context("server missing")?;
            if action == "link" {
                let profile = serde_json::from_value::<Option<Uuid>>(p["profile_id"].clone())?;
                row = state
                    .server_app_service()
                    .update_config(
                        space()?.parse()?,
                        server()?,
                        row.input_values,
                        None,
                        None,
                        None,
                        Some(profile),
                    )
                    .await?;
            }
            reconnect(state, row, false).await?;
            if action == "link" {
                admin.peers.notify_change();
            }
        }
        _ => anyhow::bail!("Unknown management action"),
    }
    Ok(json!({"ok":true}))
}
