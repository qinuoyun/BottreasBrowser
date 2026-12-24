//! 内置通用 MCP Client（Model Context Protocol，JSON-RPC 2.0，跨 macOS / Windows / Linux）。
//!
//! 仅实现通用 MCP 协议标准，不含任何电商、ERP 或特定云厂商业务逻辑：
//! - 支持 **Stdio** 传输（拉起本地任意 MCP Server，按行 JSON-RPC 2.0 握手与调用）；
//! - 支持 **Streamable HTTP / SSE** 传输（`POST` JSON-RPC + `Mcp-Session-Id` + `text/event-stream` 解析）；
//! - 鉴权令牌（HTTP Bearer Token）仅存系统钥匙串 `SecretStore`，绝不写入 SQLite 或日志；
//! - 自动聚合已启用 MCP Server 的工具列表，供内置 AI 侧栏与标准本机 HTTP API 调用。

use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::{Duration, Instant};

use reqwest::Client;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::time::timeout;
use uuid::Uuid;

use crate::secrets::SecretStore;
use crate::store::{Store, now_ms};
use crate::{Error, Result};

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
const MCP_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpTransport {
    Stdio,
    Http,
}

impl McpTransport {
    pub fn as_str(self) -> &'static str {
        match self {
            McpTransport::Stdio => "stdio",
            McpTransport::Http => "http",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "stdio" => Some(McpTransport::Stdio),
            "http" => Some(McpTransport::Http),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpServer {
    pub id: String,
    pub name: String,
    pub transport: McpTransport,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub url: String,
    pub enabled: bool,
    pub has_auth_token: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpServerInput {
    pub name: String,
    pub transport: McpTransport,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub url: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 只写不读（HTTP Bearer Token）：`None` 不改，`Some("")` 清除。
    #[serde(default)]
    pub auth_token: Option<String>,
}

fn default_true() -> bool {
    true
}

impl std::fmt::Debug for McpServerInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "McpServerInput(name={}, transport={:?}, enabled={})",
            self.name, self.transport, self.enabled
        )
    }
}

