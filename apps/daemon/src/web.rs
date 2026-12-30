//! Opt-in administrator listener. Never shares the client-facing MCP router.
use crate::control::{handlers, ControlState};
use anyhow::{ensure, Context, Result};
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use beacongw_control::RequestEnvelope;
use beacongw_gateway::{server::LivePolicy, ConnectionResult, OAuthCallback, ServerKey};
use serde_json::{json, Value};
use std::{
    env,
    sync::Arc,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use uuid::Uuid;
use zeroize::Zeroizing;

mod accounts;
pub(crate) mod audible;
pub(crate) mod automation;
pub(crate) mod connectors;
mod identity;
mod library;
mod manage;
pub(crate) mod peers;
mod routes;
mod sessions;
pub(crate) mod wasm_blobs;
use beacongw_gateway::services::{ApprovalBroker, ApprovalRequest};
type Pending = Arc<std::sync::Mutex<Vec<ApprovalRequest>>>;
struct Admin {
    audible: Arc<tokio::sync::Mutex<Option<audible::Login>>>,
    pending: Pending,
    broker: Arc<ApprovalBroker>,
    lock: tokio::sync::Mutex<()>,
    control: Arc<ControlState>,
    policy: LivePolicy,
    auth: sessions::Auth,
    origin: String,
    peers: peers::PeerRuntime,
}

fn is_lan_host(host: &str) -> bool {
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                let octets = v4.octets();
                v4.is_loopback()
                    || v4.is_private()
                    // RFC 6598 / Tailscale CGNAT (100.64.0.0/10)
                    || (octets[0] == 100 && (octets[1] & 0b1100_0000) == 64)
            }
            std::net::IpAddr::V6(v6) => {
                let seg0 = v6.segments()[0];
                v6.is_loopback()
                    // ULA fc00::/7
                    || (seg0 & 0xfe00) == 0xfc00
            }
        };
    }
    let lower = bare.to_ascii_lowercase();
    lower == "localhost"
        || !lower.contains('.')
        || lower.ends_with(".local")
        || lower.ends_with(".lan")
        || lower.ends_with(".home.arpa")
        || lower.ends_with(".internal")
}

fn valid_admin_origin(raw: &str) -> Result<url::Url> {
    let url = url::Url::parse(raw)?;
    ensure!(
        url.scheme() == "https"
            || (url.scheme() == "http" && url.host_str().is_some_and(is_lan_host)),
        "use HTTPS, loopback, or a LAN/private origin"
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "credentials in URL"
    );
    Ok(url)
}

fn admin_default_host(bind_host: &str) -> String {
    let bare = bind_host
        .trim()
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or_else(|| bind_host.trim());
    match bare.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v4)) if v4.is_unspecified() => "127.0.0.1".to_string(),
        Ok(std::net::IpAddr::V6(v6)) if v6.is_unspecified() => "[::1]".to_string(),
        Ok(std::net::IpAddr::V6(v6)) => format!("[{v6}]"),
        Ok(std::net::IpAddr::V4(v4)) => v4.to_string(),
        Err(_) => "127.0.0.1".to_string(),
    }
}

fn valid_origin(raw: &str) -> Result<url::Url> {
    let url = url::Url::parse(raw)?;
    ensure!(
        url.scheme() == "https"
            || (url.scheme() == "http"
                && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))),
        "use HTTPS or loopback"
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "credentials in URL"
    );
    Ok(url)
}

