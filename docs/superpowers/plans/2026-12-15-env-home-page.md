# 环境首页 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** 没有设置启动页的环境，打开后先看到自己的名称、出口 IP 和代理。

**Architecture:** `bottreas-core` 新增 `home` 模块，给每个环境开一个只监听本机的随机端口，地址里带随机值。`Manager` 在启动浏览器前打开它，并把地址作为第一个网页。代理环境由核心经转发器检测，直连环境由页面在浏览器里检测。

**Tech Stack:** Rust 1.95（edition 2024）、tokio、axum 0.8、一个不需要构建的 HTML 文件；桌面界面只改两处文字。

**Spec:** `docs/superpowers/specs/2026-12-15-env-home-page-design.md`

## Global Constraints

- 以 `main`（`2e74a17` 或更新）为基准。设计文档在 `claude/desktop-ui-c540de` 分支上，开始前先合并 `main`。
- 代理环境不得回退直连；直连环境的检测只在浏览器里做。
- 首页不显示代理的地址、用户名和密码，也不出现“防关联”“避免封禁”之类的说法。
- 首页地址里的随机值不写日志。
- 不改数据库结构、本机 API、Tauri 命令和内核，不加 `--no-sandbox`。
- 给用户看的文字和注释用中文；提交信息用 `type(scope): summary`。
- 每个任务提交前，`cargo fmt --all --check` 和 `cargo clippy --workspace --all-targets -- -D warnings` 都要通过。
- 不推送。合并回 `main` 由用户决定。

## File Structure

| 文件 | 职责 |
|---|---|
| `crates/core/src/home.rs` | 新增。首页的本机服务：地址校验、页面数据、重新检测 |
| `crates/core/src/home.html` | 新增。页面本身，编入程序 |
| `crates/core/src/manager.rs` | 决定第一个网页；管理首页的打开和关闭；修复异常退出后的恢复 |
| `crates/core/tests/support/mod.rs` | 增加操作真实浏览器的共用工具 |
| `crates/core/tests/home.rs` | 新增。用真实 Chromium 测首页 |
| `apps/desktop/src/views/…` | 两处说明文字 |

## 关于本计划里的代码

下面的代码在 `main`（`2e74a17`）的临时副本里按任务顺序逐步运行过，包括每个任务“先失败、后通过”的结果。`diff` 代码块可以存成文件后用 `git apply` 应用。如果 `main` 又有变化导致对不上，按意图手工合并，不要强行应用。

## 准备

- [x] **合并 main，准备 Chromium**

```bash
git merge main
export BOTTREAS_KERNEL="$HOME/Library/Caches/ms-playwright/chromium-1255/chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing"
cargo test -p bottreas-core -p bottreas-api
```

Expected: 没有冲突，现有测试全部通过。没有这个 Chromium 时按根目录 `README.md` 的“测试”一节安装。

---

### Task 1: 修复异常退出后不恢复标签页

现有代码在异常退出后加了 `--restore-last-session`，但没有效果：Chromium 的配置里记着 `"exit_type":"Crashed"` 时会忽略这个参数，只打开新标签页。首页要在恢复后仍能使用，所以先修好它。

**Files:**
- Modify: `crates/core/src/manager.rs`
- Modify: `crates/core/tests/support/mod.rs`
- Test: `crates/core/tests/browser.rs`

**Interfaces:**
- Produces（测试工具，Task 3 使用）：
  - `support::pages(cdp: &Cdp) -> Vec<Value>`
  - `support::wait_page(cdp: &Cdp, url: &str) -> String`，返回标签页编号
  - `support::crash(manager: &Manager, data_dir: &Path, id: &str)`
- Produces：`fn forget_crash(dir: &Path) -> Result<()>`，`dir` 是环境的数据目录

- [x] **Step 1: 写共用工具和失败的测试**

