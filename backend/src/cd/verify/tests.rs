use super::*;
use axum::{http::StatusCode, routing::get, Router};
use uuid::Uuid;

struct Fixture {
    snapshot: Snapshot,
    binding: Binding,
    web: Exposure,
    digests: ImageDigests,
    pinned: String,
}
fn digest(c: char) -> String {
    format!("sha256:{}", c.to_string().repeat(64))
}
fn metadata(name: &str, uid: &str, kind: &str, owner: &str) -> Value {
    json!({"namespace":"atlas-prod","name":name,"uid":uid,"ownerReferences":[{"kind":kind,"uid":owner,"controller":true}]})
}
impl Fixture {
    fn new() -> Self {
        let project = Uuid::new_v4();
        let b = Binding {
            pipeline: "atlas".into(),
            phase: "prod".into(),
            app_name: format!("atlas-{}", project.simple()),
            app_uid: Some("app".into()),
            team: "team".into(),
            context: "mock".into(),
            repository: "nas.example/atlas/site".into(),
        };
        let web = Exposure::new(project, "nas-pull", 8080).unwrap();
        let digests = ImageDigests {
            root: digest('a'),
            manifest: digest('b'),
            config: digest('c'),
            exposed_tcp_port: None,
        };
        let base = format!("{}-kuberoapp", b.app_name);
        let selector = json!({"app.kubernetes.io/name":"kuberoapp","app.kubernetes.io/instance":format!("{}-web",b.app_name)});
        let pinned = format!("{}:build@{}", b.repository, digests.manifest);
        let template = json!({"containers":[{"name":"kuberoapp-web","image":pinned}],"imagePullSecrets":[{"name":"nas-pull"}]});
        let mut dep = json!({"metadata":metadata(&format!("{base}-web"),"deployment","KuberoApp","app"),
            "spec":{"replicas":1,"selector":{"matchLabels":selector},"template":{"spec":template}},
            "status":{"observedGeneration":4,"replicas":1,"updatedReplicas":1,"readyReplicas":1,"availableReplicas":1}});
        dep["metadata"]["generation"] = json!(4);
        dep["metadata"]["annotations"] = json!({"deployment.kubernetes.io/revision":"3"});
        let mut rs =
            json!({"metadata":metadata("rs","rs","Deployment","deployment"),"spec":{"replicas":1}});
        rs["metadata"]["annotations"] = dep["metadata"]["annotations"].clone();
        let pod = json!({"metadata":metadata("pod","pod","ReplicaSet","rs"),"spec":template,
            "status":{"phase":"Running","conditions":[{"type":"Ready","status":"True"}],"containerStatuses":[{"name":"kuberoapp-web",
            "ready":true,"state":{"running":{}},"imageID":format!("docker-pullable://{}@{}",b.repository,digests.manifest)}]}});
        let ingress = json!({"metadata":metadata(&base,"ing","KuberoApp","app"),"spec":{"ingressClassName":"traefik","rules":[{"host":web.host,
            "http":{"paths":[{"path":"/","pathType":"Prefix","backend":{"service":{"name":base,"port":{"number":80}}}}]}}]}});
        let svc = json!({"metadata":metadata(&base,"svc","KuberoApp","app"),"spec":{"selector":selector,"ports":[{"name":"http","targetPort":"http","port":80}]}});
        let slice = json!({"metadata":metadata("slice","slice","Service","svc"),"ports":[{"name":"http","port":8080}],
            "endpoints":[{"conditions":{"ready":true},"targetRef":{"namespace":"atlas-prod","kind":"Pod","uid":"pod"}}]});
        Self {
            snapshot: Snapshot {
                dep,
                sets: json!({"items":[rs]}),
                pods: json!({"items":[pod]}),
                ingress,
                svc,
                slices: json!({"items":[slice]}),
            },
            binding: b,
            web,
            digests,
            pinned,
        }
    }
    fn check(&self) -> Result<Proof, Verdict> {
        self.snapshot
            .proof(&self.binding, &self.pinned, &self.web, &self.digests)
    }
}

#[test]
fn runtime_identity_requires_the_selected_arm64_image() {
    let mut f = Fixture::new();
    assert!(f.check().is_ok());
    for (id, ok) in [
        (format!("containerd://{}", f.digests.config), true),
        (f.digests.manifest.clone(), true),
        (
            format!("other.example/unrelated@{}", f.digests.manifest),
            false,
        ),
        ("runtime-specific-id".into(), false),
        (f.digests.root.clone(), false),
        (digest('d'), false),
    ] {
        f.snapshot.pods["items"][0]["status"]["containerStatuses"][0]["imageID"] = json!(id);
        assert_eq!(f.check().is_ok(), ok);
    }
    assert!(matches!(f.check(), Err(Verdict::Failed(_))));
}

#[test]
fn digest_only_pilot_reference_requires_the_arm64_runtime_identity() {
    let mut f = Fixture::new();
    f.pinned = format!("{}@{}", f.binding.repository, f.digests.manifest);
    f.snapshot.dep["spec"]["template"]["spec"]["containers"][0]["image"] = json!(f.pinned);
    f.snapshot.pods["items"][0]["spec"]["containers"][0]["image"] = json!(f.pinned);
    assert!(f.check().is_ok());
    f.snapshot.pods["items"][0]["status"]["containerStatuses"][0]["imageID"] =
        json!(format!("containerd://{}", f.digests.root));
    assert!(matches!(f.check(), Err(Verdict::Blocked(message)) if message.contains("índice")));
}