impl McpServerInput {
    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() || self.name.chars().count() > 64 {
            return Err(Error::Invalid("MCP 服务名称应为 1 到 64 个字".into()));
        }
        match self.transport {
            McpTransport::Stdio => {
                if self.command.trim().is_empty() {
                    return Err(Error::Invalid("Stdio MCP 服务必须填写启动命令".into()));
                }
            }
            McpTransport::Http => {
                let valid = reqwest::Url::parse(self.url.trim())
                    .is_ok_and(|u| matches!(u.scheme(), "http" | "https"));
                if !valid {
                    return Err(Error::Invalid("HTTP MCP 服务地址只支持 http 和 https".into()));
                }
            }
        }
        if let Some(tok) = &self.auth_token
            && tok.len() > 2048
        {
            return Err(Error::Invalid("鉴权令牌不能超过 2048 字符".into()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpTool {
    pub server_id: String,
    pub server_name: String,
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpResource {
    pub uri: String,
    pub name: String,
    pub description: Option<String>,
    pub mime_type: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpDiscoveryResult {
    pub server_id: String,
    pub server_info_name: String,
    pub server_info_version: String,
    pub protocol_version: String,
    pub latency_ms: u64,
    pub tools: Vec<McpTool>,
    pub resources: Vec<McpResource>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpToolCallResult {
    pub server_id: String,
    pub tool_name: String,
    pub is_error: bool,
    pub content: String,
    pub raw: Value,
}

pub fn auth_secret_key(server_id: &str) -> String {
    format!("mcp:{server_id}:auth")
}

pub fn list_servers(store: &Store, secrets: &dyn SecretStore) -> Result<Vec<McpServer>> {
    let rows = store.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, name, transport, command, args_json, env_json, url, enabled, created_at, updated_at \
             FROM mcp_servers ORDER BY created_at, id",
        )?;
        let iter = stmt.query_map([], |r| {
            let transport_str: String = r.get(2)?;
            let args_json: String = r.get(4)?;
            let env_json: String = r.get(5)?;
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                McpTransport::parse(&transport_str).unwrap_or(McpTransport::Stdio),
                r.get::<_, String>(3)?,
                serde_json::from_str::<Vec<String>>(&args_json).unwrap_or_default(),
                serde_json::from_str::<BTreeMap<String, String>>(&env_json).unwrap_or_default(),
                r.get::<_, String>(6)?,
                r.get::<_, i32>(7)? != 0,
                r.get::<_, i64>(8)?,
                r.get::<_, i64>(9)?,
            ))
        })?;
        Ok(iter.collect::<rusqlite::Result<Vec<_>>>()?)
    })?;

    let mut out = Vec::with_capacity(rows.len());
    for (id, name, transport, command, args, env, url, enabled, created_at, updated_at) in rows {
        let has_auth_token = secrets.get(&auth_secret_key(&id))?.is_some_and(|s| !s.is_empty());
        out.push(McpServer {
            id,
            name,
            transport,
            command,
            args,
            env,
            url,
            enabled,
            has_auth_token,
            created_at,
            updated_at,
        });
    }
    Ok(out)
}

pub fn get_server(store: &Store, secrets: &dyn SecretStore, id: &str) -> Result<McpServer> {
    list_servers(store, secrets)?
        .into_iter()
        .find(|s| s.id == id)
        .ok_or(Error::NotFound("MCP 服务"))
}

pub fn save_server(
    store: &Store,
    secrets: &dyn SecretStore,
    id: Option<&str>,
    input: &McpServerInput,
) -> Result<McpServer> {
    input.validate()?;
    let args_json = serde_json::to_string(&input.args).unwrap_or_else(|_| "[]".into());
    let env_json = serde_json::to_string(&input.env).unwrap_or_else(|_| "{}".into());
    let now = now_ms();

    let server_id = match id {
        Some(existing) => {
            let changed = store.with_conn(|conn| {
                Ok(conn.execute(
                    "UPDATE mcp_servers SET name = ?2, transport = ?3, command = ?4, \
                     args_json = ?5, env_json = ?6, url = ?7, enabled = ?8, updated_at = ?9 \
                     WHERE id = ?1",
                    params![
                        existing,
                        input.name.trim(),
                        input.transport.as_str(),
                        input.command.trim(),
                        args_json,
                        env_json,
                        input.url.trim(),
                        i32::from(input.enabled),
                        now,
                    ],
                )?)
            })?;
            if changed == 0 {
                return Err(Error::NotFound("MCP 服务"));
            }
            existing.to_string()
        }
        None => {
            let new_id = Uuid::new_v4().to_string();
            store.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO mcp_servers \
                     (id, name, transport, command, args_json, env_json, url, enabled, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        new_id,
                        input.name.trim(),
                        input.transport.as_str(),
                        input.command.trim(),
                        args_json,
                        env_json,
                        input.url.trim(),
                        i32::from(input.enabled),
                        now,
                        now,
                    ],
                )?;
                Ok(())
            })?;
            new_id
        }
    };

    match input.auth_token.as_deref() {
        None => {}
        Some("") => secrets.delete(&auth_secret_key(&server_id))?,
        Some(tok) => secrets.set(&auth_secret_key(&server_id), tok.trim())?,
    }

    get_server(store, secrets, &server_id)
}

pub fn set_server_enabled(
    store: &Store,
    secrets: &dyn SecretStore,
    id: &str,
    enabled: bool,
) -> Result<McpServer> {
    let changed = store.with_conn(|conn| {
        Ok(conn.execute(
            "UPDATE mcp_servers SET enabled = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, i32::from(enabled), now_ms()],
        )?)
    })?;
    if changed == 0 {
        return Err(Error::NotFound("MCP 服务"));
    }
    get_server(store, secrets, id)
}

pub fn delete_server(store: &Store, secrets: &dyn SecretStore, id: &str) -> Result<()> {
    let exists = store.with_conn(|conn| {
        Ok(conn
            .query_row("SELECT 1 FROM mcp_servers WHERE id = ?1", [id], |_| Ok(()))
            .optional()?
            .is_some())
    })?;
    if !exists {
        return Err(Error::NotFound("MCP 服务"));
    }
    store.with_conn(|conn| {
        conn.execute("DELETE FROM mcp_servers WHERE id = ?1", [id])?;
        Ok(())
    })?;
    let _ = secrets.delete(&auth_secret_key(id));
    Ok(())
}

