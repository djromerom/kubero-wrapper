use super::*;
use axum::http::Response as HttpResponse;
use serde_json::{json, Value};
use std::collections::VecDeque;

struct Step {
    path: &'static str,
    status: u16,
    body: Value,
    bearer: Option<String>,
    method: Method,
    payload: Option<Value>,
}

fn token(exp: i64, signature: &str) -> String {
    let payload = URL_SAFE_NO_PAD.encode(json!({"exp":exp}).to_string());
    format!("header.{payload}.{signature}")
}

fn login(jwt: &str) -> Step {
    Step {
        path: "/api/auth/login",
        status: 201,
        body: json!({"access_token":jwt}),
        bearer: None,
        method: Method::POST,
        payload: Some(json!({"username":"fixture","password":"synthetic"})),
    }
}

fn get(path: &'static str, jwt: &str, status: u16, body: Value) -> Step {
    Step {
        path,
        status,
        body,
        bearer: Some(jwt.to_owned()),
        method: Method::GET,
        payload: None,
    }
}

// Compare every method, path and auth header in order, entirely in process.
fn fixture(steps: Vec<Step>) -> (KuberoClient, impl Fn()) {
    let queue = Arc::new(std::sync::Mutex::new(VecDeque::from(steps)));
    let pending = queue.clone();
    let mut client = KuberoClient::new("fixture".into(), "synthetic".into()).unwrap();
    Arc::get_mut(&mut client.0).unwrap().mock = Some(Box::new(move |req| {
        let step = queue
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected request");
        assert_eq!(req.url().as_str(), format!("{ORIGIN}{}", step.path));
        assert_eq!(req.method(), step.method);
        let payload = req
            .body()
            .map(|b| serde_json::from_slice::<Value>(b.as_bytes().unwrap()).unwrap());
        assert_eq!(payload, step.payload);
        if let Some(bearer) = step.bearer {
            assert_eq!(
                req.headers()["authorization"].to_str().unwrap(),
                format!("Bearer {bearer}")
            );
        } else {
            assert_eq!(req.method(), reqwest::Method::POST);
            assert_eq!(req.url().path(), "/api/auth/login");
            assert!(req.headers().get("authorization").is_none());
        }
        if step.status == 0 {
            return Err(unavailable());
        }
        Ok(HttpResponse::builder()
            .status(step.status)
            .body(step.body.to_string())
            .unwrap()
            .into())
    }));
    (client, move || assert!(pending.lock().unwrap().is_empty()))
}