pub async fn start(
    control: Arc<ControlState>,
    policy: LivePolicy,
    broker: Arc<ApprovalBroker>,
) -> Result<()> {
    let mut events = control.pool_service.oauth_manager().subscribe();
    let state = control.clone();
    tokio::spawn(async move {
        loop {
            let event = match events.recv().await {
                Ok(e) => e,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            };
            let key = ServerKey::new(event.space_id, &event.server_id);
            if event.success {
                match state
                    .pool_service
                    .reconnect_instance(event.space_id, &event.server_id)
                    .await
                {
                    ConnectionResult::Connected { features, .. } => {
                        state.server_manager.set_connected(&key, features).await
                    }
                    ConnectionResult::Failed { error } => {
                        state.server_manager.set_error(&key, error).await
                    }
                    _ => state.server_manager.set_auth_required(&key, None).await,
                }
            } else {
                state.server_manager.set_auth_required(&key, None).await;
            }
        }
    });
    let mut origin = None;
    let provider = identity::Provider::configured()?;
    ensure!(
        env::var("BEACONGW_WEB_CALLBACK").as_deref() != Ok("1") || provider.is_some(),
        "web callback requires console authentication"
    );
    if let Some(provider) = provider {
        let host = env::var("BEACONGW_ADMIN_HOST").unwrap_or_else(|_| "127.0.0.1".into());
        let port: u16 = env::var("BEACONGW_ADMIN_PORT")
            .unwrap_or_else(|_| "45820".into())
            .parse()?;
        let listener = tokio::net::TcpListener::bind((host.as_str(), port)).await?;
        let base = env::var("BEACONGW_ADMIN_ORIGIN").unwrap_or_else(|_| {
            format!(
                "http://{}:{}",
                admin_default_host(&host),
                listener.local_addr().unwrap().port()
            )
        });
        ensure!(
            valid_admin_origin(&base)?.origin().ascii_serialization() == base,
            "set BEACONGW_ADMIN_ORIGIN to a bare origin"
        );
        if env::var("BEACONGW_WEB_CALLBACK").as_deref() == Ok("1") {
            let _ = control
                .pool_service
                .oauth_manager()
                .web_redirect
                .set(format!("{base}/oauth2redirect"));
        }
        let (tx, mut rx) = tokio::sync::mpsc::channel(256);
        control.pool_service.usage.set(tx).expect("single console");
        let database = control.runtime.database.clone();
        tokio::spawn(async move {
            while let Some((actor, server, failed)) = rx.recv().await {
                let outcome = if failed { "failed" } else { "ok" };
                if database
                    .lock()
                    .await
                    .record_tool_usage(
                        chrono::Utc::now().timestamp_millis(),
                        &actor,
                        &server,
                        outcome,
                    )
                    .is_err()
                {
                    tracing::warn!("Could not store gateway event");
                }
            }
        });
        origin = Some(base.clone());
        let pending = Pending::default();
        let queue = pending.clone();
        broker
            .set_publisher(Arc::new(move |req| {
                let mut entries = queue.lock().expect("pending");
                entries.retain(|e| e.expires_at_unix_secs > chrono::Utc::now().timestamp() as u64);
                entries.push(req);
                Box::pin(async { true })
            }))
            .await;
        let admin = Arc::new(Admin {
            broker,
            pending,
            audible: Default::default(),
            lock: Default::default(),
            control: control.clone(),
            policy,
            auth: sessions::Auth::new(provider, &base)?,
            origin: base,
            peers: peers::PeerRuntime::new(),
        });
        let _ = peers::load_or_create_identity(&admin).await;
        let _ = peers::sync_pinned_policy(&admin).await;
        let _ = peers::reload_wasm_hooks(&admin).await;
        peers::spawn_sync_loop(admin.clone());
        automation::spawn_scheduler(admin.clone());
        refresh_routes(&admin).await?;
        // CLI and control-socket mutations also happen with the console closed.
        let routes = admin.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                if refresh_routes(&routes).await.is_err() {
                    tracing::warn!("Unable to refresh installed server routes");
                }
            }
        });
        control.gateway_state.write().await.web_consent = true;
        let app = Router::new()
            .route("/", get(index))
            .route("/auth/{id}", get(index))
            .route(
                "/app.js",
                get(|| async {
                    (
                        [("content-type", "text/javascript")],
                        concat!(
                            include_str!("web/common.js"),
                            "\n",
                            include_str!("web/library.js"),
                            "\n",
                            include_str!("web/app.js"),
                            "\n",
                            include_str!("web/signin.js")
                        ),
                    )
                }),
            )
            .route(
                "/app.css",
                get(|| async { ([("content-type", "text/css")], include_str!("web/app.css")) }),
            )
            .route("/oauth2redirect", get(callback))
            .route("/webhooks/{token}", post(automation::webhook_receive))
            .route(
                "/callback.js",
                get(|| async {
                    (
                        [("content-type", "text/javascript")],
                        include_str!("web/callback.js"),
                    )
                }),
            )
            .route("/console/callback", get(index))
            .route(
                "/console/session/{op}",
                post(sessions::endpoint).layer(axum::extract::DefaultBodyLimit::max(65536)),
            )
            .route("/api/{method}", post(api))
            .route("/peer/v1/pair", post(peers::peer_pair))
            .route("/peer/v1/sync", post(peers::peer_sync))
            .route(
                "/peer/v1/blobs/{sha256}",
                get(peers::peer_blob_get)
                    .post(peers::peer_blob_put)
                    .layer(axum::extract::DefaultBodyLimit::max(32 * 1024 * 1024)),
            )
            .route(
                "/peer/v1/proxy/{server_id}/call",
                post(peers::peer_proxy_call),
            )
            .layer(axum::extract::DefaultBodyLimit::max(4 * 1024 * 1024))
            .layer(axum::middleware::map_response(secure))
            .with_state(admin);
        tracing::info!(address=%listener.local_addr()?, "Management listener ready");
        tokio::spawn(async move {
            if axum::serve(listener, app).await.is_err() {
                tracing::error!("Management server stopped");
            }
        });
    }
    if let Ok(raw) = env::var("BEACONGW_AUTH_WEBHOOK") {
        let url = valid_origin(&raw).map_err(|_| anyhow::anyhow!("invalid webhook URL"))?;
        let client = beacongw_core::proxy::apply_proxy(
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(8)),
        )
        .map_err(|e| anyhow::anyhow!("invalid proxy configuration: {e}"))?
        .build()?;
        tokio::spawn(notify(control, client, url, origin));
    }
    Ok(())
}

