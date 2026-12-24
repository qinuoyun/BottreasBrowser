//! 用真实的 Chromium 测试。需要环境变量 BOTTREAS_KERNEL 指向可执行文件。
#![cfg(unix)]

mod support;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bottreas_core::cdp::Cdp;
use bottreas_core::manager::{Config, Manager, RunState};
use bottreas_core::model::{EnvInput, ProxyInput, Scheme};
use bottreas_core::process::{Kernel, kill_group, owner};
use bottreas_core::secrets::{MemoryStore, SecretStore, proxy_key};
use serde_json::{Value, json};

fn manager(dir: &Path) -> Arc<Manager> {
    let path = std::env::var("BOTTREAS_KERNEL").expect("请设置 BOTTREAS_KERNEL");
    let extra = vec!["--headless=new".into(), "--use-mock-keychain".into()];
    let kernel = Kernel::detect(Path::new(&path), extra).unwrap();
    let secrets = Arc::new(MemoryStore::default());
    Manager::open(Config { data_dir: dir.into(), kernel: Some(kernel), secrets }).unwrap()
}

async fn wait_state(manager: &Manager, id: &str, state: RunState) {
    for _ in 0..100 {
        if manager.environment(id).unwrap().state == state {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("没有等到 {state:?}：{:?}", manager.environment(id).unwrap().state);
}

async fn cookies(cdp: &Cdp) -> Vec<Value> {
    let result = cdp.call("Storage.getCookies", json!({})).await.unwrap();
    result["cookies"].as_array().unwrap().clone()
}

#[tokio::test]
async fn environments_are_isolated_and_remember_logins() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    let a = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
    let b = manager.create_environment(&EnvInput::named("b")).unwrap().env.id;
    manager.start(&a).await.unwrap();
    manager.start(&b).await.unwrap();

    let expires = 4_000_000_000u64;
    let cookie = json!({"cookies": [{"name": "login", "value": "a", "domain": "shop.test",
                                     "path": "/", "expires": expires}]});
    manager.cdp(&a).unwrap().call("Storage.setCookies", cookie).await.unwrap();
    assert_eq!(cookies(&manager.cdp(&a).unwrap()).await.len(), 1);
    assert!(cookies(&manager.cdp(&b).unwrap()).await.is_empty());

    let ticket = manager.ticket(&a).unwrap();
    manager.stop(&a).await.unwrap();
    assert_eq!(manager.environment(&a).unwrap().state, RunState::Stopped);
    assert_eq!(manager.environment(&b).unwrap().state, RunState::Running);
    assert_eq!(manager.ticket(&a), None);

    manager.start(&a).await.unwrap();
    assert_eq!(cookies(&manager.cdp(&a).unwrap()).await[0]["value"], "a");
    assert_ne!(manager.ticket(&a).unwrap(), ticket);
    manager.stop_all().await;
    assert_eq!(manager.environment(&b).unwrap().state, RunState::Stopped);
}

/// 崩溃记录默认写到所有环境共用的目录，要各写各的。
#[tokio::test]
async fn crash_reports_stay_in_each_environment() {
    let dir = tempfile::tempdir().unwrap();
    // macOS 的临时目录是软链接，命令行里显示的是真实路径。
    let data_dir = dir.path().canonicalize().unwrap();
    let manager = manager(&data_dir);
    for name in ["a", "b"] {
        let id = manager.create_environment(&EnvInput::named(name)).unwrap().env.id;
        manager.start(&id).await.unwrap();
        let env_dir = data_dir.join("envs").join(&id);
        // 记录崩溃的是另一个进程，不在浏览器的进程组里，只能按命令行里的目录找。
        let ps = std::process::Command::new("/bin/ps")
            .args(["-A", "-ww", "-o", "command="])
            .output()
            .unwrap();
        let ps = String::from_utf8_lossy(&ps.stdout).to_string();
        let database = format!("--database={} ", env_dir.join("Crashpad").display());
        assert!(
            ps.lines().any(|line| line.contains("crashpad_handler") && line.contains(&database)),
            "没有进程把崩溃记录写到 {database}"
        );
        assert!(env_dir.join("Crashpad").is_dir());
    }
    manager.stop_all().await;
}

#[tokio::test]
async fn a_killed_browser_is_crashed_and_others_keep_running() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    let a = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
    let b = manager.create_environment(&EnvInput::named("b")).unwrap().env.id;
    manager.start(&a).await.unwrap();
    manager.start(&b).await.unwrap();
    assert_eq!(manager.trash(&a).unwrap_err().code(), "conflict");

    kill_group(owner(&dir.path().join("envs").join(&a)).unwrap());
    wait_state(&manager, &a, RunState::Crashed).await;
    assert_eq!(manager.environment(&b).unwrap().state, RunState::Running);
    manager.start(&a).await.unwrap();
    assert_eq!(manager.environment(&a).unwrap().state, RunState::Running);
    manager.stop_all().await;
}

