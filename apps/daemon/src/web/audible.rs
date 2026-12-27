//! Bridge the installed Audible CLI's interactive PKCE flow. The verifier stays
//! in the child and the console never receives device or refresh credentials.
use super::*;
use beacongw_core::{InstalledServer, TransportConfig};
use beacongw_gateway::pool::transport::{configure_child_process_platform, is_stdio_disabled};
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::timeout,
};
use url::Url;
use uuid::Uuid;

pub(super) struct Login {
    id: Uuid,
    installation: Uuid,
    landing: Url,
    child: Child,
}

// Only the stock, host-default profile is supported. Never substitute a
// different home or credential file for an account-specific installation.
fn executable(server: &InstalledServer) -> Option<String> {
    if server.server_id != "audible"
        || !server.enabled
        || is_stdio_disabled()
        || server.credential_profile_id.is_some()
        || !server.args_append.is_empty()
    {
        return None;
    }
    let TransportConfig::Stdio {
        command, args, env, ..
    } = server.get_definition()?.transport
    else {
        return None;
    };
    let file = std::path::Path::new(&command);
    (file.is_absolute()
        && !command.contains("${")
        && matches!(
            file.file_name()?.to_str()?,
            "audible-mcp" | "audible-mcp.exe"
        )
        && args.is_empty()
        && env
            .keys()
            .chain(server.env_overrides.keys())
            .all(|k| k == "AUDIBLE_MCP_LAZY"))
    .then_some(command)
}

pub(crate) fn supported(server: &InstalledServer) -> bool {
    executable(server).is_some()
}

fn landing_url(login: &Url) -> Result<Url> {
    ensure!(
        login.scheme() == "https"
            && login.path() == "/ap/signin"
            && login.username().is_empty()
            && login.password().is_none()
            && login.port().is_none()
            && matches!(
                login.host_str(),
                Some(
                    "www.amazon.com"
                        | "www.amazon.co.uk"
                        | "www.amazon.de"
                        | "www.amazon.fr"
                        | "www.amazon.ca"
                        | "www.amazon.it"
                        | "www.amazon.com.au"
                        | "www.amazon.in"
                        | "www.amazon.co.jp"
                        | "www.amazon.es"
                        | "www.amazon.com.br"
                )
            ),
        "Unexpected Amazon sign-in URL"
    );
    Ok(login.join("/ap/maplanding")?)
}

fn valid_redirect(raw: &str, landing: &Url) -> bool {
    if raw.len() > 16384 || raw.contains(char::is_control) {
        return false;
    }
    let Ok(mut url) = Url::parse(raw) else {
        return false;
    };
    let mut codes = url
        .query_pairs()
        .filter(|(k, _)| k == "openid.oa2.authorization_code");
    if codes.next().is_none_or(|(_, v)| v.is_empty()) || codes.next().is_some() {
        return false;
    }
    url.set_query(None);
    url == *landing
}

pub(super) async fn handle(admin: &Admin, action: &str, p: &Value) -> Result<Value> {
    valid_origin(&admin.origin)?;
    let space = p["space_id"].as_str().context("Missing space")?;
    let server = admin
        .control
        .runtime
        .repositories
        .installed_server
        .get_by_server_id(space, "audible")
        .await?
        .context("Audible is not installed")?;
    let program = executable(&server).context("This installation requires host sign-in")?;
    let mut pending = admin.audible.lock().await;
    if action == "audible-start" {
        let locale = p["locale"].as_str().context("Missing marketplace")?;
        ensure!(
            matches!(
                locale,
                "us" | "uk" | "de" | "fr" | "ca" | "it" | "au" | "in" | "jp" | "es" | "br"
            ),
            "Unsupported marketplace"
        );
        let mut cmd = Command::new(program);
        configure_child_process_platform(&mut cmd);
        let mut child = cmd
            .args(["auth", "--profile", "default", "--locale", locale])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("Could not start Audible sign-in")?;
        let mut output = BufReader::new(child.stdout.as_mut().unwrap().take(16384)).lines();
        let line = timeout(Duration::from_secs(8), output.next_line())
            .await
            .context("Audible login timed out")??
            .context("No Audible sign-in URL")?;
        let url = Url::parse(line.trim())?;
        let mut stdout = child.stdout.take().unwrap();
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut stdout, &mut tokio::io::sink()).await;
        });
        let landing = landing_url(&url)?;
        let id = Uuid::new_v4();
        *pending = Some(Login {
            id,
            installation: server.id,
            landing,
            child,
        });
        let slot = admin.audible.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(600)).await;
            let mut guard = slot.lock().await;
            if guard.as_ref().is_some_and(|l| l.id == id) {
                guard.take();
            }
        });
        return Ok(json!({"id":id,"url":url.as_str()}));
    }
    let id: Uuid = serde_json::from_value(p["id"].clone())?;
    let login = pending
        .as_ref()
        .filter(|l| l.id == id && l.installation == server.id)
        .context("Sign-in expired. Start again.")?;
    if action == "audible-cancel" {
        pending.take();
        return Ok(json!({}));
    }
    let raw = p["redirect"].as_str().unwrap_or("").trim();
    ensure!(
        valid_redirect(raw, &login.landing),
        "Paste the full Amazon redirect URL for this marketplace."
    );
    let mut child = pending.take().unwrap().child;
    timeout(Duration::from_secs(45), async {
        let mut input = child.stdin.take().unwrap();
        input.write_all(raw.as_bytes()).await?;
        input.write_all(b"\n").await?;
        drop(input);
        Ok::<_, std::io::Error>(child.wait().await?.success())
    })
    .await
    .context("Audible sign-in timed out. Start again.")??
    .then_some(())
    .context("Audible sign-in failed. Start again.")?;
    drop(pending);
    manage::reconnect(&admin.control, server, false).await?;
    beacongw_gateway::mcp::recovery::signed_in(space, "audible");
    Ok(json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_requires_a_single_code_for_the_original_marketplace() {
        let login = Url::parse("https://www.amazon.co.uk/ap/signin").unwrap();
        let landing = landing_url(&login).unwrap();
        let good = "https://www.amazon.co.uk/ap/maplanding?openid.oa2.authorization_code=test";
        assert!(valid_redirect(good, &landing));
        for bad in [
            good.replace(".co.uk", ".com"),
            good.replace("https:", "http:"),
            good.replace("maplanding", "other"),
            good.replace("=test", "="),
            format!("{good}&openid.oa2.authorization_code=other"),
            format!("{good}\nextra"),
        ] {
            assert!(!valid_redirect(&bad, &landing));
        }
        assert!(
            landing_url(&Url::parse("https://www.amazon.com.invalid/ap/signin").unwrap()).is_err()
        );
    }
}
