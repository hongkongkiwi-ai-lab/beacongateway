//! Capability enforcement, SHA-256 verification, SSRF protection, and resource limits.

use beacongw_core::WasmCapabilities;
use ring::digest::{Context, SHA256};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use thiserror::Error;
use url::Url;
use wasmtime::{StoreLimits, StoreLimitsBuilder};

/// Errors produced by the WASM plugin runtime.
#[derive(Debug, Error)]
pub enum WasmError {
    #[error("failed to read WASM plugin file '{path}': {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("SHA-256 mismatch for WASM plugin: expected {expected}, got {actual}")]
    Sha256Mismatch { expected: String, actual: String },

    #[error("failed to compile WASM plugin: {0}")]
    Compile(String),

    #[error("WASM plugin execution failed: {0}")]
    Execution(String),

    #[error("WASM plugin timed out after {0}ms")]
    Timeout(u64),

    #[error("WASM capability denied: {0}")]
    CapabilityDenied(String),

    #[error("unsupported WASM plugin format or missing expected exports: {0}")]
    UnsupportedPlugin(String),
}

/// Compute lowercase hex SHA-256 digest of raw bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut ctx = Context::new(&SHA256);
    ctx.update(bytes);
    hex::encode(ctx.finish().as_ref())
}

/// Verify optional expected SHA-256 digest against plugin bytes.
/// Returns the computed lowercase hex digest on success.
pub fn verify_sha256(bytes: &[u8], expected: Option<&str>) -> Result<String, WasmError> {
    let actual = sha256_hex(bytes);
    if let Some(exp) = expected {
        let exp_norm = exp.trim().to_ascii_lowercase();
        if !exp_norm.is_empty() && exp_norm != actual {
            return Err(WasmError::Sha256Mismatch {
                expected: exp_norm,
                actual,
            });
        }
    }
    Ok(actual)
}

/// Build Wasmtime `StoreLimits` from `WasmCapabilities`.
pub fn build_store_limits(caps: &WasmCapabilities) -> StoreLimits {
    let max_bytes = (caps.max_memory_mb.max(1) as usize).saturating_mul(1024 * 1024);
    StoreLimitsBuilder::new()
        .memory_size(max_bytes)
        .instances(16)
        .tables(16)
        .memories(4)
        .build()
}

/// Returns true if an IP address is private, loopback, link-local, multicast,
/// or otherwise unsafe for outbound plugin requests (SSRF protection).
pub fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4),
        IpAddr::V6(v6) => is_blocked_ipv6(v6),
    }
}

fn is_blocked_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        // 0.0.0.0/8 ("this network")
        || o[0] == 0
        // CGNAT 100.64.0.0/10
        || (o[0] == 100 && (64..=127).contains(&o[1]))
        // IETF protocol assignments 192.0.0.0/24
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        // Benchmarking 198.18.0.0/15
        || (o[0] == 198 && (18..=19).contains(&o[1]))
        // Reserved / future use 240.0.0.0/4
        || o[0] >= 240
}

fn is_blocked_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_blocked_ipv4(v4);
    }
    let segments = ip.segments();
    let first = segments[0];
    // NAT64 well-known prefix 64:ff9b::/96
    if segments[..6] == [0x0064, 0xff9b, 0, 0, 0, 0] {
        return true;
    }
    // IPv4-compatible IPv6 ::/96 (deprecated, embeds IPv4 in low 32 bits)
    if segments[..6] == [0, 0, 0, 0, 0, 0] {
        return true;
    }
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        // Unique local address fc00::/7
        || (first & 0xfe00) == 0xfc00
        // Link-local unicast fe80::/10
        || (first & 0xffc0) == 0xfe80
        // Site-local deprecated fec0::/10
        || (first & 0xffc0) == 0xfec0
        // Documentation 2001:db8::/32
        || (first == 0x2001 && segments[1] == 0x0db8)
        // Teredo 2001:0::/32 (can tunnel IPv4)
        || (first == 0x2001 && segments[1] == 0)
        // 6to4 2002::/16 (embeds IPv4 in bits 16..48)
        || first == 0x2002
}