#[test]
fn index_pinned_workload_cannot_prove_the_selected_child() {
    let mut f = Fixture::new();
    f.pinned = format!("{}:build@{}", f.binding.repository, f.digests.root);
    f.snapshot.dep["spec"]["template"]["spec"]["containers"][0]["image"] = json!(f.pinned);
    f.snapshot.pods["items"][0]["spec"]["containers"][0]["image"] = json!(f.pinned);
    f.snapshot.pods["items"][0]["status"]["containerStatuses"][0]["imageID"] =
        json!(format!("containerd://{}", f.digests.root));
    assert!(matches!(f.check(), Err(Verdict::Blocked(_))));
}

#[test]
fn single_arm64_manifest_remains_its_own_pin() {
    let mut f = Fixture::new();
    f.digests.root = f.digests.manifest.clone();
    f.snapshot.pods["items"][0]["status"]["containerStatuses"][0]["imageID"] =
        json!(format!("containerd://{}", f.digests.root));
    assert!(f.check().is_ok());
}

#[test]
fn incomplete_rollout_old_pods_and_pull_failures_cannot_pass() {
    let mut f = Fixture::new();
    f.snapshot.dep["status"]["observedGeneration"] = json!(3);
    assert_eq!(f.check(), Err(ROLLOUT));
    f.snapshot.dep["status"]["observedGeneration"] = json!(4);
    f.snapshot.dep["status"]["availableReplicas"] = json!(0);
    assert_eq!(f.check(), Err(ROLLOUT));
    f.snapshot.pods["items"][0]["status"]["containerStatuses"][0]["state"] =
        json!({"waiting":{"reason":"ImagePullBackOff"}});
    assert!(matches!(f.check(),Err(Verdict::Pending(m)) if m.contains("descargar")));
    let mut f = Fixture::new();
    let mut old = f.snapshot.pods["items"][0].clone();
    old["metadata"]["deletionTimestamp"] = json!("2020-01-01T00:00:00Z");
    old["metadata"]["ownerReferences"][0]["uid"] = json!("old-rs");
    f.snapshot.pods["items"].as_array_mut().unwrap().push(old);
    assert_eq!(f.check(), Err(ROLLOUT));
}

#[test]
fn mismatched_host_owner_and_stale_endpoints_cannot_pass() {
    let mut f = Fixture::new();
    f.snapshot.ingress["spec"]["rules"][0]["host"] = json!("atlasfy.site");
    assert_eq!(f.check(), Err(ROUTE));
    let mut f = Fixture::new();
    f.snapshot.slices["items"][0]["endpoints"][0]["targetRef"]["uid"] = json!("old-pod");
    assert_eq!(f.check(), Err(ROUTE));
    let mut f = Fixture::new();
    f.snapshot.dep["metadata"]["ownerReferences"][0]["uid"] = json!("another-project");
    assert_eq!(f.check(), Err(IDENTITY));
}

#[tokio::test]
async fn host_probe_requires_uncached_success_without_redirects() {
    let routes = Router::new()
        .route("/ready", get(|| async { StatusCode::NO_CONTENT }))
        .route("/down", get(|| async { StatusCode::SERVICE_UNAVAILABLE }))
        .route(
            "/cached",
            get(|| async { ([("cf-cache-status", "HIT")], "old") }),
        )
        .route(
            "/redirect",
            get(|| async { axum::response::Redirect::temporary("/ready") }),
        );
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = socket.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(socket, routes).await.unwrap() });
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    for (route, ok) in [
        ("ready", true),
        ("down", false),
        ("cached", false),
        ("redirect", false),
    ] {
        let url = Url::parse(&format!("http://{addr}/{route}")).unwrap();
        assert_eq!(probe_url(&client, url).await.is_ok(), ok);
    }
    task.abort();
}

#[test]
fn cd_proxy_rejects_credentials_and_non_connect_origins() {
    for invalid in [
        "proxy.example:3128",
        "socks5://proxy.example:1080",
        "http://user:secret@proxy.example:3128",
        "http://proxy.example:3128/other",
        "http://proxy.example:3128/?other=value",
        "https://proxy.example:8443/#other",
    ] {
        let error = public_https_client(invalid).unwrap_err();
        assert!(!error.to_string().contains(invalid));
    }
    assert!(public_https_client("").is_ok());
    assert!(public_https_client("http://proxy.example:3128").is_ok());
    assert!(public_https_client("https://proxy.example:8443").is_ok());
}

#[tokio::test]
async fn proxy_connect_alone_cannot_make_the_pilot_available() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = socket.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (connection, _) = socket.accept().await.unwrap();
        let mut stream = BufReader::new(connection);
        let mut line = String::new();
        stream.read_line(&mut line).await.unwrap();
        assert_eq!(line, "CONNECT piloto-cd.atlasfy.site:443 HTTP/1.1\r\n");
        loop {
            line.clear();
            assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            assert!(!line.to_ascii_lowercase().starts_with("proxy-authorization:"));
        }
        stream
            .get_mut()
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await
            .unwrap();
        assert_eq!(stream.read_u8().await.unwrap(), 0x16);
    });
    let client = public_https_client(&format!("http://{addr}")).unwrap();
    let url = Url::parse("https://piloto-cd.atlasfy.site/").unwrap();
    assert!(matches!(probe_url(&client, url).await, Err(Verdict::Pending(_))));
    task.await.unwrap();
}
