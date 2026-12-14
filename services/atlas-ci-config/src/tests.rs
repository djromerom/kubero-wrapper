use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{HeaderValue, Request},
    routing::get,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};
use tower::ServiceExt;

const RUN: &str = "11111111-1111-4111-8111-111111111111";
const TOKEN: &str = "fixture-configuration-only-token-long-enough";
fn key() -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[42; 32]).unwrap()
}
fn payload() -> Value {
    serde_json::from_str(include_str!("../tests/fixtures/request.json")).unwrap()
}
fn grant() -> Value {
    json!({
        "contract_version":2,"purpose":"configuration","run_id":RUN,
        "project_id":"22222222-2222-4222-8222-222222222222","repo_url":"https://github.com/team/app",
        "branch":"main","commit_sha":"a".repeat(40),"woodpecker_repo_id":11,
        "pipeline_id":null,"pipeline_number":null,"event":"manual","expected_author":"atlas-service",
        "expected_message":format!("MANUAL: atlas:{RUN} @ main"),"woodpecker_url":"https://woodpecker.invalid",
        "registry":"https://registry.invalid","image_repository":"atlas/22222222-2222-4222-8222-222222222222",
        "image_tag":RUN,"platform":"linux/arm64","expires_at":(Utc::now()+chrono::Duration::minutes(5)).to_rfc3339()
    })
}
fn config(origin: &str) -> Config {
    Config {
        listen: "127.0.0.1:0".parse().unwrap(),
        wrapper_url: origin.into(),
        woodpecker_url: "https://woodpecker.invalid".into(),
        token: TOKEN.into(),
        public_key: key().public_key().as_ref().try_into().unwrap(),
        ca_pem: None,
        checkout_image: format!("example.invalid/managed-git@sha256:{}", "a".repeat(64)),
        buildkit_image: format!(
            "example.invalid/buildkit-rootless@sha256:{}",
            "b".repeat(64)
        ),
    }
}
fn signed(body: Vec<u8>, now: i64) -> Request<Body> {
    let params = format!("(\"@request-target\" \"content-digest\");created={now};alg=\"ed25519\"");
    let digest = format!("sha-256=:{}:", STANDARD.encode(Sha256::digest(&body)));
    let base=format!("\"@request-target\": /ciconfig\n\"content-digest\": {digest}\n\"@signature-params\": {params}");
    Request::builder()
        .method("POST")
        .uri("/ciconfig")
        .header("signature-input", format!("{}={params}", signature::LABEL))
        .header("content-digest", digest)
        .header(
            "signature",
            format!(
                "{}=:{}:",
                signature::LABEL,
                STANDARD.encode(key().sign(base.as_bytes()).as_ref())
            ),
        )
        .body(Body::from(body))
        .unwrap()
}
fn verify(request: &Request<Body>, body: &[u8], now: i64) -> bool {
    signature::verify(
        &config("unused").public_key,
        request.method(),
        request.uri(),
        request.headers(),
        body,
        now,
    )
}

#[test]
fn verifies_independent_woodpecker_httpsign_vector() {
    let f: Value =
        serde_json::from_str(include_str!("../tests/fixtures/woodpecker-3.18.json")).unwrap();
    let input = f["signature_input"].as_str().unwrap();
    let now = input
        .split(";created=")
        .nth(1)
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let mut headers = HeaderMap::new();
    for (header, field) in [
        ("signature-input", "signature_input"),
        ("signature", "signature"),
        ("content-digest", "content_digest"),
    ] {
        headers.insert(
            header,
            HeaderValue::from_str(f[field].as_str().unwrap()).unwrap(),
        );
    }
    let key = signature::public_key(f["public_key"].as_str().unwrap()).unwrap();
    assert!(signature::verify(
        &key,
        &Method::POST,
        &"/ciconfig".parse().unwrap(),
        &headers,
        f["body"].as_str().unwrap().as_bytes(),
        now
    ));
}