/// 连接并握手指定 MCP Server，发现其提供的全部工具与资源。
pub async fn discover_server(
    store: &Store,
    secrets: &dyn SecretStore,
    server_id: &str,
) -> Result<McpDiscoveryResult> {
    let server = get_server(store, secrets, server_id)?;
    let token = secrets.get(&auth_secret_key(server_id))?;
    let started = Instant::now();
    let mut session = McpSession::connect(&server, token.as_deref()).await?;
    let (tools, resources) = session.discover(&server).await?;
    let info = session.info();
    session.close().await;
    Ok(McpDiscoveryResult {
        server_id: server.id,
        server_info_name: info.0,
        server_info_version: info.1,
        protocol_version: info.2,
        latency_ms: started.elapsed().as_millis() as u64,
        tools,
        resources,
    })
}

/// 在指定 MCP Server 上执行 `tools/call`。
pub async fn call_tool(
    store: &Store,
    secrets: &dyn SecretStore,
    server_id: &str,
    tool_name: &str,
    arguments: Value,
) -> Result<McpToolCallResult> {
    let server = get_server(store, secrets, server_id)?;
    let token = secrets.get(&auth_secret_key(server_id))?;
    let mut session = McpSession::connect(&server, token.as_deref()).await?;
    let res = session.call_tool(tool_name, arguments).await;
    session.close().await;
    let raw = res?;
    let is_error = raw["isError"].as_bool().unwrap_or(false);
    let content = extract_mcp_content(&raw);
    Ok(McpToolCallResult {
        server_id: server.id,
        tool_name: tool_name.to_string(),
        is_error,
        content,
        raw,
    })
}

/// 聚合并发现当前所有已启用 MCP Server 的工具（单台服务失败不阻断其余服务）。
pub async fn list_enabled_tools(store: &Store, secrets: &dyn SecretStore) -> Result<Vec<McpTool>> {
    let servers = list_servers(store, secrets)?;
    let mut all = Vec::new();
    for server in servers.into_iter().filter(|s| s.enabled) {
        let token = secrets.get(&auth_secret_key(&server.id)).ok().flatten();
        if let Ok(mut session) = McpSession::connect(&server, token.as_deref()).await {
            if let Ok((tools, _)) = session.discover(&server).await {
                all.extend(tools);
            }
            session.close().await;
        }
    }
    Ok(all)
}

/// 生成唯一的 OpenAI Function Calling 工具名，映射回 `(server_id, tool_name)`。
pub fn openai_tool_name(index: usize, tool_name: &str) -> String {
    let clean: String = tool_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .take(48)
        .collect();
    format!("mcp_{index}_{clean}")
}

fn extract_mcp_content(raw: &Value) -> String {
    if let Some(arr) = raw["content"].as_array() {
        let mut parts = Vec::new();
        for item in arr {
            if let Some(txt) = item["text"].as_str() {
                parts.push(txt.to_string());
            } else if let Some(uri) = item["resource"]["uri"].as_str() {
                let text = item["resource"]["text"].as_str().unwrap_or("");
                parts.push(format!("[resource {uri}] {text}"));
            } else {
                parts.push(item.to_string());
            }
        }
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }
    raw.to_string()
}

// ---- 传输会话实现（Stdio + Streamable HTTP/SSE） ----

enum McpSession {
    Stdio(Box<StdioSession>),
    Http(HttpSession),
}

struct StdioSession {
    child: tokio::process::Child,
    stdin: tokio::process::ChildStdin,
    stdout: BufReader<tokio::process::ChildStdout>,
    next_id: u64,
    server_name: String,
    server_version: String,
    protocol_version: String,
}

struct HttpSession {
    client: Client,
    url: String,
    auth_token: Option<String>,
    session_id: Option<String>,
    next_id: u64,
    server_name: String,
    server_version: String,
    protocol_version: String,
}

impl McpSession {
    async fn connect(server: &McpServer, auth_token: Option<&str>) -> Result<Self> {
        match server.transport {
            McpTransport::Stdio => {
                Ok(McpSession::Stdio(Box::new(StdioSession::connect(server).await?)))
            }
            McpTransport::Http => {
                Ok(McpSession::Http(HttpSession::connect(server, auth_token).await?))
            }
        }
    }

    fn info(&self) -> (String, String, String) {
        match self {
            McpSession::Stdio(s) => {
                (s.server_name.clone(), s.server_version.clone(), s.protocol_version.clone())
            }
            McpSession::Http(h) => {
                (h.server_name.clone(), h.server_version.clone(), h.protocol_version.clone())
            }
        }
    }