const LIST: &str = "/api/pipelines";
const APPS: &str = "/api/pipelines/demo/apps";

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires temporary PostgreSQL to check current account roles"]
async fn inventory_routes_require_an_atlas_admin_and_use_a_separate_kubero_session(db: sqlx::PgPool) {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    let jwt = token(Utc::now().timestamp() + 300, "kubero");
    let (kubero, done) = fixture(vec![
        login(&jwt),
        get(LIST, &jwt, 200, json!({"items":[{"name":"demo"}]})),
        get(LIST, &jwt, 200, json!({"items":[{"name":"demo"}]})),
        get(APPS, &jwt, 200, json!({"name":"demo","phases":[]})),
        get(APPS, &jwt, 200, json!({"name":"demo","phases":[]})),
    ]);
    let mut config = crate::config::Config::from_env().unwrap();
    config.jwt_secret = "atlas-test-signing-key".into();
    let mut tokens = Vec::new();
    for role in ["admin", "developer", "atlas"] {
        let user: uuid::Uuid = sqlx::query_scalar(
            "INSERT INTO users(name,email,password_hash,role) VALUES($1,$2,'unused',$1) RETURNING id",
        )
        .bind(role)
        .bind(format!("{role}@test.invalid"))
        .fetch_one(&db)
        .await
        .unwrap();
        tokens.push(crate::auth::create_jwt(user, role, &config.jwt_secret, 1).unwrap());
    }
    let admin = &tokens[0];
    let developer = &tokens[1];
    let atlas = &tokens[2];
    let app = crate::routes::create_router(crate::routes::AppState {
        cd_observer: None,
        config,
        db,
        event_bus: crate::events::EventBus::new("invalid-test-url").await,
        kubero: Some(kubero),
        ci_clients: None,
        ws_manager: crate::ws::WsManager::new(),
    });
    for path in [
        "/api/admin/kubero/pipelines",
        "/api/admin/kubero/pipelines/demo/apps",
    ] {
        for (bearer, expected) in [
            (None, StatusCode::UNAUTHORIZED),
            (Some(&jwt), StatusCode::UNAUTHORIZED),
            (Some(developer), StatusCode::FORBIDDEN),
            (Some(admin), StatusCode::OK),
            (Some(atlas), StatusCode::OK),
        ] {
            let mut req = Request::get(path);
            if let Some(token) = bearer {
                req = req.header("Authorization", format!("Bearer {token}"));
            }
            let response = app
                .clone()
                .oneshot(req.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), expected, "{path}");
        }
    }
    done();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn simultaneous_readers_share_a_single_login() {
    let jwt = token(Utc::now().timestamp() + 300, "shared");
    let (client, done) = fixture(vec![
        login(&jwt),
        get(LIST, &jwt, 200, json!({"items":[]})),
        get(LIST, &jwt, 200, json!({"items":[]})),
    ]);
    let start = Arc::new(tokio::sync::Barrier::new(2));
    let reader = |client: KuberoClient| {
        let start = start.clone();
        tokio::spawn(async move {
            start.wait().await;
            client.pipelines().await.unwrap()
        })
    };
    let (first, second) = tokio::join!(reader(client.clone()), reader(client));
    first.unwrap();
    second.unwrap();
    done();
}

#[tokio::test]
async fn queries_share_login_and_return_only_inventory() {
    let jwt = token(Utc::now().timestamp() + 300, "first");
    let (client, done) = fixture(vec![
        login(&jwt),
        get(
            LIST,
            &jwt,
            200,
            json!({"items":[{"name":"demo","git":{"keys":"private"}}]}),
        ),
        get(
            APPS,
            &jwt,
            200,
            json!({"name":"demo","phases":[
                {"name":"prod","enabled":true,"apps":[{"name":"web","envVars":["private"]}]},
                {"name":"dev","enabled":false}
            ]}),
        ),
    ]);
    assert_eq!(
        serde_json::to_value(client.pipelines().await.unwrap()).unwrap(),
        json!({"items":[{"name":"demo"}]})
    );
    let apps = client.clone().applications("demo").await.unwrap();
    assert_eq!(
        serde_json::to_value(apps).unwrap(),
        json!({"name":"demo","phases":[
            {"name":"prod","enabled":true,"apps":[{"name":"web"}]}, {"name":"dev","enabled":false,"apps":[]}
        ]})
    );
    done();
}

#[tokio::test]
async fn expired_cache_is_replaced_before_get_and_401_refreshes_once() {
    let exp = Utc::now().timestamp() + 300;
    let a = token(exp, "a");
    let b = token(exp, "b");
    let (client, done) = fixture(vec![
        login(&a),
        get(LIST, &a, 401, Value::Null),
        login(&b),
        get(LIST, &b, 200, json!({"items":[]})),
        get(LIST, &b, 403, Value::Null),
    ]);
    *client.0.token.lock().await = Some(Arc::new(Token {
        value: "old".into(),
        expires_at: 0,
    }));
    assert!(client.pipelines().await.is_ok());
    assert!(client.pipelines().await.is_err());
    done();
}

use super::cd::{AppTarget, PipelinePhase, PipelineTarget, ProvisioningScope};

const SCOPE: ProvisioningScope<'static> = ProvisioningScope {
    team: "atlas",
    context: "k3s",
};