#[test]
fn verifies_captured_httpsign_client_requests_and_exact_body_bytes() {
    let fixture: Value =
        serde_json::from_str(include_str!("../tests/fixtures/woodpecker-3.18.json")).unwrap();
    let key = signature::public_key(fixture["public_key"].as_str().unwrap()).unwrap();
    let requests = fixture["requests"].as_array().unwrap();
    assert_eq!(requests.len(), 4);
    for (f, expected_name) in
        requests
            .iter()
            .zip(["public", "unicode-configuration", "query", "method"])
    {
        assert_eq!(f["name"], expected_name);
        let body = f["body"].as_str().unwrap().as_bytes();
        assert!(body.ends_with(b"\n")); // json.Encoder.Encode, as in Woodpecker.
        assert_eq!(f["content_type"], "application/json");
        let input = f["signature_input"].as_str().unwrap();
        let params = input.strip_prefix("woodpecker-ci-extensions=").unwrap();
        let now: i64 = params
            .split(";created=")
            .nth(1)
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let digest = f["content_digest"].as_str().unwrap();
        assert_eq!(
            digest,
            format!("sha-256=:{}:", STANDARD.encode(Sha256::digest(body)))
        );
        let mut headers = HeaderMap::new();
        for (header, field) in [
            ("signature-input", "signature_input"),
            ("signature", "signature"),
            ("content-digest", "content_digest"),
        ] {
            headers.insert(header, f[field].as_str().unwrap().parse().unwrap());
        }
        let method: Method = f["method"].as_str().unwrap().parse().unwrap();
        let target = f["target"].as_str().unwrap();
        let uri = target.parse().unwrap();
        // All four requests are genuinely signed by upstream, including the
        // unsupported query/method. Rejection must not rely on a broken signature.
        let base = format!("\"@request-target\": {target}\n\"content-digest\": {digest}\n\"@signature-params\": {params}");
        let encoded = f["signature"]
            .as_str()
            .unwrap()
            .strip_prefix("woodpecker-ci-extensions=:")
            .unwrap()
            .strip_suffix(':')
            .unwrap();
        ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
            .verify(base.as_bytes(), &STANDARD.decode(encoded).unwrap())
            .unwrap();
        let accepted = matches!(expected_name, "public" | "unicode-configuration");
        assert_eq!(
            signature::verify(&key, &method, &uri, &headers, body, now),
            accepted,
            "{expected_name}"
        );
        if accepted {
            // Removing only the JSON encoder's newline still invalidates the digest.
            assert!(!signature::verify(
                &key,
                &method,
                &uri,
                &headers,
                &body[..body.len() - 1],
                now
            ));
            assert!(!signature::verify(
                &key,
                &method,
                &uri,
                &headers,
                body,
                now + 30
            ));
            assert!(!signature::verify(
                &[0; 32], &method, &uri, &headers, body, now
            ));
        }
        if expected_name == "unicode-configuration" {
            let text = std::str::from_utf8(body).unwrap();
            assert!(text.contains("\\u003c\\u003e\\u0026 café 世界"));
        }
    }
}

#[test]
fn rejects_cryptographically_valid_legacy_cavage_ed25519_request() {
    let fixture: Value =
        serde_json::from_str(include_str!("../tests/fixtures/woodpecker-3.18.json")).unwrap();
    let key = signature::public_key(fixture["public_key"].as_str().unwrap()).unwrap();
    let legacy = &fixture["legacy"];
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
        .verify(
            legacy["signature_base"].as_str().unwrap().as_bytes(),
            &STANDARD
                .decode(legacy["signature_bytes"].as_str().unwrap())
                .unwrap(),
        )
        .unwrap();
    let mut headers = HeaderMap::new();
    for name in ["date", "digest", "signature"] {
        headers.insert(name, legacy[name].as_str().unwrap().parse().unwrap());
    }
    let body = legacy["body"].as_str().unwrap().as_bytes();
    let uri = "/ciconfig".parse().unwrap();
    assert!(!signature::verify(
        &key,
        &Method::POST,
        &uri,
        &headers,
        body,
        1800000000
    ));
    // Adding valid RFC 9421 digest/input headers cannot turn a Cavage Signature
    // into an accepted request either (no permissive legacy fallback).
    for (header, field) in [
        ("signature-input", "signature_input"),
        ("content-digest", "content_digest"),
    ] {
        headers.insert(header, fixture[field].as_str().unwrap().parse().unwrap());
    }
    let now = fixture["signature_input"]
        .as_str()
        .unwrap()
        .split(";created=")
        .nth(1)
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(!signature::verify(
        &key,
        &Method::POST,
        &uri,
        &headers,
        body,
        now
    ));
}