```diff
diff --git a/crates/core/tests/browser.rs b/crates/core/tests/browser.rs
index dbff918..2075855 100644
--- a/crates/core/tests/browser.rs
+++ b/crates/core/tests/browser.rs
@@ -84,6 +84,23 @@ async fn a_killed_browser_is_crashed_and_others_keep_running() {
     manager.stop_all().await;
 }
 
+#[tokio::test]
+async fn tabs_come_back_after_a_crash() {
+    let dir = tempfile::tempdir().unwrap();
+    let manager = manager(dir.path());
+    let mut env = EnvInput::named("a");
+    env.start_url = Some(format!("http://{}/", support::web().await));
+    let id = manager.create_environment(&env).unwrap().env.id;
+    manager.start(&id).await.unwrap();
+    support::crash(&manager, dir.path(), &id).await;
+    // 换掉启动页，确认打开的是恢复的标签页。
+    let before = env.start_url.take().unwrap();
+    manager.update_environment(&id, &env).unwrap();
+    manager.start(&id).await.unwrap();
+    support::wait_page(&manager.cdp(&id).unwrap(), &before).await;
+    manager.stop_all().await;
+}
+
 #[tokio::test]
 async fn proxy_failure_blocks_start_and_changes_ask_for_restart() {
     let dir = tempfile::tempdir().unwrap();
diff --git a/crates/core/tests/support/mod.rs b/crates/core/tests/support/mod.rs
index 345eccc..7645dc8 100644
--- a/crates/core/tests/support/mod.rs
+++ b/crates/core/tests/support/mod.rs
@@ -1,11 +1,18 @@
-//! 本地模拟的上游代理。要求账号 `user`、密码 `pass`，所有目标都转到同一个网页服务。
+//! 本地模拟的上游代理，和操作真实浏览器的工具。
+//! 代理要求账号 `user`、密码 `pass`，所有目标都转到同一个网页服务。
 #![allow(dead_code)]
 
 use std::net::SocketAddr;
+use std::path::Path;
 use std::sync::{Arc, Mutex};
+use std::time::Duration;
 
+use bottreas_core::cdp::Cdp;
+use bottreas_core::manager::{Manager, RunState};
 use bottreas_core::model::Scheme;
+use bottreas_core::process::{kill_group, owner};
 use bottreas_core::upstream::{Stream, Upstream, default_tls, tls_with_roots};
+use serde_json::{Value, json};
 use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
 use tokio::net::{TcpListener, TcpStream};
 use tokio::task::{JoinHandle, JoinSet};
@@ -13,8 +20,17 @@ use tokio_rustls::TlsAcceptor;
 use tokio_rustls::rustls::pki_types::PrivateKeyDer;
 use tokio_rustls::rustls::{RootCertStore, ServerConfig, crypto::aws_lc_rs};
 
-/// 回答任何 HTTP 请求的网页服务，返回出口检测用的 JSON。
+/// 回答任何 HTTP 请求的网页服务，返回出口检测用的 JSON。不允许别的网页读取。
 pub async fn web() -> SocketAddr {
+    serve_web("").await
+}
+
+/// 同上，但和默认检测服务一样允许别的网页读取。
+pub async fn open_web() -> SocketAddr {
+    serve_web("\r\nAccess-Control-Allow-Origin: *").await
+}
+
+async fn serve_web(extra_headers: &'static str) -> SocketAddr {
     let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
     let addr = listener.local_addr().unwrap();
     tokio::spawn(async move {
@@ -24,7 +40,10 @@ pub async fn web() -> SocketAddr {
                 let _ = stream.read(&mut buffer).await;
                 let body = r#"{"ip":"203.0.113.9","country":"HK"}"#;
                 let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close";
-                let response = format!("{head}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
+                let response = format!(
+                    "{head}{extra_headers}\r\nContent-Length: {}\r\n\r\n{body}",
+                    body.len()
+                );
                 let _ = stream.write_all(response.as_bytes()).await;
             });
         }
@@ -154,3 +173,43 @@ async fn socks5(
     let mut remote = TcpStream::connect(web).await?;
     copy_bidirectional(&mut stream, &mut remote).await.map(|_| ())
 }
+
+pub async fn pages(cdp: &Cdp) -> Vec<Value> {
+    let result = cdp.call("Target.getTargets", json!({})).await.unwrap();
+    let targets = result["targetInfos"].as_array().unwrap().iter();
+    targets.filter(|t| t["type"] == "page").cloned().collect()
+}
+
+/// 等这个网址的标签页出现，返回它的编号。
+pub async fn wait_page(cdp: &Cdp, url: &str) -> String {
+    for _ in 0..50 {
+        if let Some(page) = pages(cdp).await.iter().find(|page| page["url"] == url) {
+            return page["targetId"].as_str().unwrap().into();
+        }
+        tokio::time::sleep(Duration::from_millis(100)).await;
+    }
+    panic!("没有等到 {url}：{:?}", pages(cdp).await);
+}
+
+/// 强制结束浏览器，等主控发现。
+pub async fn crash(manager: &Manager, data_dir: &Path, id: &str) {
+    let dir = data_dir.join("envs").join(id);
+    // 浏览器启动十秒左右才把配置写到磁盘，标签页记录比它早。
+    let preferences = dir.join("Default").join("Preferences");
+    wait_until(|| {
+        std::fs::read_to_string(&preferences).is_ok_and(|text| text.contains(r#""Crashed""#))
+    })
+    .await;
+    kill_group(owner(&dir).unwrap());
+    wait_until(|| manager.environment(id).unwrap().state == RunState::Crashed).await;
+}
+
+async fn wait_until(ready: impl Fn() -> bool) {
+    for _ in 0..300 {
+        if ready() {
+            return;
+        }
+        tokio::time::sleep(Duration::from_millis(100)).await;
+    }
+    panic!("等了 30 秒仍不满足条件");
+}
```

`support::open_web` 在 Task 3 才用到；文件开头已有 `#![allow(dead_code)]`。

- [x] **Step 2: 确认测试失败**

Run: `cargo test -p bottreas-core --test browser tabs_come_back_after_a_crash`
Expected: FAIL，`没有等到 http://127.0.0.1:…`，列出的标签页是 `chrome://newtab/`。约 16 秒。

- [x] **Step 3: 启动前改掉异常退出标记**

```diff
diff --git a/crates/core/src/manager.rs b/crates/core/src/manager.rs
index f4fe55a..3e25f79 100644
--- a/crates/core/src/manager.rs
+++ b/crates/core/src/manager.rs
@@ -358,6 +358,9 @@ impl Manager {
             None => None,
         };
 
+        if restore_tabs {
+            forget_crash(&dir)?;
+        }
         let port = forwarder.as_ref().map(Forwarder::port);
         let args = arguments(&env, &dir, port, restore_tabs, &kernel.extra_args);
         let (mut child, cdp) = process::spawn(kernel, &args)?;
@@ -518,6 +521,22 @@ async fn forward(input: &ProxyInput, password: Option<String>) -> Result<Forward
     .await
 }
 
+/// 配置里记着异常退出时，Chromium 会忽略 `--restore-last-session`，只开一个新标签页。
+/// 只在浏览器没有运行时调用。
+fn forget_crash(dir: &Path) -> Result<()> {
+    let path = dir.join("Default").join("Preferences");
+    // 启动后很快就崩溃时还没有这个文件。
+    let Ok(text) = std::fs::read_to_string(&path) else { return Ok(()) };
+    let fixed = text.replace(r#""exit_type":"Crashed""#, r#""exit_type":"Normal""#);
+    if fixed != text {
+        // 先写到旁边再换名，中途断电不会毁掉配置。
+        let temporary = path.with_extension("bottreas");
+        std::fs::write(&temporary, fixed)?;
+        std::fs::rename(&temporary, &path)?;
+    }
+    Ok(())
+}
+
 fn arguments(
     env: &Environment,
     dir: &Path,
```

- [x] **Step 4: 确认通过**

Run: `cargo test -p bottreas-core --test browser`
Expected: 11 passed。

- [x] **Step 5: 提交**

```bash
git add crates/core
git commit -m "fix(core): restore tabs after a browser crash"
```

---

### Task 2: 首页服务

**Files:**
- Create: `crates/core/src/home.rs`
- Create: `crates/core/src/home.html`
- Modify: `crates/core/src/lib.rs`、`crates/core/Cargo.toml`、`crates/core/src/manager.rs`
- Test: `crates/core/src/home.rs` 末尾的 `tests`

**Interfaces:**
- Consumes：`Manager::check_url()`、`Manager::kernel()`、`Forwarder`、`CheckResult`（`main` 上已有）
- Produces（Task 3 使用）：
  - `Home::start(manager: Weak<Manager>, env_id: &str, link: Option<Link>) -> Result<Home>`（async）
  - `Home::url(&self) -> String`，形如 `http://127.0.0.1:<端口>/<32 位十六进制>/`
  - `Home::relink(&self, link: Option<Link>)`
  - `Link { proxy: Proxy, forwarder: Weak<Forwarder>, check: Checked }`，直连环境传 `None`
  - `Checked::new(result: Result<CheckResult>) -> Checked`
  - `Manager::check_exit(&self, proxy: &Proxy, forwarder: &Forwarder) -> Result<CheckResult>`，由传编号改为传代理

- [x] **Step 1: 加依赖和模块**

