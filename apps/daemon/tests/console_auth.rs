use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use reqwest::{Client, StatusCode};
use ring::{
    rand::SystemRandom,
    signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING},
};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::{sleep, timeout};

#[tokio::test]
async fn browser_trust_requires_proof_and_revocation_ends_all_associated_sessions() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("test-token");
    let secret = uuid::Uuid::new_v4().to_string();
    std::fs::write(&file, &secret).unwrap();
    let gateway = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let origin = format!("http://127.0.0.1:{port}");
    let gateway_port = gateway.local_addr().unwrap().port().to_string();
    drop(gateway);
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_beacongw-server"))
        .arg("--data-dir")
        .arg(root.path().join("data"))
        .args(["--key-provider", "file", "--port", &gateway_port])
        .env("XDG_RUNTIME_DIR", root.path())
        .env("BEACONGW_ADMIN_HOST", "127.0.0.1")
        .env("BEACONGW_ADMIN_AUTH", "local")
        .env("BEACONGW_ADMIN_ORIGIN", &origin)
        .env("BEACONGW_ADMIN_TOKEN_FILE", file)
        .env("BEACONGW_ADMIN_PORT", port.to_string())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let http = Client::builder().no_proxy().build().unwrap();
    timeout(Duration::from_secs(20), async {
        while http.get(&origin).send().await.is_err() {
            assert!(
                child.try_wait().unwrap().is_none(),
                "daemon exited before console was ready"
            );
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    let request = |path: &str, auth: &str, body: Value| {
        http.post(format!("{origin}/{path}"))
            .header("Origin", &origin)
            .bearer_auth(auth)
            .json(&body)
            .send()
    };
    let rng = SystemRandom::new();
    let alg = &ECDSA_P256_SHA256_FIXED_SIGNING;
    let pk = EcdsaKeyPair::generate_pkcs8(alg, &rng).unwrap();
    let key = EcdsaKeyPair::from_pkcs8(alg, pk.as_ref(), &rng).unwrap();
    let login = json!({"name":"fixture","publicKey":B64.encode(key.public_key())});
    assert_eq!(
        request("console/session/login", "wrong", login.clone())
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let registered: Value = request("console/session/login", &secret, login)
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session = registered["session"].as_str().unwrap();
    let start = json!({"id":registered["id"]});
    let challenge: Value = request("console/session/resume-start", "none", start.clone())
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let value = challenge["challenge"].as_str().unwrap();
    let proof =
        json!({"challenge":value,"signature":B64.encode(key.sign(&rng,value.as_bytes()).unwrap())});
    let result: Value = request("console/session/resume-finish", "none", proof.clone())
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let resumed = result["session"].as_str().unwrap();
    assert_ne!(session, resumed);
    assert_eq!(
        request("console/session/resume-finish", "none", proof)
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request("api/ping", resumed, json!({}))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    request("console/session/revoke", session, start.clone())
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    for credential in [session, resumed] {
        assert_eq!(
            request("api/ping", credential, json!({}))
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        request("console/session/resume-start", "none", start)
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    child.kill().await.unwrap();
}
