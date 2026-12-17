use super::*;
use axum::{
    body::Body,
    http::{Method, Request, Response},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[derive(Default)]
struct Remote {
    app: Option<Value>,
    pipeline: Option<Value>,
    posts: u32,
    puts: u32,
    expected_unapplied_image: Option<Value>,
    pilot_api_puts: u32,
    stale_pilot_read: bool,
    lose_update: bool,
    lose_readback: bool,
}

fn simulated(remote: Arc<Mutex<Remote>>) -> KuberoClient {
    KuberoClient::simulated(move |req| {
        let path = req.url().path();
        let mut r = remote.lock().unwrap();
        let body =
            || serde_json::from_slice::<Value>(req.body().unwrap().as_bytes().unwrap()).unwrap();
        let result = match (req.method(), path) {
            (method, "/apis/application.kubero.dev/v1alpha1/namespaces/atlas-cd-piloto-production/kuberoapps/piloto-cd") => {
                assert_eq!(req.url().host_str(), Some("kubernetes.default.svc"));
                assert_eq!(req.headers()["authorization"], "Bearer synthetic-pilot-writer");
                let mut raw = r.app.clone().unwrap();
                raw["metadata"]["managedFields"] = json!([{"manager":"helm-operator","operation":"Update"}]);
                if r.stale_pilot_read {
                    raw["metadata"]["resourceVersion"] = json!("3");
                }
                if method == Method::GET {
                    raw
                } else {
                    assert_eq!(method, Method::PUT);
                    r.pilot_api_puts += 1;
                    r.puts += 1;
                    let submitted = body();
                    assert_eq!(submitted["metadata"]["resourceVersion"], "1");
                    assert_eq!(submitted["metadata"]["finalizers"], json!(["helm.sdk.operatorframework.io/uninstall-release"]));
                    for key in ["repository", "tag"] {
                        raw["spec"]["image"][key] = submitted["spec"]["image"][key].clone();
                    }
                    assert_eq!(raw, submitted, "PUT must preserve the complete API object");
                    if let Some(expected) = &r.expected_unapplied_image {
                        assert_eq!(&submitted["spec"]["image"], expected);
                    } else {
                        let app = r.app.as_mut().unwrap();
                        app["spec"] = submitted["spec"].clone();
                        app["metadata"]["resourceVersion"] = json!("2");
                    }
                    raw
                }
            }
            (&Method::POST, "/api/auth/login") => {
                let payload =
                    URL_SAFE_NO_PAD.encode(json!({"exp":Utc::now().timestamp()+300}).to_string());
                json!({"access_token":format!("h.{payload}.s")})
            }
            (&Method::GET, "/api/pipelines") => {
                json!({"items":r.pipeline.iter().map(|p|json!({"name":p["name"]})).collect::<Vec<_>>()})
            }
            (&Method::POST, "/api/pipelines/new") => {
                assert!(r.pipeline.is_none());
                let mut p = body();
                assert_eq!(p["pipelineName"], "atlas-cd-piloto");
                assert_eq!(p["phases"][0]["name"], "production");
                p["name"] = p["pipelineName"].clone();
                r.pipeline = Some(p);
                Value::Null
            }
            (&Method::GET, "/api/pipelines/atlas-cd-piloto") => r.pipeline.clone().unwrap(),
            (&Method::GET, "/api/pipelines/atlas-cd-piloto/apps") => {
                let mut p = r.pipeline.clone().unwrap();
                p["phases"][0]["apps"] = json!(r
                    .app
                    .iter()
                    .map(|a| json!({"name":a["metadata"]["name"]}))
                    .collect::<Vec<_>>());
                p
            }
            (&Method::GET, "/api/pipelines/atlas/apps") => {
                json!({"name":"atlas","access":{"teams":["test"]},
                "phases":[{"name":"prod","enabled":true,"context":"mock","apps":r.app.iter().map(|a|json!({"name":a["metadata"]["name"]})).collect::<Vec<_>>()}]})
            }
            (
                &Method::POST,
                "/api/apps/atlas/prod/new" | "/api/apps/atlas-cd-piloto/production/new",
            ) => {
                assert!(r.app.is_none());
                let spec = body();
                assert_eq!(spec["ingress"]["enabled"], true);
                assert_eq!(spec["ingress"]["className"], "traefik");
                assert_eq!(spec["imagePullSecrets"], json!([{"name":"atlas-pull"}]));
                if spec["name"] == "piloto-cd" {
                    assert_eq!(
                        spec["serviceAccount"],
                        json!({"name":"atlas-cd-pilot-app","create":false,"annotations":{}})
                    );
                } else {
                    assert!(spec["image"]["tag"].as_str().unwrap().contains("@sha256:"));
                }
                r.posts += 1;
                r.app = Some(
                    json!({"kind":"KuberoApp","apiVersion":"application.kubero.dev/v1alpha1",
                    "metadata":{"uid":"mock-uid","resourceVersion":"1","namespace":format!("{}-{}",spec["pipeline"].as_str().unwrap(),spec["phase"].as_str().unwrap()),"name":spec["name"],"labels":{"manager":"kubero"}},"spec":spec}),
                );
                Value::Null
            }
            (&Method::PUT, _) => {
                assert!(path.ends_with("/1"));
                r.puts += 1;
                if let Some(expected) = &r.expected_unapplied_image {
                    // Kubero v3.1.1 can swallow a failed replace and return 200.
                    assert_eq!(path, "/api/apps/atlas-cd-piloto/production/piloto-cd/1");
                    assert_eq!(&body()["image"], expected);
                    return Ok(Response::builder()
                        .status(200)
                        .body(String::new())
                        .unwrap()
                        .into());
                }
                let app = r.app.as_mut().unwrap();
                app["spec"] = body();
                app["metadata"]["resourceVersion"] = json!("2");
                if r.lose_update {
                    r.lose_readback = true;
                    return Err(AppError::ServiceUnavailable("simulated".into()));
                }
                Value::Null
            }
            (&Method::GET, p) if p.ends_with("/pods") => {
                let spec = &r.app.as_ref().unwrap()["spec"];
                json!([{"name":format!("{}-kuberoapp-web-hash-pod",spec["name"].as_str().unwrap()),
                    "namespace":"atlas-prod","pipeline":"atlas","phase":"prod","status":"Running",
                    "containers":[{"name":"web","ready":true,"image":format!("{}:{}",spec["image"]["repository"].as_str().unwrap(),spec["image"]["tag"].as_str().unwrap())}]}])
            }
            (&Method::GET, p)
                if p.starts_with("/api/apps/atlas/prod/")
                    || p.starts_with("/api/apps/atlas-cd-piloto/production/") =>
            {
                if std::mem::take(&mut r.lose_readback) {
                    return Err(AppError::ServiceUnavailable(
                        "simulated read timeout".into(),
                    ));
                }
                r.app.clone().unwrap()
            }
            _ => panic!("Unexpected mock request"),
        };
        Ok(Response::builder()
            .status(if req.method() == Method::POST {
                201
            } else {
                200
            })
            .body(result.to_string())
            .unwrap()
            .into())
    })
}

fn ci_config() -> CiConfig {
    let mut config = CiConfig::from_env().unwrap();
    config.mode = "central".into();
    config.woodpecker_url = "https://woodpecker.test.invalid".into();
    config.expected_author = "atlas-service".into();
    config.registry_url = "https://nas.example".into();
    config.registry_namespace = "atlas".into();
    config
}

fn fixture_run(config: &CiConfig, project: Uuid) -> CiRun {
    let id = Uuid::new_v4();
    let now = Utc::now();
    let number = i64::from(id.as_fields().0) + 1;
    let repo = config.image_repository(project);
    let digest = format!("sha256:{}", "a".repeat(64));
    CiRun {
        id,
        project_id: project,
        repo_url: "https://github.com/test/site".into(),
        branch: "main".into(),
        commit_sha: SHA.into(),
        status: "published".into(),
        mode: "central".into(),
        woodpecker_repo_id: Some(1),
        pipeline_id: Some(number),
        pipeline_number: Some(number),
        image_tag: id.to_string(),
        image_reference: Some(config.image_reference(&repo, &digest)),
        image_repository: Some(repo),
        ci_repo: None,
        ci_branch: None,
        image_digest: Some(digest),
        platform: "linux/arm64".into(),
        message: None,
        submitted_at: Some(now - chrono::Duration::seconds(1)),
        completed_at: Some(now),
        created_at: now,
        updated_at: now,
        woodpecker_url: Some(config.woodpecker_url.clone()),
        registry_url: Some(config.registry_url.clone()),
        expected_author: Some(config.expected_author.clone()),
        authorization_expires_at: Some(now + chrono::Duration::minutes(5)),
        lease_id: None,
    }
}

#[test]
fn immutable_identity_requires_verified_publication_for_this_project_and_registry() {
    let mut ci = ci_config();
    let original = fixture_run(&ci, Uuid::new_v4());
    assert!(pinned_repository(&original, &ci).is_some());
    for change in 0..15 {
        let mut r = original.clone();
        match change {
            0 => r.image_digest = None,
            1 => r.image_reference = Some("nas.example/test:latest".into()),
            2 => r.platform = "linux/amd64".into(),
            3 => r.project_id = Uuid::new_v4(),
            4 => r.status = "verifying".into(),
            5 => r.registry_url = None,
            6 => r.completed_at = None,
            7 => r.image_tag = "latest".into(),
            8 => r.expected_author = Some("another-account".into()),
            9 => r.woodpecker_url = Some("https://another-ci.example".into()),
            10 => r.pipeline_id = None,
            11 => r.pipeline_number = Some(0),
            12 => r.submitted_at = None,
            13 => r.authorization_expires_at = r.completed_at,
            _ => r.mode = "repository-test".into(),
        }
        assert!(pinned_repository(&r, &ci).is_none());
    }
    let mut repository_test = original;
    ci.mode = "repository-test".into();
    repository_test.mode = ci.mode.clone();
    assert!(pinned_repository(&repository_test, &ci).is_none());
    ci.test_repository = repository_test.repo_url.clone();
    assert!(pinned_repository(&repository_test, &ci).is_some());
}

async fn insert_run(db: &sqlx::PgPool, run: &CiRun) {
    sqlx::query("INSERT INTO ci_runs(id,project_id,repo_url,branch,commit_sha,status,mode,image_tag,image_reference,image_digest,image_repository,registry_url,completed_at,created_at,
        submitted_at,authorization_expires_at,woodpecker_url,expected_author,woodpecker_repo_id,pipeline_id,pipeline_number,platform)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22)")
        .bind(run.id).bind(run.project_id).bind(&run.repo_url).bind(&run.branch).bind(&run.commit_sha)
        .bind(&run.status).bind(&run.mode).bind(&run.image_tag).bind(&run.image_reference).bind(&run.image_digest)
        .bind(&run.image_repository).bind(&run.registry_url).bind(run.completed_at).bind(run.created_at)
        .bind(run.submitted_at).bind(run.authorization_expires_at).bind(&run.woodpecker_url).bind(&run.expected_author)
        .bind(run.woodpecker_repo_id).bind(run.pipeline_id).bind(run.pipeline_number).bind(&run.platform)
        .execute(db).await.unwrap();
}

