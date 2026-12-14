use crate::{config::Config, identity::Authorization};
use reqwest::Client;
use std::time::Duration;
use uuid::Uuid;

#[derive(Clone)]
pub struct Wrapper {
    client: Client,
    origin: String,
    token: String,
}
#[derive(Debug, PartialEq)]
pub enum Failure {
    Denied,
    Unavailable,
}
impl Wrapper {
    pub fn new(config: &Config) -> anyhow::Result<Self> {
        let mut client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(3))
            .no_proxy();
        if let Some(pem) = &config.ca_pem {
            client = client.add_root_certificate(
                reqwest::Certificate::from_pem(pem)
                    .map_err(|_| anyhow::anyhow!("Invalid Wrapper CA"))?,
            );
        }
        Ok(Self {
            client: client.build()?,
            origin: config.wrapper_url.clone(),
            token: config.token.clone(),
        })
    }
    pub async fn authorize(&self, id: Uuid) -> Result<Authorization, Failure> {
        // Never use a URL, token, query or destination from the incoming payload.
        let mut response = self
            .client
            .get(format!(
                "{}/api/internal/ci/runs/{id}/authorization",
                self.origin
            ))
            .query(&[("purpose", "configuration")])
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|_| Failure::Unavailable)?;
        match response.status().as_u16() {
            200 => {}
            401 | 403 | 404 | 409 => return Err(Failure::Denied),
            _ => return Err(Failure::Unavailable),
        }
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Unavailable)? {
            if data.len() + chunk.len() > 65536 {
                return Err(Failure::Unavailable);
            }
            data.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&data).map_err(|_| Failure::Unavailable)
    }
}
