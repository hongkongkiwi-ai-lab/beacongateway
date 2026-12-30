//! Encrypted multi-machine config sync (`beacongw sync`).
//!
//! Stores plaintext server classifications (`manifest.json`) alongside an
//! AES-256-GCM encrypted server bundle (`bundle.enc`) in a private git repo.
//! Machine-local servers stay untouched on each host; OAuth/remote `hub_servers`
//! run on the `hub` machine and are routed over authenticated HTTP on `spoke`
//! machines (`/servers/<id>/mcp`).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as ProcessCommand;

use anyhow::{bail, Context, Result};
use beacongw_control::Method;
use chrono::Utc;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::args::{OutputMode, SyncCommand, SyncRole};
use crate::client::ControlClient;

const BUNDLE_AAD: &[u8] = b"mcpmux-sync-v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncConfig {
    pub role: SyncRole,
    pub repo: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    pub key_file: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub_api_key_file: Option<PathBuf>,
    #[serde(default)]
    pub local_only: BTreeSet<String>,
    #[serde(default)]
    pub hub_servers: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncManifest {
    pub version: u32,
    pub updated_at: String,
    pub updated_by: String,
    #[serde(default)]
    pub hub_servers: BTreeSet<String>,
    #[serde(default)]
    pub portable_servers: BTreeSet<String>,
    #[serde(default)]
    pub enabled: BTreeMap<String, bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EncryptedEnvelope {
    v: u32,
    alg: String,
    nonce: String,
    ciphertext: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SyncBundle {
    #[serde(rename = "mcpServers")]
    mcp_servers: BTreeMap<String, Value>,
}

pub fn resolve_data_dir(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(dir) = explicit {
        return Ok(dir.to_path_buf());
    }
    if let Ok(env_dir) = std::env::var("BEACONGW_DATA_DIR") {
        if !env_dir.trim().is_empty() {
            return Ok(PathBuf::from(env_dir));
        }
    }
    let base = dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .context("cannot determine default data dir; pass --data-dir")?;
    Ok(base.join("beacongw"))
}

fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join("sync.json")
}

fn load_config(data_dir: &Path) -> Result<SyncConfig> {
    let path = config_path(data_dir);
    let raw = fs::read_to_string(&path).with_context(|| {
        format!(
            "sync is not configured at {} (run `beacongw sync init`)",
            path.display()
        )
    })?;
    serde_json::from_str(&raw).with_context(|| format!("invalid sync config {}", path.display()))
}

fn write_private_file(path: &Path, content: &[u8]) -> Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(content)?;
    Ok(())
}

fn load_key(path: &Path) -> Result<[u8; 32]> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("cannot read sync key {}", path.display()))?;
    decode_hex_key(raw.trim())
}

