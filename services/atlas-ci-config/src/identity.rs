use chrono::{DateTime, Utc};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Deserialize)]
pub struct Request {
    pub repo: Repository,
    pub pipeline: Pipeline,
    // Other Woodpecker fields, including configuration/netrc, are ignored, never forwarded.
}
#[derive(Deserialize)]
pub struct Repository {
    pub id: i64,
    pub full_name: String,
    pub forge_url: String,
}
#[derive(Deserialize)]
pub struct Pipeline {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub number: i64,
    pub author: String,
    pub branch: String,
    pub commit: String,
    pub event: String,
    pub message: String,
}
#[derive(Deserialize)]
pub struct Authorization {
    pub contract_version: u32,
    pub purpose: String,
    pub run_id: Uuid,
    pub project_id: Uuid,
    pub repo_url: String,
    pub branch: String,
    pub commit_sha: String,
    pub woodpecker_repo_id: i64,
    pub pipeline_id: Option<i64>,
    pub pipeline_number: Option<i64>,
    pub event: String,
    pub expected_author: String,
    pub expected_message: String,
    pub woodpecker_url: String,
    pub registry: String,
    pub image_repository: String,
    pub image_tag: String,
    pub platform: String,
    pub expires_at: DateTime<Utc>,
}

impl Request {
    pub fn run_id(&self) -> Option<Uuid> {
        let p = &self.pipeline;
        if p.event != "manual" {
            return None;
        }
        let suffix = format!(" @ {}", p.branch);
        let raw = p
            .message
            .strip_prefix("MANUAL: atlas:")?
            .strip_suffix(&suffix)?;
        let id = Uuid::parse_str(raw).ok()?;
        (id.to_string() == raw).then_some(id)
    }
}

/// Bind two authenticated statements. Ownership/quotas/GitHub/status decisions stay in Wrapper.
pub fn matches(request: &Request, a: &Authorization, woodpecker: &str, now: DateTime<Utc>) -> bool {
    let p = &request.pipeline;
    let canonical_repo = format!("https://github.com/{}", request.repo.full_name);
    let valid_name = request.repo.full_name.split('/').count() == 2
        && request.repo.full_name.split('/').all(|s| {
            !s.is_empty()
                && s != "."
                && s != ".."
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        });
    let safe_branch =
        !a.branch.is_empty() && a.branch.len() <= 255 && !a.branch.chars().any(char::is_control);
    let sha = a.commit_sha.len() == 40
        && a.commit_sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let image_repo = !a.image_repository.is_empty()
        && a.image_repository.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b))
        });
    let bound_ids = match (a.pipeline_id, a.pipeline_number) {
        (None, None) => p.id >= 0 && p.number >= 0, // Woodpecker can fetch configuration before storing IDs.
        (Some(id), Some(number)) => id > 0 && number > 0 && p.id == id && p.number == number,
        _ => false,
    };
    a.contract_version == 2
        && a.purpose == "configuration"
        && a.expires_at > now
        && request.run_id() == Some(a.run_id)
        && a.woodpecker_url == woodpecker
        && request.repo.id > 0
        && request.repo.id == a.woodpecker_repo_id
        && valid_name
        && request.repo.forge_url.eq_ignore_ascii_case(&canonical_repo)
        && a.repo_url.eq_ignore_ascii_case(&canonical_repo)
        && !a.expected_author.is_empty()
        && p.author == a.expected_author
        && safe_branch
        && p.branch == a.branch
        && sha
        && p.commit == a.commit_sha
        && a.event == "manual"
        && p.event == a.event
        && p.message == a.expected_message
        && a.expected_message == format!("MANUAL: atlas:{} @ {}", a.run_id, a.branch)
        && bound_ids
        && a.platform == "linux/arm64"
        && a.image_tag == a.run_id.to_string()
        && image_repo
        && a.image_repository.ends_with(&format!("/{}", a.project_id))
        && crate::config::https_origin(&a.registry).is_ok()
}
