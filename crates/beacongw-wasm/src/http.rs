//! Host-mediated WASI HTTP outgoing handler with per-plugin host allowlist,
//! SSRF IP blocking, and host-side secret header injection.

use crate::policy::{is_blocked_ip, validate_outgoing_url};
use beacongw_core::WasmCapabilities;
use bytes::Bytes;
use http::header::{HeaderName, HeaderValue};
use http_body_util::{BodyExt, Full, Limited};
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

/// Maximum outgoing request body size accepted from a WASM guest (10 MiB).
const MAX_REQUEST_BODY_BYTES: usize = 10 * 1024 * 1024;
/// Maximum incoming upstream HTTP response body size buffered for a WASM guest (16 MiB).
const MAX_RESPONSE_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Custom `reqwest` DNS resolver that validates every resolved IP against
/// `is_blocked_ip` at connect time to prevent DNS-rebinding SSRF attacks.
struct WasmPublicAddressResolver;

impl reqwest::dns::Resolve for WasmPublicAddressResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = lookup_host((host.as_str(), 0)).await?.collect();
            if addrs.is_empty() || addrs.iter().any(|a| is_blocked_ip(a.ip())) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("host '{host}' resolved to a blocked address"),
                )
                .into());
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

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
        // Disable proxies so outbound WASM requests cannot bypass SSRF checks via HTTP(S)_PROXY,
        // and attach a connect-time DNS resolver that blocks private/reserved IPs (DNS rebinding).
        let reqwest_client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .dns_resolver(Arc::new(WasmPublicAddressResolver))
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

    // 3. Host-side secret injection: attach configured headers for this host (HTTPS only).
    inject_host_headers(scheme, host, caps, request.headers_mut());

    // 4. Collect outgoing body bytes (bounded) and forward via reqwest.
    let method = reqwest::Method::from_bytes(request.method().as_str().as_bytes())
        .map_err(|_| ErrorCode::HttpRequestMethodInvalid)?;
    let headers = request.headers().clone();
    let body_bytes = Limited::new(request.into_body(), MAX_REQUEST_BODY_BYTES)
        .collect()
        .await
        .map_err(|_| ErrorCode::HttpRequestBodySize(Some(MAX_REQUEST_BODY_BYTES as u64)))?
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

    let mut resp = req_builder.send().await.map_err(|e| {
        if e.is_timeout() {
            ErrorCode::ConnectionTimeout
        } else {
            ErrorCode::ConnectionRefused
        }
    })?;

    if let Some(len) = resp.content_length() {
        if len > MAX_RESPONSE_BODY_BYTES as u64 {
            return Err(ErrorCode::HttpResponseBodySize(Some(
                MAX_RESPONSE_BODY_BYTES as u64,
            )));
        }
    }

    let status = resp.status();
    let mut http_resp = http::Response::builder().status(status.as_u16());
    for (k, v) in resp.headers() {
        http_resp = http_resp.header(k.as_str(), v.as_bytes());
    }

    let mut resp_buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|_| ErrorCode::HttpResponseBodySize(None))?
    {
        if resp_buf.len().saturating_add(chunk.len()) > MAX_RESPONSE_BODY_BYTES {
            return Err(ErrorCode::HttpResponseBodySize(Some(
                MAX_RESPONSE_BODY_BYTES as u64,
            )));
        }
        resp_buf.extend_from_slice(&chunk);
    }

    let body = Full::new(Bytes::from(resp_buf))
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

/// Inject host-configured secret headers into `headers` only when `scheme == "https"`.
fn inject_host_headers(
    scheme: &str,
    host: &str,
    caps: &WasmCapabilities,
    headers: &mut http::HeaderMap,
) {
    let host_lower = host.trim_end_matches('.').to_ascii_lowercase();
    for (configured_host, configured_headers) in &caps.host_headers {
        if configured_host
            .trim()
            .trim_end_matches('.')
            .to_ascii_lowercase()
            == host_lower
        {
            if scheme != "https" {
                tracing::warn!(
                    host = %host,
                    scheme = %scheme,
                    "Refusing to inject host_headers over non-HTTPS scheme"
                );
                return;
            }
            for (k, v) in configured_headers {
                if let (Ok(name), Ok(val)) = (
                    HeaderName::from_bytes(k.as_bytes()),
                    HeaderValue::from_str(v),
                ) {
                    headers.insert(name, val);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn host_headers_injected_only_over_https() {
        let mut caps = WasmCapabilities::default();
        caps.host_headers.insert(
            "api.example.com".to_string(),
            HashMap::from([(
                "authorization".to_string(),
                "Bearer secret-token".to_string(),
            )]),
        );

        let mut http_headers = http::HeaderMap::new();
        inject_host_headers("http", "api.example.com", &caps, &mut http_headers);
        assert!(
            http_headers.get("authorization").is_none(),
            "host_headers must not be injected over plaintext http://"
        );

        let mut https_headers = http::HeaderMap::new();
        inject_host_headers("https", "api.example.com", &caps, &mut https_headers);
        assert_eq!(
            https_headers
                .get("authorization")
                .and_then(|v| v.to_str().ok()),
            Some("Bearer secret-token")
        );
    }
}