#[tokio::test]
async fn tabs_come_back_after_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    let mut env = EnvInput::named("a");
    env.start_url = Some(format!("http://{}/", support::web().await));
    let id = manager.create_environment(&env).unwrap().env.id;
    manager.start(&id).await.unwrap();
    support::crash(&manager, dir.path(), &id).await;
    // 换掉启动页，确认打开的是恢复的标签页。
    let before = env.start_url.take().unwrap();
    manager.update_environment(&id, &env).unwrap();
    manager.start(&id).await.unwrap();
    support::wait_page(&manager.cdp(&id).unwrap(), &before).await;
    manager.stop_all().await;
}

#[tokio::test]
async fn tabs_come_back_when_the_app_restarted_after_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let first = manager(dir.path());
    let mut env = EnvInput::named("a");
    env.start_url = Some(format!("http://{}/", support::web().await));
    let id = first.create_environment(&env).unwrap().env.id;
    first.start(&id).await.unwrap();
    support::crash(&first, dir.path(), &id).await;
    first.stop_all().await;
    drop(first);

    let second = manager(dir.path());
    let before = env.start_url.take().unwrap();
    second.update_environment(&id, &env).unwrap();
    second.start(&id).await.unwrap();
    let cdp = second.cdp(&id).unwrap();
    support::wait_page(&cdp, &before).await;
    // 原来的首页服务已经随应用退出，要另外打开新的。
    support::wait_until_async(async || support::pages(&cdp).await.len() == 2).await;
    second.stop_all().await;
}

#[tokio::test]
async fn tabs_come_back_after_a_failed_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    let mut env = EnvInput::named("a");
    let id = manager.create_environment(&env).unwrap().env.id;
    manager.start(&id).await.unwrap();
    let home =
        support::pages(&manager.cdp(&id).unwrap()).await[0]["url"].as_str().unwrap().to_string();
    assert!(home.starts_with("http://127.0.0.1:"), "{home}");
    support::crash(&manager, dir.path(), &id).await;

    let dead = ProxyInput {
        name: "p".into(),
        scheme: Scheme::Http,
        host: "127.0.0.1".into(),
        port: 9,
        username: None,
        password: None,
        expires_at: None,
    };
    env.proxy_id = Some(manager.create_proxy(&dead).unwrap().id);
    manager.update_environment(&id, &env).unwrap();
    manager.start(&id).await.unwrap_err();
    assert_eq!(manager.environment(&id).unwrap().state, RunState::Crashed);

    env.proxy_id = None;
    manager.update_environment(&id, &env).unwrap();
    manager.start(&id).await.unwrap();
    let cdp = manager.cdp(&id).unwrap();
    support::wait_page(&cdp, &home).await;
    // 标题来自首页服务，打不开时没有。
    support::wait_until_async(async || {
        support::pages(&cdp).await.iter().any(|p| p["url"] == home.as_str() && p["title"] == "a")
    })
    .await;
    manager.stop_all().await;
}

/// 标签页记录里有没有这个网址。
fn session_mentions(dir: &Path, url: &str) -> bool {
    let Ok(files) = std::fs::read_dir(dir) else { return false };
    files.flatten().any(|file| {
        file.file_name().to_string_lossy().starts_with("Session_")
            && std::fs::read(file.path())
                .is_ok_and(|bytes| bytes.windows(url.len()).any(|part| part == url.as_bytes()))
    })
}

