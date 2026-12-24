//! 界面调用的命令。参数和返回值的约定见 `apps/desktop/COMMANDS.md`。
//!
//! 不带 `async` 的函数也标成 `command(async)`：读写数据库和钥匙串可能要等，不能占住主线程。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use bottreas_core::Error;
use bottreas_core::ai::{AiConfigInput, AiConfigView, AiTestResult};
use bottreas_core::backup::BackupSummary;
use bottreas_core::bulk::{self, BatchCreateInput, CsvImportReport};
use bottreas_core::check::{CheckResult, DEFAULT_CHECK_URL};
use bottreas_core::extensions::ExtensionItem;
use bottreas_core::fingerprint::{
    self, ConsistencyIssue, FingerprintConfig, FingerprintTemplate, OsProfile,
};
use bottreas_core::kernel_updater::{
    InstalledKernel, KernelUpdateStatus, KernelUpdaterConfigInput,
};
use bottreas_core::manager::{EnvView, Manager};
use bottreas_core::mcp::{
    McpDiscoveryResult, McpServer, McpServerInput, McpTool, McpToolCallResult,
};
use bottreas_core::model::{EnvFilter, EnvInput, Environment, Group, Proxy, ProxyInput};
use bottreas_core::overview::Overview;
use bottreas_core::proxy_pool::{
    ProxySubscription, ProxySubscriptionInput, SubscriptionPullResult,
};
use bottreas_core::rpa::{RpaFlow, RpaFlowInput, RpaRunReport, RpaSchedule, RpaScheduleInput};
use bottreas_core::sync::{SyncStatus, TileOptions};
use bottreas_core::vault::{AccountEntry, AccountInput, TotpCode};
use serde::Serialize;
use serde_json::Value;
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
        env_batch_create,
        env_clone,
        env_reset_fingerprint,
        env_set_starred,
        env_batch_proxy,
        env_batch_group,
        env_batch_tags,
        env_export_csv,
        env_import_csv,
        env_csv_template,
        env_cookies_export,
        env_cookies_import,
        env_broadcast_url,
        windows_tile,
        account_list,
        account_create,
        account_delete,
        account_password,
        account_totp,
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
        proxy_sub_list,
        proxy_sub_create,
        proxy_sub_delete,
        proxy_sub_pull,
        proxy_auto_assign,
        ext_list,
        ext_import_local,
        ext_install_cws,
        ext_set_default,
        ext_delete,
        translator_get,
        translator_set,
        rpa_flow_list,
        rpa_flow_save,
        rpa_flow_delete,
        rpa_flow_run,
        rpa_schedule_list,
        rpa_schedule_create,
        rpa_schedule_toggle,
        rpa_schedule_delete,
        sync_status,
        sync_start,
        sync_stop,
        backup_export,
        backup_import,
        settings_get,
        settings_set_check_url,
        settings_set_autostart,
        settings_set_language,
        log_open_dir,
        api_status,
        api_configure,
        api_token,
        api_token_rotate,
        ai_config_get,
        ai_config_set,
        ai_config_test,
        mcp_server_list,
        mcp_server_save,
        mcp_server_toggle,
        mcp_server_delete,
        mcp_server_discover,
        mcp_tool_call,
        mcp_tools_list,
        kernel_status,
        kernel_check_update,
        kernel_install,
        kernel_configure,
        kernel_rollback,
        kernel_updater_status,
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

#[command(async)]
async fn env_start(app: State<'_, Desktop>, id: &str) -> Reply {
    Ok(app
        .manager
        .start(id)
        .await
        .inspect_err(|error| log::warn!("环境 {id} 没能启动：{}", error.code()))?)
}

#[command(async)]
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

#[command(async)]
fn env_batch_create(app: State<'_, Desktop>, input: BatchCreateInput) -> Reply<Vec<Environment>> {
    Ok(app.manager.batch_create_environments(&input)?)
}

#[command(async)]
fn env_clone(app: State<'_, Desktop>, id: &str, name: Option<&str>) -> Reply<Environment> {
    Ok(app.manager.clone_environment(id, name)?)
}

#[command(async)]
fn env_reset_fingerprint(
    app: State<'_, Desktop>,
    id: &str,
    os: Option<OsProfile>,
) -> Reply<Environment> {
    Ok(app.manager.reset_environment_fingerprint(id, os)?)
}

#[command(async)]
fn env_set_starred(app: State<'_, Desktop>, id: &str, starred: bool) -> Reply<Environment> {
    Ok(app.manager.set_starred(id, starred)?)
}