#[test]
fn rejects_tampering_ambiguous_headers_and_other_profiles() {
    let body = serde_json::to_vec(&payload()).unwrap();
    let now = 1800000000;
    assert!(verify(&signed(body.clone(), now), &body, now));
    assert!(!verify(&signed(body.clone(), now), b"tampered", now));
    for (name,value) in [
        ("signature-input","woodpecker-ci-extensions=(\"@request-target\");created=1800000000;alg=\"ed25519\""),
        ("signature-input","woodpecker-ci-extensions=(\"@request-target\" \"content-digest\");created=1800000000;alg=\"rsa-pss-sha512\""),
        ("signature-input","woodpecker-ci-extensions=(\"@request-target\" \"content-digest\");created=1800000000;created=1800000000;alg=\"ed25519\""),
        ("signature","woodpecker-ci-extensions=:AAAA:"),
        ("content-digest","sha-256=:AAAA:"),
        ("content-encoding","gzip"),("trailer","signature"),
    ] {
        let mut r=signed(body.clone(),now); r.headers_mut().insert(name,HeaderValue::from_str(value).unwrap());
        assert!(!verify(&r,&body,now),"accepted {name}: {value}");
    }
    for name in ["signature-input", "signature", "content-digest"] {
        let mut r = signed(body.clone(), now);
        let value = r.headers()[name].clone();
        r.headers_mut().append(name, value);
        assert!(!verify(&r, &body, now));
        r.headers_mut().remove(name);
        assert!(!verify(&r, &body, now));
    }
    for path in ["/ciconfig?x=1", "/other", "/%63iconfig"] {
        let mut r = signed(body.clone(), now);
        *r.uri_mut() = path.parse().unwrap();
        assert!(!verify(&r, &body, now));
    }
    let mut r = signed(body.clone(), now);
    *r.method_mut() = Method::GET;
    assert!(!verify(&r, &body, now));
    let r = signed(body.clone(), now);
    assert!(!signature::verify(
        &[0; 32],
        r.method(),
        r.uri(),
        r.headers(),
        &body,
        now
    ));
}

#[test]
fn enforces_freshness_and_rejects_noncanonical_timestamp() {
    let body = b"{}".to_vec();
    let now = 1800000000;
    for offset in [-29, 0, 2] {
        assert!(verify(&signed(body.clone(), now + offset), &body, now));
    }
    for offset in [-30, -31, 3, 1000] {
        assert!(!verify(&signed(body.clone(), now + offset), &body, now));
    }
    for bad in ["01800000000", "+1800000000", "9223372036854775808", "-1"] {
        let mut r = signed(body.clone(), now);
        let value = r.headers()["signature-input"]
            .to_str()
            .unwrap()
            .replace("1800000000", bad);
        r.headers_mut()
            .insert("signature-input", value.parse().unwrap());
        assert!(!verify(&r, &body, now));
    }
}

#[test]
fn validates_public_key_origin_and_managed_image_configuration() {
    let f: Value =
        serde_json::from_str(include_str!("../tests/fixtures/woodpecker-3.18.json")).unwrap();
    assert_eq!(
        signature::public_key(f["public_key"].as_str().unwrap()).unwrap(),
        config("unused").public_key
    );
    for pem in [
        "",
        "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----",
        "-----BEGIN PUBLIC KEY-----\nAAAA\n-----END PUBLIC KEY-----",
    ] {
        assert!(signature::public_key(pem).is_err());
    }
    for url in [
        "http://localhost:3000",
        "https://user:secret@host",
        "https://host/api",
        "https://host?x=1",
        "file:///etc/passwd",
    ] {
        assert!(config::https_origin(url).is_err());
    }
    assert!(config::https_origin("https://wrapper.invalid:3000").is_ok());
    assert!(config::pinned_image(&config("unused").checkout_image));
    for image in ["alpine:latest", "image@sha256:abc", "x;echo pwn@sha256:abc"] {
        assert!(!config::pinned_image(image));
    }
}