    async fn discover(&mut self, server: &McpServer) -> Result<(Vec<McpTool>, Vec<McpResource>)> {
        let tools_val = self.request("tools/list", json!({})).await.unwrap_or_else(|_| json!({}));
        let tools = tools_val["tools"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| {
                        let name = t["name"].as_str()?.to_string();
                        Some(McpTool {
                            server_id: server.id.clone(),
                            server_name: server.name.clone(),
                            name,
                            description: t["description"].as_str().unwrap_or("").to_string(),
                            input_schema: t
                                .get("inputSchema")
                                .cloned()
                                .unwrap_or_else(|| json!({"type": "object", "properties": {}})),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let res_val = self.request("resources/list", json!({})).await.unwrap_or_else(|_| json!({}));
        let resources = res_val["resources"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|r| {
                        Some(McpResource {
                            uri: r["uri"].as_str()?.to_string(),
                            name: r["name"].as_str().unwrap_or("").to_string(),
                            description: r["description"].as_str().map(String::from),
                            mime_type: r["mimeType"].as_str().map(String::from),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok((tools, resources))
    }

    async fn call_tool(&mut self, name: &str, arguments: Value) -> Result<Value> {
        let args = if arguments.is_object() { arguments } else { json!({}) };
        self.request("tools/call", json!({ "name": name, "arguments": args })).await
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        match self {
            McpSession::Stdio(s) => s.request(method, params).await,
            McpSession::Http(h) => h.request(method, params).await,
        }
    }

    async fn close(self) {
        if let McpSession::Stdio(mut s) = self {
            drop(s.stdin);
            let _ = timeout(Duration::from_millis(400), s.child.wait()).await;
            let _ = s.child.kill().await;
        }
    }
}

impl StdioSession {
    async fn connect(server: &McpServer) -> Result<Self> {
        let mut cmd = Command::new(&server.command);
        cmd.args(&server.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        for (k, v) in &server.env {
            cmd.env(k, v);
        }
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child =
            cmd.spawn().map_err(|e| Error::Network(format!("启动 Stdio MCP 服务失败：{e}")))?;
        let stdin =
            child.stdin.take().ok_or_else(|| Error::Network("无法打开 MCP stdin 管道".into()))?;
        let stdout =
            child.stdout.take().ok_or_else(|| Error::Network("无法打开 MCP stdout 管道".into()))?;
        let mut sess = Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            next_id: 1,
            server_name: server.name.clone(),
            server_version: String::new(),
            protocol_version: MCP_PROTOCOL_VERSION.into(),
        };
        let init = sess
            .request(
                "initialize",
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": { "name": "BottreasBrowser", "version": env!("CARGO_PKG_VERSION") }
                }),
            )
            .await?;
        if let Some(n) = init["serverInfo"]["name"].as_str() {
            sess.server_name = n.into();
        }
        if let Some(v) = init["serverInfo"]["version"].as_str() {
            sess.server_version = v.into();
        }
        if let Some(p) = init["protocolVersion"].as_str() {
            sess.protocol_version = p.into();
        }
        sess.notify("notifications/initialized", json!({})).await?;
        Ok(sess)
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        let mut line = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        }))
        .map_err(|e| Error::Invalid(e.to_string()))?;
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| Error::Network(format!("发送 MCP 通知失败：{e}")))?;
        self.stdin.flush().await.map_err(|e| Error::Network(format!("刷新 MCP 管道失败：{e}")))?;
        Ok(())
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let mut line = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
        .map_err(|e| Error::Invalid(e.to_string()))?;
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| Error::Network(format!("写入 MCP 请求失败：{e}")))?;
        self.stdin.flush().await.map_err(|e| Error::Network(format!("刷新 MCP 管道失败：{e}")))?;

        timeout(MCP_TIMEOUT, async {
            let mut buf = String::new();
            loop {
                buf.clear();
                let n = self
                    .stdout
                    .read_line(&mut buf)
                    .await
                    .map_err(|e| Error::Network(format!("读取 MCP 响应失败：{e}")))?;
                if n == 0 {
                    return Err(Error::Network("MCP 服务进程已提前关闭输出流".into()));
                }
                let trimmed = buf.trim();
                if trimmed.is_empty() || !trimmed.starts_with('{') {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else { continue };
                if val.get("id").and_then(|v| v.as_u64()) != Some(id) {
                    continue;
                }
                if let Some(err) = val.get("error") {
                    let msg = err["message"].as_str().unwrap_or("MCP 返回错误");
                    return Err(Error::Network(format!("MCP 错误：{msg}")));
                }
                return Ok(val.get("result").cloned().unwrap_or(Value::Null));
            }
        })
        .await
        .map_err(|_| Error::Network(format!("MCP 请求 {method} 超时")))?
    }
}

impl HttpSession {
    async fn connect(server: &McpServer, auth_token: Option<&str>) -> Result<Self> {
        let client = Client::builder()
            .timeout(MCP_TIMEOUT)
            .build()
            .map_err(|e| Error::Network(format!("初始化 MCP HTTP 客户端失败：{e}")))?;
        let mut sess = Self {
            client,
            url: server.url.clone(),
            auth_token: auth_token.map(String::from),
            session_id: None,
            next_id: 1,
            server_name: server.name.clone(),
            server_version: String::new(),
            protocol_version: MCP_PROTOCOL_VERSION.into(),
        };
        let init = sess
            .request(
                "initialize",
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": { "name": "BottreasBrowser", "version": env!("CARGO_PKG_VERSION") }
                }),
            )
            .await?;
        if let Some(n) = init["serverInfo"]["name"].as_str() {
            sess.server_name = n.into();
        }
        if let Some(v) = init["serverInfo"]["version"].as_str() {
            sess.server_version = v.into();
        }
        if let Some(p) = init["protocolVersion"].as_str() {
            sess.protocol_version = p.into();
        }
        let _ = sess.notify("notifications/initialized", json!({})).await;
        Ok(sess)
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        let mut req = self
            .client
            .post(&self.url)
            .header("Accept", "application/json, text/event-stream")
            .json(&json!({
                "jsonrpc": "2.0",
                "method": method,
                "params": params,
            }));
        if let Some(tok) = &self.auth_token {
            req = req.bearer_auth(tok);
        }
        if let Some(sid) = &self.session_id {
            req = req.header("Mcp-Session-Id", sid);
        }
        let _ = req.send().await;
        Ok(())
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let mut req = self
            .client
            .post(&self.url)
            .header("Accept", "application/json, text/event-stream")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params,
            }));
        if let Some(tok) = &self.auth_token {
            req = req.bearer_auth(tok);
        }
        if let Some(sid) = &self.session_id {
            req = req.header("Mcp-Session-Id", sid);
        }
        let resp =
            req.send().await.map_err(|e| Error::Network(format!("请求 HTTP MCP 服务失败：{e}")))?;
        if let Some(sid) = resp.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
            self.session_id = Some(sid.to_string());
        }
        let status = resp.status();
        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let text = resp
            .text()
            .await
            .map_err(|e| Error::Network(format!("读取 HTTP MCP 响应失败：{e}")))?;
        if !status.is_success() {
            return Err(Error::Network(format!("HTTP MCP 返回状态 {status}：{text}")));
        }
        let val = parse_jsonrpc_body(&text, content_type.contains("text/event-stream"), id)?;
        if let Some(err) = val.get("error") {
            let msg = err["message"].as_str().unwrap_or("MCP 返回错误");
            return Err(Error::Network(format!("MCP 错误：{msg}")));
        }
        Ok(val.get("result").cloned().unwrap_or(Value::Null))
    }
}

