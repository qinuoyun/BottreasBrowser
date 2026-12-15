# 主控核心与 API Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 做出不带界面的主控：能管理多个浏览器环境和代理、启停 Chromium，并让 Playwright 通过本机 API 操作环境。

**Architecture:** `bottreas-core` 是不依赖界面的 Rust 库，用 SQLite 存数据，每个环境一个 Chromium 进程，通过调试管道控制，代理经本机 SOCKS5 转发器连接。`bottreas-api` 在它之上提供 HTTP 接口和 CDP 中继。本计划用普通 Chromium 开发，不依赖自有内核。

**Tech Stack:** Rust 1.95（edition 2024）、tokio、axum 0.8、rusqlite、rustls、Node.js 自带测试框架、playwright-core。

**Spec:** `docs/superpowers/specs/2026-12-14-multi-env-browser-design.md`（本计划实现第 3～7 节、第 10 节的相关部分和第 11 节的前四类测试）

## Global Constraints

- 本计划只支持 macOS arm64。平台相关代码只放在 `crates/core/src/process.rs`。
- `crates/core` 不依赖 Tauri，也不依赖 `crates/api`。
- 任何情况下都不加 `--no-sandbox`。
- 代理不可用时连接必须失败，**不得回退直连**；转发器里不能有直连分支。
- WebRTC 参数是 `--webrtc-ip-handling-policy`。带 `force-` 前缀的同类参数在完整浏览器里不起作用，实测会绕过代理发 UDP。
- 代理密码和 API 令牌只存系统钥匙串，不进数据库、日志、`Debug` 输出和 API 响应。
- API 只监听 `127.0.0.1`，默认端口 `17890`；拒绝带 `Origin` 的请求和非本机 `Host`。
- API 错误统一为 `{ "error": { "code", "message" } }`。
- 给用户看的文字和注释用中文；提交信息用 `type(scope): summary`。
- 每个任务提交前 `cargo fmt --check` 和 `cargo clippy --workspace --all-targets -- -D warnings` 都要通过。

## 不在本计划里

| 设计中的要求 | 放在哪里 |
|---|---|
| 系统钥匙串的真实读写验证（本计划只用内存实现做测试） | 第 3 份计划，随签名后的应用一起验证 |
| 内核下载、验签、磁盘空间检查、大版本升级前备份（第 8 节） | 第 2 份计划：内核 |
| 桌面界面、托盘、日志、批量启动的并发限制、定时清理回收站（第 9 节） | 第 3 份计划：桌面界面与发布 |
| Windows 的进程启动与清理 | 第 3 份计划 |
| 隔离网络抓包、崩溃后标签页恢复的人工验收 | 第 3 份计划 |

本计划提供它们需要的接口，例如 `Manager::purge_expired` 和 `Manager::subscribe`。**没有升级前备份之前，不要用它管理真实账号。**

## File Structure

| 文件 | 职责 |
|---|---|
| `crates/core/src/error.rs` | 错误类型和稳定的错误代码 |
| `crates/core/src/model.rs` | 环境、分组、代理的数据结构和输入校验 |
| `crates/core/src/schema.sql`、`store.rs` | 表结构、迁移、读写 |
| `crates/core/src/secrets.rs` | 钥匙串接口，及测试用的内存实现 |
| `crates/core/src/upstream.rs` | 连接 HTTP、HTTPS、SOCKS5 上游代理 |
| `crates/core/src/forwarder.rs` | 每个环境的本机 SOCKS5 端口 |
| `crates/core/src/check.rs` | 出口 IP 检测 |
| `crates/core/src/cdp.rs` | 调试管道收发，外部客户端的会话隔离 |
| `crates/core/src/process.rs` | 启动、识别、结束 Chromium 进程 |
| `crates/core/src/manager.rs` | 环境生命周期，把上面各部分组合起来 |
| `crates/api/src/*` | `lib` 启停服务，`guard` 鉴权，`routes` 接口，`relay` CDP 中继，`error` 错误格式 |
| `e2e/` | Playwright 端到端测试 |

## 准备测试用的 Chromium

Task 4 和 Task 6 需要环境变量 `BOTTREAS_KERNEL` 指向 Chromium 可执行文件。本机已有一份：

```bash
export BOTTREAS_KERNEL="$HOME/Library/Caches/ms-playwright/chromium-1255/chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing"
```

在新终端里要重新设置。文件不存在时，在 `e2e/` 里运行 `npx playwright-core install chromium`，新路径用 `node -p 'require("playwright-core").chromium.executablePath()'` 查看。

---

### Task 1: 工作区、数据模型与存储

**Files:**
- Create: `Cargo.toml`、`.gitignore`、`rustfmt.toml`、`crates/core/Cargo.toml`
- Create: `crates/core/src/{lib,error,model,store,secrets}.rs`、`crates/core/src/schema.sql`
- Test: `crates/core/tests/store.rs`

**Interfaces:**
- Consumes: 无
- Produces:
  - `Error::code(&self) -> &'static str`，`ProxyError::{Auth, Connect(String), Timeout, Refused(String)}`
  - `EnvInput`、`Environment { id, input, kernel_major, .. }`、`EnvFilter`、`ProxyInput`、`Proxy`、`Scheme::{Http, Https, Socks5}`
  - `Store::open(&Path) -> Result<Store>` 及环境、分组、代理、设置的读写方法
  - `trait SecretStore { get, set, delete }`，实现有 `KeyringStore::new(service)` 和 `MemoryStore::default()`

- [ ] **Step 1: 建立工作区**

写入 `Cargo.toml`：

````toml
[workspace]
resolver = "3"
members = ["crates/core"]

[workspace.package]
version = "0.1.0"
edition = "2024"
rust-version = "1.95"
publish = false

[workspace.dependencies]
bottreas-core = { path = "crates/core" }
axum = { version = "0.8", features = ["ws"] }
base64 = "0.22"
command-fds = "0.3"
futures-util = "0.3"
keyring = { version = "3", features = ["apple-native", "windows-native"] }
nix = { version = "0.30", features = ["signal"] }
rcgen = "0.13"
reqwest = { version = "0.12", default-features = false, features = ["json", "rustls-tls", "socks"] }
rusqlite = { version = "0.37", features = ["bundled"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
subtle = "2"
tempfile = "3"
thiserror = "2"
tokio = { version = "1", features = ["full"] }
tokio-rustls = { version = "0.26", default-features = false, features = ["aws-lc-rs", "tls12"] }
tokio-tungstenite = "0.26"
uuid = { version = "1", features = ["v4"] }
webpki-roots = "1"
````

写入 `.gitignore`：

````text
/target
node_modules
.DS_Store
````

写入 `rustfmt.toml`：

````toml
use_small_heuristics = "Max"
````

写入 `crates/core/Cargo.toml`：

````toml
[package]
name = "bottreas-core"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
publish.workspace = true

[dependencies]
base64.workspace = true
keyring.workspace = true
reqwest.workspace = true
rusqlite.workspace = true
serde.workspace = true
serde_json.workspace = true
thiserror.workspace = true
tokio.workspace = true
tokio-rustls.workspace = true
uuid.workspace = true
webpki-roots.workspace = true

[target.'cfg(unix)'.dependencies]
command-fds.workspace = true
nix.workspace = true

[dev-dependencies]
rcgen.workspace = true
tempfile.workspace = true
````

写入 `crates/core/src/lib.rs`：

````rust
// 模块在 Step 4 加入。
````

- [ ] **Step 2: 写失败的测试**

写入 `crates/core/tests/store.rs`：

````rust
use bottreas_core::model::{EnvFilter, EnvInput, ProxyInput, Scheme};
use bottreas_core::secrets::{MemoryStore, SecretStore};
use bottreas_core::store::{Store, now_ms};

fn open() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("browser.db")).unwrap();
    (dir, store)
}

fn proxy_input() -> ProxyInput {
    ProxyInput {
        name: "香港".into(),
        scheme: Scheme::Socks5,
        host: "proxy.test".into(),
        port: 1080,
        username: Some("u".into()),
        password: Some("secret-pw".into()),
    }
}

#[test]
fn environment_round_trips_and_survives_reopen() {
    let (dir, store) = open();
    let group = store.create_group("店铺").unwrap();
    let mut input = EnvInput::named("一号店");
    input.group_id = Some(group.id.clone());
    input.tags = vec!["小红书".into(), "主号".into(), "小红书".into()];
    let env = store.create_environment(&input).unwrap();
    assert_eq!(env.input.tags.len(), 2);
    drop(store);

    let store = Store::open(&dir.path().join("browser.db")).unwrap();
    assert_eq!(store.environment(&env.id).unwrap(), env);
    let by_tag = EnvFilter { tag: Some("主号".into()), ..Default::default() };
    assert_eq!(store.environments(&by_tag).unwrap().len(), 1);
    let other = EnvFilter { tag: Some("没有".into()), ..Default::default() };
    assert!(store.environments(&other).unwrap().is_empty());

    store.delete_group(&group.id).unwrap();
    assert_eq!(store.environment(&env.id).unwrap().input.group_id, None);
}

#[test]
fn trash_hides_and_restores() {
    let (_dir, store) = open();
    let env = store.create_environment(&EnvInput::named("a")).unwrap();
    store.set_deleted(&env.id, Some(now_ms())).unwrap();
    assert!(store.environments(&EnvFilter::default()).unwrap().is_empty());
    let trash = EnvFilter { deleted: true, ..Default::default() };
    assert_eq!(store.environments(&trash).unwrap().len(), 1);
    store.set_deleted(&env.id, None).unwrap();
    assert_eq!(store.environments(&EnvFilter::default()).unwrap().len(), 1);
}

#[test]
fn rejects_bad_input() {
    let (_dir, store) = open();
    let code = |input: &EnvInput| store.create_environment(input).unwrap_err().code();
    assert_eq!(code(&EnvInput::named("  ")), "invalid");
    let mut input = EnvInput::named("a");
    input.color = "red".into();
    assert_eq!(code(&input), "invalid");
    let mut input = EnvInput::named("a");
    input.start_url = Some("--no-sandbox".into());
    assert_eq!(code(&input), "invalid");
    let mut input = EnvInput::named("a");
    input.proxy_id = Some("missing".into());
    assert_eq!(code(&input), "not_found");
}

#[test]
fn proxy_in_use_cannot_be_deleted_even_from_trash() {
    let (_dir, store) = open();
    let proxy = store.create_proxy(&proxy_input()).unwrap();
    let mut input = EnvInput::named("a");
    input.proxy_id = Some(proxy.id.clone());
    let env = store.create_environment(&input).unwrap();
    store.set_deleted(&env.id, Some(now_ms())).unwrap();
    assert_eq!(store.delete_proxy(&proxy.id).unwrap_err().code(), "conflict");
    store.purge_environment(&env.id).unwrap();
    store.delete_proxy(&proxy.id).unwrap();
}

#[test]
fn check_result_does_not_count_as_proxy_change() {
    let (_dir, store) = open();
    let proxy = store.create_proxy(&proxy_input()).unwrap();
    store.record_check(&proxy.id, Some("1.2.3.4"), Some("HK")).unwrap();
    let checked = store.proxy(&proxy.id).unwrap();
    assert_eq!(checked.updated_at, proxy.updated_at);
    assert_eq!(checked.last_exit_ip.as_deref(), Some("1.2.3.4"));
    assert!(store.update_proxy(&proxy.id, &proxy_input()).unwrap().updated_at > proxy.updated_at);
}

#[test]
fn password_never_reaches_database_json_or_debug() {
    let (dir, store) = open();
    let proxy = store.create_proxy(&proxy_input()).unwrap();
    assert!(!serde_json::to_string(&proxy).unwrap().contains("password"));
    assert!(!format!("{:?}", proxy_input()).contains("secret-pw"));
    let bytes = std::fs::read(dir.path().join("browser.db")).unwrap();
    assert!(!bytes.windows(9).any(|w| w == b"secret-pw"));
}

