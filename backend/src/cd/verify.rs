//! Read-only observation of resources rendered by kubero-operator v0.2.2.
use super::Binding;
use crate::{
    ci_clients::{ImageDigests, RegistryReader, RemoteError},
    config::Config,
    kubero_client::cd::Exposure,
};
use axum::http::Request;
use reqwest::{Client, Proxy, Url};
use serde_json::{json, Value};
use std::{collections::BTreeSet, error::Error, io, time::Duration};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    Available,
    Ready(&'static str),
    Pending(&'static str),
    Blocked(&'static str),
    Failed(&'static str),
}

pub enum Observer {
    Cluster {
        kube: kube::Client,
        registry: RegistryReader,
        http: Client,
    },
    #[cfg(test)]
    Simulated(Verdict, Option<RegistryReader>),
}

impl Observer {
    pub fn configured(c: &Config) -> anyhow::Result<Option<Self>> {
        if c.cd.pilot.is_none()
            && !(c.cd.enabled && c.cd.pinning_validated && c.cd.ingress_validated)
        {
            return Ok(None);
        }
        // In-cluster only: never fall back to a developer's kubeconfig/context.
        Ok(Some(Self::Cluster {
            kube: kube::Client::try_from(kube::Config::incluster()?)?,
            registry: RegistryReader::new(&c.ci)?,
            http: public_https_client(&c.cd.https_proxy)?,
        }))
    }

    /// Resolve the authorized root by content before choosing the image sent to Kubero.
    pub(super) async fn resolve_image(
        &self,
        repo: &str,
        root: &str,
    ) -> Result<ImageDigests, RemoteError> {
        let reader = match self {
            Self::Cluster { registry, .. } => registry,
            #[cfg(test)]
            Self::Simulated(_, Some(registry)) => registry,
            #[cfg(test)]
            Self::Simulated(_, None) => {
                return Ok(ImageDigests {
                    root: root.into(),
                    manifest: root.into(),
                    config: root.into(),
                    exposed_tcp_port: None,
                })
            }
        };
        tokio::time::timeout(Duration::from_secs(30), reader.resolve(repo, root))
            .await
            .map_err(|_| RemoteError::Unavailable)?
    }

    pub(super) async fn verify(
        &self,
        b: &Binding,
        image: &ImageDigests,
        pinned: &str,
        web: &Exposure,
        path: &str,
    ) -> Verdict {
        let (kube, http) = match self {
            Self::Cluster { kube, http, .. } => (kube, http),
            #[cfg(test)]
            Self::Simulated(v, _) => return *v,
        };
        let check = async {
            let before = Snapshot::read(kube, b)
                .await?
                .proof(b, pinned, web, image)?;
            let public = probe(http, &web.host, path).await;
            let after = Snapshot::read(kube, b)
                .await?
                .proof(b, pinned, web, image)?;
            if after != before {
                return Err(Verdict::Pending(
                    "El rollout cambió durante la comprobación HTTP.",
                ));
            }
            Ok(match public {
                Ok(()) => Verdict::Available,
                Err(Verdict::Pending(reason)) => Verdict::Ready(reason),
                Err(verdict) => verdict,
            })
        };
        match tokio::time::timeout(Duration::from_secs(30), check).await {
            Ok(Ok(verdict)) => verdict,
            Ok(Err(v)) => v,
            Err(_) => Verdict::Pending("La observación superó el tiempo de espera."),
        }
    }
}

/// Read-only entry point for the existing public pilot. It never saves project state.
pub(crate) async fn run_public_pilot_probe() -> anyhow::Result<()> {
    let host = super::pilot::HOST;
    let http = public_https_client("")?;
    match probe(&http, host, "/").await {
        Ok(()) => println!("wrapper_https=verified host={host}"),
        Err(verdict) => println!("wrapper_https={verdict:?} host={host}"),
    }

    if std::env::var("ATLAS_PUBLIC_PILOT_OBSERVER").as_deref() != Ok("true") {
        println!("observer=skipped_existing_read_only_access_missing");
        return Ok(());
    }

    let port = std::env::var("ATLAS_PUBLIC_PILOT_PORT")?.parse()?;
    let cfg = crate::ci_clients::CiConfig::from_env()?;
    anyhow::ensure!(cfg.registry_url == "https://10.10.10.10:5000", "Registry piloto inválido");
    let registry = RegistryReader::new(&cfg)?;
    let digests = crate::private_cd_pilot::verify_registry(&registry).await?;
    let repository = crate::private_cd_pilot::REPOSITORY;
    let pinned = format!("{repository}@{}", digests.manifest);
    let binding = Binding {
        pipeline: "atlas-cd-piloto".into(),
        phase: "production".into(),
        app_name: "piloto-cd".into(),
        team: String::new(),
        context: String::new(),
        repository: repository.into(),
        app_uid: Some("35f2c60b-679c-4ad4-bffd-446ba456788b".into()),
    };
    let exposure = Exposure {
        host: host.into(),
        pull_secret: "atlas-cd-pilot-pull".into(),
        port,
    };
    let observer = Observer::Cluster {
        kube: kube::Client::try_from(kube::Config::incluster()?)?,
        registry,
        http,
    };
    let verdict = observer.verify(&binding, &digests, &pinned, &exposure, "/").await;
    println!("observer={verdict:?}");
    Ok(())
}

fn public_https_client(proxy: &str) -> anyhow::Result<Client> {
    let mut builder = Client::builder()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5));
    if !proxy.is_empty() {
        let invalid = || anyhow::anyhow!("ATLAS_CD_HTTPS_PROXY debe ser un origen de proxy sin credenciales, ruta, consulta ni fragmento");
        let url = Url::parse(proxy).map_err(|_| invalid())?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.has_host()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(invalid());
        }
        // Only the public health request uses this CONNECT tunnel. The target
        // remains HTTPS and reqwest verifies its hostname and chain as usual.
        builder = builder.proxy(Proxy::https(url).map_err(|_| invalid())?);
    }
    Ok(builder.build()?)
}

