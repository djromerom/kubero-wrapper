pub mod config;
mod identity;
mod pipeline;
mod signature;
mod wrapper;

use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use config::Config;
use std::sync::Arc;

#[derive(Clone)]
struct App {
    config: Arc<Config>,
    wrapper: wrapper::Wrapper,
}

pub fn router(config: Config) -> anyhow::Result<Router> {
    let wrapper = wrapper::Wrapper::new(&config)?;
    Ok(Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route(signature::PATH, post(configuration))
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .layer(axum::middleware::from_fn(request_deadline))
        .with_state(App {
            config: Arc::new(config),
            wrapper,
        }))
}

async fn request_deadline(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    match tokio::time::timeout(std::time::Duration::from_secs(5), next.run(request)).await {
        Ok(response) => response,
        Err(_) => failure(StatusCode::REQUEST_TIMEOUT, "request_timeout"),
    }
}

fn failure(status: StatusCode, code: &'static str) -> Response {
    (
        status,
        [("cache-control", "no-store")],
        Json(serde_json::json!({"error":code})),
    )
        .into_response()
}

async fn configuration(
    State(app): State<App>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !signature::verify(
        &app.config.public_key,
        &method,
        &uri,
        &headers,
        &body,
        Utc::now().timestamp(),
    ) {
        return failure(StatusCode::UNAUTHORIZED, "invalid_signature");
    }
    let request: identity::Request = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(_) => return failure(StatusCode::BAD_REQUEST, "invalid_request"),
    };
    let Some(id) = request.run_id() else {
        return failure(StatusCode::FORBIDDEN, "identity_mismatch");
    };
    let grant = match app.wrapper.authorize(id).await {
        Ok(a) => a,
        Err(wrapper::Failure::Denied) => {
            return failure(StatusCode::FORBIDDEN, "authorization_denied")
        }
        Err(wrapper::Failure::Unavailable) => {
            return failure(StatusCode::SERVICE_UNAVAILABLE, "authorization_unavailable")
        }
    };
    if !identity::matches(&request, &grant, &app.config.woodpecker_url, Utc::now()) {
        return failure(StatusCode::FORBIDDEN, "identity_mismatch");
    }
    match pipeline::generate(&app.config, &grant) {
        Ok(value) => ([("cache-control", "no-store")], Json(value)).into_response(),
        Err(_) => failure(StatusCode::INTERNAL_SERVER_ERROR, "configuration_failed"),
    }
}

#[cfg(test)]
mod tests;
