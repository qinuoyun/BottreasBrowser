//! 界面调用的命令。参数和返回值的约定见 `apps/desktop/COMMANDS.md`。
//!
//! 不带 `async` 的函数也标成 `command(async)`：读写数据库和钥匙串可能要等，不能占住主线程。

use std::path::PathBuf;
use std::sync::Arc;

use bottreas_core::Error;
use bottreas_core::ai::{AiConfigInput, AiConfigView, AiTestResult};
use bottreas_core::check::{CheckResult, DEFAULT_CHECK_URL};
use bottreas_core::fingerprint::{
    self, ConsistencyIssue, FingerprintConfig, FingerprintTemplate, OsProfile,
};
use bottreas_core::manager::{EnvView, Manager};
use bottreas_core::model::{EnvFilter, EnvInput, Group, Proxy, ProxyInput};
use bottreas_core::overview::Overview;
use serde::Serialize;
use tauri::ipc::Invoke;
use tauri::{AppHandle, Runtime, State, command};
use tauri_plugin_opener::OpenerExt;

use crate::api::{ApiControl, ApiStatus};

#[derive(Debug, Clone, Serialize)]
pub struct CommandError {
    pub code: &'static str,
    pub message: String,
}

impl From<Error> for CommandError {
    fn from(error: Error) -> Self {
        Self { code: error.code(), message: error.to_string() }
    }
}

type Reply<T = ()> = Result<T, CommandError>;

/// 所有命令共用的状态。
pub struct Desktop {
    pub manager: Arc<Manager>,
    pub api: ApiControl,
    pub log_dir: PathBuf,
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        env_list,
        env_create,
        env_update,
        env_start,
        env_stop,
        env_trash,
        env_restore,
        env_purge,
        env_overview,
        fingerprint_templates,
        fingerprint_generate,
        fingerprint_validate,
        group_list,
        group_create,
        group_delete,
        proxy_list,
        proxy_create,
        proxy_update,
        proxy_delete,
        proxy_check,
        proxy_test,
        settings_get,
        settings_set_check_url,
        log_open_dir,
        api_status,
        api_configure,
        api_token,
        api_token_rotate,
        ai_config_get,
        ai_config_set,
        ai_config_test,
        kernel_status,
        kernel_check_update,
        kernel_install,
    ]
}

// ---- 环境 ----

#[command(async)]
fn env_list(app: State<'_, Desktop>, filter: EnvFilter) -> Reply<Vec<EnvView>> {
    Ok(app.manager.environments(&filter)?)
}

#[command(async)]
fn env_create(app: State<'_, Desktop>, input: EnvInput) -> Reply<EnvView> {
    Ok(app.manager.create_environment(&input)?)
}

#[command(async)]
fn env_update(app: State<'_, Desktop>, id: &str, input: EnvInput) -> Reply<EnvView> {
    Ok(app.manager.update_environment(id, &input)?)
}

#[command]
async fn env_start(app: State<'_, Desktop>, id: &str) -> Reply {
    // 只记代码：说明里可能有代理地址。
    Ok(app
        .manager
        .start(id)
        .await
        .inspect_err(|error| log::warn!("环境 {id} 没能启动：{}", error.code()))?)
}

#[command]
async fn env_stop(app: State<'_, Desktop>, id: &str) -> Reply {
    Ok(app.manager.stop(id).await?)
}

#[command(async)]
fn env_trash(app: State<'_, Desktop>, id: &str) -> Reply {
    Ok(app.manager.trash(id)?)
}

#[command(async)]
fn env_restore(app: State<'_, Desktop>, id: &str) -> Reply {
    Ok(app.manager.restore(id)?)
}

#[command(async)]
fn env_purge(app: State<'_, Desktop>, id: &str) -> Reply {
    Ok(app.manager.purge(id)?)
}

#[command(async)]
fn env_overview(app: State<'_, Desktop>, id: &str) -> Reply<Option<Overview>> {
    Ok(app.manager.overview(id)?)
}

// ---- 指纹 ----

#[command(async)]
fn fingerprint_templates() -> Reply<Vec<FingerprintTemplate>> {
    Ok(fingerprint::templates())
}

#[command(async)]
fn fingerprint_generate(os: OsProfile, seed: Option<u32>) -> Reply<FingerprintConfig> {
    Ok(fingerprint::generate(os, seed))
}

#[command(async)]
fn fingerprint_validate(config: FingerprintConfig) -> Reply<Vec<ConsistencyIssue>> {
    config.validate()?;
    Ok(config.check_consistency())
}

// ---- 分组 ----

#[command(async)]
fn group_list(app: State<'_, Desktop>) -> Reply<Vec<Group>> {
    Ok(app.manager.store.groups()?)
}

