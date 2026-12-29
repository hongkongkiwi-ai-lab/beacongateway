//! Host-mediated WASI HTTP outgoing handler with per-plugin host allowlist,
//! SSRF IP blocking, and host-side secret header injection.

use crate::policy::{is_blocked_ip, validate_outgoing_url};
use beacongw_core::WasmCapabilities;
use http::header::{HeaderName, HeaderValue};
use http_body_util::{BodyExt, Full};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::lookup_host;
use url::Url;
use wasmtime::StoreLimits;
use wasmtime_wasi::{ResourceTable, WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};
use wasmtime_wasi_http::bindings::http::types::ErrorCode;
use wasmtime_wasi_http::body::HyperOutgoingBody;
use wasmtime_wasi_http::types::{
    HostFutureIncomingResponse, IncomingResponse, OutgoingRequestConfig,
};
use wasmtime_wasi_http::{HttpResult, WasiHttpCtx, WasiHttpView};

/// Per-instance WASI + HTTP + StoreLimits host state.
pub struct WasmHostState {
    pub wasi: WasiCtx,
    pub http: WasiHttpCtx,
    pub table: ResourceTable,
    pub limits: StoreLimits,
    pub capabilities: Arc<WasmCapabilities>,
    pub reqwest_client: reqwest::Client,
}

impl WasmHostState {
    /// Construct a deny-by-default host state from `WasmCapabilities` and explicit env vars.
    pub fn new(
        env: &std::collections::HashMap<String, String>,
        capabilities: Arc<WasmCapabilities>,
        wasi_customizer: impl FnOnce(&mut WasiCtxBuilder),
    ) -> Result<Self, crate::policy::WasmError> {
        let mut builder = WasiCtxBuilder::new();
        for (k, v) in env {
            builder.env(k, v);
        }

        // Only mount explicitly configured preopened directories (default: none).
        for dir in &capabilities.preopened_dirs {
            let dir_perms = if dir.writable {
                wasmtime_wasi::DirPerms::all()
            } else {
                wasmtime_wasi::DirPerms::READ
            };
            let file_perms = if dir.writable {
                wasmtime_wasi::FilePerms::all()
            } else {
                wasmtime_wasi::FilePerms::READ
            };
            builder
                .preopened_dir(&dir.host_path, &dir.guest_path, dir_perms, file_perms)
                .map_err(|e| {
                    crate::policy::WasmError::CapabilityDenied(format!(
                        "failed to preopen '{}' -> '{}': {}",
                        dir.host_path.display(),
                        dir.guest_path,
                        e
                    ))
                })?;
        }

        wasi_customizer(&mut builder);

        let limits = crate::policy::build_store_limits(&capabilities);
        let reqwest_client = beacongw_core::proxy::apply_proxy(
            reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()),
        )
        .map_err(|e| {
            crate::policy::WasmError::Execution(format!("invalid proxy configuration: {e}"))
        })?
        .build()
        .map_err(|e| {
            crate::policy::WasmError::Execution(format!("failed to build HTTP client: {e}"))
        })?;

        Ok(Self {
            wasi: builder.build(),
            http: WasiHttpCtx::new(),
            table: ResourceTable::new(),
            limits,
            capabilities,
            reqwest_client,
        })
    }
}

impl WasiView for WasmHostState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl WasiHttpView for WasmHostState {
    fn ctx(&mut self) -> &mut WasiHttpCtx {
        &mut self.http
    }

    fn table(&mut self) -> &mut ResourceTable {
        &mut self.table
    }

    fn send_request(
        &mut self,
        request: http::Request<HyperOutgoingBody>,
        config: OutgoingRequestConfig,
    ) -> HttpResult<HostFutureIncomingResponse> {
        let caps = Arc::clone(&self.capabilities);
        let client = self.reqwest_client.clone();

        let handle = wasmtime_wasi::runtime::spawn(async move {
            let result = execute_policy_checked_request(request, config, &caps, &client).await;
            Ok(result)
        });

        Ok(HostFutureIncomingResponse::pending(handle))
    }
}