#[test]
fn refuses_database_from_a_newer_app() {
    let (dir, store) = open();
    drop(store);
    let path = dir.path().join("browser.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.pragma_update(None, "user_version", 999).unwrap();
    drop(conn);
    assert!(Store::open(&path).is_err());
}

#[test]
fn memory_secrets() {
    let secrets = MemoryStore::default();
    secrets.delete("k").unwrap();
    secrets.set("k", "v").unwrap();
    assert_eq!(secrets.get("k").unwrap().as_deref(), Some("v"));
    secrets.delete("k").unwrap();
    assert_eq!(secrets.get("k").unwrap(), None);
}
````

- [ ] **Step 3: 运行，确认失败**

Run: `cargo test -p bottreas-core`
Expected: 编译失败，提示找不到 `bottreas_core::model`、`store`、`secrets`

- [ ] **Step 4: 写实现**

`ProxyInput.password` 只写不读：序列化时跳过，`Debug` 只输出地址。迁移只能在 `MIGRATIONS` 末尾追加。

写入 `crates/core/src/error.rs`：

````rust
use serde::Serialize;

/// 代理失败的原因。界面要能区分，所以不合并成一句话。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum ProxyError {
    #[error("代理用户名或密码不正确")]
    Auth,
    #[error("连接不上代理：{0}")]
    Connect(String),
    #[error("连接代理超时")]
    Timeout,
    #[error("代理拒绝了请求：{0}")]
    Refused(String),
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("找不到{0}")]
    NotFound(&'static str),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Proxy(#[from] ProxyError),
    #[error("{0}")]
    Browser(String),
    #[error("无法访问系统钥匙串：{0}")]
    Secret(String),
    #[error("数据库错误：{0}")]
    Db(#[from] rusqlite::Error),
    #[error("文件错误：{0}")]
    Io(#[from] std::io::Error),
}

impl Error {
    /// 给 API 调用方判断用的稳定代码。
    pub fn code(&self) -> &'static str {
        match self {
            Error::NotFound(_) => "not_found",
            Error::Conflict(_) => "conflict",
            Error::Invalid(_) => "invalid",
            Error::Proxy(ProxyError::Auth) => "proxy_auth",
            Error::Proxy(ProxyError::Connect(_)) => "proxy_connect",
            Error::Proxy(ProxyError::Timeout) => "proxy_timeout",
            Error::Proxy(ProxyError::Refused(_)) => "proxy_refused",
            Error::Browser(_) => "browser",
            Error::Secret(_) => "secret",
            Error::Db(_) => "database",
            Error::Io(_) => "io",
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;
````

写入 `crates/core/src/model.rs`：

````rust
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Environment {
    pub id: String,
    #[serde(flatten)]
    pub input: EnvInput,
    pub kernel_major: Option<u32>,
    pub created_at: i64,
    pub last_started_at: Option<i64>,
    pub deleted_at: Option<i64>,
}

/// 用户能改的字段。创建和修改共用。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvInput {
    pub name: String,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub proxy_id: Option<String>,
    #[serde(default)]
    pub start_url: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

fn default_color() -> String {
    "#4F7CFF".into()
}

impl EnvInput {
    pub fn named(name: &str) -> Self {
        Self {
            name: name.into(),
            color: default_color(),
            group_id: None,
            note: String::new(),
            proxy_id: None,
            start_url: None,
            tags: vec![],
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() || self.name.chars().count() > 64 {
            return Err(Error::Invalid("环境名称应为 1 到 64 个字".into()));
        }
        let hex = self.color.strip_prefix('#').unwrap_or("");
        if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(Error::Invalid("颜色应写成 #RRGGBB".into()));
        }
        if let Some(url) = &self.start_url
            && !url.starts_with("https://")
            && !url.starts_with("http://")
        {
            return Err(Error::Invalid("启动页只支持 http 和 https 地址".into()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct EnvFilter {
    pub group_id: Option<String>,
    pub tag: Option<String>,
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub sort: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scheme {
    Http,
    Https,
    Socks5,
}

impl Scheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Scheme::Http => "http",
            Scheme::Https => "https",
            Scheme::Socks5 => "socks5",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "http" => Some(Scheme::Http),
            "https" => Some(Scheme::Https),
            "socks5" => Some(Scheme::Socks5),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Proxy {
    pub id: String,
    #[serde(flatten)]
    pub input: ProxyInput,
    /// 连接信息最后一次修改的时间；检测结果变化不算。
    pub updated_at: i64,
    pub last_check_at: Option<i64>,
    pub last_exit_ip: Option<String>,
    pub last_exit_country: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProxyInput {
    pub name: String,
    pub scheme: Scheme,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub username: Option<String>,
    /// 只写不读。`None` 表示不改，空字符串表示清除。
    #[serde(default, skip_serializing)]
    pub password: Option<String>,
}

impl std::fmt::Debug for ProxyInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ProxyInput({}://{}:{})", self.scheme.as_str(), self.host, self.port)
    }
}

impl ProxyInput {
    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return Err(Error::Invalid("代理名称不能为空".into()));
        }
        let bad = |c: char| c.is_whitespace() || c.is_control() || "/@?#".contains(c);
        if self.host.is_empty() || self.host.contains(bad) || self.port == 0 {
            return Err(Error::Invalid("代理地址或端口不正确".into()));
        }
        let too_long = |v: &Option<String>| v.as_ref().is_some_and(|v| v.len() > 255);
        if too_long(&self.username) || too_long(&self.password) {
            return Err(Error::Invalid("代理用户名和密码不能超过 255 字节".into()));
        }
        Ok(())
    }
}
````

写入 `crates/core/src/schema.sql`：

````sql
CREATE TABLE groups (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  sort INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE proxies (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  scheme TEXT NOT NULL CHECK (scheme IN ('http', 'https', 'socks5')),
  host TEXT NOT NULL,
  port INTEGER NOT NULL,
  username TEXT,
  updated_at INTEGER NOT NULL,
  last_check_at INTEGER,
  last_exit_ip TEXT,
  last_exit_country TEXT
);
CREATE TABLE environments (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  color TEXT NOT NULL,
  group_id TEXT REFERENCES groups(id) ON DELETE SET NULL,
  note TEXT NOT NULL DEFAULT '',
  proxy_id TEXT REFERENCES proxies(id) ON DELETE RESTRICT,
  start_url TEXT,
  kernel_major INTEGER,
  created_at INTEGER NOT NULL,
  last_started_at INTEGER,
  deleted_at INTEGER
);
CREATE TABLE tags (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE
);
CREATE TABLE environment_tags (
  environment_id TEXT NOT NULL REFERENCES environments(id) ON DELETE CASCADE,
  tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  PRIMARY KEY (environment_id, tag_id)
);
CREATE TABLE settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
````

写入 `crates/core/src/store.rs`：

````rust
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Row, params};
use uuid::Uuid;

use crate::model::{EnvFilter, EnvInput, Environment, Group, Proxy, ProxyInput, Scheme};
use crate::{Error, Result};

/// 按顺序执行，只能在末尾追加。`user_version` 记录已执行到第几个。
const MIGRATIONS: &[&str] = &[include_str!("schema.sql")];

const ENV_COLUMNS: &str = "id, name, color, group_id, note, proxy_id, start_url, kernel_major, \
                           created_at, last_started_at, deleted_at";
const PROXY_COLUMNS: &str = "id, name, scheme, host, port, username, updated_at, last_check_at, \
                             last_exit_ip, last_exit_country";

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64
}

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let mut conn = Connection::open(path)?;
        conn.pragma_update(None, "foreign_keys", true)?;
        let version: usize = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > MIGRATIONS.len() {
            return Err(Error::Invalid("数据由更新版本的应用创建，请先升级应用".into()));
        }
        if version > 0 && version < MIGRATIONS.len() {
            std::fs::copy(path, path.with_extension(format!("v{version}.bak")))?;
        }
        for (index, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", index + 1)?;
            tx.commit()?;
        }
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---- 环境 ----

    pub fn create_environment(&self, input: &EnvInput) -> Result<Environment> {
        input.validate()?;
        let id = Uuid::new_v4().to_string();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        check_links(&tx, input)?;
        tx.execute(
            "INSERT INTO environments (id, name, color, group_id, note, proxy_id, start_url, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![id, input.name, input.color, input.group_id, input.note, input.proxy_id,
                    input.start_url, now_ms()],
        )?;
        set_tags(&tx, &id, &input.tags)?;
        tx.commit()?;
        drop(conn);
        self.environment(&id)
    }

    pub fn update_environment(&self, id: &str, input: &EnvInput) -> Result<Environment> {
        input.validate()?;
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        check_links(&tx, input)?;
        let changed = tx.execute(
            "UPDATE environments SET name = ?2, color = ?3, group_id = ?4, note = ?5, \
             proxy_id = ?6, start_url = ?7 WHERE id = ?1",
            params![
                id,
                input.name,
                input.color,
                input.group_id,
                input.note,
                input.proxy_id,
                input.start_url
            ],
        )?;
        if changed == 0 {
            return Err(Error::NotFound("环境"));
        }
        set_tags(&tx, id, &input.tags)?;
        tx.commit()?;
        drop(conn);
        self.environment(id)
    }

    pub fn environment(&self, id: &str) -> Result<Environment> {
        let conn = self.conn();
        let sql = format!("SELECT {ENV_COLUMNS} FROM environments WHERE id = ?1");
        let mut env =
            conn.query_row(&sql, [id], env_from_row).optional()?.ok_or(Error::NotFound("环境"))?;
        env.input.tags = tags_of(&conn, id)?;
        Ok(env)
    }

    pub fn environments(&self, filter: &EnvFilter) -> Result<Vec<Environment>> {
        let conn = self.conn();
        let sql = format!(
            "SELECT {ENV_COLUMNS} FROM environments e \
             WHERE (deleted_at IS NOT NULL) = ?1 AND (?2 IS NULL OR group_id = ?2) \
             AND (?3 IS NULL OR EXISTS (SELECT 1 FROM environment_tags et JOIN tags t \
                  ON t.id = et.tag_id WHERE et.environment_id = e.id AND t.name = ?3)) \
             ORDER BY created_at, id"
        );
        let mut envs = conn
            .prepare(&sql)?
            .query_map(params![filter.deleted, filter.group_id, filter.tag], env_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for env in &mut envs {
            env.input.tags = tags_of(&conn, &env.id)?;
        }
        Ok(envs)
    }

    pub fn set_deleted(&self, id: &str, deleted_at: Option<i64>) -> Result<()> {
        let sql = "UPDATE environments SET deleted_at = ?2 WHERE id = ?1";
        found(self.conn().execute(sql, params![id, deleted_at])?, "环境")
    }

    pub fn mark_started(&self, id: &str, kernel_major: u32) -> Result<()> {
        let sql = "UPDATE environments SET last_started_at = ?2, kernel_major = ?3 WHERE id = ?1";
        found(self.conn().execute(sql, params![id, now_ms(), kernel_major])?, "环境")
    }

    /// 只删记录；数据目录由调用方先删。
    pub fn purge_environment(&self, id: &str) -> Result<()> {
        found(self.conn().execute("DELETE FROM environments WHERE id = ?1", [id])?, "环境")
    }

    // ---- 分组 ----

    pub fn create_group(&self, name: &str) -> Result<Group> {
        if name.trim().is_empty() {
            return Err(Error::Invalid("分组名称不能为空".into()));
        }
        let conn = self.conn();
        let sort: i64 =
            conn.query_row("SELECT COALESCE(MAX(sort), 0) + 1 FROM groups", [], |r| r.get(0))?;
        let group = Group { id: Uuid::new_v4().to_string(), name: name.into(), sort };
        conn.execute(
            "INSERT INTO groups (id, name, sort) VALUES (?1, ?2, ?3)",
            params![group.id, group.name, group.sort],
        )?;
        Ok(group)
    }

    pub fn groups(&self) -> Result<Vec<Group>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id, name, sort FROM groups ORDER BY sort, id")?;
        let rows =
            stmt.query_map([], |r| Ok(Group { id: r.get(0)?, name: r.get(1)?, sort: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// 组内的环境变为未分组。
    pub fn delete_group(&self, id: &str) -> Result<()> {
        found(self.conn().execute("DELETE FROM groups WHERE id = ?1", [id])?, "分组")
    }

    // ---- 代理 ----

    pub fn create_proxy(&self, input: &ProxyInput) -> Result<Proxy> {
        input.validate()?;
        let id = Uuid::new_v4().to_string();
        self.conn().execute(
            "INSERT INTO proxies (id, name, scheme, host, port, username, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id,
                input.name,
                input.scheme.as_str(),
                input.host,
                input.port,
                input.username,
                now_ms()
            ],
        )?;
        self.proxy(&id)
    }

    pub fn update_proxy(&self, id: &str, input: &ProxyInput) -> Result<Proxy> {
        input.validate()?;
        let changed = self.conn().execute(
            "UPDATE proxies SET name = ?2, scheme = ?3, host = ?4, port = ?5, username = ?6, \
             updated_at = MAX(updated_at + 1, ?7) WHERE id = ?1",
            params![
                id,
                input.name,
                input.scheme.as_str(),
                input.host,
                input.port,
                input.username,
                now_ms()
            ],
        )?;
        found(changed, "代理")?;
        self.proxy(id)
    }

    pub fn proxy(&self, id: &str) -> Result<Proxy> {
        let sql = format!("SELECT {PROXY_COLUMNS} FROM proxies WHERE id = ?1");
        self.conn().query_row(&sql, [id], proxy_from_row).optional()?.ok_or(Error::NotFound("代理"))
    }

    pub fn proxies(&self) -> Result<Vec<Proxy>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare(&format!("SELECT {PROXY_COLUMNS} FROM proxies ORDER BY name, id"))?;
        let rows = stmt.query_map([], proxy_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn record_check(&self, id: &str, ip: Option<&str>, country: Option<&str>) -> Result<()> {
        let sql = "UPDATE proxies SET last_check_at = ?2, last_exit_ip = ?3, \
                   last_exit_country = ?4 WHERE id = ?1";
        found(self.conn().execute(sql, params![id, now_ms(), ip, country])?, "代理")
    }

    /// 回收站里的环境也算在用，否则恢复后会变成直连。
    pub fn delete_proxy(&self, id: &str) -> Result<()> {
        let conn = self.conn();
        let sql = "SELECT COUNT(*) FROM environments WHERE proxy_id = ?1";
        let used: i64 = conn.query_row(sql, [id], |r| r.get(0))?;
        if used > 0 {
            return Err(Error::Conflict(format!("还有 {used} 个环境在使用这个代理（含回收站）")));
        }
        found(conn.execute("DELETE FROM proxies WHERE id = ?1", [id])?, "代理")
    }

    // ---- 设置 ----

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        let sql = "SELECT value FROM settings WHERE key = ?1";
        Ok(self.conn().query_row(sql, [key], |r| r.get(0)).optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let sql = "INSERT INTO settings (key, value) VALUES (?1, ?2) \
                   ON CONFLICT (key) DO UPDATE SET value = excluded.value";
        self.conn().execute(sql, [key, value])?;
        Ok(())
    }
}

fn found(changed: usize, what: &'static str) -> Result<()> {
    if changed == 0 { Err(Error::NotFound(what)) } else { Ok(()) }
}

fn check_links(conn: &Connection, input: &EnvInput) -> Result<()> {
    if let Some(id) = &input.proxy_id
        && !conn.prepare("SELECT 1 FROM proxies WHERE id = ?1")?.exists([id])?
    {
        return Err(Error::NotFound("代理"));
    }
    if let Some(id) = &input.group_id
        && !conn.prepare("SELECT 1 FROM groups WHERE id = ?1")?.exists([id])?
    {
        return Err(Error::NotFound("分组"));
    }
    Ok(())
}

fn set_tags(conn: &Connection, id: &str, tags: &[String]) -> Result<()> {
    conn.execute("DELETE FROM environment_tags WHERE environment_id = ?1", [id])?;
    for tag in tags.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
        conn.execute("INSERT OR IGNORE INTO tags (name) VALUES (?1)", [tag])?;
        conn.execute(
            "INSERT OR IGNORE INTO environment_tags SELECT ?1, id FROM tags WHERE name = ?2",
            [id, tag],
        )?;
    }
    conn.execute("DELETE FROM tags WHERE id NOT IN (SELECT tag_id FROM environment_tags)", [])?;
    Ok(())
}

fn tags_of(conn: &Connection, id: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT t.name FROM tags t JOIN environment_tags et ON et.tag_id = t.id \
         WHERE et.environment_id = ?1 ORDER BY t.name",
    )?;
    let rows = stmt.query_map([id], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn env_from_row(r: &Row) -> rusqlite::Result<Environment> {
    Ok(Environment {
        id: r.get(0)?,
        input: EnvInput {
            name: r.get(1)?,
            color: r.get(2)?,
            group_id: r.get(3)?,
            note: r.get(4)?,
            proxy_id: r.get(5)?,
            start_url: r.get(6)?,
            tags: vec![],
        },
        kernel_major: r.get(7)?,
        created_at: r.get(8)?,
        last_started_at: r.get(9)?,
        deleted_at: r.get(10)?,
    })
}

fn proxy_from_row(r: &Row) -> rusqlite::Result<Proxy> {
    let scheme: String = r.get(2)?;
    Ok(Proxy {
        id: r.get(0)?,
        input: ProxyInput {
            name: r.get(1)?,
            // 表上的 CHECK 保证只有这三种值。
            scheme: Scheme::parse(&scheme).unwrap_or(Scheme::Http),
            host: r.get(3)?,
            port: r.get(4)?,
            username: r.get(5)?,
            password: None,
        },
        updated_at: r.get(6)?,
        last_check_at: r.get(7)?,
        last_exit_ip: r.get(8)?,
        last_exit_country: r.get(9)?,
    })
}
````

写入 `crates/core/src/secrets.rs`：

````rust
use std::collections::HashMap;
use std::sync::Mutex;

use crate::{Error, Result};

pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<String>>;
    fn set(&self, key: &str, value: &str) -> Result<()>;
    /// 本来就没有也算成功。
    fn delete(&self, key: &str) -> Result<()>;
}

pub fn proxy_key(id: &str) -> String {
    format!("proxy:{id}")
}

/// 系统钥匙串。`service` 区分正式版和开发版。
pub struct KeyringStore {
    service: String,
}

impl KeyringStore {
    pub fn new(service: &str) -> Self {
        Self { service: service.into() }
    }

    fn entry(&self, key: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(&self.service, key).map_err(|e| Error::Secret(e.to_string()))
    }
}

impl SecretStore for KeyringStore {
    fn get(&self, key: &str) -> Result<Option<String>> {
        match self.entry(key)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(Error::Secret(e.to_string())),
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.entry(key)?.set_password(value).map_err(|e| Error::Secret(e.to_string()))
    }

    fn delete(&self, key: &str) -> Result<()> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(Error::Secret(e.to_string())),
        }
    }
}

/// 测试用，不落盘。
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, String>>);

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<()> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}
````

写入 `crates/core/src/lib.rs`：

````rust
mod error;
pub mod model;
pub mod secrets;
pub mod store;

pub use error::{Error, ProxyError, Result};
````

- [ ] **Step 5: 运行，确认通过**

Run: `cargo test -p bottreas-core`
Expected: `tests/store.rs` 8 个测试通过

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: 没有输出差异，没有警告

- [ ] **Step 6: 提交**

```bash
git add Cargo.toml Cargo.lock .gitignore rustfmt.toml crates/core
git commit -m "feat(core): store environments, proxies and settings"
```

### Task 2: 代理转发与出口检测

**Files:**
- Create: `crates/core/src/{upstream,forwarder,check}.rs`
- Modify: `crates/core/src/lib.rs`
- Test: `crates/core/tests/forwarder.rs`、`crates/core/tests/support/mod.rs`

**Interfaces:**
- Consumes: `ProxyError`、`Scheme`（Task 1）
- Produces:
  - `Upstream { scheme, host, port, username, password, tls }`，`default_tls() -> Arc<ClientConfig>`
  - `Forwarder::start(Upstream) -> Result<Forwarder>`（async），`port() -> u16`，`last_error() -> Option<ProxyError>`；丢弃即关闭
  - `check(&Forwarder, url: &str) -> Result<CheckResult>`（async），`CheckResult { ip, country, latency_ms }`
  - 测试工具 `support::web()`、`support::proxy(Scheme, SocketAddr) -> FakeProxy`，Task 4 会用到

- [ ] **Step 1: 写测试用的模拟代理和失败的测试**

“不直连”的测试让目标指向一个真实可达的本机地址：如果转发器有直连分支，代理关掉后它仍会成功，测试就会失败。

写入 `crates/core/tests/support/mod.rs`：

````rust
//! 本地模拟的上游代理。要求账号 `user`、密码 `pass`，所有目标都转到同一个网页服务。
#![allow(dead_code)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use bottreas_core::model::Scheme;
use bottreas_core::upstream::{Stream, Upstream, default_tls, tls_with_roots};
use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::pki_types::PrivateKeyDer;
use tokio_rustls::rustls::{RootCertStore, ServerConfig, crypto::aws_lc_rs};

/// 回答任何 HTTP 请求的网页服务，返回出口检测用的 JSON。
pub async fn web() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buffer = [0u8; 4096];
                let _ = stream.read(&mut buffer).await;
                let body = r#"{"ip":"203.0.113.9","country":"HK"}"#;
                let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close";
                let response = format!("{head}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    addr
}

pub struct FakeProxy {
    pub upstream: Upstream,
    /// 代理收到的目标地址，按收到的原样记录。
    pub seen: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

impl FakeProxy {
    /// 关闭监听并断开所有连接。
    pub async fn kill(self) {
        self.task.abort();
        let _ = self.task.await;
    }

    pub fn with_password(&self, password: &str) -> Upstream {
        Upstream { password: Some(password.into()), ..self.upstream.clone() }
    }
}

pub async fn proxy(scheme: Scheme, web: SocketAddr) -> FakeProxy {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(vec![]));
    let (tls, acceptor) = match scheme {
        Scheme::Https => {
            let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
            let mut roots = RootCertStore::empty();
            roots.add(cert.cert.der().clone()).unwrap();
            let key = PrivateKeyDer::Pkcs8(cert.key_pair.serialize_der().into());
            let config =
                ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
                    .with_safe_default_protocol_versions()
                    .unwrap()
                    .with_no_client_auth()
                    .with_single_cert(vec![cert.cert.der().clone()], key)
                    .unwrap();
            (tls_with_roots(roots), Some(TlsAcceptor::from(Arc::new(config))))
        }
        _ => (default_tls(), None),
    };
    let log = seen.clone();
    let task = tokio::spawn(async move {
        let mut connections = JoinSet::new();
        while let Ok((tcp, _)) = listener.accept().await {
            let (log, acceptor) = (log.clone(), acceptor.clone());
            connections.spawn(async move {
                let stream: Box<dyn Stream> = match acceptor {
                    Some(acceptor) => Box::new(acceptor.accept(tcp).await?),
                    None => Box::new(tcp),
                };
                match scheme {
                    Scheme::Socks5 => socks5(stream, web, log).await,
                    _ => http(stream, web, log).await,
                }
            });
        }
    });
    let upstream = Upstream {
        scheme,
        host: "localhost".into(),
        port,
        username: Some("user".into()),
        password: Some("pass".into()),
        tls,
    };
    FakeProxy { upstream, seen, task }
}

async fn http(
    mut stream: Box<dyn Stream>,
    web: SocketAddr,
    log: Arc<Mutex<Vec<String>>>,
) -> std::io::Result<()> {
    let mut head = vec![];
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await?);
    }
    let head = String::from_utf8_lossy(&head).to_string();
    // "user:pass" 的 base64
    if !head.contains("Proxy-Authorization: Basic dXNlcjpwYXNz\r\n") {
        return stream.write_all(b"HTTP/1.1 407 Auth\r\nContent-Length: 0\r\n\r\n").await;
    }
    log.lock().unwrap().push(head.split(' ').nth(1).unwrap().to_string());
    stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await?;
    let mut remote = TcpStream::connect(web).await?;
    copy_bidirectional(&mut stream, &mut remote).await.map(|_| ())
}

async fn socks5(
    mut stream: Box<dyn Stream>,
    web: SocketAddr,
    log: Arc<Mutex<Vec<String>>>,
) -> std::io::Result<()> {
    let mut hello = [0u8; 4];
    stream.read_exact(&mut hello).await?;
    stream.write_all(&[5, 2]).await?;
    let mut auth = [0u8; 11];
    stream.read_exact(&mut auth).await?;
    if &auth != b"\x01\x04user\x04pass" {
        return stream.write_all(&[1, 1]).await;
    }
    stream.write_all(&[1, 0]).await?;
    let mut head = [0u8; 4];
    stream.read_exact(&mut head).await?;
    let host = match head[3] {
        3 => {
            let mut name = vec![0u8; stream.read_u8().await? as usize];
            stream.read_exact(&mut name).await?;
            String::from_utf8_lossy(&name).to_string()
        }
        _ => {
            let mut ip = [0u8; 4];
            stream.read_exact(&mut ip).await?;
            std::net::Ipv4Addr::from(ip).to_string()
        }
    };
    let port = stream.read_u16().await?;
    log.lock().unwrap().push(format!("{host}:{port}"));
    stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
    let mut remote = TcpStream::connect(web).await?;
    copy_bidirectional(&mut stream, &mut remote).await.map(|_| ())
}
````

写入 `crates/core/tests/forwarder.rs`：

````rust
mod support;

use std::time::Duration;

use bottreas_core::ProxyError;
use bottreas_core::check::check;
use bottreas_core::forwarder::Forwarder;
use bottreas_core::model::Scheme;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const SCHEMES: [Scheme; 3] = [Scheme::Http, Scheme::Https, Scheme::Socks5];

#[tokio::test]
async fn every_scheme_authenticates_and_passes_the_domain_through() {
    let web = support::web().await;
    for scheme in SCHEMES {
        let proxy = support::proxy(scheme, web).await;
        let forwarder = Forwarder::start(proxy.upstream.clone()).await.unwrap();
        let result = check(&forwarder, "http://exit-check.invalid/").await.unwrap();
        assert_eq!(result.ip, "203.0.113.9", "{scheme:?}");
        assert_eq!(result.country.as_deref(), Some("HK"));
        // 这个域名在本机解析不了，代理收到原样的域名才可能成功。
        assert_eq!(*proxy.seen.lock().unwrap(), ["exit-check.invalid:80"]);
        assert_eq!(forwarder.last_error(), None);
    }
}

#[tokio::test]
async fn wrong_password_is_reported_as_auth() {
    let web = support::web().await;
    for scheme in SCHEMES {
        let proxy = support::proxy(scheme, web).await;
        let forwarder = Forwarder::start(proxy.with_password("nope")).await.unwrap();
        let error = check(&forwarder, "http://exit-check.invalid/").await.unwrap_err();
        assert_eq!(error.code(), "proxy_auth", "{scheme:?}");
        assert!(proxy.seen.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn never_connects_directly_when_the_proxy_dies() {
    let web = support::web().await;
    for scheme in SCHEMES {
        let proxy = support::proxy(scheme, web).await;
        let forwarder = Forwarder::start(proxy.upstream.clone()).await.unwrap();
        // 目标用网页服务的真实地址：如果有直连，这里就会成功。
        let url = format!("http://{web}/");
        check(&forwarder, &url).await.unwrap();
        proxy.kill().await;
        let error = check(&forwarder, &url).await.unwrap_err();
        assert_eq!(error.code(), "proxy_connect", "{scheme:?}");
        assert!(matches!(forwarder.last_error(), Some(ProxyError::Connect(_))));
    }
}

#[tokio::test]
async fn dropping_closes_the_port_and_open_connections() {
    let web = support::web().await;
    let proxy = support::proxy(Scheme::Http, web).await;
    let forwarder = Forwarder::start(proxy.upstream.clone()).await.unwrap();
    let port = forwarder.port();
    let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    client.write_all(&[5, 1, 0]).await.unwrap();
    let mut reply = [0u8; 2];
    client.read_exact(&mut reply).await.unwrap();
    drop(forwarder);
    let closed = tokio::time::timeout(Duration::from_secs(2), client.read_u8()).await.unwrap();
    assert!(closed.is_err());
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
}

#[tokio::test]
async fn a_web_page_cannot_use_the_port() {
    let web = support::web().await;
    let proxy = support::proxy(Scheme::Http, web).await;
    let forwarder = Forwarder::start(proxy.upstream.clone()).await.unwrap();
    let mut client = TcpStream::connect(("127.0.0.1", forwarder.port())).await.unwrap();
    client.write_all(b"GET http://example.com/ HTTP/1.1\r\n\r\n").await.unwrap();
    let mut answer = vec![];
    let _ = client.read_to_end(&mut answer).await;
    assert!(answer.is_empty());
    assert!(proxy.seen.lock().unwrap().is_empty());
}
````

- [ ] **Step 2: 运行，确认失败**

Run: `cargo test -p bottreas-core --test forwarder`
Expected: 编译失败，提示找不到 `forwarder`、`upstream`、`check`

- [ ] **Step 3: 写实现**

写入 `crates/core/src/upstream.rs`：

````rust
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore, crypto::aws_lc_rs};

use crate::ProxyError;
use crate::model::Scheme;

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_HEAD: usize = 16 * 1024;

pub trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

#[derive(Clone)]
pub struct Upstream {
    pub scheme: Scheme,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub tls: Arc<ClientConfig>,
}

/// 默认的 TLS 配置：只信任公共根证书。
pub fn default_tls() -> Arc<ClientConfig> {
    let roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    tls_with_roots(roots)
}

pub fn tls_with_roots(roots: RootCertStore) -> Arc<ClientConfig> {
    let config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .expect("aws-lc-rs 支持默认的 TLS 版本")
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(config)
}

impl Upstream {
    fn credentials(&self) -> Option<(&str, &str)> {
        let user = self.username.as_deref().filter(|u| !u.is_empty())?;
        Some((user, self.password.as_deref().unwrap_or("")))
    }

    /// 经代理连到目标。目标是域名时原样交给代理，本机不解析。
    pub async fn connect(&self, host: &str, port: u16) -> Result<Box<dyn Stream>, ProxyError> {
        timeout(CONNECT_TIMEOUT, self.connect_inner(host, port))
            .await
            .map_err(|_| ProxyError::Timeout)?
    }

    async fn connect_inner(&self, host: &str, port: u16) -> Result<Box<dyn Stream>, ProxyError> {
        let tcp = TcpStream::connect((self.host.as_str(), self.port)).await.map_err(io)?;
        tcp.set_nodelay(true).ok();
        match self.scheme {
            Scheme::Http => self.http_connect(Box::new(tcp), host, port).await,
            Scheme::Socks5 => self.socks5_connect(Box::new(tcp), host, port).await,
            Scheme::Https => {
                let name = ServerName::try_from(self.host.clone())
                    .map_err(|e| ProxyError::Connect(e.to_string()))?;
                let tls =
                    TlsConnector::from(self.tls.clone()).connect(name, tcp).await.map_err(io)?;
                self.http_connect(Box::new(tls), host, port).await
            }
        }
    }

    async fn http_connect(
        &self,
        mut stream: Box<dyn Stream>,
        host: &str,
        port: u16,
    ) -> Result<Box<dyn Stream>, ProxyError> {
        let target =
            if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
        let mut request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
        if let Some((user, password)) = self.credentials() {
            let token = STANDARD.encode(format!("{user}:{password}"));
            request.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
        }
        request.push_str("\r\n");
        stream.write_all(request.as_bytes()).await.map_err(io)?;
        stream.flush().await.map_err(io)?;

        // 逐字节读到空行为止，避免吞掉隧道里的第一段数据。
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            if head.len() >= MAX_HEAD {
                return Err(ProxyError::Connect("代理的响应过长".into()));
            }
            head.push(stream.read_u8().await.map_err(io)?);
        }
        let line = String::from_utf8_lossy(&head).lines().next().unwrap_or("").to_string();
        match line.split(' ').nth(1) {
            Some("200") => Ok(stream),
            Some("407") => Err(ProxyError::Auth),
            Some(status) => Err(ProxyError::Refused(format!("HTTP {status}"))),
            None => Err(ProxyError::Connect("对方不是 HTTP 代理".into())),
        }
    }

    async fn socks5_connect(
        &self,
        mut stream: Box<dyn Stream>,
        host: &str,
        port: u16,
    ) -> Result<Box<dyn Stream>, ProxyError> {
        let credentials = self.credentials();
        let hello: &[u8] = if credentials.is_some() { &[5, 2, 0, 2] } else { &[5, 1, 0] };
        stream.write_all(hello).await.map_err(io)?;
        let mut reply = [0u8; 2];
        stream.read_exact(&mut reply).await.map_err(io)?;
        match (reply, credentials) {
            ([5, 0], _) => {}
            ([5, 2], Some((user, password))) => {
                let mut auth = vec![1, user.len() as u8];
                auth.extend(user.as_bytes());
                auth.push(password.len() as u8);
                auth.extend(password.as_bytes());
                stream.write_all(&auth).await.map_err(io)?;
                stream.read_exact(&mut reply).await.map_err(io)?;
                if reply[1] != 0 {
                    return Err(ProxyError::Auth);
                }
            }
            ([5, _], _) => return Err(ProxyError::Auth),
            _ => return Err(ProxyError::Connect("对方不是 SOCKS5 代理".into())),
        }

        let mut request = vec![5, 1, 0];
        match host.parse::<IpAddr>() {
            Ok(IpAddr::V4(ip)) => {
                request.push(1);
                request.extend(ip.octets());
            }
            Ok(IpAddr::V6(ip)) => {
                request.push(4);
                request.extend(ip.octets());
            }
            Err(_) => {
                let len =
                    u8::try_from(host.len()).map_err(|_| ProxyError::Refused("域名过长".into()))?;
                request.extend([3, len]);
                request.extend(host.as_bytes());
            }
        }
        request.extend(port.to_be_bytes());
        stream.write_all(&request).await.map_err(io)?;

        let mut head = [0u8; 4];
        stream.read_exact(&mut head).await.map_err(io)?;
        if head[1] != 0 {
            return Err(ProxyError::Refused(format!("SOCKS5 错误 {}", head[1])));
        }
        let address_len = match head[3] {
            1 => 4,
            4 => 16,
            3 => stream.read_u8().await.map_err(io)? as usize,
            _ => return Err(ProxyError::Connect("代理的响应格式不正确".into())),
        };
        let mut rest = vec![0u8; address_len + 2];
        stream.read_exact(&mut rest).await.map_err(io)?;
        Ok(stream)
    }
}

fn io(error: std::io::Error) -> ProxyError {
    ProxyError::Connect(error.to_string())
}
````

写入 `crates/core/src/forwarder.rs`：

````rust
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};

use crate::upstream::Upstream;
use crate::{ProxyError, Result};

type LastError = Arc<Mutex<Option<ProxyError>>>;

/// 一个环境专用的本机 SOCKS5 端口，所有连接都交给上游代理。
/// 这里没有直连分支：上游连不上，连接就失败。
/// 丢弃它会关闭端口和所有连接。
pub struct Forwarder {
    port: u16,
    last_error: LastError,
    task: JoinHandle<()>,
}

impl Forwarder {
    pub async fn start(upstream: Upstream) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let last_error = LastError::default();
        let task = tokio::spawn(accept(listener, Arc::new(upstream), last_error.clone()));
        Ok(Self { port, last_error, task })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// 代理自身的故障；某个网站连不上不算。恢复后自动清除。
    pub fn last_error(&self) -> Option<ProxyError> {
        self.last_error.lock().unwrap().clone()
    }
}

impl Drop for Forwarder {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn accept(listener: TcpListener, upstream: Arc<Upstream>, last_error: LastError) {
    // JoinSet 随这个任务一起丢弃，已建立的连接也会断开。
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((client, _)) => {
                    connections.spawn(serve(client, upstream.clone(), last_error.clone()));
                }
                // 例如文件描述符用完：稍等再试，不空转。
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
            },
            Some(_) = connections.join_next() => {}
        }
    }
}

