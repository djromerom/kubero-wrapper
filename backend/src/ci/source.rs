//! Read access to a project's source for the central builder.
//!
//! Student repositories stay in their owners' accounts and are never activated in Woodpecker.
//! The builder pipeline downloads the exact commit with a GitHub App installation token that
//! Atlas mints per run: limited to that single repository, `contents: read`, and valid for at
//! most one hour (GitHub's limit). The token is returned only to the isolated source step.
use chrono::{DateTime, Utc};
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::routes::AppState;

#[derive(Debug)]
pub struct SourceToken {
    pub token: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct AppClaims<'a> { iat: i64, exp: i64, iss: &'a str }

#[derive(Deserialize)]
struct Installation { id: i64 }

#[derive(Deserialize)]
struct AccessToken { token: String, expires_at: DateTime<Utc> }

/// `https://github.com/owner/name` → (`owner`, `name`).
fn split(repo_url: &str) -> anyhow::Result<(&str, &str)> {
    let path = repo_url.strip_prefix("https://github.com/").ok_or_else(|| anyhow::anyhow!("repo"))?;
    anyhow::ensure!(crate::ci_clients::valid_github_name(path), "repo");
    Ok(path.split_once('/').unwrap())
}

/// GitHub App JWT: issued 60 s in the past to absorb clock skew, valid for 9 minutes.
fn app_jwt(app_id: &str, pem: &str, now: i64) -> anyhow::Result<String> {
    anyhow::ensure!(!app_id.is_empty() && !pem.is_empty(), "GitHub App no configurada");
    let key = EncodingKey::from_rsa_pem(pem.as_bytes())?;
    Ok(encode(&Header::new(Algorithm::RS256), &AppClaims { iat: now - 60, exp: now + 540, iss: app_id }, &key)?)
}

pub async fn installation_token(state: &AppState, repo_url: &str) -> anyhow::Result<SourceToken> {
    let config = &state.config;
    let (owner, name) = split(repo_url)?;
    let jwt = app_jwt(&config.github_app_id, &config.github_app_private_key, Utc::now().timestamp())?;
    crate::ci_clients::secure_base(&config.github_api_url, config.ci.allow_http_loopback)
        .map_err(|_| anyhow::anyhow!("GITHUB_API_URL"))?;
    let api = config.github_api_url.trim_end_matches('/');
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(5))
        .timeout(std::time::Duration::from_secs(config.ci.timeout_seconds)).build()?;
    let request = |r: reqwest::RequestBuilder| r.bearer_auth(&jwt)
        .header("accept", "application/vnd.github+json")
        .header("x-github-api-version", "2022-11-28")
        .header("user-agent", "atlas-wrapper");
    let installation: Installation = request(http.get(format!("{api}/repos/{owner}/{name}/installation")))
        .send().await?.error_for_status()?.json().await?;
    let token: AccessToken = request(http.post(format!("{api}/app/installations/{}/access_tokens", installation.id)))
        .json(&json!({ "repositories": [name], "permissions": { "contents": "read" } }))
        .send().await?.error_for_status()?.json().await?;
    anyhow::ensure!(!token.token.is_empty() && token.expires_at > Utc::now(), "token");
    Ok(SourceToken { token: token.token, expires_at: token.expires_at })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_only_github_repositories() {
        assert_eq!(split("https://github.com/Team/App").unwrap(), ("Team", "App"));
        assert!(split("https://gitlab.com/team/app").is_err());
        assert!(split("https://github.com/team").is_err());
        assert!(split("https://github.com/team/app/../x").is_err());
    }

    #[test]
    fn app_jwt_is_rs256_issued_by_the_app() {
        let pem = std::process::Command::new("openssl")
            .args(["genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048"])
            .output().expect("openssl").stdout;
        let pem = String::from_utf8(pem).unwrap();
        let jwt = app_jwt("1234", &pem, 1_000_000).unwrap();
        let header = jsonwebtoken::decode_header(&jwt).unwrap();
        assert_eq!(header.alg, Algorithm::RS256);
        let mut validation = jsonwebtoken::Validation::new(Algorithm::RS256);
        validation.insecure_disable_signature_validation();
        validation.validate_exp = false;
        validation.set_required_spec_claims::<&str>(&[]);
        let claims = jsonwebtoken::decode::<serde_json::Value>(&jwt, &jsonwebtoken::DecodingKey::from_secret(b""), &validation)
            .unwrap().claims;
        assert_eq!(claims["iss"], "1234");
        assert_eq!(claims["iat"], 1_000_000 - 60);
        assert_eq!(claims["exp"], 1_000_000 + 540);
        assert!(app_jwt("", &pem, 0).is_err());
        assert!(app_jwt("1", "no es una llave", 0).is_err());
    }
}