#[tokio::test]
async fn tabs_come_back_after_a_crash_soon_after_the_first_start() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    let mut env = EnvInput::named("a");
    env.start_url = Some(format!("http://{}/", support::web().await));
    let id = manager.create_environment(&env).unwrap().env.id;
    manager.start(&id).await.unwrap();
    // 标签页记录比配置文件早几秒写好。一写好就结束浏览器，不固定等几秒：
    // 机器忙时启动本身就慢，等完配置文件可能已经写了。
    let profile = dir.path().join("envs").join(&id).join("Default");
    let url = env.start_url.clone().unwrap();
    support::wait_until(|| session_mentions(&profile.join("Sessions"), &url)).await;
    assert!(!profile.join("Preferences").exists());
    support::kill(&manager, dir.path(), &id).await;

    let before = env.start_url.take().unwrap();
    manager.update_environment(&id, &env).unwrap();
    manager.start(&id).await.unwrap();
    support::wait_page(&manager.cdp(&id).unwrap(), &before).await;
    manager.stop_all().await;
}

#[tokio::test]
async fn proxy_failure_blocks_start_and_changes_ask_for_restart() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    manager.store.set_setting("check_url", "http://exit-check.invalid/").unwrap();
    let web = support::web().await;
    let upstream = support::proxy(Scheme::Socks5, web).await;
    let mut input = ProxyInput {
        name: "p".into(),
        scheme: Scheme::Socks5,
        host: "127.0.0.1".into(),
        port: upstream.upstream.port,
        username: Some("user".into()),
        password: Some("wrong".into()),
        expires_at: None,
    };
    let proxy = manager.create_proxy(&input).unwrap();
    let mut env = EnvInput::named("a");
    env.proxy_id = Some(proxy.id.clone());
    let id = manager.create_environment(&env).unwrap().env.id;

    assert_eq!(manager.start(&id).await.unwrap_err().code(), "proxy_auth");
    assert_eq!(manager.environment(&id).unwrap().state, RunState::Stopped);

    input.password = Some("pass".into());
    manager.update_proxy(&proxy.id, &input).unwrap();
    manager.start(&id).await.unwrap();
    let checked = manager.store.proxy(&proxy.id).unwrap();
    assert_eq!(checked.last_exit_ip.as_deref(), Some("203.0.113.9"));
    assert!(!manager.environment(&id).unwrap().restart_required);

    input.password = None;
    manager.update_proxy(&proxy.id, &input).unwrap();
    assert!(manager.environment(&id).unwrap().restart_required);
    manager.stop(&id).await.unwrap();
}

#[tokio::test]
async fn trash_then_purge_removes_the_data() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    let id = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
    manager.start(&id).await.unwrap();
    manager.stop(&id).await.unwrap();
    let data = dir.path().join("envs").join(&id);
    assert!(data.exists());
    assert_eq!(manager.purge(&id).unwrap_err().code(), "conflict");
    manager.trash(&id).unwrap();
    assert_eq!(manager.start(&id).await.unwrap_err().code(), "conflict");
    let deleted_at = manager.environment(&id).unwrap().env.deleted_at.unwrap();
    let day = 24 * 60 * 60 * 1000;
    assert_eq!(manager.purge_expired(deleted_at + 29 * day).unwrap(), 0);
    assert_eq!(manager.purge_expired(deleted_at + 30 * day).unwrap(), 1);
    assert!(!data.exists());
    assert_eq!(manager.environment(&id).unwrap_err().code(), "not_found");
}

#[tokio::test]
async fn only_one_manager_per_data_directory() {
    let dir = tempfile::tempdir().unwrap();
    let first = manager(dir.path());
    let config = Config {
        data_dir: dir.path().into(),
        kernel: None,
        secrets: Arc::new(MemoryStore::default()),
    };
    assert_eq!(Manager::open(config).err().unwrap().code(), "conflict");
    drop(first);
}

async fn start_in_background(manager: &Arc<Manager>, id: &str) {
    let (background, env) = (manager.clone(), id.to_string());
    tokio::spawn(async move { background.start(&env).await });
    wait_state(manager, id, RunState::Starting).await;
}