async fn execute_policy_checked_request(
    mut request: http::Request<HyperOutgoingBody>,
    config: OutgoingRequestConfig,
    caps: &WasmCapabilities,
    client: &reqwest::Client,
) -> Result<IncomingResponse, ErrorCode> {
    let scheme = if config.use_tls { "https" } else { "http" };
    let authority = request
        .uri()
        .authority()
        .map(|a| a.as_str().to_string())
        .ok_or(ErrorCode::HttpRequestUriInvalid)?;
    let path_and_query = request
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("/");

    let full_url_str = format!("{}://{}{}", scheme, authority, path_and_query);
    let url = Url::parse(&full_url_str).map_err(|_| ErrorCode::HttpRequestUriInvalid)?;

    // 1. Enforce host allowlist and static SSRF checks.
    if let Err(e) = validate_outgoing_url(&url, &caps.allowed_hosts) {
        tracing::warn!(url = %url, error = %e, "WASM outgoing HTTP request denied by policy");
        return Err(ErrorCode::HttpRequestDenied);
    }

    // 2. Post-DNS SSRF check: resolve the host and ensure no resolved IP is private/loopback.
    let host = url.host_str().ok_or(ErrorCode::HttpRequestUriInvalid)?;
    let port = url.port_or_known_default().unwrap_or(443);
    let addrs: Vec<SocketAddr> = lookup_host((host, port))
        .await
        .map_err(|_| {
            ErrorCode::DnsError(wasmtime_wasi_http::bindings::http::types::DnsErrorPayload {
                rcode: None,
                info_code: None,
            })
        })?
        .collect();

    if addrs.is_empty() || addrs.iter().any(|a| is_blocked_ip(a.ip())) {
        tracing::warn!(host = %host, "WASM outgoing HTTP request blocked after DNS resolution (SSRF)");
        return Err(ErrorCode::HttpRequestDenied);
    }

    // 3. Host-side secret injection: attach configured headers for this host.
    let host_lower = host.trim_end_matches('.').to_ascii_lowercase();
    for (configured_host, headers) in &caps.host_headers {
        if configured_host
            .trim()
            .trim_end_matches('.')
            .to_ascii_lowercase()
            == host_lower
        {
            for (k, v) in headers {
                if let (Ok(name), Ok(val)) = (
                    HeaderName::from_bytes(k.as_bytes()),
                    HeaderValue::from_str(v),
                ) {
                    request.headers_mut().insert(name, val);
                }
            }
        }
    }

    // 4. Collect outgoing body bytes and forward via reqwest.
    let method = reqwest::Method::from_bytes(request.method().as_str().as_bytes())
        .map_err(|_| ErrorCode::HttpRequestMethodInvalid)?;
    let headers = request.headers().clone();
    let body_bytes = request
        .into_body()
        .collect()
        .await
        .map_err(|_| ErrorCode::HttpRequestBodySize(None))?
        .to_bytes();

    let mut req_builder = client
        .request(method, url)
        .timeout(config.connect_timeout.max(config.first_byte_timeout))
        .body(body_bytes);

    for (name, val) in headers.iter() {
        if name != http::header::HOST {
            req_builder = req_builder.header(name.as_str(), val.as_bytes());
        }
    }

    let resp = req_builder.send().await.map_err(|e| {
        if e.is_timeout() {
            ErrorCode::ConnectionTimeout
        } else {
            ErrorCode::ConnectionRefused
        }
    })?;

    let status = resp.status();
    let mut http_resp = http::Response::builder().status(status.as_u16());
    for (k, v) in resp.headers() {
        http_resp = http_resp.header(k.as_str(), v.as_bytes());
    }
    let resp_bytes = resp
        .bytes()
        .await
        .map_err(|_| ErrorCode::HttpResponseBodySize(None))?;

    let body = Full::new(resp_bytes)
        .map_err(|never| match never {})
        .boxed();

    let built = http_resp
        .body(body)
        .map_err(|_| ErrorCode::InternalError(Some("failed to build HTTP response".into())))?;

    Ok(IncomingResponse {
        resp: built,
        worker: None,
        between_bytes_timeout: config.between_bytes_timeout,
    })
}
