//! CD owns its own history. The CI publication is only ever read.
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Extension, Json,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    ci::{self, CiRun},
    ci_clients::{valid_digest, CiConfig, RemoteError},
    error::{AppError, AppResult},
    kubero_client::{
        cd::{AppTarget, Exposure, Image, ProvisioningScope},
        KuberoClient,
    },
    models::DeploymentConfig,
    routes::AppState,
};

pub mod pilot;
#[cfg(test)]
mod tests;
pub mod verify;
use verify::Verdict;

#[derive(Clone, Default)]
pub struct CdConfig {
    pub pilot: Option<pilot::Pilot>,
    pub enabled: bool,
    pub ci_project: Option<Uuid>,
    pub all_projects: bool,
    pub pinning_validated: bool,
    pub ingress_validated: bool,
    pub pull_secret: String,
    pub pipeline: String,
    pub phase: String,
    pub context: String,
    pub team: String,
    pub https_proxy: String,
}
impl CdConfig {
    pub fn from_env() -> anyhow::Result<Self> {
        let var = |k| std::env::var(k).unwrap_or_default();
        let project = var("ATLAS_CD_CI_PROJECT");
        let ci_project = (!project.is_empty()).then(|| Uuid::parse_str(&project)).transpose()
            .map_err(|_| anyhow::anyhow!("ATLAS_CD_CI_PROJECT debe ser un UUID válido"))?;
        Ok(Self {
            pilot: None,
            enabled: var("ATLAS_CD_ENABLED") == "true",
            ci_project,
            all_projects: var("ATLAS_CD_ALL_PROJECTS") == "true",
            pinning_validated: var("ATLAS_CD_DIGEST_PINNING_VALIDATED") == "true",
            ingress_validated: var("ATLAS_CD_INGRESS_VALIDATED") == "true",
            pull_secret: var("ATLAS_CD_PULL_SECRET"),
            pipeline: var("ATLAS_CD_KUBERO_PIPELINE"),
            phase: var("ATLAS_CD_KUBERO_PHASE"),
            context: var("ATLAS_CD_KUBERO_CONTEXT"),
            team: var("ATLAS_CD_KUBERO_TEAM"),
            https_proxy: var("ATLAS_CD_HTTPS_PROXY"),
        })
    }

    fn allows_project(&self, id: Uuid) -> bool {
        self.ci_project.map_or(self.all_projects, |reserved| reserved == id)
    }
}

#[derive(FromRow, Serialize)]
struct Deployment {
    id: Uuid,
    project_id: Uuid,
    ci_run_id: Option<Uuid>,
    source: String,
    attempt: i32,
    status: String,
    commit_sha: Option<String>,
    image_reference: Option<String>,
    image_digest: Option<String>,
    message: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    started_at: Option<DateTime<Utc>>,
}

#[derive(FromRow)]
struct Binding {
    pipeline: String,
    phase: String,
    app_name: String,
    team: String,
    context: String,
    repository: String,
    app_uid: Option<String>,
}
impl Binding {
    fn target(&self) -> AppTarget<'_> {
        AppTarget {
            pipeline: &self.pipeline,
            phase: &self.phase,
            name: &self.app_name,
            repository: &self.repository,
        }
    }
    fn scope(&self) -> ProvisioningScope<'_> {
        ProvisioningScope {
            team: &self.team,
            context: &self.context,
        }
    }
}

const UNVERIFIED: &str = "Pendiente de verificar imageID, rollout y respuesta del host.";
const UNKNOWN: &str =
    "Resultado de escritura incierto. Atlas consultará el recurso antes de permitir otro intento.";

