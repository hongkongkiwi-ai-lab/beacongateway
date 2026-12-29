use super::*;
use jsonwebtoken::{decode, decode_header, jwk::JwkSet, Algorithm, DecodingKey, Validation};
use openidconnect::{
    core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata},
    AuthorizationCode, ClientId, ClientSecret, CsrfToken, IssuerUrl, Nonce, PkceCodeChallenge,
    PkceCodeVerifier, RedirectUrl, Scope, TokenResponse,
};
use serde::Deserialize;
use std::collections::HashMap;
use tokio::sync::Mutex;

pub(super) enum Provider {
    Local(Zeroizing<String>),
    Access(Access),
    Oidc(Oidc),
}

fn required(key: &str) -> Result<String> {
    env::var(key)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .with_context(|| format!("missing {key}"))
}
fn emails() -> Result<Vec<String>> {
    let list: Vec<_> = required("BEACONGW_ADMIN_EMAILS")?
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    ensure!(
        list.iter()
            .all(|s| s.contains('@') && !s.contains('*') && !s.contains(char::is_whitespace)),
        "list exact administrator emails"
    );
    Ok(list)
}
fn secret(path: std::ffi::OsString) -> Result<Zeroizing<String>> {
    let raw = Zeroizing::new(std::fs::read_to_string(path).context("reading console secret")?);
    ensure!(!raw.trim().is_empty(), "empty console secret");
    Ok(Zeroizing::new(raw.trim().to_owned()))
}
impl Provider {
    pub(super) fn configured() -> Result<Option<Self>> {
        let mode = match env::var("BEACONGW_ADMIN_AUTH") {
            Ok(mode) => mode,
            Err(env::VarError::NotPresent) => "local".into(),
            Err(e) => return Err(e.into()),
        };
        let token = env::var_os("BEACONGW_ADMIN_TOKEN_FILE");
        Ok(Some(match mode.as_str() {
            "local" => {
                let Some(path) = token else {
                    ensure!(
                        env::var_os("BEACONGW_ADMIN_AUTH").is_none(),
                        "local mode requires an administrator token file"
                    );
                    return Ok(None);
                };
                let token = secret(path)?;
                ensure!(
                    token.len() >= 32 && token.bytes().all(|b| b.is_ascii_graphic()),
                    "use an administrator token of at least 32 printable characters"
                );
                Self::Local(token)
            }
            "cloudflare" => {
                let issuer = required("BEACONGW_ACCESS_ISSUER")?;
                let url = url::Url::parse(&issuer)?;
                ensure!(
                    url.scheme() == "https"
                        && url.origin().ascii_serialization() == issuer
                        && url
                            .domain()
                            .is_some_and(|d| d.ends_with(".cloudflareaccess.com")),
                    "expected Cloudflare Access team origin"
                );
                Self::Access(Access {
                    issuer,
                    audience: required("BEACONGW_ACCESS_AUD")?,
                    emails: emails()?,
                    keys: Mutex::new(None),
                    http: beacongw_core::proxy::apply_proxy(
                        reqwest::Client::builder()
                            .https_only(true)
                            .redirect(reqwest::redirect::Policy::none())
                            .timeout(Duration::from_secs(8)),
                    )
                    .map_err(|e| anyhow::anyhow!(e))?
                    .build()?,
                })
            }
            "oidc" | "google" => {
                let issuer = IssuerUrl::new(if mode == "google" {
                    "https://accounts.google.com".into()
                } else {
                    required("BEACONGW_OIDC_ISSUER")?
                })?;
                ensure!(
                    issuer.url().scheme() == "https",
                    "OIDC issuer must use HTTPS"
                );
                Self::Oidc(Oidc {
                    issuer,
                    client: ClientId::new(required("BEACONGW_OIDC_CLIENT_ID")?),
                    secret: secret(required("BEACONGW_OIDC_SECRET_FILE")?.into())?,
                    emails: emails()?,
                    flows: Mutex::default(),
                    http: openidconnect::reqwest::Client::builder()
                        .https_only(true)
                        .redirect(openidconnect::reqwest::redirect::Policy::none())
                        .timeout(Duration::from_secs(10))
                        .build()?,
                })
            }
            _ => anyhow::bail!("unknown BEACONGW_ADMIN_AUTH"),
        }))
    }
}
pub(super) struct Access {
    issuer: String,
    audience: String,
    emails: Vec<String>,
    keys: Mutex<Option<(std::time::Instant, JwkSet)>>,
    http: reqwest::Client,
}
#[derive(Deserialize)]
struct Claims {
    email: String,
    sub: String,
    #[serde(rename = "type")]
    kind: String,
}
impl Access {
    fn verify(&self, raw: &str, keys: &JwkSet) -> Result<()> {
        let kid = decode_header(raw)?.kid.context("missing key id")?;
        let key = DecodingKey::from_jwk(keys.find(&kid).context("unknown key")?)?;
        let mut rules = Validation::new(Algorithm::RS256);
        rules.set_issuer(&[&self.issuer]);
        rules.set_audience(&[&self.audience]);
        rules.set_required_spec_claims(&["iss", "aud", "exp", "sub"]);
        rules.validate_nbf = true;
        rules.leeway = 0;
        let claims = decode::<Claims>(raw, &key, &rules)?.claims;
        ensure!(
            claims.kind == "app"
                && !claims.sub.is_empty()
                && self.emails.contains(&claims.email.to_ascii_lowercase()),
            "administrator required"
        );
        Ok(())
    }
    pub(super) async fn check(&self, headers: &HeaderMap) -> Result<()> {
        let raw = headers
            .get("cf-access-jwt-assertion")
            .context("missing assertion")?
            .to_str()?;
        let mut cache = self.keys.lock().await;
        if cache
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(300))
        {
            let keys = self
                .http
                .get(format!("{}/cdn-cgi/access/certs", self.issuer))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            *cache = Some((std::time::Instant::now(), keys));
        }
        self.verify(raw, &cache.as_ref().context("missing keys")?.1)
    }
}