#[tokio::test]
async fn stop_all_also_stops_an_environment_that_is_still_starting() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    let id = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
    start_in_background(&manager, &id).await;
    assert!(manager.busy());
    manager.stop_all().await;
    assert!(!manager.busy());
    // 正在退出时，排队中的批量启动和 API 都不能再打开浏览器。
    assert_eq!(manager.start(&id).await.unwrap_err().code(), "conflict");
    assert_eq!(manager.environment(&id).unwrap().state, RunState::Stopped);
    assert_eq!(owner(&dir.path().join("envs").join(&id)), None);
}

#[tokio::test]
async fn stop_all_does_not_wait_for_a_silent_proxy() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    // 能连上，但从不回应；代理自己的超时是 15 秒。
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let input = ProxyInput {
        name: "p".into(),
        scheme: Scheme::Socks5,
        host: "127.0.0.1".into(),
        port: silent.local_addr().unwrap().port(),
        username: None,
        password: None,
        expires_at: None,
    };
    let mut env = EnvInput::named("a");
    env.proxy_id = Some(manager.create_proxy(&input).unwrap().id);
    let id = manager.create_environment(&env).unwrap().env.id;
    start_in_background(&manager, &id).await;
    tokio::time::timeout(Duration::from_secs(3), manager.stop_all()).await.unwrap();
    assert_eq!(manager.environment(&id).unwrap().state, RunState::Stopped);
}

#[tokio::test]
async fn without_a_kernel_everything_but_starting_works() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let manager =
        Manager::open(Config { data_dir: dir.path().into(), kernel: None, secrets }).unwrap();
    let id = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
    assert_eq!(manager.start(&id).await.unwrap_err().code(), "kernel_missing");
    assert_eq!(manager.environment(&id).unwrap().state, RunState::Stopped);
}

#[tokio::test]
async fn testing_an_unsaved_proxy_leaves_no_trace() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let config = Config { data_dir: dir.path().into(), kernel: None, secrets: secrets.clone() };
    let manager = Manager::open(config).unwrap();
    manager.set_check_url(Some("http://exit-check.invalid/")).unwrap();
    let web = support::web().await;
    let upstream = support::proxy(Scheme::Http, web).await;
    let mut input = ProxyInput {
        name: "p".into(),
        scheme: Scheme::Http,
        host: "127.0.0.1".into(),
        port: upstream.upstream.port,
        username: Some("user".into()),
        password: Some("pass".into()),
        expires_at: None,
    };
    assert_eq!(manager.test_proxy(&input, None).await.unwrap().ip, "203.0.113.9");
    assert!(manager.store.proxies().unwrap().is_empty());

    // 编辑时没有重填密码，用已保存的；清空就是不用密码。
    let saved = manager.create_proxy(&input).unwrap();
    input.password = None;
    manager.test_proxy(&input, Some(&saved.id)).await.unwrap();
    assert_eq!(manager.test_proxy(&input, None).await.unwrap_err().code(), "proxy_auth");
    input.password = Some("wrong".into());
    let error = manager.test_proxy(&input, Some(&saved.id)).await.unwrap_err();
    assert_eq!(error.code(), "proxy_auth");
    assert_eq!(manager.store.proxy(&saved.id).unwrap(), saved);
    assert_eq!(secrets.get(&proxy_key(&saved.id)).unwrap().as_deref(), Some("pass"));
}

#[test]
fn check_url_accepts_web_addresses_and_can_be_reset() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let manager =
        Manager::open(Config { data_dir: dir.path().into(), kernel: None, secrets }).unwrap();
    let default = manager.check_url().unwrap();
    for bad in ["", "ipinfo.io", "file:///etc/hosts", "http://"] {
        assert_eq!(manager.set_check_url(Some(bad)).unwrap_err().code(), "invalid");
    }
    manager.set_check_url(Some("https://check.test/json")).unwrap();
    assert_eq!(manager.check_url().unwrap(), "https://check.test/json");
    manager.set_check_url(None).unwrap();
    assert_eq!(manager.check_url().unwrap(), default);
}
