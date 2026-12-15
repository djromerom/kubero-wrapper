//! Woodpecker v3.18 and OCI Distribution clients. No Kubernetes or publishing credentials.
use std::{env, time::Duration};
use reqwest::{Client, Response, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

#[derive(Clone)]
pub struct CiConfig {
    pub enabled: bool,
    pub central_ready: bool,
    pub mode: String,
    pub woodpecker_url: String,
    pub woodpecker_token: String,
    pub expected_author: String,
    pub registry_url: String,
    pub registry_namespace: String,
    pub registry_user: String,
    pub registry_password: String,
    pub registry_token: String,
    pub registry_ca_file: String,
    pub authorization_token: String,
    pub publication_token: String,
    pub test_repository: String,
    /// Endpoint of the Woodpecker configuration extension. When set in central mode, Atlas
    /// activates registered repositories in Woodpecker and binds them to this extension.
    pub config_extension_url: String,
    /// `owner/name` of the single Woodpecker repository that builds every project. When set,
    /// student repositories are never activated: the pipeline downloads their source with a
    /// short-lived, read-only GitHub App installation token.
    pub builder_repository: String,
    pub builder_branch: String,
    pub allow_http_loopback: bool,
    pub timeout_seconds: u64,
    pub poll_seconds: u64,
    pub run_timeout_seconds: i64,
}

impl CiConfig {
    pub fn image_repository(&self, project: uuid::Uuid) -> String {
        format!("{}/{project}", self.registry_namespace)
    }
    pub fn image_reference(&self, repository: &str, digest: &str) -> String {
        format!("{}/{repository}@{digest}", self.registry_url.trim_start_matches("https://").trim_start_matches("http://"))
    }
    pub fn from_env() -> anyhow::Result<Self> {
        let value = |name: &str| env::var(name).unwrap_or_default();
        Ok(Self {
            enabled: value("ATLAS_CI_ENABLED") == "true",
            central_ready: value("ATLAS_CI_CENTRAL_READY") == "true",
            mode: env::var("ATLAS_CI_MODE").unwrap_or_else(|_| "central".into()),
            woodpecker_url: value("WOODPECKER_URL").trim_end_matches('/').into(),
            woodpecker_token: crate::config::secret("WOODPECKER_TOKEN")?,
            expected_author: value("WOODPECKER_EXPECTED_AUTHOR"),
            registry_url: value("ATLAS_REGISTRY_URL").trim_end_matches('/').into(),
            registry_namespace: env::var("ATLAS_REGISTRY_NAMESPACE").unwrap_or_else(|_| "atlas".into()),
            registry_user: value("ATLAS_REGISTRY_USERNAME"),
            registry_password: crate::config::secret("ATLAS_REGISTRY_PASSWORD")?,
            registry_token: crate::config::secret("ATLAS_REGISTRY_TOKEN")?,
            registry_ca_file: value("ATLAS_REGISTRY_CA_FILE"),
            authorization_token: crate::config::secret("ATLAS_CI_AUTHORIZATION_TOKEN")?,
            publication_token: crate::config::secret("ATLAS_CI_PUBLICATION_TOKEN")?,
            test_repository: value("ATLAS_CI_TEST_REPOSITORY"),
            config_extension_url: value("ATLAS_CI_CONFIG_EXTENSION_URL"),
            builder_repository: value("ATLAS_CI_BUILDER_REPOSITORY"),
            builder_branch: env::var("ATLAS_CI_BUILDER_BRANCH").unwrap_or_else(|_| "main".into()),
            allow_http_loopback: value("ATLAS_CI_ALLOW_HTTP_LOOPBACK") == "true",
            timeout_seconds: value("ATLAS_CI_HTTP_TIMEOUT_SECONDS").parse().unwrap_or(15).clamp(1, 60),
            poll_seconds: value("ATLAS_CI_POLL_SECONDS").parse().unwrap_or(5).clamp(1, 300),
            run_timeout_seconds: value("ATLAS_CI_RUN_TIMEOUT_SECONDS").parse().unwrap_or(3600).clamp(60, 86400),
        })
    }

    pub fn blocked_reason(&self, repo_url: &str) -> Option<&'static str> {
        if !self.enabled { return Some("CI pendiente de conexión con la infraestructura."); }
        if self.mode == "central" && !self.central_ready {
            return Some("La configuración central de CI todavía no está habilitada.");
        }
        if self.mode == "repository-test" && repo_url != self.test_repository {
            return Some("El modo de prueba sólo admite el repositorio piloto configurado.");
        }
        None
    }

    /// Central mode with a configured extension: Atlas enrolls repositories by itself.
    pub fn auto_enroll(&self) -> bool { self.mode == "central" && !self.config_extension_url.is_empty() }
}