fn parse_jsonrpc_body(text: &str, is_sse: bool, expected_id: u64) -> Result<Value> {
    if !is_sse && text.trim_start().starts_with('{') {
        return serde_json::from_str(text)
            .map_err(|e| Error::Network(format!("解析 MCP JSON 响应失败：{e}")));
    }
    let mut last: Option<Value> = None;
    for line in text.lines() {
        if let Some(payload) = line.strip_prefix("data:") {
            let trimmed = payload.trim();
            if trimmed.is_empty() || trimmed == "[DONE]" {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                if v.get("id").and_then(|x| x.as_u64()) == Some(expected_id) {
                    return Ok(v);
                }
                last = Some(v);
            }
        }
    }
    last.ok_or_else(|| Error::Network("HTTP MCP SSE 响应中未找到有效 JSON-RPC 消息".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemoryStore;
    use axum::{Router, routing::post};

    #[tokio::test]
    async fn http_sse_mcp_client_discovers_and_calls_tools() {
        let app = Router::new().route(
            "/mcp",
            post(|headers: axum::http::HeaderMap, axum::Json(req): axum::Json<Value>| async move {
                assert_eq!(
                    headers.get("authorization").and_then(|v| v.to_str().ok()),
                    Some("Bearer secret-mcp-tok")
                );
                let id = req["id"].clone();
                let method = req["method"].as_str().unwrap_or("");
                let result = match method {
                    "initialize" => json!({
                        "protocolVersion": "2024-11-05",
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": "MockHttpMcp", "version": "1.0.0" }
                    }),
                    "tools/list" => json!({
                        "tools": [{
                            "name": "echo_text",
                            "description": "Echo input text",
                            "inputSchema": {
                                "type": "object",
                                "properties": { "msg": { "type": "string" } },
                                "required": ["msg"]
                            }
                        }]
                    }),
                    "resources/list" => json!({ "resources": [] }),
                    "tools/call" => {
                        let msg = req["params"]["arguments"]["msg"].as_str().unwrap_or("");
                        json!({ "content": [{ "type": "text", "text": format!("echo:{msg}") }] })
                    }
                    _ => json!({}),
                };
                let sse = format!(
                    "event: message\ndata: {}\n\n",
                    json!({"jsonrpc": "2.0", "id": id, "result": result})
                );
                ([("content-type", "text/event-stream"), ("mcp-session-id", "sess-42")], sse)
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("mcp.db")).unwrap();
        let secrets = MemoryStore::default();
        let saved = save_server(
            &store,
            &secrets,
            None,
            &McpServerInput {
                name: "本地 HTTP MCP".into(),
                transport: McpTransport::Http,
                command: String::new(),
                args: vec![],
                env: BTreeMap::new(),
                url: format!("http://127.0.0.1:{port}/mcp"),
                enabled: true,
                auth_token: Some("secret-mcp-tok".into()),
            },
        )
        .unwrap();
        assert!(saved.has_auth_token);

        let disc = discover_server(&store, &secrets, &saved.id).await.unwrap();
        assert_eq!(disc.server_info_name, "MockHttpMcp");
        assert_eq!(disc.tools.len(), 1);
        assert_eq!(disc.tools[0].name, "echo_text");

        let call = call_tool(&store, &secrets, &saved.id, "echo_text", json!({"msg": "hello"}))
            .await
            .unwrap();
        assert!(!call.is_error);
        assert_eq!(call.content, "echo:hello");

        server_task.abort();
    }

    #[tokio::test]
    async fn stdio_mcp_client_discovers_and_calls_tools() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("mock_mcp.py");
        std::fs::write(
            &script,
            r#"import json, sys
for line in sys.stdin:
    req = json.loads(line)
    if "id" not in req:
        continue
    m = req.get("method")
    if m == "initialize":
        res = {"protocolVersion": "2024-11-05", "capabilities": {"tools": {}}, "serverInfo": {"name": "MockStdioMcp", "version": "0.1"}}
    elif m == "tools/list":
        res = {"tools": [{"name": "add", "description": "Add two numbers", "inputSchema": {"type": "object", "properties": {"a": {"type": "number"}, "b": {"type": "number"}}}}]}
    elif m == "resources/list":
        res = {"resources": []}
    elif m == "tools/call":
        a = req["params"]["arguments"].get("a", 0)
        b = req["params"]["arguments"].get("b", 0)
        res = {"content": [{"type": "text", "text": str(a + b)}]}
    else:
        res = {}
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": req["id"], "result": res}) + "\n")
    sys.stdout.flush()
"#,
        )
        .unwrap();

        let store = Store::open(&dir.path().join("mcp.db")).unwrap();
        let secrets = MemoryStore::default();
        let py = if cfg!(windows) { "python" } else { "python3" };
        let saved = save_server(
            &store,
            &secrets,
            None,
            &McpServerInput {
                name: "本地 Stdio MCP".into(),
                transport: McpTransport::Stdio,
                command: py.into(),
                args: vec![script.to_string_lossy().into_owned()],
                env: BTreeMap::new(),
                url: String::new(),
                enabled: true,
                auth_token: None,
            },
        )
        .unwrap();

        let disc = discover_server(&store, &secrets, &saved.id).await.unwrap();
        assert_eq!(disc.server_info_name, "MockStdioMcp");
        assert_eq!(disc.tools.len(), 1);
        assert_eq!(disc.tools[0].name, "add");

        let call =
            call_tool(&store, &secrets, &saved.id, "add", json!({"a": 19, "b": 23})).await.unwrap();
        assert_eq!(call.content, "42");
    }
}