const APP: &str = "/api/apps/demo/prod/web";
const NEW: &str = "/api/apps/demo/prod/new";
const PUT: &str = "/api/apps/demo/prod/web/12";
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_routed_updates_preserve_one_version_and_one_ingress() {
    let id = uuid::Uuid::new_v4();
    let name = format!("atlas-{}", id.simple());
    let secret = "nas-pull";
    let mut spec = app_spec("old");
    spec["name"] = json!(name);
    spec["envVars"] = json!([{"name":"KEEP","value":"value"}]);
    let mut obj = resource(spec, "12");
    obj["metadata"]["name"] = json!(name);
    let stored = Arc::new(std::sync::Mutex::new((obj, 0)));
    let mock = stored.clone();
    let jwt = jwt();
    let client = KuberoClient::simulated(move |request| {
        let mut state = mock.lock().unwrap();
        let value = match *request.method() {
            Method::POST => json!({"access_token":jwt}),
            Method::GET => state.0.clone(),
            Method::PUT => {
                assert!(request.url().path().ends_with("/12"));
                assert_eq!(state.1, 0);
                state.0["spec"] =
                    serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
                state.0["metadata"]["resourceVersion"] = json!("13");
                state.1 += 1;
                Value::Null
            }
            _ => panic!("unexpected request"),
        };
        Ok(HttpResponse::builder()
            .status(200)
            .body(value.to_string())
            .unwrap()
            .into())
    });
    let start = Arc::new(tokio::sync::Barrier::new(2));
    let update = |tag: &'static str| {
        let client = client.clone();
        let name = name.clone();
        let start = start.clone();
        tokio::spawn(async move {
            let target = AppTarget {
                name: &name,
                ..target()
            };
            let web = super::cd::Exposure::new(id, secret, 8080).unwrap();
            start.wait().await;
            client
                .update_application(&target, "uid-1", "12", tag, Some(&web))
                .await
        })
    };
    let (a, b) = tokio::join!(update("release-a"), update("release-b"));
    assert!(matches!(
        (a.unwrap(), b.unwrap()),
        (Ok(_), Err(AppError::Conflict(_))) | (Err(AppError::Conflict(_)), Ok(_))
    ));
    let state = stored.lock().unwrap();
    assert_eq!(state.1, 1);
    assert_eq!(
        state.0["spec"]["ingress"]["hosts"][0]["host"],
        format!("{name}.atlasfy.site")
    );
    assert_eq!(state.0["spec"]["envVars"][0]["name"], "KEEP");
}

const PODS: &str = "/api/apps/demo/prod/web/pods";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn duplicate_creators_share_preflight_write_and_readback_order() {
    let jwt = jwt();
    let spec = app_spec("v1");
    let (client, done) = fixture(vec![
        login(&jwt),
        get(APPS, &jwt, 200, listed(json!([]))),
        write(Method::POST, NEW, &jwt, spec.clone(), 201),
        get(APP, &jwt, 200, resource(spec, "12")),
        get(APPS, &jwt, 200, listed(json!([{"name":"web"}]))),
    ]);
    let start = Arc::new(tokio::sync::Barrier::new(2));
    let create = |client: KuberoClient| {
        let start = start.clone();
        tokio::spawn(async move {
            start.wait().await;
            client
                .create_image_application(&target(), &SCOPE, "v1", 8080)
                .await
        })
    };
    let (first, second) = tokio::join!(create(client.clone()), create(client));
    assert!(matches!(
        (first.unwrap(), second.unwrap()),
        (Ok(_), Err(AppError::Conflict(_))) | (Err(AppError::Conflict(_)), Ok(_))
    ));
    done();
}

#[tokio::test]
async fn provisioning_requires_the_assigned_team_and_context() {
    let jwt = jwt();
    for (field, value) in [
        ("/access/teams", json!(["someone-else"])),
        ("/phases/0/context", json!("different")),
        ("/phases/0/enabled", json!(false)),
    ] {
        let mut inventory = listed(json!([]));
        *inventory.pointer_mut(field).unwrap() = value;
        let (client, done) = fixture(vec![login(&jwt), get(APPS, &jwt, 200, inventory)]);
        assert!(matches!(
            client
                .create_image_application(&target(), &SCOPE, "v1", 8080)
                .await,
            Err(AppError::Forbidden)
        ));
        done();
    }
}

