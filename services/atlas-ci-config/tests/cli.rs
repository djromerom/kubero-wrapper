use std::{
    fs,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn offline_preflight_loads_external_files_without_contacting_services() {
    let path = std::env::temp_dir().join(format!(
        "atlas-config-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&path).unwrap();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/woodpecker-3.18.json")).unwrap();
    fs::write(
        path.join("public.pem"),
        fixture["public_key"].as_str().unwrap(),
    )
    .unwrap();
    fs::write(
        path.join("token"),
        "external-fixture-token-with-at-least-32-characters\n",
    )
    .unwrap();
    let command = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_atlas-ci-config"));
        cmd.arg("--check-config")
            .env_clear()
            .env("ATLAS_WRAPPER_URL", "https://wrapper.invalid")
            .env("WOODPECKER_URL", "https://woodpecker.invalid")
            .env("WOODPECKER_PUBLIC_KEY_FILE", path.join("public.pem"))
            .env("ATLAS_CI_AUTHORIZATION_TOKEN_FILE", path.join("token"))
            .env(
                "ATLAS_CI_CHECKOUT_IMAGE",
                format!("example.invalid/git@sha256:{}", "a".repeat(64)),
            )
            .env(
                "ATLAS_CI_BUILDKIT_IMAGE",
                format!(
                    "example.invalid/buildkit-rootless@sha256:{}",
                    "b".repeat(64)
                ),
            );
        cmd
    };
    assert!(command().output().unwrap().status.success());
    for (name, value) in [
        ("ATLAS_WRAPPER_URL", "http://127.0.0.1:1"),
        ("ATLAS_CI_CHECKOUT_IMAGE", "alpine:latest"),
        ("ATLAS_CI_AUTHORIZATION_TOKEN", "inline-secret"),
    ] {
        let output = command().env(name, value).output().unwrap();
        assert!(!output.status.success());
        assert!(!String::from_utf8_lossy(&output.stderr).contains("inline-secret"));
    }
    for content in [
        b"short".to_vec(),
        vec![],
        vec![255],
        vec![b'a'; 65537],
        b"a\r\nheader-injection-value-with-32-characters".to_vec(),
    ] {
        fs::write(path.join("token"), content).unwrap();
        assert!(!command().output().unwrap().status.success());
    }
    fs::remove_file(path.join("public.pem")).unwrap();
    fs::remove_file(path.join("token")).unwrap();
    fs::remove_dir(path).unwrap();
}
