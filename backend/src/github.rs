use std::{collections::HashMap, time::Duration};

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::Redirect,
    Extension, Json,
};
use chrono::Utc;
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    models::GitHubAccount,
    routes::AppState,
};

const USER_AGENT: &str = "Atlas-Kubero-Wrapper";

#[derive(Debug, Serialize, Deserialize)]
struct GitHubStateClaims {
    sub: String,
    purpose: String,
    iat: usize,
    exp: usize,
}

#[derive(Deserialize)]
pub(crate) struct GitHubCallbackQuery {
    code: Option<String>,
    state: Option<String>,
    installation_id: Option<i64>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct LatestCommitQuery {
    branch: String,
}

fn client() -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| AppError::Internal(error.to_string()))
}

fn github_connection_error(error: reqwest::Error) -> AppError {
    tracing::warn!(timeout = error.is_timeout(), connection = error.is_connect(), decoding = error.is_decode(), "GitHub request failed");
    AppError::ServiceUnavailable("No se pudo completar la consulta a GitHub. Tus cambios no se han enviado; vuelve a intentarlo en unos momentos.".into())
}

fn oauth_rejected() -> AppError {
    AppError::BadRequest("GitHub authorization failed".into())
}

async fn read_oauth_token(response: reqwest::Response) -> AppResult<String> {
    let status = response.status();
    let body = response.json::<Value>().await.unwrap_or(Value::Null);
    if status.is_success() && body.get("error").is_none() {
        if let Some(token) = body["access_token"].as_str().filter(|s| !s.trim().is_empty()) {
            return Ok(token.to_owned());
        }
    }

    // Only these literals may enter the log, even if GitHub echoes request data.
    let oauth_error = match body["error"].as_str() {
        Some("incorrect_client_credentials") => "incorrect_client_credentials",
        Some("redirect_uri_mismatch") => "redirect_uri_mismatch",
        Some("bad_verification_code") => "bad_verification_code",
        Some("unverified_user_email") => "unverified_user_email",
        _ => "unknown_oauth_error",
    };
    tracing::warn!(http_status = status.as_u16(), oauth_error, "GitHub OAuth token exchange failed");
    Err(oauth_rejected())
}

fn ensure_configured(state: &AppState) -> AppResult<()> {
    if state.config.github_app_id.is_empty()
        || state.config.github_app_slug.is_empty()
        || state.config.github_client_id.is_empty()
        || state.config.github_client_secret.is_empty()
    {
        return Err(AppError::Internal(
            "GitHub App is not configured; set GITHUB_APP_ID, GITHUB_APP_SLUG, GITHUB_CLIENT_ID and GITHUB_CLIENT_SECRET".into(),
        ));
    }
    Ok(())
}

pub(crate) async fn status(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
) -> AppResult<Json<Value>> {
    let account = sqlx::query_as::<_, GitHubAccount>(
        "SELECT user_id, github_user_id, github_login, access_token FROM github_accounts WHERE user_id = $1",
    )
    .bind(auth_user.id)
    .fetch_optional(&state.db)
    .await?;

    Ok(Json(match account {
        Some(account) => json!({
            "linked": true,
            "login": account.github_login,
            "github_user_id": account.github_user_id,
        }),
        None => json!({ "linked": false }),
    }))
}