const ROLLOUT: Verdict =
    Verdict::Pending("Esperando la generación, las réplicas y la retirada de pods antiguos.");
const ROUTE: Verdict =
    Verdict::Pending("Esperando el Ingress Traefik, el Service y sus endpoints.");
const IDENTITY: Verdict =
    Verdict::Blocked("No se pudo vincular el recurso Kubernetes al UID de la aplicación.");

async fn get(kube: &kube::Client, path: String) -> Result<Value, Verdict> {
    let req = Request::get(path).body(Vec::new()).map_err(|_| IDENTITY)?;
    kube.request(req).await.map_err(|e| match e {
        kube::Error::Api(a) if matches!(a.code, 401 | 403) => {
            Verdict::Blocked("Faltan permisos de lectura del observador Kubernetes.")
        }
        _ => Verdict::Pending("Esperando recursos legibles en el namespace de la aplicación."),
    })
}

struct Snapshot {
    dep: Value,
    sets: Value,
    pods: Value,
    ingress: Value,
    svc: Value,
    slices: Value,
}

#[derive(PartialEq, Debug)]
struct Proof {
    deployment: String,
    generation: i64,
    replicaset: String,
    pods: BTreeSet<String>,
    service: String,
    ingress: String,
}

fn uid(v: &Value) -> Result<&str, Verdict> {
    v["metadata"]["uid"]
        .as_str()
        .filter(|x| !x.is_empty())
        .ok_or(IDENTITY)
}