#[command(async)]
fn env_batch_proxy(app: State<'_, Desktop>, ids: Vec<String>, proxy: Option<&str>) -> Reply<usize> {
    Ok(app.manager.batch_set_proxy(&ids, proxy)?)
}

#[command(async)]
fn env_batch_group(app: State<'_, Desktop>, ids: Vec<String>, group: Option<&str>) -> Reply<usize> {
    Ok(app.manager.batch_set_group(&ids, group)?)
}

#[command(async)]
fn env_batch_tags(app: State<'_, Desktop>, ids: Vec<String>, tags: Vec<String>) -> Reply<usize> {
    Ok(app.manager.batch_add_tags(&ids, &tags)?)
}

#[command(async)]
fn env_export_csv(app: State<'_, Desktop>) -> Reply<String> {
    Ok(app.manager.export_environments_csv()?)
}

#[command(async)]
fn env_import_csv(app: State<'_, Desktop>, csv: &str) -> Reply<CsvImportReport> {
    Ok(app.manager.import_environments_csv(csv)?)
}

#[command(async)]
fn env_csv_template() -> Reply<String> {
    Ok(bulk::CSV_TEMPLATE.into())
}

#[command(async)]
async fn env_cookies_export(app: State<'_, Desktop>, id: &str) -> Reply<Vec<Value>> {
    Ok(app.manager.export_cookies(id).await?)
}

#[command(async)]
async fn env_cookies_import(
    app: State<'_, Desktop>,
    id: &str,
    cookies: Vec<Value>,
) -> Reply<usize> {
    Ok(app.manager.import_cookies(id, &cookies).await?)
}

#[command(async)]
async fn env_broadcast_url(
    app: State<'_, Desktop>,
    url: &str,
    ids: Option<Vec<String>>,
) -> Reply<usize> {
    Ok(app.manager.broadcast_open_url(url, ids.as_deref()).await?)
}

#[command(async)]
async fn windows_tile(
    app: State<'_, Desktop>,
    options: TileOptions,
    ids: Option<Vec<String>>,
) -> Reply<usize> {
    Ok(app.manager.tile_windows(&options, ids.as_deref()).await?)
}

// ---- 账号与 2FA ----

#[command(async)]
fn account_list(app: State<'_, Desktop>, env: &str) -> Reply<Vec<AccountEntry>> {
    Ok(app.manager.list_accounts(env)?)
}

#[command(async)]
fn account_create(app: State<'_, Desktop>, env: &str, input: AccountInput) -> Reply<AccountEntry> {
    Ok(app.manager.create_account(env, &input)?)
}

#[command(async)]
fn account_delete(app: State<'_, Desktop>, id: &str) -> Reply {
    Ok(app.manager.delete_account(id)?)
}

#[command(async)]
fn account_password(app: State<'_, Desktop>, id: &str) -> Reply<Option<String>> {
    Ok(app.manager.account_password(id)?)
}

