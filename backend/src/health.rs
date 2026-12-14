use axum::{extract::State, http::StatusCode, routing::get, Json, Router};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::{future::Future, time::Duration};

const DATABASE_TIMEOUT: Duration = Duration::from_secs(2);

pub fn router() -> Router<PgPool> {
    Router::new()
        .route("/api/health", get(readiness))
        .route("/api/ready", get(readiness))
        .route("/api/live", get(liveness))
}

async fn liveness() -> StatusCode {
    StatusCode::OK
}

async fn readiness(State(pool): State<PgPool>) -> (StatusCode, Json<Value>) {
    // Bound both pool acquisition and the query; never disclose connection errors.
    database_status(async { sqlx::query("SELECT 1").execute(&pool).await.map(|_| ()) }, DATABASE_TIMEOUT).await
}

async fn database_status(
    query: impl Future<Output = Result<(), sqlx::Error>>,
    timeout: Duration,
) -> (StatusCode, Json<Value>) {
    let db_ok = matches!(tokio::time::timeout(timeout, query).await, Ok(Ok(())));
    (
        if db_ok { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE },
        Json(json!({
            "status": if db_ok { "ok" } else { "degraded" },
            "version": env!("CARGO_PKG_VERSION"),
            "db": db_ok,
        })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::{to_bytes, Body}, http::Request};
    use tower::ServiceExt;

    #[tokio::test]
    async fn successful_query_is_ready() {
        let (status, Json(body)) = database_status(async { Ok(()) }, DATABASE_TIMEOUT).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["db"], true);
        assert_eq!(body["status"], "ok");
    }

    #[tokio::test]
    async fn failed_or_stalled_query_is_unavailable() {
        let (status, Json(body)) = database_status(async { Err(sqlx::Error::PoolClosed) }, DATABASE_TIMEOUT).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["db"], false);
        let (status, Json(body)) = database_status(std::future::pending(), Duration::from_millis(10)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["status"], "degraded");
        assert!(!body.to_string().contains("PoolClosed"));
    }

    #[tokio::test]
    async fn http_readiness_rejects_closed_pool_but_liveness_survives() {
        let pool = PgPool::connect_lazy("postgres://unused:unused@127.0.0.1/unused").unwrap();
        pool.close().await;
        let app = router().with_state(pool);
        for path in ["/api/health", "/api/ready", "/api/live"] {
            let response = app.clone().oneshot(Request::builder().uri(path).body(Body::empty()).unwrap()).await.unwrap();
            if path == "/api/live" {
                assert_eq!(response.status(), StatusCode::OK);
            } else {
                assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
                let body = to_bytes(response.into_body(), 1024).await.unwrap();
                let body: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body["db"], false);
            }
        }
    }
}