#[tokio::test]
async fn lost_create_with_missing_readback_is_unconfirmed_and_never_reposted() {
    let jwt = jwt();
    let (client, done) = fixture(vec![
        login(&jwt),
        get(APPS, &jwt, 200, listed(json!([]))),
        write(Method::POST, NEW, &jwt, app_spec("v1"), 0),
        get(APP, &jwt, 404, Value::Null),
    ]);
    assert!(matches!(
        client
            .create_image_application(&target(), &SCOPE, "v1", 8080)
            .await,
        Err(AppError::ServiceUnavailable(_))
    ));
    done();
}

#[tokio::test]
async fn full_reads_are_uid_bound_bounded_and_reject_unexpected_responses() {
    let jwt = jwt();
    let mut oversized = resource(app_spec("v1"), "12");
    oversized["status"]["field"] = json!("x".repeat(4 * 1024 * 1024));
    for (uid, status, body) in [
        ("other-uid", 200, resource(app_spec("v1"), "12")),
        ("uid-1", 200, Value::Null),
        ("uid-1", 204, Value::Null),
        ("uid-1", 404, Value::Null),
        ("uid-1", 200, oversized),
    ] {
        let (client, done) = fixture(vec![login(&jwt), get(APP, &jwt, status, body)]);
        assert!(client.application(&target(), uid).await.is_err());
        done();
    }
}

#[tokio::test]
async fn pod_list_rejects_another_app_with_a_similar_name() {
    let jwt = jwt();
    let pod = json!({"name":"web-kuberoapp-web-kuberoapp-web-abcde-x1234","pipeline":"demo","phase":"prod","namespace":"demo-prod","status":"Running","containers":[]});
    let (client, done) = fixture(vec![
        login(&jwt),
        get(APP, &jwt, 200, resource(app_spec("v1"), "12")),
        get(PODS, &jwt, 200, json!([pod])),
    ]);
    assert!(client.pods(&target(), "uid-1").await.is_err());
    done();
}

fn target() -> AppTarget<'static> {
    AppTarget {
        pipeline: "demo",
        phase: "prod",
        name: "web",
        repository: "nas.example:5000/atlas/project",
    }
}

fn app_spec(tag: &str) -> Value {
    json!({"pipeline":"demo","phase":"prod","name":"web","deploymentstrategy":"docker","buildstrategy":"plain","autodeploy":false,
        "image":{"repository":"nas.example:5000/atlas/project","tag":tag,"containerPort":8080},
        "web":{"replicaCount":1},"worker":{"replicaCount":0},"ingress":{"enabled":false}})
}

#[tokio::test]
async fn split_digest_is_reserved_for_the_bound_pilot_repository() {
    let pilot = AppTarget {
        pipeline: "atlas-cd-piloto",
        phase: "production",
        name: "piloto-cd",
        repository: "10.10.10.10:5000/atlas/cronometro",
    };
    let hex = "a".repeat(64);
    let digest = format!("sha256:{hex}");
    assert!(cd::Image::PilotDigest(&digest).fields(&target()).is_err());
    assert!(cd::Image::PilotDigest("sha256:aa8ba2e4")
        .fields(&pilot)
        .is_err());
    let jwt = jwt();
    for (repository, tag, allowed) in [
        (format!("{}@sha256", pilot.repository), hex.clone(), true),
        (
            format!("{}@sha256", pilot.repository),
            "latest".into(),
            false,
        ),
        (
            "10.10.10.10:5000/atlas/other@sha256".into(),
            hex.clone(),
            false,
        ),
        (format!("{}@sha512", pilot.repository), hex, false),
    ] {
        let mut cr = resource(app_spec(&tag), "1");
        cr["metadata"]["namespace"] = json!("atlas-cd-piloto-production");
        cr["metadata"]["name"] = json!(pilot.name);
        cr["spec"]["name"] = json!(pilot.name);
        cr["spec"]["pipeline"] = json!(pilot.pipeline);
        cr["spec"]["phase"] = json!(pilot.phase);
        cr["spec"]["image"]["repository"] = json!(repository);
        let (client, done) = fixture(vec![
            login(&jwt),
            get(
                "/api/apps/atlas-cd-piloto/production/piloto-cd",
                &jwt,
                200,
                cr,
            ),
        ]);
        assert_eq!(client.application(&pilot, "uid-1").await.is_ok(), allowed);
        done();
    }
}