fn decode_hex_key(hex_str: &str) -> Result<[u8; 32]> {
    let bytes = hex::decode(hex_str).context("sync key must be valid 64-char hex")?;
    if bytes.len() != 32 {
        bail!(
            "sync key must be 32 bytes (64 hex chars), got {} bytes",
            bytes.len()
        );
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    Ok(out)
}

fn generate_key() -> Result<[u8; 32]> {
    let rng = SystemRandom::new();
    let mut key = [0u8; 32];
    rng.fill(&mut key)
        .map_err(|_| anyhow::anyhow!("CSPRNG failed"))?;
    Ok(key)
}

fn encrypt_json(key_bytes: &[u8; 32], plaintext: &[u8]) -> Result<EncryptedEnvelope> {
    let rng = SystemRandom::new();
    let mut nonce_bytes = [0u8; 12];
    rng.fill(&mut nonce_bytes)
        .map_err(|_| anyhow::anyhow!("CSPRNG failed"))?;
    let unbound = UnboundKey::new(&AES_256_GCM, key_bytes)
        .map_err(|_| anyhow::anyhow!("invalid AES-256-GCM key"))?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let mut in_out = plaintext.to_vec();
    key.seal_in_place_append_tag(nonce, Aad::from(BUNDLE_AAD), &mut in_out)
        .map_err(|_| anyhow::anyhow!("encryption failed"))?;
    Ok(EncryptedEnvelope {
        v: 1,
        alg: "aes-256-gcm".to_string(),
        nonce: hex::encode(nonce_bytes),
        ciphertext: hex::encode(in_out),
    })
}

fn decrypt_json(key_bytes: &[u8; 32], env: &EncryptedEnvelope) -> Result<Vec<u8>> {
    if env.v != 1 || env.alg != "aes-256-gcm" {
        bail!(
            "unsupported encrypted bundle format v={} alg={}",
            env.v,
            env.alg
        );
    }
    let nonce_vec = hex::decode(&env.nonce).context("invalid nonce hex")?;
    if nonce_vec.len() != 12 {
        bail!("invalid nonce length {}", nonce_vec.len());
    }
    let mut nonce_bytes = [0u8; 12];
    nonce_bytes.copy_from_slice(&nonce_vec);
    let mut ciphertext = hex::decode(&env.ciphertext).context("invalid ciphertext hex")?;
    let unbound = UnboundKey::new(&AES_256_GCM, key_bytes)
        .map_err(|_| anyhow::anyhow!("invalid AES-256-GCM key"))?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let plain = key
        .open_in_place(nonce, Aad::from(BUNDLE_AAD), &mut ciphertext)
        .map_err(|_| anyhow::anyhow!("decryption failed (wrong sync key or corrupted bundle)"))?;
    Ok(plain.to_vec())
}

fn normalize_home(val: &Value, home: &str) -> Value {
    if home.is_empty() {
        return val.clone();
    }
    let home_trimmed = home.trim_end_matches('/');
    match val {
        Value::String(s) => {
            if s == home_trimmed {
                Value::String("${HOME}".to_string())
            } else if let Some(rest) = s.strip_prefix(&format!("{home_trimmed}/")) {
                Value::String(format!("${{HOME}}/{rest}"))
            } else {
                Value::String(s.clone())
            }
        }
        Value::Array(arr) => Value::Array(
            arr.iter()
                .map(|v| normalize_home(v, home_trimmed))
                .collect(),
        ),
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                out.insert(k.clone(), normalize_home(v, home_trimmed));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn expand_home(val: &Value, home: &str) -> Value {
    if home.is_empty() {
        return val.clone();
    }
    let home_trimmed = home.trim_end_matches('/');
    match val {
        Value::String(s) => Value::String(s.replace("${HOME}", home_trimmed)),
        Value::Array(arr) => {
            Value::Array(arr.iter().map(|v| expand_home(v, home_trimmed)).collect())
        }
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                out.insert(k.clone(), expand_home(v, home_trimmed));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_merged_space(
    role: SyncRole,
    local_servers: &BTreeMap<String, Value>,
    bundle_servers: &BTreeMap<String, Value>,
    manifest: &SyncManifest,
    local_only: &BTreeSet<String>,
    hub_url: Option<&str>,
    hub_api_key: Option<&str>,
    home: &str,
) -> Result<BTreeMap<String, Value>> {
    let mut merged = BTreeMap::new();

    // 1. Preserve every local-only server and any unmanaged local server.
    for (id, def) in local_servers {
        let managed = manifest.portable_servers.contains(id) || manifest.hub_servers.contains(id);
        if local_only.contains(id) || !managed {
            merged.insert(id.clone(), def.clone());
        }
    }

    // 2. Apply portable servers (skipping anything this host explicitly marks local-only).
    for id in &manifest.portable_servers {
        if local_only.contains(id) {
            continue;
        }
        if let Some(def) = bundle_servers.get(id) {
            merged.insert(id.clone(), expand_home(def, home));
        }
    }

    // 3. Apply hub_servers: real definitions on hub, authenticated proxy URLs on spoke.
    for id in &manifest.hub_servers {
        if local_only.contains(id) {
            continue;
        }
        match role {
            SyncRole::Hub => {
                if let Some(def) = bundle_servers.get(id) {
                    merged.insert(id.clone(), expand_home(def, home));
                }
            }
            SyncRole::Spoke => {
                let base = hub_url
                    .map(|u| u.trim_end_matches('/'))
                    .filter(|u| !u.is_empty())
                    .context("spoke role requires hub_url in sync.json")?;
                let api_key = hub_api_key
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                    .context("spoke role requires hub_api_key_file in sync.json")?;
                let name = bundle_servers
                    .get(id)
                    .and_then(|v| v.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(id);
                merged.insert(
                    id.clone(),
                    json!({
                        "url": format!("{base}/servers/{id}/mcp"),
                        "headers": {
                            "Authorization": format!("Bearer {api_key}")
                        },
                        "name": name
                    }),
                );
            }
        }
    }

    Ok(merged)
}

fn run_git(repo: &Path, args: &[&str]) -> Result<String> {
    let out = ProcessCommand::new("git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(repo)
        .args(args)
        .output()
        .with_context(|| format!("failed to run git {}", args.join(" ")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        bail!(
            "git {} failed ({}): {}{}",
            args.join(" "),
            out.status,
            stderr.trim(),
            if stdout.trim().is_empty() {
                String::new()
            } else {
                format!(" | {}", stdout.trim())
            }
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn git_pull_rebase_allowing_missing_remote_branch(repo: &Path) -> Result<()> {
    match run_git(repo, &["pull", "--rebase", "--autostash"]) {
        Ok(_) => Ok(()),
        Err(e) => {
            let msg = e.to_string().to_lowercase();
            if msg.contains("couldn't find remote ref")
                || msg.contains("no tracking information")
                || msg.contains("no such ref was fetched")
                || msg.contains("does not have any commits yet")
            {
                Ok(())
            } else {
                Err(e)
            }
        }
    }
}

fn load_existing_bundle(repo: &Path, key: &[u8; 32]) -> Result<Option<SyncBundle>> {
    let path = repo.join("bundle.enc");
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    let env: EncryptedEnvelope = serde_json::from_str(&raw)
        .with_context(|| format!("invalid encrypted bundle envelope in {}", path.display()))?;
    let plain =
        decrypt_json(key, &env).with_context(|| format!("failed to decrypt {}", path.display()))?;
    let bundle: SyncBundle = serde_json::from_slice(&plain)
        .with_context(|| format!("invalid bundle JSON inside {}", path.display()))?;
    Ok(Some(bundle))
}

fn git_has_remote(repo: &Path) -> bool {
    ProcessCommand::new("git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(repo)
        .args(["remote", "get-url", "origin"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn hostname_str() -> String {
    ProcessCommand::new("hostname")
        .arg("-s")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown-host".to_string())
}

fn parse_csv_set(csv: Option<&str>) -> BTreeSet<String> {
    csv.unwrap_or("")
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

pub async fn run(
    data_dir: Option<&Path>,
    socket: Option<&Path>,
    output: &OutputMode,
    command: &SyncCommand,
) -> Result<()> {
    let dir = resolve_data_dir(data_dir)?;
    match command {
        SyncCommand::Init {
            role,
            remote,
            repo,
            key,
            key_file,
            generate_key: gen_key,
            hub_url,
            hub_api_key,
            hub_api_key_file,
            local_only,
            hub_servers,
        } => {
            fs::create_dir_all(&dir)?;
            let repo_path = repo.clone().unwrap_or_else(|| dir.join("sync-repo"));
            let resolved_key_file = key_file.clone().unwrap_or_else(|| dir.join("sync.key"));

            if let Some(hex_key) = key {
                let _ = decode_hex_key(hex_key.trim())?;
                write_private_file(
                    &resolved_key_file,
                    format!("{}\n", hex_key.trim()).as_bytes(),
                )?;
            } else if *gen_key || !resolved_key_file.exists() {
                let raw = generate_key()?;
                write_private_file(
                    &resolved_key_file,
                    format!("{}\n", hex::encode(raw)).as_bytes(),
                )?;
            } else {
                let _ = load_key(&resolved_key_file)?;
            }

            let resolved_hub_key_file = if let Some(inline_key) = hub_api_key {
                let p = hub_api_key_file
                    .clone()
                    .unwrap_or_else(|| dir.join("hub.key"));
                write_private_file(&p, format!("{}\n", inline_key.trim()).as_bytes())?;
                Some(p)
            } else {
                hub_api_key_file.clone()
            };

            if !repo_path.join(".git").exists() {
                if let Some(url) = remote {
                    if let Some(parent) = repo_path.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    let status = ProcessCommand::new("git")
                        .env("GIT_TERMINAL_PROMPT", "0")
                        .args(["clone", "--", url, &repo_path.to_string_lossy()])
                        .status()
                        .context("failed to run git clone")?;
                    if !status.success() {
                        fs::create_dir_all(&repo_path)?;
                        run_git(&repo_path, &["init", "-b", "main"])?;
                        run_git(&repo_path, &["remote", "add", "--", "origin", url])?;
                    }
                } else {
                    fs::create_dir_all(&repo_path)?;
                    run_git(&repo_path, &["init", "-b", "main"])?;
                }
            } else if let Some(url) = remote {
                if git_has_remote(&repo_path) {
                    run_git(&repo_path, &["remote", "set-url", "--", "origin", url])?;
                } else {
                    run_git(&repo_path, &["remote", "add", "--", "origin", url])?;
                }
            }

            let cfg = SyncConfig {
                role: *role,
                repo: repo_path.clone(),
                remote: remote.clone(),
                key_file: resolved_key_file.clone(),
                hub_url: hub_url.clone(),
                hub_api_key_file: resolved_hub_key_file,
                local_only: parse_csv_set(local_only.as_deref()),
                hub_servers: parse_csv_set(hub_servers.as_deref()),
            };
            let json_str = serde_json::to_string_pretty(&cfg)? + "\n";
            write_private_file(&config_path(&dir), json_str.as_bytes())?;

            let out = json!({
                "status": "initialized",
                "config": config_path(&dir),
                "role": cfg.role,
                "repo": cfg.repo,
                "key_file": cfg.key_file,
                "hub_url": cfg.hub_url,
                "local_only_count": cfg.local_only.len(),
                "hub_servers_count": cfg.hub_servers.len(),
            });
            print_output(output, &out)?;
        }

        SyncCommand::Status => {
            let cfg = load_config(&dir)?;
            let manifest_path = cfg.repo.join("manifest.json");
            let manifest: Option<SyncManifest> = fs::read_to_string(&manifest_path)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok());
            let git_branch = run_git(&cfg.repo, &["rev-parse", "--abbrev-ref", "HEAD"]).ok();
            let git_head = run_git(&cfg.repo, &["rev-parse", "--short", "HEAD"]).ok();
            let out = json!({
                "role": cfg.role,
                "repo": cfg.repo,
                "remote": cfg.remote,
                "key_file": cfg.key_file,
                "key_exists": cfg.key_file.exists(),
                "hub_url": cfg.hub_url,
                "local_only": cfg.local_only,
                "hub_servers": cfg.hub_servers,
                "git_branch": git_branch,
                "git_head": git_head,
                "manifest": manifest,
            });
            print_output(output, &out)?;
        }

        SyncCommand::Push {
            space,
            message,
            include_hub_defs,
            no_git_push,
        } => {
            let cfg = load_config(&dir)?;
            let key = load_key(&cfg.key_file)?;
            if git_has_remote(&cfg.repo) {
                git_pull_rebase_allowing_missing_remote_branch(&cfg.repo)?;
            }

            let mut client = ControlClient::connect(Some(&dir), socket).await?;
            let exported = client
                .call(Method::ConfigExportSpace, json!({ "space_id": space }))
                .await?;
            let content = exported
                .get("content")
                .and_then(|v| v.as_str())
                .context("daemon returned no export content")?;
            let doc: Value = serde_json::from_str(content)?;
            let local_map = doc
                .get("mcpServers")
                .and_then(|v| v.as_object())
                .context("export missing mcpServers")?;

            let servers_list = client
                .call(Method::ServersList, json!({ "space_id": space }))
                .await?;
            let mut enabled_map = BTreeMap::new();
            if let Some(arr) = servers_list.get("servers").and_then(|v| v.as_array()) {
                for s in arr {
                    if let (Some(id), Some(en)) = (
                        s.get("server_id").and_then(|v| v.as_str()),
                        s.get("enabled").and_then(|v| v.as_bool()),
                    ) {
                        if !cfg.local_only.contains(id) {
                            enabled_map.insert(id.to_string(), en);
                        }
                    }
                }
            }

            // Load existing bundle so a spoke preserves real hub_servers defs.
            // If bundle.enc exists on disk but cannot be decrypted/parsed, fail
            // loudly instead of silently overwriting it with an empty bundle.
            let existing_manifest: Option<SyncManifest> =
                fs::read_to_string(cfg.repo.join("manifest.json"))
                    .ok()
                    .and_then(|s| serde_json::from_str(&s).ok());
            let existing_bundle = load_existing_bundle(&cfg.repo, &key)?;

            let mut hub_set = cfg.hub_servers.clone();
            if let Some(ref em) = existing_manifest {
                if hub_set.is_empty() {
                    hub_set = em.hub_servers.clone();
                }
            }

            let home = std::env::var("HOME").unwrap_or_default();
            let mut bundle_servers = BTreeMap::new();
            let mut portable_servers = BTreeSet::new();

            for (id, def) in local_map {
                if cfg.local_only.contains(id) {
                    continue;
                }
                if hub_set.contains(id) {
                    if cfg.role == SyncRole::Hub || *include_hub_defs {
                        bundle_servers.insert(id.clone(), normalize_home(def, &home));
                    } else if let Some(prev) =
                        existing_bundle.as_ref().and_then(|b| b.mcp_servers.get(id))
                    {
                        bundle_servers.insert(id.clone(), prev.clone());
                    } else {
                        // Fallback if bundle has never been seeded yet
                        bundle_servers.insert(id.clone(), normalize_home(def, &home));
                    }
                } else {
                    portable_servers.insert(id.clone());
                    bundle_servers.insert(id.clone(), normalize_home(def, &home));
                }
            }

            // Preserve any hub_servers that exist in the bundle even if not on this spoke
            if let Some(ref prev_b) = existing_bundle {
                for id in &hub_set {
                    if !bundle_servers.contains_key(id) {
                        if let Some(def) = prev_b.mcp_servers.get(id) {
                            bundle_servers.insert(id.clone(), def.clone());
                        }
                    }
                }
            }

            let bundle = SyncBundle {
                mcp_servers: bundle_servers,
            };
            let plain = serde_json::to_vec_pretty(&bundle)?;
            let envelope = encrypt_json(&key, &plain)?;

            let manifest = SyncManifest {
                version: 1,
                updated_at: Utc::now().to_rfc3339(),
                updated_by: hostname_str(),
                hub_servers: hub_set.clone(),
                portable_servers: portable_servers.clone(),
                enabled: enabled_map,
            };

            fs::write(
                cfg.repo.join("manifest.json"),
                serde_json::to_string_pretty(&manifest)? + "\n",
            )?;
            fs::write(
                cfg.repo.join("bundle.enc"),
                serde_json::to_string_pretty(&envelope)? + "\n",
            )?;

            run_git(&cfg.repo, &["add", "manifest.json", "bundle.enc"])?;
            let commit_msg = message
                .clone()
                .unwrap_or_else(|| format!("sync: update from {}", manifest.updated_by));
            let porcelain = run_git(&cfg.repo, &["status", "--porcelain"])?;
            if !porcelain.is_empty() {
                if let Err(e) = run_git(
                    &cfg.repo,
                    &["-c", "commit.gpgsign=false", "commit", "-m", &commit_msg],
                ) {
                    if !e.to_string().to_lowercase().contains("nothing to commit") {
                        return Err(e);
                    }
                }
            }
            let mut pushed = false;
            if !*no_git_push && git_has_remote(&cfg.repo) {
                run_git(&cfg.repo, &["push", "-u", "origin", "HEAD"])?;
                pushed = true;
            }

            let out = json!({
                "status": "pushed",
                "updated_by": manifest.updated_by,
                "hub_servers": hub_set.len(),
                "portable_servers": portable_servers.len(),
                "local_only_skipped": cfg.local_only.len(),
                "git_pushed": pushed,
            });
            print_output(output, &out)?;
        }

        SyncCommand::Pull {
            space,
            dry_run,
            no_git_pull,
        } => {
            let cfg = load_config(&dir)?;
            let key = load_key(&cfg.key_file)?;
            if !*no_git_pull && git_has_remote(&cfg.repo) {
                run_git(&cfg.repo, &["pull", "--rebase", "--autostash"])?;
            }

            let manifest: SyncManifest = serde_json::from_str(
                &fs::read_to_string(cfg.repo.join("manifest.json"))
                    .context("missing manifest.json in sync repo")?,
            )?;
            let envelope: EncryptedEnvelope = serde_json::from_str(
                &fs::read_to_string(cfg.repo.join("bundle.enc"))
                    .context("missing bundle.enc in sync repo")?,
            )?;
            let plain = decrypt_json(&key, &envelope)?;
            let bundle: SyncBundle = serde_json::from_slice(&plain)?;

            let mut client = ControlClient::connect(Some(&dir), socket).await?;
            let exported = client
                .call(Method::ConfigExportSpace, json!({ "space_id": space }))
                .await?;
            let local_content = exported
                .get("content")
                .and_then(|v| v.as_str())
                .unwrap_or("{\"mcpServers\":{}}");
            let local_doc: Value = serde_json::from_str(local_content)?;
            let mut local_servers = BTreeMap::new();
            if let Some(obj) = local_doc.get("mcpServers").and_then(|v| v.as_object()) {
                for (k, v) in obj {
                    local_servers.insert(k.clone(), v.clone());
                }
            }

            let hub_api_key = match &cfg.hub_api_key_file {
                Some(p) => Some(
                    fs::read_to_string(p)
                        .with_context(|| format!("cannot read hub_api_key_file {}", p.display()))?,
                ),
                None => None,
            };
            let home = std::env::var("HOME").unwrap_or_default();

            let merged = build_merged_space(
                cfg.role,
                &local_servers,
                &bundle.mcp_servers,
                &manifest,
                &cfg.local_only,
                cfg.hub_url.as_deref(),
                hub_api_key.as_deref(),
                &home,
            )?;

            let tmp_path = dir.join(format!(".sync-import-{}.json", std::process::id()));
            let merged_json =
                serde_json::to_string_pretty(&json!({ "mcpServers": merged }))? + "\n";
            write_private_file(&tmp_path, merged_json.as_bytes())?;

            let import_res = client
                .call(
                    Method::ConfigImport,
                    json!({
                        "file": tmp_path.to_string_lossy(),
                        "space_id": space,
                        "dry_run": dry_run,
                    }),
                )
                .await;
            let _ = fs::remove_file(&tmp_path);
            let import_val = import_res?;

            let mut state_changes = Vec::new();
            if !*dry_run {
                for (id, want_enabled) in &manifest.enabled {
                    if cfg.local_only.contains(id) {
                        continue;
                    }
                    if !manifest.portable_servers.contains(id) && !manifest.hub_servers.contains(id)
                    {
                        continue;
                    }
                    let method = if *want_enabled {
                        Method::ServersEnable
                    } else {
                        Method::ServersDisable
                    };
                    if client
                        .call(method, json!({ "server_id": id, "space_id": space }))
                        .await
                        .is_ok()
                    {
                        state_changes.push((id.clone(), *want_enabled));
                    }
                }
            }

            let out = json!({
                "role": cfg.role,
                "dry_run": dry_run,
                "import": import_val,
                "enabled_states_synced": state_changes.len(),
            });
            print_output(output, &out)?;
        }
    }
    Ok(())
}

fn print_output(output: &OutputMode, val: &Value) -> Result<()> {
    match output {
        OutputMode::Json => println!("{}", serde_json::to_string_pretty(val)?),
        OutputMode::Human => println!("{}", serde_json::to_string_pretty(val)?),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aes_gcm_roundtrip_and_wrong_key_rejected() {
        let key = generate_key().unwrap();
        let other = generate_key().unwrap();
        let plain = br#"{"mcpServers":{"linear":{"url":"https://mcp.linear.app/mcp"}}}"#;
        let env = encrypt_json(&key, plain).unwrap();
        let dec = decrypt_json(&key, &env).unwrap();
        assert_eq!(dec, plain);
        assert!(decrypt_json(&other, &env).is_err());
    }

    #[test]
    fn home_normalize_and_expand_roundtrip() {
        let input = json!({
            "command": "/Users/andy/.local/bin/phase",
            "args": ["--config", "/Users/andy/.config/phase.toml"],
            "env": { "DATA": "/Users/andy/data", "OTHER": "keep" }
        });
        let norm = normalize_home(&input, "/Users/andy");
        assert_eq!(norm["command"], "${HOME}/.local/bin/phase");
        assert_eq!(norm["args"][1], "${HOME}/.config/phase.toml");
        assert_eq!(norm["env"]["DATA"], "${HOME}/data");
        assert_eq!(norm["env"]["OTHER"], "keep");

        let expanded = expand_home(&norm, "/home/ci");
        assert_eq!(expanded["command"], "/home/ci/.local/bin/phase");
        assert_eq!(expanded["args"][1], "/home/ci/.config/phase.toml");
    }

    #[test]
    fn spoke_rewrites_hub_servers_and_preserves_local_only() {
        let mut local = BTreeMap::new();
        local.insert(
            "agent-screen".into(),
            json!({ "command": "/usr/local/bin/agent-screen" }),
        );
        local.insert(
            "custom-unmanaged".into(),
            json!({ "command": "/usr/local/bin/custom" }),
        );

        let mut bundle = BTreeMap::new();
        bundle.insert(
            "linear".into(),
            json!({ "url": "https://mcp.linear.app/mcp", "name": "Linear" }),
        );
        bundle.insert(
            "brave-search".into(),
            json!({ "command": "${HOME}/.local/bin/brave", "env": { "KEY": "secret" } }),
        );

        let manifest = SyncManifest {
            version: 1,
            updated_at: "2026-12-23T00:00:00Z".into(),
            updated_by: "hub".into(),
            hub_servers: ["linear".to_string()].into_iter().collect(),
            portable_servers: ["brave-search".to_string()].into_iter().collect(),
            enabled: BTreeMap::new(),
        };
        let local_only: BTreeSet<String> = ["agent-screen".to_string()].into_iter().collect();

        let spoke = build_merged_space(
            SyncRole::Spoke,
            &local,
            &bundle,
            &manifest,
            &local_only,
            Some("https://ai-agent-mac.tail.ts.net:11443/"),
            Some("hub_secret_token"),
            "/Users/alice",
        )
        .unwrap();

        assert!(spoke.contains_key("agent-screen"));
        assert!(spoke.contains_key("custom-unmanaged"));
        assert_eq!(
            spoke["brave-search"]["command"],
            "/Users/alice/.local/bin/brave"
        );
        assert_eq!(
            spoke["linear"]["url"],
            "https://ai-agent-mac.tail.ts.net:11443/servers/linear/mcp"
        );
        assert_eq!(
            spoke["linear"]["headers"]["Authorization"],
            "Bearer hub_secret_token"
        );

        let hub = build_merged_space(
            SyncRole::Hub,
            &local,
            &bundle,
            &manifest,
            &local_only,
            None,
            None,
            "/Users/hub",
        )
        .unwrap();
        assert_eq!(hub["linear"]["url"], "https://mcp.linear.app/mcp");
    }

    #[test]
    fn load_existing_bundle_returns_none_when_missing_and_errors_on_corrupt_or_wrong_key() {
        let dir = std::env::temp_dir().join(format!("beacongw-sync-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let key = generate_key().unwrap();
        let wrong_key = generate_key().unwrap();

        // Missing file -> Ok(None)
        assert!(load_existing_bundle(&dir, &key).unwrap().is_none());

        // Valid encrypted bundle -> Ok(Some(...)) with right key, Err with wrong key
        let mut servers = BTreeMap::new();
        servers.insert(
            "linear".into(),
            json!({ "url": "https://mcp.linear.app/mcp" }),
        );
        let bundle = SyncBundle {
            mcp_servers: servers,
        };
        let plain = serde_json::to_vec(&bundle).unwrap();
        let env = encrypt_json(&key, &plain).unwrap();
        fs::write(dir.join("bundle.enc"), serde_json::to_string(&env).unwrap()).unwrap();

        let loaded = load_existing_bundle(&dir, &key).unwrap().unwrap();
        assert!(loaded.mcp_servers.contains_key("linear"));
        assert!(load_existing_bundle(&dir, &wrong_key).is_err());

        // Corrupt JSON -> Err
        fs::write(dir.join("bundle.enc"), "{not valid json").unwrap();
        assert!(load_existing_bundle(&dir, &key).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn write_private_file_creates_with_0600_and_tightens_existing() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("beacongw-sync-priv-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let fresh = dir.join("sync.key");
        write_private_file(&fresh, b"secret").unwrap();
        let mode = fs::metadata(&fresh).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let existing = dir.join("existing.key");
        fs::write(&existing, b"old").unwrap();
        fs::set_permissions(&existing, fs::Permissions::from_mode(0o644)).unwrap();
        write_private_file(&existing, b"new").unwrap();
        let mode = fs::metadata(&existing).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(fs::read_to_string(&existing).unwrap(), "new");

        let _ = fs::remove_dir_all(&dir);
    }
}