```diff
diff --git a/crates/core/Cargo.toml b/crates/core/Cargo.toml
index 92b8a0c..ee24b8f 100644
--- a/crates/core/Cargo.toml
+++ b/crates/core/Cargo.toml
@@ -6,12 +6,14 @@ rust-version.workspace = true
 publish.workspace = true
 
 [dependencies]
+axum.workspace = true
 base64.workspace = true
 keyring.workspace = true
 reqwest.workspace = true
 rusqlite.workspace = true
 serde.workspace = true
 serde_json.workspace = true
+subtle.workspace = true
 thiserror.workspace = true
 tokio.workspace = true
 tokio-rustls.workspace = true
diff --git a/crates/core/src/lib.rs b/crates/core/src/lib.rs
index ee73388..832cd4e 100644
--- a/crates/core/src/lib.rs
+++ b/crates/core/src/lib.rs
@@ -2,6 +2,7 @@ pub mod cdp;
 pub mod check;
 mod error;
 pub mod forwarder;
+pub mod home;
 pub mod manager;
 pub mod model;
 pub mod process;
```

`Cargo.lock` 在下次编译时自动更新，一并提交。

- [x] **Step 2: 写测试**

新建 `crates/core/src/home.rs`，先只放测试：

```rust
#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use reqwest::Client;

    use super::*;
    use crate::manager::Config;
    use crate::model::{EnvInput, ProxyInput, Scheme};
    use crate::process::Kernel;
    use crate::secrets::MemoryStore;
    use crate::upstream::{Upstream, default_tls};

    fn manager(dir: &Path) -> Arc<Manager> {
        let kernel = Some(Kernel {
            executable: "/unused".into(),
            version: "160.0.8195.20".into(),
            major: 160,
            extra_args: vec![],
        });
        let secrets = Arc::new(MemoryStore::default());
        Manager::open(Config { data_dir: dir.into(), kernel, secrets }).unwrap()
    }

    fn found() -> Checked {
        let country = Some("US".into());
        Checked::new(Ok(CheckResult { ip: "203.0.113.24".into(), country, latency_ms: 412 }))
    }

    /// 接受连接、数一下次数、稍后断开的假代理。
    async fn broken_proxy(manager: &Manager) -> (Link, Arc<Forwarder>, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let count = Arc::new(AtomicUsize::new(0));
        let counter = count.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                counter.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(300)).await;
                drop(stream);
            }
        });
        let input = ProxyInput {
            name: "美国 1".into(),
            scheme: Scheme::Socks5,
            host: "127.0.0.1".into(),
            port,
            username: Some("someone".into()),
            password: Some("hunter2".into()),
        };
        let proxy = manager.create_proxy(&input).unwrap();
        let upstream = Upstream {
            scheme: Scheme::Socks5,
            host: "127.0.0.1".into(),
            port,
            username: None,
            password: None,
            tls: default_tls(),
        };
        let forwarder = Arc::new(Forwarder::start(upstream).await.unwrap());
        let link = Link { proxy, forwarder: Arc::downgrade(&forwarder), check: found() };
        (link, forwarder, count)
    }

    async fn status(request: reqwest::RequestBuilder) -> u16 {
        request.send().await.unwrap().status().as_u16()
    }

    #[tokio::test]
    async fn only_its_own_address_and_origin_are_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let manager = manager(dir.path());
        let id = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
        let home = Home::start(Arc::downgrade(&manager), &id, None).await.unwrap();
        let (url, http) = (home.url(), Client::new());
        let origin = format!("http://{}", home.page.host);

        assert_eq!(status(http.get(&url)).await, 200);
        assert_eq!(status(http.get(&origin)).await, 404);
        assert_eq!(status(http.get(format!("{origin}/{}/", "0".repeat(32)))).await, 404);
        assert_eq!(status(http.get(format!("{url}other"))).await, 404);
        assert_eq!(status(http.get(&url).header("Host", "evil.test")).await, 404);

        let check = format!("{url}check");
        assert_eq!(status(http.get(&check)).await, 404);
        assert_eq!(status(http.post(&check)).await, 403);
        assert_eq!(status(http.post(&check).header("Origin", "http://evil.test")).await, 403);
        assert_eq!(status(http.post(&check).header("Origin", &origin)).await, 200);

        drop(home);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(Client::new().get(&url).send().await.is_err());
    }

    #[tokio::test]
    async fn the_page_is_private_and_only_direct_pages_reach_the_check_service() {
        let dir = tempfile::tempdir().unwrap();
        let manager = manager(dir.path());
        let id = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
        let home = Home::start(Arc::downgrade(&manager), &id, None).await.unwrap();
        let direct = reqwest::get(home.url()).await.unwrap();
        let headers = direct.headers();
        assert_eq!(headers["cache-control"], "no-store");
        assert_eq!(headers["referrer-policy"], "same-origin");
        assert!(!headers.contains_key("access-control-allow-origin"));
        let policy = headers["content-security-policy"].to_str().unwrap();
        assert!(policy.contains("connect-src 'self' https://ipinfo.io;"));
        assert!(policy.contains("frame-ancestors 'none'"));
        assert!(!direct.text().await.unwrap().contains("{{nonce}}"));

        let (link, _forwarder, _) = broken_proxy(&manager).await;
        home.relink(Some(link));
        let proxied = reqwest::get(home.url()).await.unwrap();
        let policy = proxied.headers()["content-security-policy"].to_str().unwrap();
        assert!(policy.contains("connect-src 'self' ;"));
    }

    #[tokio::test]
    async fn data_is_current_and_has_no_proxy_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let manager = manager(dir.path());
        let (link, _forwarder, _) = broken_proxy(&manager).await;
        let group = manager.store.create_group("家居品牌").unwrap();
        let mut input = EnvInput::named("旧名称");
        input.proxy_id = Some(link.proxy.id.clone());
        input.group_id = Some(group.id);
        let id = manager.create_environment(&input).unwrap().env.id;
        let home = Home::start(Arc::downgrade(&manager), &id, Some(link)).await.unwrap();

        input.name = "新名称".into();
        manager.update_environment(&id, &input).unwrap();
        let data = format!("{}data", home.url());
        let text = reqwest::get(&data).await.unwrap().text().await.unwrap();
        for secret in ["127.0.0.1", "someone", "hunter2"] {
            assert!(!text.contains(secret), "不该出现 {secret}：{text}");
        }
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["name"], "新名称");
        assert_eq!(value["group"], "家居品牌");
        assert_eq!(value["kernel"], "160.0.8195.20");
        assert_eq!(value["proxy"], json!({"name": "美国 1"}));
        assert_eq!(value["check"]["ip"], "203.0.113.24");
        assert_eq!(value["check_url"], Value::Null);
        assert_eq!(value["restart_required"], false);

        input.proxy_id = None;
        manager.update_environment(&id, &input).unwrap();
        let value: Value = reqwest::get(&data).await.unwrap().json().await.unwrap();
        assert_eq!(value["restart_required"], true);
        assert_eq!(value["proxy"]["name"], "美国 1");
    }

    #[tokio::test]
    async fn simultaneous_checks_share_one_and_need_a_running_environment() {
        let dir = tempfile::tempdir().unwrap();
        let manager = manager(dir.path());
        manager.set_check_url(Some("http://exit-check.invalid/")).unwrap();
        let (link, forwarder, count) = broken_proxy(&manager).await;
        let id = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
        let home = Home::start(Arc::downgrade(&manager), &id, Some(link)).await.unwrap();
        let check = || async {
            let origin = format!("http://{}", home.page.host);
            let request = Client::new().post(format!("{}check", home.url()));
            let response = request.header("Origin", origin).send().await.unwrap();
            response.json::<Value>().await.unwrap()
        };
        let (a, b) = tokio::join!(check(), check());
        assert!(a["error"]["code"].as_str().unwrap().starts_with("proxy_"), "{a}");
        assert_eq!(a, b);
        assert_eq!(count.load(Ordering::SeqCst), 1);

        drop(forwarder);
        assert_eq!(check().await["error"]["message"], "环境没有在运行");
    }
}
```