fn resource(spec: Value, version: &str) -> Value {
    json!({"apiVersion":"application.kubero.dev/v1alpha1","kind":"KuberoApp",
        "metadata":{"uid":"uid-1","name":"web","namespace":"demo-prod","resourceVersion":version,"labels":{"manager":"kubero"}},
        "spec":spec,"status":{"phase":"pending"}})
}

fn write(method: Method, path: &'static str, jwt: &str, spec: Value, status: u16) -> Step {
    Step {
        method,
        payload: Some(spec),
        ..get(path, jwt, status, json!({"message":"private"}))
    }
}

fn listed(apps: Value) -> Value {
    json!({"name":"demo","access":{"teams":["atlas"]},"phases":[{"name":"prod","context":"k3s","enabled":true,"apps":apps}]})
}

fn jwt() -> String {
    token(Utc::now().timestamp() + 300, "cd")
}

#[tokio::test]
async fn pipeline_contract_and_readback_after_ambiguous_create() {
    let jwt = jwt();
    let phase = PipelinePhase {
        name: "prod",
        context: "k3s",
    };
    let pipeline = PipelineTarget {
        name: "demo",
        phases: &[phase],
        domain: "apps.example",
        team: "atlas",
    };
    let body = json!({"pipelineName":"demo","domain":"apps.example","phases":[{"name":"prod","enabled":true,"context":"k3s","defaultEnvvars":[],"domain":"apps.example"}],
        "deploymentstrategy":"docker","buildstrategy":"plain","reviewapps":false,"dockerimage":"",
        "git":{"keys":{},"webhook":{}},"registry":{},"access":{"teams":["atlas"]},
        "buildpack":{"run":{},"fetch":{},"build":{}}});
    let mut observed = body.clone();
    observed.as_object_mut().unwrap().remove("pipelineName");
    observed["name"] = json!("demo");
    observed["resourceVersion"] = json!("12");
    for (status, team, ok) in [
        (201, "atlas", true),
        (503, "atlas", true),
        (201, "other", false),
    ] {
        observed["access"]["teams"] = json!([team]);
        let (client, done) = fixture(vec![
            login(&jwt),
            get(LIST, &jwt, 200, json!({"items":[]})),
            write(
                Method::POST,
                "/api/pipelines/new",
                &jwt,
                body.clone(),
                status,
            ),
            get("/api/pipelines/demo", &jwt, 200, observed.clone()),
        ]);
        assert_eq!(client.create_pipeline(&pipeline).await.is_ok(), ok);
        done();
    }
    let (client, done) = fixture(vec![
        login(&jwt),
        get(LIST, &jwt, 200, json!({"items":[{"name":"demo"}]})),
    ]);
    assert!(matches!(
        client.create_pipeline(&pipeline).await,
        Err(AppError::Conflict(_))
    ));
    done();
}

#[tokio::test]
async fn create_app_uses_flat_oci_spec_and_confirms_even_after_transport_loss() {
    let jwt = jwt();
    for status in [201, 0, 502] {
        let spec = app_spec("build-1");
        let (client, done) = fixture(vec![
            login(&jwt),
            get(APPS, &jwt, 200, listed(json!([]))),
            write(Method::POST, NEW, &jwt, spec.clone(), status),
            get(APP, &jwt, 200, resource(spec, "12")),
        ]);
        let app = client
            .create_image_application(&target(), &SCOPE, "build-1", 8080)
            .await
            .unwrap();
        assert_eq!(app.uid(), "uid-1");
        assert_eq!(app.resource()["status"]["phase"], "pending");
        done();
    }
}

