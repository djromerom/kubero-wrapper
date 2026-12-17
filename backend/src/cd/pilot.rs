use super::*;
use crate::kubero_client::cd::{repository, PipelinePhase, PipelineTarget};
use axum::body::Bytes;
use sqlx::PgPool;

pub(super) const HOST: &str = "piloto-cd.atlasfy.site";
const PIPELINE: &str = "atlas-cd-piloto";
const PHASE: &str = "production";
const APP: &str = "piloto-cd";
const NAS: &str = "10.10.10.10:5000";

pub(crate) fn is_pilot_target(target: &AppTarget<'_>) -> bool {
    target.pipeline == PIPELINE && target.phase == PHASE && target.name == APP
}

#[derive(Clone)]
pub struct Pilot {
    project: Uuid,
    repository: String,
    digest: String,
}

impl Pilot {
    pub fn from_env(cd: &CdConfig, ci: &CiConfig) -> anyhow::Result<Option<Self>> {
        let project = std::env::var("ATLAS_CD_PILOT_PROJECT").unwrap_or_default();
        let image = std::env::var("ATLAS_CD_PILOT_IMAGE").unwrap_or_default();
        if project.is_empty() && image.is_empty() {
            return Ok(None);
        }
        Self::validate(&project, &image, cd, ci).map(Some)
    }

    pub(super) fn validate(
        project: &str,
        image: &str,
        cd: &CdConfig,
        ci: &CiConfig,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(
            !cd.enabled && !ci.enabled && !ci.central_ready,
            "El piloto exige CI y CD global apagados"
        );
        anyhow::ensure!(
            ci.registry_url == format!("https://{NAS}")
                && cd.pipeline == PIPELINE
                && cd.phase == PHASE
                && !cd.team.is_empty()
                && !cd.context.is_empty()
                && !cd.pull_secret.is_empty(),
            "Destino piloto incompleto"
        );
        let (repo, digest) = image
            .split_once('@')
            .ok_or_else(|| anyhow::anyhow!("El piloto requiere digest OCI"))?;
        anyhow::ensure!(
            repository(repo) && repo.starts_with(&format!("{NAS}/atlas/")) && valid_digest(digest),
            "Imagen piloto no permitida"
        );
        Ok(Self {
            project: Uuid::parse_str(project)?,
            repository: repo.into(),
            digest: digest.into(),
        })
    }

    fn reference(&self) -> String {
        format!("{}@{}", self.repository, self.digest)
    }
    fn registry_path(&self) -> &str {
        self.repository.split_once('/').unwrap().1
    }

    pub(super) async fn tick(&self, state: &AppState) -> AppResult<bool> {
        let mut tx = state.db.begin().await?;
        let Some(source) = lock_project(&mut tx, self.project).await? else {
            return Ok(false);
        };
        let Some(dep) = sqlx::query_as::<_, Deployment>(
            "SELECT * FROM cd_deployments WHERE project_id=$1 AND source='nas_pilot'
            AND status IN ('queued','applying','verifying','ready') AND next_poll_at<=now() FOR UPDATE",
        )
        .bind(self.project)
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(false);
        };
        if dep.image_reference.as_deref() != Some(&self.reference())
            || dep.image_digest.as_ref() != Some(&self.digest)
        {
            save(
                &mut tx,
                dep.id,
                "blocked",
                "La imagen autorizada del piloto cambió.",
            )
            .await?;
        } else if dep.status == "queued" {
            save(&mut tx, dep.id, "applying", "Preparando el piloto NAS.").await?;
            tx.commit().await?;
            // A recovered 'applying' row is observation-only. Only this claimant may send.
            let mut claimed = state.db.begin().await?;
            if let Some(source) = lock_project(&mut claimed, self.project).await? {
                if sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM cd_deployments WHERE id=$1 AND status='applying')",
                )
                .bind(dep.id)
                .fetch_one(&mut *claimed)
                .await?
                {
                    self.apply(state, &mut claimed, &source, &dep, true).await?;
                }
            }
            claimed.commit().await?;
            return Ok(true);
        } else {
            self.apply(state, &mut tx, &source, &dep, false).await?;
        }
        tx.commit().await?;
        Ok(true)
    }

    async fn apply(
        &self,
        state: &AppState,
        db: &mut PgConnection,
        source: &Source,
        dep: &Deployment,
        dispatch: bool,
    ) -> AppResult<()> {
        if !reservation(db, self, &state.config.cd)
            .await?
            .unwrap_or(false)
        {
            return save(
                db,
                dep.id,
                "blocked",
                "El destino piloto no está confirmado.",
            )
            .await;
        }
        apply_verified_image(
            state,
            db,
            source,
            dep,
            &self.repository,
            self.registry_path(),
            APP,
            dispatch,
        )
        .await
    }
}