/// The extension lives inside the cluster, so plain HTTP to a service name is accepted.
/// Credentials, query strings and fragments are never allowed.
pub fn extension_endpoint(value: &str) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|_| "ATLAS_CI_CONFIG_EXTENSION_URL no válida".to_string())?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty)
        || !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        return Err("ATLAS_CI_CONFIG_EXTENSION_URL debe ser http(s) sin credenciales, consulta ni fragmento".into());
    }
    Ok(url)
}

pub fn secure_base(value: &str, loopback: bool) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|_| "URL de integración no válida".to_string())?;
    let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if (url.scheme() != "https" && !(loopback && local && url.scheme() == "http"))
        || !url.username().is_empty() || url.password().is_some() || url.query().is_some()
        || url.fragment().is_some() || !matches!(url.path(), "" | "/") {
        return Err("Se requiere un origen HTTPS sin credenciales ni ruta".into());
    }
    Ok(url)
}

#[derive(Debug, Clone, Copy)]
pub enum RemoteError { Unavailable, Rejected, Invalid, Missing }
impl RemoteError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Unavailable => "No se pudo consultar el servicio de CI o Registry. Se volverá a comprobar.",
            Self::Rejected => "El servicio rechazó la operación. Revisa permisos y configuración de infraestructura.",
            Self::Invalid => "La respuesta del servicio no cumple el contrato de CI.",
            Self::Missing => "El repositorio o la imagen todavía no está disponible en el servicio.",
        }
    }
}
type ResultRemote<T> = Result<T, RemoteError>;
fn transport(_: reqwest::Error) -> RemoteError { RemoteError::Unavailable }
async fn checked(response: Result<Response, reqwest::Error>) -> ResultRemote<Response> {
    let r = response.map_err(transport)?;
    match r.status().as_u16() {
        200..=299 => Ok(r), 404 => Err(RemoteError::Missing),
        408 | 429 | 500..=599 => Err(RemoteError::Unavailable),
        _ => Err(RemoteError::Rejected),
    }
}
async fn limited_bytes(mut response: Response) -> ResultRemote<Vec<u8>> {
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport)? {
        if data.len() + chunk.len() > 4 * 1024 * 1024 { return Err(RemoteError::Invalid); }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}
async fn decode<T: serde::de::DeserializeOwned>(response: Result<Response, reqwest::Error>) -> ResultRemote<T> {
    serde_json::from_slice(&limited_bytes(checked(response).await?).await?).map_err(|_| RemoteError::Invalid)
}

