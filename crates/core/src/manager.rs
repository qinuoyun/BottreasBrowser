use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::json;
use tokio::sync::{Notify, broadcast, oneshot, watch};
use tokio::time::timeout;
use uuid::Uuid;

use crate::ai::{self, AiConfigInput, AiConfigView, AiTestResult, ChatReply, ChatRequest};
use crate::autostart;
use crate::backup::{self, BackupSummary};
use crate::bulk::{self, BatchCreateInput, CsvImportReport};
use crate::cdp::Cdp;
use crate::check::{CheckResult, DEFAULT_CHECK_URL, check};
use crate::extensions::{self, ExtensionItem};
use crate::fingerprint::{FingerprintConfig, OsProfile, WebRtcMode};
use crate::forwarder::Forwarder;
use crate::home::{Checked, Home, Link, Reader};
use crate::kernel_updater::{self, InstalledKernel, KernelUpdateStatus, KernelUpdaterConfigInput};
use crate::mcp::{self, McpDiscoveryResult, McpServer, McpServerInput, McpTool, McpToolCallResult};
use crate::model::{EnvFilter, EnvInput, Environment, Proxy, ProxyInput};
use crate::overview::Overview;
use crate::process::{self, Kernel};
use crate::proxy_pool::{self, ProxySubscription, ProxySubscriptionInput, SubscriptionPullResult};
use crate::rpa::{self, RpaFlow, RpaFlowInput, RpaRunReport, RpaSchedule, RpaScheduleInput};
use crate::secrets::{SecretStore, proxy_key};
use crate::store::{Store, now_ms};
use crate::sync::{self, SyncController, SyncStatus, TileOptions};
use crate::upstream::{Upstream, default_tls};
use crate::vault::{self, AccountEntry, AccountInput, TotpCode};
use crate::{Error, ProxyError, Result};

