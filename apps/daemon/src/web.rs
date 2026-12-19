//! Opt-in administrator listener. Never shares the client-facing MCP router.
use crate::control::{handlers, ControlState};
use anyhow::{ensure, Context, Result};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use mcpmux_control::RequestEnvelope;
use mcpmux_gateway::{server::LivePolicy, ConnectionResult, OAuthCallback, ServerKey};
use serde_json::{json, Value};
use std::{env, sync::Arc, time::Duration};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

mod accounts;
mod manage;
use mcpmux_gateway::services::{ApprovalBroker, ApprovalRequest};
type Pending = Arc<std::sync::Mutex<Vec<ApprovalRequest>>>;
struct Admin {
    pending: Pending,
    broker: Arc<ApprovalBroker>,
    lock: tokio::sync::Mutex<()>,
    control: Arc<ControlState>,
    policy: LivePolicy,
    token: Zeroizing<String>,
    origin: String,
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
    ensure!(
        env::var("MCPMUX_WEB_CALLBACK").as_deref() != Ok("1")
            || env::var_os("MCPMUX_ADMIN_TOKEN_FILE").is_some(),
        "MCPMUX_WEB_CALLBACK requires MCPMUX_ADMIN_TOKEN_FILE"
    );
    if let Some(path) = env::var_os("MCPMUX_ADMIN_TOKEN_FILE") {
        let raw =
            Zeroizing::new(std::fs::read_to_string(path).context("reading administrator token")?);
        let token = Zeroizing::new(raw.trim().to_owned());
        ensure!(
            token.len() >= 32 && token.bytes().all(|b| b.is_ascii_graphic()),
            "use an administrator token of at least 32 printable characters"
        );
        let port: u16 = env::var("MCPMUX_ADMIN_PORT")
            .unwrap_or_else(|_| "45820".into())
            .parse()?;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
        let base = env::var("MCPMUX_ADMIN_ORIGIN").unwrap_or_else(|_| {
            format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port())
        });
        ensure!(
            valid_origin(&base)?.origin().ascii_serialization() == base,
            "set MCPMUX_ADMIN_ORIGIN to a bare origin"
        );
        if env::var("MCPMUX_WEB_CALLBACK").as_deref() == Ok("1") {
            let _ = control
                .pool_service
                .oauth_manager()
                .web_redirect
                .set(format!("{base}/oauth2redirect"));
        }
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
            lock: Default::default(),
            control: control.clone(),
            policy,
            token,
            origin: base,
        });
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
                        include_str!("web/app.js"),
                    )
                }),
            )
            .route(
                "/app.css",
                get(|| async { ([("content-type", "text/css")], include_str!("web/app.css")) }),
            )
            .route("/oauth2redirect", get(callback))
            .route(
                "/callback.js",
                get(|| async {
                    (
                        [("content-type", "text/javascript")],
                        include_str!("web/callback.js"),
                    )
                }),
            )
            .route("/api/{method}", post(api))
            .layer(axum::middleware::map_response(secure))
            .with_state(admin);
        tracing::info!(address=%listener.local_addr()?, "Management listener ready");
        tokio::spawn(async move {
            if axum::serve(listener, app).await.is_err() {
                tracing::error!("Management server stopped");
            }
        });
    }
    if let Ok(raw) = env::var("MCPMUX_AUTH_WEBHOOK") {
        let url = valid_origin(&raw).map_err(|_| anyhow::anyhow!("invalid webhook URL"))?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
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
    use mcpmux_gateway::ConnectionStatus;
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
            "McpMux could not finish connecting. Return to the console to review the server and retry."),
        Err(_) => result_page(StatusCode::OK, "Still connecting",
            "You can close this tab. The original console will keep checking the connection."),
    }
}

// Web-managed installs in the default space also get individual routes.
async fn refresh_routes(admin: &Admin) -> Result<()> {
    let _guard = admin.lock.lock().await;
    let repos = &admin.control.runtime.repositories;
    let space = repos
        .space
        .get_default()
        .await?
        .context("no default space")?
        .id;
    let rows = repos
        .installed_server
        .list_for_space(&space.to_string())
        .await?;
    let mut policy = admin.policy.write().expect("gateway policy");
    let managed = policy.managed_ids.clone();
    policy.endpoints.retain(|id, _| managed.contains(id));
    for row in rows {
        let id = row.server_id;
        if !matches!(id.as_str(), "" | "." | "..")
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            policy.endpoints.entry(id).or_insert(space);
        }
    }
    Ok(())
}

async fn api(
    State(admin): State<Arc<Admin>>,
    Path(method): Path<String>,
    headers: HeaderMap,
    Json(params): Json<Value>,
) -> Response {
    let token = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or_default();
    if !bool::from(token.as_bytes().ct_eq(admin.token.as_bytes()))
        || headers
            .get("origin")
            .is_some_and(|v| v.as_bytes() != admin.origin.as_bytes())
    {
        return StatusCode::UNAUTHORIZED.into_response();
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
        let policy = admin.policy.read().expect("gateway policy");
        return Json(
            json!({"portals":policy.portals,"bindings":policy.bindings,"managed":policy.managed_ids,"servers":policy.endpoints,"clients":policy.clients,"limits":policy.limits}),
        )
        .into_response();
    }
    if params.get("include_secrets").is_some_and(|x| x != false) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let req = RequestEnvelope {
        version: 1,
        request_id: "admin".into(),
        method,
        params,
    };
    match handlers::dispatch(&admin.control, &req).await {
        Ok(value) => Json(value).into_response(),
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
