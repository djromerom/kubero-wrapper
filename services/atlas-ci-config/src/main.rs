#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = atlas_ci_config::config::Config::from_env()?;
    let listen = config.listen;
    let app = atlas_ci_config::router(config)?;
    if std::env::args().any(|arg| arg == "--check-config") {
        println!("Configuration valid offline; no network calls or CI activation.");
        return Ok(());
    }
    let listener = tokio::net::TcpListener::bind(listen).await?;
    println!("atlas-ci-config listening; protected publication remains disabled");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