async fn secure(mut response: Response) -> Response {
    for (name,value) in [
        ("cache-control","no-store"), ("referrer-policy","no-referrer"), ("x-content-type-options","nosniff"),
        ("content-security-policy","default-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"),
    ] {response.headers_mut().insert(name, value.parse().unwrap());}
    response
}

async fn index() -> Html<&'static str> {
    Html(include_str!("web/index.html"))
}

fn accept_callback(
    admin: &Admin,
    params: OAuthCallback,
    expected: Option<&ServerKey>,
) -> Option<ServerKey> {
    let manager = admin.control.pool_service.oauth_manager();
    if !params.state.is_ascii()
        || params.state.is_empty()
        || params.code.is_some() == params.error.is_some()
        || params
            .code
            .as_ref()
            .or(params.error.as_ref())?
            .trim()
            .is_empty()
    {
        return None;
    }
    let (space, server) = manager.pending_target(&params.state)?;
    let key = ServerKey::new(space, server);
    if expected.is_some_and(|target| *target != key) {
        return None;
    }
    manager.handle_callback(params).ok()?;
    Some(key)
}

fn result_page(status: StatusCode, title: &str, message: &str) -> Response {
    // Only static text belongs here. Never echo provider parameters or tokens.
    let page = include_str!("web/callback.html")
        .replace("{{title}}", title)
        .replace("{{message}}", message);
    (status, Html(page)).into_response()
}