fn match_values(p: Value, a: Value) -> bool {
    identity::matches(
        &serde_json::from_value(p).unwrap(),
        &serde_json::from_value(a).unwrap(),
        "https://woodpecker.invalid",
        Utc::now(),
    )
}
#[test]
fn binds_every_identity_field_to_wrapper_authorization() {
    assert!(match_values(payload(), grant()));
    for (pointer, value) in [
        ("/repo/id", json!(12)),
        ("/repo/forge_url", json!("https://evil.invalid/team/app")),
        ("/repo/full_name", json!("team/other")),
        ("/pipeline/author", json!("attacker")),
        ("/pipeline/commit", json!("b".repeat(40))),
        ("/pipeline/branch", json!("other")),
        ("/pipeline/event", json!("push")),
        (
            "/pipeline/message",
            json!(format!("MANUAL: atlas:{RUN} @ other")),
        ),
    ] {
        let mut p = payload();
        *p.pointer_mut(pointer).unwrap() = value;
        assert!(!match_values(p, grant()), "accepted {pointer}");
    }
    for (field, value) in [
        ("contract_version", json!(1)),
        ("purpose", json!("publication")),
        ("run_id", json!("33333333-3333-4333-8333-333333333333")),
        ("woodpecker_url", json!("https://different.invalid")),
        ("repo_url", json!("https://github.com/team/other")),
        ("image_tag", json!("latest")),
        ("image_repository", json!("other/project")),
        ("platform", json!("linux/amd64")),
        ("registry", json!("http://registry.invalid")),
        (
            "expires_at",
            json!((Utc::now() - chrono::Duration::seconds(1)).to_rfc3339()),
        ),
    ] {
        let mut a = grant();
        a[field] = value;
        assert!(!match_values(payload(), a), "accepted {field}");
    }
}
#[test]
fn pipeline_ids_may_be_pending_but_never_contradict_bound_ids() {
    let mut p = payload();
    p["pipeline"]["id"] = json!(99);
    p["pipeline"]["number"] = json!(7);
    assert!(match_values(p.clone(), grant()));
    let mut a = grant();
    a["pipeline_id"] = json!(99);
    a["pipeline_number"] = json!(7);
    assert!(match_values(p.clone(), a.clone()));
    p["pipeline"]["id"] = json!(100);
    assert!(!match_values(p, a.clone()));
    a["pipeline_number"] = Value::Null;
    assert!(!match_values(payload(), a));
}

#[test]
fn yaml_is_managed_pinned_and_cannot_report_publication_success() {
    let a = serde_json::from_value(grant()).unwrap();
    let response = pipeline::generate(&config("unused"), &a).unwrap();
    let text = response["configs"][0]["data"].as_str().unwrap();
    let yaml: Value = serde_yaml::from_str(text).unwrap();
    // Optional test artifact consumed by the upstream CLI lint check (no pipeline execution).
    if let Ok(path) = std::env::var("ATLAS_TEST_PIPELINE_OUTPUT") {
        std::fs::write(path, text).unwrap();
    }
    assert_eq!(yaml["skip_clone"], true);
    assert_eq!(yaml["labels"]["platform"], "linux/arm64");
    assert_eq!(yaml["steps"].as_array().unwrap().len(), 3);
    for step in yaml["steps"].as_array().unwrap() {
        assert_eq!(step["privileged"], false);
        assert!(config::pinned_image(step["image"].as_str().unwrap()));
        assert!(step.get("volumes").is_none() && step.get("secrets").is_none());
    }
    assert!(text.contains("exit 78"));
    assert!(text.contains("Compose requires"));
    assert!(
        !text.contains(TOKEN) && !text.contains("from_secret") && !text.contains("docker.sock")
    );
    assert!(!text.contains("type=image") && !text.contains("push=true"));
    assert!(text.contains("$${ATLAS_COMMIT_SHA}"));
}

