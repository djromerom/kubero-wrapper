//! One-shot private deployment using the Wrapper's OCI reader and Kubero client.

use crate::ci_clients::{CiConfig, ImageDigests, RegistryReader};
use crate::kubero_client::{
    cd::{AppTarget, Image, PipelinePhase, PipelineTarget, ProvisioningScope},
    KuberoClient,
};
use anyhow::{bail, ensure, Context};

const PIPELINE: &str = "atlas-cd-prueba-arm64";
const PHASE: &str = "production";
const APP: &str = "prueba-arm64";
pub(crate) const REPOSITORY: &str = "10.10.10.10:5000/atlas/cronometro";
const INDEX: &str = "sha256:fc31b57278ec07c9494974f60328d4685bd6936bfff892077e0616cc16563655";
const MANIFEST: &str = "sha256:aa8ba2e42fec97e0f5343be613735d100abd03f5155debe1a40b613ce3f658c9";
const CONFIG: &str = "sha256:1c2edac7f8a06659b49c6a660f97d5ee700991be55b5dcf74b9f5207e9169c21";
const CONTEXT: &str = "inClusterContext";
pub const PULL_SECRET: &str = "atlas-cd-private-pull";
pub const SERVICE_ACCOUNT: &str = "atlas-cd-private-app";

pub fn is_target(target: &AppTarget<'_>) -> bool {
    target.pipeline == PIPELINE
        && target.phase == PHASE
        && target.name == APP
        && target.repository == REPOSITORY
}

pub(crate) async fn verify_registry(reader: &RegistryReader) -> anyhow::Result<ImageDigests> {
    let digests = reader
        .resolve("atlas/cronometro", INDEX)
        .await
        .map_err(|error| anyhow::anyhow!("No se pudo verificar la imagen del NAS: {error:?}"))?;
    ensure!(
        digests.root == INDEX && digests.manifest == MANIFEST && digests.config == CONFIG,
        "El NAS devolvió una imagen distinta del piloto autorizado"
    );
    Ok(digests)
}

pub async fn run(action: Option<&str>) -> anyhow::Result<()> {
    let Some(action @ ("verify" | "prepare" | "deploy")) = action else {
        bail!("Uso: kubero-wrapper --private-cd-pilot verify|prepare|deploy");
    };
    let ci = CiConfig::from_env()?;
    ensure!(
        !ci.enabled && !ci.central_ready && !ci.allow_http_loopback
            && std::env::var("ATLAS_CD_ENABLED").as_deref() != Ok("true")
            && ci.registry_url == "https://10.10.10.10:5000",
        "El piloto privado requiere CI/CD global apagado y Registry NAS por HTTPS"
    );
    verify_registry(&RegistryReader::new(&ci)?).await?;
    println!("registry_verified={MANIFEST} platform=linux/arm64");
    if action == "verify" {
        return Ok(());
    }

    let team = std::env::var("ATLAS_PRIVATE_CD_TEAM").context("Falta el equipo Kubero del piloto")?;
    let phases = [PipelinePhase { name: PHASE, context: CONTEXT }];
    let pipeline = PipelineTarget {
        name: PIPELINE,
        domain: "atlas-cd-prueba-arm64.invalid",
        team: &team,
        phases: &phases,
    };
    let client = KuberoClient::from_env()?.context("Falta la cuenta Kubero del piloto")?;
    if action == "prepare" {
        client.create_pipeline(&pipeline).await?;
        println!("pipeline_created={PIPELINE} context={CONTEXT}");
        return Ok(());
    }

    client.confirm_pipeline(&pipeline).await?;
    let port: u16 = std::env::var("ATLAS_PRIVATE_CD_APP_PORT")
        .context("Falta el puerto del contenedor de prueba")?
        .parse()
        .context("Puerto del contenedor inválido")?;
    let target = AppTarget { pipeline: PIPELINE, phase: PHASE, name: APP, repository: REPOSITORY };
    let scope = ProvisioningScope { team: &team, context: CONTEXT };
    let use_pull_secret = match std::env::var("ATLAS_PRIVATE_CD_PULL_SECRET").as_deref() {
        Ok("false") => false,
        Ok("true") => true,
        _ => bail!("Falta seleccionar el acceso de descarga del piloto"),
    };
    let image = Image::PrivatePilotDigest { digest: MANIFEST, use_pull_secret };
    let app = client.create_image_application(&target, &scope, image, port).await?;
    println!("kuberoapp_created={PIPELINE}-{PHASE}/{APP} uid={}", app.uid());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_digest_cannot_target_the_running_pilot_or_another_repository() {
        let mut target = AppTarget { pipeline: PIPELINE, phase: PHASE, name: APP, repository: REPOSITORY };
        let image = Image::PrivatePilotDigest { digest: MANIFEST, use_pull_secret: false };
        let (repository, tag) = image.fields(&target).unwrap();
        assert_eq!(format!("{repository}:{tag}"), format!("{REPOSITORY}@{MANIFEST}"));
        target.repository = "10.10.10.10:5000/atlas/backend";
        assert!(image.fields(&target).is_err());
        target.repository = REPOSITORY;
        target.pipeline = "atlas-cd-piloto";
        target.name = "piloto-cd";
        assert!(image.fields(&target).is_err());
    }
}