async fn callback(
    State(admin): State<Arc<Admin>>,
    query: Result<Query<OAuthCallback>, axum::extract::rejection::QueryRejection>,
) -> Response {
    use beacongw_gateway::ConnectionStatus;
    let request = query.ok().filter(|_| {
        admin
            .control
            .pool_service
            .oauth_manager()
            .web_redirect
            .get()
            .is_some()
    });
    let Some((key, denied)) = request.and_then(|Query(params)| {
        let denied = params.error.is_some();
        accept_callback(&admin, params, None).map(|key| (key, denied))
    }) else {
        return result_page(StatusCode::BAD_REQUEST, "Sign-in link unavailable",
            "This link is invalid, expired or already used. Return to the console to check the connection or start again.");
    };
    if denied {
        return result_page(
            StatusCode::OK,
            "Sign-in declined",
            "The provider did not grant access. Return to the console to try again.",
        );
    }
    // Receiving a code does not mean token exchange and MCP initialization succeeded.
    let outcome = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            match admin
                .control
                .server_manager
                .get_status(&key)
                .await
                .map(|s| s.0)
            {
                Some(ConnectionStatus::Connected) => break true,
                Some(
                    ConnectionStatus::AuthRequired
                    | ConnectionStatus::Error
                    | ConnectionStatus::Disconnected,
                ) => break false,
                _ => tokio::time::sleep(Duration::from_millis(200)).await,
            }
        }
    })
    .await;
    match outcome {
        Ok(true) => result_page(StatusCode::OK, "Server connected",
            "Sign-in is complete. You can close this tab and return to your work."),
        Ok(false) => result_page(StatusCode::OK, "Connection failed",
            "Beacon Gateway could not finish connecting. Return to the console to review the server and retry."),
        Err(_) => result_page(StatusCode::OK, "Still connecting",
            "You can close this tab. The original console will keep checking the connection."),
    }
}

// Web-managed installs in the default space also get individual routes.
async fn refresh_routes(admin: &Admin) -> Result<()> {
    let _guard = admin.lock.lock().await;
    routes::refresh_locked(admin, &routes::load(admin).await?).await
}