#[tokio::test]
async fn create_refuses_duplicates_and_ambiguous_inventory() {
    let jwt = jwt();
    for inventory in [
        listed(json!([{"name":"web"}])),
        listed(Value::Null),
        json!({"name":"foreign","phases":[]}),
        json!({"name":"demo","phases":[{"name":"prod","enabled":false,"apps":[]}]}),
    ] {
        let (client, done) = fixture(vec![login(&jwt), get(APPS, &jwt, 200, inventory)]);
        assert!(client
            .create_image_application(&target(), &SCOPE, "a", 8080)
            .await
            .is_err());
        done();
    }
}

#[tokio::test]
async fn versioned_put_preserves_unknown_fields_and_does_not_replay_uncertain_writes() {
    let jwt = jwt();
    let mut spec = app_spec("old");
    spec["extension"] = json!({"nested":[true,null,3]});
    spec["image"]["run"] = json!({"securityContext":{"runAsNonRoot":true}});
    spec["ingress"] = json!({"className":"traefik","hosts":[]});
    let old = resource(spec.clone(), "12");
    spec["image"]["tag"] = json!("new");
    for (status, observed, ok) in [
        (200, resource(spec.clone(), "13"), true),
        (0, resource(spec.clone(), "13"), true),
        (503, old.clone(), false),
        (200, old.clone(), false),
        (200, Value::Null, false),
    ] {
        let (client, done) = fixture(vec![
            login(&jwt),
            get(APP, &jwt, 200, old.clone()),
            write(Method::PUT, PUT, &jwt, spec.clone(), status),
            get(APP, &jwt, 200, observed),
        ]);
        assert_eq!(
            client
                .update_image(&target(), "uid-1", "12", "new")
                .await
                .is_ok(),
            ok
        );
        done();
    }
    // A later call after a lost response observes the new state and sends no PUT.
    let (client, done) = fixture(vec![login(&jwt), get(APP, &jwt, 200, resource(spec, "13"))]);
    assert!(client
        .update_image(&target(), "uid-1", "12", "new")
        .await
        .is_ok());
    done();
}

#[tokio::test]
async fn update_refuses_foreign_replaced_stale_or_unpreservable_resources() {
    let jwt = jwt();
    for (field, value) in [
        ("/spec/pipeline", json!("elsewhere")),
        ("/spec/phase", json!("other")),
        ("/spec/name", json!("other")),
        ("/metadata/name", json!("other")),
        ("/metadata/namespace", json!("foreign")),
        ("/metadata/uid", json!("uid-2")),
        ("/metadata/resourceVersion", json!("13")),
        ("/spec/image/repository", json!("other.example/proj")),
        ("/spec/autodeploy", json!(true)),
        ("/spec/deploymentstrategy", json!("git")),
        ("/spec/buildstrategy", json!("dockerfile")),
        (
            "/metadata/labels",
            json!({"manager":"kubero","custom":"preserve"}),
        ),
    ] {
        let mut old = resource(app_spec("old"), "12");
        *old.pointer_mut(field).unwrap() = value;
        let (client, done) = fixture(vec![login(&jwt), get(APP, &jwt, 200, old)]);
        assert!(matches!(
            client.update_image(&target(), "uid-1", "12", "new").await,
            Err(AppError::Conflict(_))
        ));
        done();
    }
}

#[tokio::test]
async fn write_handles_guard_rejection_not_found_and_conflict() {
    let first = jwt();
    let fresh = token(Utc::now().timestamp() + 300, "new");
    let spec = app_spec("new");
    for status in [401, 403, 404, 409, 422] {
        let mut steps = vec![
            login(&first),
            get(APP, &first, 200, resource(app_spec("old"), "12")),
            write(Method::PUT, PUT, &first, spec.clone(), status),
        ];
        if status == 401 {
            steps.extend([
                login(&fresh),
                write(Method::PUT, PUT, &fresh, spec.clone(), 200),
                get(APP, &fresh, 200, resource(spec.clone(), "13")),
            ]);
        }
        let (client, done) = fixture(steps);
        let result = client.update_image(&target(), "uid-1", "12", "new").await;
        match status {
            401 => assert!(result.is_ok()),
            404 => assert!(matches!(result, Err(AppError::NotFound))),
            409 => assert!(matches!(result, Err(AppError::Conflict(_)))),
            _ => assert!(!result.err().unwrap().to_string().contains("private")),
        }
        done();
    }
}