async fn lock_project(db: &mut PgConnection, id: Uuid) -> AppResult<Option<Source>> {
    Ok(sqlx::query_as("SELECT repo_url,branch,source_commit,deployment_config,domain FROM projects
        WHERE id=$1 AND ci_managed AND status='pending' AND deletion_requested_at IS NULL
        AND kubero_app IS NULL AND kubero_pipeline IS NULL AND lower(slug)!='cronometro'
        AND (domain IS NULL OR domain=$2)
        AND NOT EXISTS(SELECT 1 FROM ci_runs WHERE project_id=$1 AND status='published')
        AND NOT EXISTS(SELECT 1 FROM builds WHERE project_id=$1)
        AND NOT EXISTS(SELECT 1 FROM cd_deployments WHERE project_id=$1 AND source='ci') FOR UPDATE")
        .bind(id).bind(HOST).fetch_optional(db).await?)
}

async fn reservation(db: &mut PgConnection, p: &Pilot, cd: &CdConfig) -> AppResult<Option<bool>> {
    let row = sqlx::query_as::<_,(Option<bool>,bool)>("SELECT pilot_pipeline_ready,
        pipeline=$2 AND phase=$3 AND app_name=$4 AND repository=$5 AND team=$6 AND context=$7 FROM cd_targets WHERE project_id=$1")
        .bind(p.project).bind(PIPELINE).bind(PHASE).bind(APP).bind(&p.repository).bind(&cd.team).bind(&cd.context).fetch_optional(db).await?;
    match row {
        None => Ok(None),
        Some((Some(ready), true)) => Ok(Some(ready)),
        _ => Err(AppError::Conflict(
            "El proyecto ya tiene otro destino.".into(),
        )),
    }
}

async fn authorized<'a>(
    state: &'a AppState,
    id: Uuid,
    user: &AuthUser,
    body: &Bytes,
) -> AppResult<&'a Pilot> {
    let p = state
        .config
        .cd
        .pilot
        .as_ref()
        .ok_or_else(|| AppError::ServiceUnavailable("Piloto deshabilitado.".into()))?;
    if id != p.project {
        return Err(AppError::NotFound);
    }
    if !user.is_admin() || !current_admin(&state.db, user.id).await? {
        return Err(AppError::Forbidden);
    }
    if !body.is_empty() {
        return Err(AppError::BadRequest(
            "Esta operación no acepta parámetros en el cuerpo.".into(),
        ));
    }
    Ok(p)
}
async fn current_admin(db: &PgPool, id: Uuid) -> AppResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id=$1 AND role IN ('admin', 'atlas'))")
            .bind(id)
            .fetch_one(db)
            .await?,
    )
}

