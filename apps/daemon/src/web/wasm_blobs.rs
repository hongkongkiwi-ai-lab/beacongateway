//! Content-addressed WebAssembly (`.wasm`) artifact store and definition sanitizer
//! for peer-to-peer mesh sync.
//!
//! All synced WASM MCP servers and gateway hooks store their binaries under
//! `<data_dir>/wasm-blobs/<sha256>.wasm` with mandatory SHA-256 verification and
//! WebAssembly magic-header validation (`\0asm`).

use anyhow::{bail, ensure, Context, Result};
use beacongw_core::{ServerDefinition, TransportConfig};
use ring::digest;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Maximum accepted `.wasm` artifact size (32 MiB, matching the peer HTTP body limit).
pub const MAX_WASM_BLOB_BYTES: usize = 32 * 1024 * 1024;

/// Maximum total bytes stored across all blobs in `<data_dir>/wasm-blobs` (512 MiB).
pub const MAX_TOTAL_BLOB_BYTES: u64 = 512 * 1024 * 1024;

/// Maximum number of `.wasm` blobs stored in `<data_dir>/wasm-blobs`.
pub const MAX_TOTAL_BLOBS: usize = 128;

/// Standard WebAssembly binary magic header (`\0asm`).
const WASM_MAGIC: [u8; 4] = *b"\0asm";

/// Summary of a `.wasm` blob stored in the local content-addressed cache.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WasmBlobInfo {
    pub sha256: String,
    pub size_bytes: u64,
}

/// Validate that `s` is a canonical 64-character lowercase hexadecimal SHA-256 digest.
pub fn is_valid_sha256(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Compute lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let d = digest::digest(&digest::SHA256, bytes);
    hex::encode(d.as_ref())
}

/// Directory storing content-addressed synced `.wasm` blobs.
pub fn blobs_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("wasm-blobs")
}

/// Canonical on-disk path for a `.wasm` blob by its verified SHA-256 digest.
pub fn blob_path(data_dir: &Path, sha256: &str) -> Result<PathBuf> {
    let normalized = sha256.trim().to_ascii_lowercase();
    ensure!(is_valid_sha256(&normalized), "invalid wasm sha256 digest");
    Ok(blobs_dir(data_dir).join(format!("{normalized}.wasm")))
}

/// Return `true` if the content-addressed `.wasm` blob already exists locally.
pub fn has_blob(data_dir: &Path, sha256: &str) -> bool {
    blob_path(data_dir, sha256).is_ok_and(|p| p.is_file())
}

/// Read a `.wasm` blob from the local store and verify its SHA-256 integrity.
pub fn read_blob(data_dir: &Path, sha256: &str) -> Result<Vec<u8>> {
    let normalized = sha256.trim().to_ascii_lowercase();
    let path = blob_path(data_dir, &normalized)?;
    let bytes =
        std::fs::read(&path).with_context(|| format!("reading wasm blob {}", path.display()))?;
    ensure!(
        bytes.len() <= MAX_WASM_BLOB_BYTES,
        "wasm blob exceeds maximum size of {} bytes",
        MAX_WASM_BLOB_BYTES
    );
    let actual = sha256_hex(&bytes);
    ensure!(
        actual == normalized,
        "wasm blob integrity check failed: expected {normalized}, got {actual}"
    );
    Ok(bytes)
}

/// Validate magic header, size, and SHA-256 digest, then atomically persist a `.wasm` blob.
pub fn write_blob_verified(
    data_dir: &Path,
    expected_sha256: &str,
    bytes: &[u8],
) -> Result<PathBuf> {
    let normalized = expected_sha256.trim().to_ascii_lowercase();
    ensure!(is_valid_sha256(&normalized), "invalid wasm sha256 digest");
    ensure!(!bytes.is_empty(), "empty wasm blob");
    ensure!(
        bytes.len() <= MAX_WASM_BLOB_BYTES,
        "wasm blob exceeds maximum size of {} bytes",
        MAX_WASM_BLOB_BYTES
    );
    ensure!(
        bytes.len() >= 4 && bytes[..4] == WASM_MAGIC,
        "invalid WebAssembly binary (missing \\0asm magic header)"
    );
    let actual = sha256_hex(bytes);
    ensure!(
        actual == normalized,
        "wasm blob SHA-256 mismatch: expected {normalized}, got {actual}"
    );

    let dir = blobs_dir(data_dir);
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("creating wasm blob dir {}", dir.display()))?;
    let dest = dir.join(format!("{normalized}.wasm"));
    if dest.is_file() {
        return Ok(dest);
    }
    let existing = list_blobs(data_dir);
    ensure!(
        existing.len() < MAX_TOTAL_BLOBS,
        "wasm blob store quota exceeded (max {MAX_TOTAL_BLOBS} blobs)"
    );
    let total_bytes: u64 = existing.iter().map(|b| b.size_bytes).sum();
    ensure!(
        total_bytes.saturating_add(bytes.len() as u64) <= MAX_TOTAL_BLOB_BYTES,
        "wasm blob store quota exceeded (max {MAX_TOTAL_BLOB_BYTES} bytes)"
    );
    let tmp = dir.join(format!(".{normalized}.{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&tmp, bytes)
        .with_context(|| format!("writing temp wasm blob {}", tmp.display()))?;
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        if dest.is_file() {
            return Ok(dest);
        }
        bail!("renaming wasm blob into place: {e}");
    }
    Ok(dest)
}