#[tokio::test]
async fn input_validation_precedes_login_and_rejects_unverified_digest_syntax() {
    let (client, done) = fixture(vec![]);
    for t in [
        AppTarget {
            name: "../admin",
            ..target()
        },
        AppTarget {
            phase: "bad/phase",
            ..target()
        },
        AppTarget {
            repository: "other@example.com/path",
            ..target()
        },
        AppTarget {
            repository: "https://nas.example/x",
            ..target()
        },
    ] {
        assert!(matches!(
            client.application(&t, "uid-1").await,
            Err(AppError::BadRequest(_))
        ));
    }
    for tag in ["v1@sha256:abcdef", "latest/foo", ".", ""] {
        assert!(matches!(
            client
                .create_image_application(&target(), &SCOPE, tag, 8080)
                .await,
            Err(AppError::BadRequest(_))
        ));
    }
    assert!(matches!(
        client
            .update_image(&target(), "uid-1", "../13", "valid")
            .await,
        Err(AppError::BadRequest(_))
    ));
    done();
}

#[tokio::test]
async fn pods_are_scoped_observations_and_missing_readiness_stays_unknown() {
    let jwt = jwt();
    let mut pod = json!({"name":"web-kuberoapp-web-abcde-x1234","pipeline":"demo","phase":"prod","namespace":"demo-prod","status":"Pending",
        "containers":[{"name":"kuberoapp-web","image":"nas.example:5000/atlas/project:tag"}]});
    for foreign in [false, true] {
        if foreign {
            pod["namespace"] = json!("other");
        }
        let (client, done) = fixture(vec![
            login(&jwt),
            get(APP, &jwt, 200, resource(app_spec("tag"), "12")),
            get(PODS, &jwt, 200, json!([pod])),
        ]);
        let result = client.pods(&target(), "uid-1").await;
        if foreign {
            assert!(result.is_err());
        } else {
            assert_eq!(result.unwrap()[0].containers[0].ready, None);
        }
        done();
    }
}

#[tokio::test]
async fn rejected_retry_stops_and_invalidates_cached_token() {
    let jwt = token(Utc::now().timestamp() + 300, "invalidated");
    let (client, done) = fixture(vec![
        login(&jwt),
        get(LIST, &jwt, 401, Value::Null),
        login(&jwt),
        get(LIST, &jwt, 401, Value::Null),
    ]);
    assert!(client.pipelines().await.is_err());
    assert!(client.0.token.lock().await.is_none());
    done();
}

#[tokio::test]
async fn invalid_or_rejected_login_never_sends_inventory_request() {
    for step in [
        login("malformed"),
        login(&token(0, "expired")),
        Step {
            body: json!({"status":400,"message":"private"}),
            ..login("")
        },
        Step {
            status: 403,
            body: json!({"message":"private"}),
            ..login("")
        },
    ] {
        let (client, done) = fixture(vec![step]);
        let err = client.pipelines().await.err().unwrap();
        assert!(!err.to_string().contains("private"));
        assert!(client.0.token.lock().await.is_none());
        done();
    }
}

#[tokio::test]
async fn invalid_pipeline_is_local_and_unexpected_responses_are_rejected() {
    let jwt = token(Utc::now().timestamp() + 300, "test");
    let (client, done) = fixture(vec![
        login(&jwt),
        get(APPS, &jwt, 200, json!({"name":"other","phases":[]})),
        get(APPS, &jwt, 404, Value::Null),
        get(LIST, &jwt, 200, json!([])),
    ]);
    assert!(matches!(
        client.applications("../auth").await,
        Err(AppError::BadRequest(_))
    ));
    assert!(client.applications("demo").await.is_err());
    assert!(matches!(
        client.applications("demo").await,
        Err(AppError::NotFound)
    ));
    assert!(client.pipelines().await.is_err());
    done();
}
