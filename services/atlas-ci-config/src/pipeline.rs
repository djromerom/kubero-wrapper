use crate::{config::Config, identity::Authorization};
use serde_json::{json, Value};

/// Entire workflow is managed. No source YAML, arbitrary settings or repository env is merged.
/// Publication intentionally fails closed until its separate protected service is implemented.
pub fn generate(config: &Config, a: &Authorization) -> Result<Value, serde_yaml::Error> {
    let workflow = json!({
        "when":[{"event":"manual"}],
        "labels":{"platform":"linux/arm64"},
        "skip_clone":true,
        "workspace":{"base":"/atlas","path":"source"},
        "steps":[
            {"name":"checkout-authorized-commit","image":config.checkout_image,"pull":true,"privileged":false,
             "environment":{"ATLAS_REPO_URL":a.repo_url,"ATLAS_COMMIT_SHA":a.commit_sha},
             "commands":[
                 "git init .",
                 "git remote add origin \"$${ATLAS_REPO_URL}\"",
                 "git -c protocol.file.allow=never fetch --depth=1 origin \"$${ATLAS_COMMIT_SHA}\"",
                 "git -c core.hooksPath=/dev/null checkout --detach FETCH_HEAD",
                 "test \"$$(git rev-parse HEAD)\" = \"$${ATLAS_COMMIT_SHA}\""
             ]},
            {"name":"build-arm64-oci","image":config.buildkit_image,"pull":true,"privileged":false,
             "depends_on":["checkout-authorized-commit"],
             "commands":[
                 "for f in compose.yaml compose.yml docker-compose.yaml docker-compose.yml; do if [ -f \"$$f\" ]; then echo 'Compose requires a managed multi-service build policy; refusing Dockerfile fallback'; exit 64; fi; done",
                 "test -f Dockerfile",
                 "mkdir -p /atlas/output",
                 "buildctl-daemonless.sh build --frontend dockerfile.v0 --local context=. --local dockerfile=. --opt platform=linux/arm64 --output type=oci,dest=/atlas/output/image.tar"
             ]},
            {"name":"publication-not-configured","image":config.checkout_image,"pull":true,"privileged":false,
             "depends_on":["build-arm64-oci"],
             "commands":["echo 'Protected publisher is not integrated; this run cannot report publication'; exit 78"]}
        ]
    });
    let yaml = serde_yaml::to_string(&workflow)?;
    Ok(json!({"configs":[{"name":"atlas-managed.yaml","data":yaml}]}))
}