async fn serve(
    mut client: TcpStream,
    upstream: Arc<Upstream>,
    last_error: LastError,
) -> std::io::Result<()> {
    let Some((host, port)) = read_request(&mut client).await? else { return Ok(()) };
    let connected = upstream.connect(&host, port).await;
    *last_error.lock().unwrap() = match &connected {
        Ok(_) | Err(ProxyError::Refused(_)) => None,
        Err(e) => Some(e.clone()),
    };
    match connected {
        Ok(mut remote) => {
            client.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
            copy_bidirectional(&mut client, &mut remote).await?;
        }
        Err(_) => client.write_all(&[5, 1, 0, 1, 0, 0, 0, 0, 0, 0]).await?,
    }
    Ok(())
}

/// 读 SOCKS5 握手和请求。不认识的内容返回 `None`，连接随之关闭。
async fn read_request(client: &mut TcpStream) -> std::io::Result<Option<(String, u16)>> {
    if client.read_u8().await? != 5 {
        return Ok(None);
    }
    let mut methods = vec![0u8; client.read_u8().await? as usize];
    client.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        client.write_all(&[5, 0xff]).await?;
        return Ok(None);
    }
    client.write_all(&[5, 0]).await?;

    let mut head = [0u8; 4];
    client.read_exact(&mut head).await?;
    if head[..2] != [5, 1] {
        client.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        return Ok(None);
    }
    let host = match head[3] {
        1 => {
            let mut ip = [0u8; 4];
            client.read_exact(&mut ip).await?;
            Ipv4Addr::from(ip).to_string()
        }
        4 => {
            let mut ip = [0u8; 16];
            client.read_exact(&mut ip).await?;
            Ipv6Addr::from(ip).to_string()
        }
        3 => {
            let mut name = vec![0u8; client.read_u8().await? as usize];
            client.read_exact(&mut name).await?;
            // 域名会拼进 HTTP CONNECT 的请求头，不能带空白和控制字符。
            match String::from_utf8(name) {
                Ok(name) if !name.is_empty() && name.bytes().all(|b| b.is_ascii_graphic()) => name,
                _ => return Ok(None),
            }
        }
        _ => return Ok(None),
    };
    Ok(Some((host, client.read_u16().await?)))
}
````

