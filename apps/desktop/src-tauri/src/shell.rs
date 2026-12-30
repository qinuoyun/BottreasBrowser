//! 窗口、菜单、托盘和退出。

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{App, AppHandle, Manager as _, RunEvent, Runtime, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

use crate::commands::Desktop;

const WINDOW: &str = "main";
const TRAY: &str = "main";
const SHOW: &str = "show";
const QUIT: &str = "quit";

/// 系统直接结束应用时，最多等这么久让环境保存数据。
const FORCED_EXIT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Default)]
struct Quitting {
    asking: AtomicBool,
    started: AtomicBool,
}

/// 要在 `Desktop` 就绪后调用：界面一加载就会调用命令。
pub fn create<R: Runtime>(app: &App<R>) -> tauri::Result<()> {
    app.manage(Quitting::default());
    app.on_menu_event(|app, event| match event.id().as_ref() {
        SHOW => show(app),
        QUIT => ask_to_quit(app),
        _ => {}
    });
    #[cfg(target_os = "macos")]
    app.set_menu(app_menu(app)?)?;

    let menu = Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, SHOW, "打开主窗口", true, None::<&str>)?,
            &MenuItem::with_id(app, QUIT, "退出", true, None::<&str>)?,
        ],
    )?;
    let mut tray = TrayIconBuilder::with_id(TRAY).tooltip("BottreasBrowser").menu(&menu);
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;

    let config = app.config().app.windows.iter().find(|w| w.label == WINDOW);
    let window =
        WebviewWindowBuilder::from_config(app, config.expect("配置里有主窗口"))?.build()?;
    #[cfg(target_os = "macos")]
    window.with_webview(|webview| {
        // 默认只能用 Tab 在输入框之间切换，打开后按钮和链接也可以。
        // SAFETY：macOS 上 inner() 就是这个窗口的 WKWebView，回调在主线程执行。
        unsafe {
            let view = &*webview.inner().cast::<objc2_web_kit::WKWebView>();
            view.configuration().preferences().setTabFocusesLinks(true);
        }
    })?;
    #[cfg(not(target_os = "macos"))]
    let _ = window;
    Ok(())
}

/// 用自己的“退出”：系统自带的那个会直接结束应用，来不及询问。
#[cfg(target_os = "macos")]
fn app_menu<R: Runtime>(app: &App<R>) -> tauri::Result<Menu<R>> {
    use tauri::menu::{PredefinedMenuItem as Item, Submenu};
    let quit = MenuItem::with_id(app, QUIT, "退出 BottreasBrowser", true, Some("CmdOrCtrl+Q"))?;
    Menu::with_items(
        app,
        &[
            &Submenu::with_items(
                app,
                "BottreasBrowser",
                true,
                &[
                    &Item::about(app, Some("关于 BottreasBrowser"), None)?,
                    &Item::separator(app)?,
                    &Item::hide(app, Some("隐藏 BottreasBrowser"))?,
                    &Item::hide_others(app, Some("隐藏其他"))?,
                    &Item::show_all(app, Some("全部显示"))?,
                    &Item::separator(app)?,
                    &quit,
                ],
            )?,
            // 没有这一组，输入框里的复制粘贴快捷键不起作用。
            &Submenu::with_items(
                app,
                "编辑",
                true,
                &[
                    &Item::undo(app, Some("撤销"))?,
                    &Item::redo(app, Some("重做"))?,
                    &Item::separator(app)?,
                    &Item::cut(app, Some("剪切"))?,
                    &Item::copy(app, Some("复制"))?,
                    &Item::paste(app, Some("粘贴"))?,
                    &Item::select_all(app, Some("全选"))?,
                ],
            )?,
            &Submenu::with_items(
                app,
                "窗口",
                true,
                &[
                    &Item::minimize(app, Some("最小化"))?,
                    &Item::close_window(app, Some("关闭窗口"))?,
                ],
            )?,
        ],
    )
}

pub fn on_event<R: Runtime>(app: &AppHandle<R>, event: RunEvent) {
    match event {
        // 关闭窗口只是收到托盘：网页要留着，排队中的批量启动才不会丢。
        RunEvent::WindowEvent { event: WindowEvent::CloseRequested { api, .. }, label, .. } => {
            api.prevent_close();
            if let Some(window) = app.get_webview_window(&label) {
                let _ = window.hide();
            }
        }
        // code 有值表示是我们自己调用的 exit。
        RunEvent::ExitRequested { code: None, api, .. } => {
            api.prevent_exit();
            ask_to_quit(app);
        }
        // 从程序坞退出、注销或关机时不经过 ask_to_quit。正常退出时环境已经停了，不会再等。
        RunEvent::Exit => {
            if let Some(desktop) = app.try_state::<Desktop>() {
                tauri::async_runtime::block_on(async {
                    let _ =
                        tokio::time::timeout(FORCED_EXIT_TIMEOUT, desktop.manager.stop_all()).await;
                });
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show(app),
        _ => {}
    }
}

fn show<R: Runtime>(app: &AppHandle<R>) {
    if app.try_state::<Quitting>().is_some_and(|q| q.started.load(Ordering::Relaxed)) {
        return;
    }
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn ask_to_quit<R: Runtime>(app: &AppHandle<R>) {
    // 没有状态说明启动就失败了，直接退出。
    let Some(desktop) = app.try_state::<Desktop>() else { return app.exit(1) };
    if !desktop.manager.busy() {
        return quit(app);
    }
    if app.state::<Quitting>().asking.swap(true, Ordering::Relaxed) {
        return;
    }
    // 挂在主窗口上。不指定窗口的话，macOS 会让另一个系统进程来显示，容易被挡住。
    show(app);
    let mut dialog = app.dialog().message("正在运行的环境会全部关闭。");
    if let Some(window) = app.get_webview_window(WINDOW) {
        dialog = dialog.parent(&window);
    }
    let handle = app.clone();
    dialog
        .title("退出 BottreasBrowser？")
        .buttons(MessageDialogButtons::OkCancelCustom("退出".into(), "取消".into()))
        .show(move |confirmed| {
            handle.state::<Quitting>().asking.store(false, Ordering::Relaxed);
            if confirmed {
                quit(&handle);
            }
        });
}

fn quit<R: Runtime>(app: &AppHandle<R>) {
    if app.state::<Quitting>().started.swap(true, Ordering::Relaxed) {
        return;
    }
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.hide();
    }
    if let Some(tray) = app.tray_by_id(TRAY) {
        let _ = tray.set_title(Some("正在关闭…"));
        let _ = tray.set_tooltip(Some("BottreasBrowser：正在关闭环境"));
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let desktop = app.state::<Desktop>();
        desktop.api.close().await;
        desktop.manager.stop_all().await;
        app.exit(0);
    });
}