- [x] **Step 3: 确认失败**

Run: `cargo test -p bottreas-core --lib home`
Expected: 编译失败，找不到 `Home`、`Link`、`Checked` 等类型。

- [x] **Step 4: 开放管理器里需要的方法**

`check_exit` 改为接收建立转发器时读到的代理。检测期间代理可能已被修改或删除，这时结果不属于现在的代理，不写入数据库。

```diff
diff --git a/crates/core/src/manager.rs b/crates/core/src/manager.rs
index 3e25f79..e50cd30 100644
--- a/crates/core/src/manager.rs
+++ b/crates/core/src/manager.rs
@@ -158,7 +158,7 @@ impl Manager {
         })
     }
 
-    fn proxy_version(&self, env: &Environment) -> Result<ProxyVersion> {
+    pub(crate) fn proxy_version(&self, env: &Environment) -> Result<ProxyVersion> {
         let Some(id) = &env.input.proxy_id else { return Ok(None) };
         Ok(Some((id.clone(), self.store.proxy(id)?.updated_at)))
     }
@@ -243,8 +243,9 @@ impl Manager {
     }
 
     pub async fn check_proxy(&self, id: &str) -> Result<CheckResult> {
-        let forwarder = self.forward_saved(&self.store.proxy(id)?).await?;
-        self.check_exit(id, &forwarder).await
+        let proxy = self.store.proxy(id)?;
+        let forwarder = self.forward_saved(&proxy).await?;
+        self.check_exit(&proxy, &forwarder).await
     }
 
     /// 检测还没保存的填写内容，不写入任何记录。
@@ -280,14 +281,25 @@ impl Manager {
         forward(&proxy.input, self.secrets.get(&proxy_key(&proxy.id))?).await
     }
 
-    async fn check_exit(&self, id: &str, forwarder: &Forwarder) -> Result<CheckResult> {
+    /// `proxy` 是建立转发器时读到的那份。之后改过或删掉了，结果就不属于现在的代理，不写入。
+    pub(crate) async fn check_exit(
+        &self,
+        proxy: &Proxy,
+        forwarder: &Forwarder,
+    ) -> Result<CheckResult> {
         let result = check(forwarder, &self.check_url()?).await;
-        let found = result.as_ref().ok();
-        self.store.record_check(
-            id,
-            found.map(|r| r.ip.as_str()),
-            found.and_then(|r| r.country.as_deref()),
-        )?;
+        let current = match self.store.proxy(&proxy.id) {
+            Err(Error::NotFound(_)) => return result,
+            current => current?,
+        };
+        if current.updated_at == proxy.updated_at {
+            let found = result.as_ref().ok();
+            self.store.record_check(
+                &proxy.id,
+                found.map(|r| r.ip.as_str()),
+                found.and_then(|r| r.country.as_deref()),
+            )?;
+        }
         result
     }
 
@@ -348,7 +360,7 @@ impl Manager {
                 let forwarder = self.forward_saved(proxy).await?;
                 // 检测可能要等十几秒，退出应用时不等它。
                 tokio::select! {
-                    checked = self.check_exit(&proxy.id, &forwarder) => checked?,
+                    checked = self.check_exit(proxy, &forwarder) => checked?,
                     _ = cancel.notified() => {
                         return Err(Error::Conflict("启动已取消".into()));
                     }
@@ -494,7 +506,7 @@ impl Manager {
         self.slots().get(id)?.live.as_ref().map(|live| live.cdp.clone())
     }
 
-    fn changed(&self, id: &str) {
+    pub(crate) fn changed(&self, id: &str) {
         let _ = self.changes.send(id.into());
     }
 
```

- [x] **Step 5: 写页面**

新建 `crates/core/src/home.html`。数据一律用 `textContent` 写入；`{{nonce}}` 由服务端替换。

