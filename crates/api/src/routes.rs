use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use bottreas_core::fingerprint::{
    self, ConsistencyIssue, FingerprintConfig, FingerprintTemplate, OsProfile,
};
use bottreas_core::manager::{EnvView, RunState};
use bottreas_core::model::{EnvFilter, Proxy};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Api;
use crate::error::ApiError;

type Reply<T = Value> = Result<Json<T>, ApiError>;

fn invalid(error: impl std::fmt::Display) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid", format!("请求内容不正确：{error}"))
}

fn parse<T: DeserializeOwned>(body: &Bytes) -> Result<T, ApiError> {
    serde_json::from_slice(body).map_err(invalid)
}

/// 把请求里出现的字段盖到当前值上。没出现的不变，`null` 表示清空。
fn patch<T: Serialize + DeserializeOwned>(current: &T, body: &Bytes) -> Result<T, ApiError> {
    let changes: serde_json::Map<String, Value> = parse(body)?;
    let mut value = serde_json::to_value(current).map_err(invalid)?;
    if let Some(fields) = value.as_object_mut() {
        fields.extend(changes);
    }
    serde_json::from_value(value).map_err(invalid)
}

pub async fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", "没有这个接口")
}

// ---- 环境 ----

#[derive(Deserialize)]
pub struct ListQuery {
    group_id: Option<String>,
    tag: Option<String>,
    state: Option<String>,
}

pub async fn list_environments(
    State(api): State<Api>,
    Query(query): Query<ListQuery>,
) -> Reply<Vec<EnvView>> {
    let state: Option<RunState> = match query.state.as_deref() {
        None => None,
        Some("stopped") => Some(RunState::Stopped),
        Some("starting") => Some(RunState::Starting),
        Some("running") => Some(RunState::Running),
        Some("stopping") => Some(RunState::Stopping),
        Some("crashed") => Some(RunState::Crashed),
        Some(_) => return Err(invalid("不认识的 state")),
    };
    let filter = EnvFilter { group_id: query.group_id, tag: query.tag, deleted: false };
    let mut views = api.manager.environments(&filter)?;
    views.retain(|v| state.is_none_or(|s| v.state == s));
    Ok(Json(views))
}

pub async fn create_environment(
    State(api): State<Api>,
    body: Bytes,
) -> Result<(StatusCode, Json<EnvView>), ApiError> {
    Ok((StatusCode::CREATED, Json(api.manager.create_environment(&parse(&body)?)?)))
}

pub async fn get_environment(State(api): State<Api>, Path(id): Path<String>) -> Reply<EnvView> {
    Ok(Json(api.manager.environment(&id)?))
}

pub async fn update_environment(
    State(api): State<Api>,
    Path(id): Path<String>,
    body: Bytes,
) -> Reply<EnvView> {
    let current = api.manager.environment(&id)?.env.input;
    Ok(Json(api.manager.update_environment(&id, &patch(&current, &body)?)?))
}

pub async fn trash_environment(
    State(api): State<Api>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    api.manager.trash(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn start_environment(State(api): State<Api>, Path(id): Path<String>) -> Reply {
    api.manager.start(&id).await?;
    let ticket = api
        .manager
        .ticket(&id)
        .ok_or_else(|| ApiError::new(StatusCode::BAD_GATEWAY, "browser", "浏览器启动后立即退出"))?;
    let url = format!("ws://127.0.0.1:{}/v1/environments/{id}/cdp?ticket={ticket}", api.port);
    Ok(Json(json!({"id": id, "state": "running", "cdp_url": url})))
}

pub async fn stop_environment(State(api): State<Api>, Path(id): Path<String>) -> Reply<EnvView> {
    api.manager.stop(&id).await?;
    Ok(Json(api.manager.environment(&id)?))
}

// ---- 代理 ----

pub async fn list_proxies(State(api): State<Api>) -> Reply<Vec<Proxy>> {
    Ok(Json(api.manager.store.proxies()?))
}

pub async fn create_proxy(
    State(api): State<Api>,
    body: Bytes,
) -> Result<(StatusCode, Json<Proxy>), ApiError> {
    Ok((StatusCode::CREATED, Json(api.manager.create_proxy(&parse(&body)?)?)))
}

pub async fn update_proxy(
    State(api): State<Api>,
    Path(id): Path<String>,
    body: Bytes,
) -> Reply<Proxy> {
    let current = api.manager.store.proxy(&id)?.input;
    Ok(Json(api.manager.update_proxy(&id, &patch(&current, &body)?)?))
}

pub async fn delete_proxy(
    State(api): State<Api>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    api.manager.delete_proxy(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn check_proxy(State(api): State<Api>, Path(id): Path<String>) -> Reply {
    Ok(Json(json!(api.manager.check_proxy(&id).await?)))
}

// ---- 指纹 ----

pub async fn list_fingerprint_templates() -> Reply<Vec<FingerprintTemplate>> {
    Ok(Json(fingerprint::templates()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerateFingerprintBody {
    #[serde(default = "default_os")]
    os: OsProfile,
    #[serde(default)]
    seed: Option<u32>,
}

fn default_os() -> OsProfile {
    OsProfile::Windows11
}

pub async fn generate_fingerprint(body: Bytes) -> Reply<FingerprintConfig> {
    let req: GenerateFingerprintBody = if body.is_empty() {
        GenerateFingerprintBody { os: OsProfile::Windows11, seed: None }
    } else {
        parse(&body)?
    };
    Ok(Json(fingerprint::generate(req.os, req.seed)))
}

#[derive(Serialize)]
pub struct ValidationReply {
    issues: Vec<ConsistencyIssue>,
}

pub async fn validate_fingerprint(body: Bytes) -> Reply<ValidationReply> {
    let config: FingerprintConfig = parse(&body)?;
    config.validate()?;
    Ok(Json(ValidationReply { issues: config.check_consistency() }))
}
