//! Kubero 3.1.1's replace endpoint drops finalizers. Use the API server's
//! resourceVersion precondition on the one reserved, already bound KuberoApp.
use super::*;

pub(super) const HELM_FINALIZER: &str = "helm.sdk.operatorframework.io/uninstall-release";
const APP: &str = "https://kubernetes.default.svc/apis/application.kubero.dev/v1alpha1/namespaces/atlas-cd-piloto-production/kuberoapps/piloto-cd";
const TOKEN: &str = "/tmp/atlas-cd-pilot-writer/token";
const CA: &str = "/var/run/secrets/kubernetes.io/serviceaccount/ca.crt";

fn stable_metadata(resource: &Value, after_write: bool) -> AppResult<Value> {
    let mut meta = resource["metadata"]
        .as_object()
        .ok_or_else(invalid_response)?
        .clone();
    // Kubero redacts managedFields on GET. The API server owns all three
    // fields; the PUT still carries their exact values from its authoritative GET.
    meta.remove("managedFields");
    if after_write {
        meta.remove("resourceVersion");
        meta.remove("generation");
    }
    Ok(Value::Object(meta))
}

impl KuberoClient {
    async fn pilot_credentials(&self) -> AppResult<(Client, String)> {
        #[cfg(test)]
        if self.0.mock.is_some() {
            return Ok((self.0.http.clone(), "synthetic-pilot-writer".into()));
        }
        let token = tokio::fs::read_to_string(TOKEN)
            .await
            .map_err(|_| AppError::Forbidden)?;
        let ca = tokio::fs::read(CA).await.map_err(|_| unavailable())?;
        let http = Client::builder()
            .https_only(true)
            .no_proxy()
            .tls_built_in_root_certs(false)
            .add_root_certificate(reqwest::Certificate::from_pem(&ca).map_err(|_| unavailable())?)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| unavailable())?;
        Ok((http, token))
    }

    async fn pilot_get(&self, http: &Client, token: &str) -> AppResult<Value> {
        let resp = self.send(http.get(APP).bearer_auth(token)).await?;
        match resp.status() {
            StatusCode::OK => json(resp, 4 * 1024 * 1024).await,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(AppError::Forbidden),
            _ => Err(unavailable()),
        }
    }

    pub(super) async fn replace_pilot_image(
        &self,
        current: &Value,
        image: &Value,
    ) -> AppResult<Value> {
        let (http, token) = self.pilot_credentials().await?;
        let token = token.trim();
        let mut desired = self.pilot_get(&http, token).await?;
        if desired["kind"] != current["kind"]
            || desired["apiVersion"] != current["apiVersion"]
            || desired["spec"] != current["spec"]
            || stable_metadata(&desired, false)? != stable_metadata(current, false)?
        {
            return Err(conflict());
        }
        for key in ["repository", "tag"] {
            desired["spec"]["image"][key] = image[key].clone();
        }
        let response = self
            .send(http.put(APP).bearer_auth(token).json(&desired))
            .await;
        if let Ok(r) = response {
            match r.status() {
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                    return Err(AppError::Forbidden)
                }
                StatusCode::CONFLICT | StatusCode::NOT_FOUND | StatusCode::UNPROCESSABLE_ENTITY => {
                    return Err(conflict())
                }
                _ => (),
            }
        }
        // A lost response may hide a completed PUT. Only re-read, never replay.
        let observed = self.pilot_get(&http, token).await?;
        if stable_metadata(&observed, true)? != stable_metadata(&desired, true)? {
            return Err(AppError::BadRequest(
                "Los metadatos del piloto cambiaron durante la actualización.".into(),
            ));
        }
        if observed["spec"] != desired["spec"]
            || observed["metadata"]["resourceVersion"] == desired["metadata"]["resourceVersion"]
        {
            return Err(conflict());
        }
        Ok(observed)
    }
}