pub(crate) async fn disconnect(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
) -> AppResult<StatusCode> {
    let mut transaction = state.db.begin().await?;

    sqlx::query("DELETE FROM github_accounts WHERE user_id = $1")
        .bind(auth_user.id)
        .execute(&mut *transaction)
        .await?;
    sqlx::query("UPDATE users SET github_id = NULL, updated_at = NOW() WHERE id = $1")
        .bind(auth_user.id)
        .execute(&mut *transaction)
        .await?;

    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Starts GitHub's web application flow. Unlike the installation URL, this also
/// returns to the callback when the GitHub App is already installed.
pub(crate) async fn connect(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
) -> AppResult<Json<Value>> {
    ensure_configured(&state)?;
    let now = Utc::now();
    let claims = GitHubStateClaims {
        sub: auth_user.id.to_string(),
        purpose: "github_connect".into(),
        iat: now.timestamp() as usize,
        exp: (now + chrono::Duration::minutes(10)).timestamp() as usize,
    };
    let state_token = encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(state.config.jwt_secret.as_bytes()),
    )?;

    let mut authorization_url = reqwest::Url::parse("https://github.com/login/oauth/authorize")
        .map_err(|error| AppError::Internal(error.to_string()))?;
    authorization_url
        .query_pairs_mut()
        .append_pair("client_id", &state.config.github_client_id)
        .append_pair("redirect_uri", &state.config.github_callback_url)
        .append_pair("state", &state_token);

    Ok(Json(json!({
        "authorization_url": authorization_url.as_str()
    })))
}

pub(crate) async fn callback(
    State(state): State<AppState>,
    Query(query): Query<GitHubCallbackQuery>,
) -> AppResult<Redirect> {
    ensure_configured(&state)?;
    if query.error.is_some() {
        return Err(oauth_rejected());
    }

    let code = query
        .code
        .ok_or_else(|| AppError::BadRequest("Missing GitHub authorization code".into()))?;
    let state_token = query
        .state
        .ok_or_else(|| AppError::BadRequest("Missing GitHub state".into()))?;
    let claims = decode::<GitHubStateClaims>(
        &state_token,
        &DecodingKey::from_secret(state.config.jwt_secret.as_bytes()),
        &Validation::default(),
    )?
    .claims;
    if claims.purpose != "github_connect" {
        return Err(AppError::BadRequest("Invalid GitHub state".into()));
    }
    let atlas_user_id = Uuid::parse_str(&claims.sub)
        .map_err(|_| AppError::BadRequest("Invalid GitHub state subject".into()))?;

    let http = client()?;
    let token_response = http
        .post("https://github.com/login/oauth/access_token")
        .header("Accept", "application/json")
        .header("User-Agent", USER_AGENT)
        .json(&json!({
            "client_id": state.config.github_client_id,
            "client_secret": state.config.github_client_secret,
            "code": code,
            "redirect_uri": state.config.github_callback_url,
        }))
        .send()
        .await
        .map_err(github_connection_error)?;
    let access_token = read_oauth_token(token_response).await?;

    let user_response = http
        .get(format!("{}/user", state.config.github_api_url))
        .bearer_auth(&access_token)
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .map_err(|error| AppError::Internal(error.to_string()))?;
    if !user_response.status().is_success() {
        return Err(AppError::BadRequest("Unable to retrieve GitHub user".into()));
    }
    let github_user: Value = user_response
        .json()
        .await
        .map_err(|error| AppError::Internal(error.to_string()))?;
    let github_user_id = github_user
        .get("id")
        .and_then(Value::as_i64)
        .ok_or_else(|| AppError::Internal("GitHub user ID not found".into()))?;
    let github_login = github_user
        .get("login")
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::Internal("GitHub login not found".into()))?;

    let configured_app_id = state
        .config
        .github_app_id
        .parse::<i64>()
        .map_err(|_| AppError::Internal("GITHUB_APP_ID must be a number".into()))?;
    let installations = fetch_installations(&state, &http, &access_token).await?;
    let valid_installation = installations.iter().any(|installation| {
        installation.get("app_id").and_then(Value::as_i64) == Some(configured_app_id)
            && query.installation_id.map_or(true, |expected| {
                installation.get("id").and_then(Value::as_i64) == Some(expected)
            })
    });
    if !valid_installation {
        let mut installation_url = reqwest::Url::parse(&format!(
            "https://github.com/apps/{}/installations/new",
            state.config.github_app_slug
        ))
        .map_err(|error| AppError::Internal(error.to_string()))?;
        installation_url
            .query_pairs_mut()
            .append_pair("state", &state_token);
        return Ok(Redirect::to(installation_url.as_str()));
    }

    sqlx::query(
        "INSERT INTO github_accounts (user_id, github_user_id, github_login, access_token) \
         VALUES ($1, $2, $3, $4) \
         ON CONFLICT (user_id) DO UPDATE SET github_user_id = EXCLUDED.github_user_id, \
         github_login = EXCLUDED.github_login, access_token = EXCLUDED.access_token, updated_at = NOW()",
    )
    .bind(atlas_user_id)
    .bind(github_user_id)
    .bind(github_login)
    .bind(access_token)
    .execute(&state.db)
    .await?;
    sqlx::query("UPDATE users SET github_id = $1, updated_at = NOW() WHERE id = $2")
        .bind(github_user_id.to_string())
        .bind(atlas_user_id)
        .execute(&state.db)
        .await?;

    let destination = format!("{}/?github=connected", state.config.frontend_url.trim_end_matches('/'));
    Ok(Redirect::to(&destination))
}