pub(super) struct Oidc {
    issuer: IssuerUrl,
    client: ClientId,
    secret: Zeroizing<String>,
    emails: Vec<String>,
    http: openidconnect::reqwest::Client,
    flows: Mutex<HashMap<String, Flow>>,
}
struct Flow {
    nonce: Nonce,
    verifier: PkceCodeVerifier,
    expires: i64,
    binding: String,
}
impl Oidc {
    pub(super) fn is_google(&self) -> bool {
        self.issuer.as_str() == "https://accounts.google.com"
    }

    pub(super) async fn exchange(&self, origin: &str, op: &str, p: &Value) -> Result<Value> {
        let now = chrono::Utc::now().timestamp();
        let flow = if op == "oidc-finish" {
            let mut flows = self.flows.lock().await;
            let state = p["state"].as_str().context("state")?;
            let f = flows.get(state).context("unknown state")?;
            ensure!(
                f.expires > now && p["binding"] == f.binding,
                "invalid browser binding"
            );
            flows.remove(state)
        } else {
            None
        };
        let metadata =
            CoreProviderMetadata::discover_async(self.issuer.clone(), &self.http).await?;
        ensure!(
            metadata.authorization_endpoint().url().scheme() == "https",
            "HTTPS authorization required"
        );
        let client = CoreClient::from_provider_metadata(
            metadata,
            self.client.clone(),
            Some(ClientSecret::new(self.secret.to_string())),
        )
        .set_redirect_uri(RedirectUrl::new(format!("{origin}/console/callback"))?);
        if let Some(flow) = flow {
            let response = client
                .exchange_code(AuthorizationCode::new(
                    p["code"].as_str().context("missing code")?.to_owned(),
                ))?
                .set_pkce_verifier(flow.verifier)
                .request_async(&self.http)
                .await?;
            let id = response.id_token().context("missing ID token")?;
            let claims = id.claims(&client.id_token_verifier(), &flow.nonce)?;
            ensure!(
                claims.issue_time().timestamp() <= chrono::Utc::now().timestamp() + 60,
                "ID token issued in future"
            );
            let email = claims
                .email()
                .context("email required")?
                .as_str()
                .to_ascii_lowercase();
            ensure!(
                claims.email_verified() == Some(true)
                    && self.emails.contains(&email)
                    && !claims.subject().as_str().is_empty(),
                "administrator required"
            );
            ensure!(
                claims.authorized_party().is_none_or(|a| a == &self.client)
                    && (claims.audiences().len() == 1 || claims.authorized_party().is_some()),
                "invalid authorized party"
            );
            return Ok(json!({"expires":claims.expiration().timestamp()}));
        }
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let (url, state, nonce) = client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .add_scope(Scope::new("email".into()))
            .set_pkce_challenge(challenge)
            .url();
        let mut flows = self.flows.lock().await;
        flows.retain(|_, f| f.expires > now);
        ensure!(flows.len() < 64, "too many sign-ins");
        let binding = uuid::Uuid::new_v4().to_string();
        flows.insert(
            state.secret().clone(),
            Flow {
                nonce,
                verifier,
                expires: now + 300,
                binding: binding.clone(),
            },
        );
        Ok(json!({"url":url.to_string(),"binding":binding}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
    use jsonwebtoken::{encode, EncodingKey, Header};

    fn signing_key() -> (EncodingKey, Value) {
        let rsa = openssl::rsa::Rsa::generate(2048).unwrap();
        let jwks = json!({"keys":[{"kid":"test","alg":"RS256","kty":"RSA","use":"sig","n":B64.encode(rsa.n().to_vec()),"e":B64.encode(rsa.e().to_vec())}]});
        (
            EncodingKey::from_rsa_der(&rsa.private_key_to_der().unwrap()),
            jwks,
        )
    }
    fn signed(key: &EncodingKey, claims: &Value) -> String {
        let mut h = Header::new(Algorithm::RS256);
        h.kid = Some("test".into());
        encode(&h, claims, key).unwrap()
    }

    #[tokio::test]
    async fn access_requires_an_allowed_signed_identity_on_every_request() {
        let (key, jwks) = signing_key();
        let issuer = "https://fixture.cloudflareaccess.com";
        let access = Access {
            issuer: issuer.into(),
            audience: "gateway".into(),
            emails: vec!["admin@example.com".into()],
            http: reqwest::Client::new(),
            keys: Mutex::new(Some((
                std::time::Instant::now(),
                serde_json::from_value(jwks).unwrap(),
            ))),
        };
        let origin = "https://console.example.com";
        let auth = sessions::Auth::new(Provider::Access(access), origin).unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("origin", origin.parse().unwrap());
        headers.insert("host", "console.example.com".parse().unwrap());
        headers.insert("authorization", "Bearer fixture".parse().unwrap());
        headers.insert(
            "cf-access-authenticated-user-email",
            "admin@example.com".parse().unwrap(),
        );
        assert!(!auth.authorized(origin, &headers).await);
        let claims = json!({"sub":"admin","type":"app","email":"admin@example.com","iss":issuer,"aud":["gateway"],"exp":chrono::Utc::now().timestamp()+600});
        headers.insert(
            "cf-access-jwt-assertion",
            signed(&key, &claims).parse().unwrap(),
        );
        assert!(auth.authorized(origin, &headers).await);
        for (field, value) in [
            ("sub", json!("")),
            ("type", json!("org")),
            ("email", json!("user@example.com")),
            ("iss", json!("https://wrong.example")),
            ("aud", json!(["another"])),
            ("exp", json!(1)),
        ] {
            let mut invalid = claims.clone();
            invalid[field] = value;
            headers.insert(
                "cf-access-jwt-assertion",
                signed(&key, &invalid).parse().unwrap(),
            );
            assert!(!auth.authorized(origin, &headers).await, "{field}");
        }
        headers.insert(
            "cf-access-jwt-assertion",
            signed(&signing_key().0, &claims).parse().unwrap(),
        );
        assert!(!auth.authorized(origin, &headers).await);
    }

    #[tokio::test]
    async fn oidc_checks_browser_binding_nonce_and_verified_email() {
        let (key, jwks) = signing_key();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let issuer = format!("http://{}", listener.local_addr().unwrap());
        let metadata = json!({"issuer":issuer,"authorization_endpoint":"https://example.com/auth","token_endpoint":format!("{issuer}/token"),"jwks_uri":format!("{issuer}/keys"),"response_types_supported":["code"],"subject_types_supported":["public"],"id_token_signing_alg_values_supported":["RS256"]});
        let token = Arc::new(Mutex::new(String::new()));
        let fixture = token.clone();
        let router=Router::new()
            .route("/.well-known/openid-configuration",get(move ||async move{Json(metadata)}))
            .route("/keys",get(move ||async move{Json(jwks)}))
            .route("/token",post(move |body:String|async move{
                assert!(body.contains("code_verifier="));
                Json(json!({"token_type":"Bearer","access_token":"test","id_token":fixture.lock().await.clone()}))
            }));
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let oidc = Oidc {
            issuer: IssuerUrl::new(issuer.clone()).unwrap(),
            client: ClientId::new("console".into()),
            secret: Zeroizing::new("fixture".into()),
            emails: vec!["admin@example.com".into()],
            http: openidconnect::reqwest::Client::builder()
                .no_proxy()
                .build()
                .unwrap(),
            flows: Mutex::default(),
        };
        let origin = "http://127.0.0.1:45820";
        for (field, value) in [
            ("valid", json!(true)),
            ("email_verified", json!(false)),
            ("email", json!("other@example.com")),
            ("nonce", json!("wrong")),
            ("aud", json!("other")),
            ("exp", json!(1)),
            ("iat", json!(chrono::Utc::now().timestamp() + 3600)),
        ] {
            let start = oidc
                .exchange(origin, "oidc-start", &json!({}))
                .await
                .unwrap();
            let url = url::Url::parse(start["url"].as_str().unwrap()).unwrap();
            let params: HashMap<_, _> = url.query_pairs().collect();
            assert_eq!(params["code_challenge_method"], "S256");
            assert_eq!(params["redirect_uri"], format!("{origin}/console/callback"));
            let now = chrono::Utc::now().timestamp();
            let mut claims = json!({"iss":issuer,"sub":"id","aud":"console","iat":now,"exp":now+600,"nonce":params["nonce"],"email":"admin@example.com","email_verified":true});
            claims[field] = value;
            *token.lock().await = signed(&key, &claims);
            let mut input = json!({"code":"test","state":params["state"],"binding":"wrong"});
            assert!(oidc.exchange(origin, "oidc-finish", &input).await.is_err());
            input["binding"] = start["binding"].clone();
            let result = oidc.exchange(origin, "oidc-finish", &input).await;
            assert_eq!(result.is_ok(), field == "valid", "{field}: {result:?}");
            assert!(oidc.exchange(origin, "oidc-finish", &input).await.is_err());
        }
        server.abort();
    }
}
