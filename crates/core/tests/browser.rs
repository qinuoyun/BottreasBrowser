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
use bottreas_core::secrets::MemoryStore;
use serde_json::{Value, json};

fn manager(dir: &Path) -> Arc<Manager> {
    let path = std::env::var("BOTTREAS_KERNEL").expect("请设置 BOTTREAS_KERNEL");
    let extra = vec!["--headless=new".into(), "--use-mock-keychain".into()];
    let kernel = Kernel::detect(Path::new(&path), extra).unwrap();
    let secrets = Arc::new(MemoryStore::default());
    Manager::open(Config { data_dir: dir.into(), kernel, secrets }).unwrap()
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
        kernel: Kernel { executable: "/unused".into(), major: 1, extra_args: vec![] },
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
    manager.stop_all().await;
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
    };
    let mut env = EnvInput::named("a");
    env.proxy_id = Some(manager.create_proxy(&input).unwrap().id);
    let id = manager.create_environment(&env).unwrap().env.id;
    start_in_background(&manager, &id).await;
    tokio::time::timeout(Duration::from_secs(3), manager.stop_all()).await.unwrap();
    assert_eq!(manager.environment(&id).unwrap().state, RunState::Stopped);
}