const READY_TIMEOUT: Duration = Duration::from_secs(30);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(10);
/// 启动时等环境信息的时间，没读到的在后台接着读。
const READ_WAIT: Duration = Duration::from_secs(5);
const CHECK_URL_KEY: &str = "check_url";
const TRASH_KEEP_MS: i64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RunState {
    #[default]
    Stopped,
    Starting,
    Running,
    Stopping,
    Crashed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EnvView {
    #[serde(flatten)]
    pub env: Environment,
    pub state: RunState,
    /// 运行中代理出了故障。
    pub proxy_error: Option<ProxyError>,
    /// 代理在启动后改过，重启环境才生效。
    pub restart_required: bool,
}

pub struct Config {
    pub data_dir: PathBuf,
    /// 没有内核时也能管理环境，只是不能启动。
    pub kernel: Option<Kernel>,
    pub secrets: Arc<dyn SecretStore>,
}

pub struct Manager {
    pub store: Store,
    secrets: Arc<dyn SecretStore>,
    data_dir: PathBuf,
    kernel: Option<Kernel>,
    slots: Mutex<HashMap<String, Slot>>,
    /// 正在退出，不再接受启动。只在持有 `slots` 时读写。
    closing: AtomicBool,
    /// 环境首页。异常退出后保留，恢复的标签页才能打开。需要同时拿两把锁时，先 `slots` 后 `homes`。
    homes: Mutex<HashMap<String, Home>>,
    sync: Arc<SyncController>,
    changes: broadcast::Sender<String>,
    /// 持有期间，另一个主控打不开同一份数据。
    _lock: File,
}

#[derive(Default)]
struct Slot {
    state: RunState,
    live: Option<Live>,
    /// 上次是异常退出，标签页还没恢复。启动失败时保留，下次再恢复。
    crashed: bool,
    /// 退出应用时用它放弃还没开浏览器的启动。
    cancel: Arc<Notify>,
}

struct Live {
    cdp: Arc<Cdp>,
    ticket: String,
    pid: u32,
    forwarder: Option<Arc<Forwarder>>,
    proxy: ProxyVersion,
    fingerprint: Option<FingerprintConfig>,
    exited: watch::Receiver<bool>,
}

/// 启动时用的是哪个代理的哪个版本。
type ProxyVersion = Option<(String, i64)>;

impl Manager {
    pub fn open(config: Config) -> Result<Arc<Self>> {
        std::fs::create_dir_all(config.data_dir.join("envs"))?;
        let lock = File::create(config.data_dir.join("manager.lock"))?;
        if lock.try_lock().is_err() {
            return Err(Error::Conflict("Bottreas 浏览器已经在运行".into()));
        }
        let manager = Self {
            store: Store::open(&config.data_dir.join("browser.db"))?,
            secrets: config.secrets,
            data_dir: config.data_dir,
            kernel: config.kernel,
            slots: Mutex::default(),
            closing: AtomicBool::new(false),
            homes: Mutex::default(),
            sync: Arc::new(SyncController::default()),
            changes: broadcast::channel(256).0,
            _lock: lock,
        };
        manager.kill_leftovers()?;
        Ok(Arc::new(manager))
    }

    pub fn kernel(&self) -> Option<&Kernel> {
        self.kernel.as_ref()
    }

    /// 环境状态变化时收到它的 id。
    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.changes.subscribe()
    }

    fn slots(&self) -> MutexGuard<'_, HashMap<String, Slot>> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn homes(&self) -> MutexGuard<'_, HashMap<String, Home>> {
        self.homes.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn env_dir(&self, id: &str) -> PathBuf {
        self.data_dir.join("envs").join(id)
    }

    // ---- 环境 ----

    pub fn environments(&self, filter: &EnvFilter) -> Result<Vec<EnvView>> {
        self.store.environments(filter)?.into_iter().map(|env| self.view(env)).collect()
    }

    pub fn environment(&self, id: &str) -> Result<EnvView> {
        self.view(self.store.environment(id)?)
    }

    pub fn create_environment(&self, input: &EnvInput) -> Result<EnvView> {
        self.view(self.store.create_environment(input)?)
    }

    pub fn update_environment(&self, id: &str, input: &EnvInput) -> Result<EnvView> {
        self.view(self.store.update_environment(id, input)?)
    }

    fn view(&self, env: Environment) -> Result<EnvView> {
        let current = self.proxy_version(&env)?;
        let slots = self.slots();
        let slot = slots.get(&env.id);
        let live = slot.and_then(|s| s.live.as_ref());
        Ok(EnvView {
            state: slot.map(|s| s.state).unwrap_or_default(),
            proxy_error: live.and_then(|l| l.forwarder.as_ref()).and_then(|f| f.last_error()),
            restart_required: live
                .is_some_and(|l| l.proxy != current || l.fingerprint != env.input.fingerprint),
            env,
        })
    }

    pub(crate) fn proxy_version(&self, env: &Environment) -> Result<ProxyVersion> {
        let Some(id) = &env.input.proxy_id else { return Ok(None) };
        Ok(Some((id.clone(), self.store.proxy(id)?.updated_at)))
    }

    /// 移入回收站。
    pub fn trash(&self, id: &str) -> Result<()> {
        // 拿着锁改，防止和启动同时发生。
        let slots = self.slots();
        self.require_stopped(&slots, id)?;
        self.store.set_deleted(id, Some(now_ms()))?;
        self.homes().remove(id);
        Ok(())
    }

    pub fn restore(&self, id: &str) -> Result<()> {
        self.store.set_deleted(id, None)
    }

    /// 彻底删除，包括登录数据。只接受回收站里的环境。
    pub fn purge(&self, id: &str) -> Result<()> {
        let slots = self.slots();
        self.require_stopped(&slots, id)?;
        // 先查记录：id 来自调用方，不能直接拿来拼要删除的路径。
        let env = self.store.environment(id)?;
        if env.deleted_at.is_none() {
            return Err(Error::Conflict("请先把环境移入回收站".into()));
        }
        remove_data(&self.env_dir(&env.id))?;
        self.store.purge_environment(&env.id)
    }

    /// 清理回收站里满 30 天的环境，返回清理的数量。
    pub fn purge_expired(&self, now: i64) -> Result<usize> {
        let trash = self.store.environments(&EnvFilter { deleted: true, ..Default::default() })?;
        let expired =
            trash.iter().filter(|e| e.deleted_at.is_some_and(|t| now - t >= TRASH_KEEP_MS));
        let mut count = 0;
        for env in expired {
            self.purge(&env.id)?;
            count += 1;
        }
        Ok(count)
    }

    fn require_stopped(&self, slots: &HashMap<String, Slot>, id: &str) -> Result<()> {
        match slots.get(id).map(|s| s.state).unwrap_or_default() {
            RunState::Stopped | RunState::Crashed => Ok(()),
            _ => Err(Error::Conflict("环境正在运行，请先停止".into())),
        }
    }

    // ---- 代理 ----

    pub fn create_proxy(&self, input: &ProxyInput) -> Result<Proxy> {
        let proxy = self.store.create_proxy(input)?;
        if let Err(error) = self.save_password(&proxy.id, input) {
            self.store.delete_proxy(&proxy.id)?;
            return Err(error);
        }
        Ok(proxy)
    }

    pub fn update_proxy(&self, id: &str, input: &ProxyInput) -> Result<Proxy> {
        input.validate()?;
        self.store.proxy(id)?;
        self.save_password(id, input)?;
        self.store.update_proxy(id, input)
    }

    pub fn delete_proxy(&self, id: &str) -> Result<()> {
        self.store.delete_proxy(id)?;
        self.secrets.delete(&proxy_key(id))
    }

    fn save_password(&self, id: &str, input: &ProxyInput) -> Result<()> {
        match input.password.as_deref() {
            None => Ok(()),
            Some("") => self.secrets.delete(&proxy_key(id)),
            Some(password) => self.secrets.set(&proxy_key(id), password),
        }
    }

    pub async fn check_proxy(&self, id: &str) -> Result<CheckResult> {
        let proxy = self.store.proxy(id)?;
        let forwarder = self.forward_saved(&proxy).await?;
        self.check_exit(&proxy, &forwarder).await
    }

    /// 检测还没保存的填写内容，不写入任何记录。
    /// `id` 是正在编辑的代理：没有填新密码时用它已保存的密码。
    pub async fn test_proxy(&self, input: &ProxyInput, id: Option<&str>) -> Result<CheckResult> {
        input.validate()?;
        if let Some(id) = id {
            self.store.proxy(id)?;
        }
        let password = match (input.password.as_deref(), id) {
            (None, Some(id)) => self.secrets.get(&proxy_key(id))?,
            (password, _) => password.filter(|p| !p.is_empty()).map(String::from),
        };
        let forwarder = forward(input, password).await?;
        check(&forwarder, &self.check_url()?).await
    }

    /// 网站在这个环境里读到的值。每次启动时更新，从未读到过时返回 `None`。
    pub fn overview(&self, id: &str) -> Result<Option<Overview>> {
        self.store.overview(id)
    }

    pub fn check_url(&self) -> Result<String> {
        Ok(self.store.setting(CHECK_URL_KEY)?.unwrap_or_else(|| DEFAULT_CHECK_URL.into()))
    }

    /// `None` 恢复默认。
    pub fn set_check_url(&self, url: Option<&str>) -> Result<()> {
        let Some(url) = url else { return self.store.delete_setting(CHECK_URL_KEY) };
        let valid = reqwest::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https"));
        if !valid {
            return Err(Error::Invalid("检测地址只支持 http 和 https".into()));
        }
        self.store.set_setting(CHECK_URL_KEY, url)
    }

    // ---- Pillar II: 批量/克隆/指纹重置/CSV/星标/Cookie/账号 2FA/备份 ----

    pub fn batch_create_environments(&self, input: &BatchCreateInput) -> Result<Vec<Environment>> {
        let created = bulk::batch_create(&self.store, input)?;
        for e in &created {
            self.changed(&e.id);
        }
        Ok(created)
    }

    pub fn clone_environment(&self, id: &str, new_name: Option<&str>) -> Result<Environment> {
        let env = bulk::clone_environment(&self.store, id, new_name)?;
        self.changed(&env.id);
        Ok(env)
    }

    pub fn reset_environment_fingerprint(
        &self,
        id: &str,
        os: Option<OsProfile>,
    ) -> Result<Environment> {
        let slots = self.slots();
        self.require_stopped(&slots, id)?;
        drop(slots);
        let env = bulk::reset_fingerprint(&self.store, id, os)?;
        self.changed(id);
        Ok(env)
    }

    pub fn set_starred(&self, id: &str, starred: bool) -> Result<Environment> {
        let env = self.store.set_starred(id, starred)?;
        self.changed(id);
        Ok(env)
    }

    pub fn batch_set_proxy(&self, env_ids: &[String], proxy_id: Option<&str>) -> Result<usize> {
        let count = self.store.batch_set_proxy(env_ids, proxy_id)?;
        for id in env_ids {
            self.changed(id);
        }
        Ok(count)
    }

    pub fn batch_set_group(&self, env_ids: &[String], group_id: Option<&str>) -> Result<usize> {
        let count = self.store.batch_set_group(env_ids, group_id)?;
        for id in env_ids {
            self.changed(id);
        }
        Ok(count)
    }

    pub fn batch_add_tags(&self, env_ids: &[String], tags: &[String]) -> Result<usize> {
        let count = self.store.batch_add_tags(env_ids, tags)?;
        for id in env_ids {
            self.changed(id);
        }
        Ok(count)
    }

    pub fn export_environments_csv(&self) -> Result<String> {
        bulk::export_csv(&self.store)
    }

    pub fn import_environments_csv(&self, csv_text: &str) -> Result<CsvImportReport> {
        let report = bulk::import_csv(&self.store, csv_text)?;
        for e in &report.created {
            self.changed(&e.id);
        }
        Ok(report)
    }

    pub fn list_accounts(&self, env_id: &str) -> Result<Vec<AccountEntry>> {
        vault::list_accounts(&self.store, self.secrets.as_ref(), env_id)
    }

    pub fn create_account(&self, env_id: &str, input: &AccountInput) -> Result<AccountEntry> {
        vault::create_account(&self.store, self.secrets.as_ref(), env_id, input)
    }

    pub fn delete_account(&self, account_id: &str) -> Result<()> {
        vault::delete_account(&self.store, self.secrets.as_ref(), account_id)
    }

    pub fn account_password(&self, account_id: &str) -> Result<Option<String>> {
        vault::account_password(&self.store, self.secrets.as_ref(), account_id)
    }

    pub fn account_totp(&self, account_id: &str) -> Result<TotpCode> {
        vault::account_totp_code(&self.store, self.secrets.as_ref(), account_id)
    }

    pub fn export_encrypted_backup(&self, passphrase: &str, dest: &Path) -> Result<BackupSummary> {
        backup::export_encrypted(&self.store, self.secrets.as_ref(), passphrase, dest)
    }

    pub fn import_encrypted_backup(&self, passphrase: &str, src: &Path) -> Result<BackupSummary> {
        backup::import_encrypted(&self.store, self.secrets.as_ref(), passphrase, src)
    }

    // ---- Pillar II: 代理池订阅与自动分配 ----

    pub fn list_proxy_subscriptions(&self) -> Result<Vec<ProxySubscription>> {
        proxy_pool::list_subscriptions(&self.store)
    }

    pub fn create_proxy_subscription(
        &self,
        input: &ProxySubscriptionInput,
    ) -> Result<ProxySubscription> {
        proxy_pool::create_subscription(&self.store, input)
    }

    pub fn delete_proxy_subscription(&self, id: &str) -> Result<()> {
        proxy_pool::delete_subscription(&self.store, id)
    }

    pub async fn pull_proxy_subscription(&self, id: &str) -> Result<SubscriptionPullResult> {
        proxy_pool::pull_subscription(&self.store, self.secrets.as_ref(), id).await
    }

    pub fn auto_assign_proxies(&self, env_ids: &[String]) -> Result<usize> {
        let count = proxy_pool::auto_assign_proxies(&self.store, env_ids)?;
        for id in env_ids {
            self.changed(id);
        }
        Ok(count)
    }

    // ---- Pillar II: 扩展管理与内置翻译 ----

    pub fn list_extensions(&self) -> Result<Vec<ExtensionItem>> {
        extensions::list_extensions(&self.store)
    }

    pub fn import_extension_local(&self, src: &Path) -> Result<ExtensionItem> {
        extensions::import_local(&self.store, &self.data_dir.join("extensions"), src)
    }

    pub async fn install_extension_cws(&self, id_or_url: &str) -> Result<ExtensionItem> {
        extensions::install_from_cws(&self.store, &self.data_dir.join("extensions"), id_or_url)
            .await
    }

    pub fn set_extension_default(&self, id: &str, enabled: bool) -> Result<ExtensionItem> {
        extensions::set_default_enabled(&self.store, id, enabled)
    }

    pub fn delete_extension(&self, id: &str) -> Result<()> {
        extensions::delete_extension(&self.store, id)
    }

    pub fn translator_enabled(&self) -> Result<bool> {
        Ok(self.store.setting("builtin_translator_enabled")?.as_deref() == Some("true"))
    }

    pub fn set_translator_enabled(&self, enabled: bool) -> Result<bool> {
        self.store
            .set_setting("builtin_translator_enabled", if enabled { "true" } else { "false" })?;
        Ok(enabled)
    }

    // ---- Pillar II: Cookie、批量打开网址、窗口平铺、DOM 群控与 RPA ----

    fn running_cdp(&self, env_id: &str) -> Result<Arc<Cdp>> {
        let slots = self.slots();
        slots
            .get(env_id)
            .filter(|s| s.state == RunState::Running)
            .and_then(|s| s.live.as_ref())
            .map(|l| l.cdp.clone())
            .ok_or_else(|| Error::Conflict("环境未在运行，请先启动环境".into()))
    }

    fn all_running_cdps(&self, filter_ids: Option<&[String]>) -> Vec<(String, Arc<Cdp>)> {
        let slots = self.slots();
        slots
            .iter()
            .filter(|(id, s)| {
                s.state == RunState::Running
                    && filter_ids.is_none_or(|ids| ids.iter().any(|x| x == *id))
            })
            .filter_map(|(id, s)| s.live.as_ref().map(|l| (id.clone(), l.cdp.clone())))
            .collect()
    }

    pub async fn export_cookies(&self, env_id: &str) -> Result<Vec<serde_json::Value>> {
        let cdp = self.running_cdp(env_id)?;
        sync::export_cookies(&cdp).await
    }

    pub async fn import_cookies(
        &self,
        env_id: &str,
        cookies: &[serde_json::Value],
    ) -> Result<usize> {
        let cdp = self.running_cdp(env_id)?;
        sync::import_cookies(&cdp, cookies).await
    }

    pub async fn broadcast_open_url(&self, url: &str, env_ids: Option<&[String]>) -> Result<usize> {
        let cdps: Vec<Arc<Cdp>> =
            self.all_running_cdps(env_ids).into_iter().map(|(_, c)| c).collect();
        sync::broadcast_open_url(&cdps, url).await
    }

    pub async fn tile_windows(
        &self,
        opts: &TileOptions,
        env_ids: Option<&[String]>,
    ) -> Result<usize> {
        let cdps: Vec<Arc<Cdp>> =
            self.all_running_cdps(env_ids).into_iter().map(|(_, c)| c).collect();
        sync::tile_windows(&cdps, opts).await
    }

    pub async fn start_dom_sync(
        &self,
        master_env_id: &str,
        follower_env_ids: &[String],
    ) -> Result<SyncStatus> {
        let master_cdp = self.running_cdp(master_env_id)?;
        let followers: Vec<(String, Arc<Cdp>)> = follower_env_ids
            .iter()
            .filter(|id| id.as_str() != master_env_id)
            .filter_map(|id| self.running_cdp(id).ok().map(|c| (id.clone(), c)))
            .collect();
        self.sync.start(master_env_id.to_string(), master_cdp, followers).await
    }

    pub fn stop_dom_sync(&self) -> SyncStatus {
        self.sync.stop();
        self.sync.status()
    }

    pub fn dom_sync_status(&self) -> SyncStatus {
        self.sync.status()
    }

    pub fn list_rpa_flows(&self) -> Result<Vec<RpaFlow>> {
        rpa::list_flows(&self.store)
    }

    pub fn save_rpa_flow(&self, id: Option<&str>, input: &RpaFlowInput) -> Result<RpaFlow> {
        rpa::save_flow(&self.store, id, input)
    }

    pub fn delete_rpa_flow(&self, id: &str) -> Result<()> {
        rpa::delete_flow(&self.store, id)
    }

    pub async fn run_rpa_flow(&self, flow_id: &str, env_id: &str) -> Result<RpaRunReport> {
        let flow = rpa::list_flows(&self.store)?
            .into_iter()
            .find(|f| f.id == flow_id)
            .ok_or(Error::NotFound("RPA 流程"))?;
        let cdp = self.running_cdp(env_id)?;
        rpa::run_steps_on_cdp(&cdp, &flow.id, env_id, &flow.steps).await
    }

    pub fn list_rpa_schedules(&self) -> Result<Vec<RpaSchedule>> {
        rpa::list_schedules(&self.store)
    }

    pub fn create_rpa_schedule(&self, input: &RpaScheduleInput) -> Result<RpaSchedule> {
        rpa::create_schedule(&self.store, input)
    }

    pub fn set_rpa_schedule_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        rpa::set_schedule_enabled(&self.store, id, enabled)
    }

    pub fn delete_rpa_schedule(&self, id: &str) -> Result<()> {
        rpa::delete_schedule(&self.store, id)
    }

    // ---- Pillar II: 系统设置（开机自启 / 界面语言） ----

    pub fn autostart_enabled(&self) -> Result<bool> {
        autostart::is_enabled()
    }

    pub fn set_autostart_enabled(&self, enabled: bool, exe_path: &Path) -> Result<bool> {
        autostart::set_enabled(enabled, exe_path)
    }

    pub fn ui_language(&self) -> Result<String> {
        Ok(self.store.setting("ui_language")?.unwrap_or_else(|| "zh-CN".into()))
    }

    pub fn set_ui_language(&self, lang: &str) -> Result<String> {
        let valid = ["zh-CN", "zh-TW", "en", "ja", "ko", "ru", "vi"];
        if !valid.contains(&lang) {
            return Err(Error::Invalid("不支持的界面语言代码".into()));
        }
        self.store.set_setting("ui_language", lang)?;
        Ok(lang.into())
    }

    // ---- Pillar IV: 签名内核更新与多版本回退 ----

    pub fn kernels_dir(&self) -> PathBuf {
        self.data_dir.join("kernels")
    }

    pub fn set_kernel_updater_config(&self, input: &KernelUpdaterConfigInput) -> Result<()> {
        kernel_updater::save_config(&self.store, input)
    }

    pub fn ensure_default_kernel_updater_config(&self) -> Result<()> {
        kernel_updater::ensure_default_config(&self.store)
    }

    pub async fn check_kernel_update(&self) -> Result<KernelUpdateStatus> {
        kernel_updater::check_update(&self.store, &self.kernels_dir()).await
    }

    pub async fn install_latest_kernel(&self) -> Result<InstalledKernel> {
        let status = self.check_kernel_update().await?;
        let latest = status.latest.ok_or_else(|| {
            Error::Network("尚未配置内核更新清单地址或当前平台没有可安装的内核包".into())
        })?;
        let has_running = !self.all_running_cdps(None).is_empty();
        kernel_updater::download_and_install(&self.store, &self.kernels_dir(), &latest, has_running)
            .await
    }

    pub fn rollback_kernel(&self, target_id: &str) -> Result<InstalledKernel> {
        let has_running = !self.all_running_cdps(None).is_empty();
        kernel_updater::rollback_kernel(&self.kernels_dir(), target_id, has_running)
    }

    // ---- AI 侧栏 ----

    pub fn ai_config(&self) -> Result<AiConfigView> {
        ai::load_config(&self.store, self.secrets.as_ref())
    }

    pub fn set_ai_config(&self, input: &AiConfigInput) -> Result<AiConfigView> {
        ai::save_config(&self.store, self.secrets.as_ref(), input)
    }

    pub async fn test_ai_config(&self, input: &AiConfigInput) -> Result<AiTestResult> {
        ai::test_connection(&self.store, self.secrets.as_ref(), input).await
    }

    pub async fn ai_chat(&self, req: &ChatRequest) -> Result<ChatReply> {
        let cfg = self.ai_config()?;
        if !cfg.enabled {
            return Err(Error::Conflict("AI 侧栏未开启，请在主控设置中开启".into()));
        }
        let api_key = self.secrets.get(ai::AI_API_KEY_SECRET)?;
        ai::complete_with_mcp(
            &self.store,
            self.secrets.as_ref(),
            &cfg.base_url,
            &cfg.model,
            api_key.as_deref(),
            &cfg.system_prompt,
            req,
        )
        .await
    }

    // ---- 通用 MCP Client ----

    pub fn list_mcp_servers(&self) -> Result<Vec<McpServer>> {
        mcp::list_servers(&self.store, self.secrets.as_ref())
    }

    pub fn save_mcp_server(&self, id: Option<&str>, input: &McpServerInput) -> Result<McpServer> {
        mcp::save_server(&self.store, self.secrets.as_ref(), id, input)
    }

    pub fn set_mcp_server_enabled(&self, id: &str, enabled: bool) -> Result<McpServer> {
        mcp::set_server_enabled(&self.store, self.secrets.as_ref(), id, enabled)
    }

    pub fn delete_mcp_server(&self, id: &str) -> Result<()> {
        mcp::delete_server(&self.store, self.secrets.as_ref(), id)
    }

    pub async fn discover_mcp_server(&self, id: &str) -> Result<McpDiscoveryResult> {
        mcp::discover_server(&self.store, self.secrets.as_ref(), id).await
    }

    pub async fn call_mcp_tool(
        &self,
        server_id: &str,
        tool_name: &str,
        arguments: serde_json::Value,
    ) -> Result<McpToolCallResult> {
        mcp::call_tool(&self.store, self.secrets.as_ref(), server_id, tool_name, arguments).await
    }

    pub async fn list_enabled_mcp_tools(&self) -> Result<Vec<McpTool>> {
        mcp::list_enabled_tools(&self.store, self.secrets.as_ref()).await
    }

    async fn forward_saved(&self, proxy: &Proxy) -> Result<Forwarder> {
        forward(&proxy.input, self.secrets.get(&proxy_key(&proxy.id))?).await
    }

    /// `proxy` 是建立转发器时读到的那份。之后改过或删掉了，结果就不属于现在的代理，不写入。
    pub(crate) async fn check_exit(
        &self,
        proxy: &Proxy,
        forwarder: &Forwarder,
    ) -> Result<CheckResult> {
        let result = check(forwarder, &self.check_url()?).await;
        let current = match self.store.proxy(&proxy.id) {
            Err(Error::NotFound(_)) => return result,
            current => current?,
        };
        if current.updated_at == proxy.updated_at {
            let found = result.as_ref().ok();
            self.store.record_check(
                &proxy.id,
                found.map(|r| r.ip.as_str()),
                found.and_then(|r| r.country.as_deref()),
            )?;
        }
        result
    }

    // ---- 启动和停止 ----

    /// 启动环境，等它就绪。已在运行则直接返回。
    pub async fn start(self: &Arc<Self>, id: &str) -> Result<()> {
        let (kept_home, cancel) = {
            let mut slots = self.slots();
            if self.closing.load(Ordering::Relaxed) {
                return Err(Error::Conflict("应用正在退出".into()));
            }
            let env = self.store.environment(id)?;
            if env.deleted_at.is_some() {
                return Err(Error::Conflict("环境在回收站里，请先恢复".into()));
            }
            let slot = slots.entry(env.id).or_default();
            match slot.state {
                RunState::Running => return Ok(()),
                RunState::Starting => return Err(Error::Conflict("环境正在启动".into())),
                RunState::Stopping => return Err(Error::Conflict("环境正在停止".into())),
                RunState::Stopped | RunState::Crashed => {}
            }
            slot.crashed = slot.state == RunState::Crashed;
            slot.state = RunState::Starting;
            slot.cancel = Arc::default();
            // 只有异常退出的环境还留着首页。
            (self.homes().contains_key(id), slot.cancel.clone())
        };
        self.changed(id);
        // 放进独立任务：调用方中途放弃（例如断开 HTTP 请求）时，状态不会卡在启动中。
        let (manager, id) = (self.clone(), id.to_string());
        let task = tokio::spawn(async move {
            let result = manager.launch(&id, kept_home, &cancel).await;
            if result.is_err() {
                let mut slots = manager.slots();
                let crashed = slots.get(&id).is_some_and(|slot| slot.crashed);
                let state = if crashed { RunState::Crashed } else { RunState::Stopped };
                slots.insert(id.clone(), Slot { state, ..Default::default() });
                // 原来的首页要留给以后恢复的标签页。
                if !kept_home {
                    manager.homes().remove(&id);
                }
            }
            manager.changed(&id);
            result
        });
        task.await.map_err(|e| Error::Browser(e.to_string()))?
    }

    async fn launch(self: &Arc<Self>, id: &str, kept_home: bool, cancel: &Notify) -> Result<()> {
        let kernel = self.kernel.as_ref().ok_or(Error::KernelMissing)?;
        let env = self.store.environment(id)?;
        if env.kernel_major.is_some_and(|used| used > kernel.major) {
            return Err(Error::Conflict("这个环境用过更新的内核，不能用旧内核打开".into()));
        }
        let dir = self.env_dir(id);
        std::fs::create_dir_all(&dir)?;
        if let Some(pid) = process::owner(&dir) {
            return Err(Error::Conflict(format!("环境数据正被另一个进程（{pid}）使用")));
        }
        // 应用重启后内存里没有记录，再看浏览器自己记的。
        let restore_tabs = {
            let mut slots = self.slots();
            let slot = slots.entry(id.into()).or_default();
            slot.crashed |= crashed_on_disk(&dir);
            slot.crashed
        };

        let proxy = env.input.proxy_id.as_deref().map(|id| self.store.proxy(id)).transpose()?;
        let mut exit_country = proxy.as_ref().and_then(|p| p.last_exit_country.clone());
        let mut exit_ip = proxy.as_ref().and_then(|p| p.last_exit_ip.clone());
        let (forwarder, link) = match &proxy {
            Some(proxy) => {
                let forwarder = Arc::new(self.forward_saved(proxy).await?);
                // 检测可能要等十几秒，退出应用时不等它；偶发抖动自动重试一次。
                let mut attempt = 0;
                let result = loop {
                    attempt += 1;
                    let res = tokio::select! {
                        checked = self.check_exit(proxy, &forwarder) => checked,
                        _ = cancel.notified() => {
                            return Err(Error::Conflict("启动已取消".into()));
                        }
                    };
                    match res {
                        Ok(ok) => break ok,
                        Err(_) if attempt < 2 => {
                            tokio::time::sleep(Duration::from_millis(600)).await;
                        }
                        Err(err) => return Err(err),
                    }
                };
                exit_ip = Some(result.ip.clone());
                if result.country.is_some() {
                    exit_country = result.country.clone();
                }
                let link = Link {
                    proxy: proxy.clone(),
                    forwarder: Arc::downgrade(&forwarder),
                    check: Checked::new(Ok(result)),
                };
                (Some(forwarder), Some(link))
            }
            None => (None, None),
        };

        let active_fp = env
            .input
            .fingerprint
            .as_ref()
            .filter(|fp| fp.enabled)
            .map(|fp| fp.resolved_for_launch(exit_country.as_deref()));
        let fp_path = if let Some(fp) = &active_fp {
            Some(write_fingerprint_file(&dir, fp, exit_ip.as_deref(), exit_country.as_deref())?)
        } else {
            let stale = dir.join("bottreas_fingerprint.json");
            if stale.exists() {
                let _ = std::fs::remove_file(stale);
            }
            None
        };

        // 首页服务还用来读取环境信息，所以不打开首页时也要启动，读完再关。
        if kept_home {
            if let Some(home) = self.homes().get(id) {
                home.relink(link);
            }
        } else if let Ok(home) = Home::start(Arc::downgrade(self), id, link).await {
            self.homes().insert(id.into(), home);
        }
        let home_url = self.homes().get(id).map(Home::url);
        let ai_enabled = self.ai_config().is_ok_and(|c| c.enabled);
        let (first_page, keep_home) = if restore_tabs {
            forget_crash(&dir)?;
            // 恢复的标签页里，首页的旧地址已失效时，另外打开新的。
            let reopen = !kept_home && env.input.start_url.is_none();
            (FirstPage::Restore(home_url.filter(|_| reopen)), kept_home || reopen || ai_enabled)
        } else if let Some(url) = &env.input.start_url {
            (FirstPage::Url(url.clone()), ai_enabled)
        } else {
            // 首页只是方便查看，开不了不该挡住环境。
            (home_url.map_or(FirstPage::NewTab, FirstPage::Url), true)
        };

        let mut extension_dirs: Vec<PathBuf> = Vec::new();
        let bridge_url = self.homes().get(id).map(Home::url);
        if ai_enabled && let Some(bridge) = &bridge_url {
            extension_dirs.push(ai::write_extension(&dir, bridge, &env.input.name)?);
        }
        let extra_exts = extensions::resolve_env_extension_dirs(
            &self.store,
            &env.input.extensions,
            &dir,
            bridge_url.as_deref(),
        )?;
        extension_dirs.extend(extra_exts);

        let port = forwarder.as_ref().map(|f| f.port());
        let args = arguments(
            &env,
            &dir,
            port,
            first_page,
            &kernel.extra_args,
            active_fp.as_ref().zip(fp_path.as_deref()),
            &extension_dirs,
        );
        let (mut child, cdp) = process::spawn(kernel, &dir, &args)?;
        let pid = child.id().ok_or_else(|| Error::Browser("浏览器启动后立即退出".into()))?;
        let ready = timeout(READY_TIMEOUT, async {
            loop {
                tokio::select! {
                    _ = child.wait() => break Err(Error::Browser("浏览器启动后立即退出".into())),
                    answer = cdp.call("Browser.getVersion", json!({})) => if answer.is_ok() {
                        break Ok(());
                    } else {
                        // 管道断开时立刻返回错误，等 child.wait 给出结论。
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    },
                }
            }
        })
        .await
        .unwrap_or_else(|_| Err(Error::Browser("浏览器 30 秒内没有就绪".into())))
        .and_then(|()| self.store.mark_started(id, kernel.major));
        if let Err(error) = ready {
            process::kill_group(pid);
            let _ = child.wait().await;
            return Err(error);
        }

        let cdp = Arc::new(cdp);
        if let Some(fp) = &active_fp {
            apply_fingerprint_via_cdp(&cdp, fp, kernel.major).await;
        }
        // 先当作没读到，读到了再更新。只是供查看的信息，存不了也不影响使用。
        let _ = self.store.save_overview(id, None);
        let (reader, home) = {
            let mut homes = self.homes();
            let reader = homes.get(id).map(Home::reader);
            // 不打开首页时，读完就关闭它的服务。
            (reader, if keep_home { None } else { homes.remove(id) })
        };
        let reading = reader.map(|reader| {
            let (first, ready) = oneshot::channel();
            let (manager, id, cdp) = (self.clone(), id.to_string(), cdp.clone());
            let task = tokio::spawn(async move {
                manager.read_overview(&id, reader, &cdp, first).await;
                drop(home);
            });
            (task, ready)
        });
        let reading = match reading {
            Some((task, ready)) => {
                let _ = timeout(READ_WAIT, ready).await;
                Some(task)
            }
            None => None,
        };

        let (exit, exited) = watch::channel(false);
        let live = Live {
            cdp,
            ticket: Uuid::new_v4().simple().to_string(),
            pid,
            forwarder,
            proxy: proxy.map(|p| (p.id, p.updated_at)),
            fingerprint: env.input.fingerprint.clone(),
            exited,
        };
        self.slots().insert(
            id.into(),
            Slot { state: RunState::Running, live: Some(live), ..Default::default() },
        );

        let (manager, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            let clean = child.wait().await.is_ok_and(|status| status.success());
            // 等它结束再改状态，不会影响下一次启动的读取。
            if let Some(reading) = reading {
                reading.abort();
                let _ = reading.await;
            }
            {
                let mut slots = manager.slots();
                let slot = slots.entry(id.clone()).or_default();
                // 用户自己退出浏览器也是正常停止。
                let stopped = clean || slot.state == RunState::Stopping;
                slot.state = if stopped { RunState::Stopped } else { RunState::Crashed };
                if stopped {
                    // 关不掉而强制结束的也算正常停止，下次不恢复标签页。
                    let _ = forget_crash(&manager.env_dir(&id));
                    manager.homes().remove(&id);
                }
                // 转发端口随 Live 一起关闭。
                slot.live = None;
            }
            let _ = exit.send(true);
            manager.changed(&id);
        });
        Ok(())
    }

    /// 读取环境信息并保存。`first` 在有了第一份结果，或确定没有结果时完成。
    async fn read_overview(&self, id: &str, reader: Reader, cdp: &Cdp, first: oneshot::Sender<()>) {
        let mut first = Some(first);
        loop {
            let finished = reader
                .read(cdp, |values, done| {
                    // 让路之后重读时，不用不全的结果覆盖已有的。
                    if done || first.is_some() {
                        let _ = self.store.save_overview(id, Some(&values));
                        self.changed(id);
                    }
                    if !done && let Some(first) = first.take() {
                        let _ = first.send(());
                    }
                })
                .await;
            reader.finish();
            // 到这里页面已经关闭。
            first.take();
            if finished {
                return;
            }
        }
    }

    /// 停止环境，等进程退出。没在运行则直接返回。
    pub async fn stop(&self, id: &str) -> Result<()> {
        self.store.environment(id)?;
        let (cdp, pid, mut exited) = {
            let mut slots = self.slots();
            let Some(slot) = slots.get_mut(id) else { return Ok(()) };
            if slot.state == RunState::Starting {
                return Err(Error::Conflict("环境正在启动，请稍后再停止".into()));
            }
            let Some(live) = &slot.live else { return Ok(()) };
            slot.state = RunState::Stopping;
            (live.cdp.clone(), live.pid, live.exited.clone())
        };
        self.changed(id);
        let _ = timeout(CLOSE_TIMEOUT, async {
            let _ = cdp.call("Browser.close", json!({})).await;
            let _ = exited.wait_for(|exited| *exited).await;
        })
        .await;
        if !*exited.borrow() {
            process::kill_group(pid);
            let _ = exited.wait_for(|exited| *exited).await;
        }
        Ok(())
    }

    /// 同时停止所有环境，包括正在启动的。退出应用前调用，之后不能再启动环境。
    pub async fn stop_all(self: &Arc<Self>) {
        let ids: Vec<String> = {
            let slots = self.slots();
            self.closing.store(true, Ordering::Relaxed);
            slots.keys().cloned().collect()
        };
        let mut tasks = tokio::task::JoinSet::new();
        for id in ids {
            let manager = self.clone();
            tasks.spawn(async move {
                manager.settle(&id).await;
                manager.stop(&id).await
            });
        }
        tasks.join_all().await;
    }

    /// 等正在进行的启动有结果。还在检测代理的直接放弃；浏览器已打开的等它就绪，
    /// 之后才能正常关闭，不丢登录数据。
    async fn settle(&self, id: &str) {
        // 先订阅再看状态，不会漏掉中间的变化。
        let mut changes = self.subscribe();
        loop {
            match self.slots().get(id) {
                Some(slot) if slot.state == RunState::Starting => slot.cancel.notify_one(),
                _ => return,
            }
            if let Err(broadcast::error::RecvError::Closed) = changes.recv().await {
                return;
            }
        }
    }

    /// 有环境没停下来，退出前要先问用户。
    pub fn busy(&self) -> bool {
        let idle = [RunState::Stopped, RunState::Crashed];
        self.slots().values().any(|slot| !idle.contains(&slot.state))
    }

    /// 运行中环境的 CDP 票据。每次启动都会换。
    pub fn ticket(&self, id: &str) -> Option<String> {
        self.slots().get(id)?.live.as_ref().map(|live| live.ticket.clone())
    }

    pub fn cdp(&self, id: &str) -> Option<Arc<Cdp>> {
        self.slots().get(id)?.live.as_ref().map(|live| live.cdp.clone())
    }

    pub(crate) fn changed(&self, id: &str) {
        let _ = self.changes.send(id.into());
    }

    /// 上次主控意外退出时可能留下的浏览器。正常情况下管道断开后它们会自己退出。
    fn kill_leftovers(&self) -> Result<()> {
        for entry in std::fs::read_dir(self.data_dir.join("envs"))? {
            if let Some(pid) = process::owner(&entry?.path()) {
                process::kill_group(pid);
            }
        }
        Ok(())
    }
}

