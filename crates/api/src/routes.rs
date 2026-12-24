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

// ---- 批量/克隆/CSV/星标/Cookie/账号 2FA/代理池/扩展/RPA/群控 ----

pub async fn batch_create_environments(State(api): State<Api>, body: Bytes) -> Reply {
    let input: bottreas_core::bulk::BatchCreateInput = parse(&body)?;
    Ok(Json(json!(api.manager.batch_create_environments(&input)?)))
}

#[derive(Deserialize)]
pub struct CloneBody {
    #[serde(default)]
    name: Option<String>,
}

pub async fn clone_environment(
    State(api): State<Api>,
    Path(id): Path<String>,
    body: Bytes,
) -> Reply {
    let req: CloneBody = if body.is_empty() { CloneBody { name: None } } else { parse(&body)? };
    Ok(Json(json!(api.manager.clone_environment(&id, req.name.as_deref())?)))
}

#[derive(Deserialize)]
pub struct ResetFpBody {
    #[serde(default)]
    os: Option<OsProfile>,
}

pub async fn reset_fingerprint(
    State(api): State<Api>,
    Path(id): Path<String>,
    body: Bytes,
) -> Reply {
    let req: ResetFpBody = if body.is_empty() { ResetFpBody { os: None } } else { parse(&body)? };
    Ok(Json(json!(api.manager.reset_environment_fingerprint(&id, req.os)?)))
}

#[derive(Deserialize)]
pub struct StarBody {
    starred: bool,
}

pub async fn set_starred(State(api): State<Api>, Path(id): Path<String>, body: Bytes) -> Reply {
    let req: StarBody = parse(&body)?;
    Ok(Json(json!(api.manager.set_starred(&id, req.starred)?)))
}

#[derive(Deserialize)]
pub struct BatchProxyBody {
    env_ids: Vec<String>,
    proxy_id: Option<String>,
}

pub async fn batch_set_proxy(State(api): State<Api>, body: Bytes) -> Reply {
    let req: BatchProxyBody = parse(&body)?;
    let updated = api.manager.batch_set_proxy(&req.env_ids, req.proxy_id.as_deref())?;
    Ok(Json(json!({ "updated": updated })))
}

#[derive(Deserialize)]
pub struct BatchGroupBody {
    env_ids: Vec<String>,
    group_id: Option<String>,
}

pub async fn batch_set_group(State(api): State<Api>, body: Bytes) -> Reply {
    let req: BatchGroupBody = parse(&body)?;
    let updated = api.manager.batch_set_group(&req.env_ids, req.group_id.as_deref())?;
    Ok(Json(json!({ "updated": updated })))
}

#[derive(Deserialize)]
pub struct BatchTagsBody {
    env_ids: Vec<String>,
    tags: Vec<String>,
}

pub async fn batch_add_tags(State(api): State<Api>, body: Bytes) -> Reply {
    let req: BatchTagsBody = parse(&body)?;
    let updated = api.manager.batch_add_tags(&req.env_ids, &req.tags)?;
    Ok(Json(json!({ "updated": updated })))
}

pub async fn export_environments_csv(State(api): State<Api>) -> Reply {
    Ok(Json(json!({ "csv": api.manager.export_environments_csv()? })))
}

#[derive(Deserialize)]
pub struct CsvBody {
    csv: String,
}

pub async fn import_environments_csv(State(api): State<Api>, body: Bytes) -> Reply {
    let req: CsvBody = parse(&body)?;
    Ok(Json(json!(api.manager.import_environments_csv(&req.csv)?)))
}

#[derive(Deserialize)]
pub struct BroadcastUrlBody {
    url: String,
    #[serde(default)]
    env_ids: Option<Vec<String>>,
}

pub async fn broadcast_open_url(State(api): State<Api>, body: Bytes) -> Reply {
    let req: BroadcastUrlBody = parse(&body)?;
    let opened = api.manager.broadcast_open_url(&req.url, req.env_ids.as_deref()).await?;
    Ok(Json(json!({ "opened": opened })))
}

pub async fn export_cookies(State(api): State<Api>, Path(id): Path<String>) -> Reply {
    Ok(Json(json!({ "cookies": api.manager.export_cookies(&id).await? })))
}

#[derive(Deserialize)]
pub struct CookiesBody {
    cookies: Vec<Value>,
}

pub async fn import_cookies(State(api): State<Api>, Path(id): Path<String>, body: Bytes) -> Reply {
    let req: CookiesBody = parse(&body)?;
    let count = api.manager.import_cookies(&id, &req.cookies).await?;
    Ok(Json(json!({ "imported": count })))
}

pub async fn list_accounts(State(api): State<Api>, Path(id): Path<String>) -> Reply {
    Ok(Json(json!(api.manager.list_accounts(&id)?)))
}