#[derive(Debug, Deserialize)]
pub struct Repository {
    // Woodpecker omits `id` (and may omit `forge_url`) for forge repositories never activated.
    #[serde(default)]
    pub id: i64,
    pub full_name: String,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub forge_url: String,
    #[serde(default)]
    pub forge_remote_id: String,
    #[serde(default)]
    pub config_extension_endpoint: String,
    #[serde(default)]
    pub config_extension_exclusive: bool,
    #[serde(default)]
    pub config_extension_netrc: bool,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Pipeline {
    pub id: i64,
    pub number: i64,
    // v3.18 deliberately omits repo_id in pipeline JSON. Scope comes from the requested URL.
    #[serde(skip)]
    pub repo_id: i64,
    pub author: String,
    pub commit: String,
    pub branch: String,
    pub event: String,
    pub status: String,
    #[serde(default)]
    pub message: String,
}

#[derive(Clone)]
pub struct CiClients { config: CiConfig, woodpecker: Client, registry: RegistryReader }

#[derive(Clone)]
pub struct RegistryReader { http: Client, base: String, token: String, user: String, password: String }

#[derive(Debug, PartialEq)]
pub struct ImageDigests {
    pub root: String,
    pub manifest: String,
    pub config: String,
    pub exposed_tcp_port: Option<u16>,
}

fn exposed_tcp_port(image_config: &Value) -> Option<u16> {
    let mut ports = image_config["config"]["ExposedPorts"].as_object()?.keys()
        .filter_map(|entry| entry.strip_suffix("/tcp")?.parse::<u16>().ok())
        .filter(|port| *port != 0);
    let port = ports.next()?;
    ports.next().is_none().then_some(port)
}

impl RegistryReader {
    pub fn new(c: &CiConfig) -> anyhow::Result<Self> {
        secure_base(&c.registry_url,c.allow_http_loopback).map_err(anyhow::Error::msg)?;
        anyhow::ensure!(c.registry_token.is_empty() || c.registry_user.is_empty(), "Elige Basic o Bearer para Registry");
        anyhow::ensure!(c.registry_user.is_empty() == c.registry_password.is_empty(), "Registry Basic requiere usuario y contraseña");
        let mut http=Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5)).timeout(Duration::from_secs(c.timeout_seconds));
        if !c.registry_ca_file.is_empty() {
            http=http.add_root_certificate(reqwest::Certificate::from_pem(&std::fs::read(&c.registry_ca_file)?)?);
        }
        Ok(Self {http:http.build()?,base:c.registry_url.clone(),token:c.registry_token.clone(),
            user:c.registry_user.clone(),password:c.registry_password.clone()})
    }
}
impl CiClients {
    pub fn new(config: CiConfig) -> anyhow::Result<Self> {
        for url in [&config.woodpecker_url, &config.registry_url] {
            secure_base(url, config.allow_http_loopback).map_err(anyhow::Error::msg)?;
        }
        anyhow::ensure!(!config.woodpecker_token.is_empty(), "Falta WOODPECKER_TOKEN");
        anyhow::ensure!(!config.expected_author.is_empty(), "Falta WOODPECKER_EXPECTED_AUTHOR (cuenta técnica)");
        anyhow::ensure!(matches!(config.mode.as_str(), "central" | "repository-test"), "ATLAS_CI_MODE no válido");
        anyhow::ensure!(config.mode != "central" || config.authorization_token.len() >= 32,
            "ATLAS_CI_AUTHORIZATION_TOKEN debe contener al menos 32 caracteres");
        anyhow::ensure!(config.mode != "central" || (config.publication_token.len() >= 32 && config.publication_token != config.authorization_token),
            "ATLAS_CI_PUBLICATION_TOKEN debe tener al menos 32 caracteres y ser distinto del token de configuración");
        if !config.builder_repository.is_empty() {
            anyhow::ensure!(valid_github_name(&config.builder_repository),
                "ATLAS_CI_BUILDER_REPOSITORY debe ser owner/nombre");
            anyhow::ensure!(!config.builder_branch.is_empty() && !config.builder_branch.contains(".."),
                "ATLAS_CI_BUILDER_BRANCH no válida");
        }
        if !config.config_extension_url.is_empty() {
            extension_endpoint(&config.config_extension_url).map_err(anyhow::Error::msg)?;
        }
        anyhow::ensure!(valid_repository(&config.registry_namespace), "ATLAS_REGISTRY_NAMESPACE no válido");
        let builder = || Client::builder().redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5)).timeout(Duration::from_secs(config.timeout_seconds));
        let woodpecker = builder().build()?;
        let registry=RegistryReader::new(&config)?;
        Ok(Self { config, woodpecker, registry })
    }

    pub async fn repository(&self, full_name: &str) -> ResultRemote<Repository> {
        if !valid_github_name(full_name) { return Err(RemoteError::Invalid); }
        let auto = self.config.auto_enroll();
        let mut repo = match self.lookup(full_name).await {
            Ok(repo) if repo.active => repo,
            Ok(_) | Err(RemoteError::Missing) if auto => {
                self.enroll(full_name).await?;
                self.lookup(full_name).await?
            }
            Ok(_) => return Err(RemoteError::Rejected),
            Err(e) => return Err(e),
        };
        if auto && !self.extension_bound(&repo) {
            repo = self.bind_extension(repo.id).await?;
            if !self.extension_bound(&repo) { return Err(RemoteError::Rejected); }
        }
        if repo.id <= 0 || !repo.active || !repo.full_name.eq_ignore_ascii_case(full_name)
            || !repo.forge_url.eq_ignore_ascii_case(&format!("https://github.com/{full_name}")) {
            return Err(RemoteError::Rejected);
        }
        Ok(repo)
    }

    async fn lookup(&self, full_name: &str) -> ResultRemote<Repository> {
        decode(self.woodpecker.get(format!("{}/api/repos/lookup/{full_name}", self.config.woodpecker_url))
            .bearer_auth(&self.config.woodpecker_token).send().await).await
    }

    /// Activate a repository the technical account administers. Woodpecker itself requires
    /// admin permission on the forge, so Atlas cannot enroll repositories beyond that account.
    async fn enroll(&self, full_name: &str) -> ResultRemote<()> {
        let candidates: Vec<Repository> = decode(self.woodpecker.get(format!("{}/api/user/repos", self.config.woodpecker_url))
            .query(&[("all", "true")]).bearer_auth(&self.config.woodpecker_token).send().await).await?;
        let remote = candidates.into_iter()
            .find(|r| r.full_name.eq_ignore_ascii_case(full_name) && !r.forge_remote_id.is_empty())
            .ok_or(RemoteError::Missing)?.forge_remote_id;
        let response = self.woodpecker.post(format!("{}/api/repos", self.config.woodpecker_url))
            .query(&[("forge_remote_id", remote.as_str())]).bearer_auth(&self.config.woodpecker_token)
            .send().await.map_err(transport)?;
        // 409: another worker activated it first.
        if response.status() == reqwest::StatusCode::CONFLICT { return Ok(()); }
        checked(Ok(response)).await.map(|_| ())
    }

    fn extension_bound(&self, repo: &Repository) -> bool {
        repo.config_extension_endpoint == self.config.config_extension_url
            && repo.config_extension_exclusive && !repo.config_extension_netrc
    }

    /// Bind the repository to the central extension, exclusively and without forge credentials,
    /// so the repository's own pipeline files are never used.
    async fn bind_extension(&self, id: i64) -> ResultRemote<Repository> {
        decode(self.woodpecker.patch(format!("{}/api/repos/{id}", self.config.woodpecker_url))
            .bearer_auth(&self.config.woodpecker_token)
            .json(&json!({"config_extension_endpoint": self.config.config_extension_url,
                "config_extension_exclusive": true, "config_extension_netrc": false}))
            .send().await).await
    }

    pub async fn trigger(&self, repo: i64, branch: &str, id: uuid::Uuid, sha: &str, image_repository: &str) -> ResultRemote<Pipeline> {
        let image = format!("{}/{image_repository}:{id}", self.config.registry_url.trim_start_matches("https://").trim_start_matches("http://"));
        let mut pipeline: Pipeline = decode(self.woodpecker.post(format!("{}/api/repos/{repo}/pipelines", self.config.woodpecker_url))
            .bearer_auth(&self.config.woodpecker_token)
            .json(&json!({"branch":branch, "message":format!("atlas:{id}"),
                "variables":{"ATLAS_RUN_ID":id.to_string(),"ATLAS_COMMIT_SHA":sha,
                    "ATLAS_IMAGE":image,"ATLAS_PLATFORM":"linux/arm64"}}))
            .send().await).await?;
        pipeline.repo_id = repo;
        Ok(pipeline)
    }

    pub async fn pipeline(&self, repo: i64, number: i64) -> ResultRemote<Pipeline> {
        let mut pipeline: Pipeline = decode(self.woodpecker.get(format!("{}/api/repos/{repo}/pipelines/{number}", self.config.woodpecker_url))
            .bearer_auth(&self.config.woodpecker_token).send().await).await?;
        pipeline.repo_id = repo;
        Ok(pipeline)
    }

    /// Reconcile an uncertain POST. Never repeat POST automatically: v3.18 has no idempotency key.
    pub async fn find_pipeline(&self, repo: i64, branch: &str, id: uuid::Uuid) -> ResultRemote<Option<Pipeline>> {
        let message = format!("MANUAL: atlas:{id} @ {branch}");
        let mut found = None;
        for page in 1..=20 {
            let rows: Vec<Pipeline> = decode(self.woodpecker.get(format!("{}/api/repos/{repo}/pipelines", self.config.woodpecker_url))
                .bearer_auth(&self.config.woodpecker_token)
                .query(&[("page",page.to_string()),("perPage","50".into()),("branch",branch.into()),("event","manual".into())])
                .send().await).await?;
            let last = rows.len() < 50;
            for mut row in rows {
                if row.message == message && row.author == self.config.expected_author {
                    row.repo_id = repo;
                    if found.is_some() { return Err(RemoteError::Invalid); }
                    found = Some(row);
                }
            }
            if last { return Ok(found); }
        }
        // An incomplete search must never be used as proof that no pipeline was created.
        Err(RemoteError::Unavailable)
    }

    pub fn image_repository(&self, project_id: uuid::Uuid) -> String {
        self.config.image_repository(project_id)
    }
    pub fn image_reference(&self, repository: &str, digest: &str) -> String {
        self.config.image_reference(repository, digest)
    }
    pub async fn verify_image(&self, repo: &str, tag: &str) -> ResultRemote<String> {
        if uuid::Uuid::parse_str(tag).is_err() {return Err(RemoteError::Invalid);}
        Ok(self.registry.resolve(repo,tag).await?.root)
    }
}
impl RegistryReader {
    async fn registry_get(&self, path: &str) -> ResultRemote<Response> {
        let mut request = self.http.get(format!("{}/v2/{path}", self.base))
            .header("Accept", "application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.docker.distribution.manifest.v2+json");
        if !self.token.is_empty() { request = request.bearer_auth(&self.token); }
        else if !self.user.is_empty() { request = request.basic_auth(&self.user, Some(&self.password)); }
        checked(request.send().await).await
    }
    async fn manifest(&self, repo: &str, reference: &str) -> ResultRemote<(String, Value)> {
        let response = self.registry_get(&format!("{repo}/manifests/{reference}")).await?;
        let header = response.headers().get("docker-content-digest").and_then(|h| h.to_str().ok()).ok_or(RemoteError::Invalid)?.to_owned();
        let bytes = limited_bytes(response).await?;
        let digest = digest(&bytes);
        if header != digest || (reference.starts_with("sha256:") && reference != digest) { return Err(RemoteError::Invalid); }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| RemoteError::Invalid)?;
        if value["schemaVersion"] != 2 { return Err(RemoteError::Invalid); }
        Ok((digest, value))
    }

    /// Verify content, not just the tag's existence. Follow an ARM64 index entry and its image config.
    pub async fn resolve(&self, repo: &str, reference: &str) -> ResultRemote<ImageDigests> {
        let pinned=valid_digest(reference);
        if !valid_repository(repo) || !(pinned || uuid::Uuid::parse_str(reference).is_ok()) { return Err(RemoteError::Invalid); }
        let (root_digest, mut manifest) = self.manifest(repo, reference).await?;
        let mut manifest_digest=root_digest.clone();
        if let Some(entries) = manifest["manifests"].as_array() {
            if pinned && manifest.get("mediaType").is_some() && !matches!(manifest["mediaType"].as_str(),Some("application/vnd.oci.image.index.v1+json"|"application/vnd.docker.distribution.manifest.list.v2+json")) {return Err(RemoteError::Invalid);}
            let mut arm=entries.iter().filter(|e| e["platform"]["os"] == "linux" && e["platform"]["architecture"] == "arm64");
            let child = arm.next()
                .and_then(|e| e["digest"].as_str()).filter(|d| valid_digest(d)).ok_or(RemoteError::Invalid)?.to_owned();
            if pinned && arm.next().is_some() {return Err(RemoteError::Invalid);}
            (manifest_digest,manifest)=self.manifest(repo,&child).await?;
        }
        if pinned && (!manifest["layers"].is_array() || manifest.get("manifests").is_some()
            || manifest.get("mediaType").is_some() && !matches!(manifest["mediaType"].as_str(),Some("application/vnd.oci.image.manifest.v1+json"|"application/vnd.docker.distribution.manifest.v2+json"))
            || !matches!(manifest["config"]["mediaType"].as_str(),Some("application/vnd.oci.image.config.v1+json"|"application/vnd.docker.container.image.v1+json"))) {return Err(RemoteError::Invalid);}
        let config = manifest["config"]["digest"].as_str().filter(|d| valid_digest(d)).ok_or(RemoteError::Invalid)?;
        let bytes = limited_bytes(self.registry_get(&format!("{repo}/blobs/{config}")).await?).await?;
        if digest(&bytes) != config { return Err(RemoteError::Invalid); }
        let contents: Value = serde_json::from_slice(&bytes).map_err(|_| RemoteError::Invalid)?;
        if contents["os"] != "linux" || contents["architecture"] != "arm64" { return Err(RemoteError::Invalid); }
        Ok(ImageDigests {
            root: root_digest,
            manifest: manifest_digest,
            config: config.into(),
            exposed_tcp_port: exposed_tcp_port(&contents),
        })
    }
}
pub fn digest(bytes: &[u8]) -> String { format!("sha256:{:x}", Sha256::digest(bytes)) }
pub fn valid_digest(s: &str) -> bool { s.strip_prefix("sha256:").is_some_and(|v| v.len() == 64 && v.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())) }
pub fn valid_github_name(s: &str) -> bool { s.split('/').count() == 2 && s.split('/').all(|p| !p.is_empty() && p != "." && p != ".." && p.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))) }
fn valid_repository(s: &str) -> bool { !s.is_empty() && s.split('/').all(|p| !p.is_empty() && p != "." && p != ".." && p.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"-_.".contains(&c))) }

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::get, Router};
    fn config(base: &str) -> CiConfig {
        CiConfig { enabled:true, central_ready:true, mode:"central".into(), woodpecker_url:base.into(),
            woodpecker_token:"test-token".into(), expected_author:"atlas-service".into(), registry_url:base.into(), registry_namespace:"atlas".into(),
            registry_user:String::new(), registry_password:String::new(), registry_token:String::new(),
            registry_ca_file:String::new(), authorization_token:"a".repeat(32), publication_token:"b".repeat(32), test_repository:String::new(),
            config_extension_url:String::new(), builder_repository:String::new(), builder_branch:"main".into(), allow_http_loopback:true, timeout_seconds:1, poll_seconds:1, run_timeout_seconds:60 }
    }
    #[test]
    fn detects_a_single_exposed_tcp_port() {
        assert_eq!(exposed_tcp_port(&json!({"config":{"ExposedPorts":{"80/tcp":{},"53/udp":{}}}})), Some(80));
        assert_eq!(exposed_tcp_port(&json!({"config":{"ExposedPorts":{"80/tcp":{},"8080/tcp":{}}}})), None);
        assert_eq!(exposed_tcp_port(&json!({"config":{"ExposedPorts":{"0/tcp":{},"53/udp":{}}}})), None);
        assert_eq!(exposed_tcp_port(&json!({})), None);
    }

    #[test]
    fn integration_configuration_fails_closed() {
        for url in ["http://10.10.10.10:5000","https://user:pass@example.test","https://example.test/path","https://example.test?token=x"] {
            assert!(secure_base(url,true).is_err());
        }
        assert!(secure_base("http://127.0.0.1:5000",false).is_err());
        assert!(secure_base("http://127.0.0.1:5000",true).is_ok());
        assert!(secure_base("https://10.10.10.10:5000",false).is_ok());
        let mut cfg=config("https://example.test");
        cfg.central_ready=false;
        assert!(cfg.blocked_reason("https://github.com/team/app").is_some());
        cfg.mode="repository-test".into(); cfg.test_repository="https://github.com/team/pilot".into();
        assert!(cfg.blocked_reason("https://github.com/team/app").is_some());
        assert!(cfg.blocked_reason("https://github.com/team/pilot").is_none());
        assert!(!valid_repository("../escape"));
        assert!(!valid_github_name("team/repo?token=x"));
    }
    #[tokio::test]
    async fn errors_and_redirects_do_not_expose_or_forward_tokens() {
        let app=Router::new().route("/api/repos/lookup/team/app", get(|| async {
            (axum::http::StatusCode::FOUND,[("location","http://127.0.0.1:1/steal")],"secret-response-body")
        }));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base=format!("http://{}",listener.local_addr().unwrap());
        let server=tokio::spawn(async move { axum::serve(listener,app).await.unwrap(); });
        let client=CiClients::new(config(&base)).unwrap();
        let error=client.repository("team/app").await.unwrap_err();
        assert!(matches!(error,RemoteError::Rejected));
        assert!(!error.message().contains("secret"));
        server.abort();
    }

    #[tokio::test]
    async fn registry_follows_verified_digests_through_multiarch_index() {
        use axum::{http::StatusCode,response::IntoResponse};
        let config_blob=json!({"os":"linux","architecture":"arm64"}).to_string();
        let config_id=digest(config_blob.as_bytes());
        let child=json!({"schemaVersion":2,"config":{"mediaType":"application/vnd.oci.image.config.v1+json","digest":config_id},"layers":[]}).to_string();
        let arm=digest(child.as_bytes());
        let entry=json!({"platform":{"os":"linux","architecture":"arm64"},"digest":arm});
        let amd=json!({"platform":{"os":"linux","architecture":"amd64"},"digest":format!("sha256:{}","f".repeat(64))});
        let index=json!({"schemaVersion":2,"manifests":[amd,entry]}).to_string();
        let ambiguous=json!({"schemaVersion":2,"manifests":[entry,entry]}).to_string();
        let root=digest(index.as_bytes());
        let ambiguous_id=digest(ambiguous.as_bytes());
        let resources=std::collections::HashMap::from([
            (format!("/v2/atlas/site/manifests/{root}"),index),
            (format!("/v2/atlas/site/manifests/{arm}"),child),
            (format!("/v2/atlas/site/manifests/{ambiguous_id}"),ambiguous),
            (format!("/v2/atlas/site/blobs/{config_id}"),config_blob)]);
        let router=Router::new().fallback(move |uri:axum::http::Uri| {
            let value=resources.get(uri.path()).cloned();
            async move { match value {
                Some(s)=>([("docker-content-digest",digest(s.as_bytes()))],s).into_response(),
                None=>StatusCode::NOT_FOUND.into_response(),
            }}
        });
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base=format!("http://{}",listener.local_addr().unwrap());
        let server=tokio::spawn(async move {axum::serve(listener,router).await.unwrap();});
        let reader=RegistryReader::new(&config(&base)).unwrap();
        assert_eq!(reader.resolve("atlas/site",&root).await.unwrap(),ImageDigests{root,manifest:arm,config:config_id,exposed_tcp_port:None});
        assert!(matches!(reader.resolve("atlas/site",&ambiguous_id).await,Err(RemoteError::Invalid)));
        server.abort();
    }

    #[tokio::test]
    async fn central_mode_enrolls_and_binds_repository_to_extension() {
        use axum::{extract::{Query, State}, routing::{patch, post}, Json};
        use std::{collections::HashMap, sync::{Arc, Mutex}};
        #[derive(Default)] struct Wp { active: bool, endpoint: String, exclusive: bool, netrc: bool, posts: u32 }
        type S = Arc<Mutex<Wp>>;
        fn repo(w: &Wp) -> Value { json!({"id": if w.active {7} else {0}, "full_name":"Team/App", "active": w.active,
            "forge_url":"https://github.com/Team/App", "forge_remote_id":"4242", "config_extension_endpoint": w.endpoint,
            "config_extension_exclusive": w.exclusive, "config_extension_netrc": w.netrc}) }
        let state: S = Arc::new(Mutex::new(Wp { netrc: true, ..Default::default() }));
        let app = Router::new()
            .route("/api/repos/lookup/team/app", get(|State(s): State<S>| async move {
                let w = s.lock().unwrap();
                if w.active { Json(repo(&w)).into_response() } else { axum::http::StatusCode::NOT_FOUND.into_response() }
            }))
            .route("/api/user/repos", get(|State(s): State<S>, Query(q): Query<HashMap<String,String>>| async move {
                assert_eq!(q.get("all").map(String::as_str), Some("true"));
                // Like Woodpecker 3.18, inactive forge repositories carry no `id`.
                let mut target = repo(&s.lock().unwrap());
                if target["id"] == 0 { target.as_object_mut().unwrap().remove("id"); }
                Json(json!([{"full_name":"other/x","active":false,"forge_url":"https://github.com/other/x","forge_remote_id":"1"}, target]))
            }))
            .route("/api/repos", post(|State(s): State<S>, Query(q): Query<HashMap<String,String>>| async move {
                assert_eq!(q.get("forge_remote_id").map(String::as_str), Some("4242"));
                let mut w = s.lock().unwrap(); w.active = true; w.posts += 1; Json(repo(&w))
            }))
            .route("/api/repos/7", patch(|State(s): State<S>, Json(body): Json<Value>| async move {
                let mut w = s.lock().unwrap();
                w.endpoint = body["config_extension_endpoint"].as_str().unwrap().into();
                w.exclusive = body["config_extension_exclusive"].as_bool().unwrap();
                w.netrc = body["config_extension_netrc"].as_bool().unwrap();
                Json(repo(&w))
            }))
            .with_state(state.clone());
        use axum::response::IntoResponse;
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base=format!("http://{}",listener.local_addr().unwrap());
        let server=tokio::spawn(async move { axum::serve(listener,app).await.unwrap(); });
        let mut cfg=config(&base); cfg.config_extension_url="http://ext.atlas-ci.svc.cluster.local/ciconfig".into();
        let client=CiClients::new(cfg).unwrap();
        let r=client.repository("team/app").await.unwrap();
        assert_eq!(r.id,7);
        { let w=state.lock().unwrap();
          assert!(w.active && w.exclusive && !w.netrc && w.endpoint=="http://ext.atlas-ci.svc.cluster.local/ciconfig" && w.posts==1); }
        client.repository("team/app").await.unwrap();
        assert_eq!(state.lock().unwrap().posts,1,"an active repository must not be enrolled again");
        // Without an extension URL nothing is enrolled: inactive repositories stay rejected.
        let mut manual=config(&base); manual.config_extension_url=String::new();
        state.lock().unwrap().active=false;
        assert!(CiClients::new(manual).unwrap().repository("team/app").await.is_err());
        assert_eq!(state.lock().unwrap().posts,1);
        server.abort();
    }

    #[test]
    fn extension_endpoint_rejects_credentials_and_queries() {
        assert!(extension_endpoint("http://ext.atlas-ci.svc.cluster.local/ciconfig").is_ok());
        for bad in ["ftp://x/ciconfig","http://u:p@x/ciconfig","http://x/ciconfig?t=1","http://x/ciconfig#f","nada"] {
            assert!(extension_endpoint(bad).is_err(), "{bad}");
        }
    }

    /// Requires openssl (available in the Rust builder); only opens local sockets.
    #[tokio::test]
    async fn registry_tls_requires_trusted_ca_and_matching_hostname() {
        use std::process::{Command, Stdio};
        struct TlsServer(std::process::Child);
        impl Drop for TlsServer { fn drop(&mut self) { let _=self.0.kill(); let _=self.0.wait(); } }
        let dir=std::env::temp_dir().join(format!("atlas-tls-{}",uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let cert=dir.join("cert.pem"); let key=dir.join("key.pem");
        assert!(Command::new("openssl").args(["req","-x509","-newkey","rsa:2048","-nodes","-days","1","-subj","/CN=localhost","-addext","subjectAltName=DNS:localhost"])
            .arg("-keyout").arg(&key).arg("-out").arg(&cert).stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap().success());
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port=listener.local_addr().unwrap().port(); drop(listener);
        let server=TlsServer(Command::new("openssl").args(["s_server","-accept",&format!("127.0.0.1:{port}"),"-www","-quiet"])
            .arg("-cert").arg(&cert).arg("-key").arg(&key).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
        for _ in 0..50 { if tokio::net::TcpStream::connect(("127.0.0.1",port)).await.is_ok() { break; } tokio::time::sleep(Duration::from_millis(20)).await; }
        let base=format!("https://localhost:{port}");
        let client=CiClients::new(config(&base)).unwrap();
        assert!(client.registry.http.get(&base).send().await.is_err(),"untrusted certificate accepted");
        let mut cfg=config(&base); cfg.registry_ca_file=cert.to_str().unwrap().into();
        let client=CiClients::new(cfg).unwrap();
        assert!(client.registry.http.get(&base).send().await.unwrap().status().is_success());
        assert!(client.registry.http.get(format!("https://127.0.0.1:{port}")).send().await.is_err(),"hostname mismatch accepted");
        drop(server);
        assert!(dir.starts_with(std::env::temp_dir()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