```html
<!doctype html>
<html lang="zh-CN">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width" />
    <title>环境首页</title>
    <style nonce="{{nonce}}">
      :root {
        color-scheme: light dark;
        --text: light-dark(#1d1d1f, #f5f5f7);
        --muted: light-dark(#5f5f64, #a5a5ab);
        --line: light-dark(#dcdce0, #3a3a3d);
        --page: light-dark(#f5f6f8, #161617);
        --card: light-dark(#fff, #262628);
        --danger: light-dark(#b42318, #ff9a90);
        --warn: light-dark(#8a4b00, #ffc46b);
        --accent: light-dark(#b84408, #ffa163);
      }
      * { box-sizing: border-box; }
      [hidden] { display: none !important; }
      body {
        margin: 0;
        padding: 40px 20px;
        background: var(--page);
        color: var(--text);
        font: 15px/1.6 -apple-system, "PingFang SC", "Microsoft YaHei", sans-serif;
      }
      main {
        max-width: 620px;
        margin: 0 auto;
        border: 1px solid var(--line);
        border-radius: 14px;
        background: var(--card);
      }
      header { display: flex; align-items: center; gap: 10px; padding: 16px 24px; }
      h1 { min-width: 0; margin: 0; font-size: 17px; overflow-wrap: anywhere; }
      #color { flex: none; width: 14px; height: 14px; border-radius: 4px; }
      section { padding: 28px 24px; border-block: 1px solid var(--line); text-align: center; }
      #ip { font-size: 32px; font-weight: 700; line-height: 1.4; overflow-wrap: anywhere; }
      .muted, dt { color: var(--muted); }
      .danger { color: var(--danger); }
      .warn { margin: 0; padding: 12px 24px 0; color: var(--warn); }
      button {
        min-height: 36px;
        margin-top: 14px;
        padding: 0 16px;
        border: 1px solid var(--line);
        border-radius: 8px;
        background: none;
        color: inherit;
        font: inherit;
        cursor: pointer;
      }
      button:disabled { opacity: 0.5; cursor: default; }
      button:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
      dl { display: grid; grid-template-columns: 80px minmax(0, 1fr); gap: 10px 16px; margin: 0; padding: 18px 24px 22px; }
      dd { margin: 0; overflow-wrap: anywhere; white-space: pre-wrap; }
    </style>
  </head>
  <body>
    <main>
      <header>
        <span id="color"></span>
        <h1 id="name"></h1>
      </header>
      <section aria-label="出口">
        <div class="muted">出口 IP</div>
        <div id="result" role="status">
          <div id="ip"></div>
          <div id="detail"></div>
        </div>
        <button id="check" type="button" disabled>重新检测</button>
      </section>
      <p id="restart" class="warn" hidden>代理已改，需重启生效</p>
      <dl id="info"></dl>
    </main>
    <script nonce="{{nonce}}">
      const $ = (id) => document.getElementById(id);
      const regions = new Intl.DisplayNames("zh-CN", { type: "region" });
      let data;

      function country(code) {
        if (!code) return "未知地区";
        try {
          return regions.of(code);
        } catch {
          return code;
        }
      }

      function show(check) {
        $("check").disabled = check === null;
        $("ip").textContent = check?.ip ?? "";
        $("detail").className = check?.error ? "danger" : "muted";
        if (check === null) $("detail").textContent = "检测中…";
        else if (check.error) $("detail").textContent = check.error.message;
        else {
          const time = new Date(check.at).toLocaleTimeString("zh-CN");
          $("detail").textContent = `${country(check.country)} · ${check.latency_ms} 毫秒 · ${time} 检测`;
        }
      }

      function row(label, value) {
        if (!value) return;
        const dt = document.createElement("dt");
        const dd = document.createElement("dd");
        dt.textContent = label;
        dd.textContent = value;
        $("info").append(dt, dd);
      }

      // 直连环境在浏览器里检测：用户开着系统代理时，只有这样测到的才是真实出口。
      async function checkHere(url) {
        const started = performance.now();
        const failed = (message) => ({ error: { message } });
        let response;
        try {
          response = await fetch(url, {
            credentials: "omit",
            referrerPolicy: "no-referrer",
            cache: "no-store",
            signal: AbortSignal.timeout(20_000),
          });
        } catch (error) {
          if (error.name === "TimeoutError") return failed("检测超时");
          return failed("检测失败：连不上检测服务，或它不允许网页读取");
        }
        const answer = response.ok ? await response.json().catch(() => null) : null;
        if (typeof answer?.ip !== "string") return failed("检测服务没有返回可用的结果");
        const latency_ms = Math.round(performance.now() - started);
        return { ip: answer.ip, country: answer.country, latency_ms, at: Date.now() };
      }

      async function check() {
        show(null);
        try {
          if (data.check_url) show(await checkHere(data.check_url));
          else show(await (await fetch("check", { method: "POST" })).json());
        } catch {
          show({ error: { message: "环境没有在运行" } });
        }
      }

      async function load() {
        data = await (await fetch("data")).json();
        document.title = data.name;
        $("name").textContent = data.name;
        if (/^#[0-9a-f]{6}$/i.test(data.color)) $("color").style.backgroundColor = data.color;
        $("restart").hidden = !data.restart_required;
        row("网络", data.proxy ? `代理 · ${data.proxy.name}` : "直连 · 使用本机网络");
        row("分组", data.group);
        row("标签", data.tags.join("、"));
        row("备注", data.note);
        row("内核版本", data.kernel);
        if (data.check) show(data.check);
        else await check();
      }

      $("check").addEventListener("click", check);
      load().catch(() => show({ error: { message: "读不到环境信息，请重启环境" } }));
    </script>
  </body>
</html>
```

- [x] **Step 6: 写服务**

放在 `crates/core/src/home.rs` 里、测试的前面：