async fn account(state: &AppState, user_id: Uuid) -> AppResult<GitHubAccount> {
    sqlx::query_as::<_, GitHubAccount>(
        "SELECT user_id, github_user_id, github_login, access_token FROM github_accounts WHERE user_id = $1",
    )
    .bind(user_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::BadRequest("GitHub account is not linked".into()))
}

async fn github_pages(state: &AppState, http: &reqwest::Client, token: &str, path: &str, field: Option<&str>) -> AppResult<Vec<Value>> {
    crate::ci_clients::secure_base(&state.config.github_api_url, state.config.ci.allow_http_loopback)
        .map_err(|_| AppError::Internal("GITHUB_API_URL no válido".into()))?;
    let mut all = Vec::new();
    for page in 1..=100 {
        let response = http.get(format!("{}{path}",state.config.github_api_url))
            .bearer_auth(token).header("User-Agent",USER_AGENT)
            .query(&[("per_page",100),("page",page)]).send().await.map_err(github_connection_error)?;
        if response.status() == StatusCode::UNAUTHORIZED { return Err(AppError::Unauthorized); }
        if response.status() == StatusCode::FORBIDDEN { return Err(AppError::Forbidden); }
        if !response.status().is_success() { return Err(AppError::ServiceUnavailable("No se pudo consultar el acceso a GitHub.".into())); }
        let data: Value = response.json().await.map_err(github_connection_error)?;
        let values = field.map_or(&data, |key| &data[key]).as_array()
            .ok_or_else(|| AppError::ServiceUnavailable("Respuesta de GitHub no válida.".into()))?;
        all.extend(values.iter().cloned());
        if values.len() < 100 { return Ok(all); }
    }
    Err(AppError::ServiceUnavailable("La consulta de GitHub excede el límite de páginas.".into()))
}

async fn fetch_installations(state: &AppState, http: &reqwest::Client, token: &str) -> AppResult<Vec<Value>> {
    github_pages(state, http, token, "/user/installations", Some("installations")).await
}

async fn installation_ids(state: &AppState, account: &GitHubAccount) -> AppResult<Vec<i64>> {
    let app_id = state
        .config
        .github_app_id
        .parse::<i64>()
        .map_err(|_| AppError::Internal("GITHUB_APP_ID must be a number".into()))?;
    Ok(fetch_installations(state, &client()?, &account.access_token)
        .await?
        .into_iter()
        .filter(|item| item.get("app_id").and_then(Value::as_i64) == Some(app_id))
        .filter(|item| item.get("suspended_at").map_or(true, Value::is_null))
        .filter_map(|item| item.get("id").and_then(Value::as_i64))
        .collect())
}

async fn repository_values(state: &AppState, account: &GitHubAccount) -> AppResult<Vec<Value>> {
    let http = client()?;
    let mut repositories = HashMap::new();
    for installation_id in installation_ids(state, account).await? {
        // This endpoint intersects the GitHub App installation with this user's access,
        // including organizations; a service account is never used to authorize the user.
        for repository in github_pages(state, &http, &account.access_token,
            &format!("/user/installations/{installation_id}/repositories"), Some("repositories")).await? {
            if let Some(id) = repository.get("id").and_then(Value::as_i64) { repositories.insert(id, repository); }
        }
    }
    Ok(repositories.into_values().collect())
}

