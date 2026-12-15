//! Kubero v3.1.1 inventory and internal CD client. CD has no HTTP route in Atlas.
//! Upstream: <https://github.com/kubero-dev/kubero/blob/v3.1.1/server/src/pipelines/pipelines.service.ts>.
use std::{sync::Arc, time::Duration};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::Utc;
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Mutex;

use crate::error::{AppError, AppResult};

const ORIGIN: &str = "http://kubero.kubero.svc.cluster.local:2000";
mod pilot_replace;

#[cfg(test)]
mod tests;

#[derive(Clone)]
pub struct KuberoClient(Arc<Session>);

struct Session {
    http: Client,
    username: String,
    password: String,
    token: Mutex<Option<Arc<Token>>>,
    // Serialize preflight, mutation and readback across clones of this client.
    // Kubero has no idempotency key for creates. Inventory reads remain concurrent.
    writer: Mutex<()>,
    #[cfg(test)]
    mock: Option<Box<dyn Fn(reqwest::Request) -> AppResult<Response> + Send + Sync>>,
}

struct Token {
    value: String,
    expires_at: i64,
}

#[derive(Deserialize, Serialize)]
pub struct PipelineList {
    items: Vec<NamedResource>,
}

// Kubero also returns repository configuration and app environments. Expose
// only inventory fields to Atlas, even when the upstream includes credentials.
#[derive(Deserialize, Serialize)]
struct NamedResource {
    name: String,
}

#[derive(Deserialize, Serialize)]
pub struct PipelineApps {
    name: String,
    phases: Vec<Phase>,
}

#[derive(Deserialize, Serialize)]
struct Phase {
    name: String,
    enabled: bool,
    #[serde(default)]
    apps: Vec<NamedResource>,
}

fn unavailable() -> AppError {
    AppError::ServiceUnavailable("No se pudo consultar Kubero.".into())
}

fn invalid_response() -> AppError {
    AppError::ServiceUnavailable("Kubero devolvió una respuesta inesperada.".into())
}

fn conflict() -> AppError {
    AppError::Conflict("El recurso de Kubero existe o ha cambiado.".into())
}

fn label(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn access_rejected() -> AppError {
    AppError::ServiceUnavailable(
        "Kubero rechazó la autenticación o los permisos de la cuenta de servicio.".into(),
    )
}

async fn json<T: DeserializeOwned>(mut response: Response, limit: usize) -> AppResult<T> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
        if chunk.len() > limit - bytes.len() {
            return Err(invalid_response());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| invalid_response())
}

impl KuberoClient {
    #[cfg(test)]
    pub(crate) fn simulated(
        mock: impl Fn(reqwest::Request) -> AppResult<Response> + Send + Sync + 'static,
    ) -> Self {
        let mut client = Self::new("fixture".into(), "synthetic".into()).unwrap();
        Arc::get_mut(&mut client.0).unwrap().mock = Some(Box::new(mock));
        client
    }
    pub fn from_env() -> anyhow::Result<Option<Self>> {
        let username = crate::config::secret("KUBERO_USERNAME")?;
        let password = crate::config::secret("KUBERO_PASSWORD")?;
        if username.is_empty() && password.is_empty() {
            return Ok(None);
        }
        anyhow::ensure!(
            !username.trim().is_empty() && !password.is_empty(),
            "Configura KUBERO_USERNAME y KUBERO_PASSWORD para consultar Kubero"
        );
        Ok(Some(Self::new(username, password)?))
    }