```rust
//! 环境首页：没有设置启动页时，环境打开的第一个网页。
//! 每个环境一个只监听本机的随机端口，路径里带随机值，别的网页猜不到也读不到。

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderName, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::check::CheckResult;
use crate::forwarder::Forwarder;
use crate::manager::Manager;
use crate::model::Proxy;
use crate::store::now_ms;
use crate::{Error, Result};

const HTML: &str = include_str!("home.html");

/// 丢弃它会关闭端口。
pub struct Home {
    page: Arc<Page>,
    task: JoinHandle<()>,
}

struct Page {
    env_id: String,
    manager: Weak<Manager>,
    host: String,
    secret: String,
    /// `None` 表示直连。
    link: Mutex<Option<Link>>,
    checking: tokio::sync::Mutex<()>,
}

/// 环境启动时用的代理和最近一次检测结果。
#[derive(Clone)]
pub struct Link {
    pub proxy: Proxy,
    /// 弱引用：环境停止时转发端口照常关闭。
    pub forwarder: Weak<Forwarder>,
    pub check: Checked,
}

#[derive(Clone, Serialize)]
pub struct Checked {
    #[serde(flatten)]
    outcome: Outcome,
    at: i64,
}

#[derive(Clone, Serialize)]
#[serde(untagged)]
enum Outcome {
    Ok(CheckResult),
    Failed { error: Value },
}

impl Checked {
    pub fn new(result: Result<CheckResult>) -> Self {
        let outcome = match result {
            Ok(result) => Outcome::Ok(result),
            Err(e) => {
                Outcome::Failed { error: json!({"code": e.code(), "message": e.to_string()}) }
            }
        };
        Self { outcome, at: now_ms() }
    }
}

impl Home {
    pub async fn start(manager: Weak<Manager>, env_id: &str, link: Option<Link>) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let page = Arc::new(Page {
            env_id: env_id.into(),
            manager,
            host: listener.local_addr()?.to_string(),
            secret: Uuid::new_v4().simple().to_string(),
            link: Mutex::new(link),
            checking: Default::default(),
        });
        let app = Router::new().fallback(serve).with_state(page.clone());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Ok(Self { page, task })
    }

    pub fn url(&self) -> String {
        format!("http://{}/{}/", self.page.host, self.page.secret)
    }

    /// 异常退出后重新启动：地址不变，换成新的转发器和检测结果。
    pub fn relink(&self, link: Option<Link>) {
        *self.page.link() = link;
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(
    State(page): State<Arc<Page>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let header = |name: HeaderName| headers.get(name).and_then(|v| v.to_str().ok());
    let path = uri.path().trim_start_matches('/');
    let (secret, rest) = path.split_once('/').unwrap_or((path, "?"));
    // `Host` 不对说明是 DNS 重绑定。
    let known = header(header::HOST) == Some(&page.host)
        && bool::from(secret.as_bytes().ct_eq(page.secret.as_bytes()));
    if !known {
        return StatusCode::NOT_FOUND.into_response();
    }
    let own = format!("http://{}", page.host);
    let mut response = match (&method, rest) {
        (&Method::GET, "") => page.html(),
        (&Method::GET, "data") => page.data().map_or_else(unavailable, json_response),
        (&Method::POST, "check") if header(header::ORIGIN) == Some(&own) => {
            json_response(json!(page.check().await))
        }
        (&Method::POST, "check") => StatusCode::FORBIDDEN.into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    headers.insert(header::REFERRER_POLICY, "same-origin".parse().unwrap());
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    response
}

fn json_response(value: Value) -> Response {
    axum::Json(value).into_response()
}

fn unavailable(_: Error) -> Response {
    StatusCode::SERVICE_UNAVAILABLE.into_response()
}

impl Page {
    fn link(&self) -> MutexGuard<'_, Option<Link>> {
        self.link.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn manager(&self) -> Result<Arc<Manager>> {
        self.manager.upgrade().ok_or_else(not_running)
    }

    fn html(&self) -> Response {
        let nonce = Uuid::new_v4().simple().to_string();
        // 只有直连环境的页面需要访问检测服务。
        let service = match (&*self.link(), self.manager().and_then(|m| m.check_url())) {
            (None, Ok(url)) => reqwest::Url::parse(&url)
                .map(|url| url.origin().ascii_serialization())
                .unwrap_or_default(),
            _ => String::new(),
        };
        let policy = format!(
            "default-src 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; \
             connect-src 'self' {service}; base-uri 'none'; form-action 'none'; \
             frame-ancestors 'none'"
        );
        let headers = [
            (header::CONTENT_TYPE, "text/html; charset=utf-8".into()),
            (header::CONTENT_SECURITY_POLICY, policy),
        ];
        (headers, HTML.replace("{{nonce}}", &nonce)).into_response()
    }

    /// 名称、备注等每次都读最新的；代理是启动时用的那个。
    fn data(&self) -> Result<Value> {
        let manager = self.manager()?;
        let env = manager.store.environment(&self.env_id)?;
        let groups = manager.store.groups()?;
        let group = groups.into_iter().find(|g| Some(&g.id) == env.input.group_id.as_ref());
        let link = self.link().clone();
        let used = link.as_ref().map(|l| (l.proxy.id.clone(), l.proxy.updated_at));
        let restart_required = manager.proxy_version(&env)? != used;
        let check_url = if link.is_none() { Some(manager.check_url()?) } else { None };
        Ok(json!({
            "name": env.input.name,
            "color": env.input.color,
            "group": group.map(|g| g.name),
            "tags": env.input.tags,
            "note": env.input.note,
            "kernel": manager.kernel().map(|k| &k.version),
            "restart_required": restart_required,
            "proxy": link.as_ref().map(|l| json!({"name": l.proxy.input.name})),
            "check": link.as_ref().map(|l| &l.check),
            "check_url": check_url,
        }))
    }

    /// 同时来的请求只检测一次，后到的等第一个的结果。
    async fn check(&self) -> Checked {
        let seen = self.link().as_ref().map(|l| l.check.at);
        let _guard = self.checking.lock().await;
        let Some(link) = self.link().clone() else { return Checked::new(Err(not_running())) };
        if Some(link.check.at) != seen {
            return link.check;
        }
        let (Some(forwarder), Ok(manager)) = (link.forwarder.upgrade(), self.manager()) else {
            return Checked::new(Err(not_running()));
        };
        let checked = Checked::new(manager.check_exit(&link.proxy, &forwarder).await);
        if let Some(current) = &mut *self.link() {
            // 检测期间环境可能已经重启，别覆盖新的结果。
            if Weak::ptr_eq(&current.forwarder, &link.forwarder) {
                current.check = checked.clone();
            }
        }
        manager.changed(&self.env_id);
        checked
    }
}

fn not_running() -> Error {
    Error::Conflict("环境没有在运行".into())
}
```

- [x] **Step 7: 确认通过**

Run: `cargo test -p bottreas-core --lib home`
Expected: 4 passed。

- [x] **Step 8: 提交**

```bash
git add Cargo.lock crates/core
git commit -m "feat(core): serve a local home page for each environment"
```

---

### Task 3: 启动环境时打开首页

**Files:**
- Modify: `crates/core/src/manager.rs`
- Test: `crates/core/tests/home.rs`

**Interfaces:**
- Consumes：Task 1 的测试工具；Task 2 的 `Home`、`Link`、`Checked`
- Produces：`enum FirstPage { Url(String), Restore, NewTab }`，取代 `arguments` 的 `restore_tabs: bool`

- [x] **Step 1: 写失败的测试**

新建 `crates/core/tests/home.rs`：

```rust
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
use bottreas_core::process::Kernel;
use bottreas_core::secrets::MemoryStore;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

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
```

- [x] **Step 2: 确认失败**

Run: `cargo test -p bottreas-core --test home --no-fail-fast`
Expected: 4 failed、1 passed。已通过的是 `a_start_page_replaces_the_home`，它保证原有行为不变。

- [x] **Step 3: 接入启动流程**

要点：

- 首页在启动浏览器之前打开，端口开不了就改为打开新标签页。
- 正常停止、启动失败、移入回收站时关闭；异常退出时保留，再次启动时用 `relink` 换成新的转发器。
- 需要同时拿两把锁时，先 `slots` 后 `homes`。

