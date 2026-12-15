//! Signed GitHub App notifications wake the existing CI registration workflow.
use axum::{body::Bytes, extract::State, http::{HeaderMap, StatusCode}};
use hmac::{Hmac, Mac};
use serde::Deserialize;
use sha2::Sha256;
use sqlx::FromRow;
use uuid::Uuid;

use crate::{error::{AppError, AppResult}, github, routes::AppState};

#[derive(Deserialize)]
struct Push {
    #[serde(rename = "ref")]
    git_ref: String,
    after: String,
    deleted: bool,
    repository: Repository,
}

#[derive(Deserialize)]
struct Repository {
    full_name: String,
}

fn verified(secret: &[u8], headers: &HeaderMap, body: &[u8]) -> bool {
    let signatures = headers.get_all("x-hub-signature-256");
    let mut signatures = signatures.iter();
    let Some(signature) = signatures.next().and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("sha256=")) else { return false };
    if signatures.next().is_some() || !crate::ci_clients::valid_digest(&format!("sha256:{signature}")) {
        return false;
    }
    let mut expected = [0u8; 32];
    for (i, byte) in expected.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&signature[i * 2..i * 2 + 2], 16).unwrap();
    }
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret) else { return false };
    mac.update(body);
    mac.verify_slice(&expected).is_ok()
}

fn enabled(state: &AppState) -> bool {
    state.config.github_webhook_secret.len() >= 32 && state.ci_clients.is_some()
        && state.config.ci.enabled && state.config.ci.central_ready && state.config.ci.mode == "central"
}

pub(crate) async fn receive(
    State(state): State<AppState>, headers: HeaderMap, body: Bytes,
) -> AppResult<StatusCode> {
    let secret = state.config.github_webhook_secret.as_bytes();
    if secret.len() < 32 || !verified(secret, &headers, &body) {
        return Err(AppError::Unauthorized);
    }
    let Some("push") = headers.get("x-github-event").and_then(|value| value.to_str().ok()) else {
        return Ok(StatusCode::NO_CONTENT);
    };
    if !enabled(&state) {
        return Err(AppError::ServiceUnavailable("La construcción por push todavía no está habilitada.".into()));
    }
    let push: Push = serde_json::from_slice(&body)
        .map_err(|_| AppError::BadRequest("Evento push de GitHub no válido.".into()))?;
    let Some(branch) = push.git_ref.strip_prefix("refs/heads/").filter(|b| !b.is_empty()) else {
        return Ok(StatusCode::NO_CONTENT);
    };
    if push.deleted || push.after == "0000000000000000000000000000000000000000" {
        return Ok(StatusCode::NO_CONTENT);
    }
    if !crate::ci_clients::valid_github_name(&push.repository.full_name)
        || push.after.len() != 40 || !push.after.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::BadRequest("Repositorio o commit del push no válido.".into()));
    }
    let repo = format!("https://github.com/{}", push.repository.full_name);
    sqlx::query("INSERT INTO ci_push_notifications(project_id, signal, next_poll_at)
        SELECT p.id, $3, now() FROM projects p WHERE lower(p.repo_url)=lower($1) AND p.branch=$2
          AND p.ci_managed AND p.status!='deleted' AND p.deletion_requested_at IS NULL
          AND NOT EXISTS (SELECT 1 FROM cd_targets t WHERE t.project_id=p.id AND t.pilot_pipeline_ready IS NOT NULL)
        ON CONFLICT(project_id) DO UPDATE SET signal=EXCLUDED.signal,next_poll_at=EXCLUDED.next_poll_at")
        .bind(repo).bind(branch).bind(Uuid::new_v4()).execute(&state.db).await?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(FromRow)]
struct Notification {
    project_id: Uuid,
    signal: Uuid,
    user_id: Uuid,
    repo_url: String,
    branch: String,
    source_commit: Option<String>,
}

pub(super) async fn queue_latest(state: &AppState) -> AppResult<()> {
    if !enabled(state) { return Ok(()); }
    let Some(notice) = sqlx::query_as::<_, Notification>(
        "SELECT n.project_id,n.signal,p.user_id,p.repo_url,p.branch,p.source_commit FROM ci_push_notifications n
         JOIN projects p ON p.id=n.project_id WHERE n.next_poll_at<=now() AND p.ci_managed
         AND p.status!='deleted' AND p.deletion_requested_at IS NULL
         AND NOT EXISTS(SELECT 1 FROM ci_runs c WHERE c.project_id=p.id AND c.completed_at IS NULL)
         ORDER BY n.next_poll_at,p.id LIMIT 1")
        .fetch_optional(&state.db).await? else { return Ok(()) };
    // A delayed or replayed notification always re-reads the actual branch head.
    let sha = github::validate_project_source(state, notice.user_id, &notice.repo_url, &notice.branch).await;
    let Ok((sha, _)) = sha else {
        sqlx::query("UPDATE ci_push_notifications SET next_poll_at=now()+interval '1 minute' WHERE project_id=$1 AND signal=$2")
            .bind(notice.project_id).bind(notice.signal).execute(&state.db).await?;
        return Ok(());
    };
    let sha = sha.to_ascii_lowercase();
    let mut tx = state.db.begin().await?;
    let locked: Option<Uuid> = sqlx::query_scalar("SELECT p.id FROM projects p WHERE p.id=$1 AND p.user_id=$2
        AND p.repo_url=$3 AND p.branch=$4 AND p.source_commit IS NOT DISTINCT FROM $5 AND p.ci_managed
        AND p.status!='deleted' AND p.deletion_requested_at IS NULL
        AND NOT EXISTS(SELECT 1 FROM cd_targets t WHERE t.project_id=p.id AND t.pilot_pipeline_ready IS NOT NULL)
        FOR UPDATE")
        .bind(notice.project_id).bind(notice.user_id).bind(&notice.repo_url).bind(&notice.branch).bind(&notice.source_commit)
        .fetch_optional(&mut *tx).await?;
    if locked.is_none() { return Ok(()); }
    let active: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ci_runs WHERE project_id=$1 AND completed_at IS NULL)")
        .bind(notice.project_id).fetch_one(&mut *tx).await?;
    if active { return Ok(()); }
    let signal = sqlx::query("DELETE FROM ci_push_notifications WHERE project_id=$1 AND signal=$2")
        .bind(notice.project_id).bind(notice.signal).execute(&mut *tx).await?;
    if signal.rows_affected() == 0 { return Ok(()); }
    if notice.source_commit.as_deref() != Some(sha.as_str()) {
        super::enqueue(&mut tx, &state.config.ci, notice.project_id, &notice.repo_url, &notice.branch, &sha).await?;
        sqlx::query("UPDATE projects SET source_commit=$2,updated_at=now() WHERE id=$1")
            .bind(notice.project_id).bind(sha).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_github_vector_raw_body_and_single_signature() {
        let mut headers = HeaderMap::new();
        let signature = "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17".parse().unwrap();
        headers.insert("x-hub-signature-256", signature);
        let secret = b"It's a Secret to Everybody";
        assert!(verified(secret, &headers, b"Hello, World!"));
        assert!(!verified(secret, &headers, b"Hello, World!\n"));
        assert!(!verified(b"wrong", &headers, b"Hello, World!"));
        headers.append("x-hub-signature-256", "sha256=malformed".parse().unwrap());
        assert!(!verified(secret, &headers, b"Hello, World!"));
    }
}