fn owned(v: &Value, kind: &str, id: &str, controller: bool) -> bool {
    v["metadata"]["ownerReferences"]
        .as_array()
        .is_some_and(|rs| {
            rs.iter().any(|r| {
                r["uid"] == id && r["kind"] == kind && (!controller || r["controller"] == true)
            })
        })
}
fn items(v: &Value) -> Result<&Vec<Value>, Verdict> {
    if v["metadata"]["continue"]
        .as_str()
        .is_some_and(|c| !c.is_empty())
    {
        return Err(Verdict::Blocked("La lista de recursos es incompleta."));
    }
    v["items"].as_array().ok_or(IDENTITY)
}
fn named<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    v.as_array()?.iter().find(|x| x["name"] == name)
}
fn runtime_digest<'a>(image_id: &'a str, repository: &str) -> Option<&'a str> {
    let id = image_id
        .strip_prefix("docker-pullable://")
        .or_else(|| image_id.strip_prefix("containerd://"))
        .or_else(|| image_id.strip_prefix("docker://"))
        .unwrap_or(image_id);
    let digest = match id.split_once('@') {
        Some((r, d)) if r == repository => d,
        Some(_) => return None,
        None => id,
    };
    crate::ci_clients::valid_digest(digest).then_some(digest)
}

impl Snapshot {
    async fn read(kube: &kube::Client, b: &Binding) -> Result<Self, Verdict> {
        let ns = format!("{}-{}", b.pipeline, b.phase);
        let base = format!("{}-kuberoapp", b.app_name);
        let sel = format!(
            "labelSelector=app.kubernetes.io%2Finstance%3D{}-web&limit=256",
            b.app_name
        );
        let apps = format!("/apis/apps/v1/namespaces/{ns}");
        let core = format!("/api/v1/namespaces/{ns}");
        let (dep,sets,pods,ingress,svc,slices)=tokio::try_join!(
            get(kube,format!("{apps}/deployments/{base}-web")),get(kube,format!("{apps}/replicasets?{sel}")),
            get(kube,format!("{core}/pods?{sel}")),get(kube,format!("/apis/networking.k8s.io/v1/namespaces/{ns}/ingresses/{base}")),
            get(kube,format!("{core}/services/{base}")),get(kube,format!("/apis/discovery.k8s.io/v1/namespaces/{ns}/endpointslices?labelSelector=kubernetes.io%2Fservice-name%3D{base}&limit=256")))?;
        Ok(Self {
            dep,
            sets,
            pods,
            ingress,
            svc,
            slices,
        })
    }

