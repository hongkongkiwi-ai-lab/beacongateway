//! HTTP Request/Response Logging Middleware
//!
//! Centralized logging with trace IDs for request correlation.
//! Uses TraceContext for consistent, non-repetitive logging.

use axum::{
    body::{Body, Bytes, HttpBody},
    extract::Request,
    http::{header, StatusCode},
    middleware::Next,
    response::Response,
};
use http_body_util::{BodyExt, StreamBody};
use std::collections::VecDeque;
use tracing::{debug, warn, Instrument};

use crate::logging::{RequestSpan, TraceContext};

/// Maximum body size to log (1MB)
const MAX_BODY_LOG_SIZE: usize = 1024 * 1024;
/// Maximum non-MCP response body size buffered for DEBUG logging.
const MAX_NON_MCP_RESPONSE_LOG_SIZE: usize = 1000;

/// Paths that should have bodies redacted (contain sensitive data)
const SENSITIVE_PATHS: &[&str] = &["/oauth/token", "/oauth/register"];

/// Paths that should skip body logging (too large or not useful)
const SKIP_BODY_PATHS: &[&str] = &["/oauth/authorize", "/oauth/consent"];

/// Headers that should be redacted
const SENSITIVE_HEADERS: &[&str] = &["authorization", "cookie", "set-cookie", "x-api-key"];

/// Check if a path contains sensitive data
pub fn is_sensitive_path(path: &str) -> bool {
    SENSITIVE_PATHS.iter().any(|p| path.contains(p))
}

/// Check if a path should skip body logging
fn should_skip_body(path: &str) -> bool {
    SKIP_BODY_PATHS.iter().any(|p| path.contains(p))
}

