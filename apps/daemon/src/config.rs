//! Optional declarative servers. Keep the CLI's own space file independent.
use anyhow::{ensure, Context, Result};
use mcpmux_runtime::Runtime;
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub registry: bool,
    servers: BTreeMap<String, Server>,
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Server {
    command: Option<String>,
    args: Option<Vec<String>>,
    url: Option<String>,
    alias: Option<String>,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path).context("reading gateway config")?;
        Self::parse(&raw)
    }

    fn parse(raw: &str) -> Result<Self> {
        let cfg: Self = toml::from_str(raw)
            .map_err(|e| anyhow::anyhow!("invalid gateway config: {}", e.message()))?;
        for (id, s) in &cfg.servers {
            ensure!(
                id.starts_with(|c: char| c.is_ascii_lowercase())
                    && id
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'),
                "invalid server id {id}"
            );
            match (&s.command, &s.url) {
                (Some(cmd), None) if !cmd.trim().is_empty() => (),
                (None, Some(raw)) if s.args.is_none() => {
                    let url = url::Url::parse(raw).context("invalid MCP URL")?;
                    ensure!(
                        matches!(url.scheme(), "http" | "https")
                            && url.has_host()
                            && url.username().is_empty()
                            && url.password().is_none()
                            && url.query().is_none()
                            && url.fragment().is_none(),
                        "expected HTTP(S) URL without credentials, query or fragment for {id}"
                    );
                }
                _ => anyhow::bail!("{id} needs either command and optional args or url"),
            }
        }
        Ok(cfg)
    }

    pub async fn sync(&self, runtime: &Runtime) -> Result<Vec<(Uuid, String)>> {
        let space = runtime
            .repositories
            .space
            .get_default()
            .await?
            .context("missing default space")?
            .id;
        let path = runtime.data_dir.join("managed-servers.json");
        let repo = &runtime.repositories.installed_server;
        let managed = repo.list_by_source_file(&path).await?;
        for id in self.servers.keys() {
            if let Some(row) = repo.get_by_server_id(&space.to_string(), id).await? {
                ensure!(
                    managed.iter().any(|m| m.id == row.id),
                    "{id} already installed outside TOML"
                );
            }
        }
        let content = serde_json::to_vec(&serde_json::json!({"mcpServers": self.servers}))?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, content)?;
        std::fs::rename(tmp, &path)?;
        mcpmux_core::application::UserSpaceSyncService::new(repo.clone())
            .sync_from_file(&space.to_string(), &path)
            .await?;
        Ok(self.servers.keys().map(|id| (space, id.clone())).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_before_sync() {
        let cfg = Config::parse("[servers.linear]\nurl='https://example.org/mcp'\n[servers.local]\ncommand='tool'\nargs=['run']").unwrap();
        assert!(!cfg.registry);
        assert_eq!(cfg.servers.len(), 2);
        for bad in [
            "[servers.'../a']\ncommand='x'",
            "[servers.a]\nurl='https://user:pass@example.org'",
            "[servers.a]\ncommand='x'\nurl='https://example.org'",
            "[servers.a]\ncommand='x'\narg=['x']",
            "registry=true",
        ] {
            assert!(Config::parse(bad).is_err());
        }
    }
}