async fn api(
    State(admin): State<Arc<Admin>>,
    Path(method): Path<String>,
    headers: HeaderMap,
    Json(params): Json<Value>,
) -> Response {
    if !admin.auth.authorized(&admin.origin, &headers).await {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if method == "stats" {
        return match admin
            .control
            .runtime
            .database
            .lock()
            .await
            .recent_gateway_events()
        {
            Ok(events) => Json(
                json!({"events":events,"code_usage":beacongw_gateway::mcp::metrics::snapshot()}),
            )
            .into_response(),
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
    }
    if method == "servers.callback" || method == "servers.auth-status" {
        let Some((space, server)) = params["space_id"]
            .as_str()
            .and_then(|v| uuid::Uuid::parse_str(v).ok())
            .zip(params["server_id"].as_str())
        else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        let key = ServerKey::new(space, server);
        if method == "servers.auth-status" {
            let status = admin
                .control
                .server_manager
                .get_status(&key)
                .await
                .map(|s| s.0);
            return Json(json!({"status":status})).into_response();
        }
        if serde_json::from_value::<OAuthCallback>(params["callback"].clone())
            .ok()
            .and_then(|cb| accept_callback(&admin, cb, Some(&key)))
            .is_none()
        {
            return (StatusCode::BAD_REQUEST, Json(json!({"error":"Invalid, expired or already used callback. Check the link or start sign-in again."}))).into_response();
        }
        return Json(json!({"accepted":true})).into_response();
    }
    if let Some(action) = method.strip_prefix("manage.") {
        return match manage::run(&admin, action, params).await {
            Ok(data) => Json(data).into_response(),
            Err(error) => (
                StatusCode::BAD_REQUEST,
                Json(json!({"error":error.to_string()})),
            )
                .into_response(),
        };
    }
    if method == "policy" {
        if refresh_routes(&admin).await.is_err() {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        let Ok(accounts) = routes::load(&admin).await else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        let policy = admin.policy.read().expect("gateway policy");
        return Json(
            json!({"code_usage":beacongw_gateway::mcp::metrics::snapshot(),"accounts":accounts,"aliases":policy.aliases,"portals":policy.portals,"bindings":policy.bindings,"managed":policy.managed_ids,"servers":policy.endpoints,"clients":policy.clients,"limits":policy.limits,"unified_mode":policy.unified_mode,"unified_eager_tools":policy.unified_eager_tools,"idle_timeout_secs":policy.idle_timeout_secs,"lazy_start":policy.lazy_start}),
        )
        .into_response();
    }
    if params.get("include_secrets").is_some_and(|x| x != false) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if matches!(method.as_str(), "config.import" | "config.validate") {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": format!(
                    "{method} reads local host files and is disabled over HTTP; use manage.import with inline JSON instead"
                )
            })),
        )
            .into_response();
    }
    let installing = matches!(method.as_str(), "servers.create" | "servers.add");
    let account = params["account_name"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_owned();
    let default_space = installing
        && match params["space_id"].as_str() {
            None => true,
            Some(id) => admin
                .control
                .runtime
                .repositories
                .space
                .get_default()
                .await
                .ok()
                .flatten()
                .is_some_and(|s| s.id.to_string() == id),
        };
    if default_space {
        let raw = params["server_id"].as_str().unwrap_or_default();
        let id = if method == "servers.create" {
            beacongw_core::UserServerEntry::normalize_server_id(raw)
        } else {
            raw.to_owned()
        };
        let check = routes::available(&admin, "", &id).and_then(|_| {
            if account.is_empty() {
                Ok(())
            } else {
                routes::available(&admin, &id, &routes::path(&account, &id)?)
            }
        });
        if let Err(e) = check {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error":e.to_string()})),
            )
                .into_response();
        }
    }
    let removing = method == "servers.remove";
    let mutating_server = matches!(
        method.as_str(),
        "servers.create"
            | "servers.add"
            | "servers.enable"
            | "servers.disable"
            | "servers.update"
            | "servers.configure"
            | "servers.remove"
    );
    let requested_server_id = params["server_id"].as_str().map(ToOwned::to_owned);
    let mut params = params;
    if let Some(obj) = params.as_object_mut() {
        obj.remove("account_name");
    }
    // Save the label before starting a potentially interactive connection.
    let start_named = method == "servers.create" && !account.is_empty() && params["enable"] == true;
    if start_named {
        params["enable"] = json!(false);
    }
    let req = RequestEnvelope {
        version: 1,
        request_id: "admin".into(),
        method,
        params,
    };
    match handlers::dispatch(&admin.control, &req).await {
        Ok(mut value) => {
            if removing {
                let Ok(id) = serde_json::from_value(value["id"].clone()) else {
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                };
                if routes::forget(&admin, id).await.is_err() {
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
                if let Some(srv_id) = value["server_id"]
                    .as_str()
                    .or(requested_server_id.as_deref())
                {
                    let _ =
                        peers::record_tombstone(&admin, peers::TombstoneKind::Server, srv_id).await;
                }
            } else if mutating_server {
                let srv_id = value["server_id"]
                    .as_str()
                    .or(requested_server_id.as_deref());
                peers::notify_server_mutation(&admin, srv_id).await;
            }
            if installing {
                if library::run(
                    &admin,
                    "onboard",
                    json!({"space_id":value["space_id"],"id":value["id"]}),
                )
                .await
                .is_err()
                {
                    tracing::warn!("Automatic tag assignment failed");
                }
                if refresh_routes(&admin).await.is_err() {
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
                if !account.is_empty() {
                    let target = json!({"space_id":value["space_id"],"server_id":value["server_id"],"name":account});
                    if let Err(e) = routes::edit(&admin, "rename-account", &target).await {
                        return (StatusCode::BAD_REQUEST,Json(json!({"error":format!("Installed, but could not save the account name. {e}")}))).into_response();
                    }
                    if start_named {
                        let mut start = req;
                        start.method = "servers.enable".into();
                        start.params =
                            json!({"space_id":value["space_id"],"server_id":value["server_id"]});
                        if let Err(err) = handlers::dispatch(&admin.control, &start).await {
                            start.method = "servers.disable".into();
                            let _ = handlers::dispatch(&admin.control, &start).await;
                            return (StatusCode::BAD_REQUEST, Json(json!({"error":err.message})))
                                .into_response();
                        }
                        value["enabled"] = json!(true);
                    }
                }
            }
            Json(value).into_response()
        }
        Err(err) => (StatusCode::BAD_REQUEST, Json(json!({"error":err.message}))).into_response(),
    }
}

async fn notify(
    state: Arc<ControlState>,
    client: reqwest::Client,
    url: url::Url,
    origin: Option<String>,
) {
    let mut sent = std::collections::HashSet::new();
    loop {
        tokio::time::sleep(Duration::from_secs(15)).await;
        let req = RequestEnvelope {
            version: 1,
            request_id: "notify".into(),
            method: "servers.list".into(),
            params: json!({}),
        };
        let Ok(Value::Array(rows)) = handlers::dispatch(&state, &req).await else {
            continue;
        };
        sent.retain(|key: &String| {
            rows.iter().any(|r| {
                r["id"] == *key
                    && (r["status"] == "auth_required" || r["status"] == "authenticating")
            })
        });
        for row in rows {
            let Some(id) = row["id"].as_str() else {
                continue;
            };
            if row["status"] != "auth_required" || sent.contains(id) {
                continue;
            }
            let link = origin.as_ref().and_then(|base| {
                let mut u = url::Url::parse(base).ok()?;
                u.path_segments_mut()
                    .ok()?
                    .push("auth")
                    .push(row["server_id"].as_str()?);
                u.query_pairs_mut()
                    .append_pair("space", row["space_id"].as_str()?);
                Some(u.to_string())
            });
            let body = json!({"event":"auth_required","server_id":row["server_id"],"space_id":row["space_id"],"url":link});
            if client
                .post(url.clone())
                .json(&body)
                .send()
                .await
                .is_ok_and(|r| r.status().is_success())
            {
                sent.insert(id.to_owned());
            } else {
                tracing::warn!("Auth webhook delivery failed");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{admin_default_host, is_lan_host, valid_admin_origin, valid_origin};

    #[test]
    fn is_lan_host_rejects_link_local() {
        assert!(!is_lan_host("169.254.169.254"));
        assert!(!is_lan_host("169.254.0.1"));
        assert!(!is_lan_host("fe80::1"));
        assert!(!is_lan_host("[fe80::1]"));
        assert!(valid_admin_origin("http://169.254.169.254").is_err());
        assert!(valid_admin_origin("http://[fe80::1]:45820").is_err());
        assert!(is_lan_host("127.0.0.1"));
        assert!(is_lan_host("192.168.1.20"));
        assert!(is_lan_host("100.64.0.10"));
        assert!(is_lan_host("::1"));
        assert!(is_lan_host("fd00::1"));
    }

    #[test]
    fn admin_origin_allows_https_loopback_and_lan_only() {
        assert!(valid_admin_origin("https://mcp.example.com").is_ok());
        assert!(valid_admin_origin("http://127.0.0.1:45820").is_ok());
        assert!(valid_admin_origin("http://localhost:45820").is_ok());
        assert!(valid_admin_origin("http://192.168.1.20:45820").is_ok());
        assert!(valid_admin_origin("http://10.0.0.5:45820").is_ok());
        assert!(valid_admin_origin("http://172.16.4.2:45820").is_ok());
        assert!(valid_admin_origin("http://100.64.0.10:45820").is_ok());
        assert!(valid_admin_origin("http://truenas.local:45820").is_ok());
        assert!(valid_admin_origin("http://truenas:45820").is_ok());

        // Plain HTTP on public origins must be rejected
        assert!(valid_admin_origin("http://example.com:45820").is_err());
        assert!(valid_admin_origin("http://8.8.8.8:45820").is_err());
        assert!(valid_admin_origin("https://user:pass@mcp.example.com").is_err());

        // Webhook / OAuth redirect validator stays strict (HTTPS or loopback only)
        assert!(valid_origin("http://192.168.1.20:45820").is_err());
        assert!(valid_origin("https://mcp.example.com").is_ok());
        assert!(valid_origin("http://127.0.0.1:45820").is_ok());
    }

    #[test]
    fn admin_default_host_maps_unspecified_to_loopback() {
        assert_eq!(admin_default_host("0.0.0.0"), "127.0.0.1");
        assert_eq!(admin_default_host("::"), "[::1]");
        assert_eq!(admin_default_host("192.168.1.10"), "192.168.1.10");
        assert_eq!(admin_default_host("127.0.0.1"), "127.0.0.1");
    }
}