async fn verify_repository(
    state: &AppState,
    account: &GitHubAccount,
    owner: &str,
    repo: &str,
) -> AppResult<()> {
    if !crate::ci_clients::valid_github_name(&format!("{owner}/{repo}")) { return Err(AppError::BadRequest("Repositorio no válido".into())); }
    let expected = format!("{owner}/{repo}").to_lowercase();
    if repository_values(state, account).await?.iter().any(|repository| {
        repository
            .get("full_name")
            .and_then(Value::as_str)
            .is_some_and(|name| name.to_lowercase() == expected)
    }) {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

pub(crate) async fn repositories(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
) -> AppResult<Json<Value>> {
    let account = account(&state, auth_user.id).await?;
    Ok(Json(json!({ "repositories": repository_values(&state, &account).await? })))
}

pub(crate) async fn branches(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    Path((owner, repo)): Path<(String, String)>,
) -> AppResult<Json<Value>> {
    let account = account(&state, auth_user.id).await?;
    verify_repository(&state, &account, &owner, &repo).await?;
    let branches = github_pages(&state, &client()?, &account.access_token,
        &format!("/repos/{owner}/{repo}/branches"), None).await?;
    Ok(Json(json!({ "owner": owner, "repository": repo, "branches": branches })))
}

async fn latest_commit_value(
    state: &AppState,
    account: &GitHubAccount,
    owner: &str,
    repo: &str,
    branch: &str,
) -> AppResult<Value> {
    if branch.trim().is_empty() {
        return Err(AppError::BadRequest("Branch cannot be empty".into()));
    }
    let response = client()?
        .get(format!("{}/repos/{owner}/{repo}/commits",state.config.github_api_url))
        .bearer_auth(&account.access_token)
        .header("User-Agent", USER_AGENT)
        .query(&[("sha", branch), ("per_page", "1")])
        .send()
        .await
        .map_err(github_connection_error)?;
    if !response.status().is_success() {
        return Err(AppError::BadRequest("Unable to retrieve latest GitHub commit".into()));
    }
    response
        .json::<Vec<Value>>()
        .await
        .map_err(github_connection_error)?
        .into_iter()
        .next()
        .ok_or(AppError::NotFound)
}

pub(crate) async fn latest_commit(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    Path((owner, repo)): Path<(String, String)>,
    Query(query): Query<LatestCommitQuery>,
) -> AppResult<Json<Value>> {
    let account = account(&state, auth_user.id).await?;
    verify_repository(&state, &account, &owner, &repo).await?;
    let commit = latest_commit_value(&state, &account, &owner, &repo, &query.branch).await?;
    Ok(Json(json!({
        "owner": owner,
        "repository": repo,
        "branch": query.branch,
        "commit": commit,
    })))
}

fn parse_repository_url(repo_url: &str) -> AppResult<(String, String)> {
    let path = repo_url
        .trim()
        .strip_prefix("https://github.com/")
        .ok_or_else(|| AppError::BadRequest("Repository must be a GitHub HTTPS URL".into()))?
        .trim_end_matches('/')
        .trim_end_matches(".git");
    let parts = path.split('/').collect::<Vec<_>>();
    if !crate::ci_clients::valid_github_name(path) {
        return Err(AppError::BadRequest(
            "Expected repository URL in the form https://github.com/owner/repository".into(),
        ));
    }
    Ok((parts[0].into(), parts[1].into()))
}

pub fn canonical_repository_url(repo_url: &str) -> AppResult<String> {
    let (owner, repo) = parse_repository_url(repo_url)?;
    Ok(format!("https://github.com/{owner}/{repo}"))
}

/// Revalidates ownership and branch at project creation time; selectors in the
/// browser are never treated as an authorization boundary.
pub(crate) async fn validate_project_source(
    state: &AppState,
    user_id: Uuid,
    repo_url: &str,
    branch: &str,
) -> AppResult<(String, String)> {
    let account = account(state, user_id).await?;
    let (owner, repo) = parse_repository_url(repo_url)?;
    verify_repository(state, &account, &owner, &repo).await?;
    let commit = latest_commit_value(&state, &account, &owner, &repo, branch).await?;
    let sha = commit
        .get("sha")
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::Internal("GitHub commit SHA not found".into()))?;
    if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::ServiceUnavailable("GitHub no devolvió un commit válido.".into()));
    }
    let message = commit
        .get("commit")
        .and_then(|value| value.get("message"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    Ok((sha.into(), message.into()))
}

#[cfg(test)]
mod oauth_tests {
    use super::*;
    use axum::{body::to_bytes, http::Response, response::IntoResponse};
    use std::{io, sync::{Arc, Mutex}};

    #[derive(Clone, Default)]
    struct LogCapture(Arc<Mutex<Vec<u8>>>);

    impl io::Write for LogCapture {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn token_exchange_logs_only_safe_fields_and_keeps_public_error_generic() {
        let logs = LogCapture::default();
        let writer = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time().with_ansi(false).with_target(false)
            .with_writer(move || writer.clone()).finish();
        let _guard = tracing::subscriber::set_default(subscriber);

        for (status, body, expected) in [
            (200, r#"{"error":"bad_verification_code","error_description":"private-code"}"#, "bad_verification_code"),
            (401, r#"{"error":"incorrect_client_credentials","client_secret":"private-secret"}"#, "incorrect_client_credentials"),
            (400, r#"{"error":"redirect_uri_mismatch","error_uri":"?state=private-state"}"#, "redirect_uri_mismatch"),
            (200, r#"{"error":"unverified_user_email","access_token":"private-token"}"#, "unverified_user_email"),
            (200, r#"{"error":"private-input\nforged-log"}"#, "unknown_oauth_error"),
            (200, r#"{"access_token":" "}"#, "unknown_oauth_error"),
            (200, "{}", "unknown_oauth_error"),
            (403, r#"{"access_token":"private-token"}"#, "unknown_oauth_error"),
            (502, "private-invalid-json", "unknown_oauth_error"),
        ] {
            logs.0.lock().unwrap().clear();
            let upstream = Response::builder().status(status).body(body).unwrap();
            let public = read_oauth_token(upstream.into()).await.unwrap_err().into_response();
            assert_eq!(public.status(), StatusCode::BAD_REQUEST);
            let bytes = to_bytes(public.into_body(), 1024).await.unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(),
                       json!({"error": "Solicitud inválida: GitHub authorization failed"}));
            let log = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
            assert_eq!(log.lines().count(), 1);
            assert!(log.contains(&format!("http_status={status}")));
            assert!(log.contains(&format!("oauth_error=\"{expected}\"")));
            assert!(!log.contains("private-"));
        }

        logs.0.lock().unwrap().clear();
        let success = Response::new(r#"{"access_token":"private-token","token_type":"bearer"}"#);
        assert_eq!(read_oauth_token(success.into()).await.unwrap(), "private-token");
        assert!(logs.0.lock().unwrap().is_empty());
    }
}

#[cfg(test)]
mod connection_tests {
    use super::github_connection_error;
    use axum::{body::to_bytes, http::StatusCode, response::IntoResponse};
    use std::{net::TcpListener, time::Duration};

    #[tokio::test]
    async fn github_timeouts_return_a_retryable_message_without_connection_details() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let error = reqwest::Client::new().get(format!("http://{address}"))
            .timeout(Duration::from_millis(50)).send().await.unwrap_err();
        assert!(error.is_timeout());
        let response = github_connection_error(error).into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let bytes = to_bytes(response.into_body(), 2048).await.unwrap();
        let body = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(body.contains("GitHub"));
        assert!(body.contains("vuelve a intentarlo"));
        assert!(!body.contains(&address.to_string()));
    }
}