/// Ingest a local `.wasm` file into the content-addressed blob store.
///
/// Validates the WebAssembly magic header, verifies `expected_sha256` if provided,
/// and copies the artifact into `<data_dir>/wasm-blobs/<sha256>.wasm` if not
/// already present.
pub fn ingest_file(
    data_dir: &Path,
    source_path: &Path,
    expected_sha256: Option<&str>,
) -> Result<(String, u64, PathBuf)> {
    let meta = std::fs::metadata(source_path)
        .with_context(|| format!("stat wasm file {}", source_path.display()))?;
    ensure!(
        meta.len() as usize <= MAX_WASM_BLOB_BYTES,
        "wasm file {} exceeds maximum sync size of {} bytes",
        source_path.display(),
        MAX_WASM_BLOB_BYTES
    );
    let bytes = std::fs::read(source_path)
        .with_context(|| format!("reading wasm file {}", source_path.display()))?;
    ensure!(
        bytes.len() >= 4 && bytes[..4] == WASM_MAGIC,
        "file {} is not a valid WebAssembly binary",
        source_path.display()
    );
    let actual = sha256_hex(&bytes);
    if let Some(expected) = expected_sha256.filter(|s| !s.trim().is_empty()) {
        let expected_norm = expected.trim().to_ascii_lowercase();
        ensure!(
            actual == expected_norm,
            "wasm file {} SHA-256 mismatch: expected {expected_norm}, got {actual}",
            source_path.display()
        );
    }
    let dest = write_blob_verified(data_dir, &actual, &bytes)?;
    Ok((actual, bytes.len() as u64, dest))
}

/// List all valid `.wasm` blobs currently stored in `<data_dir>/wasm-blobs/`.
pub fn list_blobs(data_dir: &Path) -> Vec<WasmBlobInfo> {
    let dir = blobs_dir(data_dir);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("wasm") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !is_valid_sha256(stem) {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            out.push(WasmBlobInfo {
                sha256: stem.to_string(),
                size_bytes: meta.len(),
            });
        }
    }
    out.sort_by(|a, b| a.sha256.cmp(&b.sha256));
    out
}

/// Delete `.wasm` blobs from `<data_dir>/wasm-blobs` whose SHA-256 digest is
/// not present in `referenced_sha256s`. Returns the number of deleted blobs.
pub fn gc_unreferenced_blobs(data_dir: &Path, referenced_sha256s: &HashSet<String>) -> usize {
    let normalized: HashSet<String> = referenced_sha256s
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    let mut removed = 0usize;
    for blob in list_blobs(data_dir) {
        if !normalized.contains(&blob.sha256) {
            if let Ok(path) = blob_path(data_dir, &blob.sha256) {
                if std::fs::remove_file(&path).is_ok() {
                    removed += 1;
                }
            }
        }
    }
    removed
}

/// Result of preparing a server's `cached_definition` JSON for outbound peer sync.
pub struct PreparedWasmExport {
    /// Sanitized `cached_definition` JSON (with `host_headers` stripped and portable path).
    pub definition_json: String,
    /// Host-injected secret headers extracted from `WasmCapabilities::host_headers`.
    pub host_headers: HashMap<String, HashMap<String, String>>,
    /// Content-addressed `.wasm` blob metadata, if this server uses a WASM transport.
    pub blob: Option<WasmBlobInfo>,
}