/// Redact sensitive headers (compact format for DEBUG)
fn redact_headers_compact(headers: &axum::http::HeaderMap) -> String {
    headers
        .iter()
        .filter(|(name, _)| {
            // Only include important headers for debugging
            let n = name.as_str().to_lowercase();
            matches!(
                n.as_str(),
                "content-type"
                    | "accept"
                    | "user-agent"
                    | "mcp-session-id"
                    | "mcp-protocol-version"
                    | "last-event-id"
            )
        })
        .map(|(name, value)| {
            let name_lower = name.as_str().to_lowercase();
            if SENSITIVE_HEADERS.contains(&name_lower.as_str()) {
                format!("{}=[REDACTED]", name)
            } else if name_lower == "mcp-session-id" {
                // The session id is the only thing tying a request to a session.
                let id = value.to_str().unwrap_or_default();
                format!("{}={}", name, beacongw_core::log_redact::id_for_log(id))
            } else {
                format!("{}={:?}", name, value)
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Format bytes as string - compact version
pub fn format_body(bytes: &[u8], redact: bool) -> String {
    if redact {
        return "[REDACTED]".to_string();
    }

    if bytes.is_empty() {
        return "[empty]".to_string();
    }

    if bytes.len() > MAX_BODY_LOG_SIZE {
        return format!("[{} bytes]", bytes.len());
    }

    // Try to parse as UTF-8
    match std::str::from_utf8(bytes) {
        Ok(text) => {
            // For JSON, extract just the method for MCP requests
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(text) {
                if let Some(method) = json.get("method").and_then(|m| m.as_str()) {
                    return method.to_string();
                }
                // Compact JSON for other cases
                return serde_json::to_string(&json).unwrap_or_else(|_| text.to_string());
            }
            // Truncate long text safely at a UTF-8 char boundary
            if text.len() > 200 {
                format!(
                    "{}...",
                    crate::logging::trace_context::truncate_utf8(text, 200)
                )
            } else {
                text.to_string()
            }
        }
        Err(_) => format!("[binary: {} bytes]", bytes.len()),
    }
}

/// Format MCP response body - summarizes the response content
fn format_mcp_response(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let json: serde_json::Value = serde_json::from_str(text).ok()?;

    // Check for error response
    if let Some(error) = json.get("error") {
        let code = error.get("code").and_then(|c| c.as_i64()).unwrap_or(0);
        let message = error
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("unknown");
        return Some(format!("error: {} ({})", message, code));
    }

    // Check for result
    if let Some(result) = json.get("result") {
        // Summarize common result types
        if let Some(tools) = result.get("tools").and_then(|t| t.as_array()) {
            return Some(format!("tools: {}", tools.len()));
        }
        if let Some(resources) = result.get("resources").and_then(|r| r.as_array()) {
            return Some(format!("resources: {}", resources.len()));
        }
        if let Some(prompts) = result.get("prompts").and_then(|p| p.as_array()) {
            return Some(format!("prompts: {}", prompts.len()));
        }
        if let Some(content) = result.get("content").and_then(|c| c.as_array()) {
            let types: Vec<&str> = content
                .iter()
                .filter_map(|c| c.get("type").and_then(|t| t.as_str()))
                .collect();
            return Some(format!(
                "content: {} items [{}]",
                content.len(),
                types.join(", ")
            ));
        }
        // For initialize response
        if result.get("protocolVersion").is_some() {
            let version = result
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("?");
            let name = result
                .get("serverInfo")
                .and_then(|s| s.get("name"))
                .and_then(|n| n.as_str())
                .unwrap_or("?");
            return Some(format!("initialized: {} ({})", name, version));
        }
        // Generic result
        if result.is_object() {
            let keys: Vec<&str> = result
                .as_object()
                .unwrap()
                .keys()
                .map(|k| k.as_str())
                .collect();
            if keys.is_empty() {
                return Some("ok".to_string());
            }
            return Some(format!("result: {{{}}}", keys.join(", ")));
        }
        return Some("ok".to_string());
    }

    // No result or error - likely a notification response (202)
    None
}

/// Extract MCP method from JSON-RPC body
pub fn extract_mcp_method(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let json: serde_json::Value = serde_json::from_str(text).ok()?;
    json.get("method")
        .and_then(|m| m.as_str())
        .map(String::from)
}

/// Result of bounded response body inspection for DEBUG logging.
enum BoundedResponseBody {
    /// Entire body fit within `max_bytes` and was buffered for logging.
    Buffered { bytes: Bytes, response: Response },
    /// Body exceeded `max_bytes` (via `Content-Length`, `size_hint`, or while streaming)
    /// and is streamed through without buffering the remainder.
    Passthrough { response: Response },
}

/// Inspect a response body up to `max_bytes` without risking unbounded memory growth.
///
/// If the response advertises a size above `max_bytes` (via `Content-Length` or
/// `HttpBody::size_hint`), the response is returned immediately untouched with zero
/// buffering. Otherwise frames are read up to `max_bytes`; if the body exceeds the
/// limit mid-stream, buffering stops immediately and the already-read frames are
/// seamlessly replayed ahead of the remaining live body stream.
async fn collect_response_body_bounded(
    response: Response,
    max_bytes: usize,
) -> Result<BoundedResponseBody, axum::Error> {
    if let Some(content_len) = response
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
    {
        if content_len > max_bytes as u64 {
            return Ok(BoundedResponseBody::Passthrough { response });
        }
    }

    if response.body().size_hint().lower() > max_bytes as u64 {
        return Ok(BoundedResponseBody::Passthrough { response });
    }

    let (parts, mut body) = response.into_parts();
    let mut buffered_frames = VecDeque::new();
    let mut total_bytes: usize = 0;
    let mut has_trailers = false;

    while let Some(frame_result) = body.frame().await {
        let frame = frame_result?;
        if let Some(data) = frame.data_ref() {
            if total_bytes.saturating_add(data.len()) > max_bytes {
                buffered_frames.push_back(frame);
                let stream = Box::pin(futures::stream::unfold(
                    (buffered_frames, body),
                    |(mut buffered, mut remaining)| async move {
                        if let Some(next_frame) = buffered.pop_front() {
                            return Some((Ok(next_frame), (buffered, remaining)));
                        }
                        let next_frame = remaining.frame().await?;
                        Some((next_frame, (buffered, remaining)))
                    },
                ));
                let replay_body = Body::new(StreamBody::new(stream));
                return Ok(BoundedResponseBody::Passthrough {
                    response: Response::from_parts(parts, replay_body),
                });
            }
            total_bytes += data.len();
        } else {
            has_trailers = true;
        }
        buffered_frames.push_back(frame);
    }

    let mut data = Vec::with_capacity(total_bytes);
    for frame in &buffered_frames {
        if let Some(chunk) = frame.data_ref() {
            data.extend_from_slice(chunk);
        }
    }
    let bytes = Bytes::from(data);

    let body = if has_trailers {
        let stream = Box::pin(futures::stream::iter(
            buffered_frames.into_iter().map(Ok::<_, axum::Error>),
        ));
        Body::new(StreamBody::new(stream))
    } else {
        Body::from(bytes.clone())
    };

    Ok(BoundedResponseBody::Buffered {
        bytes,
        response: Response::from_parts(parts, body),
    })
}

/// Logging middleware for requests and responses
///
/// Largest request body accepted on routes other than `/mcp`.
pub const MAX_NON_MCP_REQUEST_BODY: usize = 1024 * 1024;

/// Check whether a request path is an MCP endpoint (`/mcp`, `/mcp/...`, or `.../mcp`
/// such as `/portals/{id}/mcp` and `/servers/{id}/mcp`).
fn is_mcp_path(path: &str) -> bool {
    path == "/mcp" || path.starts_with("/mcp/") || path.ends_with("/mcp")
}

/// Generates a trace_id and logs a single entry/exit line per request.
pub async fn http_logging_middleware(request: Request, next: Next) -> Result<Response, StatusCode> {
    let method = request.method().to_string();
    let uri = request.uri().clone();
    let path = uri.path().to_string();
    let headers = request.headers().clone();
    let is_sensitive = is_sensitive_path(&path);

    // Create trace context
    let ctx = TraceContext::new(&method, &path);

    // For MCP routes, capture response body for logging only when DEBUG logging is enabled.
    // `/mcp/…` and `…/mcp` (e.g. `/portals/{id}/mcp`, `/servers/{id}/mcp`) count too:
    // their bodies are capped by the MCP middleware, not here.
    if is_mcp_path(&path) {
        // Create span for this request
        let span = RequestSpan::enter(&ctx);

        // Store trace_id in request extensions for downstream use
        let mut request = request;
        request.extensions_mut().insert(ctx.clone());

        async move {
            // Minimal header logging at DEBUG level
            debug!(
                trace_id = %ctx.trace_id,
                headers = %redact_headers_compact(&headers),
                "MCP request"
            );

            let response = next.run(request).await;
            let status = response.status().as_u16();

            // Check if this is a streaming response (SSE) — NEVER buffer these.
            // SSE responses have Content-Type: text/event-stream and are infinite
            // streams. Calling body.collect() would block forever, preventing VS Code
            // from receiving any SSE events (notifications, keep-alive pings).
            let is_streaming = response
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|ct| ct.contains("text/event-stream"));

            if is_streaming || !tracing::enabled!(tracing::Level::DEBUG) {
                // Stream response through untouched (zero buffering, zero OOM risk)
                RequestSpan::log_exit(&ctx, status, None);
                return Ok(response);
            }

            // When DEBUG logging is enabled, bound response body collection to MAX_BODY_LOG_SIZE
            // so large payloads (screenshots, file outputs) can never OOM the gateway.
            match collect_response_body_bounded(response, MAX_BODY_LOG_SIZE).await {
                Ok(BoundedResponseBody::Buffered { bytes, response }) => {
                    if let Some(summary) = format_mcp_response(&bytes) {
                        debug!(
                            trace_id = %ctx.trace_id,
                            response = %summary,
                            "MCP response"
                        );
                    }
                    RequestSpan::log_exit(&ctx, status, None);
                    Ok(response)
                }
                Ok(BoundedResponseBody::Passthrough { response }) => {
                    debug!(
                        trace_id = %ctx.trace_id,
                        limit_bytes = MAX_BODY_LOG_SIZE,
                        "MCP response body exceeded debug logging limit; streaming untouched"
                    );
                    RequestSpan::log_exit(&ctx, status, None);
                    Ok(response)
                }
                Err(e) => {
                    warn!(trace_id = %ctx.trace_id, "Failed to read response body: {}", e);
                    Err(StatusCode::INTERNAL_SERVER_ERROR)
                }
            }
        }
        .instrument(span)
        .await
    } else {
        // Non-MCP routes: full request/response logging
        let span = RequestSpan::enter(&ctx);

        async move {
            // Log entry
            RequestSpan::log_entry(&ctx);

            // Extract and log request body for non-MCP routes. Read before
            // any auth, so it is capped: these routes (OAuth, health) only
            // ever take small bodies.
            let (parts, body) = request.into_parts();
            let body_bytes = match axum::body::to_bytes(body, MAX_NON_MCP_REQUEST_BODY).await {
                Ok(bytes) => bytes,
                Err(e) => {
                    let too_large = std::error::Error::source(&e)
                        .is_some_and(|s| s.is::<http_body_util::LengthLimitError>());
                    warn!(trace_id = %ctx.trace_id, "Failed to read request body: {}", e);
                    return Err(if too_large {
                        StatusCode::PAYLOAD_TOO_LARGE
                    } else {
                        StatusCode::INTERNAL_SERVER_ERROR
                    });
                }
            };

            if !should_skip_body(&path) && !body_bytes.is_empty() {
                debug!(
                    trace_id = %ctx.trace_id,
                    body = %format_body(&body_bytes, is_sensitive),
                    "Request body"
                );
            }

            // Reconstruct request with body
            let request = Request::from_parts(parts, Body::from(body_bytes));

            // Call next middleware/handler
            let response = next.run(request).await;
            let status = response.status();

            // Skip buffering response bodies for SSE streams, skipped paths, or when DEBUG logging is disabled.
            let is_streaming = response
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|ct| ct.contains("text/event-stream"));
            if is_streaming || should_skip_body(&path) || !tracing::enabled!(tracing::Level::DEBUG)
            {
                RequestSpan::log_exit(&ctx, status.as_u16(), None);
                return Ok(response);
            }

            // Bound response body collection for DEBUG logging.
            match collect_response_body_bounded(response, MAX_NON_MCP_RESPONSE_LOG_SIZE).await {
                Ok(BoundedResponseBody::Buffered { bytes, response }) => {
                    if !bytes.is_empty() && bytes.len() < MAX_NON_MCP_RESPONSE_LOG_SIZE {
                        debug!(
                            trace_id = %ctx.trace_id,
                            body = %format_body(&bytes, is_sensitive),
                            "Response body"
                        );
                    }
                    RequestSpan::log_exit(&ctx, status.as_u16(), None);
                    Ok(response)
                }
                Ok(BoundedResponseBody::Passthrough { response }) => {
                    RequestSpan::log_exit(&ctx, status.as_u16(), None);
                    Ok(response)
                }
                Err(e) => {
                    warn!(trace_id = %ctx.trace_id, "Failed to read response body: {}", e);
                    Err(StatusCode::INTERNAL_SERVER_ERROR)
                }
            }
        }
        .instrument(span)
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_log_shortens_the_session_id() {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("mcp-session-id", "0123456789abcdef0123".parse().unwrap());
        headers.insert("authorization", "Bearer secret".parse().unwrap());
        let logged = redact_headers_compact(&headers);
        assert!(logged.contains("mcp-session-id=01234567…"), "{logged}");
        assert!(!logged.contains("0123456789abcdef"));
        assert!(!logged.contains("secret"));
    }

    #[test]
    fn test_is_sensitive_path() {
        assert!(is_sensitive_path("/oauth/token"));
        assert!(is_sensitive_path("/api/oauth/token"));
        assert!(is_sensitive_path("/oauth/register"));
        assert!(!is_sensitive_path("/oauth/authorize"));
        assert!(!is_sensitive_path("/health"));
    }

    #[test]
    fn test_format_body() {
        // Empty
        assert_eq!(format_body(&[], false), "[empty]");

        // JSON with method
        let json = br#"{"method":"tools/list","jsonrpc":"2.0"}"#;
        assert_eq!(format_body(json, false), "tools/list");

        // Redacted
        assert!(format_body(json, true).contains("REDACTED"));

        // Binary
        let binary = &[0x00, 0x01, 0xFF];
        assert!(format_body(binary, false).contains("binary"));
    }

    #[test]
    fn test_extract_mcp_method() {
        let body = br#"{"method":"tools/call","params":{},"jsonrpc":"2.0","id":1}"#;
        assert_eq!(extract_mcp_method(body), Some("tools/call".to_string()));

        let no_method = br#"{"result":{}}"#;
        assert_eq!(extract_mcp_method(no_method), None);
    }

    #[test]
    fn test_format_mcp_response() {
        // Tools list
        let tools = br#"{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"a"},{"name":"b"}]}}"#;
        assert_eq!(format_mcp_response(tools), Some("tools: 2".to_string()));

        // Resources list
        let resources = br#"{"jsonrpc":"2.0","id":1,"result":{"resources":[{"uri":"x"}]}}"#;
        assert_eq!(
            format_mcp_response(resources),
            Some("resources: 1".to_string())
        );

        // Error response
        let error =
            br#"{"jsonrpc":"2.0","id":1,"error":{"code":-32600,"message":"Invalid request"}}"#;
        assert_eq!(
            format_mcp_response(error),
            Some("error: Invalid request (-32600)".to_string())
        );

        // Empty result
        let empty = br#"{"jsonrpc":"2.0","id":1,"result":{}}"#;
        assert_eq!(format_mcp_response(empty), Some("ok".to_string()));

        // No result (notification ack)
        let no_result = br#"{}"#;
        assert_eq!(format_mcp_response(no_result), None);
    }

    struct LevelSubscriber(tracing::Level);

    impl tracing::Subscriber for LevelSubscriber {
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            *metadata.level() <= self.0
        }
        fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}
        fn event(&self, _event: &tracing::Event<'_>) {}
        fn enter(&self, _span: &tracing::span::Id) {}
        fn exit(&self, _span: &tracing::span::Id) {}
    }

    #[tokio::test]
    async fn test_mcp_response_passes_through_without_buffering_when_debug_disabled() {
        use axum::{middleware, routing::post, Router};
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        use tower::ServiceExt;
        use tracing::instrument::WithSubscriber;

        let polled_chunks = Arc::new(AtomicUsize::new(0));
        let polled_in_handler = Arc::clone(&polled_chunks);

        let app = Router::new()
            .route(
                "/mcp",
                post(move || {
                    let polled = Arc::clone(&polled_in_handler);
                    async move {
                        let stream = futures::stream::iter((0..4usize).map(move |i| {
                            polled.fetch_add(1, Ordering::SeqCst);
                            Ok::<_, std::io::Error>(Bytes::from(vec![b'a' + (i as u8); 512 * 1024]))
                        }));
                        Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from_stream(stream))
                            .unwrap()
                    }
                }),
            )
            .layer(middleware::from_fn(http_logging_middleware));

        let req = Request::builder()
            .method("POST")
            .uri("/mcp")
            .body(Body::empty())
            .unwrap();

        let response = app
            .oneshot(req)
            .with_subscriber(LevelSubscriber(tracing::Level::INFO))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        // Zero chunks pulled while inside the middleware when DEBUG is disabled.
        assert_eq!(polled_chunks.load(Ordering::SeqCst), 0);

        let collected = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(collected.len(), 4 * 512 * 1024);
        assert_eq!(polled_chunks.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn test_mcp_response_bounded_when_debug_enabled_content_length() {
        use axum::{middleware, routing::post, Router};
        use futures::StreamExt;
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        use tower::ServiceExt;
        use tracing::instrument::WithSubscriber;

        let total_len = MAX_BODY_LOG_SIZE + 64 * 1024;
        let polled_chunks = Arc::new(AtomicUsize::new(0));
        let polled_in_handler = Arc::clone(&polled_chunks);

        let app = Router::new()
            .route(
                "/mcp",
                post(move || {
                    let polled = Arc::clone(&polled_in_handler);
                    async move {
                        let stream = futures::stream::iter(vec![
                            Ok::<_, std::io::Error>(Bytes::from(vec![b'x'; MAX_BODY_LOG_SIZE])),
                            Ok::<_, std::io::Error>(Bytes::from(vec![b'y'; 64 * 1024])),
                        ])
                        .inspect(move |_| {
                            polled.fetch_add(1, Ordering::SeqCst);
                        });
                        Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_LENGTH, total_len.to_string())
                            .body(Body::from_stream(stream))
                            .unwrap()
                    }
                }),
            )
            .layer(middleware::from_fn(http_logging_middleware));

        let req = Request::builder()
            .method("POST")
            .uri("/mcp")
            .body(Body::empty())
            .unwrap();

        let response = app
            .oneshot(req)
            .with_subscriber(LevelSubscriber(tracing::Level::DEBUG))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        // Content-Length > MAX_BODY_LOG_SIZE short-circuits before pulling any chunk.
        assert_eq!(polled_chunks.load(Ordering::SeqCst), 0);

        let collected = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(collected.len(), total_len);
        assert!(collected[..MAX_BODY_LOG_SIZE].iter().all(|&b| b == b'x'));
        assert!(collected[MAX_BODY_LOG_SIZE..].iter().all(|&b| b == b'y'));
    }

    #[tokio::test]
    async fn test_mcp_response_bounded_when_debug_enabled_chunked_stream() {
        use axum::{middleware, routing::post, Router};
        use futures::StreamExt;
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        use tower::ServiceExt;
        use tracing::instrument::WithSubscriber;

        // 6 chunks of 512 KiB = 3 MiB without Content-Length; should stop reading at chunk 3 (1.5 MiB > 1 MiB)
        let chunk_size = 512 * 1024;
        let num_chunks = 6usize;
        let polled_chunks = Arc::new(AtomicUsize::new(0));
        let polled_in_handler = Arc::clone(&polled_chunks);

        let app = Router::new()
            .route(
                "/mcp",
                post(move || {
                    let polled = Arc::clone(&polled_in_handler);
                    async move {
                        let stream = futures::stream::iter((0..num_chunks).map(move |i| {
                            Ok::<_, std::io::Error>(Bytes::from(vec![b'0' + (i as u8); chunk_size]))
                        }))
                        .inspect(move |_| {
                            polled.fetch_add(1, Ordering::SeqCst);
                        });
                        Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from_stream(stream))
                            .unwrap()
                    }
                }),
            )
            .layer(middleware::from_fn(http_logging_middleware));

        let req = Request::builder()
            .method("POST")
            .uri("/mcp")
            .body(Body::empty())
            .unwrap();

        let response = app
            .oneshot(req)
            .with_subscriber(LevelSubscriber(tracing::Level::DEBUG))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        // Should stop buffering as soon as cumulative bytes exceed MAX_BODY_LOG_SIZE (3 chunks of 512 KiB),
        // leaving chunks 4..6 unread until the downstream consumer reads the body.
        assert_eq!(polled_chunks.load(Ordering::SeqCst), 3);

        let collected = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(collected.len(), num_chunks * chunk_size);
        for i in 0..num_chunks {
            let slice = &collected[i * chunk_size..(i + 1) * chunk_size];
            assert!(slice.iter().all(|&b| b == b'0' + (i as u8)));
        }
        assert_eq!(polled_chunks.load(Ordering::SeqCst), num_chunks);
    }

    #[tokio::test]
    async fn test_non_mcp_response_passes_through_without_buffering_when_debug_disabled() {
        use axum::{middleware, routing::get, Router};
        use futures::StreamExt;
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        use tower::ServiceExt;
        use tracing::instrument::WithSubscriber;

        let polled_chunks = Arc::new(AtomicUsize::new(0));
        let polled_in_handler = Arc::clone(&polled_chunks);

        let app = Router::new()
            .route(
                "/api/data",
                get(move || {
                    let polled = Arc::clone(&polled_in_handler);
                    async move {
                        let stream = futures::stream::iter(vec![Ok::<_, std::io::Error>(
                            Bytes::from(vec![b'z'; 4096]),
                        )])
                        .inspect(move |_| {
                            polled.fetch_add(1, Ordering::SeqCst);
                        });
                        Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from_stream(stream))
                            .unwrap()
                    }
                }),
            )
            .layer(middleware::from_fn(http_logging_middleware));

        let req = Request::builder()
            .method("GET")
            .uri("/api/data")
            .body(Body::empty())
            .unwrap();

        let response = app
            .oneshot(req)
            .with_subscriber(LevelSubscriber(tracing::Level::INFO))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(polled_chunks.load(Ordering::SeqCst), 0);

        let collected = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(collected.len(), 4096);
    }

    #[test]
    fn test_is_mcp_path_matches_portal_and_server_routes() {
        assert!(is_mcp_path("/mcp"));
        assert!(is_mcp_path("/mcp/sse"));
        assert!(is_mcp_path("/portals/p1/mcp"));
        assert!(is_mcp_path("/servers/s1/mcp"));
        assert!(!is_mcp_path("/api/data"));
        assert!(!is_mcp_path("/oauth/token"));
        assert!(!is_mcp_path("/mcp-other"));
    }

    #[tokio::test]
    async fn test_portal_and_server_mcp_routes_get_trace_context() {
        use axum::{middleware, routing::post, Router};
        use tower::ServiceExt;

        let app = Router::new()
            .route(
                "/portals/p1/mcp",
                post(|req: Request| async move {
                    assert!(req.extensions().get::<TraceContext>().is_some());
                    StatusCode::OK
                }),
            )
            .route(
                "/servers/s1/mcp",
                post(|req: Request| async move {
                    assert!(req.extensions().get::<TraceContext>().is_some());
                    StatusCode::OK
                }),
            )
            .layer(middleware::from_fn(http_logging_middleware));

        for uri in ["/portals/p1/mcp", "/servers/s1/mcp"] {
            let req = Request::builder()
                .method("POST")
                .uri(uri)
                .body(Body::empty())
                .unwrap();
            let resp = app.clone().oneshot(req).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "failed for {uri}");
        }
    }

    #[test]
    fn test_format_body_multibyte_utf8_truncation() {
        // 4-byte emoji repeated 60 times = 240 bytes (> 200), byte 200 is on a boundary;
        // prefix with 1 ASCII byte so byte 200 falls inside a 4-byte emoji.
        let mut s = String::from("a");
        for _ in 0..60 {
            s.push('🚀');
        }
        let formatted = format_body(s.as_bytes(), false);
        assert!(formatted.ends_with("..."));
        assert!(formatted.len() <= 203);
    }
}