struct Mock {
    value: Mutex<Value>,
    status: Mutex<StatusCode>,
    calls: AtomicUsize,
    mode: Mutex<String>,
}
struct Fixture {
    app: Router,
    state: Arc<Mock>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Fixture {
    async fn new() -> Self {
        let state = Arc::new(Mock {
            value: Mutex::new(grant()),
            status: Mutex::new(StatusCode::OK),
            calls: AtomicUsize::new(0),
            mode: Mutex::new(String::new()),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let mock = Router::new()
            .fallback(get(
                |State(s): State<Arc<Mock>>, headers: HeaderMap, uri: Uri| async move {
                    assert_eq!(headers["authorization"], format!("Bearer {TOKEN}"));
                    assert_eq!(
                        uri.to_string(),
                        format!("/api/internal/ci/runs/{RUN}/authorization?purpose=configuration")
                    );
                    s.calls.fetch_add(1, Ordering::SeqCst);
                    let mode = s.mode.lock().unwrap().clone();
                    if mode == "slow" {
                        tokio::time::sleep(std::time::Duration::from_secs(4)).await;
                    }
                    let status = *s.status.lock().unwrap();
                    if status == StatusCode::FOUND {
                        return (
                            status,
                            [("location", "http://127.0.0.1:1/secret")],
                            "sensitive upstream error",
                        )
                            .into_response();
                    }
                    if mode == "oversize" {
                        return (status, "x".repeat(65537)).into_response();
                    }
                    if mode == "invalid" {
                        return (status, "sensitive upstream error").into_response();
                    }
                    (status, Json(s.value.lock().unwrap().clone())).into_response()
                },
            ))
            .with_state(state.clone());
        let task = tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        // Test-only loopback origin injected directly; production config requires HTTPS.
        Self {
            app: router(config(&origin)).unwrap(),
            state,
            task,
        }
    }
    async fn request(&self, p: Value) -> Response {
        self.app
            .clone()
            .oneshot(signed(
                serde_json::to_vec(&p).unwrap(),
                Utc::now().timestamp(),
            ))
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn complete_signed_request_uses_v2_and_rechecks_every_retry() {
    let f = Fixture::new().await;
    let mut p = payload();
    p["configuration"] = json!([{"name":"evil.yaml","data":"privileged: true; steal-secrets"}]);
    p["netrc"] = json!({"password":"never-forward-this"});
    p["pipeline"]["variables"] = json!({"ATLAS_IMAGE":"attacker/image","ATLAS_COMMIT_SHA":"bad"});
    for _ in 0..2 {
        let response = f.request(p.clone()).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let body = to_bytes(response.into_body(), 65536).await.unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(text.contains("atlas-managed.yaml"));
        for secret in [
            "steal-secrets",
            "never-forward-this",
            "attacker/image",
            TOKEN,
        ] {
            assert!(!text.contains(secret));
        }
    }
    assert_eq!(f.state.calls.load(Ordering::SeqCst), 2);
    *f.state.status.lock().unwrap() = StatusCode::CONFLICT;
    assert_eq!(f.request(payload()).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(f.state.calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn signature_failures_never_reach_wrapper_and_body_is_bounded() {
    let f = Fixture::new().await;
    let mut r = signed(
        serde_json::to_vec(&payload()).unwrap(),
        Utc::now().timestamp(),
    );
    r.headers_mut().remove("signature");
    assert_eq!(
        f.app.clone().oneshot(r).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let response = f
        .app
        .clone()
        .oneshot(signed(vec![b'x'; 1024 * 1024 + 1], Utc::now().timestamp()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        f.app
            .clone()
            .oneshot(signed(b"not json".to_vec(), Utc::now().timestamp()))
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let mut p = payload();
    p["pipeline"]["event"] = json!("push");
    assert_eq!(f.request(p).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(f.state.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn wrapper_denials_errors_redirects_and_bad_responses_fail_closed() {
    let f = Fixture::new().await;
    for status in [401, 403, 404, 409, 429, 500, 302] {
        *f.state.status.lock().unwrap() = StatusCode::from_u16(status).unwrap();
        let response = f.request(payload()).await;
        assert_eq!(
            response.status(),
            if [401, 403, 404, 409].contains(&status) {
                StatusCode::FORBIDDEN
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            }
        );
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        assert!(!String::from_utf8_lossy(&body).contains("sensitive"));
    }
    *f.state.status.lock().unwrap() = StatusCode::OK;
    for mode in ["oversize", "invalid", "slow"] {
        *f.state.mode.lock().unwrap() = mode.into();
        assert_eq!(
            f.request(payload()).await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
}

#[tokio::test]
async fn request_and_authorization_mismatches_never_generate_yaml() {
    let f = Fixture::new().await;
    let mut p = payload();
    p["pipeline"]["commit"] = json!("b".repeat(40));
    assert_eq!(f.request(p).await.status(), StatusCode::FORBIDDEN);
    f.state.value.lock().unwrap()["purpose"] = json!("publication");
    assert_eq!(f.request(payload()).await.status(), StatusCode::FORBIDDEN);
    *f.state.value.lock().unwrap() = grant();
    f.state.value.lock().unwrap()["expires_at"] = json!(Utc::now().to_rfc3339());
    assert_eq!(f.request(payload()).await.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn real_http_transport_and_slow_body_deadline() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let f = Fixture::new().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = f.app.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .unwrap();
    assert_eq!(
        client
            .get(format!("http://{address}/healthz"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let body = serde_json::to_vec(&payload()).unwrap();
    let r = signed(body.clone(), Utc::now().timestamp());
    let response = client
        .post(format!("http://{address}/ciconfig"))
        .headers(r.headers().clone())
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let value: Value = response.json().await.unwrap();
    assert_eq!(value["configs"][0]["name"], "atlas-managed.yaml");
    let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
    socket.write_all(b"POST /ciconfig HTTP/1.1\r\nHost: localhost\r\nContent-Length: 10\r\nConnection: close\r\n\r\n").await.unwrap();
    let mut buffer = [0u8; 4096];
    let count = tokio::time::timeout(std::time::Duration::from_secs(8), socket.read(&mut buffer))
        .await
        .unwrap()
        .unwrap();
    assert!(String::from_utf8_lossy(&buffer[..count]).contains("408 Request Timeout"));
    assert_eq!(f.state.calls.load(Ordering::SeqCst), 1);
    server.abort();
}
