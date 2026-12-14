use reqwest::Url;
use std::{env, io::Read};

pub struct Config {
    pub listen: std::net::SocketAddr,
    pub wrapper_url: String,
    pub woodpecker_url: String,
    pub token: String,
    pub public_key: [u8; 32],
    pub ca_pem: Option<Vec<u8>>,
    pub checkout_image: String,
    pub buildkit_image: String,
}

pub fn https_origin(value: &str) -> anyhow::Result<Url> {
    let url = Url::parse(value).map_err(|_| anyhow::anyhow!("Invalid service origin"))?;
    anyhow::ensure!(
        url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url.path() == "/",
        "Service origin must be HTTPS, without credentials, path or query"
    );
    Ok(url)
}

fn required(name: &str) -> anyhow::Result<String> {
    let value = env::var(name).unwrap_or_default();
    anyhow::ensure!(!value.is_empty(), "Missing {name}");
    Ok(value)
}
fn file(name: &str) -> anyhow::Result<Vec<u8>> {
    let path = required(name)?;
    let mut bytes = Vec::new();
    let result = std::fs::File::open(path).and_then(|f| f.take(65537).read_to_end(&mut bytes));
    anyhow::ensure!(
        result.is_ok() && !bytes.is_empty() && bytes.len() <= 65536,
        "Cannot load {name}"
    );
    Ok(bytes)
}
pub fn pinned_image(value: &str) -> bool {
    let Some((name, digest)) = value.split_once("@sha256:") else {
        return false;
    };
    !name.is_empty()
        && !name.starts_with('-')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"./_:-".contains(&b))
        && digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let wrapper_url = required("ATLAS_WRAPPER_URL")?
            .trim_end_matches('/')
            .to_string();
        let woodpecker_url = required("WOODPECKER_URL")?
            .trim_end_matches('/')
            .to_string();
        https_origin(&wrapper_url)?;
        https_origin(&woodpecker_url)?;
        anyhow::ensure!(
            env::var("ATLAS_CI_AUTHORIZATION_TOKEN")
                .unwrap_or_default()
                .is_empty(),
            "Use only ATLAS_CI_AUTHORIZATION_TOKEN_FILE"
        );
        let token = String::from_utf8(file("ATLAS_CI_AUTHORIZATION_TOKEN_FILE")?)
            .map_err(|_| anyhow::anyhow!("Invalid configuration token encoding"))?;
        let token = token.trim_end_matches(['\r', '\n']).to_string();
        anyhow::ensure!(
            token.len() >= 32 && token.bytes().all(|b| b.is_ascii_graphic()),
            "Invalid configuration token"
        );
        let pem = String::from_utf8(file("WOODPECKER_PUBLIC_KEY_FILE")?)
            .map_err(|_| anyhow::anyhow!("Invalid public key encoding"))?;
        let checkout_image = required("ATLAS_CI_CHECKOUT_IMAGE")?;
        let buildkit_image = required("ATLAS_CI_BUILDKIT_IMAGE")?;
        anyhow::ensure!(
            pinned_image(&checkout_image) && pinned_image(&buildkit_image),
            "Managed images must be pinned by sha256 digest"
        );
        let ca_pem = if env::var("ATLAS_WRAPPER_CA_FILE")
            .unwrap_or_default()
            .is_empty()
        {
            None
        } else {
            Some(file("ATLAS_WRAPPER_CA_FILE")?)
        };
        Ok(Self {
            listen: env::var("ATLAS_CI_CONFIG_LISTEN")
                .unwrap_or_else(|_| "0.0.0.0:8081".into())
                .parse()
                .map_err(|_| anyhow::anyhow!("Invalid listen address"))?,
            wrapper_url,
            woodpecker_url,
            token,
            public_key: crate::signature::public_key(&pem)?,
            ca_pem,
            checkout_image,
            buildkit_image,
        })
    }
}