pub async fn create_account(State(api): State<Api>, Path(id): Path<String>, body: Bytes) -> Reply {
    let input: bottreas_core::vault::AccountInput = parse(&body)?;
    Ok(Json(json!(api.manager.create_account(&id, &input)?)))
}

pub async fn delete_account(
    State(api): State<Api>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    api.manager.delete_account(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn account_totp(State(api): State<Api>, Path(id): Path<String>) -> Reply {
    Ok(Json(json!(api.manager.account_totp(&id)?)))
}

pub async fn list_proxy_subscriptions(State(api): State<Api>) -> Reply {
    Ok(Json(json!(api.manager.list_proxy_subscriptions()?)))
}

pub async fn create_proxy_subscription(State(api): State<Api>, body: Bytes) -> Reply {
    let input: bottreas_core::proxy_pool::ProxySubscriptionInput = parse(&body)?;
    Ok(Json(json!(api.manager.create_proxy_subscription(&input)?)))
}

pub async fn delete_proxy_subscription(
    State(api): State<Api>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    api.manager.delete_proxy_subscription(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn pull_proxy_subscription(State(api): State<Api>, Path(id): Path<String>) -> Reply {
    Ok(Json(json!(api.manager.pull_proxy_subscription(&id).await?)))
}

#[derive(Deserialize)]
pub struct EnvIdsBody {
    env_ids: Vec<String>,
}

pub async fn auto_assign_proxies(State(api): State<Api>, body: Bytes) -> Reply {
    let req: EnvIdsBody = parse(&body)?;
    let assigned = api.manager.auto_assign_proxies(&req.env_ids)?;
    Ok(Json(json!({ "assigned": assigned })))
}

pub async fn list_extensions(State(api): State<Api>) -> Reply {
    Ok(Json(json!(api.manager.list_extensions()?)))
}

#[derive(Deserialize)]
pub struct PathBody {
    path: String,
}

pub async fn import_extension_local(State(api): State<Api>, body: Bytes) -> Reply {
    let req: PathBody = parse(&body)?;
    Ok(Json(json!(api.manager.import_extension_local(std::path::Path::new(&req.path))?)))
}

#[derive(Deserialize)]
pub struct CwsBody {
    id_or_url: String,
}

pub async fn install_extension_cws(State(api): State<Api>, body: Bytes) -> Reply {
    let req: CwsBody = parse(&body)?;
    Ok(Json(json!(api.manager.install_extension_cws(&req.id_or_url).await?)))
}

pub async fn delete_extension(
    State(api): State<Api>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    api.manager.delete_extension(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_rpa_flows(State(api): State<Api>) -> Reply {
    Ok(Json(json!(api.manager.list_rpa_flows()?)))
}

pub async fn create_rpa_flow(State(api): State<Api>, body: Bytes) -> Reply {
    let input: bottreas_core::rpa::RpaFlowInput = parse(&body)?;
    Ok(Json(json!(api.manager.save_rpa_flow(None, &input)?)))
}

pub async fn delete_rpa_flow(
    State(api): State<Api>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    api.manager.delete_rpa_flow(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn run_rpa_flow(
    State(api): State<Api>,
    Path((flow_id, env_id)): Path<(String, String)>,
) -> Reply {
    Ok(Json(json!(api.manager.run_rpa_flow(&flow_id, &env_id).await?)))
}

#[derive(Deserialize)]
pub struct TileBody {
    #[serde(flatten)]
    options: bottreas_core::sync::TileOptions,
    #[serde(default)]
    env_ids: Option<Vec<String>>,
}

pub async fn tile_windows(State(api): State<Api>, body: Bytes) -> Reply {
    let req: TileBody = if body.is_empty() {
        TileBody {
            options: bottreas_core::sync::TileOptions {
                screen_width: 1920,
                screen_height: 1040,
                columns: None,
                gap: 8,
            },
            env_ids: None,
        }
    } else {
        parse(&body)?
    };
    let tiled = api.manager.tile_windows(&req.options, req.env_ids.as_deref()).await?;
    Ok(Json(json!({ "tiled": tiled })))
}

pub async fn sync_status(State(api): State<Api>) -> Reply {
    Ok(Json(json!(api.manager.dom_sync_status())))
}

#[derive(Deserialize)]
pub struct SyncStartBody {
    master_env_id: String,
    follower_env_ids: Vec<String>,
}

pub async fn sync_start(State(api): State<Api>, body: Bytes) -> Reply {
    let req: SyncStartBody = parse(&body)?;
    Ok(Json(json!(api.manager.start_dom_sync(&req.master_env_id, &req.follower_env_ids).await?)))
}

pub async fn sync_stop(State(api): State<Api>) -> Reply {
    Ok(Json(json!(api.manager.stop_dom_sync())))
}

// ---- 通用 MCP Client 与标准 OpenAPI 3.1 自描述 ----

pub async fn openapi_spec(State(api): State<Api>) -> Reply {
    Ok(Json(json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Bottreas Browser Local Open API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "纯粹通用防关联指纹浏览器标准本机开放接口（127.0.0.1 Bearer Token + 票据式无痕 CDP WebSocket + 通用 MCP Client）"
        },
        "servers": [{ "url": format!("http://127.0.0.1:{}", api.port) }],
        "components": {
            "securitySchemes": {
                "bearerAuth": { "type": "http", "scheme": "bearer" }
            }
        },
        "security": [{ "bearerAuth": [] }],
        "paths": {
            "/v1/environments": { "get": { "summary": "列出环境" }, "post": { "summary": "创建环境" } },
            "/v1/environments/{id}": { "get": { "summary": "查询环境" }, "patch": { "summary": "更新环境" }, "delete": { "summary": "移入回收站" } },
            "/v1/environments/{id}/start": { "post": { "summary": "启动环境并返回无痕 CDP WebSocket 票据地址" } },
            "/v1/environments/{id}/stop": { "post": { "summary": "停止环境" } },
            "/v1/environments/{id}/cdp": { "get": { "summary": "无痕 CDP WebSocket 代理（query: ticket）" } },
            "/v1/environments/{id}/cookies": { "get": { "summary": "导出 Cookie" }, "post": { "summary": "导入 Cookie" } },
            "/v1/environments/{id}/accounts": { "get": { "summary": "列出账号" }, "post": { "summary": "保存账号与 2FA" } },
            "/v1/proxies": { "get": { "summary": "列出代理" }, "post": { "summary": "创建代理" } },
            "/v1/fingerprint/templates": { "get": { "summary": "内置跨平台指纹模板" } },
            "/v1/fingerprint/generate": { "post": { "summary": "按系统生成自洽指纹" } },
            "/v1/fingerprint/validate": { "post": { "summary": "校验指纹自洽性" } },
            "/v1/extensions": { "get": { "summary": "列出已安装扩展" } },
            "/v1/rpa/flows": { "get": { "summary": "列出 RPA 流程" }, "post": { "summary": "创建 RPA 流程" } },
            "/v1/windows/tile": { "post": { "summary": "一键平铺运行中窗口" } },
            "/v1/sync/status": { "get": { "summary": "查询 DOM 群控状态" } },
            "/v1/mcp/servers": { "get": { "summary": "列出通用 MCP 服务" }, "post": { "summary": "注册通用 MCP 服务（stdio / http）" } },
            "/v1/mcp/servers/{id}/discover": { "post": { "summary": "握手并发现 MCP 工具与资源" } },
            "/v1/mcp/servers/{id}/call": { "post": { "summary": "调用 MCP 工具" } },
            "/v1/mcp/tools": { "get": { "summary": "聚合所有已启用 MCP 工具" } }
        }
    })))
}

pub async fn list_mcp_servers(State(api): State<Api>) -> Reply {
    Ok(Json(json!(api.manager.list_mcp_servers()?)))
}

pub async fn create_mcp_server(State(api): State<Api>, body: Bytes) -> Reply {
    let input: bottreas_core::mcp::McpServerInput = parse(&body)?;
    Ok(Json(json!(api.manager.save_mcp_server(None, &input)?)))
}

pub async fn update_mcp_server(
    State(api): State<Api>,
    Path(id): Path<String>,
    body: Bytes,
) -> Reply {
    let input: bottreas_core::mcp::McpServerInput = parse(&body)?;
    Ok(Json(json!(api.manager.save_mcp_server(Some(&id), &input)?)))
}

pub async fn delete_mcp_server(
    State(api): State<Api>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    api.manager.delete_mcp_server(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn discover_mcp_server(State(api): State<Api>, Path(id): Path<String>) -> Reply {
    Ok(Json(json!(api.manager.discover_mcp_server(&id).await?)))
}

#[derive(Deserialize)]
pub struct CallMcpToolBody {
    name: String,
    #[serde(default)]
    arguments: Value,
}

pub async fn call_mcp_tool(State(api): State<Api>, Path(id): Path<String>, body: Bytes) -> Reply {
    let req: CallMcpToolBody = parse(&body)?;
    Ok(Json(json!(api.manager.call_mcp_tool(&id, &req.name, req.arguments).await?)))
}

pub async fn list_mcp_tools(State(api): State<Api>) -> Reply {
    Ok(Json(json!(api.manager.list_enabled_mcp_tools().await?)))
}