    fn proof(
        &self,
        b: &Binding,
        pinned: &str,
        web: &Exposure,
        image: &ImageDigests,
    ) -> Result<Proof, Verdict> {
        if pinned.rsplit_once('@').map(|(_, digest)| digest) != Some(image.manifest.as_str()) {
            return Err(Verdict::Blocked(
                "El despliegue requiere el manifiesto Linux/ARM64 verificado.",
            ));
        }
        let id = b.app_uid.as_deref().ok_or(IDENTITY)?;
        let ns = format!("{}-{}", b.pipeline, b.phase);
        let base = format!("{}-kuberoapp", b.app_name);
        let selector = json!({"app.kubernetes.io/name":"kuberoapp","app.kubernetes.io/instance":format!("{}-web",b.app_name)});
        for (object, name) in [
            (&self.dep, format!("{base}-web")),
            (&self.svc, base.clone()),
            (&self.ingress, base.clone()),
        ] {
            if object["metadata"]["name"] != name
                || object["metadata"]["namespace"] != ns
                || !object["metadata"]["deletionTimestamp"].is_null()
                || !owned(object, "KuberoApp", id, false)
            {
                return Err(IDENTITY);
            }
        }
        let spec = &self.dep["spec"];
        let status = &self.dep["status"];
        let generation = self.dep["metadata"]["generation"]
            .as_i64()
            .filter(|x| *x > 0)
            .ok_or(ROLLOUT)?;
        let desired = spec["replicas"]
            .as_i64()
            .filter(|n| *n > 0)
            .ok_or(ROLLOUT)?;
        if status["observedGeneration"] != generation
            || spec["selector"] != json!({"matchLabels":selector})
        {
            return Err(ROLLOUT);
        }
        let template = &spec["template"]["spec"];
        if named(&template["containers"], "kuberoapp-web").is_none_or(|c| c["image"] != pinned)
            || !template["imagePullSecrets"]
                .as_array()
                .is_some_and(|v| v.iter().any(|s| s["name"] == web.pull_secret))
        {
            return Err(ROLLOUT);
        }
        let dep_uid = uid(&self.dep)?;
        let revision = self.dep["metadata"]["annotations"]["deployment.kubernetes.io/revision"]
            .as_str()
            .filter(|r| !r.is_empty())
            .ok_or(ROLLOUT)?;
        let mut current = None;
        for rs in items(&self.sets)? {
            if rs["metadata"]["namespace"] != ns || !owned(rs, "Deployment", dep_uid, true) {
                return Err(IDENTITY);
            }
            if rs["metadata"]["annotations"]["deployment.kubernetes.io/revision"] == revision
                && rs["spec"]["replicas"] == desired
            {
                if current.replace(uid(rs)?).is_some() {
                    return Err(ROLLOUT);
                }
            } else if rs["spec"]["replicas"] != 0 {
                return Err(ROLLOUT);
            }
        }
        let rs = current.ok_or(ROLLOUT)?;
        let mut pods = BTreeSet::new();
        for p in items(&self.pods)? {
            if p["metadata"]["namespace"] != ns
                || !p["metadata"]["deletionTimestamp"].is_null()
                || !owned(p, "ReplicaSet", rs, true)
            {
                return Err(ROLLOUT);
            }
            if web.host == super::pilot::HOST
                && (p["spec"]["serviceAccountName"] != "atlas-cd-pilot-app"
                    || p["spec"]["volumes"].as_array().is_some_and(|volumes| {
                        volumes.iter().any(|v| {
                            v["projected"]["sources"].as_array().is_some_and(|sources| {
                                sources
                                    .iter()
                                    .any(|s| s.get("serviceAccountToken").is_some())
                            })
                        })
                    }))
            {
                return Err(Verdict::Blocked(
                    "El pod piloto no usa la identidad aislada prevista.",
                ));
            }
            let c = named(&p["status"]["containerStatuses"], "kuberoapp-web").ok_or(ROLLOUT)?;
            if matches!(
                c["state"]["waiting"]["reason"].as_str(),
                Some("ErrImagePull" | "ImagePullBackOff")
            ) {
                return Err(Verdict::Pending(
                    "El nodo no ha podido descargar la imagen del Registry.",
                ));
            }
            if p["status"]["phase"] != "Running"
                || c["ready"] != true
                || !c["state"]["running"].is_object()
                || !p["status"]["conditions"].as_array().is_some_and(|v| {
                    v.iter()
                        .any(|x| x["type"] == "Ready" && x["status"] == "True")
                })
                || named(&p["spec"]["containers"], "kuberoapp-web")
                    .is_none_or(|x| x["image"] != pinned)
                || !p["spec"]["imagePullSecrets"]
                    .as_array()
                    .is_some_and(|v| v.iter().any(|s| s["name"] == web.pull_secret))
            {
                return Err(ROLLOUT);
            }
            let digest = runtime_digest(c["imageID"].as_str().unwrap_or(""), &b.repository).ok_or(
                Verdict::Blocked("El runtime no expone un imageID OCI comparable."),
            )?;
            if digest == image.root && image.root != image.manifest {
                return Err(Verdict::Blocked(
                    "El imageID sólo identifica el índice, sin confirmar su imagen ARM64.",
                ));
            }
            if digest != image.manifest && digest != image.config {
                return Err(Verdict::Failed(
                    "El imageID ejecutado difiere del manifiesto ARM64 y su configuración.",
                ));
            }
            if !pods.insert(uid(p)?.to_owned()) {
                return Err(IDENTITY);
            }
        }
        if pods.len() as i64 != desired
            || [
                "replicas",
                "updatedReplicas",
                "readyReplicas",
                "availableReplicas",
            ]
            .iter()
            .any(|k| status[*k] != desired)
            || status["unavailableReplicas"].as_i64().unwrap_or(0) != 0
        {
            return Err(ROLLOUT);
        }
        self.check_route(&base, &ns, &selector, web, &pods)?;
        Ok(Proof {
            deployment: dep_uid.into(),
            generation,
            replicaset: rs.into(),
            pods,
            service: uid(&self.svc)?.into(),
            ingress: uid(&self.ingress)?.into(),
        })
    }