```diff
diff --git a/crates/core/src/manager.rs b/crates/core/src/manager.rs
index e50cd30..bca6f49 100644
--- a/crates/core/src/manager.rs
+++ b/crates/core/src/manager.rs
@@ -15,6 +15,7 @@ use uuid::Uuid;
 use crate::cdp::Cdp;
 use crate::check::{CheckResult, DEFAULT_CHECK_URL, check};
 use crate::forwarder::Forwarder;
+use crate::home::{Checked, Home, Link};
 use crate::model::{EnvFilter, EnvInput, Environment, Proxy, ProxyInput};
 use crate::process::{self, Kernel};
 use crate::secrets::{SecretStore, proxy_key};
@@ -64,6 +65,8 @@ pub struct Manager {
     slots: Mutex<HashMap<String, Slot>>,
     /// 正在退出，不再接受启动。只在持有 `slots` 时读写。
     closing: AtomicBool,
+    /// 环境首页。异常退出后保留，恢复的标签页才能打开。需要同时拿两把锁时，先 `slots` 后 `homes`。
+    homes: Mutex<HashMap<String, Home>>,
     changes: broadcast::Sender<String>,
     /// 持有期间，另一个主控打不开同一份数据。
     _lock: File,
@@ -81,7 +84,7 @@ struct Live {
     cdp: Arc<Cdp>,
     ticket: String,
     pid: u32,
-    forwarder: Option<Forwarder>,
+    forwarder: Option<Arc<Forwarder>>,
     proxy: ProxyVersion,
     exited: watch::Receiver<bool>,
 }
@@ -103,6 +106,7 @@ impl Manager {
             kernel: config.kernel,
             slots: Mutex::default(),
             closing: AtomicBool::new(false),
+            homes: Mutex::default(),
             changes: broadcast::channel(256).0,
             _lock: lock,
         };
@@ -123,6 +127,10 @@ impl Manager {
         self.slots.lock().unwrap_or_else(|e| e.into_inner())
     }
 
+    fn homes(&self) -> MutexGuard<'_, HashMap<String, Home>> {
+        self.homes.lock().unwrap_or_else(|e| e.into_inner())
+    }
+
     fn env_dir(&self, id: &str) -> PathBuf {
         self.data_dir.join("envs").join(id)
     }
@@ -168,7 +176,9 @@ impl Manager {
         // 拿着锁改，防止和启动同时发生。
         let slots = self.slots();
         self.require_stopped(&slots, id)?;
-        self.store.set_deleted(id, Some(now_ms()))
+        self.store.set_deleted(id, Some(now_ms()))?;
+        self.homes().remove(id);
+        Ok(())
     }
 
     pub fn restore(&self, id: &str) -> Result<()> {
@@ -334,7 +344,9 @@ impl Manager {
         let task = tokio::spawn(async move {
             let result = manager.launch(&id, restore_tabs, &cancel).await;
             if result.is_err() {
-                manager.slots().insert(id.clone(), Slot::default());
+                let mut slots = manager.slots();
+                slots.insert(id.clone(), Slot::default());
+                manager.homes().remove(&id);
             }
             manager.changed(&id);
             result
@@ -355,26 +367,48 @@ impl Manager {
         }
 
         let proxy = env.input.proxy_id.as_deref().map(|id| self.store.proxy(id)).transpose()?;
-        let forwarder = match &proxy {
+        let (forwarder, link) = match &proxy {
             Some(proxy) => {
-                let forwarder = self.forward_saved(proxy).await?;
+                let forwarder = Arc::new(self.forward_saved(proxy).await?);
                 // 检测可能要等十几秒，退出应用时不等它。
-                tokio::select! {
+                let result = tokio::select! {
                     checked = self.check_exit(proxy, &forwarder) => checked?,
                     _ = cancel.notified() => {
                         return Err(Error::Conflict("启动已取消".into()));
                     }
                 };
-                Some(forwarder)
+                let link = Link {
+                    proxy: proxy.clone(),
+                    forwarder: Arc::downgrade(&forwarder),
+                    check: Checked::new(Ok(result)),
+                };
+                (Some(forwarder), Some(link))
             }
-            None => None,
+            None => (None, None),
         };
 
-        if restore_tabs {
+        let first_page = if restore_tabs {
             forget_crash(&dir)?;
-        }
-        let port = forwarder.as_ref().map(Forwarder::port);
-        let args = arguments(&env, &dir, port, restore_tabs, &kernel.extra_args);
+            if let Some(home) = self.homes().get(id) {
+                home.relink(link);
+            }
+            FirstPage::Restore
+        } else if let Some(url) = &env.input.start_url {
+            FirstPage::Url(url.clone())
+        } else {
+            match Home::start(Arc::downgrade(self), id, link).await {
+                Ok(home) => {
+                    let url = home.url();
+                    self.homes().insert(id.into(), home);
+                    FirstPage::Url(url)
+                }
+                // 首页只是方便查看，开不了不该挡住环境。
+                Err(_) => FirstPage::NewTab,
+            }
+        };
+
+        let port = forwarder.as_ref().map(|f| f.port());
+        let args = arguments(&env, &dir, port, first_page, &kernel.extra_args);
         let (mut child, cdp) = process::spawn(kernel, &args)?;
         let pid = child.id().ok_or_else(|| Error::Browser("浏览器启动后立即退出".into()))?;
         let ready = timeout(READY_TIMEOUT, async {
@@ -422,6 +456,9 @@ impl Manager {
                 // 用户自己退出浏览器也是正常停止。
                 let stopped = clean || slot.state == RunState::Stopping;
                 slot.state = if stopped { RunState::Stopped } else { RunState::Crashed };
+                if stopped {
+                    manager.homes().remove(&id);
+                }
                 // 转发端口随 Live 一起关闭。
                 slot.live = None;
             }
@@ -549,11 +586,17 @@ fn forget_crash(dir: &Path) -> Result<()> {
     Ok(())
 }
 
+enum FirstPage {
+    Url(String),
+    Restore,
+    NewTab,
+}
+
 fn arguments(
     env: &Environment,
     dir: &Path,
     proxy_port: Option<u16>,
-    restore_tabs: bool,
+    first_page: FirstPage,
     extra: &[String],
 ) -> Vec<OsString> {
     let mut data_dir = OsString::from("--user-data-dir=");
@@ -573,10 +616,10 @@ fn arguments(
         args.push("--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1".into());
     }
     args.extend(extra.iter().map(OsString::from));
-    if restore_tabs {
-        args.push("--restore-last-session".into());
-    } else if let Some(url) = &env.input.start_url {
-        args.push(url.into());
+    match first_page {
+        FirstPage::Url(url) => args.push(url.into()),
+        FirstPage::Restore => args.push("--restore-last-session".into()),
+        FirstPage::NewTab => {}
     }
     args
 }
@@ -585,18 +628,16 @@ fn arguments(
 mod tests {
     use super::*;
 
-    fn args(proxy_port: Option<u16>, restore_tabs: bool) -> Vec<String> {
-        let mut input = EnvInput::named("一号店 --no-sandbox");
-        input.start_url = Some("https://example.com/".into());
+    fn args(proxy_port: Option<u16>, first_page: FirstPage) -> Vec<String> {
         let env = Environment {
             id: "id".into(),
-            input,
+            input: EnvInput::named("一号店 --no-sandbox"),
             kernel_major: None,
             created_at: 0,
             last_started_at: None,
             deleted_at: None,
         };
-        arguments(&env, Path::new("/data/envs/id"), proxy_port, restore_tabs, &[])
+        arguments(&env, Path::new("/data/envs/id"), proxy_port, first_page, &[])
             .into_iter()
             .map(|a| a.into_string().unwrap())
             .collect()
@@ -604,7 +645,7 @@ mod tests {
 
     #[test]
     fn direct_environment_has_no_proxy_flags() {
-        let args = args(None, false);
+        let args = args(None, FirstPage::Url("https://example.com/".into()));
         assert!(args.contains(&"--user-data-dir=/data/envs/id".into()));
         assert!(!args.iter().any(|a| a.contains("proxy") || a.contains("resolver")));
         assert_eq!(args.last().unwrap(), "https://example.com/");
@@ -612,7 +653,7 @@ mod tests {
 
     #[test]
     fn proxied_environment_blocks_dns_and_webrtc_leaks() {
-        let args = args(Some(4000), false);
+        let args = args(Some(4000), FirstPage::NewTab);
         assert!(args.contains(&"--proxy-server=socks5://127.0.0.1:4000".into()));
         assert!(args.contains(&"--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1".into()));
         let webrtc = "--webrtc-ip-handling-policy=disable_non_proxied_udp";
@@ -621,11 +662,11 @@ mod tests {
 
     #[test]
     fn name_cannot_add_a_flag_and_sandbox_stays_on() {
-        assert!(!args(None, false).contains(&"--no-sandbox".into()));
+        assert!(!args(None, FirstPage::NewTab).contains(&"--no-sandbox".into()));
     }
 
     #[test]
     fn restoring_tabs_does_not_open_the_start_page() {
-        assert_eq!(args(None, true).last().unwrap(), "--restore-last-session");
+        assert_eq!(args(None, FirstPage::Restore).last().unwrap(), "--restore-last-session");
     }
 }
```