async fn call(
    state: &AppState,
    project: Uuid,
    user: Uuid,
    role: &str,
    retry: bool,
) -> (StatusCode, Value) {
    let path = if retry {
        "deployment/retry"
    } else {
        "deployment-status"
    };
    let jwt = crate::auth::create_jwt(user, role, &state.config.jwt_secret, 1).unwrap();
    let response = crate::routes::create_router(state.clone())
        .oneshot(
            Request::builder()
                .method(if retry { Method::POST } else { Method::GET })
                .uri(format!("/api/projects/{project}/{path}"))
                .header("authorization", format!("Bearer {jwt}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires an isolated PostgreSQL DATABASE_URL; Kubero is an in-process mock"]
async fn cd_reconciliation_and_routes(db: sqlx::PgPool) {
    let mut config = crate::config::Config::from_env().unwrap();
    config.ci = ci_config();
    config.cd = CdConfig {
        enabled: false,
        pinning_validated: false,
        ingress_validated: true,
        pull_secret: "atlas-pull".into(),
        pipeline: "atlas".into(),
        phase: "prod".into(),
        context: "mock".into(),
        team: "test".into(),
        ..Default::default()
    };
    let owner:Uuid=sqlx::query_scalar("INSERT INTO users(name,email,password_hash) VALUES('owner','owner@example.org','fixture') RETURNING id")
        .fetch_one(&db).await.unwrap();
    let project:Uuid=sqlx::query_scalar("INSERT INTO projects(name,slug,user_id,repo_url,source_commit,ci_managed) VALUES('p','p',$1,'https://github.com/test/site',$2,true) RETURNING id")
        .bind(owner).bind(SHA).fetch_one(&db).await.unwrap();
    let remote = Arc::new(Mutex::new(Remote::default()));
    let mut state = AppState {
        cd_observer: Some(Arc::new(verify::Observer::Simulated(
            Verdict::Pending(UNVERIFIED),
            None,
        ))),
        config,
        db: db.clone(),
        event_bus: crate::events::EventBus::new("invalid-test-url").await,
        ci_clients: None,
        kubero: Some(simulated(remote.clone())),
        ws_manager: crate::ws::WsManager::new(),
    };
    let first = fixture_run(&state.config.ci, project);
    insert_run(&db, &first).await;
    assert!(!tick(&state).await.unwrap());
    assert_eq!(
        call(&state, project, owner, "developer", true).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    state.config.cd.enabled = true;
    assert!(!tick(&state).await.unwrap(), "CD requires an explicit project");
    assert_eq!(
        call(&state, project, owner, "developer", true).await.0,
        StatusCode::CONFLICT
    );
    state.config.cd.ci_project = Some(project);
    let other: Uuid = sqlx::query_scalar("INSERT INTO users(name,email,password_hash) VALUES('Other','other@test.invalid','unused') RETURNING id")
        .fetch_one(&db).await.unwrap();
    let admin: Uuid = sqlx::query_scalar("INSERT INTO users(name,email,password_hash,role) VALUES('Admin','admin@test.invalid','unused','admin') RETURNING id")
        .fetch_one(&db).await.unwrap();
    for retry in [false, true] {
        assert_eq!(
            call(&state, project, other, "developer", retry).await.0,
            StatusCode::NOT_FOUND
        );
    }
    tick(&state).await.unwrap();
    tick(&state).await.unwrap();
    assert_eq!(
        call(&state, project, owner, "developer", false).await.1["deployment"]["status"],
        "blocked"
    );
    state.config.cd.pinning_validated = true;
    let (a, b) = tokio::join!(
        call(&state, project, owner, "developer", true),
        call(&state, project, admin, "admin", true)
    );
    assert_eq!((a.0, b.0), (StatusCode::ACCEPTED, StatusCode::ACCEPTED));
    let (a, b) = tokio::join!(tick(&state), tick(&state));
    a.unwrap();
    b.unwrap();
    let d = call(&state, project, admin, "admin", false).await.1;
    assert_eq!(d["deployment"]["attempt"], 2);
    assert_eq!(
        d["deployment"]["status"], "verifying",
        "{}",
        d["deployment"]["message"]
    );
    assert_eq!(remote.lock().unwrap().posts, 1);
    let next = fixture_run(&state.config.ci, project);
    remote.lock().unwrap().lose_update = true;
    insert_run(&db, &next).await;
    tick(&state).await.unwrap();
    let (first_writer, second_writer) = tokio::join!(tick(&state), tick(&state));
    first_writer.unwrap();
    second_writer.unwrap();
    let summary = call(&state, project, owner, "developer", false).await.1;
    assert_eq!(summary["deployment"]["ci_run_id"], json!(next.id));
    assert_eq!(summary["deployment"]["status"], "applying");
    assert_eq!(remote.lock().unwrap().puts, 1);
    let mut late = fixture_run(&state.config.ci, project);
    late.created_at = first.created_at - chrono::Duration::minutes(1);
    insert_run(&db, &late).await;
    // A new client has no in-memory session or knowledge of the uncertain PUT.
    state.kubero = Some(simulated(remote.clone()));
    sqlx::query("UPDATE cd_deployments SET next_poll_at=now() WHERE ci_run_id=$1")
        .bind(next.id)
        .execute(&db)
        .await
        .unwrap();
    tick(&state).await.unwrap();
    let d = call(&state, project, owner, "developer", false).await.1;
    assert_eq!(
        d["deployment"]["status"], "verifying",
        "{}",
        d["deployment"]["message"]
    );
    assert_eq!(d["deployment"]["message"], UNVERIFIED);
    sqlx::query("UPDATE cd_deployments SET started_at=now()-interval '12 minutes', next_poll_at=now() WHERE ci_run_id=$1")
        .bind(next.id).execute(&db).await.unwrap();
    tick(&state).await.unwrap();
    assert_eq!(
        call(&state, project, owner, "developer", false).await.1["deployment"]["status"],
        "failed"
    );
    assert_eq!(remote.lock().unwrap().puts, 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM ci_runs WHERE status='published'")
            .fetch_one(&db)
            .await
            .unwrap(),
        3
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT status FROM cd_deployments WHERE ci_run_id=$1 AND attempt=2"
        )
        .bind(first.id)
        .fetch_one(&db)
        .await
        .unwrap(),
        "superseded"
    );
    state.cd_observer = Some(Arc::new(verify::Observer::Simulated(
        Verdict::Available,
        None,
    )));
    assert_eq!(
        call(&state, project, owner, "developer", true).await.0,
        StatusCode::ACCEPTED
    );
    tick(&state).await.unwrap();
    let result = call(&state, project, owner, "developer", false).await.1;
    assert_eq!(result["deployment"]["status"], "available");
    assert_eq!(
        result["domain"],
        format!("atlas-{}.atlasfy.site", project.simple())
    );
    assert_eq!(remote.lock().unwrap().puts, 1);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires isolated PostgreSQL; Woodpecker, Registry and Kubero are simulated"]
async fn ci_to_cd_requires_verified_publication_and_enqueues_once(db: sqlx::PgPool) {
    use axum::response::IntoResponse;
    use crate::ci_clients::{digest, CiClients, RegistryReader};

    let owner: Uuid = sqlx::query_scalar("INSERT INTO users(name,email,password_hash) VALUES('Owner','bridge@test.invalid','unused') RETURNING id")
        .fetch_one(&db).await.unwrap();
    let project: Uuid = sqlx::query_scalar("INSERT INTO projects(name,slug,user_id,repo_url,branch,source_commit,ci_managed) VALUES('Scope','scope',$1,'https://github.com/test/site','main',$2,true) RETURNING id")
        .bind(owner).bind(SHA).fetch_one(&db).await.unwrap();
    let other: Uuid = sqlx::query_scalar("INSERT INTO projects(name,slug,user_id,repo_url,branch,source_commit,ci_managed) VALUES('Other','other',$1,'https://github.com/test/other','main',$2,true) RETURNING id")
        .bind(owner).bind(SHA).fetch_one(&db).await.unwrap();

    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", socket.local_addr().unwrap());
    let mut config = crate::config::Config::from_env().unwrap();
    config.ci = ci_config();
    config.ci.woodpecker_url = origin.clone();
    config.ci.registry_url = origin;
    config.ci.enabled = true;
    config.ci.central_ready = true;
    config.ci.allow_http_loopback = true;
    config.ci.woodpecker_token = "synthetic-ci".into();
    config.ci.authorization_token = "a".repeat(32);
    config.ci.publication_token = "b".repeat(32);
    config.cd = CdConfig {
        enabled: true,
        ci_project: Some(project),
        pinning_validated: true,
        ingress_validated: true,
        pull_secret: "atlas-pull".into(),
        pipeline: "atlas".into(),
        phase: "prod".into(),
        context: "mock".into(),
        team: "test".into(),
        ..Default::default()
    };

    let [failed, unverified, unpinnable, success, revision] = [1, 2, 3, 4, 5].map(|number| {
        let mut run = fixture_run(&config.ci, project);
        run.status = "running".into();
        run.completed_at = None;
        run.image_digest = None;
        run.image_reference = None;
        run.pipeline_id = Some(100 + number);
        run.pipeline_number = Some(number);
        if number == 5 {
            run.commit_sha = "b".repeat(40);
        }
        run
    });
    let routes = [&failed, &unverified, &unpinnable, &success, &revision].map(|run| {
        let path = format!("/api/repos/1/pipelines/{}", run.pipeline_number.unwrap());
        let body = json!({"id":run.pipeline_id,"number":run.pipeline_number,
            "author":"atlas-service","commit":run.commit_sha,"branch":"main","event":"manual",
            "message":format!("MANUAL: atlas:{} @ main",run.id),
            "status":if run.id == failed.id { "failure" } else { "success" }});
        (path, body)
    });
    let mut assets = Vec::new();
    let mut expected_digest = String::new();
    let mut revision_digest = String::new();
    for (run, architecture) in [(&unverified, "amd64"), (&unpinnable, "arm64"), (&success, "arm64"), (&revision, "arm64")] {
        let declared = if run.id == revision.id { "8080/tcp" } else { "80/tcp" };
        let blob = json!({"os":"linux","architecture":architecture,
            "config":{"ExposedPorts":{(declared):{},"53/udp":{}}}}).to_string();
        let blob_digest = digest(blob.as_bytes());
        let mut manifest = json!({"schemaVersion":2,"mediaType":"application/vnd.oci.image.manifest.v1+json",
            "config":{"digest":blob_digest,"size":blob.len(),"mediaType":"application/vnd.oci.image.config.v1+json"}});
        if run.id != unpinnable.id {
            manifest["layers"] = json!([]);
        }
        manifest["annotations"] = json!({"org.opencontainers.image.revision": run.commit_sha});
        let manifest = manifest.to_string();
        let manifest_digest = digest(manifest.as_bytes());
        let base = format!("/v2/{}", run.image_repository.as_deref().unwrap());
        assets.push((format!("{base}/manifests/{}", run.id), manifest.clone(), Some(manifest_digest.clone())));
        assets.push((format!("{base}/blobs/{blob_digest}"), blob, None));
        if run.id != unverified.id {
            assets.push((format!("{base}/manifests/{manifest_digest}"), manifest, Some(manifest_digest.clone())));
        }
        if run.id == success.id {
            expected_digest = manifest_digest;
        } else if run.id == revision.id {
            revision_digest = manifest_digest;
        }
    }
    let accesses = Arc::new(Mutex::new(Vec::new()));
    let mock_accesses = accesses.clone();
    let router = axum::Router::new().fallback(move |request: Request<Body>| {
        let path = request.uri().path().to_owned();
        mock_accesses.lock().unwrap().push(path.clone());
        let response = if let Some((_, body)) = routes.iter().find(|(candidate, _)| *candidate == path) {
            assert_eq!(request.headers()["authorization"], "Bearer synthetic-ci");
            Json(body.clone()).into_response()
        } else if let Some((_, payload, hash)) = assets.iter().find(|(candidate, _, _)| *candidate == path) {
            let mut response = payload.clone().into_response();
            if let Some(hash) = hash {
                response.headers_mut().insert("docker-content-digest", hash.parse().unwrap());
                response.headers_mut().insert("content-type", "application/vnd.oci.image.manifest.v1+json".parse().unwrap());
            }
            response
        } else {
            StatusCode::NOT_FOUND.into_response()
        };
        async move { response }
    });
    let server = tokio::spawn(async move { axum::serve(socket, router).await.unwrap() });
    let remote = Arc::new(Mutex::new(Remote::default()));
    let mut state = AppState {
        ci_clients: Some(CiClients::new(config.ci.clone()).unwrap()),
        cd_observer: Some(Arc::new(verify::Observer::Simulated(
            Verdict::Pending(UNVERIFIED),
            Some(RegistryReader::new(&config.ci).unwrap()),
        ))),
        config,
        db: db.clone(),
        event_bus: crate::events::EventBus::new("invalid-test-url").await,
        kubero: Some(simulated(remote.clone())),
        ws_manager: crate::ws::WsManager::new(),
    };
    let mut other_run = fixture_run(&state.config.ci, other);
    other_run.repo_url = "https://github.com/test/other".into();
    insert_run(&db, &other_run).await;
    assert_eq!(call(&state, other, owner, "developer", true).await.0, StatusCode::CONFLICT);
    for run in [&failed, &unverified] {
        insert_run(&db, run).await;
        ci::tick(&state).await.unwrap();
        let (status, digest): (String, Option<String>) = sqlx::query_as("SELECT status,image_digest FROM ci_runs WHERE id=$1")
            .bind(run.id).fetch_one(&db).await.unwrap();
        assert_eq!((status.as_str(), digest), ("failed", None));
        assert!(!tick(&state).await.unwrap());
    }
    let mut wrong_author = fixture_run(&state.config.ci, project);
    wrong_author.expected_author = None;
    wrong_author.created_at -= chrono::Duration::minutes(2);
    insert_run(&db, &wrong_author).await;
    assert_eq!(call(&state, project, owner, "developer", true).await.0, StatusCode::CONFLICT);
    assert!(!tick(&state).await.unwrap());
    let mut stale = fixture_run(&state.config.ci, project);
    stale.branch = "another-branch".into();
    stale.created_at -= chrono::Duration::minutes(1);
    insert_run(&db, &stale).await;
    assert!(!tick(&state).await.unwrap());
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM cd_deployments").fetch_one(&db).await.unwrap(), 0);
    assert_eq!(remote.lock().unwrap().posts, 0);

    // The CI reader can accept a tag whose manifest lacks the layers field.
    // CD must verify by digest before recording any deployment or binding.
    insert_run(&db, &unpinnable).await;
    ci::tick(&state).await.unwrap();
    assert_eq!(sqlx::query_scalar::<_, String>("SELECT status FROM ci_runs WHERE id=$1")
        .bind(unpinnable.id).fetch_one(&db).await.unwrap(), "published");
    assert!(!tick(&state).await.unwrap());
    assert_eq!(call(&state, project, owner, "developer", true).await.0, StatusCode::CONFLICT);
    let counts: (i64, i64) = sqlx::query_as("SELECT (SELECT count(*) FROM cd_deployments),(SELECT count(*) FROM cd_targets)")
        .fetch_one(&db).await.unwrap();
    assert_eq!(counts, (0, 0));

    insert_run(&db, &success).await;
    assert!(!tick(&state).await.unwrap());
    ci::tick(&state).await.unwrap();
    let (status, ci_digest): (String, String) = sqlx::query_as("SELECT status,image_digest FROM ci_runs WHERE id=$1")
        .bind(success.id).fetch_one(&db).await.unwrap();
    assert_eq!(status, "published");
    assert_eq!(ci_digest, expected_digest);
    let (first, second) = tokio::join!(tick(&state), tick(&state));
    first.unwrap();
    second.unwrap();
    for _ in 0..3 {
        tick(&state).await.unwrap();
    }
    let rows: Vec<(Uuid, Uuid, i32, String, String)> = sqlx::query_as("SELECT project_id,ci_run_id,attempt,status,image_digest FROM cd_deployments")
        .fetch_all(&db).await.unwrap();
    assert_eq!(rows, vec![(project, success.id, 1, "verifying".into(), expected_digest.clone())]);
    {
        let kubero = remote.lock().unwrap();
        assert_eq!((kubero.posts, kubero.puts), (1, 0));
        let image = &kubero.app.as_ref().unwrap()["spec"]["image"];
        assert_eq!(image["tag"], format!("{}@{expected_digest}", success.id));
        assert_eq!(image["containerPort"], 80);
        assert!(image["repository"].as_str().unwrap().ends_with(&format!("/atlas/{project}")));
    }
    assert!(accesses.lock().unwrap().iter().any(|path| path.ends_with(&format!("/manifests/{expected_digest}"))));
    assert_eq!(call(&state, project, owner, "developer", true).await.0, StatusCode::ACCEPTED);
    assert!(!tick(&state).await.unwrap());
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM cd_deployments").fetch_one(&db).await.unwrap(), 1);

    sqlx::query("INSERT INTO cd_targets(project_id,pipeline,phase,context,team,app_name,repository,pilot_pipeline_ready,pilot_reservation)
        VALUES($1,'atlas-cd-piloto','production','mock','test','piloto-cd','example.invalid/pilot',true,$2)")
        .bind(other).bind(Uuid::new_v4()).execute(&db).await.unwrap();
    state.config.cd.ci_project = Some(other);
    assert!(!tick(&state).await.unwrap());
    assert_eq!(call(&state, other, owner, "developer", true).await.0, StatusCode::CONFLICT);

    state.config.cd.ci_project = None;
    state.config.cd.all_projects = true;
    state.cd_observer = Some(Arc::new(verify::Observer::Simulated(
        Verdict::Available,
        Some(RegistryReader::new(&state.config.ci).unwrap()),
    )));
    sqlx::query("UPDATE cd_deployments SET next_poll_at=now() WHERE ci_run_id=$1")
        .bind(success.id).execute(&db).await.unwrap();
    tick(&state).await.unwrap();
    let first = call(&state, project, owner, "developer", false).await.1;
    let domain = first["domain"].as_str().unwrap();
    assert_eq!(first["deployment"]["status"], "available");

    sqlx::query("UPDATE projects SET source_commit=$2 WHERE id=$1")
        .bind(project).bind(&revision.commit_sha).execute(&db).await.unwrap();
    insert_run(&db, &revision).await;
    ci::tick(&state).await.unwrap();
    assert!(tick(&state).await.unwrap()); // enqueue the new publication
    assert!(tick(&state).await.unwrap()); // update the existing KuberoApp
    sqlx::query("UPDATE cd_deployments SET next_poll_at=now() WHERE ci_run_id=$1")
        .bind(revision.id).execute(&db).await.unwrap();
    tick(&state).await.unwrap();
    let second = call(&state, project, owner, "developer", false).await.1;
    assert_eq!(second["domain"], domain);
    assert_eq!(second["deployment"]["status"], "available");
    assert_eq!(second["deployment"]["image_digest"], revision_digest);
    assert_ne!(second["deployment"]["image_digest"], first["deployment"]["image_digest"]);
    assert_eq!(second["deployment"]["commit_sha"], revision.commit_sha);
    let kubero = remote.lock().unwrap();
    assert_eq!((kubero.posts, kubero.puts), (1, 1));
    assert_eq!(kubero.app.as_ref().unwrap()["spec"]["image"]["containerPort"], 80);
    server.abort();
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires temporary PostgreSQL"]
async fn pilot_admin_to_public_url_without_ci(db: sqlx::PgPool) {
    exercise_pilot_update(db, PilotUpdate::Applied).await;
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires temporary PostgreSQL"]
async fn pilot_retry_with_helm_finalizer(db: sqlx::PgPool) {
    exercise_pilot_update(db, PilotUpdate::ProtectedMetadata).await;
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires temporary PostgreSQL"]
async fn pilot_retry_with_acknowledged_but_unchanged_app(db: sqlx::PgPool) {
    exercise_pilot_update(db, PilotUpdate::AcknowledgedWithoutReplace).await;
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires temporary PostgreSQL"]
async fn pilot_finalizer_detects_unapplied_replace(db: sqlx::PgPool) {
    exercise_pilot_update(db, PilotUpdate::HelmUnapplied).await;
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires temporary PostgreSQL"]
async fn pilot_finalizer_detects_stale_preflight(db: sqlx::PgPool) {
    exercise_pilot_update(db, PilotUpdate::HelmStale).await;
}

#[derive(Clone, Copy)]
enum PilotUpdate {
    Applied,
    ProtectedMetadata,
    HelmUnapplied,
    HelmStale,
    AcknowledgedWithoutReplace,
}

async fn exercise_pilot_update(db: sqlx::PgPool, update: PilotUpdate) {
    let admin:Uuid=sqlx::query_scalar("INSERT INTO users(name,email,password_hash,role) VALUES('op','op@test.invalid','unused','admin') RETURNING id").fetch_one(&db).await.unwrap();
    let developer: Uuid = sqlx::query_scalar("INSERT INTO users(name,email,password_hash) VALUES('Developer','developer@test.invalid','unused') RETURNING id")
        .fetch_one(&db).await.unwrap();
    let project:Uuid=sqlx::query_scalar("INSERT INTO projects(name,slug,user_id,repo_url,ci_managed) VALUES('Piloto','piloto',$1,'https://github.com/test/pilot',true) RETURNING id").bind(admin).fetch_one(&db).await.unwrap();
    let historic:Uuid=sqlx::query_scalar("INSERT INTO projects(name,slug,user_id,repo_url,ci_managed) VALUES('Otro','otro',$1,'https://github.com/test/site',true) RETURNING id").bind(admin).fetch_one(&db).await.unwrap();
    let mut cfg = crate::config::Config::from_env().unwrap();
    cfg.ci.registry_url = "https://10.10.10.10:5000".into();
    cfg.cd = CdConfig {
        pipeline: "atlas-cd-piloto".into(),
        phase: "production".into(),
        team: "test".into(),
        context: "mock".into(),
        pull_secret: "atlas-pull".into(),
        ..Default::default()
    };
    let blob = json!({"os":"linux","architecture":"arm64"}).to_string();
    let blob_hash = crate::ci_clients::digest(blob.as_bytes());
    let manifest = json!({"schemaVersion":2,"config":{"mediaType":"application/vnd.oci.image.config.v1+json","digest":blob_hash},"layers":[]}).to_string();
    let arm = crate::ci_clients::digest(manifest.as_bytes());
    let index = json!({"schemaVersion":2,"mediaType":"application/vnd.oci.image.index.v1+json","manifests":[
        {"digest":crate::ci_clients::digest(b"other"),"platform":{"os":"linux","architecture":"amd64"}},
        {"digest":arm,"platform":{"os":"linux","architecture":"arm64"}}
    ]}).to_string();
    let root = crate::ci_clients::digest(index.as_bytes());
    let root_header = root.clone();
    let arm_header = arm.clone();
    let image = format!("10.10.10.10:5000/atlas/test@{root}");
    let visible = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ready = visible.clone();
    let registry = axum::Router::new()
        .route(
            "/v2/atlas/test/manifests/:digest",
            axum::routing::get(move |Path(digest): Path<String>| {
                let (code, body) =
                    if ready.load(std::sync::atomic::Ordering::SeqCst) && digest == root_header {
                        (StatusCode::OK, index.clone())
                    } else if digest == arm_header {
                        (StatusCode::OK, manifest.clone())
                    } else {
                        (StatusCode::NOT_FOUND, String::new())
                    };
                async move { (code, [("docker-content-digest", digest)], body) }
            }),
        )
        .route(
            &format!("/v2/atlas/test/blobs/{blob_hash}"),
            axum::routing::get(move || async { blob }),
        );
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut reader = cfg.ci.clone();
    reader.allow_http_loopback = true;
    reader.registry_url = format!("http://{}", socket.local_addr().unwrap());
    let registry_server = tokio::spawn(async move { axum::serve(socket, registry).await.unwrap() });
    cfg.cd.pilot =
        Some(pilot::Pilot::validate(&project.to_string(), &image, &cfg.cd, &cfg.ci).unwrap());
    let remote = Arc::new(Mutex::new(Remote::default()));
    let registry_reader = crate::ci_clients::RegistryReader::new(&reader).unwrap();
    let mut state = AppState {
        config: cfg,
        db: db.clone(),
        ci_clients: None,
        kubero: Some(simulated(remote.clone())),
        cd_observer: Some(Arc::new(verify::Observer::Simulated(
            Verdict::Pending(UNVERIFIED),
            Some(registry_reader.clone()),
        ))),
        event_bus: crate::events::EventBus::new("invalid-test-url").await,
        ws_manager: crate::ws::WsManager::new(),
    };
    insert_run(&db, &fixture_run(&state.config.ci, historic)).await;
    async fn post(
        s: &AppState,
        id: Uuid,
        user: Uuid,
        role: &str,
        action: &str,
        body: &'static str,
    ) -> StatusCode {
        let jwt = crate::auth::create_jwt(user, role, &s.config.jwt_secret, 1).unwrap();
        crate::routes::create_router(s.clone())
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(format!("/api/admin/projects/{id}/cd-pilot/{action}"))
                    .header("authorization", format!("Bearer {jwt}"))
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }
    assert!(!tick(&state).await.unwrap());
    assert_eq!(
        post(&state, project, developer, "admin", "pipeline", "").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post(&state, project, Uuid::new_v4(), "admin", "pipeline", "").await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        post(&state, historic, admin, "admin", "pipeline", "").await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        post(&state, project, admin, "admin", "deploy", "").await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        post(&state, project, admin, "admin", "pipeline", "{}").await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post(&state, project, admin, "admin", "pipeline", "").await,
        StatusCode::CREATED
    );
    assert_eq!(
        post(&state, project, admin, "admin", "pipeline", "").await,
        StatusCode::OK
    );
    // Lost acknowledgement after POST: recover by reading the reservation, never recreating it.
    sqlx::query("UPDATE cd_targets SET pilot_pipeline_ready=false WHERE project_id=$1")
        .bind(project)
        .execute(&db)
        .await
        .unwrap();
    {
        let mut r = remote.lock().unwrap();
        r.pipeline.as_mut().unwrap()["domain"] = json!("foreign.atlasfy.site");
    }
    assert_eq!(
        post(&state, project, admin, "admin", "pipeline", "").await,
        StatusCode::CONFLICT
    );
    let receipt: Uuid =
        sqlx::query_scalar("SELECT pilot_reservation FROM cd_targets WHERE project_id=$1")
            .bind(project)
            .fetch_one(&db)
            .await
            .unwrap();
    remote.lock().unwrap().pipeline.as_mut().unwrap()["domain"] =
        json!(format!("r-{}.atlasfy.site", receipt.simple()));
    assert_eq!(
        post(&state, project, admin, "admin", "pipeline", "").await,
        StatusCode::OK
    );
    assert_eq!(
        post(&state, project, admin, "admin", "deploy", "").await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM cd_deployments WHERE project_id=$1")
            .bind(project)
            .fetch_one(&db)
            .await
            .unwrap(),
        0
    );
    visible.store(true, std::sync::atomic::Ordering::SeqCst);
    let (a, b) = tokio::join!(
        post(&state, project, admin, "admin", "deploy", ""),
        post(&state, project, admin, "admin", "deploy", "")
    );
    assert!(matches!(
        (a, b),
        (StatusCode::OK, StatusCode::ACCEPTED) | (StatusCode::ACCEPTED, StatusCode::OK)
    ));
    tick(&state).await.unwrap();
    assert_eq!(remote.lock().unwrap().posts, 1);
    let poll = || {
        sqlx::query("UPDATE cd_deployments SET next_poll_at=now() WHERE project_id=$1")
            .bind(project)
            .execute(&db)
    };
    // A v1 pilot already owns this KuberoApp, pinned to the authorized index.
    // Observation cannot mutate it. An explicit retry updates the same UID.
    {
        let mut r = remote.lock().unwrap();
        let app = r.app.as_mut().unwrap();
        assert_eq!(
            app["spec"]["image"]["repository"],
            "10.10.10.10:5000/atlas/test@sha256"
        );
        assert_eq!(
            app["spec"]["image"]["tag"],
            arm.strip_prefix("sha256:").unwrap()
        );
        app["spec"]["image"]["repository"] = json!("10.10.10.10:5000/atlas/test");
        app["spec"]["image"]["tag"] = json!(format!("pilot@{root}"));
    }
    poll().await.unwrap();
    tick(&state).await.unwrap();
    assert_eq!(
        call(&state, project, admin, "admin", false).await.1["deployment"]["status"],
        "blocked"
    );
    assert_eq!(remote.lock().unwrap().puts, 0);
    let before_retry = {
        let mut r = remote.lock().unwrap();
        r.stale_pilot_read = matches!(update, PilotUpdate::HelmStale);
        if matches!(
            update,
            PilotUpdate::AcknowledgedWithoutReplace | PilotUpdate::HelmUnapplied
        ) {
            let mut expected = r.app.as_ref().unwrap()["spec"]["image"].clone();
            expected["repository"] = json!("10.10.10.10:5000/atlas/test@sha256");
            expected["tag"] = json!(arm.strip_prefix("sha256:").unwrap());
            r.expected_unapplied_image = Some(expected);
        }
        let app = r.app.as_mut().unwrap();
        if matches!(
            update,
            PilotUpdate::ProtectedMetadata | PilotUpdate::HelmUnapplied | PilotUpdate::HelmStale
        ) {
            app["metadata"]["finalizers"] =
                json!(["helm.sdk.operatorframework.io/uninstall-release"]);
        }
        app.clone()
    };
    assert_eq!(
        post(&state, project, admin, "admin", "deploy", "").await,
        StatusCode::ACCEPTED
    );
    tick(&state).await.unwrap();
    if !matches!(
        update,
        PilotUpdate::Applied | PilotUpdate::ProtectedMetadata
    ) {
        let requested_puts = u32::from(!matches!(update, PilotUpdate::HelmStale));
        let first = call(&state, project, admin, "admin", false).await.1;
        assert_eq!(first["deployment"]["status"], "applying");
        assert_eq!(first["deployment"]["message"], UNKNOWN);
        poll().await.unwrap();
        tick(&state).await.unwrap();
        let last = call(&state, project, admin, "admin", false).await.1;
        assert_eq!(last["deployment"]["status"], "blocked");
        assert_eq!(
            last["deployment"]["message"],
            "La imagen observada difiere del digest solicitado. Se requiere conciliación."
        );
        assert!(last["domain"].is_null());
        let r = remote.lock().unwrap();
        assert_eq!((r.posts, r.puts), (1, requested_puts));
        assert_eq!(
            r.pilot_api_puts,
            u32::from(matches!(update, PilotUpdate::HelmUnapplied))
        );
        assert_eq!(r.app.as_ref(), Some(&before_retry));
        registry_server.abort();
        return;
    }
    {
        let r = remote.lock().unwrap();
        assert_eq!((r.posts, r.puts), (1, 1));
        assert_eq!(
            r.pilot_api_puts,
            u32::from(matches!(update, PilotUpdate::ProtectedMetadata))
        );
        let app = r.app.as_ref().unwrap();
        assert_eq!(
            app["metadata"]["finalizers"],
            before_retry["metadata"]["finalizers"]
        );
        assert_eq!(app["metadata"]["resourceVersion"], "2");
        assert_eq!(app["metadata"]["uid"], "mock-uid");
        let image = &app["spec"]["image"];
        let rendered = format!(
            "{}:{}",
            image["repository"].as_str().unwrap(),
            image["tag"].as_str().unwrap()
        );
        assert_eq!(rendered, format!("10.10.10.10:5000/atlas/test@{arm}"));
    }
    poll().await.unwrap();
    tick(&state).await.unwrap();
    let summary = call(&state, project, admin, "admin", false).await.1;
    assert_eq!(summary["deployment"]["status"], "verifying");
    assert!(summary["domain"].is_null());
    state.cd_observer = Some(Arc::new(verify::Observer::Simulated(
        Verdict::Ready("TLS pendiente."),
        Some(registry_reader.clone()),
    )));
    poll().await.unwrap();
    tick(&state).await.unwrap();
    let summary = call(&state, project, admin, "admin", false).await.1;
    assert_eq!(summary["deployment"]["status"], "ready");
    assert!(summary["domain"].is_null());
    sqlx::query("UPDATE cd_deployments SET started_at=now()-interval '12 minutes' WHERE project_id=$1")
        .bind(project).execute(&db).await.unwrap();
    poll().await.unwrap();
    tick(&state).await.unwrap();
    let summary = call(&state, project, admin, "admin", false).await.1;
    assert_eq!(summary["deployment"]["status"], "ready");
    assert!(summary["domain"].is_null());

    state.cd_observer = Some(Arc::new(verify::Observer::Simulated(
        Verdict::Available,
        Some(registry_reader),
    )));
    poll().await.unwrap();
    tick(&state).await.unwrap();
    let summary = call(&state, project, admin, "admin", false).await.1;
    assert_eq!(summary["deployment"]["status"], "available");
    assert_eq!(summary["domain"], "piloto-cd.atlasfy.site");
    assert!(
        summary["deployment"]["ci_run_id"].is_null()
            && summary["deployment"]["commit_sha"].is_null()
    );
    assert_eq!(summary["deployment"]["source"], "nas_pilot");
    assert_eq!(summary["deployment"]["image_digest"], root);
    assert_eq!(summary["deployment"]["image_reference"], image);
    assert_eq!(remote.lock().unwrap().puts, 1);
    registry_server.abort();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM ci_runs WHERE project_id=$1")
            .bind(project)
            .fetch_one(&db)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM cd_deployments WHERE project_id=$1")
            .bind(historic)
            .fetch_one(&db)
            .await
            .unwrap(),
        0
    );
}

#[test]
fn pilot_config_rejects_global_flags_wrong_target_and_mutable_images() {
    let mut ci = CiConfig::from_env().unwrap();
    ci.registry_url = "https://10.10.10.10:5000".into();
    let mut cd = CdConfig {
        pipeline: "atlas-cd-piloto".into(),
        phase: "production".into(),
        team: "test".into(),
        context: "mock".into(),
        pull_secret: "pilot-pull".into(),
        ..Default::default()
    };
    let id = Uuid::new_v4().to_string();
    let hash = format!("sha256:{}", "a".repeat(64));
    let image = format!("10.10.10.10:5000/atlas/demo@{hash}");
    for bad in [
        "10.10.10.10:5000/atlas/demo:latest",
        "other.example/atlas/demo@sha256:no",
        &format!("10.10.10.10:5000/atlas/../demo@{hash}"),
        &format!("10.10.10.10:5000/other/demo@{hash}"),
    ] {
        assert!(pilot::Pilot::validate(&id, bad, &cd, &ci).is_err());
    }
    for flags in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        (cd.enabled, ci.enabled, ci.central_ready) = flags;
        assert!(pilot::Pilot::validate(&id, &image, &cd, &ci).is_err());
    }
    ci.central_ready = false;
    cd.pipeline = "cronometro".into();
    assert!(pilot::Pilot::validate(&id, &image, &cd, &ci).is_err());
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires temporary PostgreSQL"]
async fn rollback_older_migrator_reads_previous_ledger_and_live_tables(db: sqlx::PgPool) {
    use std::borrow::Cow;
    let mut conn = db.acquire().await.unwrap();
    sqlx::raw_sql("CREATE SCHEMA rollback_fixture;
      CREATE TABLE rollback_fixture._sqlx_migrations (LIKE public._sqlx_migrations INCLUDING ALL);
      INSERT INTO rollback_fixture._sqlx_migrations SELECT * FROM public._sqlx_migrations WHERE version<=14;
      SET search_path=rollback_fixture,public;").execute(&mut *conn).await.unwrap();
    let all = sqlx::migrate!("./migrations");
    let previous = sqlx::migrate::Migrator {
        migrations: Cow::Owned(all.iter().filter(|m| m.version <= 14).cloned().collect()),
        ..sqlx::migrate::Migrator::DEFAULT
    };
    previous.run_direct(&mut *conn).await.unwrap();
    let (old,live,same):(i64,i64,bool)=sqlx::query_as("SELECT (SELECT max(version) FROM _sqlx_migrations),
        (SELECT max(version) FROM public._sqlx_migrations), 'projects'::regclass='public.projects'::regclass")
        .fetch_one(&mut *conn).await.unwrap();
    let latest = all.iter().map(|m| m.version).max().unwrap();
    assert_eq!((old, live, same), (14, latest, true));
}
