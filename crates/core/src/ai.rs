//! 第三阶段：OpenAI 兼容 AI 配置（API Key 仅存系统钥匙串）、本机桥接请求与内置 MV3 侧栏扩展解包。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::secrets::SecretStore;
use crate::store::Store;
use crate::{Error, Result};

const AI_ENABLED_KEY: &str = "ai_enabled";
const AI_BASE_URL_KEY: &str = "ai_base_url";
const AI_MODEL_KEY: &str = "ai_model";
const AI_SYSTEM_PROMPT_KEY: &str = "ai_system_prompt";
pub const AI_API_KEY_SECRET: &str = "ai:api_key";

pub const DEFAULT_AI_BASE_URL: &str = "https://api.openai.com/v1";
pub const DEFAULT_AI_MODEL: &str = "gpt-4o-mini";
pub const DEFAULT_AI_SYSTEM_PROMPT: &str = "你是 BottreasBrowser 内置的 AI 助手，请使用简洁准确的中文回答用户关于当前网页的问题或协助完成网页操作。";

const EXT_MANIFEST: &str = include_str!("../assets/ai-sidebar/manifest.json");
const EXT_BACKGROUND: &str = include_str!("../assets/ai-sidebar/background.js");
const EXT_HTML: &str = include_str!("../assets/ai-sidebar/sidepanel.html");
const EXT_CSS: &str = include_str!("../assets/ai-sidebar/sidepanel.css");
const EXT_JS: &str = include_str!("../assets/ai-sidebar/sidepanel.js");

/// 给界面和扩展看的只读 AI 配置（永不返回明文 API Key）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiConfigView {
    pub enabled: bool,
    pub base_url: String,
    pub model: String,
    pub system_prompt: String,
    pub has_api_key: bool,
}

/// 界面提交的 AI 配置。`api_key` 只写不回显：`None` 不改，`Some("")` 清除。
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiConfigInput {
    pub enabled: bool,
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub system_prompt: String,
    #[serde(default, skip_serializing)]
    pub api_key: Option<String>,
}

impl std::fmt::Debug for AiConfigInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "AiConfigInput(enabled={}, base_url={}, model={}, has_new_key={})",
            self.enabled,
            self.base_url,
            self.model,
            self.api_key.as_deref().is_some_and(|k| !k.is_empty())
        )
    }
}