写入 `crates/core/src/check.rs`：

````rust
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::forwarder::Forwarder;
use crate::{Error, ProxyError, Result};

/// 返回 `{"ip": "...", "country": "..."}` 的服务。可在设置 `check_url` 里改。
pub const DEFAULT_CHECK_URL: &str = "https://ipinfo.io/json";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckResult {
    pub ip: String,
    pub country: Option<String>,
    pub latency_ms: u64,
}

#[derive(Deserialize)]
struct Answer {
    ip: String,
    country: Option<String>,
}

/// 走环境实际会用的那个转发端口去查出口 IP。
pub async fn check(forwarder: &Forwarder, url: &str) -> Result<CheckResult> {
    let proxy = reqwest::Proxy::all(format!("socks5h://127.0.0.1:{}", forwarder.port()))
        .map_err(|e| Error::Invalid(e.to_string()))?;
    let client = reqwest::Client::builder()
        .proxy(proxy)
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| Error::Invalid(e.to_string()))?;
    let started = Instant::now();
    let failed = |e: reqwest::Error| match forwarder.last_error() {
        Some(error) => error,
        None if e.is_timeout() => ProxyError::Timeout,
        None => ProxyError::Refused("检测服务没有返回可用的结果".into()),
    };
    let response =
        client.get(url).send().await.and_then(|r| r.error_for_status()).map_err(failed)?;
    let answer: Answer = response.json().await.map_err(failed)?;
    let latency_ms = started.elapsed().as_millis() as u64;
    Ok(CheckResult { ip: answer.ip, country: answer.country, latency_ms })
}
````

写入 `crates/core/src/lib.rs`：

````rust
pub mod check;
mod error;
pub mod forwarder;
pub mod model;
pub mod secrets;
pub mod store;
pub mod upstream;

pub use error::{Error, ProxyError, Result};
````

- [ ] **Step 4: 运行，确认通过**

Run: `cargo test -p bottreas-core`
Expected: `forwarder` 5 个、`store` 8 个测试通过

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: 没有输出差异，没有警告

- [ ] **Step 5: 提交**

```bash
git add Cargo.lock crates/core
git commit -m "feat(core): forward each environment through its own proxy"
```

### Task 3: CDP 管道与外部客户端隔离

**Files:**
- Create: `crates/core/src/cdp.rs`（测试在同一文件内）
- Modify: `crates/core/src/lib.rs`

**Interfaces:**
- Consumes: `Error`（Task 1）
- Produces:
  - `Cdp::new(reader, writer) -> Cdp`，需在 tokio 运行时内调用；丢弃即关闭管道
  - `Cdp::call(&self, method: &str, params: Value) -> Result<Value>`（async）
  - `Cdp::attach(&self) -> Result<mpsc::UnboundedReceiver<String>>`（async），已有客户端时返回 `conflict`
  - `Cdp::forward(&self, text: &str)`，`Cdp::release(&self)`（async）

- [ ] **Step 1: 写失败的测试**

先只放测试模块。

写入 `crates/core/src/cdp.rs`：

````rust
#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{DuplexStream, ReadHalf, WriteHalf, split};

    struct Browser {
        reader: BufReader<ReadHalf<DuplexStream>>,
        writer: WriteHalf<DuplexStream>,
    }

    impl Browser {
        async fn next(&mut self) -> Value {
            let mut buffer = vec![];
            self.reader.read_until(0, &mut buffer).await.unwrap();
            buffer.pop();
            serde_json::from_slice(&buffer).unwrap()
        }

        async fn send(&mut self, message: Value) {
            self.writer.write_all(format!("{message}\0").as_bytes()).await.unwrap();
        }

        async fn answer(&mut self, method: &str, result: Value) {
            let request = self.next().await;
            assert_eq!(request["method"], method);
            self.send(json!({"id": request["id"], "result": result})).await;
        }
    }

    fn connect() -> (Cdp, Browser) {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (reader, writer) = split(ours);
        let (their_reader, their_writer) = split(theirs);
        let browser = Browser { reader: BufReader::new(their_reader), writer: their_writer };
        (Cdp::new(reader, writer), browser)
    }

    async fn attached() -> (Cdp, Browser, mpsc::UnboundedReceiver<String>) {
        let (cdp, mut browser) = connect();
        let (receiver, ()) = tokio::join!(
            cdp.attach(),
            browser.answer("Target.attachToBrowserTarget", json!({"sessionId": "ROOT"}))
        );
        (cdp, browser, receiver.unwrap())
    }

    async fn recv(receiver: &mut mpsc::UnboundedReceiver<String>) -> Value {
        serde_json::from_str(&receiver.recv().await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn relay_rewrites_ids_and_hides_its_session() {
        let (cdp, mut browser, mut client) = attached().await;
        cdp.forward(r#"{"method":"没有编号，应忽略"}"#);
        cdp.forward(r#"{"id":1,"method":"Browser.getVersion"}"#);
        let request = browser.next().await;
        assert_eq!(request["sessionId"], "ROOT");
        assert_ne!(request["id"], 1);
        browser.send(json!({"id": request["id"], "result": {}, "sessionId": "ROOT"})).await;
        assert_eq!(recv(&mut client).await, json!({"id": 1, "result": {}}));
    }

    #[tokio::test]
    async fn relay_only_sees_events_of_its_own_sessions() {
        let (_cdp, mut browser, mut client) = attached().await;
        browser.send(json!({"method": "Page.other", "sessionId": "STRANGER"})).await;
        browser.send(json!({"method": "Target.targetCreated", "params": {}})).await;
        let attach = json!({"method": "Target.attachedToTarget", "sessionId": "ROOT",
                            "params": {"sessionId": "PAGE"}});
        browser.send(attach).await;
        browser.send(json!({"method": "Page.loaded", "sessionId": "PAGE"})).await;
        assert_eq!(recv(&mut client).await["method"], "Target.attachedToTarget");
        let event = json!({"method": "Page.loaded", "sessionId": "PAGE"});
        assert_eq!(recv(&mut client).await, event);
    }

    #[tokio::test]
    async fn one_client_at_a_time_and_release_frees_the_slot() {
        let (cdp, mut browser, _client) = attached().await;
        assert_eq!(cdp.attach().await.unwrap_err().code(), "conflict");
        tokio::join!(cdp.release(), browser.answer("Target.detachFromTarget", json!({})));
        let (again, ()) = tokio::join!(
            cdp.attach(),
            browser.answer("Target.attachToBrowserTarget", json!({"sessionId": "ROOT2"}))
        );
        again.unwrap();
    }

    #[tokio::test]
    async fn closing_the_pipe_fails_calls_and_ends_the_client() {
        let (cdp, browser, mut client) = attached().await;
        drop(browser);
        assert!(client.recv().await.is_none());
        assert_eq!(cdp.call("Browser.getVersion", json!({})).await.unwrap_err().code(), "browser");
    }
}
````

写入 `crates/core/src/lib.rs`：

````rust
pub mod cdp;
pub mod check;
mod error;
pub mod forwarder;
pub mod model;
pub mod secrets;
pub mod store;
pub mod upstream;

pub use error::{Error, ProxyError, Result};
````

- [ ] **Step 2: 运行，确认失败**

Run: `cargo test -p bottreas-core --lib`
Expected: 编译失败，提示找不到 `json!`、`Cdp` 等

- [ ] **Step 3: 写实现**

回复和事件必须在同一个读取循环里直接转给客户端，不能经过另一个任务，否则两者的先后顺序会乱。

外部客户端使用 `Target.attachToBrowserTarget` 建立的专用会话。释放它时，Chromium 会一并撤销该客户端设置的请求拦截和断点。

写入 `crates/core/src/cdp.rs`：

````rust
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

use crate::{Error, Result};

const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// 一条 Chromium 调试管道。消息是以 `\0` 结尾的 JSON。
/// 主控自己的调用和一个外部客户端共用它，靠换编号区分。
/// 丢弃它会关闭管道，Chromium 随之退出。
pub struct Cdp {
    out: mpsc::UnboundedSender<String>,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    next_id: u64,
    closed: bool,
    pending: HashMap<u64, Pending>,
    relay: RelaySlot,
}

enum Pending {
    Call(oneshot::Sender<Value>),
    /// 外部客户端的请求：原编号和原会话。
    Relay {
        id: Value,
        session: Option<String>,
    },
}

#[derive(Default)]
enum RelaySlot {
    #[default]
    Free,
    /// 正在建立或释放。
    Busy,
    Active(Client),
}

struct Client {
    /// 中继专用的浏览器会话，客户端看不到它。
    root: String,
    /// 由它派生的会话（页面、iframe、worker）。
    sessions: HashSet<String>,
    out: mpsc::UnboundedSender<String>,
}

impl Cdp {
    pub fn new(
        reader: impl AsyncRead + Send + Unpin + 'static,
        mut writer: impl AsyncWrite + Send + Unpin + 'static,
    ) -> Self {
        let state = Arc::new(Mutex::new(State::default()));
        let (out, mut queue) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(mut message) = queue.recv().await {
                message.push('\0');
                if writer.write_all(message.as_bytes()).await.is_err() {
                    break;
                }
            }
        });
        let shared = state.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(reader);
            let mut buffer = vec![];
            while let Ok(1..) = reader.read_until(0, &mut buffer).await {
                buffer.pop_if(|b| *b == 0);
                if let Ok(message) = serde_json::from_slice(&buffer) {
                    lock(&shared).receive(message);
                }
                buffer.clear();
            }
            // 丢弃等待者和客户端的发送端，让它们立刻知道连接已断。
            *lock(&shared) = State { closed: true, ..Default::default() };
        });
        Self { out, state }
    }

    /// 在浏览器级别调用一个方法，返回 `result`。
    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let (sender, receiver) = oneshot::channel();
        let id = {
            let mut state = lock(&self.state);
            let id = state.register(Pending::Call(sender))?;
            let _ =
                self.out.send(json!({"id": id, "method": method, "params": params}).to_string());
            id
        };
        let answer = match timeout(CALL_TIMEOUT, receiver).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => return Err(Error::Browser("浏览器已断开".into())),
            Err(_) => {
                lock(&self.state).pending.remove(&id);
                return Err(Error::Browser(format!("浏览器没有响应 {method}")));
            }
        };
        match answer.get("error") {
            Some(error) => Err(Error::Browser(format!("{method} 失败：{error}"))),
            None => Ok(answer["result"].clone()),
        }
    }

    /// 接入一个外部客户端。发给它的消息从返回的接收端取。
    /// 同一时间只能有一个。用完必须调 `release`。
    pub async fn attach(&self) -> Result<mpsc::UnboundedReceiver<String>> {
        {
            let mut state = lock(&self.state);
            if !matches!(state.relay, RelaySlot::Free) {
                return Err(Error::Conflict("这个环境已有一个调试客户端".into()));
            }
            state.relay = RelaySlot::Busy;
        }
        let attached = self.call("Target.attachToBrowserTarget", json!({})).await;
        let mut state = lock(&self.state);
        match attached.map(|r| r["sessionId"].as_str().map(String::from)) {
            Ok(Some(root)) if !state.closed => {
                let (out, receiver) = mpsc::unbounded_channel();
                state.relay = RelaySlot::Active(Client { root, sessions: HashSet::new(), out });
                Ok(receiver)
            }
            Err(error) => {
                state.relay = RelaySlot::Free;
                Err(error)
            }
            _ => {
                state.relay = RelaySlot::Free;
                Err(Error::Browser("浏览器没有建立调试会话".into()))
            }
        }
    }

    /// 转发外部客户端发来的一条消息。格式不对的直接忽略。
    pub fn forward(&self, text: &str) {
        let Ok(Value::Object(mut message)) = serde_json::from_str::<Value>(text) else { return };
        // 没有编号就无法对应回复。用 get 取，直接索引会 panic，中继随之卡住。
        let Some(original_id) = message.get("id").cloned() else { return };
        let mut state = lock(&self.state);
        let RelaySlot::Active(client) = &state.relay else { return };
        let session = match message.get("sessionId") {
            Some(Value::String(session)) => Some(session.clone()),
            _ => None,
        };
        let target = session.clone().unwrap_or_else(|| client.root.clone());
        let pending = Pending::Relay { id: original_id, session };
        let Ok(id) = state.register(pending) else { return };
        message.insert("id".into(), id.into());
        message.insert("sessionId".into(), target.into());
        let _ = self.out.send(Value::Object(message).to_string());
    }

    /// 释放客户端的会话。它设置的请求拦截、断点等随之失效。
    pub async fn release(&self) {
        let root = {
            let mut state = lock(&self.state);
            let RelaySlot::Active(client) = std::mem::replace(&mut state.relay, RelaySlot::Busy)
            else {
                return;
            };
            state.pending.retain(|_, p| matches!(p, Pending::Call(_)));
            client.root
        };
        let _ = self.call("Target.detachFromTarget", json!({"sessionId": root})).await;
        lock(&self.state).relay = RelaySlot::Free;
    }
}