/// Inspect a `cached_definition` JSON string for outbound sync:
/// - If it is a `TransportConfig::Wasm` server:
///   1. Extracts `capabilities.host_headers` so secrets are encrypted separately and never
///      leaked in cleartext when `sync_secrets == false`.
///   2. Ingests the local `.wasm` file into `<data_dir>/wasm-blobs/<sha256>.wasm` so peers
///      can fetch it by digest.
///   3. Rewrites `path` to a portable placeholder (`wasm-blob://<sha256>.wasm`) and sets
///      `sha256 = Some(digest)`.
/// - Otherwise returns the definition unchanged with empty `host_headers` and `blob: None`.
pub fn prepare_definition_for_sync(data_dir: &Path, cached_definition: &str) -> PreparedWasmExport {
    let Ok(mut def) = serde_json::from_str::<ServerDefinition>(cached_definition) else {
        return PreparedWasmExport {
            definition_json: cached_definition.to_string(),
            host_headers: HashMap::new(),
            blob: None,
        };
    };

    let TransportConfig::Wasm {
        path,
        sha256,
        capabilities,
        ..
    } = &mut def.transport
    else {
        return PreparedWasmExport {
            definition_json: cached_definition.to_string(),
            host_headers: HashMap::new(),
            blob: None,
        };
    };

    let extracted_headers = std::mem::take(&mut capabilities.host_headers);

    let mut blob_info = None;
    let candidate_digest = sha256
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| is_valid_sha256(s));

    if path.is_file() {
        match ingest_file(data_dir, path, candidate_digest.as_deref()) {
            Ok((digest, size_bytes, _dest)) => {
                *sha256 = Some(digest.clone());
                *path = PathBuf::from(format!("wasm-blob://{digest}.wasm"));
                blob_info = Some(WasmBlobInfo {
                    sha256: digest,
                    size_bytes,
                });
            }
            Err(e) => {
                tracing::warn!(
                    path = %path.display(),
                    error = %e,
                    "Failed to ingest local WASM file for peer sync"
                );
            }
        }
    } else if let Some(digest) = candidate_digest {
        if let Ok(local_blob) = blob_path(data_dir, &digest) {
            if let Ok(meta) = std::fs::metadata(&local_blob) {
                *sha256 = Some(digest.clone());
                *path = PathBuf::from(format!("wasm-blob://{digest}.wasm"));
                blob_info = Some(WasmBlobInfo {
                    sha256: digest,
                    size_bytes: meta.len(),
                });
            }
        }
    }

    let definition_json =
        serde_json::to_string(&def).unwrap_or_else(|_| cached_definition.to_string());
    PreparedWasmExport {
        definition_json,
        host_headers: extracted_headers,
        blob: blob_info,
    }
}

