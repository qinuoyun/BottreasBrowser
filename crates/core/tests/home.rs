//! 用真实的 Chromium 测试环境首页。需要环境变量 BOTTREAS_KERNEL 指向可执行文件。
#![cfg(unix)]

mod support;

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bottreas_core::cdp::Cdp;
use bottreas_core::manager::{Config, Manager};
use bottreas_core::model::{EnvInput, ProxyInput, Scheme};
use bottreas_core::overview::{Overview, Row, Values};
use bottreas_core::process::Kernel;
use bottreas_core::secrets::MemoryStore;
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

fn manager(dir: &Path) -> Arc<Manager> {
    let path = std::env::var("BOTTREAS_KERNEL").expect("请设置 BOTTREAS_KERNEL");
    let extra = vec!["--headless=new".into(), "--use-mock-keychain".into()];
    let kernel = Kernel::detect(Path::new(&path), extra).unwrap();
    let secrets = Arc::new(MemoryStore::default());
    Manager::open(Config { data_dir: dir.into(), kernel: Some(kernel), secrets }).unwrap()
}

fn proxy_input(port: u16) -> ProxyInput {
    ProxyInput {
        name: "美国 1".into(),
        scheme: Scheme::Socks5,
        host: "127.0.0.1".into(),
        port,
        username: Some("user".into()),
        password: Some("pass".into()),
        expires_at: None,
    }
}

/// 一个网页，用来执行脚本和读文字。
struct Tab {
    cdp: Arc<Cdp>,
    messages: UnboundedReceiver<String>,
    session: String,
    last_id: u64,
}

impl Tab {
    async fn attach(cdp: Arc<Cdp>, target: &str) -> Self {
        let messages = cdp.attach().await.unwrap();
        let mut tab = Self { cdp, messages, session: String::new(), last_id: 0 };
        let params = json!({"targetId": target, "flatten": true});
        let result = tab.send("Target.attachToTarget", params).await;
        tab.session = result["sessionId"].as_str().unwrap().into();
        tab
    }

    /// 环境里现有的第一个网页。
    async fn first(manager: &Manager, id: &str) -> Self {
        let cdp = manager.cdp(id).unwrap();
        let target = support::pages(&cdp).await[0]["targetId"].as_str().unwrap().to_string();
        Self::attach(cdp, &target).await
    }

    async fn send(&mut self, method: &str, params: Value) -> Value {
        self.last_id += 1;
        let mut message = json!({"id": self.last_id, "method": method, "params": params});
        if !self.session.is_empty() {
            message["sessionId"] = json!(self.session);
        }
        self.cdp.forward(&message.to_string());
        loop {
            let text = self.messages.recv().await.unwrap();
            let reply: Value = serde_json::from_str(&text).unwrap();
            if reply["id"] == self.last_id {
                return reply["result"].clone();
            }
        }
    }

    async fn eval(&mut self, script: &str) -> Value {
        let params = json!({"expression": script, "awaitPromise": true, "returnByValue": true});
        self.send("Runtime.evaluate", params).await["result"]["value"].clone()
    }