impl State {
    fn register(&mut self, pending: Pending) -> Result<u64> {
        if self.closed {
            return Err(Error::Browser("浏览器已断开".into()));
        }
        self.next_id += 1;
        self.pending.insert(self.next_id, pending);
        Ok(self.next_id)
    }

    fn receive(&mut self, mut message: Value) {
        if let Some(id) = message["id"].as_u64() {
            match self.pending.remove(&id) {
                Some(Pending::Call(sender)) => {
                    let _ = sender.send(message);
                }
                Some(Pending::Relay { id, session }) => {
                    let RelaySlot::Active(client) = &self.relay else { return };
                    message["id"] = id;
                    client.deliver(message, session);
                }
                None => {}
            }
            return;
        }
        let RelaySlot::Active(client) = &mut self.relay else { return };
        let Some(session) = message["sessionId"].as_str().map(String::from) else { return };
        let is_root = session == client.root;
        if !is_root && !client.sessions.contains(&session) {
            return;
        }
        if let Some(child) = message["params"]["sessionId"].as_str() {
            match message["method"].as_str() {
                Some("Target.attachedToTarget") => {
                    client.sessions.insert(child.to_string());
                }
                Some("Target.detachedFromTarget") => {
                    client.sessions.remove(child);
                }
                _ => {}
            }
        }
        client.deliver(message, (!is_root).then_some(session));
    }
}

impl Client {
    fn deliver(&self, mut message: Value, session: Option<String>) {
        let Some(object) = message.as_object_mut() else { return };
        match session {
            Some(session) => object.insert("sessionId".into(), session.into()),
            None => object.remove("sessionId"),
        };
        let _ = self.out.send(message.to_string());
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{DuplexStream, ReadHalf, WriteHalf, split};

    struct Browser {
        reader: BufReader<ReadHalf<DuplexStream>>,
        writer: WriteHalf<DuplexStream>,
    }

    impl Browser {
        async fn next(&mut self) -> Value {
            let mut buffer = vec![];
            self.reader.read_until(0, &mut buffer).await.unwrap();
            buffer.pop();
            serde_json::from_slice(&buffer).unwrap()
        }

        async fn send(&mut self, message: Value) {
            self.writer.write_all(format!("{message}\0").as_bytes()).await.unwrap();
        }

        async fn answer(&mut self, method: &str, result: Value) {
            let request = self.next().await;
            assert_eq!(request["method"], method);
            self.send(json!({"id": request["id"], "result": result})).await;
        }
    }

    fn connect() -> (Cdp, Browser) {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (reader, writer) = split(ours);
        let (their_reader, their_writer) = split(theirs);
        let browser = Browser { reader: BufReader::new(their_reader), writer: their_writer };
        (Cdp::new(reader, writer), browser)
    }

    async fn attached() -> (Cdp, Browser, mpsc::UnboundedReceiver<String>) {
        let (cdp, mut browser) = connect();
        let (receiver, ()) = tokio::join!(
            cdp.attach(),
            browser.answer("Target.attachToBrowserTarget", json!({"sessionId": "ROOT"}))
        );
        (cdp, browser, receiver.unwrap())
    }

    async fn recv(receiver: &mut mpsc::UnboundedReceiver<String>) -> Value {
        serde_json::from_str(&receiver.recv().await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn relay_rewrites_ids_and_hides_its_session() {
        let (cdp, mut browser, mut client) = attached().await;
        cdp.forward(r#"{"method":"没有编号，应忽略"}"#);
        cdp.forward(r#"{"id":1,"method":"Browser.getVersion"}"#);
        let request = browser.next().await;
        assert_eq!(request["sessionId"], "ROOT");
        assert_ne!(request["id"], 1);
        browser.send(json!({"id": request["id"], "result": {}, "sessionId": "ROOT"})).await;
        assert_eq!(recv(&mut client).await, json!({"id": 1, "result": {}}));
    }

    #[tokio::test]
    async fn relay_only_sees_events_of_its_own_sessions() {
        let (_cdp, mut browser, mut client) = attached().await;
        browser.send(json!({"method": "Page.other", "sessionId": "STRANGER"})).await;
        browser.send(json!({"method": "Target.targetCreated", "params": {}})).await;
        let attach = json!({"method": "Target.attachedToTarget", "sessionId": "ROOT",
                            "params": {"sessionId": "PAGE"}});
        browser.send(attach).await;
        browser.send(json!({"method": "Page.loaded", "sessionId": "PAGE"})).await;
        assert_eq!(recv(&mut client).await["method"], "Target.attachedToTarget");
        let event = json!({"method": "Page.loaded", "sessionId": "PAGE"});
        assert_eq!(recv(&mut client).await, event);
    }

    #[tokio::test]
    async fn one_client_at_a_time_and_release_frees_the_slot() {
        let (cdp, mut browser, _client) = attached().await;
        assert_eq!(cdp.attach().await.unwrap_err().code(), "conflict");
        tokio::join!(cdp.release(), browser.answer("Target.detachFromTarget", json!({})));
        let (again, ()) = tokio::join!(
            cdp.attach(),
            browser.answer("Target.attachToBrowserTarget", json!({"sessionId": "ROOT2"}))
        );
        again.unwrap();
    }

    #[tokio::test]
    async fn closing_the_pipe_fails_calls_and_ends_the_client() {
        let (cdp, browser, mut client) = attached().await;
        drop(browser);
        assert!(client.recv().await.is_none());
        assert_eq!(cdp.call("Browser.getVersion", json!({})).await.unwrap_err().code(), "browser");
    }
}
````

- [ ] **Step 4: 运行，确认通过**

Run: `cargo test -p bottreas-core --lib`
Expected: 4 个测试通过

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: 没有输出差异，没有警告

- [ ] **Step 5: 提交**

```bash
git add crates/core
git commit -m "feat(core): share one debugging pipe with an outside client"
```

### Task 4: Chromium 进程与环境生命周期

**Files:**
- Create: `crates/core/src/process.rs`、`crates/core/src/manager.rs`
- Modify: `crates/core/src/lib.rs`
- Test: `crates/core/tests/browser.rs`，以及 `manager.rs` 内的参数测试

**Interfaces:**
- Consumes: Task 1 的 `Store`、`SecretStore`，Task 2 的 `Forwarder`、`check`，Task 3 的 `Cdp`
- Produces:
  - `Kernel { executable, major, extra_args }`，`Kernel::detect(&Path, Vec<String>) -> Result<Kernel>`
  - `Manager::open(Config { data_dir, kernel, secrets }) -> Result<Arc<Manager>>`
  - `start(&Arc<Self>, id)`、`stop(id)`、`stop_all()`（async）
  - `environments(&EnvFilter)`、`environment(id)`、`create_environment`、`update_environment`，返回 `EnvView { env, state, proxy_error, restart_required }`
  - `trash`、`restore`、`purge`、`purge_expired(now_ms) -> Result<usize>`
  - `create_proxy`、`update_proxy`、`delete_proxy`、`check_proxy(id)`（async）
  - `ticket(id) -> Option<String>`、`cdp(id) -> Option<Arc<Cdp>>`、`subscribe()`，公开字段 `store`

- [ ] **Step 1: 写失败的测试**

写入 `crates/core/tests/browser.rs`：

````rust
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
````

`manager.rs` 先只放参数测试：

写入 `crates/core/src/manager.rs`：

````rust
#[cfg(test)]
mod tests {
    use super::*;

    fn args(proxy_port: Option<u16>, restore_tabs: bool) -> Vec<String> {
        let mut input = EnvInput::named("一号店 --no-sandbox");
        input.start_url = Some("https://example.com/".into());
        let env = Environment {
            id: "id".into(),
            input,
            kernel_major: None,
            created_at: 0,
            last_started_at: None,
            deleted_at: None,
        };
        arguments(&env, Path::new("/data/envs/id"), proxy_port, restore_tabs, &[])
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect()
    }

    #[test]
    fn direct_environment_has_no_proxy_flags() {
        let args = args(None, false);
        assert!(args.contains(&"--user-data-dir=/data/envs/id".into()));
        assert!(!args.iter().any(|a| a.contains("proxy") || a.contains("resolver")));
        assert_eq!(args.last().unwrap(), "https://example.com/");
    }

    #[test]
    fn proxied_environment_blocks_dns_and_webrtc_leaks() {
        let args = args(Some(4000), false);
        assert!(args.contains(&"--proxy-server=socks5://127.0.0.1:4000".into()));
        assert!(args.contains(&"--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1".into()));
        let webrtc = "--webrtc-ip-handling-policy=disable_non_proxied_udp";
        assert!(args.contains(&webrtc.into()));
    }

    #[test]
    fn name_cannot_add_a_flag_and_sandbox_stays_on() {
        assert!(!args(None, false).contains(&"--no-sandbox".into()));
    }

    #[test]
    fn restoring_tabs_does_not_open_the_start_page() {
        assert_eq!(args(None, true).last().unwrap(), "--restore-last-session");
    }
}
````

写入 `crates/core/src/lib.rs`：

````rust
pub mod cdp;
pub mod check;
mod error;
pub mod forwarder;
pub mod manager;
pub mod model;
pub mod process;
pub mod secrets;
pub mod store;
pub mod upstream;

pub use error::{Error, ProxyError, Result};
````

- [ ] **Step 2: 运行，确认失败**

Run: `cargo test -p bottreas-core`
Expected: 编译失败，提示找不到 `process` 模块和 `Manager`

- [ ] **Step 3: 写进程管理**

写入 `crates/core/src/process.rs`：

````rust
//! 启动和清理 Chromium 进程。只有这个文件和平台有关，目前只支持 macOS（和其他 Unix）。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};

use command_fds::{CommandFdExt, FdMapping};
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use tokio::net::unix::pipe;
use tokio::process::{Child, Command};

use crate::cdp::Cdp;
use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct Kernel {
    pub executable: PathBuf,
    pub major: u32,
    /// 每次启动都附加的参数。正式应用留空，测试用它加 `--headless=new`。
    pub extra_args: Vec<String>,
}

impl Kernel {
    /// 运行 `--version` 取大版本号，同时确认它能执行。
    pub fn detect(executable: &Path, extra_args: Vec<String>) -> Result<Self> {
        let unusable = || Error::Browser(format!("浏览器内核不可用：{}", executable.display()));
        let output =
            StdCommand::new(executable).arg("--version").output().map_err(|_| unusable())?;
        // 形如 "Google Chrome for Testing 159.0.8154.6"
        let major = String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .filter(|word| word.contains('.'))
            .find_map(|word| word.split('.').next()?.parse().ok())
            .ok_or_else(unusable)?;
        Ok(Self { executable: executable.into(), major, extra_args })
    }
}

/// 启动 Chromium，并把调试管道接到它的 3、4 号文件描述符。
/// 子进程自成一个进程组，组号就是它的进程号。
pub fn spawn(kernel: &Kernel, args: &[OsString]) -> Result<(Child, Cdp)> {
    let (child_reads, we_write) = std::io::pipe()?;
    let (we_read, child_writes) = std::io::pipe()?;
    let mut command = StdCommand::new(&kernel.executable);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .fd_mappings(vec![
            FdMapping { parent_fd: child_reads.into(), child_fd: 3 },
            FdMapping { parent_fd: child_writes.into(), child_fd: 4 },
        ])
        .map_err(|e| Error::Browser(e.to_string()))?;
    let mut command = Command::from(command);
    command.process_group(0);
    let child = command.spawn().map_err(|e| Error::Browser(format!("浏览器启动失败：{e}")))?;
    let reader = pipe::Receiver::from_owned_fd(we_read.into())?;
    let writer = pipe::Sender::from_owned_fd(we_write.into())?;
    Ok((child, Cdp::new(reader, writer)))
}

pub fn kill_group(pid: u32) {
    let _ = killpg(Pid::from_raw(pid as i32), Signal::SIGKILL);
}

/// 正在使用这个数据目录的进程。
/// Chromium 在目录里留一个指向 `主机名-进程号` 的链接；进程号可能已被别的程序复用，
/// 所以还要确认那个进程的命令行里确实是这个目录。
pub fn owner(data_dir: &Path) -> Option<u32> {
    let link = std::fs::read_link(data_dir.join("SingletonLock")).ok()?;
    let pid: u32 = link.to_str()?.rsplit('-').next()?.parse().ok()?;
    let output = StdCommand::new("/bin/ps")
        .args(["-ww", "-o", "command=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let command = String::from_utf8_lossy(&output.stdout).to_string();
    command.contains(&format!("--user-data-dir={}", data_dir.display())).then_some(pid)
}
````

- [ ] **Step 4: 写生命周期**

三处容易改错：启动放在独立任务里，调用方中途断开也不会卡在 `starting`；`purge` 先查数据库再拼路径，不能直接用调用方给的 id 删目录；`stop_all` 要等正在启动的环境有结果再停，不能跳过。

写入 `crates/core/src/manager.rs`：

````rust
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::Serialize;
use serde_json::json;
use tokio::sync::{Notify, broadcast, watch};
use tokio::time::timeout;
use uuid::Uuid;

use crate::cdp::Cdp;
use crate::check::{CheckResult, DEFAULT_CHECK_URL, check};
use crate::forwarder::Forwarder;
use crate::model::{EnvFilter, EnvInput, Environment, Proxy, ProxyInput};
use crate::process::{self, Kernel};
use crate::secrets::{SecretStore, proxy_key};
use crate::store::{Store, now_ms};
use crate::upstream::{Upstream, default_tls};
use crate::{Error, ProxyError, Result};

const READY_TIMEOUT: Duration = Duration::from_secs(30);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(10);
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
    pub kernel: Kernel,
    pub secrets: Arc<dyn SecretStore>,
}

pub struct Manager {
    pub store: Store,
    secrets: Arc<dyn SecretStore>,
    data_dir: PathBuf,
    kernel: Kernel,
    slots: Mutex<HashMap<String, Slot>>,
    changes: broadcast::Sender<String>,
    /// 持有期间，另一个主控打不开同一份数据。
    _lock: File,
}

#[derive(Default)]
struct Slot {
    state: RunState,
    live: Option<Live>,
    /// 退出应用时用它放弃还没开浏览器的启动。
    cancel: Arc<Notify>,
}

struct Live {
    cdp: Arc<Cdp>,
    ticket: String,
    pid: u32,
    forwarder: Option<Forwarder>,
    proxy: ProxyVersion,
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
            changes: broadcast::channel(256).0,
            _lock: lock,
        };
        manager.kill_leftovers()?;
        Ok(Arc::new(manager))
    }

    /// 环境状态变化时收到它的 id。
    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.changes.subscribe()
    }

    fn slots(&self) -> MutexGuard<'_, HashMap<String, Slot>> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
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
            restart_required: live.is_some_and(|l| l.proxy != current),
            env,
        })
    }