    fn new(username: String, password: String) -> anyhow::Result<Self> {
        let http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self(Arc::new(Session {
            http,
            username,
            password,
            token: Mutex::new(None),
            writer: Mutex::new(()),
            #[cfg(test)]
            mock: None,
        })))
    }

    async fn send(&self, builder: RequestBuilder) -> AppResult<Response> {
        let (http, request) = builder.build_split();
        let request = request.map_err(|_| invalid_response())?;
        #[cfg(test)]
        if let Some(mock) = &self.0.mock {
            return mock(request);
        }
        http.execute(request).await.map_err(|_| unavailable())
    }

    async fn token(&self) -> AppResult<Arc<Token>> {
        // Serialize login only. The lock is released before each resource request.
        let mut cache = self.0.token.lock().await;
        let now = Utc::now().timestamp();
        if let Some(token) = cache.as_ref().filter(|t| t.expires_at > now) {
            return Ok(token.clone());
        }
        *cache = None;
        let response = self
            .send(self.0.http.post(format!("{ORIGIN}/api/auth/login")).json(
                &serde_json::json!({"username": self.0.username, "password": self.0.password}),
            ))
            .await?;
        match response.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(access_rejected()),
            status if !status.is_success() => return Err(unavailable()),
            _ => {}
        }
        #[derive(Deserialize)]
        struct Login {
            access_token: String,
        }
        #[derive(Deserialize)]
        struct Lifetime {
            exp: i64,
        }
        let login: Login = json(response, 64 * 1024).await?;
        // exp is only a cache deadline. Kubero verifies the JWT on every request.
        let mut parts = login.access_token.split('.');
        let (Some(header), Some(payload), Some(signature), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(invalid_response());
        };
        if header.is_empty() || signature.is_empty() {
            return Err(invalid_response());
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(payload)
            .map_err(|_| invalid_response())?;
        let lifetime: Lifetime = serde_json::from_slice(&bytes).map_err(|_| invalid_response())?;
        if lifetime.exp <= Utc::now().timestamp() {
            return Err(invalid_response());
        }
        let token = Arc::new(Token {
            value: login.access_token,
            expires_at: lifetime.exp,
        });
        *cache = Some(token.clone());
        Ok(token)
    }

    // None means a write may have reached Kubero. Its caller MUST read back the
    // resource. Only an explicit 401 from the JWT guard permits immediate replay.
    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> AppResult<Option<Response>> {
        let url = format!("{ORIGIN}{path}");
        for attempt in 0..2 {
            let token = self.token().await?;
            let mut req = self
                .0
                .http
                .request(method.clone(), &url)
                .bearer_auth(&token.value);
            if let Some(body) = body {
                req = req.json(body);
            }
            let response = match self.send(req).await {
                Ok(response) => response,
                Err(_) if body.is_some() => return Ok(None),
                Err(err) => return Err(err),
            };
            match response.status() {
                StatusCode::UNAUTHORIZED => {
                    let mut cache = self.0.token.lock().await;
                    if cache
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &token))
                    {
                        *cache = None;
                    }
                    if attempt == 1 {
                        return Err(access_rejected());
                    }
                }
                StatusCode::FORBIDDEN => return Err(access_rejected()),
                StatusCode::NOT_FOUND => return Err(AppError::NotFound),
                StatusCode::CONFLICT => return Err(conflict()),
                status if status.is_success() => return Ok(Some(response)),
                status
                    if body.is_some()
                        && (status.is_server_error()
                            || matches!(
                                status,
                                StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS
                            )) =>
                {
                    return Ok(None)
                }
                _ => return Err(unavailable()),
            }
        }
        Err(unavailable())
    }

    async fn inventory<T: DeserializeOwned>(&self, path: &str) -> AppResult<T> {
        let response = self
            .request(Method::GET, path, None)
            .await?
            .ok_or_else(invalid_response)?;
        if response.status() != StatusCode::OK {
            return Err(invalid_response());
        }
        json(response, 4 * 1024 * 1024).await
    }

    pub async fn pipelines(&self) -> AppResult<PipelineList> {
        self.inventory("/api/pipelines").await
    }

    pub async fn applications(&self, pipeline: &str) -> AppResult<PipelineApps> {
        if !label(pipeline) {
            return Err(AppError::BadRequest("Nombre de pipeline no válido.".into()));
        }
        let result: PipelineApps = self
            .inventory(&format!("/api/pipelines/{pipeline}/apps"))
            .await?;
        if result.name != pipeline {
            return Err(invalid_response());
        }
        Ok(result)
    }
}