    /// 等页面上出现这段文字，返回整页文字。
    async fn wait_text(&mut self, expected: &str) -> String {
        let mut text = String::new();
        for _ in 0..100 {
            text = self.eval("document.body.innerText").await.as_str().unwrap_or("").into();
            if text.contains(expected) {
                return text;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("没有等到“{expected}”：{text}");
    }

    /// 点“重新检测”。紧接着读文字，检测再快也能看到中间状态。
    async fn check_again(&mut self) {
        let script = "document.getElementById('check').click(); document.body.innerText";
        let text = self.eval(script).await;
        assert!(text.as_str().unwrap().contains("检测中"), "{text}");
    }
}

async fn first_url(manager: &Manager, id: &str) -> String {
    support::pages(&manager.cdp(id).unwrap()).await[0]["url"].as_str().unwrap().into()
}

fn set_check_service(manager: &Manager, web: SocketAddr) {
    manager.set_check_url(Some(&format!("http://{web}/"))).unwrap();
}

#[tokio::test]
async fn a_proxied_home_uses_the_start_check_and_rechecks_through_the_proxy() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    manager.set_check_url(Some("http://exit-check.invalid/")).unwrap();
    let upstream = support::proxy(Scheme::Socks5, support::web().await).await;
    let proxy = manager.create_proxy(&proxy_input(upstream.upstream.port)).unwrap();
    let mut env = EnvInput::named("<img src=x onerror=document.title=1>");
    env.note = "<b>备注</b>".into();
    env.proxy_id = Some(proxy.id);
    let id = manager.create_environment(&env).unwrap().env.id;
    manager.start(&id).await.unwrap();

    let seen = upstream.seen.clone();
    let checks =
        move || seen.lock().unwrap().iter().filter(|s| s.starts_with("exit-check.invalid")).count();
    let mut tab = Tab::first(&manager, &id).await;
    let text = tab.wait_text("203.0.113.9").await;
    assert!(text.contains("代理 · 美国 1") && text.contains("香港"), "{text}");
    assert!(text.contains(&env.name) && text.contains(&env.note), "{text}");
    assert_eq!(tab.eval("document.title").await, env.name);
    assert_eq!(tab.eval("document.images.length").await, 0);
    assert_eq!(checks(), 1, "首页不该重复检测");

    let webrtc = |row: &Row| row.label == "WebRTC" && row.value.contains("已禁用");
    assert!(manager.overview(&id).unwrap().unwrap().rows.iter().any(webrtc));

    tab.check_again().await;
    tab.wait_text("203.0.113.9").await;
    assert_eq!(checks(), 2);
    assert!(!upstream.seen.lock().unwrap().iter().any(|s| s.starts_with("127.0.0.1")));

    upstream.kill().await;
    tab.check_again().await;
    let text = tab.wait_text("连接不上代理").await;
    assert!(!text.contains("203.0.113.9"), "失败后不该留着旧 IP：{text}");
    manager.stop_all().await;
}

#[tokio::test]
async fn a_direct_home_checks_from_the_browser() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    set_check_service(&manager, support::open_web().await);
    let id = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
    manager.start(&id).await.unwrap();
    let mut tab = Tab::first(&manager, &id).await;
    let text = tab.wait_text("203.0.113.9").await;
    assert!(text.contains("直连 · 使用本机网络"), "{text}");

    // 换成不允许网页读取的服务，刷新后生效。
    set_check_service(&manager, support::web().await);
    tab.eval("location.reload()").await;
    tab.wait_text("它不允许网页读取").await;
    manager.stop_all().await;
}

#[tokio::test]
async fn other_pages_cannot_read_the_home_and_it_closes_with_the_environment() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    let web = support::open_web().await;
    set_check_service(&manager, web);
    let id = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
    manager.start(&id).await.unwrap();
    let cdp = manager.cdp(&id).unwrap();
    let home = first_url(&manager, &id).await;
    assert!(home.starts_with("http://127.0.0.1:"), "{home}");
    let other = json!({"url": format!("http://{web}/")});
    let target = cdp.call("Target.createTarget", other).await.unwrap();
    let mut tab = Tab::attach(cdp, target["targetId"].as_str().unwrap()).await;
    tab.wait_text("203.0.113.9").await;
    let script = format!("fetch('{home}data').then(() => 'read', () => 'blocked')");
    assert_eq!(tab.eval(&script).await, "blocked");

    manager.stop(&id).await.unwrap();
    assert!(reqwest::get(&home).await.is_err());
}

#[tokio::test]
async fn a_start_page_replaces_the_home() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    let mut env = EnvInput::named("a");
    env.start_url = Some(format!("http://{}/", support::web().await));
    let id = manager.create_environment(&env).unwrap().env.id;
    manager.start(&id).await.unwrap();
    let pages = support::pages(&manager.cdp(&id).unwrap()).await;
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0]["url"], env.start_url.unwrap());
    manager.stop_all().await;
}

#[tokio::test]
async fn a_restored_home_still_works_after_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    manager.set_check_url(Some("http://exit-check.invalid/")).unwrap();
    let upstream = support::proxy(Scheme::Socks5, support::web().await).await;
    let proxy = manager.create_proxy(&proxy_input(upstream.upstream.port)).unwrap();
    let mut env = EnvInput::named("a");
    env.proxy_id = Some(proxy.id);
    let id = manager.create_environment(&env).unwrap().env.id;
    manager.start(&id).await.unwrap();
    let home = first_url(&manager, &id).await;
    support::crash(&manager, dir.path(), &id).await;

    manager.start(&id).await.unwrap();
    let cdp = manager.cdp(&id).unwrap();
    let target = support::wait_page(&cdp, &home).await;
    let mut tab = Tab::attach(cdp, &target).await;
    tab.wait_text("203.0.113.9").await;
    tab.check_again().await;
    tab.wait_text("203.0.113.9").await;
    manager.stop_all().await;
}