/// Rewrite an incoming synced `cached_definition` JSON for local execution:
/// - If `TransportConfig::Wasm` with a valid `sha256`, rewrites `path` to
///   `<data_dir>/wasm-blobs/<sha256>.wasm`.
/// - If `host_headers` are provided (decrypted from `EncryptedSecrets`), restores them into
///   `capabilities.host_headers`.
/// - Returns `(rewritten_json, required_sha256)` where `required_sha256` is `Some(digest)` if
///   the server depends on a WASM blob.
pub fn materialize_definition_from_sync(
    data_dir: &Path,
    cached_definition: &str,
    host_headers: Option<HashMap<String, HashMap<String, String>>>,
) -> (String, Option<String>) {
    let Ok(mut def) = serde_json::from_str::<ServerDefinition>(cached_definition) else {
        return (cached_definition.to_string(), None);
    };

    let TransportConfig::Wasm {
        path,
        sha256,
        capabilities,
        ..
    } = &mut def.transport
    else {
        return (cached_definition.to_string(), None);
    };

    if let Some(headers) = host_headers {
        if !headers.is_empty() {
            capabilities.host_headers = headers;
        }
    }

    let digest = sha256
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| is_valid_sha256(s));

    if let Some(ref d) = digest {
        if let Ok(local_path) = blob_path(data_dir, d) {
            *path = local_path;
        }
        *sha256 = Some(d.clone());
    }

    let json = serde_json::to_string(&def).unwrap_or_else(|_| cached_definition.to_string());
    (json, digest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use beacongw_core::WasmCapabilities;

    fn sample_wasm_bytes() -> Vec<u8> {
        // Minimal valid WebAssembly binary header (magic + version 1)
        vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]
    }

    #[test]
    fn blob_write_read_and_verify_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let bytes = sample_wasm_bytes();
        let digest = sha256_hex(&bytes);
        assert!(is_valid_sha256(&digest));
        assert!(!has_blob(tmp.path(), &digest));

        let written = write_blob_verified(tmp.path(), &digest, &bytes).unwrap();
        assert!(written.is_file());
        assert!(has_blob(tmp.path(), &digest));
        assert_eq!(read_blob(tmp.path(), &digest).unwrap(), bytes);

        // Wrong digest rejected
        let wrong = "0".repeat(64);
        assert!(write_blob_verified(tmp.path(), &wrong, &bytes).is_err());

        // Non-WASM bytes rejected
        let bad_bytes = b"not a wasm file";
        let bad_digest = sha256_hex(bad_bytes);
        assert!(write_blob_verified(tmp.path(), &bad_digest, bad_bytes).is_err());

        // Path traversal / invalid digest rejected
        assert!(blob_path(tmp.path(), "../evil").is_err());
        assert!(blob_path(tmp.path(), "ABCD").is_err());

        let listed = list_blobs(tmp.path());
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].sha256, digest);
        assert_eq!(listed[0].size_bytes, bytes.len() as u64);
    }

    #[test]
    fn prepare_and_materialize_wasm_definition_strips_secrets_and_rewrites_path() {
        let src_dir = tempfile::tempdir().unwrap();
        let dst_dir = tempfile::tempdir().unwrap();
        let wasm_file = src_dir.path().join("plugin.wasm");
        let bytes = sample_wasm_bytes();
        std::fs::write(&wasm_file, &bytes).unwrap();
        let expected_digest = sha256_hex(&bytes);

        let mut host_headers = HashMap::new();
        let mut api_headers = HashMap::new();
        api_headers.insert("Authorization".into(), "Bearer super-secret".into());
        host_headers.insert("api.example.com".into(), api_headers);

        let def = ServerDefinition {
            id: "my-wasm".into(),
            name: "My WASM".into(),
            description: None,
            alias: None,
            auth: None,
            icon: None,
            transport: TransportConfig::Wasm {
                path: wasm_file,
                sha256: None,
                env: HashMap::new(),
                capabilities: WasmCapabilities {
                    allowed_hosts: vec!["api.example.com".into()],
                    host_headers,
                    ..Default::default()
                },
                metadata: Default::default(),
            },
            categories: vec![],
            publisher: None,
            source: Default::default(),
            badges: vec![],
            hosting_type: Default::default(),
            license: None,
            license_url: None,
            installation: None,
            capabilities: None,
            sponsored: None,
            media: None,
            changelog_url: None,
        };
        let raw_json = serde_json::to_string(&def).unwrap();

        let prepared = prepare_definition_for_sync(src_dir.path(), &raw_json);
        assert_eq!(
            prepared.blob.as_ref().map(|b| b.sha256.as_str()),
            Some(expected_digest.as_str())
        );
        assert!(has_blob(src_dir.path(), &expected_digest));
        // Cleartext definition must NOT contain the secret header
        assert!(!prepared.definition_json.contains("super-secret"));
        assert_eq!(
            prepared.host_headers["api.example.com"]["Authorization"],
            "Bearer super-secret"
        );

        // Materialize on destination node with secrets
        let (mat_json, needed) = materialize_definition_from_sync(
            dst_dir.path(),
            &prepared.definition_json,
            Some(prepared.host_headers.clone()),
        );
        assert_eq!(needed.as_deref(), Some(expected_digest.as_str()));
        let mat_def: ServerDefinition = serde_json::from_str(&mat_json).unwrap();
        match mat_def.transport {
            TransportConfig::Wasm {
                path,
                sha256,
                capabilities,
                ..
            } => {
                assert_eq!(sha256.as_deref(), Some(expected_digest.as_str()));
                assert_eq!(path, blob_path(dst_dir.path(), &expected_digest).unwrap());
                assert_eq!(
                    capabilities.host_headers["api.example.com"]["Authorization"],
                    "Bearer super-secret"
                );
            }
            _ => panic!("expected wasm transport"),
        }

        // Materialize without secrets (sync_secrets = false)
        let (no_sec_json, _) =
            materialize_definition_from_sync(dst_dir.path(), &prepared.definition_json, None);
        assert!(!no_sec_json.contains("super-secret"));
    }

    #[test]
    fn gc_unreferenced_blobs_removes_only_unreferenced() {
        let tmp = tempfile::tempdir().unwrap();
        let mut bytes_a = sample_wasm_bytes();
        bytes_a.push(0x01);
        let mut bytes_b = sample_wasm_bytes();
        bytes_b.push(0x02);
        let mut bytes_c = sample_wasm_bytes();
        bytes_c.push(0x03);

        let sha_a = sha256_hex(&bytes_a);
        let sha_b = sha256_hex(&bytes_b);
        let sha_c = sha256_hex(&bytes_c);

        write_blob_verified(tmp.path(), &sha_a, &bytes_a).unwrap();
        write_blob_verified(tmp.path(), &sha_b, &bytes_b).unwrap();
        write_blob_verified(tmp.path(), &sha_c, &bytes_c).unwrap();
        assert_eq!(list_blobs(tmp.path()).len(), 3);

        let mut referenced = HashSet::new();
        referenced.insert(sha_a.to_ascii_uppercase());
        referenced.insert(sha_c.clone());

        let removed = gc_unreferenced_blobs(tmp.path(), &referenced);
        assert_eq!(removed, 1);
        assert!(has_blob(tmp.path(), &sha_a));
        assert!(!has_blob(tmp.path(), &sha_b));
        assert!(has_blob(tmp.path(), &sha_c));
    }
}