impl AiConfigInput {
    pub fn validate(&self) -> Result<()> {
        let url = self.base_url.trim();
        let valid_url =
            reqwest::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https"));
        if !valid_url {
            return Err(Error::Invalid("AI 接口地址只支持 http 和 https".into()));
        }
        if self.model.trim().is_empty() || self.model.len() > 128 {
            return Err(Error::Invalid("模型名称不能为空且不能超过 128 字符".into()));
        }
        if self.system_prompt.len() > 4000 {
            return Err(Error::Invalid("系统提示词不能超过 4000 字符".into()));
        }
        if let Some(key) = &self.api_key
            && key.len() > 512
        {
            return Err(Error::Invalid("API Key 不能超过 512 字符".into()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiTestResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub reply: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChatRequest {
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolCallTrace {
    pub server_name: String,
    pub tool_name: String,
    pub is_error: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatReply {
    pub content: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_traces: Vec<ToolCallTrace>,
}

pub fn load_config(store: &Store, secrets: &dyn SecretStore) -> Result<AiConfigView> {
    let enabled = store.setting(AI_ENABLED_KEY)?.as_deref() == Some("true");
    let base_url = store.setting(AI_BASE_URL_KEY)?.unwrap_or_else(|| DEFAULT_AI_BASE_URL.into());
    let model = store.setting(AI_MODEL_KEY)?.unwrap_or_else(|| DEFAULT_AI_MODEL.into());
    let system_prompt =
        store.setting(AI_SYSTEM_PROMPT_KEY)?.unwrap_or_else(|| DEFAULT_AI_SYSTEM_PROMPT.into());
    let has_api_key = secrets.get(AI_API_KEY_SECRET)?.is_some_and(|k| !k.is_empty());
    Ok(AiConfigView { enabled, base_url, model, system_prompt, has_api_key })
}

pub fn save_config(
    store: &Store,
    secrets: &dyn SecretStore,
    input: &AiConfigInput,
) -> Result<AiConfigView> {
    input.validate()?;
    match input.api_key.as_deref() {
        None => {}
        Some("") => secrets.delete(AI_API_KEY_SECRET)?,
        Some(key) => secrets.set(AI_API_KEY_SECRET, key.trim())?,
    }
    store.set_setting(AI_ENABLED_KEY, if input.enabled { "true" } else { "false" })?;
    store.set_setting(AI_BASE_URL_KEY, input.base_url.trim().trim_end_matches('/'))?;
    store.set_setting(AI_MODEL_KEY, input.model.trim())?;
    let prompt = input.system_prompt.trim();
    if prompt.is_empty() {
        store.delete_setting(AI_SYSTEM_PROMPT_KEY)?;
    } else {
        store.set_setting(AI_SYSTEM_PROMPT_KEY, prompt)?;
    }
    load_config(store, secrets)
}

fn endpoint_url(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    if base.ends_with("/chat/completions") {
        base.to_string()
    } else {
        format!("{base}/chat/completions")
    }
}

/// 发起 OpenAI 兼容 `/chat/completions` 请求。
pub async fn complete(
    base_url: &str,
    model: &str,
    api_key: Option<&str>,
    system_prompt: &str,
    req: &ChatRequest,
) -> Result<ChatReply> {
    if req.messages.is_empty() {
        return Err(Error::Invalid("消息列表不能为空".into()));
    }
    let client = Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| Error::Network(format!("初始化 HTTP 客户端失败：{e}")))?;

    let mut messages = Vec::with_capacity(req.messages.len() + 1);
    if !system_prompt.trim().is_empty() {
        messages.push(json!({"role": "system", "content": system_prompt.trim()}));
    }
    for msg in &req.messages {
        if matches!(msg.role.as_str(), "user" | "assistant" | "system") {
            messages.push(json!({"role": msg.role, "content": msg.content}));
        }
    }
    let mut payload = json!({
        "model": model.trim(),
        "messages": messages,
        "stream": false,
    });
    if let Some(t) = req.temperature {
        payload["temperature"] = json!(t);
    }
    if let Some(m) = req.max_tokens {
        payload["max_tokens"] = json!(m);
    }

    let mut http_req = client.post(endpoint_url(base_url)).json(&payload);
    if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
        http_req = http_req.bearer_auth(key);
    }

    let resp =
        http_req.send().await.map_err(|e| Error::Network(format!("请求模型接口失败：{e}")))?;
    let status = resp.status();
    let body: Value = resp
        .json()
        .await
        .map_err(|e| Error::Network(format!("模型返回格式异常（HTTP {status}）：{e}")))?;
    if !status.is_success() {
        let msg = body["error"]["message"]
            .as_str()
            .or_else(|| body["message"].as_str())
            .unwrap_or("上游模型返回错误");
        return Err(Error::Network(format!("模型接口返回 {status}：{msg}")));
    }
    let content = body["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| Error::Network("模型响应中缺少 choices[0].message.content".into()))?
        .to_string();
    let returned_model = body["model"].as_str().unwrap_or(model).to_string();
    Ok(ChatReply { content, model: returned_model, tool_traces: vec![] })
}

/// 结合所有已启用的通用 MCP Server 工具执行带 Function Calling 循环的对话。
pub async fn complete_with_mcp(
    store: &Store,
    secrets: &dyn SecretStore,
    base_url: &str,
    model: &str,
    api_key: Option<&str>,
    system_prompt: &str,
    req: &ChatRequest,
) -> Result<ChatReply> {
    if req.messages.is_empty() {
        return Err(Error::Invalid("消息列表不能为空".into()));
    }
    let mcp_tools = crate::mcp::list_enabled_tools(store, secrets).await.unwrap_or_default();
    if mcp_tools.is_empty() {
        return complete(base_url, model, api_key, system_prompt, req).await;
    }

    let client = Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| Error::Network(format!("初始化 HTTP 客户端失败：{e}")))?;

    let mut messages = Vec::with_capacity(req.messages.len() + 1);
    if !system_prompt.trim().is_empty() {
        messages.push(json!({"role": "system", "content": system_prompt.trim()}));
    }
    for msg in &req.messages {
        if matches!(msg.role.as_str(), "user" | "assistant" | "system") {
            messages.push(json!({"role": msg.role, "content": msg.content}));
        }
    }

    let mut tool_map = std::collections::HashMap::new();
    let mut openai_tools = Vec::with_capacity(mcp_tools.len());
    for (idx, t) in mcp_tools.iter().enumerate() {
        let fn_name = crate::mcp::openai_tool_name(idx, &t.name);
        tool_map.insert(fn_name.clone(), t.clone());
        openai_tools.push(json!({
            "type": "function",
            "function": {
                "name": fn_name,
                "description": format!("[MCP:{}] {}", t.server_name, t.description),
                "parameters": t.input_schema,
            }
        }));
    }

    let mut traces = Vec::new();
    for _round in 0..6 {
        let mut payload = json!({
            "model": model.trim(),
            "messages": messages,
            "tools": openai_tools,
            "stream": false,
        });
        if let Some(t) = req.temperature {
            payload["temperature"] = json!(t);
        }
        if let Some(m) = req.max_tokens {
            payload["max_tokens"] = json!(m);
        }
        let mut http_req = client.post(endpoint_url(base_url)).json(&payload);
        if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
            http_req = http_req.bearer_auth(key);
        }
        let resp =
            http_req.send().await.map_err(|e| Error::Network(format!("请求模型接口失败：{e}")))?;
        let status = resp.status();
        let body: Value = resp
            .json()
            .await
            .map_err(|e| Error::Network(format!("模型返回格式异常（HTTP {status}）：{e}")))?;
        if !status.is_success() {
            let msg = body["error"]["message"]
                .as_str()
                .or_else(|| body["message"].as_str())
                .unwrap_or("上游模型返回错误");
            return Err(Error::Network(format!("模型接口返回 {status}：{msg}")));
        }

        let msg_obj = &body["choices"][0]["message"];
        let returned_model = body["model"].as_str().unwrap_or(model).to_string();
        let tool_calls = msg_obj["tool_calls"].as_array().cloned().unwrap_or_default();
        if tool_calls.is_empty() {
            let content = msg_obj["content"].as_str().unwrap_or("").to_string();
            return Ok(ChatReply { content, model: returned_model, tool_traces: traces });
        }

        messages.push(msg_obj.clone());
        for tc in tool_calls {
            let call_id = tc["id"].as_str().unwrap_or("call").to_string();
            let fn_name = tc["function"]["name"].as_str().unwrap_or("");
            let args_str = tc["function"]["arguments"].as_str().unwrap_or("{}");
            let args_val: Value = serde_json::from_str(args_str).unwrap_or_else(|_| json!({}));
            let tool_output = if let Some(target) = tool_map.get(fn_name) {
                match crate::mcp::call_tool(
                    store,
                    secrets,
                    &target.server_id,
                    &target.name,
                    args_val,
                )
                .await
                {
                    Ok(res) => {
                        traces.push(ToolCallTrace {
                            server_name: target.server_name.clone(),
                            tool_name: target.name.clone(),
                            is_error: res.is_error,
                        });
                        res.content
                    }
                    Err(e) => {
                        traces.push(ToolCallTrace {
                            server_name: target.server_name.clone(),
                            tool_name: target.name.clone(),
                            is_error: true,
                        });
                        format!("MCP 工具调用失败：{e}")
                    }
                }
            } else {
                format!("未知工具：{fn_name}")
            };
            messages.push(json!({
                "role": "tool",
                "tool_call_id": call_id,
                "content": tool_output,
            }));
        }
    }

    Err(Error::Network("MCP 工具调用超过最大轮次（6 轮）".into()))
}

/// 测试尚未保存的 AI 配置连通性（不落库、不改钥匙串）。
pub async fn test_connection(
    store: &Store,
    secrets: &dyn SecretStore,
    input: &AiConfigInput,
) -> Result<AiTestResult> {
    input.validate()?;
    let saved_key = secrets.get(AI_API_KEY_SECRET)?;
    let _ = store; // 保持签名一致，便于未来扩展代理或自定义超时。
    let effective_key = match input.api_key.as_deref() {
        None => saved_key.as_deref(),
        Some("") => None,
        Some(key) => Some(key),
    };
    let start = Instant::now();
    let reply = complete(
        &input.base_url,
        &input.model,
        effective_key,
        "",
        &ChatRequest {
            messages: vec![ChatMessage { role: "user".into(), content: "请只回复 OK".into() }],
            temperature: Some(0.0),
            max_tokens: Some(16),
        },
    )
    .await?;
    Ok(AiTestResult {
        ok: true,
        latency_ms: start.elapsed().as_millis() as u64,
        reply: reply.content.trim().chars().take(120).collect(),
    })
}

/// 将内置 MV3 AI 侧栏扩展解包到 `<env_dir>/bottreas-ai-ext/` 并写入该环境专属桥接地址。
pub fn write_extension(env_dir: &Path, bridge_url: &str, env_name: &str) -> Result<PathBuf> {
    let ext_dir = env_dir.join("bottreas-ai-ext");
    std::fs::create_dir_all(&ext_dir)?;
    std::fs::write(ext_dir.join("manifest.json"), EXT_MANIFEST)?;
    std::fs::write(ext_dir.join("background.js"), EXT_BACKGROUND)?;
    std::fs::write(ext_dir.join("sidepanel.html"), EXT_HTML)?;
    std::fs::write(ext_dir.join("sidepanel.css"), EXT_CSS)?;
    std::fs::write(ext_dir.join("sidepanel.js"), EXT_JS)?;
    let cfg = json!({
        "bridge_url": bridge_url.trim_end_matches('/'),
        "env_name": env_name,
    });
    std::fs::write(ext_dir.join("config.json"), serde_json::to_vec_pretty(&cfg).unwrap())?;
    Ok(ext_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemoryStore;

    #[test]
    fn config_roundtrip_keeps_api_key_in_secret_store_only() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("db.sqlite")).unwrap();
        let secrets = MemoryStore::default();

        let initial = load_config(&store, &secrets).unwrap();
        assert!(!initial.enabled);
        assert!(!initial.has_api_key);

        let input = AiConfigInput {
            enabled: true,
            base_url: "https://api.deepseek.com/v1/".into(),
            model: "deepseek-chat".into(),
            system_prompt: "简洁回答".into(),
            api_key: Some("sk-secret-value-123".into()),
        };
        let saved = save_config(&store, &secrets, &input).unwrap();
        assert!(saved.enabled);
        assert_eq!(saved.base_url, "https://api.deepseek.com/v1");
        assert_eq!(saved.model, "deepseek-chat");
        assert!(saved.has_api_key);
        // Debug 与 JSON 中均不含明文密钥。
        assert!(!format!("{input:?}").contains("sk-secret-value-123"));
        assert!(!serde_json::to_string(&saved).unwrap().contains("sk-secret-value-123"));
        assert_eq!(secrets.get(AI_API_KEY_SECRET).unwrap().as_deref(), Some("sk-secret-value-123"));

        // 省略 api_key 时保留旧密钥；传空字符串时清除。
        let keep = AiConfigInput { api_key: None, ..input.clone() };
        assert!(save_config(&store, &secrets, &keep).unwrap().has_api_key);
        let clear = AiConfigInput { api_key: Some(String::new()), ..input };
        assert!(!save_config(&store, &secrets, &clear).unwrap().has_api_key);
    }

    #[test]
    fn write_extension_creates_valid_mv3_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let ext = write_extension(dir.path(), "http://127.0.0.1:12345/sec/", "测试环境").unwrap();
        let manifest: Value =
            serde_json::from_str(&std::fs::read_to_string(ext.join("manifest.json")).unwrap())
                .unwrap();
        assert_eq!(manifest["manifest_version"], 3);
        assert_eq!(manifest["side_panel"]["default_path"], "sidepanel.html");
        let cfg: Value =
            serde_json::from_str(&std::fs::read_to_string(ext.join("config.json")).unwrap())
                .unwrap();
        assert_eq!(cfg["bridge_url"], "http://127.0.0.1:12345/sec");
        assert_eq!(cfg["env_name"], "测试环境");
    }
}