    fn proxy_version(&self, env: &Environment) -> Result<ProxyVersion> {
        let Some(id) = &env.input.proxy_id else { return Ok(None) };
        Ok(Some((id.clone(), self.store.proxy(id)?.updated_at)))
    }

    /// 移入回收站。
    pub fn trash(&self, id: &str) -> Result<()> {
        // 拿着锁改，防止和启动同时发生。
        let slots = self.slots();
        self.require_stopped(&slots, id)?;
        self.store.set_deleted(id, Some(now_ms()))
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
        match std::fs::remove_dir_all(self.env_dir(&env.id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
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
        let forwarder = self.forward(&self.store.proxy(id)?).await?;
        self.check_exit(id, &forwarder).await
    }

    async fn forward(&self, proxy: &Proxy) -> Result<Forwarder> {
        Forwarder::start(Upstream {
            scheme: proxy.input.scheme,
            host: proxy.input.host.clone(),
            port: proxy.input.port,
            username: proxy.input.username.clone(),
            password: self.secrets.get(&proxy_key(&proxy.id))?,
            tls: default_tls(),
        })
        .await
    }

    async fn check_exit(&self, id: &str, forwarder: &Forwarder) -> Result<CheckResult> {
        let url = self.store.setting("check_url")?;
        let result = check(forwarder, url.as_deref().unwrap_or(DEFAULT_CHECK_URL)).await;
        let found = result.as_ref().ok();
        self.store.record_check(
            id,
            found.map(|r| r.ip.as_str()),
            found.and_then(|r| r.country.as_deref()),
        )?;
        result
    }

    // ---- 启动和停止 ----

    /// 启动环境，等它就绪。已在运行则直接返回。
    pub async fn start(self: &Arc<Self>, id: &str) -> Result<()> {
        let (restore_tabs, cancel) = {
            let mut slots = self.slots();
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
            let crashed = slot.state == RunState::Crashed;
            slot.state = RunState::Starting;
            slot.cancel = Arc::default();
            (crashed, slot.cancel.clone())
        };
        self.changed(id);
        // 放进独立任务：调用方中途放弃（例如断开 HTTP 请求）时，状态不会卡在启动中。
        let (manager, id) = (self.clone(), id.to_string());
        let task = tokio::spawn(async move {
            let result = manager.launch(&id, restore_tabs, &cancel).await;
            if result.is_err() {
                manager.slots().insert(id.clone(), Slot::default());
            }
            manager.changed(&id);
            result
        });
        task.await.map_err(|e| Error::Browser(e.to_string()))?
    }

    async fn launch(self: &Arc<Self>, id: &str, restore_tabs: bool, cancel: &Notify) -> Result<()> {
        let env = self.store.environment(id)?;
        if env.kernel_major.is_some_and(|used| used > self.kernel.major) {
            return Err(Error::Conflict("这个环境用过更新的内核，不能用旧内核打开".into()));
        }
        let dir = self.env_dir(id);
        std::fs::create_dir_all(&dir)?;
        if let Some(pid) = process::owner(&dir) {
            return Err(Error::Conflict(format!("环境数据正被另一个进程（{pid}）使用")));
        }

        let proxy = env.input.proxy_id.as_deref().map(|id| self.store.proxy(id)).transpose()?;
        let forwarder = match &proxy {
            Some(proxy) => {
                let forwarder = self.forward(proxy).await?;
                // 检测可能要等十几秒，退出应用时不等它。
                tokio::select! {
                    checked = self.check_exit(&proxy.id, &forwarder) => checked?,
                    _ = cancel.notified() => {
                        return Err(Error::Conflict("启动已取消".into()));
                    }
                };
                Some(forwarder)
            }
            None => None,
        };

        let port = forwarder.as_ref().map(Forwarder::port);
        let args = arguments(&env, &dir, port, restore_tabs, &self.kernel.extra_args);
        let (mut child, cdp) = process::spawn(&self.kernel, &args)?;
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
        .and_then(|()| self.store.mark_started(id, self.kernel.major));
        if let Err(error) = ready {
            process::kill_group(pid);
            let _ = child.wait().await;
            return Err(error);
        }

        let (exit, exited) = watch::channel(false);
        let live = Live {
            cdp: Arc::new(cdp),
            ticket: Uuid::new_v4().simple().to_string(),
            pid,
            forwarder,
            proxy: proxy.map(|p| (p.id, p.updated_at)),
            exited,
        };
        self.slots().insert(
            id.into(),
            Slot { state: RunState::Running, live: Some(live), ..Default::default() },
        );

        let (manager, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            let clean = child.wait().await.is_ok_and(|status| status.success());
            {
                let mut slots = manager.slots();
                let slot = slots.entry(id.clone()).or_default();
                // 用户自己退出浏览器也是正常停止。
                let stopped = clean || slot.state == RunState::Stopping;
                slot.state = if stopped { RunState::Stopped } else { RunState::Crashed };
                // 转发端口随 Live 一起关闭。
                slot.live = None;
            }
            let _ = exit.send(true);
            manager.changed(&id);
        });
        Ok(())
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

    /// 同时停止所有环境，包括正在启动的。退出应用前调用。
    pub async fn stop_all(self: &Arc<Self>) {
        let ids: Vec<String> = self.slots().keys().cloned().collect();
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

    /// 运行中环境的 CDP 票据。每次启动都会换。
    pub fn ticket(&self, id: &str) -> Option<String> {
        self.slots().get(id)?.live.as_ref().map(|live| live.ticket.clone())
    }

    pub fn cdp(&self, id: &str) -> Option<Arc<Cdp>> {
        self.slots().get(id)?.live.as_ref().map(|live| live.cdp.clone())
    }

    fn changed(&self, id: &str) {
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

fn arguments(
    env: &Environment,
    dir: &Path,
    proxy_port: Option<u16>,
    restore_tabs: bool,
    extra: &[String],
) -> Vec<OsString> {
    let mut data_dir = OsString::from("--user-data-dir=");
    data_dir.push(dir);
    let mut args: Vec<OsString> = vec![
        data_dir,
        "--remote-debugging-pipe".into(),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        format!("--bottreas-env-name={}", env.input.name).into(),
        format!("--bottreas-env-color={}", env.input.color).into(),
    ];
    if let Some(port) = proxy_port {
        args.push(format!("--proxy-server=socks5://127.0.0.1:{port}").into());
        // 不是 --force-webrtc-ip-handling-policy：那个在完整浏览器里不起作用，UDP 会直连。
        args.push("--webrtc-ip-handling-policy=disable_non_proxied_udp".into());
        args.push("--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1".into());
    }
    args.extend(extra.iter().map(OsString::from));
    if restore_tabs {
        args.push("--restore-last-session".into());
    } else if let Some(url) = &env.input.start_url {
        args.push(url.into());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(proxy_port: Option<u16>, restore_tabs: bool) -> Vec<String> {
        let mut input = EnvInput::named("一号店 --no-sandbox");
        input.start_url = Some("https://example.com/".into());
        let env = Environment {
            id: "id".into(),
            input,
            kernel_major: None,
            created_at: 0,
            last_started_at: None,
            deleted_at: None,
        };
        arguments(&env, Path::new("/data/envs/id"), proxy_port, restore_tabs, &[])
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect()
    }

    #[test]
    fn direct_environment_has_no_proxy_flags() {
        let args = args(None, false);
        assert!(args.contains(&"--user-data-dir=/data/envs/id".into()));
        assert!(!args.iter().any(|a| a.contains("proxy") || a.contains("resolver")));
        assert_eq!(args.last().unwrap(), "https://example.com/");
    }

    #[test]
    fn proxied_environment_blocks_dns_and_webrtc_leaks() {
        let args = args(Some(4000), false);
        assert!(args.contains(&"--proxy-server=socks5://127.0.0.1:4000".into()));
        assert!(args.contains(&"--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1".into()));
        let webrtc = "--webrtc-ip-handling-policy=disable_non_proxied_udp";
        assert!(args.contains(&webrtc.into()));
    }

    #[test]
    fn name_cannot_add_a_flag_and_sandbox_stays_on() {
        assert!(!args(None, false).contains(&"--no-sandbox".into()));
    }

    #[test]
    fn restoring_tabs_does_not_open_the_start_page() {
        assert_eq!(args(None, true).last().unwrap(), "--restore-last-session");
    }
}
````

- [ ] **Step 5: 运行，确认通过**

Run: `cargo test -p bottreas-core`
Expected: 单元测试 8 个、`browser` 7 个、`forwarder` 5 个、`store` 8 个通过。需要先设置 `BOTTREAS_KERNEL`

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: 没有输出差异，没有警告

- [ ] **Step 6: 提交**

```bash
git add crates/core
git commit -m "feat(core): run each environment in its own Chromium"
```

### Task 5: 本机 HTTP API 与 CDP 中继

**Files:**
- Create: `crates/api/Cargo.toml`、`crates/api/src/{lib,error,guard,routes,relay}.rs`
- Modify: `Cargo.toml`（加入 `crates/api`）
- Test: `crates/api/tests/http.rs`

**Interfaces:**
- Consumes: Task 4 的 `Manager`，Task 3 的 `Cdp`，Task 1 的 `SecretStore`
- Produces:
  - `serve(Arc<Manager>, Arc<dyn SecretStore>, port: u16) -> Result<Server>`（async），端口 0 表示随机
  - `Server::port()`、`token()`、`rotate_token() -> Result<String>`；丢弃即停止监听
  - `DEFAULT_PORT = 17890`
  - 设计第 7 节的全部接口；`start` 返回 `{ id, state, cdp_url }`

- [ ] **Step 1: 加入 crate**

把根目录 `Cargo.toml` 的 `members` 改成两个 crate，其余不变：

写入 `Cargo.toml`：

````toml
[workspace]
resolver = "3"
members = ["crates/core", "crates/api"]

[workspace.package]
version = "0.1.0"
edition = "2024"
rust-version = "1.95"
publish = false

[workspace.dependencies]
bottreas-core = { path = "crates/core" }
axum = { version = "0.8", features = ["ws"] }
base64 = "0.22"
command-fds = "0.3"
futures-util = "0.3"
keyring = { version = "3", features = ["apple-native", "windows-native"] }
nix = { version = "0.30", features = ["signal"] }
rcgen = "0.13"
reqwest = { version = "0.12", default-features = false, features = ["json", "rustls-tls", "socks"] }
rusqlite = { version = "0.37", features = ["bundled"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
subtle = "2"
tempfile = "3"
thiserror = "2"
tokio = { version = "1", features = ["full"] }
tokio-rustls = { version = "0.26", default-features = false, features = ["aws-lc-rs", "tls12"] }
tokio-tungstenite = "0.26"
uuid = { version = "1", features = ["v4"] }
webpki-roots = "1"
````

写入 `crates/api/Cargo.toml`：

````toml
[package]
name = "bottreas-api"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
publish.workspace = true

[dependencies]
axum.workspace = true
bottreas-core.workspace = true
futures-util.workspace = true
serde.workspace = true
serde_json.workspace = true
subtle.workspace = true
tokio.workspace = true
uuid.workspace = true

[dev-dependencies]
reqwest.workspace = true
tempfile.workspace = true
tokio-tungstenite.workspace = true
````

写入 `crates/api/src/lib.rs`：

````rust
//! 本机 HTTP API。实现在 Step 4 加入。
````

- [ ] **Step 2: 写失败的测试**

写入 `crates/api/tests/http.rs`：

````rust
//! 不启动浏览器的部分：鉴权、增删改、错误格式。

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bottreas_api::{Server, serve};
use bottreas_core::manager::{Config, Manager};
use bottreas_core::process::Kernel;
use bottreas_core::secrets::MemoryStore;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};

struct Fixture {
    server: Server,
    client: Client,
    _dir: tempfile::TempDir,
}

impl Fixture {
    async fn new() -> Self {
        Self::with_kernel("/nonexistent".into()).await
    }

    async fn with_kernel(executable: PathBuf) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let secrets = Arc::new(MemoryStore::default());
        let kernel = Kernel { executable, major: 1, extra_args: vec![] };
        let config = Config { data_dir: dir.path().into(), kernel, secrets: secrets.clone() };
        let server = serve(Manager::open(config).unwrap(), secrets, 0).await.unwrap();
        Self { server, client: Client::new(), _dir: dir }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.server.port())
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let request = self.client.request(method, self.url(path)).bearer_auth(self.server.token());
        let response = request.body(body.to_string()).send().await.unwrap();
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }
}

#[tokio::test]
async fn rejects_missing_token_web_pages_and_foreign_hosts() {
    let f = Fixture::new().await;
    let url = f.url("/v1/environments");
    let token = f.server.token();
    let status = |r: reqwest::RequestBuilder| async { r.send().await.unwrap().status() };

    assert_eq!(status(f.client.get(&url)).await, StatusCode::UNAUTHORIZED);
    assert_eq!(status(f.client.get(&url).bearer_auth("x")).await, StatusCode::UNAUTHORIZED);
    assert_eq!(status(f.client.get(&url).bearer_auth(&token)).await, StatusCode::OK);
    let page = f.client.get(&url).bearer_auth(&token).header("Origin", "https://evil.test");
    assert_eq!(status(page).await, StatusCode::FORBIDDEN);
    let rebound = f.client.get(&url).bearer_auth(&token).header("Host", "evil.test");
    assert_eq!(status(rebound).await, StatusCode::FORBIDDEN);

    let fresh = f.server.rotate_token().unwrap();
    assert_eq!(status(f.client.get(&url).bearer_auth(&token)).await, StatusCode::UNAUTHORIZED);
    assert_eq!(status(f.client.get(&url).bearer_auth(&fresh)).await, StatusCode::OK);
}

#[tokio::test]
async fn cdp_needs_a_valid_ticket() {
    let f = Fixture::new().await;
    let (_, env) = f.call(Method::POST, "/v1/environments", json!({"name": "a"})).await;
    let path = format!("/v1/environments/{}/cdp?ticket=", env["id"].as_str().unwrap());
    let (status, body) = f.call(Method::GET, &path, Value::Null).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "unauthorized");
}

#[tokio::test]
async fn environment_crud() {
    let f = Fixture::new().await;
    let input = json!({"name": "一号店", "tags": ["主号"], "note": "备注"});
    let (status, env) = f.call(Method::POST, "/v1/environments", input).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(env["state"], "stopped");
    let path = format!("/v1/environments/{}", env["id"].as_str().unwrap());

    let change = json!({"name": "二号店", "start_url": "https://example.com/"});
    let (_, env) = f.call(Method::PATCH, &path, change).await;
    assert_eq!(env["name"], "二号店");
    assert_eq!(env["note"], "备注");
    let (_, env) = f.call(Method::PATCH, &path, json!({"start_url": null})).await;
    assert_eq!(env["start_url"], Value::Null);

    let (_, list) =
        f.call(Method::GET, "/v1/environments?tag=%E4%B8%BB%E5%8F%B7", Value::Null).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    let (_, list) = f.call(Method::GET, "/v1/environments?state=running", Value::Null).await;
    assert!(list.as_array().unwrap().is_empty());

    assert_eq!(f.call(Method::DELETE, &path, Value::Null).await.0, StatusCode::NO_CONTENT);
    let (_, list) = f.call(Method::GET, "/v1/environments", Value::Null).await;
    assert!(list.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn proxy_crud_never_returns_the_password() {
    let f = Fixture::new().await;
    let input = json!({"name": "p", "scheme": "socks5", "host": "proxy.test", "port": 1080,
                       "username": "u", "password": "secret-pw"});
    let (status, proxy) = f.call(Method::POST, "/v1/proxies", input).await;
    assert_eq!(status, StatusCode::CREATED);
    let id = proxy["id"].as_str().unwrap();
    let (_, list) = f.call(Method::GET, "/v1/proxies", Value::Null).await;
    assert!(!list.to_string().contains("password") && !list.to_string().contains("secret-pw"));

    let env = json!({"name": "a", "proxy_id": id});
    f.call(Method::POST, "/v1/environments", env).await;
    let path = format!("/v1/proxies/{id}");
    let (_, changed) = f.call(Method::PATCH, &path, json!({"port": 1081})).await;
    assert_eq!(changed["port"], 1081);
    let (status, body) = f.call(Method::DELETE, &path, Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "conflict");
}

#[tokio::test]
async fn errors_share_one_shape() {
    let f = Fixture::new().await;
    let huge = json!({"name": "a".repeat(3 * 1024 * 1024)});
    let cases = [
        (Method::GET, "/v1/nope", Value::Null, StatusCode::NOT_FOUND, "not_found"),
        (Method::GET, "/v1/environments/nope", Value::Null, StatusCode::NOT_FOUND, "not_found"),
        (Method::POST, "/v1/environments", json!({"nme": 1}), StatusCode::BAD_REQUEST, "invalid"),
        (Method::POST, "/v1/environments", json!({"name": ""}), StatusCode::BAD_REQUEST, "invalid"),
        (Method::GET, "/v1/environments?state=x", Value::Null, StatusCode::BAD_REQUEST, "invalid"),
        // 下面几种由 axum 在进入处理函数之前拒绝。
        (
            Method::GET,
            "/v1/environments?tag=a&tag=b",
            Value::Null,
            StatusCode::BAD_REQUEST,
            "invalid",
        ),
        (Method::GET, "/v1/environments/%FF", Value::Null, StatusCode::BAD_REQUEST, "invalid"),
        (Method::POST, "/v1/environments", huge, StatusCode::PAYLOAD_TOO_LARGE, "invalid"),
    ];
    for (method, path, body, status, code) in cases {
        let (actual, answer) = f.call(method, path, body).await;
        assert_eq!((actual, answer["error"]["code"].as_str()), (status, Some(code)), "{path}");
        assert!(answer["error"]["message"].is_string());
    }
}

/// 只会应答调试命令的假内核；建立调试会话要半秒，好在中途断开。
const SLOW_KERNEL: &str = r#"#!/bin/bash
while IFS= read -r -d '' message <&3; do
  id=${message#*\"id\":}; id=${id%%[,\}]*}
  result='{}'
  case $message in *attachToBrowserTarget*) sleep 0.5; result='{"sessionId":"ROOT"}' ;; esac
  printf '{"id":%s,"result":%s}\0' "$id" "$result" >&4
  case $message in *Browser.close*) exit 0 ;; esac
done
"#;

#[tokio::test]
async fn leaving_during_the_cdp_handshake_frees_the_slot() {
    let dir = tempfile::tempdir().unwrap();
    let kernel = dir.path().join("kernel");
    std::fs::write(&kernel, SLOW_KERNEL).unwrap();
    std::fs::set_permissions(&kernel, std::fs::Permissions::from_mode(0o755)).unwrap();
    let f = Fixture::with_kernel(kernel).await;
    let (_, env) = f.call(Method::POST, "/v1/environments", json!({"name": "a"})).await;
    let path = format!("/v1/environments/{}", env["id"].as_str().unwrap());
    let (status, started) = f.call(Method::POST, &format!("{path}/start"), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let url = started["cdp_url"].as_str().unwrap();

    let first = tokio_tungstenite::connect_async(url);
    assert!(tokio::time::timeout(Duration::from_millis(200), first).await.is_err());

    // 会话建好后才能释放，所以给一点时间。
    let mut connected = false;
    for _ in 0..30 {
        if tokio_tungstenite::connect_async(url).await.is_ok() {
            connected = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(connected, "调试名额没有释放");
    f.call(Method::POST, &format!("{path}/stop"), Value::Null).await;
}
````

- [ ] **Step 3: 运行，确认失败**

Run: `cargo test -p bottreas-api`
Expected: 编译失败，提示找不到 `serve`、`Server`

- [ ] **Step 4: 写实现**

CDP 地址凭票据进入，不检查令牌，因为很多调试客户端只接受一个地址。`local_only` 仍然对它生效。

写入 `crates/api/src/error.rs`：

````rust
use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use bottreas_core::Error;
use serde_json::json;

pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into() }
    }
}

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        let status = match &error {
            Error::NotFound(_) => StatusCode::NOT_FOUND,
            Error::Conflict(_) => StatusCode::CONFLICT,
            Error::Invalid(_) => StatusCode::BAD_REQUEST,
            Error::Proxy(_) | Error::Browser(_) => StatusCode::BAD_GATEWAY,
            Error::Secret(_) | Error::Db(_) | Error::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self::new(status, error.code(), error.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = json!({"error": {"code": self.code, "message": self.message}});
        (self.status, Json(body)).into_response()
    }
}
````

写入 `crates/api/src/guard.rs`：

````rust
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use subtle::ConstantTimeEq;

use crate::Api;
use crate::error::ApiError;

pub fn same(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

/// 挡住网页：浏览器发起的跨站请求带 `Origin`，DNS 重绑定的请求 `Host` 不是本机。
pub async fn local_only(
    State(api): State<Api>,
    headers: HeaderMap,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let local = ["127.0.0.1", "localhost"].iter().any(|h| host == format!("{h}:{}", api.port));
    if !local || headers.contains_key(header::ORIGIN) {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "forbidden", "只接受本机程序的请求"));
    }
    Ok(next.run(request).await)
}

/// axum 在进入处理函数之前拒绝的请求（参数、路径、大小不对）是纯文本，换成统一的格式。
pub async fn uniform_errors(request: Request, next: Next) -> Response {
    let response = next.run(request).await;
    let json =
        response.headers().get(header::CONTENT_TYPE).is_some_and(|t| t == "application/json");
    if !response.status().is_client_error() || json {
        return response;
    }
    let message = match response.status() {
        StatusCode::PAYLOAD_TOO_LARGE => "请求内容过大",
        _ => "请求的地址或参数不正确",
    };
    ApiError::new(response.status(), "invalid", message).into_response()
}

pub async fn require_token(
    State(api): State<Api>,
    headers: HeaderMap,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let given = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .unwrap_or("");
    if !same(given, &api.token.read().unwrap()) {
        return Err(ApiError::new(StatusCode::UNAUTHORIZED, "unauthorized", "令牌不正确"));
    }
    Ok(next.run(request).await)
}
````

写入 `crates/api/src/routes.rs`：

````rust
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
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
````

写入 `crates/api/src/relay.rs`：

````rust
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use bottreas_core::Error;
use bottreas_core::cdp::Cdp;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::Api;
use crate::error::ApiError;
use crate::guard::same;

/// 截图、PDF 的消息可能很大。
const MAX_MESSAGE: usize = 256 * 1024 * 1024;

#[derive(Deserialize)]
pub struct Ticket {
    #[serde(default)]
    ticket: String,
}

pub async fn connect(
    State(api): State<Api>,
    Path(id): Path<String>,
    Query(query): Query<Ticket>,
    upgrade: Result<WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>,
) -> Result<Response, ApiError> {
    // 环境不存在、没运行、票据不对都是同一个回答，不透露是哪一种。
    let valid = api.manager.ticket(&id).is_some_and(|ticket| same(&ticket, &query.ticket));
    let cdp = api.manager.cdp(&id).filter(|_| valid).ok_or_else(|| {
        ApiError::new(StatusCode::UNAUTHORIZED, "unauthorized", "票据不正确或已失效")
    })?;
    let upgrade = upgrade.map_err(|_| {
        ApiError::new(StatusCode::BAD_REQUEST, "invalid", "这个地址只接受 WebSocket 连接")
    })?;
    // 放进独立任务：对方在握手途中断开时，这个函数会被直接丢弃。
    // 任务仍会做完，结果没人取就随即丢弃，名额也就还回去了。
    let session =
        tokio::spawn(Session::open(cdp)).await.map_err(|e| Error::Browser(e.to_string()))??;
    Ok(upgrade
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| run(socket, session)))
}

/// 占用着环境唯一的调试名额。无论怎样结束，丢弃它都会归还名额。
struct Session {
    cdp: Arc<Cdp>,
    messages: UnboundedReceiver<String>,
}

impl Session {
    async fn open(cdp: Arc<Cdp>) -> Result<Self, Error> {
        let messages = cdp.attach().await?;
        Ok(Self { cdp, messages })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let cdp = self.cdp.clone();
        // 运行时已经关闭的话，浏览器也会随管道断开而退出，不必归还。
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move { cdp.release().await });
        }
    }
}

async fn run(socket: WebSocket, mut session: Session) {
    let (mut sink, mut stream) = socket.split();
    loop {
        tokio::select! {
            message = session.messages.recv() => match message {
                Some(text) => if sink.send(Message::Text(text.into())).await.is_err() { break },
                // 浏览器退出了。
                None => break,
            },
            message = stream.next() => match message {
                Some(Ok(Message::Text(text))) => session.cdp.forward(&text),
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
        }
    }
    let _ = sink.close().await;
}
````

写入 `crates/api/src/lib.rs`：

````rust
//! 本机 HTTP API。只有调用 `serve` 才会监听端口。

mod error;
mod guard;
mod relay;
mod routes;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, RwLock};

use axum::Router;
use axum::middleware::{from_fn, from_fn_with_state};
use axum::routing::{any, get, post};
use bottreas_core::Result;
use bottreas_core::manager::Manager;
use bottreas_core::secrets::SecretStore;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use uuid::Uuid;

pub const DEFAULT_PORT: u16 = 17890;
const TOKEN_KEY: &str = "api-token";

#[derive(Clone)]
pub(crate) struct Api {
    manager: Arc<Manager>,
    token: Arc<RwLock<String>>,
    port: u16,
}

/// 正在运行的 API。丢弃它会停止监听。
pub struct Server {
    addr: SocketAddr,
    token: Arc<RwLock<String>>,
    secrets: Arc<dyn SecretStore>,
    task: JoinHandle<()>,
}

impl Server {
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn token(&self) -> String {
        self.token.read().unwrap().clone()
    }