- [x] **Step 4: 确认通过**

Run: `cargo test -p bottreas-core -p bottreas-api --no-fail-fast`
Expected: 全部通过，其中 `tests/home.rs` 5 passed。恢复标签页的两项各要约 11 秒，因为浏览器启动约 10 秒后才写配置。

- [x] **Step 5: 提交**

```bash
git add crates/core
git commit -m "feat(core): open the home page when no start page is set"
```

---

### Task 4: 界面文字和整体验证

**Files:**
- Modify: `apps/desktop/src/views/environments/EnvDialog.tsx`
- Modify: `apps/desktop/src/views/settings/SettingsView.tsx`

- [x] **Step 1: 改两处说明**

```diff
diff --git a/apps/desktop/src/views/environments/EnvDialog.tsx b/apps/desktop/src/views/environments/EnvDialog.tsx
index bcef2f5..33ac805 100644
--- a/apps/desktop/src/views/environments/EnvDialog.tsx
+++ b/apps/desktop/src/views/environments/EnvDialog.tsx
@@ -201,7 +201,7 @@ export function EnvDialog({
             />
           )}
         </Field>
-        <Field label="启动页" hint="留空则打开新标签页。" error={errorOf("start_url")}>
+        <Field label="启动页" hint="留空则打开环境首页，显示出口 IP 和环境信息。" error={errorOf("start_url")}>
           {(control) => (
             <input
               {...control}
diff --git a/apps/desktop/src/views/settings/SettingsView.tsx b/apps/desktop/src/views/settings/SettingsView.tsx
index 966ed22..37c9cc9 100644
--- a/apps/desktop/src/views/settings/SettingsView.tsx
+++ b/apps/desktop/src/views/settings/SettingsView.tsx
@@ -106,7 +106,9 @@ function CheckService({
       <div className="settings__head">
         <div>
           <h2 id="settings-check">代理检测服务</h2>
-          <p>通过代理访问这个地址，查出口 IP 和国家。请求里不带环境和账号信息。</p>
+          <p>
+            查出口 IP 和国家，请求里不带环境和账号信息。直连环境的首页也会访问它，并要求它允许网页跨域读取。
+          </p>
         </div>
       </div>
       <form
```

- [x] **Step 2: 跑全部自动检查**

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build -p bottreas-api --example serve && (cd e2e && npm ci && npm test)
cd apps/desktop && npm ci && npm run check
WEBKIT_PATH="$HOME/Library/Caches/ms-playwright/webkit-2336/pw_run.sh" npm run test:ui
```

Expected: 全部通过，其中界面测试 86 passed。本机没有 Playwright 1.65.2 对应的 WebKit，不设 `WEBKIT_PATH` 时所有 `[webkit]` 用例会报 `Executable doesn't exist`，这不是代码问题。

- [x] **Step 3: 提交**

```bash
git add apps/desktop
git commit -m "docs(desktop): explain what opens without a start page"
```

- [ ] **Step 4: 在真实窗口里人工检查**（部分完成，结果见文末）

自动测试都用无界面模式，这一步不能省。按 `apps/desktop/src-tauri/README.md` 启动应用，用临时的数据目录，不要用真实账号：

1. 新建不填启动页的直连环境，启动后显示自己的名称、颜色和出口 IP。
2. 开着系统代理再启动一次，首页的 IP 与在同一窗口访问 `https://ipinfo.io/json` 看到的一致。
3. 新建绑定代理的环境，首页显示代理的出口 IP；停掉代理后点“重新检测”，显示原因且不留旧 IP。
4. 等 15 秒后在“活动监视器”里强制结束这个环境的浏览器，再次启动，首页标签恢复并能重新检测。
5. 切换系统的浅色和深色，用 Tab 和回车操作“重新检测”。

把结果写进提交说明或本文末尾。没做的项目写明没做。

## 不在本计划里

| 事项 | 原因 |
|---|---|
| 抓包确认断开代理后没有直连流量（设计第 9 节第 3 条） | 需要隔离网络。自动测试能证明转发器不直连，抓包随第一阶段的发布验收一起做 |
| 用自有内核重跑 | 内核还没有编译出来 |
| Windows | 第一阶段核心只支持 macOS |

## 真实窗口检查结果（2026-12-15）

| 项目 | 结果 |
|---|---|
| 1. 直连环境的首页 | 首页打开，标题正确。窗口在查看前已被关闭，没有看到页面上的出口 IP |
| 2. 系统代理下的 IP 是否一致 | 没做，当时系统代理没有开启 |
| 3. 代理环境的首页 | 显示了代理的出口 IP。没做停掉代理后的“重新检测”，自动测试有覆盖 |
| 4. 强制结束后恢复 | 没做，自动测试有覆盖 |
| 5. 深浅色和键盘操作 | 没做 |
