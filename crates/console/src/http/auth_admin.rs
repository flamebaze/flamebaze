use crate::admin_store::{
    AppRecord, CreateAppUserInput, UpdateAppUserInput, UpdateAuthProvidersInput,
};
use crate::http::apps::require_admin;
use crate::http::AppState;
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    Json,
};
use serde::Deserialize;

type ApiError = (StatusCode, Json<serde_json::Value>);

fn internal_err(err: anyhow::Error) -> ApiError {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(serde_json::json!({ "error": err.to_string() })),
    )
}

fn bad_request(msg: impl Into<String>) -> ApiError {
    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({ "error": msg.into() })),
    )
}

fn not_found(msg: impl Into<String>) -> ApiError {
    (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({ "error": msg.into() })),
    )
}

fn resolve_app(state: &AppState, id: &str) -> Result<AppRecord, ApiError> {
    state
        .store
        .get_app(id)
        .map_err(internal_err)?
        .ok_or_else(|| not_found("App not found"))
}

pub async fn get_providers(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_admin(&state, &headers)?;
    let app = resolve_app(&state, &id)?;
    let cfg = state
        .store
        .get_auth_providers(&app.id)
        .map_err(internal_err)?;
    Ok(Json(cfg))
}

pub async fn update_providers(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(payload): Json<UpdateAuthProvidersInput>,
) -> Result<impl IntoResponse, ApiError> {
    require_admin(&state, &headers)?;
    let app = resolve_app(&state, &id)?;
    let cfg = state
        .store
        .upsert_auth_providers(&app.id, &payload)
        .map_err(internal_err)?;
    Ok(Json(cfg))
}

#[derive(Deserialize)]
pub struct ListUsersQuery {
    pub q: Option<String>,
    pub page: Option<usize>,
    pub page_size: Option<usize>,
}

pub async fn list_users(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<ListUsersQuery>,
) -> Result<impl IntoResponse, ApiError> {
    require_admin(&state, &headers)?;
    let app = resolve_app(&state, &id)?;
    let result = state
        .store
        .list_app_users(
            &app.id,
            query.q.as_deref(),
            query.page.unwrap_or(1),
            query.page_size.unwrap_or(20),
        )
        .map_err(internal_err)?;
    Ok(Json(result))
}

pub async fn create_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(payload): Json<CreateAppUserInput>,
) -> Result<impl IntoResponse, ApiError> {
    require_admin(&state, &headers)?;
    let app = resolve_app(&state, &id)?;
    let user = state
        .store
        .create_app_user(&app.id, payload)
        .map_err(|e| bad_request(e.to_string()))?;
    Ok((StatusCode::CREATED, Json(user)))
}

pub async fn update_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, uid)): Path<(String, String)>,
    Json(payload): Json<UpdateAppUserInput>,
) -> Result<impl IntoResponse, ApiError> {
    require_admin(&state, &headers)?;
    let app = resolve_app(&state, &id)?;
    let user = state
        .store
        .update_app_user(&app.id, &uid, payload)
        .map_err(|e| bad_request(e.to_string()))?
        .ok_or_else(|| not_found("User not found"))?;
    Ok(Json(user))
}

#[derive(Deserialize)]
pub struct UpdateDomainsRequest {
    pub domains: Vec<String>,
}

pub async fn get_domains(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    require_admin(&state, &headers)?;
    let app = resolve_app(&state, &id)?;
    let domains = state
        .store
        .get_authorized_domains(&app.id)
        .map_err(internal_err)?;
    Ok(Json(serde_json::json!({ "domains": domains })))
}

pub async fn update_domains(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(payload): Json<UpdateDomainsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_admin(&state, &headers)?;
    let app = resolve_app(&state, &id)?;
    let domains = state
        .store
        .set_authorized_domains(&app.id, &payload.domains)
        .map_err(internal_err)?;
    Ok(Json(serde_json::json!({ "domains": domains })))
}

#[derive(Deserialize)]
pub struct ResetUserPasswordRequest {
    pub password: String,
}

pub async fn reset_user_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, uid)): Path<(String, String)>,
    Json(payload): Json<ResetUserPasswordRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_admin(&state, &headers)?;
    let app = resolve_app(&state, &id)?;
    let updated = state
        .store
        .reset_app_user_password(&app.id, &uid, &payload.password)
        .map_err(|e| bad_request(e.to_string()))?;
    if !updated {
        return Err(not_found("User not found"));
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn delete_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, uid)): Path<(String, String)>,
) -> Result<impl IntoResponse, ApiError> {
    require_admin(&state, &headers)?;
    let app = resolve_app(&state, &id)?;
    let deleted = state
        .store
        .delete_app_user(&app.id, &uid)
        .map_err(internal_err)?;
    if !deleted {
        return Err(not_found("User not found"));
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}