/// 删除环境目录。浏览器退出后，记录崩溃的进程还会在里面收尾片刻，
/// 删除时可能遇到“目录非空”，稍等再删。
fn remove_data(dir: &Path) -> std::io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match std::fs::remove_dir_all(dir) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) if e.kind() == ErrorKind::DirectoryNotEmpty && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            result => return result,
        }
    }
}

async fn forward(input: &ProxyInput, password: Option<String>) -> Result<Forwarder> {
    Forwarder::start(Upstream {
        scheme: input.scheme,
        host: input.host.clone(),
        port: input.port,
        username: input.username.clone(),
        password,
        tls: default_tls(),
    })
    .await
}

const CRASHED: &str = r#""exit_type":"Crashed""#;
const NORMAL: &str = r#""exit_type":"Normal""#;

fn crashed_on_disk(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("Default").join("Preferences"))
        .is_ok_and(|text| text.contains(CRASHED))
}

/// 配置里记着异常退出时，Chromium 会忽略 `--restore-last-session`，只开一个新标签页。
/// 没有配置时它也不恢复，所以补一份最小的。只在浏览器没有运行时调用。
fn forget_crash(dir: &Path) -> Result<()> {
    let profile = dir.join("Default");
    let path = profile.join("Preferences");
    let fixed = match std::fs::read_to_string(&path) {
        Ok(text) if text.contains(CRASHED) => text.replace(CRASHED, NORMAL),
        // 首次启动约十秒内就崩溃时，标签页已有记录，配置还没写。
        Err(error) if error.kind() == ErrorKind::NotFound && profile.is_dir() => {
            format!(r#"{{"profile":{{{NORMAL}}}}}"#)
        }
        _ => return Ok(()),
    };
    // 先写到旁边再换名，中途断电不会毁掉配置。
    let temporary = path.with_extension("bottreas");
    std::fs::write(&temporary, fixed)?;
    std::fs::rename(&temporary, &path)?;
    Ok(())
}

enum FirstPage {
    Url(String),
    /// 恢复上次的标签页，再另外打开一个网址。
    Restore(Option<String>),
    NewTab,
}

fn write_fingerprint_file(
    dir: &Path,
    fp: &FingerprintConfig,
    exit_ip: Option<&str>,
    exit_country: Option<&str>,
) -> Result<PathBuf> {
    fp.validate()?;
    let payload = fp.to_kernel_json(exit_ip, exit_country);
    if !payload["version"].is_i64() || payload["seed"].as_str().is_none_or(|s| s.is_empty()) {
        return Err(Error::Invalid("指纹档案缺少 version 或 seed，拒绝启动".into()));
    }
    let path = dir.join("bottreas_fingerprint.json");
    let temporary = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(&payload).expect("指纹配置总能序列化为 JSON");
    std::fs::write(&temporary, &bytes)?;
    std::fs::rename(&temporary, &path)?;
    Ok(path)
}

/// 在内核 C++ 补丁尚未重编前，通过 CDP 辅助下发时区、语言与 UA/Client Hints 覆盖。
/// 属于尽力而为的兼容桥接，失败不阻断环境启动。
async fn apply_fingerprint_via_cdp(cdp: &Cdp, fp: &FingerprintConfig, kernel_major: u32) {
    let Ok(targets) = cdp.call("Target.getTargets", json!({})).await else { return };
    let Some(list) = targets["targetInfos"].as_array() else { return };
    for target in list {
        if target["type"].as_str() != Some("page") {
            continue;
        }
        let Some(target_id) = target["targetId"].as_str() else { continue };
        let Ok(attached) = cdp
            .call("Target.attachToTarget", json!({"targetId": target_id, "flatten": true}))
            .await
        else {
            continue;
        };
        let Some(session_id) = attached["sessionId"].as_str() else { continue };
        let _ = cdp
            .call_session(
                session_id,
                "Emulation.setTimezoneOverride",
                json!({"timezoneId": fp.timezone}),
            )
            .await;
        if let Some(lang) = fp.languages.first() {
            let _ = cdp
                .call_session(session_id, "Emulation.setLocaleOverride", json!({"locale": lang}))
                .await;
        }
        let accept_language = fp.languages.join(",");
        let _ = cdp
            .call_session(
                session_id,
                "Emulation.setUserAgentOverride",
                json!({
                    "userAgent": fp.user_agent,
                    "acceptLanguage": accept_language,
                    "platform": fp.platform,
                    "userAgentMetadata": fp.client_hints_metadata(kernel_major),
                }),
            )
            .await;
        let _ = cdp.call("Target.detachFromTarget", json!({"sessionId": session_id})).await;
    }
}

fn arguments(
    env: &Environment,
    dir: &Path,
    proxy_port: Option<u16>,
    first_page: FirstPage,
    extra: &[String],
    fingerprint: Option<(&FingerprintConfig, &Path)>,
    extension_dirs: &[PathBuf],
) -> Vec<OsString> {
    let mut data_dir = OsString::from("--user-data-dir=");
    data_dir.push(dir);
    let mut args: Vec<OsString> = vec![
        data_dir,
        "--remote-debugging-pipe".into(),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-features=DnsOverHttpsUpgrade".into(),
        format!("--bottreas-env-name={}", env.input.name).into(),
        format!("--bottreas-env-color={}", env.input.color).into(),
    ];
    let mut disable_webrtc = false;
    if let Some((fp, fp_path)) = fingerprint {
        let mut fp_arg = OsString::from("--bottreas-fingerprint=");
        fp_arg.push(fp_path);
        args.push(fp_arg);
        if let Some(lang) = fp.languages.first() {
            args.push(format!("--lang={lang}").into());
        }
        if !fp.languages.is_empty() {
            args.push(format!("--accept-lang={}", fp.languages.join(",")).into());
        }
        args.push(format!("--window-size={},{}", fp.screen_width, fp.screen_height).into());
        if fp.webrtc_mode == WebRtcMode::Disabled {
            disable_webrtc = true;
        }
    }
    if let Some(port) = proxy_port {
        args.push(format!("--proxy-server=socks5://127.0.0.1:{port}").into());
        disable_webrtc = true;
        args.push("--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1".into());
    } else {
        // 直连环境显式禁用系统代理，防止 Clash/Surge 等本机代理串流。
        args.push("--no-proxy-server".into());
    }
    if disable_webrtc {
        // 不是 --force-webrtc-ip-handling-policy：那个在完整浏览器里不起作用，UDP 会直连。
        args.push("--webrtc-ip-handling-policy=disable_non_proxied_udp".into());
    }
    if !extension_dirs.is_empty() {
        let mut ext_arg = OsString::from("--load-extension=");
        for (i, d) in extension_dirs.iter().enumerate() {
            if i > 0 {
                ext_arg.push(",");
            }
            ext_arg.push(d);
        }
        args.push(ext_arg);
    }
    args.extend(extra.iter().map(OsString::from));
    match first_page {
        FirstPage::Url(url) => {
            args.push(url.into());
            for extra_url in &env.input.extra_urls {
                args.push(extra_url.into());
            }
        }
        FirstPage::Restore(url) => {
            args.push("--restore-last-session".into());
            args.extend(url.map(OsString::from));
        }
        FirstPage::NewTab => {
            for extra_url in &env.input.extra_urls {
                args.push(extra_url.into());
            }
        }
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(proxy_port: Option<u16>, first_page: FirstPage) -> Vec<String> {
        let env = Environment {
            id: "id".into(),
            input: EnvInput::named("一号店 --no-sandbox"),
            kernel_major: None,
            created_at: 0,
            last_started_at: None,
            deleted_at: None,
        };
        arguments(&env, Path::new("/data/envs/id"), proxy_port, first_page, &[], None, &[])
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect()
    }

    #[test]
    fn direct_environment_has_no_proxy_flags() {
        let args = args(None, FirstPage::Url("https://example.com/".into()));
        assert!(args.contains(&"--user-data-dir=/data/envs/id".into()));
        assert!(args.contains(&"--no-proxy-server".into()));
        assert!(!args.iter().any(|a| a.starts_with("--proxy-server=") || a.contains("resolver")));
        assert_eq!(args.last().unwrap(), "https://example.com/");
    }

    #[test]
    fn proxied_environment_blocks_dns_and_webrtc_leaks() {
        let args = args(Some(4000), FirstPage::NewTab);
        assert!(args.contains(&"--proxy-server=socks5://127.0.0.1:4000".into()));
        assert!(args.contains(&"--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1".into()));
        let webrtc = "--webrtc-ip-handling-policy=disable_non_proxied_udp";
        assert!(args.contains(&webrtc.into()));
    }

    #[test]
    fn name_cannot_add_a_flag_and_sandbox_stays_on() {
        assert!(!args(None, FirstPage::NewTab).contains(&"--no-sandbox".into()));
    }

    #[test]
    fn removing_data_waits_for_a_process_that_is_still_writing() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("env");
        std::fs::create_dir_all(data.join("Crashpad")).unwrap();
        let busy = data.join("Crashpad");
        let (started, wait) = std::sync::mpsc::channel();
        let writer = std::thread::spawn(move || {
            let end = Instant::now() + Duration::from_millis(300);
            for n in 0.. {
                if Instant::now() > end || std::fs::write(busy.join(n.to_string()), "").is_err() {
                    break;
                }
                if n == 100 {
                    started.send(()).unwrap();
                }
            }
        });
        wait.recv().unwrap();
        remove_data(&data).unwrap();
        writer.join().unwrap();
        assert!(!data.exists());
        // 没启动过的环境没有目录。
        remove_data(&data).unwrap();
    }

    #[test]
    fn forgetting_a_crash_keeps_other_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("Default");
        let path = profile.join("Preferences");
        // 还没用过的环境不创建任何东西。
        forget_crash(dir.path()).unwrap();
        assert!(!profile.exists());

        std::fs::create_dir(&profile).unwrap();
        forget_crash(dir.path()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, r#"{"profile":{"exit_type":"Normal"}}"#);

        std::fs::write(&path, r#"{"a":1,"profile":{"exit_type":"Crashed","name":"x"}}"#).unwrap();
        assert!(crashed_on_disk(dir.path()));
        forget_crash(dir.path()).unwrap();
        assert!(!crashed_on_disk(dir.path()));
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, r#"{"a":1,"profile":{"exit_type":"Normal","name":"x"}}"#);
    }

    #[test]
    fn restoring_tabs_does_not_open_the_start_page() {
        assert_eq!(args(None, FirstPage::Restore(None)).last().unwrap(), "--restore-last-session");
    }
}