/// 在普通标签页里用同一段脚本读一遍，作为对照。
async fn rows_in_a_normal_tab(cdp: &Cdp) -> Vec<Row> {
    use axum::http::HeaderMap;
    use axum::response::Html;
    use axum::routing::{get, post};
    let (sender, mut receiver) = unbounded_channel();
    let page = include_str!("../src/probe.html");
    let report = move |headers: HeaderMap, body: String| async move {
        let language = headers["accept-language"].to_str().unwrap().to_string();
        // 忙的时候会先交一份不全的，只要最后一份。
        let body: Value = serde_json::from_str(&body).unwrap();
        if body["done"] == true {
            let values: Values = serde_json::from_value(body).unwrap();
            sender.send(Values { language: Some(language), ..values }).unwrap();
        }
    };
    let app = axum::Router::new()
        .route("/", get(move || async move { Html(page) }))
        .route("/report", post(report));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    cdp.call("Target.createTarget", json!({"url": url})).await.unwrap();
    let values = receiver.recv().await.unwrap();
    server.abort();
    values.rows()
}

/// 等环境信息全部读完。电脑忙时，有几项在启动之后才读到。
async fn full_overview(manager: &Manager, id: &str) -> Overview {
    for _ in 0..900 {
        let overview = manager.overview(id).unwrap().unwrap_or_default();
        let read = |row: &Row| row.value != "读不到";
        if !overview.stale && !overview.rows.is_empty() && overview.rows.iter().all(read) {
            return overview;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("没有读完：{:?}", manager.overview(id).unwrap());
}

#[tokio::test]
async fn the_overview_matches_a_normal_tab_and_leaves_no_trace() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    let web = support::open_web().await;
    let mut env = EnvInput::named("a");
    env.start_url = Some(format!("http://{web}/"));
    let id = manager.create_environment(&env).unwrap().env.id;
    assert_eq!(manager.overview(&id).unwrap(), None);
    manager.start(&id).await.unwrap();

    let overview = full_overview(&manager, &id).await;
    let cdp = manager.cdp(&id).unwrap();
    assert_eq!(support::pages(&cdp).await.len(), 1);
    let same = |row: &Row| !matches!(row.label, "设备名称" | "电池");
    let hidden: Vec<&Row> = overview.rows.iter().filter(|row| same(row)).collect();
    let normal = rows_in_a_normal_tab(&cdp).await;
    let normal: Vec<&Row> = normal.iter().filter(|row| same(row)).collect();
    assert_eq!(hidden, normal);

    manager.stop(&id).await.unwrap();
    assert_eq!(manager.overview(&id).unwrap().unwrap(), overview);
    let history = dir.path().join("envs").join(&id).join("Default").join("History");
    let urls: Vec<String> = rusqlite::Connection::open(history)
        .unwrap()
        .prepare("SELECT url FROM urls")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(urls.contains(&env.start_url.unwrap()), "{urls:?}");
    assert!(!urls.iter().any(|url| url.ends_with("/probe")), "{urls:?}");
}

/// 电脑忙时，客户端接入那一刻隐藏页面可能还开着。
#[tokio::test]
async fn a_client_never_sees_the_hidden_page_and_reading_still_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    let mut env = EnvInput::named("a");
    env.start_url = Some(format!("http://{}/", support::open_web().await));
    let id = manager.create_environment(&env).unwrap().env.id;
    manager.start(&id).await.unwrap();
    let cdp = manager.cdp(&id).unwrap();
    let messages = cdp.attach().await.unwrap();
    let mut client = Tab { cdp: cdp.clone(), messages, session: String::new(), last_id: 0 };
    for _ in 0..10 {
        let targets = client.send("Target.getTargets", json!({"filter": [{}]})).await;
        let targets = targets["targetInfos"].as_array().unwrap().clone();
        assert!(!targets.is_empty());
        let hidden = |t: &Value| t["url"].as_str().unwrap().ends_with("/probe");
        assert!(!targets.iter().any(hidden), "{targets:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    cdp.release().await;
    full_overview(&manager, &id).await;
    manager.stop_all().await;
}

#[tokio::test]
async fn the_home_page_shows_the_overview() {
    let dir = tempfile::tempdir().unwrap();
    let manager = manager(dir.path());
    set_check_service(&manager, support::open_web().await);
    let id = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
    manager.start(&id).await.unwrap();
    let mut tab = Tab::first(&manager, &id).await;
    let text = tab.wait_text("Do Not Track").await;
    assert!(text.contains("启动时读取") && text.contains("网站读不到"), "{text}");
    let states = "Promise.all(['geolocation', 'camera', 'microphone', 'notifications'].map(\
                  async name => (await navigator.permissions.query({name})).state))\
                  .then(states => states.join())";
    assert_eq!(tab.eval(states).await, "prompt,prompt,prompt,prompt");
    manager.stop_all().await;
}