    /// 换一个令牌，旧的立即失效。
    pub fn rotate_token(&self) -> Result<String> {
        let token = new_token();
        self.secrets.set(TOKEN_KEY, &token)?;
        *self.token.write().unwrap() = token.clone();
        Ok(token)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn new_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// 端口传 0 表示随机。
pub async fn serve(
    manager: Arc<Manager>,
    secrets: Arc<dyn SecretStore>,
    port: u16,
) -> Result<Server> {
    let token = match secrets.get(TOKEN_KEY)? {
        Some(token) => token,
        None => {
            let token = new_token();
            secrets.set(TOKEN_KEY, &token)?;
            token
        }
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
    let addr = listener.local_addr()?;
    let token = Arc::new(RwLock::new(token));
    let app = router(Api { manager, token: token.clone(), port: addr.port() });
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok(Server { addr, token, secrets, task })
}

fn router(api: Api) -> Router {
    use routes::*;
    let authorized = Router::new()
        .route("/v1/environments", get(list_environments).post(create_environment))
        .route(
            "/v1/environments/{id}",
            get(get_environment).patch(update_environment).delete(trash_environment),
        )
        .route("/v1/environments/{id}/start", post(start_environment))
        .route("/v1/environments/{id}/stop", post(stop_environment))
        .route("/v1/proxies", get(list_proxies).post(create_proxy))
        .route("/v1/proxies/{id}", axum::routing::patch(update_proxy).delete(delete_proxy))
        .route("/v1/proxies/{id}/check", post(check_proxy))
        .fallback(not_found)
        .method_not_allowed_fallback(not_found)
        .layer(from_fn_with_state(api.clone(), guard::require_token));
    Router::new()
        // 凭票据进入，不看令牌：很多调试客户端只接受一个地址。
        .route("/v1/environments/{id}/cdp", any(relay::connect))
        .merge(authorized)
        .layer(from_fn(guard::uniform_errors))
        .layer(from_fn_with_state(api.clone(), guard::local_only))
        .with_state(api)
}
````

- [ ] **Step 5: 运行，确认通过**

Run: `cargo test -p bottreas-api`
Expected: 6 个测试通过

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: 没有输出差异，没有警告

- [ ] **Step 6: 提交**

```bash
git add Cargo.toml Cargo.lock crates/api
git commit -m "feat(api): control environments over a local HTTP API"
```

### Task 6: Playwright 端到端测试与说明

**Files:**
- Create: `crates/api/examples/serve.rs`
- Create: `e2e/package.json`、`e2e/harness.mjs`、`e2e/playwright.test.mjs`
- Create: `README.md`

**Interfaces:**
- Consumes: Task 5 的 `serve` 和全部 HTTP 接口
- Produces:
  - `cargo run -p bottreas-api --example serve -- <数据目录>`，第一行输出 `{"port", "token"}`，供开发和测试使用

- [ ] **Step 1: 写端到端测试**

WebRTC 测试用直连环境作对照：它必须能收集到 UDP 候选地址，否则测试没有意义。

写入 `e2e/package.json`：

````json
{
  "name": "bottreas-e2e",
  "private": true,
  "type": "module",
  "scripts": {
    "test": "node --test --test-timeout=120000 *.test.mjs"
  },
  "devDependencies": {
    "playwright-core": "1.66.0"
  }
}
````

写入 `e2e/harness.mjs`：

````js
import { spawn } from "node:child_process"
import { once } from "node:events"
import { mkdtemp, rm } from "node:fs/promises"
import http from "node:http"
import net from "node:net"
import os from "node:os"
import path from "node:path"
import { createInterface } from "node:readline"

const root = path.resolve(import.meta.dirname, "..")

/** 启动 API 示例程序，返回带令牌的调用函数。 */
export async function startApi(checkUrl) {
  const dir = await mkdtemp(path.join(os.tmpdir(), "bottreas-e2e-"))
  const bin = path.join(root, "target/debug/examples/serve")
  const child = spawn(bin, [dir], {
    env: { ...process.env, BOTTREAS_CHECK_URL: checkUrl },
    stdio: ["ignore", "pipe", "inherit"],
  })
  // 程序不存在时在这里报出 ENOENT；不等的话会成为未捕获异常，Node 24 可能直接崩溃。
  await once(child, "spawn")
  const [line] = await once(createInterface(child.stdout), "line")
  const { port, token } = JSON.parse(line)
  const call = async (method, route, body) => {
    const response = await fetch(`http://127.0.0.1:${port}${route}`, {
      method,
      headers: { Authorization: `Bearer ${token}` },
      body: body && JSON.stringify(body),
    })
    const text = await response.text()
    return { status: response.status, body: text ? JSON.parse(text) : undefined }
  }
  const stop = async () => {
    child.kill("SIGINT")
    if (child.exitCode === null) await once(child, "exit")
    await rm(dir, { recursive: true, force: true, maxRetries: 5 })
  }
  return { call, stop, child }
}

/** 网页服务：标题是访问时用的域名；也回答出口检测。 */
export async function startWeb() {
  const server = http.createServer((request, response) => {
    if (request.headers.host === "exit-check.invalid") {
      response.setHeader("content-type", "application/json")
      return response.end(JSON.stringify({ ip: "203.0.113.9", country: "HK" }))
    }
    response.setHeader("content-type", "text/html")
    response.end(`<title>${request.headers.host}</title>`)
  })
  server.listen(0, "127.0.0.1")
  await once(server, "listening")
  return server
}

/** HTTP CONNECT 代理：记录收到的目标；`*.test` 和检测域名转到网页服务，其余拒绝。 */
export async function startProxy(web) {
  const seen = []
  const sockets = new Set()
  const server = http.createServer()
  server.on("connection", (socket) => {
    sockets.add(socket)
    socket.on("close", () => sockets.delete(socket))
  })
  server.on("connect", (request, socket) => {
    seen.push(request.url)
    socket.on("error", () => {})
    const host = request.url.split(":")[0]
    if (!host.endsWith(".test") && host !== "exit-check.invalid") {
      return socket.end("HTTP/1.1 502 Blocked\r\n\r\n")
    }
    const remote = net.connect(web.address().port, "127.0.0.1", () => {
      socket.write("HTTP/1.1 200 OK\r\n\r\n")
      socket.pipe(remote).pipe(socket)
    })
    remote.on("error", () => socket.destroy())
    socket.on("close", () => remote.destroy())
  })
  server.listen(0, "127.0.0.1")
  await once(server, "listening")
  const kill = () => {
    server.close()
    for (const socket of sockets) socket.destroy()
  }
  return { port: server.address().port, seen, kill }
}
````

写入 `e2e/playwright.test.mjs`：

````js
import assert from "node:assert/strict"
import { after, before, test } from "node:test"
import { chromium } from "playwright-core"
import { startApi, startProxy, startWeb } from "./harness.mjs"

let api, web, proxy

before(async () => {
  web = await startWeb()
  proxy = await startProxy(web)
  api = await startApi("http://exit-check.invalid/")
})

after(async () => {
  await api?.stop()
  proxy?.kill()
  web?.close()
  web?.closeAllConnections()
})

async function createEnvironment(name) {
  const input = { name: `${name} 代理`, scheme: "http", host: "127.0.0.1", port: proxy.port }
  const created = await api.call("POST", "/v1/proxies", input)
  const env = await api.call("POST", "/v1/environments", { name, proxy_id: created.body.id })
  return `/v1/environments/${env.body.id}`
}

async function open(url) {
  const browser = await chromium.connectOverCDP(url)
  const context = browser.contexts()[0]
  return { browser, context, page: context.pages()[0] ?? (await context.newPage()) }
}

test("Playwright 能操作环境，断开后能重连，拦截不会残留", async () => {
  const env = await createEnvironment("自动化")
  const started = await api.call("POST", `${env}/start`)
  assert.equal(started.status, 200, JSON.stringify(started.body))
  const url = started.body.cdp_url

  const first = await open(url)
  await first.page.goto("http://shop.test/")
  assert.equal(await first.page.title(), "shop.test")
  await assert.rejects(chromium.connectOverCDP(url), /409/)

  // 故意留下一个永远不放行的拦截，然后断开。
  await first.page.route("**/*", () => {})
  first.page.goto("http://shop.test/stuck").catch(() => {})
  await first.page.waitForTimeout(300)
  await first.browser.close()

  const second = await retry(() => open(url))
  await second.page.goto("http://shop.test/again", { timeout: 10_000 })
  assert.equal(await second.page.title(), "shop.test")
  await second.browser.close()

  const stopped = await api.call("POST", `${env}/stop`)
  assert.equal(stopped.body.state, "stopped")
  await assert.rejects(chromium.connectOverCDP(url), /401/)
})

test("绑定代理的环境不会通过 WebRTC 暴露本机地址", async () => {
  const direct = await api.call("POST", "/v1/environments", { name: "直连" })
  const proxied = await createEnvironment("WebRTC")
  // 直连环境作对照：它应该有 UDP 候选地址，否则说明这个测试什么也没测到。
  assert.ok((await udpCandidates(`/v1/environments/${direct.body.id}`)).length > 0)
  assert.deepEqual(await udpCandidates(proxied), [])
})

async function udpCandidates(env) {
  const { body } = await api.call("POST", `${env}/start`)
  const { browser, page } = await open(body.cdp_url)
  const candidates = await page.evaluate(async () => {
    const peer = new RTCPeerConnection()
    const found = []
    peer.onicecandidate = (event) => event.candidate && found.push(event.candidate.candidate)
    peer.createDataChannel("x")
    await peer.setLocalDescription(await peer.createOffer())
    await new Promise((resolve) => setTimeout(resolve, 2000))
    peer.close()
    return found
  })
  await browser.close()
  await api.call("POST", `${env}/stop`)
  return candidates.filter((candidate) => / udp /i.test(candidate))
}

test("代理断开后网页报错，不会直连", async () => {
  const env = await createEnvironment("断线")
  const { body } = await api.call("POST", `${env}/start`)
  const { browser, page } = await open(body.cdp_url)
  await page.goto("http://shop.test/")
  assert.ok(proxy.seen.includes("shop.test:80"), "代理收到的应是域名")
  assert.ok(!proxy.seen.some((target) => /^[\d.]+:/.test(target)), "不应在本机解析域名")

  proxy.kill()
  await assert.rejects(page.goto("http://shop.test/offline"), /ERR_/)
  // 公网地址也不行：有直连的话这里会成功。
  // 用 https：http 会先被浏览器升级再失败，报的是拦截页的错误码。
  await assert.rejects(page.goto("https://1.1.1.1/", { timeout: 15_000 }), /ERR_SOCKS|ERR_PROXY/)
  const view = await api.call("GET", env)
  assert.equal(view.body.proxy_error.kind, "connect")
  await browser.close()
  await api.call("POST", `${env}/stop`)
})

/** 上一个客户端的会话是异步释放的，稍等再连。 */
async function retry(action) {
  for (let attempt = 0; ; attempt++) {
    try {
      return await action()
    } catch (error) {
      if (attempt >= 20) throw error
      await new Promise((resolve) => setTimeout(resolve, 100))
    }
  }
}
````

- [ ] **Step 2: 安装依赖并确认失败**

Run: `npm --prefix e2e install && npm --prefix e2e test`
Expected: 失败，提示找不到 `target/debug/examples/serve`（ENOENT）

- [ ] **Step 3: 写示例程序**

写入 `crates/api/examples/serve.rs`：

````rust
//! 开发和端到端测试用：启动 API，第一行输出端口和令牌。
//! 密码只存在内存里，浏览器以无界面方式运行，不要用来管理真实账号。
//!
//! 用法：cargo run -p bottreas-api --example serve -- <数据目录>
//! 环境变量：BOTTREAS_KERNEL（必需）、BOTTREAS_CHECK_URL（可选）

use std::path::Path;
use std::sync::Arc;

use bottreas_core::manager::{Config, Manager};
use bottreas_core::process::Kernel;
use bottreas_core::secrets::MemoryStore;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let data_dir = std::env::args().nth(1).ok_or("缺少数据目录")?;
    let path = std::env::var("BOTTREAS_KERNEL").map_err(|_| "请设置 BOTTREAS_KERNEL")?;
    let extra = vec!["--headless=new".into(), "--use-mock-keychain".into()];
    let kernel = Kernel::detect(Path::new(&path), extra)?;
    let secrets = Arc::new(MemoryStore::default());
    let config = Config { data_dir: data_dir.into(), kernel, secrets: secrets.clone() };
    let manager = Manager::open(config)?;
    if let Ok(url) = std::env::var("BOTTREAS_CHECK_URL") {
        manager.store.set_setting("check_url", &url)?;
    }
    let server = bottreas_api::serve(manager.clone(), secrets, 0).await?;
    println!("{}", serde_json::json!({"port": server.port(), "token": server.token()}));
    tokio::signal::ctrl_c().await?;
    manager.stop_all().await;
    Ok(())
}
````

- [ ] **Step 4: 运行，确认通过**

Run: `cargo build -p bottreas-api --example serve && npm --prefix e2e test`
Expected: 3 个测试通过

Run: `pgrep -f bottreas-e2e-`
Expected: 没有输出，即没有残留的浏览器进程

- [ ] **Step 5: 写说明**

写入 `README.md`：

````markdown
# Bottreas 浏览器

多账号浏览器环境：每个环境有独立的登录数据和代理。设计见 `docs/superpowers/specs/`。

| 目录 | 内容 |
|---|---|
| `crates/core` | 主控核心：环境、代理、Chromium 进程、CDP |
| `crates/api` | 本机 HTTP API |
| `e2e` | 用 Playwright 通过 API 操作环境的测试 |

## 测试

需要 Rust 1.95、Node.js 22 以上，以及一个 Chromium：

```bash
cd e2e && npm install && npx playwright-core install chromium
export BOTTREAS_KERNEL="$(node -p 'require("playwright-core").chromium.executablePath()')"
cd ..
cargo test --workspace
cargo build -p bottreas-api --example serve && npm --prefix e2e test
```
````

- [ ] **Step 6: 完整检查**

Run: `cargo test --workspace && npm --prefix e2e test`
Expected: 全部通过

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: 没有输出差异，没有警告

- [ ] **Step 7: 提交**

```bash
git add Cargo.lock README.md crates/api/examples e2e/package.json e2e/package-lock.json e2e/harness.mjs e2e/playwright.test.mjs
git commit -m "test(e2e): drive environments with Playwright"
```