#[command(async)]
fn account_totp(app: State<'_, Desktop>, id: &str) -> Reply<TotpCode> {
    Ok(app.manager.account_totp(id)?)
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

// ---- 代理与代理池 ----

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

#[command(async)]
async fn proxy_check(app: State<'_, Desktop>, id: &str) -> Reply<CheckResult> {
    Ok(app.manager.check_proxy(id).await?)
}

#[command(async)]
async fn proxy_test(
    app: State<'_, Desktop>,
    input: ProxyInput,
    id: Option<&str>,
) -> Reply<CheckResult> {
    Ok(app.manager.test_proxy(&input, id).await?)
}

#[command(async)]
fn proxy_sub_list(app: State<'_, Desktop>) -> Reply<Vec<ProxySubscription>> {
    Ok(app.manager.list_proxy_subscriptions()?)
}

#[command(async)]
fn proxy_sub_create(
    app: State<'_, Desktop>,
    input: ProxySubscriptionInput,
) -> Reply<ProxySubscription> {
    Ok(app.manager.create_proxy_subscription(&input)?)
}

#[command(async)]
fn proxy_sub_delete(app: State<'_, Desktop>, id: &str) -> Reply {
    Ok(app.manager.delete_proxy_subscription(id)?)
}

#[command(async)]
async fn proxy_sub_pull(app: State<'_, Desktop>, id: &str) -> Reply<SubscriptionPullResult> {
    Ok(app.manager.pull_proxy_subscription(id).await?)
}

#[command(async)]
fn proxy_auto_assign(app: State<'_, Desktop>, ids: Vec<String>) -> Reply<usize> {
    Ok(app.manager.auto_assign_proxies(&ids)?)
}

// ---- 扩展与内置网页翻译 ----

#[command(async)]
fn ext_list(app: State<'_, Desktop>) -> Reply<Vec<ExtensionItem>> {
    Ok(app.manager.list_extensions()?)
}

#[command(async)]
fn ext_import_local(app: State<'_, Desktop>, path: &str) -> Reply<ExtensionItem> {
    Ok(app.manager.import_extension_local(Path::new(path))?)
}

#[command(async)]
async fn ext_install_cws(app: State<'_, Desktop>, target: &str) -> Reply<ExtensionItem> {
    Ok(app.manager.install_extension_cws(target).await?)
}

#[command(async)]
fn ext_set_default(app: State<'_, Desktop>, id: &str, enabled: bool) -> Reply<ExtensionItem> {
    Ok(app.manager.set_extension_default(id, enabled)?)
}

#[command(async)]
fn ext_delete(app: State<'_, Desktop>, id: &str) -> Reply {
    Ok(app.manager.delete_extension(id)?)
}

#[command(async)]
fn translator_get(app: State<'_, Desktop>) -> Reply<bool> {
    Ok(app.manager.translator_enabled()?)
}

#[command(async)]
fn translator_set(app: State<'_, Desktop>, enabled: bool) -> Reply<bool> {
    Ok(app.manager.set_translator_enabled(enabled)?)
}

// ---- RPA 与群控 ----

#[command(async)]
fn rpa_flow_list(app: State<'_, Desktop>) -> Reply<Vec<RpaFlow>> {
    Ok(app.manager.list_rpa_flows()?)
}

#[command(async)]
fn rpa_flow_save(app: State<'_, Desktop>, id: Option<&str>, input: RpaFlowInput) -> Reply<RpaFlow> {
    Ok(app.manager.save_rpa_flow(id, &input)?)
}

#[command(async)]
fn rpa_flow_delete(app: State<'_, Desktop>, id: &str) -> Reply {
    Ok(app.manager.delete_rpa_flow(id)?)
}

#[command(async)]
async fn rpa_flow_run(app: State<'_, Desktop>, flow: &str, env: &str) -> Reply<RpaRunReport> {
    Ok(app.manager.run_rpa_flow(flow, env).await?)
}

#[command(async)]
fn rpa_schedule_list(app: State<'_, Desktop>) -> Reply<Vec<RpaSchedule>> {
    Ok(app.manager.list_rpa_schedules()?)
}

#[command(async)]
fn rpa_schedule_create(app: State<'_, Desktop>, input: RpaScheduleInput) -> Reply<RpaSchedule> {
    Ok(app.manager.create_rpa_schedule(&input)?)
}

#[command(async)]
fn rpa_schedule_toggle(app: State<'_, Desktop>, id: &str, enabled: bool) -> Reply {
    Ok(app.manager.set_rpa_schedule_enabled(id, enabled)?)
}

#[command(async)]
fn rpa_schedule_delete(app: State<'_, Desktop>, id: &str) -> Reply {
    Ok(app.manager.delete_rpa_schedule(id)?)
}

#[command(async)]
fn sync_status(app: State<'_, Desktop>) -> Reply<SyncStatus> {
    Ok(app.manager.dom_sync_status())
}

#[command(async)]
async fn sync_start(
    app: State<'_, Desktop>,
    master: &str,
    followers: Vec<String>,
) -> Reply<SyncStatus> {
    Ok(app.manager.start_dom_sync(master, &followers).await?)
}

#[command(async)]
fn sync_stop(app: State<'_, Desktop>) -> Reply<SyncStatus> {
    Ok(app.manager.stop_dom_sync())
}

// ---- 本地加密备份与恢复 ----

#[command(async)]
fn backup_export(app: State<'_, Desktop>, passphrase: &str, path: &str) -> Reply<BackupSummary> {
    Ok(app.manager.export_encrypted_backup(passphrase, Path::new(path))?)
}

#[command(async)]
fn backup_import(app: State<'_, Desktop>, passphrase: &str, path: &str) -> Reply<BackupSummary> {
    Ok(app.manager.import_encrypted_backup(passphrase, Path::new(path))?)
}

// ---- 设置 ----

#[derive(Serialize)]
struct Settings {
    check_url: String,
    default_check_url: &'static str,
    log_dir: String,
    autostart: bool,
    language: String,
}

fn settings(app: &Desktop) -> Reply<Settings> {
    Ok(Settings {
        check_url: app.manager.check_url()?,
        default_check_url: DEFAULT_CHECK_URL,
        log_dir: app.log_dir.display().to_string(),
        autostart: app.manager.autostart_enabled().unwrap_or(false),
        language: app.manager.ui_language().unwrap_or_else(|_| "zh-CN".into()),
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
fn settings_set_autostart(app: State<'_, Desktop>, enabled: bool) -> Reply<Settings> {
    let exe = std::env::current_exe().map_err(Error::from)?;
    app.manager.set_autostart_enabled(enabled, &exe)?;
    settings(&app)
}

#[command(async)]
fn settings_set_language(app: State<'_, Desktop>, lang: &str) -> Reply<Settings> {
    app.manager.set_ui_language(lang)?;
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

#[command(async)]
async fn api_status(app: State<'_, Desktop>) -> Reply<ApiStatus> {
    Ok(app.api.status().await?)
}

#[command(async)]
async fn api_configure(app: State<'_, Desktop>, enabled: bool, port: u16) -> Reply<ApiStatus> {
    Ok(app.api.configure(enabled, port).await?)
}

#[command(async)]
async fn api_token(app: State<'_, Desktop>) -> Reply<String> {
    Ok(app.api.token().await?)
}

#[command(async)]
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

#[command(async)]
async fn ai_config_test(app: State<'_, Desktop>, input: AiConfigInput) -> Reply<AiTestResult> {
    Ok(app.manager.test_ai_config(&input).await?)
}

// ---- 通用 MCP Client ----

#[command(async)]
fn mcp_server_list(app: State<'_, Desktop>) -> Reply<Vec<McpServer>> {
    Ok(app.manager.list_mcp_servers()?)
}

#[command(async)]
fn mcp_server_save(
    app: State<'_, Desktop>,
    id: Option<&str>,
    input: McpServerInput,
) -> Reply<McpServer> {
    Ok(app.manager.save_mcp_server(id, &input)?)
}

#[command(async)]
fn mcp_server_toggle(app: State<'_, Desktop>, id: &str, enabled: bool) -> Reply<McpServer> {
    Ok(app.manager.set_mcp_server_enabled(id, enabled)?)
}

#[command(async)]
fn mcp_server_delete(app: State<'_, Desktop>, id: &str) -> Reply {
    Ok(app.manager.delete_mcp_server(id)?)
}

#[command(async)]
async fn mcp_server_discover(app: State<'_, Desktop>, id: &str) -> Reply<McpDiscoveryResult> {
    Ok(app.manager.discover_mcp_server(id).await?)
}

#[command(async)]
async fn mcp_tool_call(
    app: State<'_, Desktop>,
    server: &str,
    name: &str,
    arguments: Value,
) -> Reply<McpToolCallResult> {
    Ok(app.manager.call_mcp_tool(server, name, arguments).await?)
}

#[command(async)]
async fn mcp_tools_list(app: State<'_, Desktop>) -> Reply<Vec<McpTool>> {
    Ok(app.manager.list_enabled_mcp_tools().await?)
}

// ---- 内核（签名清单校验、限速下载、原子冷切换与多版本回退） ----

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

#[command(async)]
async fn kernel_check_update(app: State<'_, Desktop>) -> Reply<KernelStatus> {
    let status = app.manager.check_kernel_update().await?;
    let current = app.manager.kernel().map(|k| k.version.clone()).or(status.current);
    let state = if current.is_some() { "ready" } else { "missing" };
    let latest = if status.update_available {
        status.latest.map(|l| format!("{}-{}", l.version, l.build))
    } else {
        None
    };
    Ok(KernelStatus { state, version: current, latest, progress: None })
}

#[command(async)]
async fn kernel_install(app: State<'_, Desktop>) -> Reply<KernelStatus> {
    let installed = app.manager.install_latest_kernel().await?;
    Ok(KernelStatus {
        state: "ready",
        version: Some(installed.version),
        latest: None,
        progress: None,
    })
}

#[command(async)]
fn kernel_configure(app: State<'_, Desktop>, input: KernelUpdaterConfigInput) -> Reply {
    Ok(app.manager.set_kernel_updater_config(&input)?)
}

#[command(async)]
fn kernel_rollback(app: State<'_, Desktop>, target: &str) -> Reply<InstalledKernel> {
    Ok(app.manager.rollback_kernel(target)?)
}

#[command(async)]
async fn kernel_updater_status(app: State<'_, Desktop>) -> Reply<KernelUpdateStatus> {
    Ok(app.manager.check_kernel_update().await?)
}
