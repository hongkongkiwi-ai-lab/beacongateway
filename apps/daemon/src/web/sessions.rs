use super::{identity::Provider, *};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use ring::{hmac, signature};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tokio::sync::Mutex;
use uuid::Uuid;
use webauthn_rs::prelude::{
    Passkey, PasskeyAuthentication, PasskeyRegistration, Webauthn, WebauthnBuilder,
};

const MONTH: i64 = 30 * 86400;
const SESSION: i64 = 8 * 3600;
fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
fn random() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}
fn bearer(headers: &HeaderMap) -> &str {
    headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default()
}
fn matches_token(headers: &HeaderMap, token: &str) -> bool {
    bool::from(bearer(headers).as_bytes().ct_eq(token.as_bytes()))
}
#[derive(Serialize, Deserialize, Clone)]
enum Credential {
    Browser(String),
    Passkey(Box<Passkey>),
}
#[derive(Serialize, Deserialize, Clone)]
struct Device {
    id: String,
    name: String,
    expires: Option<i64>,
    origin: String,
    key: Credential,
}
struct Session {
    origin: String,
    device: Option<String>,
    expires: i64,
}
enum Challenge {
    Browser(String),
    Register(Box<PasskeyRegistration>, String),
    Login(Box<PasskeyAuthentication>),
}
#[derive(Default)]
struct Store {
    sessions: HashMap<String, Session>,
    challenges: HashMap<String, (i64, u64, String, Challenge)>,
    next_challenge_seq: u64,
}
impl Store {
    fn prune(&mut self) {
        self.sessions.retain(|_, v| v.expires > now());
        self.challenges.retain(|_, v| v.0 > now());
    }
    fn issue(&mut self, origin: &str, device: Option<&Device>, until: i64) -> Result<Value> {
        self.prune();
        ensure!(
            self.sessions.len() < 512 && until > now(),
            "session unavailable"
        );
        let key = random();
        let expires = until.min(now() + SESSION);
        self.sessions.insert(
            key.clone(),
            Session {
                origin: origin.into(),
                device: device.map(|d| d.id.clone()),
                expires,
            },
        );
        Ok(json!({"session":key,"expires":expires}))
    }
    fn challenge(&mut self, origin: &str, flow: Challenge, options: Value) -> Result<Value> {
        self.prune();
        while self.challenges.len() >= 128 {
            if let Some(oldest_key) = self
                .challenges
                .iter()
                .min_by_key(|(_, (exp, seq, _, _))| (*exp, *seq))
                .map(|(k, _)| k.clone())
            {
                self.challenges.remove(&oldest_key);
            } else {
                break;
            }
        }
        let id = random();
        let seq = self.next_challenge_seq;
        self.next_challenge_seq = self.next_challenge_seq.wrapping_add(1);
        self.challenges
            .insert(id.clone(), (now() + 120, seq, origin.into(), flow));
        Ok(json!({"challenge":id,"options":options}))
    }
    fn take(&mut self, origin: &str, p: &Value) -> Result<Challenge> {
        let (exp, _, source, flow) = self
            .challenges
            .remove(p["challenge"].as_str().context("challenge")?)
            .context("unknown challenge")?;
        ensure!(source == origin && exp > now(), "invalid challenge");
        Ok(flow)
    }
    fn session(&self, origin: &str, headers: &HeaderMap) -> Option<&Session> {
        self.sessions
            .get(bearer(headers))
            .filter(|s| s.expires > now() && s.origin == origin)
    }
}
pub(super) struct Auth {
    provider: Provider,
    store: Mutex<Store>,
    alias: Option<String>,
    storage: String,
}
impl Auth {
    pub(super) fn new(provider: Provider, origin: &str) -> Result<Self> {
        let mut alias = None;
        let mut storage = String::new();
        match &provider {
            Provider::Local(token) => {
                let key = hmac::Key::new(hmac::HMAC_SHA256, token.as_bytes());
                storage = format!(
                    "console.devices.{}",
                    hex::encode(hmac::sign(&key, origin.as_bytes()).as_ref())
                );
                if origin.starts_with("http://127.0.0.1:") {
                    alias = Some(origin.replace("127.0.0.1", "localhost"))
                }
            }
            Provider::Access(_) => ensure!(
                origin.starts_with("https://"),
                "Access requires a public HTTPS admin origin"
            ),
            Provider::Oidc(_) => {
                valid_origin(origin)?;
            }
        }
        Ok(Self {
            provider,
            store: Mutex::default(),
            alias,
            storage,
        })
    }
    fn origin<'a>(&self, canonical: &str, headers: &'a HeaderMap) -> Result<&'a str> {
        let origin = headers.get("origin").context("origin required")?.to_str()?;
        ensure!(
            origin == canonical || self.alias.as_deref() == Some(origin),
            "wrong origin"
        );
        let host = headers
            .get("host")
            .and_then(|h| h.to_str().ok())
            .context("host required")?;
        ensure!(
            origin
                .split_once("://")
                .is_some_and(|(_, v)| v.eq_ignore_ascii_case(host)),
            "wrong host"
        );
        Ok(origin)
    }
    pub(super) async fn authorized(&self, canonical: &str, headers: &HeaderMap) -> bool {
        if let Provider::Local(token) = &self.provider {
            if matches_token(headers, token) {
                return headers
                    .get("origin")
                    .is_none_or(|h| h.as_bytes() == canonical.as_bytes());
            }
        }
        let Ok(origin) = self.origin(canonical, headers) else {
            return false;
        };
        if let Provider::Access(access) = &self.provider {
            return access.check(headers).await.is_ok();
        }
        self.store.lock().await.session(origin, headers).is_some()
    }
}
fn webauthn(origin: &str) -> Result<Webauthn> {
    let url = valid_origin(origin)?;
    Ok(
        WebauthnBuilder::new(url.domain().context("passkeys require a domain")?, &url)?
            .rp_name("Beacon Gateway")
            .build()?,
    )
}
fn name(p: &Value) -> String {
    p["name"]
        .as_str()
        .unwrap_or("Browser")
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect()
}
async fn handle(admin: &Admin, headers: &HeaderMap, op: &str, p: Value) -> Result<Value> {
    let auth = &admin.auth;
    let origin = auth.origin(&admin.origin, headers)?;
    let local = match &auth.provider {
        Provider::Access(access) => {
            access.check(headers).await?;
            ensure!(op == "info", "Access only");
            return Ok(json!({"mode":"cloudflare"}));
        }
        Provider::Oidc(oidc) => {
            if op == "info" {
                return Ok(json!({"mode":"oidc","google":oidc.is_google()}));
            }
            if op == "logout" {
                auth.store.lock().await.sessions.remove(bearer(headers));
                return Ok(json!({}));
            }
            ensure!(matches!(op, "oidc-start" | "oidc-finish"), "OIDC only");
            let result = oidc.exchange(origin, op, &p).await?;
            if op == "oidc-start" {
                return Ok(result);
            }
            return auth.store.lock().await.issue(
                origin,
                None,
                result["expires"].as_i64().context("expiry")?,
            );
        }
        Provider::Local(token) => token,
    };
    let secure = valid_origin(origin).is_ok();
    if op == "info" {
        return Ok(
            json!({"mode":"local","remember":secure,"passkeys":webauthn(origin).is_ok(),"alias":auth.alias}),
        );
    }
    let mut store = auth.store.lock().await;
    store.prune();
    if op == "login" && p["publicKey"].is_null() {
        ensure!(matches_token(headers, local), "invalid token");
        return store.issue(origin, None, now() + SESSION);
    }
    let current = store.session(origin, headers).map(|s| s.device.clone());
    if op == "logout" && current.as_ref().is_some_and(Option::is_none) {
        store.sessions.remove(bearer(headers));
        return Ok(json!({}));
    }
    ensure!(secure, "secure context required");
    let settings = &admin.control.runtime.repositories.app_settings;
    let mut devices: Vec<Device> = match settings.get(&auth.storage).await? {
        Some(v) => serde_json::from_str(&v)?,
        None => vec![],
    };
    devices.retain(|d| d.expires.is_none_or(|end| end > now()));
    let save = |v: Vec<Device>| async move {
        settings
            .set(&auth.storage, &serde_json::to_string(&v)?)
            .await
    };
    match op {
        "login" => {
            ensure!(
                matches_token(headers, local) && devices.len() < 64,
                "invalid enrollment"
            );
            let key = p["publicKey"].as_str().context("public key")?;
            let raw = B64.decode(key)?;
            ensure!(raw.len() == 65 && raw[0] == 4, "invalid key");
            let expires = now() + MONTH;
            let d = Device {
                id: random(),
                name: name(&p),
                origin: origin.into(),
                expires: Some(expires),
                key: Credential::Browser(key.into()),
            };
            devices.push(d.clone());
            save(devices).await?;
            let mut result = store.issue(origin, Some(&d), expires)?;
            result["id"] = json!(d.id);
            Ok(result)
        }
        "list" => {
            let current = current.context("sign in required")?;
            Ok(json!(devices.iter().map(|d|json!({"id":d.id,"name":d.name,"origin":d.origin,"current":Some(&d.id)==current.as_ref(),"expires":d.expires,"passkey":matches!(d.key,Credential::Passkey(_))})).collect::<Vec<_>>()))
        }
        "logout" | "revoke" => {
            let current = current.context("sign in required")?;
            let id = if op == "logout" {
                let id = current.as_deref().context("missing device")?;
                if devices
                    .iter()
                    .any(|d| d.id == id && matches!(d.key, Credential::Passkey(_)))
                {
                    store.sessions.remove(bearer(headers));
                    return Ok(json!({}));
                }
                id
            } else {
                p["id"].as_str().context("id")?
            };
            devices.retain(|d| d.id != id);
            save(devices).await?;
            store
                .sessions
                .retain(|_, s| s.device.as_deref() != Some(id));
            Ok(json!({}))
        }
        "resume-start" => {
            let id = p["id"].as_str().context("id")?;
            ensure!(
                devices.iter().any(|d| d.id == id
                    && d.origin == origin
                    && matches!(d.key, Credential::Browser(_))),
                "unknown browser"
            );
            store.challenge(origin, Challenge::Browser(id.into()), Value::Null)
        }
        "resume-finish" => {
            let Challenge::Browser(id) = store.take(origin, &p)? else {
                anyhow::bail!("wrong flow")
            };
            let d = devices
                .iter()
                .find(|d| d.id == id && d.origin == origin)
                .context("device removed")?;
            let Credential::Browser(key) = &d.key else {
                anyhow::bail!("wrong device")
            };
            let sig = B64.decode(p["signature"].as_str().context("signature")?)?;
            signature::UnparsedPublicKey::new(
                &signature::ECDSA_P256_SHA256_FIXED,
                B64.decode(key)?,
            )
            .verify(
                p["challenge"].as_str().context("challenge")?.as_bytes(),
                &sig,
            )
            .map_err(|_| anyhow::anyhow!("invalid signature"))?;
            store.issue(origin, Some(d), d.expires.context("expiry")?)
        }
        "register-start" | "passkey-start" => {
            let wa = webauthn(origin)?;
            let keys: Vec<_> = devices
                .iter()
                .filter(|d| d.origin == origin)
                .filter_map(|d| match &d.key {
                    Credential::Passkey(k) => Some(k.as_ref().clone()),
                    _ => None,
                })
                .collect();
            if op == "register-start" {
                ensure!(
                    matches_token(headers, local) && devices.len() < 64,
                    "administrator token required"
                );
                let (options, state) = wa.start_passkey_registration(
                    Uuid::new_v4(),
                    "administrator",
                    "Beacon Gateway",
                    Some(keys.iter().map(|k| k.cred_id().clone()).collect()),
                )?;
                store.challenge(
                    origin,
                    Challenge::Register(Box::new(state), name(&p)),
                    json!(options.public_key),
                )
            } else {
                ensure!(!keys.is_empty(), "no passkeys");
                let (options, state) = wa.start_passkey_authentication(&keys)?;
                store.challenge(
                    origin,
                    Challenge::Login(Box::new(state)),
                    json!(options.public_key),
                )
            }
        }
        "register-finish" => {
            let Challenge::Register(state, name) = store.take(origin, &p)? else {
                anyhow::bail!("wrong flow")
            };
            ensure!(
                matches_token(headers, local) && devices.len() < 64,
                "invalid enrollment"
            );
            let key = webauthn(origin)?.finish_passkey_registration(
                &serde_json::from_value(p["credential"].clone())?,
                &state,
            )?;
            ensure!(
                !devices
                    .iter()
                    .any(|d| matches!(&d.key,Credential::Passkey(k) if k.cred_id()==key.cred_id())),
                "duplicate passkey"
            );
            devices.push(Device {
                id: random(),
                origin: origin.into(),
                name,
                expires: None,
                key: Credential::Passkey(Box::new(key)),
            });
            save(devices).await?;
            Ok(json!({}))
        }
        "passkey-finish" => {
            let Challenge::Login(state) = store.take(origin, &p)? else {
                anyhow::bail!("wrong flow")
            };
            let result = webauthn(origin)?.finish_passkey_authentication(
                &serde_json::from_value(p["credential"].clone())?,
                &state,
            )?;
            let d = devices
                .iter_mut()
                .find(|d| {
                    d.origin == origin
                        && matches!(&d.key,Credential::Passkey(k) if k.cred_id()==result.cred_id())
                })
                .context("passkey removed")?;
            if let Credential::Passkey(k) = &mut d.key {
                k.update_credential(&result);
            }
            let d = d.clone();
            save(devices).await?;
            store.issue(origin, Some(&d), now() + SESSION)
        }
        _ => anyhow::bail!("unknown action"),
    }
}
pub(super) async fn endpoint(
    State(admin): State<Arc<Admin>>,
    Path(op): Path<String>,
    headers: HeaderMap,
    Json(p): Json<Value>,
) -> Response {
    match handle(&admin, &headers, &op, p).await {
        Ok(v) => Json(v).into_response(),
        Err(_) => StatusCode::UNAUTHORIZED.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ORIGIN: &str = "http://127.0.0.1:45820";
    fn headers(secret: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("origin", ORIGIN.parse().unwrap());
        h.insert("host", "127.0.0.1:45820".parse().unwrap());
        h.insert("authorization", format!("Bearer {secret}").parse().unwrap());
        h
    }
    #[tokio::test]
    async fn local_tokens_sessions_and_origin_boundaries() {
        let auth = Auth::new(Provider::Local(Zeroizing::new("fixture".into())), ORIGIN).unwrap();
        assert!(auth.authorized(ORIGIN, &headers("fixture")).await);
        assert!(!auth.authorized(ORIGIN, &headers("other")).await);
        let mut h = headers("fixture");
        h.insert("origin", "https://other.example".parse().unwrap());
        assert!(!auth.authorized(ORIGIN, &h).await);
        let mut store = auth.store.lock().await;
        let session = store.issue(ORIGIN, None, now() + MONTH).unwrap();
        assert!(session["expires"].as_i64().unwrap() <= now() + SESSION);
        let id = session["session"].as_str().unwrap();
        drop(store);
        let mut h = headers(id);
        assert!(auth.authorized(ORIGIN, &h).await);
        h.insert("host", "localhost:45820".parse().unwrap());
        assert!(!auth.authorized(ORIGIN, &h).await);
        h.insert("origin", "http://localhost:45820".parse().unwrap());
        assert!(!auth.authorized(ORIGIN, &h).await);
        auth.store
            .lock()
            .await
            .sessions
            .get_mut(id)
            .unwrap()
            .expires = now() - 1;
        assert!(!auth.authorized(ORIGIN, &headers(id)).await);
    }
    #[test]
    fn browser_challenges_are_single_use_and_origin_bound() {
        let mut store = Store::default();
        for valid in [false, true] {
            let p = store
                .challenge(ORIGIN, Challenge::Browser("fixture".into()), Value::Null)
                .unwrap();
            assert_eq!(
                store
                    .take(
                        if valid {
                            ORIGIN
                        } else {
                            "https://elsewhere.example"
                        },
                        &p
                    )
                    .is_ok(),
                valid
            );
            assert!(store.take(ORIGIN, &p).is_err());
        }
        assert!(webauthn(ORIGIN).is_err());
        assert!(webauthn("http://localhost:45820").is_ok());
        assert!(webauthn("http://console.lan").is_err());
    }
    #[test]
    fn challenge_evicts_oldest_under_flood() {
        let mut store = Store::default();
        let first = store
            .challenge(ORIGIN, Challenge::Browser("first".into()), Value::Null)
            .unwrap();
        let mut last = first.clone();
        for i in 1..140 {
            last = store
                .challenge(ORIGIN, Challenge::Browser(format!("dev-{i}")), Value::Null)
                .unwrap();
        }
        assert_eq!(store.challenges.len(), 128);
        // Oldest challenge was evicted; newest challenge succeeds.
        assert!(store.take(ORIGIN, &first).is_err());
        assert!(store.take(ORIGIN, &last).is_ok());
    }
}
