use axum::{
    extract::{Path, Query, State},
    Extension, Json,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    models::UserResponse,
    routes::AppState,
};

const PAGE_SIZE: usize = 25;

#[derive(Deserialize)]
pub struct UserQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    offset: u32,
}

#[derive(Serialize)]
pub struct UserPage {
    users: Vec<UserResponse>,
    has_more: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum AssignableRole {
    Admin,
    Developer,
}

#[derive(Deserialize)]
pub struct RoleChange {
    role: AssignableRole,
}

pub async fn me(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
) -> AppResult<Json<UserResponse>> {
    let profile = sqlx::query_as::<_, UserResponse>(
        "SELECT id, email, name, role FROM users WHERE id = $1",
    )
    .bind(user.id)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::Unauthorized)?;
    Ok(Json(profile))
}

pub async fn list(
    State(state): State<AppState>,
    Query(query): Query<UserQuery>,
) -> AppResult<Json<UserPage>> {
    let search = query.q.trim();
    if search.chars().count() > 255 {
        return Err(AppError::BadRequest(
            "La búsqueda admite hasta 255 caracteres.".into(),
        ));
    }
    let mut users = sqlx::query_as::<_, UserResponse>(
        "SELECT id, email, name, role FROM users
         WHERE $1 = '' OR strpos(lower(name), lower($1)) > 0
                       OR strpos(lower(email), lower($1)) > 0
         ORDER BY lower(name), id LIMIT $2 OFFSET $3",
    )
    .bind(search)
    .bind((PAGE_SIZE + 1) as i64)
    .bind(i64::from(query.offset))
    .fetch_all(&state.db)
    .await?;
    let has_more = users.len() > PAGE_SIZE;
    users.truncate(PAGE_SIZE);
    Ok(Json(UserPage { users, has_more }))
}

pub async fn change_role(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthUser>,
    Path(id): Path<Uuid>,
    Json(change): Json<RoleChange>,
) -> AppResult<Json<UserResponse>> {
    if id == actor.id {
        return Err(AppError::Forbidden);
    }
    let new_role = match change.role {
        AssignableRole::Admin => "admin",
        AssignableRole::Developer => "developer",
    };
    let mut tx = state.db.begin().await?;
    let actor_role = sqlx::query_scalar::<_, String>(
        "SELECT role FROM users WHERE id = $1 FOR SHARE",
    )
    .bind(actor.id)
    .fetch_optional(&mut *tx)
    .await?;
    if actor_role.as_deref() != Some("atlas") {
        return Err(AppError::Forbidden);
    }
    let mut user = sqlx::query_as::<_, UserResponse>(
        "SELECT id, email, name, role FROM users WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AppError::NotFound)?;
    if user.role == "atlas" {
        return Err(AppError::Forbidden);
    }
    if user.role != new_role {
        sqlx::query("UPDATE users SET role = $1, updated_at = NOW() WHERE id = $2")
            .bind(new_role)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO user_role_changes (actor_id, user_id, previous_role, new_role)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(actor.id)
        .bind(id)
        .bind(&user.role)
        .bind(new_role)
        .execute(&mut *tx)
        .await?;
        user.role = new_role.to_owned();
    }
    tx.commit().await?;
    Ok(Json(user))
}
