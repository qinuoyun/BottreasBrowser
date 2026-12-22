# Bottreas 浏览器第三阶段：原生 Side Panel AI 侧栏设计

日期：2026-12-21

## 1. 目标

在每个 Bottreas 浏览器环境窗口内提供原生的 **Chrome Side Panel AI 侧栏**，支持：
- **总结当前网页**（一键提取标题、URL、正文结构并流式总结）；
- **基于当前网页的多轮问答**；
- **AI 操作当前网页**（读取页面可交互元素清单，执行点击、输入、滚动、导航等动作，实时展示操作步骤并支持随时中止）。

## 2. 安全与隔离架构

```
Chromium 环境窗口（隔离 profile）
  └─ 内置 MV3 扩展（Bottreas AI 侧栏，Side Panel）
       ├─ chrome.scripting / chrome.tabs（仅限当前窗口标签页）
       └─ fetch http://127.0.0.1:<home_port>/<secret>/ai/*
            ▲ （每个环境独立随机端口 + 随机路径 secret，拒绝网页跨源访问）
            │
Rust 主控核心（bottreas-core）
  ├─ AiService（OpenAI 兼容 /chat/completions 流式代理）
  └─ API Key 仅存系统钥匙串（key: "ai:api_key"），永不暴露给浏览器扩展或网页
```

### 核心安全原则
1. **API Key 不进浏览器**：浏览器内置扩展只向主控环境的本机 `Home` 服务发起请求，由 Rust 主控携带系统钥匙串中的 API Key 请求上游 OpenAI 兼容模型接口。
2. **环境隔离**：每个运行中的环境复用各自的 `Home` 随机端口与随机路径密钥（校验 `Origin` 只允许 `chrome-extension://` 且携带有效路径 secret），普通网页无法访问 AI 接口。
3. **无明文泄露**：API Key 遵循与代理密码相同的只写不回显规则，不进数据库、日志、JSON 响应与 Debug 输出。

## 3. 模型配置（OpenAI 兼容）

存储在 SQLite `settings` 表（API Key 存系统钥匙串 `ai:api_key`）：

| 字段 | 说明 |
|---|---|
| `enabled` | 是否启用浏览器内置 AI 侧栏（默认 `false`，配置并开启后自动随环境加载） |
| `base_url` | OpenAI 兼容 API 基础地址（如 `https://api.openai.com/v1`、`https://ark.cn-beijing.volces.com/api/v3`、`https://api.deepseek.com/v1`、`http://127.0.0.1:11434/v1`） |
| `model` | 模型名称（如 `gpt-4o-mini`、`deepseek-chat`、`doubao-seed-1-6`、`qwen2.5`） |
| `system_prompt` | 可选自定义系统提示词 |
| `has_api_key` | 只读布尔值，表示钥匙串中是否已配置 API Key |

提供 Tauri 命令（同步登记在 `apps/desktop/COMMANDS.md`）：
- `ai_config_get` → `AiConfigView`
- `ai_config_set(input: AiConfigInput)` → `AiConfigView`
- `ai_config_test(input: AiConfigInput)` → `AiTestResult`（向目标端点发最小探测请求验证连通性与鉴权）

## 4. 浏览器内置 MV3 Side Panel 扩展

源码位于 `crates/core/assets/ai-sidebar/`，编译时通过 `include_str!` 嵌入 `bottreas-core`，环境启动且 `ai.enabled == true` 时解出到 `<env_dir>/bottreas-ai-ext/`（写入当前环境专属的 `bridge_url` 配置），并通过 `--load-extension=<dir>` 加载：

- `manifest.json`：Manifest V3，`permissions: ["sidePanel", "tabs", "activeTab", "scripting"]`，`host_permissions: ["http://127.0.0.1/*", "<all_urls>"]`，点击工具栏图标即打开原生 Side Panel。
- `background.js`：设置 `setPanelBehavior({ openPanelOnActionClick: true })`。
- `sidepanel.html` / `sidepanel.css` / `sidepanel.js`：
  - 适配浅色/深色系统主题，内置快捷操作按钮：“总结当前页”、“提取要点”、“网页操作模式”；
  - 提取当前活动标签页的文本内容与可交互元素索引（`[data-bottreas-ai-id]`）；
  - 支持多轮对话、流式/完整回复展示、操作计划执行循环（`click`、`type`、`scroll`、`navigate`、`wait`），每步展示操作卡片并允许用户随时点击“停止”。