/// Internal inputs are assigned by Atlas from its authorized project/CI records.
/// They must never be deserialized from a developer request or Kubero inventory.
/// Provisioning requires exclusive ownership of the assigned names in Kubero.
#[allow(dead_code)]
pub(crate) mod cd {
    use super::*;

    pub struct PipelinePhase<'a> {
        pub name: &'a str,
        pub context: &'a str,
    }

    pub struct PipelineTarget<'a> {
        pub name: &'a str,
        pub domain: &'a str,
        pub team: &'a str,
        pub phases: &'a [PipelinePhase<'a>],
    }

    pub struct AppTarget<'a> {
        pub pipeline: &'a str,
        pub phase: &'a str,
        pub name: &'a str,
        /// Fully qualified repository assigned to this project, without a tag.
        pub repository: &'a str,
    }

    /// Provisioning is restricted to a team and context assigned by Atlas.
    /// Subsequent changes bind to the UID of the resource in that context.
    pub struct ProvisioningScope<'a> {
        pub team: &'a str,
        pub context: &'a str,
    }

    /// Includes metadata, spec, status and extension fields; never log or
    /// serialize this object into the public inventory (spec can contain secrets).
    pub struct Application(Value);
    impl Application {
        pub fn resource(&self) -> &Value {
            &self.0
        }
        pub fn uid(&self) -> &str {
            self.0["metadata"]["uid"].as_str().unwrap()
        }
        pub fn version(&self) -> &str {
            self.0["metadata"]["resourceVersion"].as_str().unwrap()
        }
    }

    #[derive(Deserialize)]
    pub struct Pod {
        pub name: String,
        namespace: String,
        pipeline: String,
        phase: String,
        pub status: String,
        pub containers: Vec<Container>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Container {
        pub name: String,
        pub image: String,
        pub ready: Option<bool>,
        pub started: Option<bool>,
        pub restart_count: Option<u32>,
    }

    fn invalid_target() -> AppError {
        AppError::BadRequest("Destino o referencia OCI de Kubero no válidos.".into())
    }

    fn readback_error(err: AppError) -> AppError {
        match err {
            AppError::NotFound => AppError::ServiceUnavailable(
                "Escritura sin confirmar en Kubero. Comprueba el recurso antes de reintentar."
                    .into(),
            ),
            other => other,
        }
    }

    fn hostname(s: &str) -> bool {
        s.len() <= 253 && s.split('.').all(label)
    }

    fn context_name(s: &str) -> bool {
        !s.is_empty() && s.len() <= 253 && s.trim() == s && !s.chars().any(char::is_control)
    }

    fn identifier(s: &str) -> bool {
        !s.is_empty()
            && s.len() <= 253
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    }

    pub(crate) fn repository(s: &str) -> bool {
        let Some((registry, path)) = s.split_once('/') else {
            return false;
        };
        let host = match registry.split_once(':') {
            Some((host, port))
                if port.parse::<u16>().is_ok_and(|n| n != 0)
                    && port.bytes().all(|c| c.is_ascii_digit()) =>
            {
                host
            }
            None if registry.contains('.') || registry == "localhost" => registry,
            _ => return false,
        };
        s.len() <= 255
            && hostname(host)
            && path.split('/').all(|part| {
                let alnum = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
                let bytes = part.as_bytes();
                bytes.first().copied().is_some_and(alnum)
                    && bytes.last().copied().is_some_and(alnum)
                    && bytes
                        .iter()
                        .all(|&c| alnum(c) || matches!(c, b'.' | b'_' | b'-'))
                    && part
                        .replace("__", "_")
                        .split(['.', '_'])
                        .all(|p| !p.is_empty() && !p.starts_with('-') && !p.ends_with('-'))
            })
    }

    fn validate_tag(tag: &str) -> AppResult<()> {
        if tag.is_empty()
            || tag.len() > 128
            || tag.starts_with(['.', '-'])
            || !tag
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
        {
            return Err(invalid_target());
        }
        Ok(())
    }

    pub enum Image<'a> {
        Tag(&'a str),
        PilotDigest(&'a str),
        PrivatePilotDigest { digest: &'a str, use_pull_secret: bool },
        Published { run: uuid::Uuid, digest: &'a str },
    }

    impl<'a> From<&'a str> for Image<'a> {
        fn from(tag: &'a str) -> Self {
            Self::Tag(tag)
        }
    }

    impl Image<'_> {
        pub fn fields(&self, target: &AppTarget<'_>) -> AppResult<(String, String)> {
            let tag = match self {
                Image::PilotDigest(digest) | Image::PrivatePilotDigest { digest, .. }
                    if crate::ci_clients::valid_digest(digest)
                        && (match self {
                            Image::PilotDigest(_) => crate::cd::pilot::is_pilot_target(target),
                            _ => crate::private_cd_pilot::is_target(target),
                        }) =>
                {
                    // Operator v0.2.2 joins these fields with a literal colon.
                    // Keep the registry/provenance repository on AppTarget unchanged.
                    let (algorithm, hex) = digest.split_once(':').ok_or_else(invalid_target)?;
                    return Ok((format!("{}@{algorithm}", target.repository), hex.into()));
                }
                Image::Tag(tag) => {
                    validate_tag(tag)?;
                    tag.to_string()
                }
                Image::Published { run, digest } if crate::ci_clients::valid_digest(digest) => {
                    format!("{run}@{digest}")
                }
                _ => return Err(invalid_target()),
            };
            Ok((target.repository.to_owned(), tag))
        }
    }

    /// Platform-assigned host under a reserved namespace; never accepts a URL
    /// or an Ingress annotation from a repository or developer request.
    pub struct Exposure {
        pub host: String,
        pub pull_secret: String,
        pub port: u16,
    }
    impl Exposure {
        pub fn new(project: uuid::Uuid, secret: &str, port: u16) -> AppResult<Self> {
            if !label(secret) || port == 0 {
                return Err(invalid_target());
            }
            Ok(Self {
                host: format!("atlas-{}.atlasfy.site", project.simple()),
                pull_secret: secret.into(),
                port,
            })
        }
        fn ingress(&self) -> Value {
            json!({"enabled":true,"className":"traefik","annotations":{},"tls":[],
                "hosts":[{"host":self.host,"paths":[{"path":"/","pathType":"Prefix"}]}]})
        }
        fn check_target(&self, target: &AppTarget<'_>) -> AppResult<()> {
            if self.host != format!("{}.atlasfy.site", target.name) {
                return Err(invalid_target());
            }
            Ok(())
        }
        pub fn matches(&self, spec: &Value) -> bool {
            spec["ingress"] == self.ingress()
                && spec["imagePullSecrets"] == json!([{"name":self.pull_secret}])
                && spec["image"]["containerPort"] == self.port
        }
        fn apply(&self, spec: &mut Value) -> AppResult<()> {
            if !(spec["ingress"] == json!({"enabled":false}) || spec["ingress"] == self.ingress())
                || !(spec["imagePullSecrets"].is_null()
                    || spec["imagePullSecrets"] == json!([])
                    || spec["imagePullSecrets"] == json!([{"name":self.pull_secret}]))
            {
                return Err(conflict());
            }
            spec["ingress"] = self.ingress();
            spec["imagePullSecrets"] = json!([{"name":self.pull_secret}]);
            spec["image"]["containerPort"] = json!(self.port);
            Ok(())
        }
    }

    impl AppTarget<'_> {
        fn path(&self) -> AppResult<String> {
            if ![self.pipeline, self.phase, self.name]
                .into_iter()
                .all(label)
                || self.name == "new"
                || self.pipeline.len() + 1 + self.phase.len() > 63
                || !repository(self.repository)
            {
                return Err(invalid_target());
            }
            Ok(format!(
                "/api/apps/{}/{}/{}",
                self.pipeline, self.phase, self.name
            ))
        }

        fn validate_resource(&self, v: Value) -> AppResult<Application> {
            let meta = &v["metadata"];
            let spec = &v["spec"];
            if v["kind"] != "KuberoApp"
                || v["apiVersion"] != "application.kubero.dev/v1alpha1"
                || !meta["uid"].as_str().is_some_and(identifier)
                || !meta["resourceVersion"].as_str().is_some_and(identifier)
            {
                return Err(invalid_response());
            }
            if meta["name"] != self.name
                || meta["namespace"] != format!("{}-{}", self.pipeline, self.phase)
                || spec["name"] != self.name
                || spec["pipeline"] != self.pipeline
                || spec["phase"] != self.phase
                || spec["deploymentstrategy"] != "docker"
                || spec["buildstrategy"] != "plain"
                || spec["autodeploy"] != false
                || !meta["deletionTimestamp"].is_null()
            {
                return Err(conflict());
            }
            let image = &spec["image"];
            let tag = image["tag"].as_str().ok_or_else(invalid_response)?;
            if image["repository"] != self.repository
                && !((crate::cd::pilot::is_pilot_target(self) || crate::private_cd_pilot::is_target(self))
                    && image["repository"] == format!("{}@sha256", self.repository)
                    && crate::ci_clients::valid_digest(&format!("sha256:{tag}")))
            {
                return Err(conflict());
            }
            Ok(Application(v))
        }
    }

    // Kubernetes can add default fields. Every requested field must still be observed.
    fn contains(actual: &Value, desired: &Value) -> bool {
        match desired {
            Value::Object(fields) => {
                actual.is_object()
                    && fields
                        .iter()
                        .all(|(k, v)| actual.get(k).is_some_and(|a| contains(a, v)))
            }
            Value::Array(items) => actual.as_array().is_some_and(|a| {
                a.len() == items.len() && a.iter().zip(items).all(|(a, d)| contains(a, d))
            }),
            _ => actual == desired,
        }
    }

    fn image_patch(current: &Application, spec: &Value) -> Value {
        json!([
            {"op":"test","path":"/metadata/uid","value":current.uid()},
            {"op":"test","path":"/metadata/resourceVersion","value":current.version()},
            {"op":"replace","path":"/spec/image/repository","value":spec["image"]["repository"]},
            {"op":"replace","path":"/spec/image/tag","value":spec["image"]["tag"]}
        ])
    }

    async fn patch_published_image(
        target: &AppTarget<'_>,
        current: &Application,
        spec: &Value,
    ) -> AppResult<Application> {
        let namespace = format!("{}-{}", target.pipeline, target.phase);
        let path = format!("/apis/application.kubero.dev/v1alpha1/namespaces/{namespace}/kuberoapps/{}", target.name);
        let request = axum::http::Request::patch(path)
            .header("content-type", "application/json-patch+json")
            .body(serde_json::to_vec(&image_patch(current, spec)).map_err(|_| invalid_response())?)
            .map_err(|_| invalid_target())?;
        let kube = kube::Client::try_from(kube::Config::incluster().map_err(|_| unavailable())?)
            .map_err(|_| unavailable())?;
        let raw: Value = tokio::time::timeout(Duration::from_secs(10), kube.request(request))
            .await.map_err(|_| unavailable())?
            .map_err(|error| match error {
                kube::Error::Api(e) if matches!(e.code, 401 | 403) => AppError::Forbidden,
                kube::Error::Api(e) if matches!(e.code, 404 | 409 | 422) => conflict(),
                _ => unavailable(),
            })?;
        let updated = target.validate_resource(raw)?;
        if updated.uid() != current.uid() || updated.version() == current.version() || updated.0["spec"] != *spec {
            return Err(conflict());
        }
        Ok(updated)
    }

    #[cfg(test)]
    #[test]
    fn published_revision_patch_preserves_metadata_and_public_route() {
        let current = Application(json!({"metadata":{"uid":"old-app","resourceVersion":"7","finalizers":["helm"]}}));
        let desired = json!({"image":{"repository":"atlas/app","tag":"next"},"ingress":{"enabled":true}});
        let patch = image_patch(&current, &desired);
        assert_eq!(patch[0], json!({"op":"test","path":"/metadata/uid","value":"old-app"}));
        assert_eq!(patch[1], json!({"op":"test","path":"/metadata/resourceVersion","value":"7"}));
        assert_eq!(patch[2]["path"], "/spec/image/repository");
        assert_eq!(patch[3]["path"], "/spec/image/tag");
        assert_eq!(patch.as_array().unwrap().len(), 4);
    }

    impl KuberoClient {
        pub async fn pipeline_exists(&self, name: &str) -> AppResult<bool> {
            if !label(name) {
                return Err(invalid_target());
            }
            Ok(self.pipelines().await?.items.iter().any(|p| p.name == name))
        }

        pub async fn create_pipeline(&self, target: &PipelineTarget<'_>) -> AppResult<()> {
            let desired = Self::pipeline_spec(target)?;
            let _writer = self.0.writer.lock().await;
            if self.pipeline_exists(target.name).await? {
                return Err(conflict());
            }
            self.request(Method::POST, "/api/pipelines/new", Some(&desired))
                .await?;
            self.confirm_pipeline(target).await
        }

        fn pipeline_spec(target: &PipelineTarget<'_>) -> AppResult<Value> {
            if !label(target.name)
                || !hostname(target.domain)
                || !identifier(target.team)
                || target.phases.is_empty()
            {
                return Err(invalid_target());
            }
            let mut names = std::collections::HashSet::new();
            let mut phases = Vec::new();
            for phase in target.phases {
                if !label(phase.name)
                    || phase.name.len() + 1 + target.name.len() > 63
                    || !context_name(phase.context)
                    || !names.insert(phase.name)
                {
                    return Err(invalid_target());
                }
                phases.push(json!({"name":phase.name,"context":phase.context,"domain":target.domain,"enabled":true,"defaultEnvvars":[]}));
            }
            let desired = json!({"pipelineName":target.name,"domain":target.domain,"phases":phases,
                "deploymentstrategy":"docker","buildstrategy":"plain","reviewapps":false,"dockerimage":"",
                "access":{"teams":[target.team]},"git":{"keys":{},"webhook":{}},"registry":{},
                "buildpack":{"fetch":{},"build":{},"run":{}}});
            Ok(desired)
        }

        pub async fn confirm_pipeline(&self, target: &PipelineTarget<'_>) -> AppResult<()> {
            let mut desired = Self::pipeline_spec(target)?;
            desired.as_object_mut().unwrap().remove("pipelineName");
            desired["name"] = json!(target.name);
            let observed: Value = self
                .inventory(&format!("/api/pipelines/{}", target.name))
                .await
                .map_err(readback_error)?;
            if !contains(&observed, &desired) {
                return Err(conflict());
            }
            Ok(())
        }

        async fn read_application(&self, target: &AppTarget<'_>) -> AppResult<Application> {
            let path = target.path()?;
            target.validate_resource(self.inventory(&path).await?)
        }

        pub async fn application(
            &self,
            target: &AppTarget<'_>,
            uid: &str,
        ) -> AppResult<Application> {
            if !identifier(uid) {
                return Err(invalid_target());
            }
            let app = self.read_application(target).await?;
            if app.uid() != uid {
                return Err(conflict());
            }
            Ok(app)
        }

        pub async fn scoped_app_exists(
            &self,
            target: &AppTarget<'_>,
            scope: &ProvisioningScope<'_>,
        ) -> AppResult<bool> {
            target.path()?;
            if !identifier(scope.team) || !context_name(scope.context) {
                return Err(invalid_target());
            }
            // GET of a missing app in 3.1.1 can return an empty 200, also on
            // backend failure. Require an explicit app list in an enabled phase.
            let pipeline: Value = self
                .inventory(&format!("/api/pipelines/{}/apps", target.pipeline))
                .await?;
            if pipeline["name"] != target.pipeline {
                return Err(invalid_response());
            }
            let teams = pipeline["access"]["teams"]
                .as_array()
                .ok_or(AppError::Forbidden)?;
            if !teams.iter().any(|team| team == scope.team) {
                return Err(AppError::Forbidden);
            }
            let phases = pipeline["phases"].as_array().ok_or_else(invalid_response)?;
            let mut matched = phases.iter().filter(|p| p["name"] == target.phase);
            let phase = matched.next().ok_or(AppError::NotFound)?;
            if matched.next().is_some() {
                return Err(invalid_response());
            }
            if phase["enabled"] != true || phase["context"] != scope.context {
                return Err(AppError::Forbidden);
            }
            for app in phase["apps"].as_array().ok_or_else(invalid_response)? {
                let name = app["name"].as_str().ok_or_else(invalid_response)?;
                if name == target.name {
                    return Ok(true);
                }
            }
            Ok(false)
        }

        pub async fn create_image_application<'a>(
            &self,
            target: &AppTarget<'_>,
            scope: &ProvisioningScope<'_>,
            image: impl Into<Image<'a>>,
            port: u16,
        ) -> AppResult<Application> {
            self.create_application(target, scope, image, port, None)
                .await
        }

        pub async fn create_application<'a>(
            &self,
            target: &AppTarget<'_>,
            scope: &ProvisioningScope<'_>,
            image: impl Into<Image<'a>>,
            port: u16,
            web: Option<&Exposure>,
        ) -> AppResult<Application> {
            let image = image.into();
            let private_pull = match &image {
                Image::PrivatePilotDigest { use_pull_secret, .. } => Some(*use_pull_secret),
                _ => None,
            };
            let private = private_pull.is_some();
            let pilot = private || matches!(image, Image::PilotDigest(_));
            if crate::private_cd_pilot::is_target(target) != private || (private && web.is_some()) {
                return Err(invalid_target());
            }
            let (repository, tag) = image.fields(target)?;
            if let Some(web) = web {
                web.check_target(target)?;
            }
            if port == 0 {
                return Err(invalid_target());
            }
            let _writer = self.0.writer.lock().await;
            if self.scoped_app_exists(target, scope).await? {
                return Err(conflict());
            }
            let mut spec = json!({"pipeline":target.pipeline,"phase":target.phase,"name":target.name,
                "deploymentstrategy":"docker","buildstrategy":"plain","autodeploy":false,
                "image":{"repository":repository,"tag":tag,"containerPort":port},
                "web":{"replicaCount":1},"worker":{"replicaCount":0},"ingress":{"enabled":false}});
            if pilot {
                spec["serviceAccount"] =
                    json!({"create":false,"name":"atlas-cd-pilot-app","annotations":{}});
            }
            if let Some(use_pull_secret) = private_pull {
                spec["image"]["pullPolicy"] = json!("Always");
                if use_pull_secret {
                    spec["imagePullSecrets"] = json!([{"name":crate::private_cd_pilot::PULL_SECRET}]);
                }
                spec["serviceAccount"]["name"] = json!(crate::private_cd_pilot::SERVICE_ACCOUNT);
                spec["nodeSelector"] = json!({"kubernetes.io/hostname":"k3s-hyas"});
            }
            if let Some(web) = web {
                web.apply(&mut spec)?;
            }
            self.request(
                Method::POST,
                &format!("/api/apps/{}/{}/new", target.pipeline, target.phase),
                Some(&spec),
            )
            .await?;
            let mut observed = self.read_application(target).await;
            // v3.1.1 may return an empty GET until the operator has set app.status.
            // Only poll reads after this POST. A foreign UID/spec is never accepted.
            if pilot || matches!(image, Image::Published { .. }) {
                for _ in 0..12 {
                    if !matches!(
                        observed,
                        Err(AppError::NotFound | AppError::ServiceUnavailable(_))
                    ) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    observed = self.read_application(target).await;
                }
            }
            let created = observed.map_err(readback_error)?;
            if !contains(&created.0["spec"], &spec) {
                return Err(conflict());
            }
            Ok(created)
        }

        pub async fn update_image<'a>(
            &self,
            target: &AppTarget<'_>,
            uid: &str,
            version: &str,
            image: impl Into<Image<'a>>,
        ) -> AppResult<Application> {
            self.update_application(target, uid, version, image, None)
                .await
        }

        pub async fn update_application<'a>(
            &self,
            target: &AppTarget<'_>,
            uid: &str,
            version: &str,
            image: impl Into<Image<'a>>,
            web: Option<&Exposure>,
        ) -> AppResult<Application> {
            let path = target.path()?;
            let image = image.into();
            if matches!(image, Image::PrivatePilotDigest { .. }) || crate::private_cd_pilot::is_target(target) {
                return Err(invalid_target());
            }
            if let Some(web) = web {
                web.check_target(target)?;
            }
            let (repository, tag) = image.fields(target)?;
            if !identifier(version) {
                return Err(invalid_target());
            }
            let _writer = self.0.writer.lock().await;
            let current = self.application(target, uid).await?;
            let mut spec = current.0["spec"].clone();
            spec["image"]["repository"] = json!(repository);
            spec["image"]["tag"] = json!(tag);
            if let Some(web) = web {
                web.apply(&mut spec)?;
            }
            if current.0["spec"] == spec {
                return Ok(current);
            }
            if current.version() != version {
                return Err(conflict());
            }
            // Kubero reconstructs the CR on PUT with only name/resourceVersion
            // and manager=kubero. Refuse to discard user-managed metadata.
            let meta = &current.0["metadata"];
            if matches!(image, Image::PilotDigest(_))
                && crate::cd::pilot::is_pilot_target(target)
                && meta["finalizers"] == json!([pilot_replace::HELM_FINALIZER])
                && meta["labels"] == json!({"manager":"kubero"})
                && web.is_some_and(|w| w.matches(&current.0["spec"]))
                && current.0["spec"]["serviceAccount"]["name"] == "atlas-cd-pilot-app"
                && current.0["spec"]["serviceAccount"]["create"] == false
                && (meta["annotations"].is_null() || meta["annotations"] == json!({}))
                && (meta["ownerReferences"].is_null() || meta["ownerReferences"] == json!([]))
            {
                let raw = self.replace_pilot_image(&current.0, &spec["image"]).await?;
                return target.validate_resource(raw);
            }
            let preserve_metadata = meta["labels"] != json!({"manager":"kubero"})
                || ["annotations", "finalizers", "ownerReferences"].iter().any(|key| {
                    meta.get(*key).is_some_and(|v| {
                        !(v.is_null() || v.as_object().is_some_and(|o| o.is_empty())
                            || v.as_array().is_some_and(|a| a.is_empty()))
                    })
                });
            if preserve_metadata && matches!(image, Image::Published { .. }) {
                let Some(web) = web.filter(|web| web.matches(&current.0["spec"])) else {
                    return Err(conflict());
                };
                web.check_target(target)?;
                // Kubero's PUT reconstructs the CR and would discard Helm's finalizer.
                // A bound application update only touches the two image fields.
                return patch_published_image(target, &current, &spec).await;
            }
            if preserve_metadata {
                return Err(conflict());
            }
            self.request(Method::PUT, &format!("{path}/{version}"), Some(&spec))
                .await?;
            let updated = self
                .application(target, uid)
                .await
                .map_err(readback_error)?;
            if updated.0["spec"] != spec || updated.version() == version {
                return Err(conflict());
            }
            Ok(updated)
        }

        pub async fn pods(&self, target: &AppTarget<'_>, uid: &str) -> AppResult<Vec<Pod>> {
            let path = target.path()?;
            self.application(target, uid).await?;
            let pods: Vec<Pod> = self.inventory(&format!("{path}/pods")).await?;
            let ns = format!("{}-{}", target.pipeline, target.phase);
            let prefix = format!("{}-kuberoapp-", target.name);
            if pods.iter().any(|p| {
                p.namespace != ns
                    || p.pipeline != target.pipeline
                    || p.phase != target.phase
                    || !p.name.strip_prefix(&prefix).is_some_and(|suffix| {
                        // The upstream filter is only startsWith(app + "-kuberoapp").
                        // Exclude prefix collisions with another application's pods.
                        let mut parts = suffix.split('-');
                        matches!((parts.next(), parts.next(), parts.next(), parts.next()),
                            (Some("web" | "worker"), Some(hash), Some(pod), None) if label(hash) && label(pod))
                    })
            }) {
                return Err(invalid_response());
            }
            Ok(pods)
        }
    }
}