    fn check_route(
        &self,
        base: &str,
        ns: &str,
        selector: &Value,
        web: &Exposure,
        pods: &BTreeSet<String>,
    ) -> Result<(), Verdict> {
        let ing = &self.ingress["spec"];
        let svc = &self.svc["spec"];
        let port = named(&svc["ports"], "http").ok_or(ROUTE)?;
        if !port["port"].is_u64()
            || port["targetPort"] != "http"
            || svc["selector"] != *selector
            || ing["ingressClassName"] != "traefik"
            || ing["rules"]
                != json!([{"host":web.host,"http":{"paths":[{
                    "path":"/","pathType":"Prefix","backend":{"service":{"name":base,"port":{"number":port["port"]}}}
                }]}}])
        {
            return Err(ROUTE);
        }
        let mut serving = BTreeSet::new();
        for slice in items(&self.slices)? {
            if slice["metadata"]["namespace"] != ns
                || !owned(slice, "Service", uid(&self.svc)?, false)
                || named(&slice["ports"], "http").is_none_or(|p| p["port"] != web.port)
            {
                return Err(ROUTE);
            }
            for e in slice["endpoints"].as_array().ok_or(ROUTE)? {
                if e["conditions"]["ready"] != true
                    || e["conditions"]["terminating"] == true
                    || e["targetRef"]["kind"] != "Pod"
                    || e["targetRef"]["namespace"] != ns
                {
                    return Err(ROUTE);
                }
                serving.insert(e["targetRef"]["uid"].as_str().ok_or(ROUTE)?.to_owned());
            }
        }
        if serving != *pods {
            return Err(ROUTE);
        }
        Ok(())
    }
}

async fn probe(http: &Client, host: &str, path: &str) -> Result<(), Verdict> {
    let mut url = Url::parse(&format!("https://{host}/")).map_err(|_| ROUTE)?;
    url.set_path(path);
    url.query_pairs_mut()
        .append_pair("atlas_probe", &uuid::Uuid::new_v4().to_string());
    probe_url(http, url).await
}

async fn probe_url(http: &Client, url: Url) -> Result<(), Verdict> {
    let failure =
        Verdict::Pending("El host asignado no devolvió una respuesta HTTP de salud válida.");
    let res = http
        .get(url)
        .header("cache-control", "no-cache, no-store")
        .send()
        .await
        .map_err(|error| public_transport_failure(&error))?;
    if !res.status().is_success()
        || res.headers().contains_key("cf-mitigated")
        || res
            .headers()
            .get("cf-cache-status")
            .and_then(|h| h.to_str().ok())
            .is_some_and(|h| matches!(h, "HIT" | "STALE" | "UPDATING"))
    {
        return Err(failure);
    }
    Ok(())
}

fn public_transport_failure(error: &reqwest::Error) -> Verdict {
    if error.is_timeout() {
        return Verdict::Pending("La sonda HTTPS agotó su tiempo de espera.");
    }
    let mut cause = error.source();
    while let Some(error) = cause {
        if error
            .downcast_ref::<io::Error>()
            .is_some_and(|error| error.kind() == io::ErrorKind::ConnectionReset)
        {
            return Verdict::Pending("La conexión se reinició antes de recibir una respuesta HTTPS.");
        }
        cause = error.source();
    }
    Verdict::Pending("El verificador no completó una conexión HTTPS con el host asignado.")
}
