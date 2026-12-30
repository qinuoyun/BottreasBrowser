//! BottreasBrowser 的桌面外壳：把界面接到主控核心。

pub mod api;
pub mod commands;
mod kernel;
mod shell;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bottreas_core::Error;
use bottreas_core::manager::{Config, Manager};
use bottreas_core::secrets::{KeyringStore, SecretStore};
use bottreas_core::store::now_ms;
use serde::Serialize;
use tauri::{App, AppHandle, Emitter, Manager as _, Runtime};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_log::{RotationStrategy, Target, TargetKind};
use tokio::sync::broadcast::error::RecvError;

use crate::api::ApiControl;
use crate::commands::Desktop;

/// 数据目录名，也是钥匙串里的服务名。开发版和正式版互不影响。
const ID: &str =
    if cfg!(debug_assertions) { "com.bottreas.browser.dev" } else { "com.bottreas.browser" };

const ENVIRONMENT_CHANGED: &str = "environment-changed";
const PURGE_INTERVAL: Duration = Duration::from_secs(60 * 60);

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(commands::handler())
        .setup(|app| {
            if let Err(error) = start(app) {
                // 多半是另一个主控正在使用这份数据。说明原因后退出，不打开窗口。
                let handle = app.handle().clone();
                app.dialog()
                    .message(error.to_string())
                    .title("BottreasBrowser 无法启动")
                    .show(move |_| handle.exit(1));
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Tauri 配置有误")
        .run(shell::on_event);
}

fn start<R: Runtime>(app: &App<R>) -> Result<(), Box<dyn std::error::Error>> {
    let data_dir = data_dir(app)?;
    let log_dir = data_dir.join("logs");
    std::fs::create_dir_all(&log_dir)?;
    app.handle().plugin(log_plugin(&log_dir))?;

    let secrets: Arc<dyn SecretStore> = Arc::new(KeyringStore::new(ID));
    let resource_dir = app.path().resource_dir().ok();
    let kernel = kernel::find(&data_dir, resource_dir.as_deref());
    let config = Config { data_dir, kernel, secrets: secrets.clone() };
    let manager = Manager::open(config)?;
    if let Err(error) = manager.ensure_default_kernel_updater_config() {
        log::warn!("初始化默认内核更新源失败：{error}");
    }
    log::info!("已启动，内核：{}", manager.kernel().map_or("缺失", |k| &k.version));

    app.manage(Desktop { api: ApiControl::new(manager.clone(), secrets), manager, log_dir });
    spawn_background(app.handle());
    shell::create(app)?;
    Ok(())
}

fn data_dir<R: Runtime>(app: &App<R>) -> tauri::Result<PathBuf> {
    if cfg!(debug_assertions)
        && let Some(dir) = std::env::var_os("BOTTREAS_DATA_DIR")
    {
        return Ok(dir.into());
    }
    Ok(app.path().local_data_dir()?.join(ID))
}

fn log_plugin<R: Runtime>(dir: &Path) -> tauri::plugin::TauriPlugin<R> {
    let file = TargetKind::Folder { path: dir.into(), file_name: Some("bottreas".into()) };
    tauri_plugin_log::Builder::new()
        .clear_targets()
        .targets([Target::new(file), Target::new(TargetKind::Stderr)])
        // 依赖库的详细日志可能带有地址，只留警告。
        .level(log::LevelFilter::Warn)
        .level_for("bottreas_desktop", log::LevelFilter::Info)
        .max_file_size(5 * 1024 * 1024)
        .rotation_strategy(RotationStrategy::KeepOne)
        .build()
}

#[derive(Clone, Serialize)]
struct EnvironmentChanged {
    id: String,
}

fn spawn_background<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    let mut changes = app.state::<Desktop>().manager.subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            let id = match changes.recv().await {
                Ok(id) => id,
                // 漏掉几条没关系，界面收到任何一条都会重读整个列表。
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            };
            let _ = handle.emit(ENVIRONMENT_CHANGED, EnvironmentChanged { id });
        }
    });

    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        // 按保存的配置开启本机 API，不等界面来问。
        if let Err(error) = handle.state::<Desktop>().api.status().await {
            log::warn!("读取本机 API 配置失败：{}", error.code());
        }
    });

    let manager = app.state::<Desktop>().manager.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let manager = manager.clone();
            let purge = move || manager.purge_expired(now_ms());
            match tauri::async_runtime::spawn_blocking(purge).await {
                Ok(Ok(0)) => {}
                Ok(Ok(count)) => log::info!("清理了回收站里到期的 {count} 个环境"),
                Ok(Err(error)) => log::warn!("清理回收站失败：{}", Error::code(&error)),
                Err(error) => log::warn!("清理回收站中断：{error}"),
            }
            tokio::time::sleep(PURGE_INTERVAL).await;
        }
    });

    // RPA 后台定时调度循环（每 15 秒检查到期任务并在运行中的目标环境上执行）。
    let sched_manager = app.state::<Desktop>().manager.clone();
    tauri::async_runtime::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(15));
        loop {
            ticker.tick().await;
            let Ok(schedules) = sched_manager.list_rpa_schedules() else { continue };
            let now = now_ms();
            for s in schedules {
                if !s.enabled {
                    continue;
                }
                let due =
                    s.last_run_at.is_none_or(|last| now - last >= (s.interval_secs as i64) * 1000);
                if !due {
                    continue;
                }
                let mut ok_count = 0usize;
                let mut err_count = 0usize;
                for env_id in &s.env_ids {
                    match sched_manager.run_rpa_flow(&s.flow_id, env_id).await {
                        Ok(r) if r.ok => ok_count += 1,
                        _ => err_count += 1,
                    }
                }
                let status = format!("ok:{ok_count},err:{err_count}");
                let _ =
                    bottreas_core::rpa::record_schedule_run(&sched_manager.store, &s.id, &status);
            }
        }
    });
}