#[command(async)]
fn group_create(app: State<'_, Desktop>, name: &str) -> Reply<Group> {
    Ok(app.manager.store.create_group(name)?)
}

#[command(async)]
fn group_delete(app: State<'_, Desktop>, id: &str) -> Reply {
    Ok(app.manager.store.delete_group(id)?)
}

// ---- 代理 ----

#[command(async)]
fn proxy_list(app: State<'_, Desktop>) -> Reply<Vec<Proxy>> {
    Ok(app.manager.store.proxies()?)
}

#[command(async)]
fn proxy_create(app: State<'_, Desktop>, input: ProxyInput) -> Reply<Proxy> {
    Ok(app.manager.create_proxy(&input)?)
}

#[command(async)]
fn proxy_update(app: State<'_, Desktop>, id: &str, input: ProxyInput) -> Reply<Proxy> {
    Ok(app.manager.update_proxy(id, &input)?)
}

#[command(async)]
fn proxy_delete(app: State<'_, Desktop>, id: &str) -> Reply {
    Ok(app.manager.delete_proxy(id)?)
}

#[command]
async fn proxy_check(app: State<'_, Desktop>, id: &str) -> Reply<CheckResult> {
    Ok(app.manager.check_proxy(id).await?)
}

#[command]
async fn proxy_test(
    app: State<'_, Desktop>,
    input: ProxyInput,
    id: Option<&str>,
) -> Reply<CheckResult> {
    Ok(app.manager.test_proxy(&input, id).await?)
}

// ---- 设置 ----

#[derive(Serialize)]
struct Settings {
    check_url: String,
    default_check_url: &'static str,
    log_dir: String,
}

fn settings(app: &Desktop) -> Reply<Settings> {
    Ok(Settings {
        check_url: app.manager.check_url()?,
        default_check_url: DEFAULT_CHECK_URL,
        log_dir: app.log_dir.display().to_string(),
    })
}

#[command(async)]
fn settings_get(app: State<'_, Desktop>) -> Reply<Settings> {
    settings(&app)
}

#[command(async)]
fn settings_set_check_url(app: State<'_, Desktop>, url: Option<&str>) -> Reply<Settings> {
    app.manager.set_check_url(url)?;
    settings(&app)
}

#[command(async)]
fn log_open_dir<R: Runtime>(handle: AppHandle<R>, app: State<'_, Desktop>) -> Reply {
    handle
        .opener()
        .open_path(app.log_dir.display().to_string(), None::<&str>)
        .map_err(|e| Error::Io(std::io::Error::other(e)).into())
}

// ---- 本机 API ----

#[command]
async fn api_status(app: State<'_, Desktop>) -> Reply<ApiStatus> {
    Ok(app.api.status().await?)
}

#[command]
async fn api_configure(app: State<'_, Desktop>, enabled: bool, port: u16) -> Reply<ApiStatus> {
    Ok(app.api.configure(enabled, port).await?)
}

#[command]
async fn api_token(app: State<'_, Desktop>) -> Reply<String> {
    Ok(app.api.token().await?)
}

#[command]
async fn api_token_rotate(app: State<'_, Desktop>) -> Reply<String> {
    Ok(app.api.rotate_token().await?)
}

// ---- AI 侧栏 ----

#[command(async)]
fn ai_config_get(app: State<'_, Desktop>) -> Reply<AiConfigView> {
    Ok(app.manager.ai_config()?)
}

#[command(async)]
fn ai_config_set(app: State<'_, Desktop>, input: AiConfigInput) -> Reply<AiConfigView> {
    Ok(app.manager.set_ai_config(&input)?)
}

#[command]
async fn ai_config_test(app: State<'_, Desktop>, input: AiConfigInput) -> Reply<AiTestResult> {
    Ok(app.manager.test_ai_config(&input).await?)
}

// ---- 内核 ----

#[derive(Serialize)]
struct KernelStatus {
    state: &'static str,
    version: Option<String>,
    latest: Option<String>,
    progress: Option<Progress>,
}

#[derive(Serialize)]
struct Progress {
    received: u64,
    total: u64,
}

#[command(async)]
fn kernel_status(app: State<'_, Desktop>) -> KernelStatus {
    let version = app.manager.kernel().map(|kernel| kernel.version.clone());
    let state = if version.is_some() { "ready" } else { "missing" };
    KernelStatus { state, version, latest: None, progress: None }
}

/// 下载要等内核发布、有了清单地址和公钥之后再做。
fn no_download() -> CommandError {
    Error::Network("这个版本还没有配置内核下载地址".into()).into()
}

#[command(async)]
fn kernel_check_update() -> Reply<KernelStatus> {
    Err(no_download())
}

#[command(async)]
fn kernel_install() -> Reply<KernelStatus> {
    Err(no_download())
}