fn pinned_repository(run: &CiRun, config: &CiConfig) -> Option<String> {
    let digest = run.image_digest.as_deref()?;
    let submitted = run.submitted_at?;
    let completed = run.completed_at?;
    let expires = run.authorization_expires_at?;
    let repo = config.image_repository(run.project_id);
    let reference = config.image_reference(&repo, digest);
    if run.status != "published"
        || submitted > completed
        || completed >= expires
        || ![run.woodpecker_repo_id, run.pipeline_id, run.pipeline_number]
            .iter()
            .all(|id| id.is_some_and(|id| id > 0))
        || run.mode != config.mode
        || !matches!(run.mode.as_str(), "central" | "repository-test")
        || (run.mode == "repository-test" && run.repo_url != config.test_repository)
        || config.woodpecker_url.is_empty()
        || config.expected_author.is_empty()
        || config.registry_url.is_empty()
        || !ci::context_matches(run, config)
        || run.platform != "linux/arm64"
        || run.image_tag != run.id.to_string()
        || !valid_digest(digest)
        || run.image_reference.as_ref() != Some(&reference)
    {
        return None;
    }
    Some(reference.split_once('@')?.0.to_owned())
}

async fn require_registry_proof(state: &AppState, run: &CiRun) -> AppResult<()> {
    let observer = state.cd_observer.as_ref().ok_or_else(|| {
        AppError::ServiceUnavailable("Falta configurar el observador de CD.".into())
    })?;
    let (Some(repository), Some(digest)) =
        (run.image_repository.as_deref(), run.image_digest.as_deref())
    else {
        return Err(AppError::Conflict("Falta la referencia OCI autorizada.".into()));
    };
    match observer.resolve_image(repository, digest).await {
        Ok(proof) if proof.root == digest => Ok(()),
        Ok(_) | Err(RemoteError::Invalid) => Err(AppError::Conflict(
            "El Registry no acredita el digest publicado y un único manifiesto Linux/ARM64.".into(),
        )),
        Err(_) => Err(AppError::ServiceUnavailable(
            "El Registry no pudo confirmar la imagen publicada.".into(),
        )),
    }
}

async fn latest_ci(db: &mut PgConnection, project: Uuid) -> AppResult<CiRun> {
    sqlx::query_as("SELECT * FROM ci_runs WHERE project_id=$1 AND status='published' ORDER BY created_at DESC,id DESC LIMIT 1")
        .bind(project).fetch_optional(db).await?.ok_or_else(||AppError::Conflict("Aún no hay una imagen publicada por CI.".into()))
}

async fn attempt(db: &mut PgConnection, run: &CiRun) -> AppResult<Option<Deployment>> {
    Ok(sqlx::query_as(
        "SELECT * FROM cd_deployments WHERE ci_run_id=$1 ORDER BY attempt DESC LIMIT 1",
    )
    .bind(run.id)
    .fetch_optional(db)
    .await?)
}