/// Validate an outgoing HTTP URL against the plugin's `allowed_hosts` allowlist
/// and built-in SSRF protections.
pub fn validate_outgoing_url(url: &Url, allowed_hosts: &[String]) -> Result<(), WasmError> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(WasmError::CapabilityDenied(format!(
            "disallowed URL scheme '{}'",
            url.scheme()
        )));
    }

    let host = url
        .host_str()
        .ok_or_else(|| WasmError::CapabilityDenied("URL missing host".to_string()))?;
    let host_lower = host.trim_end_matches('.').to_ascii_lowercase();

    // Always block localhost and internal-only names
    if host_lower == "localhost"
        || host_lower.ends_with(".localhost")
        || host_lower.ends_with(".local")
        || host_lower.ends_with(".internal")
    {
        return Err(WasmError::CapabilityDenied(format!(
            "blocked internal/loopback host '{}'",
            host
        )));
    }

    // If host is an IP literal, block private/loopback/link-local ranges
    let stripped = host_lower.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = stripped.parse::<IpAddr>() {
        if is_blocked_ip(ip) {
            return Err(WasmError::CapabilityDenied(format!(
                "blocked private/loopback IP '{}'",
                ip
            )));
        }
    }

    if allowed_hosts.is_empty() {
        return Err(WasmError::CapabilityDenied(format!(
            "network access disabled (host '{}' not in allowed_hosts)",
            host
        )));
    }

    let host_port = url
        .port()
        .map(|p| format!("{}:{}", host_lower, p))
        .unwrap_or_else(|| host_lower.clone());

    let matched = allowed_hosts.iter().any(|entry| {
        let e = entry.trim().trim_end_matches('.').to_ascii_lowercase();
        e == host_lower || e == host_port
    });

    if !matched {
        return Err(WasmError::CapabilityDenied(format!(
            "host '{}' is not in allowed_hosts",
            host
        )));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_verification_works() {
        let data = b"beacon-gateway-wasm";
        let digest = sha256_hex(data);
        assert_eq!(verify_sha256(data, Some(&digest)).unwrap(), digest);
        assert_eq!(verify_sha256(data, None).unwrap(), digest);
        assert!(verify_sha256(data, Some("0000")).is_err());
    }

    #[test]
    fn ssrf_and_allowlist_enforcement() {
        let allow = vec!["api.example.com".to_string()];

        // Allowed host passes
        let ok = Url::parse("https://api.example.com/v1/items").unwrap();
        assert!(validate_outgoing_url(&ok, &allow).is_ok());

        // Unlisted host denied
        let unlisted = Url::parse("https://evil.example.org/exfil").unwrap();
        assert!(validate_outgoing_url(&unlisted, &allow).is_err());

        // Empty allowlist denies everything
        assert!(validate_outgoing_url(&ok, &[]).is_err());

        // Loopback & RFC1918 denied even if listed
        let allow_bad = vec![
            "localhost".to_string(),
            "127.0.0.1".to_string(),
            "169.254.169.254".to_string(),
            "10.0.0.1".to_string(),
        ];
        for bad in [
            "http://localhost:8080/",
            "http://127.0.0.1:8080/",
            "http://169.254.169.254/latest/meta-data/",
            "http://10.0.0.1/secret",
        ] {
            let u = Url::parse(bad).unwrap();
            assert!(
                validate_outgoing_url(&u, &allow_bad).is_err(),
                "expected {} to be blocked",
                bad
            );
        }
    }

    #[test]
    fn extended_ip_blocklist_blocks_ssrf_bypass_ranges() {
        for blocked in [
            // NAT64 64:ff9b::/96
            "64:ff9b::7f00:1",
            "64:ff9b::a9fe:a9fe",
            "64:ff9b::808:808",
            // IPv4-compatible ::/96
            "::127.0.0.1",
            "::10.0.0.1",
            // Teredo 2001:0::/32
            "2001:0:4136:e378:8000:63bf:3fff:fdd2",
            // 6to4 2002::/16
            "2002:7f00:1::1",
            "2002:a9fe:a9fe::1",
            // Site-local deprecated fec0::/10 and documentation 2001:db8::/32
            "fec0::1",
            "2001:db8::1",
            // IPv4 IETF protocol assignments 192.0.0.0/24
            "192.0.0.1",
            // IPv4 benchmarking 198.18.0.0/15
            "198.18.0.1",
            "198.19.255.254",
            // IPv4 reserved 240.0.0.0/4
            "240.0.0.1",
            "254.255.255.254",
        ] {
            let ip: IpAddr = blocked.parse().unwrap();
            assert!(is_blocked_ip(ip), "expected {blocked} to be blocked");
        }

        for allowed in ["8.8.8.8", "1.1.1.1", "2606:4700:4700::1111"] {
            let ip: IpAddr = allowed.parse().unwrap();
            assert!(!is_blocked_ip(ip), "expected {allowed} to be allowed");
        }
    }
}