pub async fn pipeline(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> AppResult<StatusCode> {
    let p = authorized(&state, id, &user, &body).await?;
    let cd = &state.config.cd;
    let client = state
        .kubero
        .as_ref()
        .ok_or_else(|| AppError::ServiceUnavailable("Falta la cuenta Kubero.".into()))?;
    let mut tx = state.db.begin().await?;
    let source = lock_project(&mut tx, id).await?.ok_or(AppError::NotFound)?;
    let reserved = reservation(&mut tx, p, cd).await?;
    let exists = client.pipeline_exists(PIPELINE).await?;
    if reserved.is_none() && (source.domain.is_some() || exists) {
        return Err(AppError::Conflict(
            "El proyecto o el nombre de pipeline ya está ocupado.".into(),
        ));
    }
    let (receipt, recent) = if reserved.is_some() {
        sqlx::query_as::<_, (Uuid, bool)>(
            "SELECT pilot_reservation, COALESCE(pilot_sent_at > now()-interval '1 minute',false)
            FROM cd_targets WHERE project_id=$1",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?
    } else {
        let receipt = Uuid::new_v4();
        sqlx::query("INSERT INTO cd_targets(project_id,pipeline,phase,context,team,app_name,repository,pilot_pipeline_ready,pilot_reservation)
            VALUES($1,$2,$3,$4,$5,$6,$7,false,$8)").bind(id).bind(PIPELINE).bind(PHASE).bind(&cd.context).bind(&cd.team)
            .bind(APP).bind(&p.repository).bind(receipt).execute(&mut *tx).await?;
        (receipt, false)
    };
    // The pipeline chart provisions a namespace. This reserved default domain is
    // a readback marker. The application's explicit Ingress has its own fixed host.
    let domain = format!("r-{}.atlasfy.site", receipt.simple());
    let phases = [PipelinePhase {
        name: PHASE,
        context: &cd.context,
    }];
    let target = PipelineTarget {
        name: PIPELINE,
        domain: &domain,
        team: &cd.team,
        phases: &phases,
    };
    if exists {
        client.confirm_pipeline(&target).await?;
        sqlx::query("UPDATE cd_targets SET pilot_pipeline_ready=true WHERE project_id=$1 AND pilot_reservation=$2")
            .bind(id).bind(receipt).execute(&mut *tx).await?;
        tx.commit().await?;
        return Ok(StatusCode::OK);
    }
    if reserved == Some(true) || recent {
        return Err(AppError::Conflict(
            "Pipeline ausente o escritura aún pendiente; vuelve a consultar antes de reintentar."
                .into(),
        ));
    }
    // Only a new, explicit admin request after fresh inventory and the cooldown
    // may retry a missing create. The Kubernetes name and receipt stay unchanged.
    sqlx::query("UPDATE cd_targets SET pilot_sent_at=clock_timestamp() WHERE project_id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    client.create_pipeline(&target).await?;
    sqlx::query("UPDATE cd_targets SET pilot_pipeline_ready=true WHERE project_id=$1 AND pilot_reservation=$2")
        .bind(id).bind(receipt).execute(&state.db).await?;
    Ok(StatusCode::CREATED)
}

pub async fn deploy(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> AppResult<StatusCode> {
    let p = authorized(&state, id, &user, &body).await?;
    let mut tx = state.db.begin().await?;
    lock_project(&mut tx, id).await?.ok_or(AppError::NotFound)?;
    if reservation(&mut tx, p, &state.config.cd).await? != Some(true) {
        return Err(AppError::Conflict(
            "Primero prepara el pipeline del piloto.".into(),
        ));
    }
    let receipt: Uuid =
        sqlx::query_scalar("SELECT pilot_reservation FROM cd_targets WHERE project_id=$1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    let domain = format!("r-{}.atlasfy.site", receipt.simple());
    let cd = &state.config.cd;
    let phases = [PipelinePhase {
        name: PHASE,
        context: &cd.context,
    }];
    state
        .kubero
        .as_ref()
        .ok_or_else(|| AppError::ServiceUnavailable("Falta la cuenta Kubero.".into()))?
        .confirm_pipeline(&PipelineTarget {
            name: PIPELINE,
            domain: &domain,
            team: &cd.team,
            phases: &phases,
        })
        .await?;
    let previous=sqlx::query_as::<_,Deployment>("SELECT * FROM cd_deployments WHERE project_id=$1 AND source='nas_pilot' ORDER BY attempt DESC LIMIT 1")
        .bind(id).fetch_optional(&mut *tx).await?;
    let mut number = 1;
    if let Some(previous) = previous {
        if previous.image_reference.as_ref() != Some(&p.reference()) {
            return Err(AppError::Conflict(
                "El piloto ya está vinculado a otra imagen.".into(),
            ));
        }
        if !matches!(previous.status.as_str(), "blocked" | "failed") {
            return Ok(StatusCode::OK);
        }
        number = previous.attempt + 1;
    }
    let observer = state.cd_observer.as_ref().ok_or_else(|| {
        AppError::ServiceUnavailable("Falta configurar el observador o la CA del NAS.".into())
    })?;
    observer
        .resolve_image(p.registry_path(), &p.digest)
        .await
        .map_err(|_| {
            AppError::ServiceUnavailable(
                "NAS no confirmó el digest y la configuración Linux/ARM64.".into(),
            )
        })?;
    sqlx::query("INSERT INTO cd_deployments(project_id,source,requested_by,attempt,status,image_reference,image_digest)
        VALUES($1,'nas_pilot',$2,$3,'queued',$4,$5)").bind(id).bind(user.id).bind(number).bind(p.reference()).bind(&p.digest).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(StatusCode::ACCEPTED)
}