// Called only while holding the project row lock. One durable row per manual
// retry; a poll/restart never increments the attempt number.
async fn enqueue(db: &mut PgConnection, run: &CiRun, number: i32) -> AppResult<()> {
    sqlx::query("UPDATE cd_deployments SET status='superseded',message='Hay una publicación CI posterior.',updated_at=now()
        WHERE project_id=$1 AND ci_run_id<>$2 AND status IN ('queued','applying','verifying','ready','blocked','failed')")
        .bind(run.project_id).bind(run.id).execute(&mut *db).await?;
    sqlx::query("INSERT INTO cd_deployments(project_id,ci_run_id,attempt,status,commit_sha,image_reference,image_digest)
        VALUES($1,$2,$3,'queued',$4,$5,$6)").bind(run.project_id).bind(run.id).bind(number)
        .bind(&run.commit_sha).bind(&run.image_reference).bind(&run.image_digest).execute(db).await?;
    Ok(())
}

async fn save(db: &mut PgConnection, id: Uuid, status: &str, message: &str) -> AppResult<()> {
    sqlx::query("UPDATE cd_deployments SET status=$2,message=$3,updated_at=clock_timestamp(),
        started_at=CASE WHEN $2='applying' THEN COALESCE(started_at,clock_timestamp()) ELSE started_at END,
        next_poll_at=clock_timestamp()+CASE WHEN $2='ready' THEN interval '1 minute' ELSE interval '15 seconds' END WHERE id=$1")
        .bind(id).bind(status).bind(message).execute(db).await?;
    Ok(())
}

pub async fn status(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Value>> {
    ci::authorize(&state, &user, id).await?;
    let (name, slug, domain): (String, String, Option<String>) =
        sqlx::query_as("SELECT name,slug,domain FROM projects WHERE id=$1")
            .bind(id)
            .fetch_one(&state.db)
            .await?;
    let latest: Option<Deployment> = sqlx::query_as(
        "SELECT d.* FROM cd_deployments d LEFT JOIN ci_runs c ON c.id=d.ci_run_id
        WHERE d.project_id=$1 ORDER BY COALESCE(c.created_at,d.created_at) DESC,c.id DESC,d.attempt DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    Ok(Json(
        json!({"project_id":id,"project_name":name,"slug":slug,"domain":domain,"cluster_configured":state.kubero.is_some(),
        "kubero_status":null,"events":[],"cd_enabled":state.config.cd.enabled,"deployment":latest}),
    ))
}

pub async fn retry(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
) -> AppResult<StatusCode> {
    ci::authorize(&state, &user, id).await?;
    if !state.config.cd.enabled {
        return Err(AppError::ServiceUnavailable(
            "CD está deshabilitado.".into(),
        ));
    }
    if !state.config.cd.allows_project(id) {
        return Err(AppError::Conflict("CD no está autorizado para este proyecto.".into()));
    }
    let mut tx = state.db.begin().await?;
    let source = lock_source(&mut tx, id).await?.ok_or(AppError::NotFound)?;
    if sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM cd_targets WHERE project_id=$1 AND pilot_pipeline_ready IS NOT NULL)").bind(id).fetch_one(&mut *tx).await? {
        return Err(AppError::Conflict("Destino reservado al piloto.".into()));
    }
    let run = latest_ci(&mut tx, id).await?;
    if !source.matches(&run) {
        return Err(AppError::Conflict(
            "La publicación ya no corresponde al proyecto.".into(),
        ));
    }
    if pinned_repository(&run, &state.config.ci).is_none() {
        return Err(AppError::Conflict(
            "La ejecución CI no acredita una publicación ARM64 autorizada.".into(),
        ));
    }
    let number = match attempt(&mut tx, &run).await? {
        None => 1,
        Some(d) if matches!(d.status.as_str(), "failed" | "blocked") => d.attempt + 1,
        Some(d) if matches!(d.status.as_str(), "queued" | "applying" | "verifying" | "ready") => {
            return Ok(StatusCode::ACCEPTED)
        }
        _ => {
            return Err(AppError::Conflict(
                "Este despliegue no admite reintento.".into(),
            ))
        }
    };
    require_registry_proof(&state, &run).await?;
    enqueue(&mut tx, &run, number).await?;
    tx.commit().await?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(FromRow)]
struct Source {
    repo_url: String,
    branch: String,
    source_commit: Option<String>,
    deployment_config: Value,
    domain: Option<String>,
}
impl Source {
    fn matches(&self, run: &CiRun) -> bool {
        self.repo_url == run.repo_url
            && self.branch == run.branch
            && self.source_commit.as_ref() == Some(&run.commit_sha)
    }
}

impl Deployment {
    fn matches_publication(&self, run: &CiRun) -> bool {
        self.source == "ci"
            && self.project_id == run.project_id
            && self.ci_run_id == Some(run.id)
            && self.image_digest == run.image_digest
            && self.image_reference == run.image_reference
            && self.commit_sha.as_ref() == Some(&run.commit_sha)
    }
}
async fn lock_source(db: &mut PgConnection, id: Uuid) -> AppResult<Option<Source>> {
    Ok(sqlx::query_as("SELECT repo_url,branch,source_commit,deployment_config,domain FROM projects WHERE id=$1 AND ci_managed
        AND status!='deleted' AND deletion_requested_at IS NULL FOR UPDATE").bind(id).fetch_optional(db).await?)
}

pub fn start_worker(state: AppState) {
    if !state.config.cd.enabled && state.config.cd.pilot.is_none() {
        return;
    }
    tokio::spawn(async move {
        loop {
            match tick(&state).await {
                Ok(true) => continue,
                Err(_) => tracing::warn!(
                    "CD reconciliation could not complete; will resume from persisted state"
                ),
                Ok(false) => {}
            }
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        }
    });
}

pub(super) async fn tick(state: &AppState) -> AppResult<bool> {
    if let Some(pilot) = &state.config.cd.pilot {
        return pilot.tick(state).await;
    }
    let config = &state.config.cd;
    if !config.enabled || (config.ci_project.is_none() && !config.all_projects) {
        return Ok(false);
    }
    let mut tx = state.db.begin().await?;
    // Order runs by creation and consider only the current source revision.
    let Some(project) = sqlx::query_scalar::<_, Uuid>("SELECT p.id FROM projects p
        JOIN LATERAL (SELECT id,created_at,repo_url,branch,commit_sha FROM ci_runs
            WHERE project_id=p.id AND status='published' ORDER BY created_at DESC,id DESC LIMIT 1) c ON true
        LEFT JOIN LATERAL (SELECT id,status,next_poll_at FROM cd_deployments WHERE ci_run_id=c.id ORDER BY attempt DESC LIMIT 1) d ON true
        WHERE ($1::uuid IS NULL OR p.id=$1) AND NOT EXISTS (SELECT 1 FROM cd_targets t WHERE t.project_id=p.id AND t.pilot_pipeline_ready IS NOT NULL)
        AND p.ci_managed AND p.status!='deleted' AND p.deletion_requested_at IS NULL
        AND c.repo_url=p.repo_url AND c.branch=p.branch AND c.commit_sha=p.source_commit
        AND ((d.id IS NULL AND (p.cd_next_check_run IS DISTINCT FROM c.id OR p.cd_next_check_at<=now()))
            OR (d.status IN ('queued','applying','verifying','ready') AND d.next_poll_at<=now()))
        ORDER BY COALESCE(d.next_poll_at,c.created_at),p.id LIMIT 1 FOR UPDATE OF p SKIP LOCKED")
        .bind(config.ci_project).fetch_optional(&mut *tx).await? else { return Ok(false) };
    let Some(source) = lock_source(&mut tx, project).await? else { return Ok(false) };
    let run = latest_ci(&mut tx, project).await?;
    let repository = pinned_repository(&run, &state.config.ci).filter(|_| source.matches(&run));
    let Some(dep) = attempt(&mut tx, &run).await? else {
        if repository.is_none() || require_registry_proof(state, &run).await.is_err() {
            // An invalid or temporarily unreachable publication cannot starve other projects.
            sqlx::query("UPDATE projects SET cd_next_check_run=$2,cd_next_check_at=now()+interval '1 minute' WHERE id=$1")
                .bind(project).bind(run.id).execute(&mut *tx).await?;
            tx.commit().await?;
            return Ok(false);
        }
        enqueue(&mut tx, &run, 1).await?;
        tx.commit().await?;
        return Ok(true);
    };
    if dep.status == "queued" {
        if let Some(repository) = repository.filter(|_| dep.matches_publication(&run)) {
            let c = &state.config.cd;
            if state.kubero.is_some()
                && c.pinning_validated
                && c.ingress_validated
                && state.cd_observer.is_some()
                && [&c.pipeline, &c.phase, &c.team, &c.context]
                    .iter()
                    .all(|s| !s.is_empty())
            {
                // Bind the destination durably before the first possible remote write.
                sqlx::query("INSERT INTO cd_targets(project_id,pipeline,phase,context,team,app_name,repository) VALUES($1,$2,$3,$4,$5,$6,$7)
                    ON CONFLICT(project_id) DO NOTHING").bind(project).bind(&c.pipeline).bind(&c.phase).bind(&c.context)
                    .bind(&c.team).bind(format!("atlas-{}",project.simple())).bind(repository).execute(&mut *tx).await?;
            }
        }
        // Commit intent BEFORE HTTP. Only this call receives permission to send;
        // another worker recovering 'applying' may only observe Kubero.
        save(
            &mut tx,
            dep.id,
            "applying",
            "Preparando la aplicación de la imagen publicada.",
        )
        .await?;
        tx.commit().await?;
        let mut locked = state.db.begin().await?;
        if let Some(source) = lock_source(&mut locked, project).await? {
            let current = latest_ci(&mut locked, project).await?;
            if current.id == run.id {
                if let Some(attempt) = attempt(&mut locked, &current)
                    .await?
                    .filter(|d| d.id == dep.id && d.status == "applying")
                {
                    reconcile(state, &mut locked, &source, &current, &attempt, true).await?;
                }
            }
        }
        locked.commit().await?;
    } else if matches!(dep.status.as_str(), "applying" | "verifying" | "ready") {
        // The candidate snapshot may predate another worker committing 'applying'.
        // Under the project lock, honor its newly scheduled observation time.
        let due: bool =
            sqlx::query_scalar("SELECT next_poll_at <= now() FROM cd_deployments WHERE id=$1")
                .bind(dep.id)
                .fetch_one(&mut *tx)
                .await?;
        if !due {
            return Ok(false);
        }
        reconcile(state, &mut tx, &source, &run, &dep, false).await?;
        tx.commit().await?;
    }
    Ok(true)
}

async fn reconcile(
    state: &AppState,
    db: &mut PgConnection,
    source: &Source,
    run: &CiRun,
    dep: &Deployment,
    dispatch: bool,
) -> AppResult<()> {
    if !source.matches(run) {
        return save(
            db,
            dep.id,
            "superseded",
            "El repositorio, la rama o el commit del proyecto cambió.",
        )
        .await;
    }
    let Some(repository) = pinned_repository(run, &state.config.ci)
        .filter(|_| dep.matches_publication(run)) else {
        return save(
            db,
            dep.id,
            "blocked",
            "La evidencia CI no confirma la referencia ARM64 del Registry asignado.",
        )
        .await;
    };
    apply_verified_image(
        state,
        db,
        source,
        dep,
        &repository,
        run.image_repository.as_deref().unwrap(),
        &format!("atlas-{}", run.project_id.simple()),
        dispatch,
    )
    .await
}

async fn apply_verified_image(
    state: &AppState,
    db: &mut PgConnection,
    source: &Source,
    dep: &Deployment,
    repository: &str,
    registry_path: &str,
    app_name: &str,
    dispatch: bool,
) -> AppResult<()> {
    let pilot = dep.source == "nas_pilot";
    let config = &state.config.cd;
    let Some(observer) = state
        .cd_observer
        .as_ref()
        .filter(|_| config.ingress_validated || pilot)
    else {
        return save(
            db,
            dep.id,
            "blocked",
            "Falta validar la ruta HTTPS, el Secret de pull y el observador del namespace.",
        )
        .await;
    };
    if !pilot && !config.pinning_validated {
        return save(
            db,
            dep.id,
            "blocked",
            "Falta validar el despliegue por digest en el operador Kubero instalado.",
        )
        .await;
    }
    let Some(client) = &state.kubero else {
        return save(
            db,
            dep.id,
            "blocked",
            "La cuenta de servicio Kubero no está configurada.",
        )
        .await;
    };
    if [
        &config.pipeline,
        &config.phase,
        &config.team,
        &config.context,
    ]
    .iter()
    .any(|s| s.is_empty())
    {
        return save(
            db,
            dep.id,
            "blocked",
            "Falta configurar el pipeline, fase, contexto o equipo CD.",
        )
        .await;
    }

    let Some(binding) =
        sqlx::query_as::<_, Binding>("SELECT * FROM cd_targets WHERE project_id=$1")
            .bind(dep.project_id)
            .fetch_optional(&mut *db)
            .await?
    else {
        return save(
            db,
            dep.id,
            "blocked",
            "No se encontró el destino registrado antes de aplicar.",
        )
        .await;
    };
    if binding.pipeline != config.pipeline
        || binding.phase != config.phase
        || binding.team != config.team
        || binding.context != config.context
        || binding.repository != repository
        || binding.app_name != app_name
    {
        return save(
            db,
            dep.id,
            "blocked",
            "El destino configurado difiere del vínculo persistido.",
        )
        .await;
    }

    let settings: DeploymentConfig = match serde_json::from_value(source.deployment_config.clone())
    {
        Ok(s) => s,
        Err(_) => {
            return save(
                db,
                dep.id,
                "blocked",
                "Configuración de proyecto no válida.",
            )
            .await
        }
    };
    if settings.validate().is_err()
        || settings.postgres
        || settings.redis
        || !settings.runtime_env.is_empty()
        || !settings.worker_command.is_empty()
        || !settings.migration_command.is_empty()
    {
        return save(
            db,
            dep.id,
            "blocked",
            "La configuración de ejecución requiere opciones aún no implementadas en CD.",
        )
        .await;
    }
    let Ok(web) = Exposure::new(dep.project_id, &config.pull_secret, settings.port) else {
        return save(
            db,
            dep.id,
            "blocked",
            "Falta el nombre válido del Secret de pull.",
        )
        .await;
    };
    let mut web = web;
    if pilot {
        web.host = pilot::HOST.into();
    }
    if source.domain.as_ref().is_some_and(|d| d != &web.host) {
        return save(
            db,
            dep.id,
            "blocked",
            "El proyecto ya tiene otro dominio asignado.",
        )
        .await;
    }
    let timed_out = dep
        .started_at
        .is_some_and(|t| Utc::now() - t > chrono::Duration::minutes(10));
    let Some(root) = dep.image_digest.as_deref().filter(|d| valid_digest(d)) else {
        return save(db, dep.id, "blocked", "Falta el digest OCI autorizado.").await;
    };
    let digests = match observer.resolve_image(registry_path, root).await {
        Ok(digests) => digests,
        Err(error) => {
            let (status, message) = match error {
                RemoteError::Invalid => ("blocked", "El Registry no acredita un único manifiesto Linux/ARM64 para el digest autorizado."),
                RemoteError::Rejected => ("blocked", "El lector del Registry carece de acceso."),
                _ if dispatch => ("blocked", "El Registry no confirmó la imagen antes del envío. Reintenta cuando esté disponible."),
                _ if timed_out && dep.status != "ready" => ("failed", "Venció el plazo sin verificar la imagen del Registry."),
                _ => (dep.status.as_str(), "Esperando el manifiesto OCI autorizado."),
            };
            return save(db, dep.id, status, message).await;
        }
    };
    let automatic_port = !pilot && settings.uses_image_port();
    if automatic_port {
        web.port = digests.exposed_tcp_port.unwrap_or(web.port);
    }
    let image = match dep.ci_run_id {
        Some(run) => Image::Published {
            run,
            digest: &digests.manifest,
        },
        None => Image::PilotDigest(&digests.manifest),
    };
    let result = observe_or_apply(client, &binding, image, &mut web, automatic_port, dispatch).await;
    let (status, message) = match result {
        Ok(Observation::Applied(uid)) => {
            sqlx::query("UPDATE cd_targets SET app_uid=$2 WHERE project_id=$1 AND (app_uid IS NULL OR app_uid=$2)")
                .bind(dep.project_id).bind(uid).execute(&mut *db).await?;
            ("verifying", UNVERIFIED)
        }
        Ok(Observation::Inspect { pinned, version }) if !timed_out || dep.status == "ready" => {
            match observer
                .verify(&binding, &digests, &pinned, &web, &settings.health_path)
                .await
            {
                Verdict::Available => {
                    // Kubero may have accepted an external edit while the public
                    // probe was in flight. Bind success to the same CR version.
                    let current = client
                        .application(&binding.target(), binding.app_uid.as_deref().unwrap())
                        .await;
                    if !current.is_ok_and(|app| app.version() == version) {
                        return save(
                            db,
                            dep.id,
                            "verifying",
                            "La versión de Kubero cambió o no se pudo confirmar tras la sonda.",
                        )
                        .await;
                    }
                    sqlx::query("UPDATE projects SET domain=$2 WHERE id=$1 AND domain IS NULL")
                        .bind(dep.project_id)
                        .bind(&web.host)
                        .execute(&mut *db)
                        .await?;
                    (
                        "available",
                        "Imagen ARM64, rollout, endpoints y respuesta HTTPS verificados.",
                    )
                }
                Verdict::Ready(m) => ("ready", m),
                Verdict::Pending(m) => ("verifying", m),
                Verdict::Blocked(m) => ("blocked", m),
                Verdict::Failed(m) => ("failed", m),
            }
        }
        Ok(Observation::Missing) => (
            "blocked",
            "La escritura no está confirmada. Revisa el destino antes de solicitar otro intento.",
        ),
        Ok(Observation::Unbound) => (
            "blocked",
            "La aplicación ya existe sin un UID vinculado. Se requiere conciliación del operador.",
        ),
        Ok(Observation::Drift) => (
            "blocked",
            "La imagen observada difiere del digest solicitado. Se requiere conciliación.",
        ),
        Err(AppError::BadRequest(_) | AppError::Forbidden) => (
            "blocked",
            "El destino o los permisos de Kubero impiden aplicar el despliegue.",
        ),
        Err(AppError::Conflict(_)) if !dispatch => (
            "blocked",
            "La identidad o versión del recurso cambió. Se requiere conciliación.",
        ),
        Err(_) if dispatch => ("applying", UNKNOWN),
        Err(_) if !timed_out || dep.status == "ready" => (
            dep.status.as_str(),
            "Kubero no confirmó la observación. Se volverá a consultar.",
        ),
        _ => (
            "failed",
            "Venció el plazo sin verificar imagen, rollout y disponibilidad del servicio.",
        ),
    };
    save(db, dep.id, status, message).await
}

enum Observation {
    Applied(String),
    Inspect { pinned: String, version: String },
    Missing,
    Unbound,
    Drift,
}

async fn observe_or_apply(
    client: &KuberoClient,
    binding: &Binding,
    image: Image<'_>,
    web: &mut Exposure,
    keep_existing_port: bool,
    dispatch: bool,
) -> AppResult<Observation> {
    let target = binding.target();
    let (repository, tag) = image.fields(&target)?;
    let exists = client.scoped_app_exists(&target, &binding.scope()).await?;
    let Some(uid) = &binding.app_uid else {
        if exists {
            return Ok(Observation::Unbound);
        }
        if !dispatch {
            return Ok(Observation::Missing);
        }
        let app = client
            .create_application(&target, &binding.scope(), image, web.port, Some(web))
            .await?;
        return Ok(Observation::Applied(app.uid().into()));
    };
    if !exists {
        return Ok(Observation::Missing);
    }
    let app = client.application(&target, uid).await?;
    if matches!(image, Image::PilotDigest(_)) {
        let sa = &app.resource()["spec"]["serviceAccount"];
        if sa["create"] != false || sa["name"] != "atlas-cd-pilot-app" {
            return Ok(Observation::Drift);
        }
    }
    let spec = &app.resource()["spec"];
    if keep_existing_port {
        // The port on the UID-bound app was selected when its Service was created.
        web.port = spec["image"]["containerPort"].as_u64()
            .and_then(|port| u16::try_from(port).ok())
            .filter(|port| *port != 0)
            .ok_or_else(|| AppError::Conflict("No se pudo confirmar el puerto de la aplicación.".into()))?;
    }
    if spec["image"]["repository"] != repository
        || spec["image"]["tag"] != tag
        || !web.matches(spec)
    {
        if !dispatch {
            return Ok(Observation::Drift);
        }
        client
            .update_application(&target, uid, app.version(), image, Some(web))
            .await?;
        return Ok(Observation::Applied(uid.clone()));
    }
    Ok(Observation::Inspect {
        pinned: format!("{repository}:{tag}"),
        version: app.version().into(),
    })
}
