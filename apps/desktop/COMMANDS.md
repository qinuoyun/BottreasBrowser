# Tauri 命令和事件约定

界面只通过这里列出的命令和事件访问主控核心。类型定义在 [`src/platform/types.ts`](src/platform/types.ts)，调用代码在 [`src/platform/tauri.ts`](src/platform/tauri.ts)。`src/platform/tauri.test.ts` 会检查本文档与代码中的命令名一致。

没有标注“待补”的命令都能直接对应 `crates/core` 计划里的方法。

## 总则

- 参数是一个对象，键就是表里的参数名，都是单个单词，不涉及 Tauri 的驼峰转换。
- 数据字段用 `snake_case`，时间是毫秒时间戳，可为空的字段传 `null`，不省略（代理的 `password` 除外）。
- 命令都是异步的。`env_start`、`env_stop`、`proxy_check`、`kernel_install` 可能持续几十秒，不能占住主线程。
- 失败时命令返回 `Err`，序列化成：

  ```json
  { "code": "proxy_auth", "message": "代理用户名或密码不正确" }
  ```

  `code` 来自 `Error::code()`，`message` 来自 `Error` 的 `Display`。界面直接显示 `message`，所以它必须是给用户看的中文，不能含密码、令牌或 CDP 票据。注意和本机 HTTP API 不同：这里外面没有 `error` 那一层。

## 环境

| 命令 | 参数 | 返回 | 核心方法 | 可能的错误 |
|---|---|---|---|---|
| `env_list` | `filter: { deleted: boolean }` | `EnvView[]` | `Manager::environments` | |
| `env_create` | `input: EnvInput` | `EnvView` | `Manager::create_environment` | `invalid`、`not_found` |
| `env_update` | `id`、`input: EnvInput` | `EnvView` | `Manager::update_environment` | `invalid`、`not_found` |
| `env_start` | `id` | `null` | `Manager::start` | `conflict`、`proxy_*`、`browser`、`kernel_missing`、`kernel_corrupt`、`secret`、`io` |
| `env_stop` | `id` | `null` | `Manager::stop` | `conflict`、`not_found` |
| `env_trash` | `id` | `null` | `Manager::trash` | `conflict`、`not_found` |
| `env_restore` | `id` | `null` | `Manager::restore` | `not_found` |
| `env_purge` | `id` | `null` | `Manager::purge` | `conflict`、`not_found`、`io` |
| `env_overview` | `id` | `Overview \| null` | `Manager::overview` | `not_found` |
| `env_batch_create` | `input: BatchCreateInput` | `Environment[]` | `Manager::batch_create_environments` | `invalid` |
| `env_clone` | `id`、`name` | `Environment` | `Manager::clone_environment` | `not_found` |
| `env_reset_fingerprint` | `id`、`os` | `Environment` | `Manager::reset_environment_fingerprint` | `conflict`、`not_found` |
| `env_set_starred` | `id`、`starred` | `Environment` | `Manager::set_starred` | `not_found` |
| `env_batch_proxy` | `ids`、`proxy` | `number` | `Manager::batch_set_proxy` | `not_found` |
| `env_batch_group` | `ids`、`group` | `number` | `Manager::batch_set_group` | `not_found` |
| `env_batch_tags` | `ids`、`tags` | `number` | `Manager::batch_add_tags` | |
| `env_export_csv` | 无 | `string` | `Manager::export_environments_csv` | |
| `env_import_csv` | `csv` | `CsvImportReport` | `Manager::import_environments_csv` | `invalid` |
| `env_csv_template` | 无 | `string` | `bulk::CSV_TEMPLATE` | |
| `env_cookies_export` | `id` | `unknown[]` | `Manager::export_cookies` | `conflict`、`browser` |
| `env_cookies_import` | `id`、`cookies` | `number` | `Manager::import_cookies` | `conflict`、`browser` |
| `env_broadcast_url` | `url`、`ids` | `number` | `Manager::broadcast_open_url` | `invalid` |
| `windows_tile` | `options`、`ids` | `number` | `Manager::tile_windows` | |

## 账号与 2FA 加密库

| 命令 | 参数 | 返回 | 核心方法 | 可能的错误 |
|---|---|---|---|---|
| `account_list` | `env` | `AccountEntry[]` | `Manager::list_accounts` | `not_found` |
| `account_create` | `env`、`input: AccountInput` | `AccountEntry` | `Manager::create_account` | `invalid`、`not_found`、`secret` |
| `account_delete` | `id` | `null` | `Manager::delete_account` | `not_found` |
| `account_password` | `id` | `string \| null` | `Manager::account_password` | `not_found`、`secret` |
| `account_totp` | `id` | `TotpCode` | `Manager::account_totp` | `not_found`、`invalid`、`secret` |

- `filter` 就是 `EnvFilter`，界面只传 `deleted`，其余筛选在本地完成。`EnvFilter` 的 `group_id`、`tag` 是 `Option`，缺省即可。
- `env_update` 是整体替换，不是局部修改。`EnvInput` 有 `deny_unknown_fields`，界面发送约定的字段（含可选 `fingerprint`）。

## 指纹

| 命令 | 参数 | 返回 | 核心方法 | 可能的错误 |
|---|---|---|---|---|
| `fingerprint_templates` | 无 | `FingerprintTemplate[]` | `fingerprint::templates` | |
| `fingerprint_generate` | `os`、`seed` | `FingerprintConfig` | `fingerprint::generate` | `invalid` |
| `fingerprint_validate` | `config: FingerprintConfig` | `ConsistencyIssue[]` | `FingerprintConfig::check_consistency` | `invalid` |
- `env_overview` 是网站在环境里读到的值，只读，每次启动时更新。从未读到过时返回 `null`。名称和写法由核心生成，界面原样显示。编辑窗口开着时，界面每次收到 `environment-changed` 都会重新读取。
- `env_start` 在环境就绪后才返回，`env_stop` 在进程退出后才返回。界面靠这一点控制并发。

`EnvView` 是平铺的一层（`env` 和 `input` 都有 `serde(flatten)`）：

```json
{
  "id": "…", "name": "店铺 A", "color": "#4F7CFF", "group_id": null, "note": "",
  "proxy_id": "…", "start_url": null, "tags": ["美国"],
  "kernel_major": 160, "created_at": 1765699200000, "last_started_at": null, "deleted_at": null,
  "state": "running",
  "proxy_error": { "kind": "connect", "detail": "连接被拒绝" },
  "restart_required": false
}
```

- `state`：`stopped`、`starting`、`running`、`stopping`、`crashed`。
- `proxy_error`：`null`、`{ "kind": "auth" }`、`{ "kind": "timeout" }`、`{ "kind": "connect", "detail": "…" }`、`{ "kind": "refused", "detail": "…" }`。

## 分组

| 命令 | 参数 | 返回 | 核心方法 | 可能的错误 |
|---|---|---|---|---|
| `group_list` | 无 | `Group[]` | `Store::groups` | |
| `group_create` | `name` | `Group` | `Store::create_group` | `invalid` |
| `group_delete` | `id` | `null` | `Store::delete_group` | `not_found` |

## 代理

| 命令 | 参数 | 返回 | 核心方法 | 可能的错误 |
|---|---|---|---|---|
| `proxy_list` | 无 | `Proxy[]` | `Store::proxies` | |
| `proxy_create` | `input: ProxyInput` | `Proxy` | `Manager::create_proxy` | `invalid`、`secret` |
| `proxy_update` | `id`、`input: ProxyInput` | `Proxy` | `Manager::update_proxy` | `invalid`、`not_found`、`secret` |
| `proxy_delete` | `id` | `null` | `Manager::delete_proxy` | `conflict`、`not_found`、`secret` |
| `proxy_check` | `id` | `CheckResult` | `Manager::check_proxy` | `proxy_*`、`not_found`、`secret` |
| `proxy_test` | `input: ProxyInput`、`id: string \| null` | `CheckResult` | `Manager::test_proxy` | `invalid`、`proxy_*`、`not_found`、`secret` |
| `proxy_sub_list` | 无 | `ProxySubscription[]` | `Manager::list_proxy_subscriptions` | |
| `proxy_sub_create` | `input: ProxySubscriptionInput` | `ProxySubscription` | `Manager::create_proxy_subscription` | `invalid` |
| `proxy_sub_delete` | `id` | `null` | `Manager::delete_proxy_subscription` | `not_found` |
| `proxy_sub_pull` | `id` | `SubscriptionPullResult` | `Manager::pull_proxy_subscription` | `not_found`、`invalid` |
| `proxy_auto_assign` | `ids` | `number` | `Manager::auto_assign_proxies` | `conflict` |

## 扩展与内置网页翻译

| 命令 | 参数 | 返回 | 核心方法 | 可能的错误 |
|---|---|---|---|---|
| `ext_list` | 无 | `ExtensionItem[]` | `Manager::list_extensions` | |
| `ext_import_local` | `path` | `ExtensionItem` | `Manager::import_extension_local` | `invalid`、`io` |
| `ext_install_cws` | `target` | `ExtensionItem` | `Manager::install_extension_cws` | `invalid`、`network` |
| `ext_set_default` | `id`、`enabled` | `ExtensionItem` | `Manager::set_extension_default` | `not_found` |
| `ext_delete` | `id` | `null` | `Manager::delete_extension` | `not_found` |
| `translator_get` | 无 | `boolean` | `Manager::translator_enabled` | |
| `translator_set` | `enabled` | `boolean` | `Manager::set_translator_enabled` | |

## RPA 自动化与跨窗口群控

| 命令 | 参数 | 返回 | 核心方法 | 可能的错误 |
|---|---|---|---|---|
| `rpa_flow_list` | 无 | `RpaFlow[]` | `Manager::list_rpa_flows` | |
| `rpa_flow_save` | `id`、`input: RpaFlowInput` | `RpaFlow` | `Manager::save_rpa_flow` | `invalid`、`not_found` |
| `rpa_flow_delete` | `id` | `null` | `Manager::delete_rpa_flow` | `not_found` |
| `rpa_flow_run` | `flow`、`env` | `RpaRunReport` | `Manager::run_rpa_flow` | `not_found`、`conflict`、`browser` |
| `rpa_schedule_list` | 无 | `RpaSchedule[]` | `Manager::list_rpa_schedules` | |
| `rpa_schedule_create` | `input: RpaScheduleInput` | `RpaSchedule` | `Manager::create_rpa_schedule` | `invalid` |
| `rpa_schedule_toggle` | `id`、`enabled` | `null` | `Manager::set_rpa_schedule_enabled` | `not_found` |
| `rpa_schedule_delete` | `id` | `null` | `Manager::delete_rpa_schedule` | `not_found` |
| `sync_status` | 无 | `SyncStatus` | `Manager::dom_sync_status` | |
| `sync_start` | `master`、`followers` | `SyncStatus` | `Manager::start_dom_sync` | `invalid`、`conflict` |
| `sync_stop` | 无 | `SyncStatus` | `Manager::stop_dom_sync` | |

## 本地加密备份与恢复

| 命令 | 参数 | 返回 | 核心方法 | 可能的错误 |
|---|---|---|---|---|
| `backup_export` | `passphrase`、`path` | `BackupSummary` | `Manager::export_encrypted_backup` | `invalid`、`io` |
| `backup_import` | `passphrase`、`path` | `BackupSummary` | `Manager::import_encrypted_backup` | `invalid`、`io` |

- `proxy_test` 检测弹窗里还没保存的内容，不写数据库，也不写钥匙串。`id` 是正在编辑的代理，新建时为 `null`；`password` 省略时用这个代理已保存的密码，`""` 表示不用密码。
- `password` 只在 `proxy_create`、`proxy_update`、`proxy_test` 的参数里出现：省略或 `null` 表示不改，`""` 表示清除。返回值里不能有这个字段，参数也不能写进日志。
- 批量导入和批量检测由界面逐个调用，没有单独的命令。
- 检测失败后 `last_check_at` 有值而 `last_exit_ip` 为 `null`，界面据此显示“检测失败”。

## 设置

| 命令 | 参数 | 返回 | 说明 | 可能的错误 |
|---|---|---|---|---|
| `settings_get` | 无 | `Settings` | 设置 `check_url`、`autostart`、`language` | |
| `settings_set_check_url` | `url: string \| null` | `Settings` | `null` 恢复默认。只接受 http 和 https。对应 `Manager::set_check_url` | `invalid` |
| `settings_set_autostart` | `enabled` | `Settings` | 跨平台开机自启（macOS LaunchAgent / Windows Run / Linux autostart） | `io`、`invalid` |
| `settings_set_language` | `lang` | `Settings` | 切换 7 国界面语言（zh-CN/zh-TW/en/ja/ko/ru/vi） | `invalid` |
| `log_open_dir` | 无 | `null` | 在访达或资源管理器中打开日志目录 | `io` |

```ts
interface Settings { check_url: string; default_check_url: string; log_dir: string }
```

## 本机 API

| 命令 | 参数 | 返回 | 说明 | 可能的错误 |
|---|---|---|---|---|
| `api_status` | 无 | `ApiStatus` | 当前配置和监听错误 | |
| `api_configure` | `enabled`、`port` | `ApiStatus` | 按新配置启停 `bottreas_api::serve` 并保存 | `invalid`、`port_in_use`、`secret` |
| `api_token` | 无 | `string` | 用户点“显示”或“复制”时才调用，对应 `Server::token` | `conflict`、`secret` |
| `api_token_rotate` | 无 | `string` | `Server::rotate_token`，旧令牌立即失效 | `conflict`、`secret` |

## AI 侧栏

| 命令 | 参数 | 返回 | 说明 | 可能的错误 |
|---|---|---|---|---|
| `ai_config_get` | 无 | `AiConfigView` | 读取 OpenAI 兼容配置（不含明文 API Key） | `secret` |
| `ai_config_set` | `input: AiConfigInput` | `AiConfigView` | 保存配置，API Key 仅写系统钥匙串 | `invalid`、`secret` |
| `ai_config_test` | `input: AiConfigInput` | `AiTestResult` | 测试尚未保存的模型连通性 | `invalid`、`network`、`secret` |

## 通用 MCP Client

| 命令 | 参数 | 返回 | 说明 | 可能的错误 |
|---|---|---|---|---|
| `mcp_server_list` | 无 | `McpServer[]` | 列出已配置的通用 MCP 服务（stdio / http，不含明文令牌） | `secret` |
| `mcp_server_save` | `id`、`input: McpServerInput` | `McpServer` | 新增或修改 MCP 服务，鉴权令牌仅存系统钥匙串 | `invalid`、`not_found`、`secret` |
| `mcp_server_toggle` | `id`、`enabled` | `McpServer` | 启用或停用指定 MCP 服务 | `not_found` |
| `mcp_server_delete` | `id` | `null` | 删除 MCP 服务及其钥匙串令牌 | `not_found` |
| `mcp_server_discover` | `id` | `McpDiscoveryResult` | 握手并发现目标 MCP 服务的工具与资源 | `not_found`、`network` |
| `mcp_tool_call` | `server`、`name`、`arguments` | `McpToolCallResult` | 调用指定 MCP 服务的任意工具 | `not_found`、`network` |
| `mcp_tools_list` | 无 | `McpTool[]` | 聚合所有已启用 MCP 服务的工具列表 | `network` |

```ts
interface ApiStatus { enabled: boolean; port: number; error: { code: string; message: string } | null }
```

- `enabled` 和 `port` 存在设置表里，应用启动时按它们开启 API。
- `api_configure` 失败时保持原来的配置和监听，不能先停掉旧的再报错。
- 启动时没能监听（例如端口被占用）时，`enabled` 仍为 `true`，原因放在 `error` 里。
- API 没开启时调用后两个命令返回 `conflict`。界面此时不显示令牌。

## 内核

下载和安装待补，依赖内核发布。目前 `kernel_status` 只报告有没有可用的内核，另外两个命令返回 `network`。

| 命令 | 参数 | 返回 | 说明 | 可能的错误 |
|---|---|---|---|---|
| `kernel_status` | 无 | `KernelStatus` | 本机状态，不联网 | |
| `kernel_check_update` | 无 | `KernelStatus` | 读取签名清单，更新 `latest` | `network`、`kernel_corrupt` |
| `kernel_install` | 无 | `KernelStatus` | 下载、验签、校验并安装 `latest`；运行中环境存在时走冷启动无侵入切换 | `disk_full`、`network`、`kernel_corrupt`、`conflict` |
| `kernel_configure` | `input: KernelUpdaterConfigInput` | `null` | 配置签名清单地址、Ed25519 公钥与限速 | `invalid` |
| `kernel_rollback` | `target` | `InstalledKernel` | 一键回退到已保留的历史内核版本 | `not_found` |
| `kernel_updater_status` | 无 | `KernelUpdateStatus` | 查看已安装版本列表、待切换版本与最新清单信息 | `invalid`、`network` |

```ts
interface KernelStatus {
  state: "ready" | "missing" | "corrupt";
  version: string | null;
  latest: string | null;                                 // 可安装的新版本，没有则为 null
  progress: { received: number; total: number } | null;  // 正在安装时有值，单位字节
}
```

升级期间 `state` 仍是 `ready`，旧内核照常可用。`disk_full` 的说明里要写明所需空间。

## 事件

| 事件 | 载荷 | 何时发送 |
|---|---|---|
| `environment-changed` | `{ "id": string }` | 转发 `Manager::subscribe` 的每条消息。接收端落后（`Lagged`）时补发一条即可，界面每次都会重读整个列表 |
| `kernel-changed` | `KernelStatus` | 内核状态或安装进度变化；进度每秒最多发 5 次 |

核心目前不会在这些时候通知：运行中代理断开、通过 HTTP API 新建或修改环境和代理。界面因此在窗口重新获得焦点时重读，并在有环境运行时每 5 秒重读一次。核心以后补上通知，界面不用改。

## 错误代码

前三行来自 `error.rs`，最后一行是本约定新增的，需要在 `Error` 里加上对应的分支。

| 代码 | 含义 |
|---|---|
| `not_found`、`conflict`、`invalid` | 找不到、当前状态不允许、输入不正确 |
| `proxy_auth`、`proxy_connect`、`proxy_timeout`、`proxy_refused` | 代理失败的四种原因 |
| `browser`、`secret`、`database`、`io` | 浏览器、系统钥匙串、数据库、文件 |
| `kernel_missing`、`kernel_corrupt`、`disk_full`、`network`、`port_in_use` | 内核缺失、内核校验失败、磁盘空间不足、下载失败、API 端口被占用 |

界面按代码判断的只有 `kernel_missing` 和 `kernel_corrupt`（引导去设置页），其余只显示说明。界面自己用 `unknown` 表示不符合格式的错误。

## 应用外壳

这些由 Rust 完成，没有对应的前端命令：

- **批量启动**：并发限制在界面里，最多 3 个同时启动，单个启动也排进同一个队列。它管不到通过 HTTP API 发起的启动。
- **关闭主窗口**：收到托盘，不销毁网页，否则正在排队的批量启动会丢失。
- **退出**：有环境在运行时用系统对话框确认，再调用 `Manager::stop_all`。不经过网页，网页无响应时也能退出。`stop_all` 会取消还在检测代理的启动（对应的 `env_start` 返回 `conflict`“启动已取消”），并等已打开的浏览器就绪后再关闭，浏览器卡死时最多约 40 秒。这期间由 Rust 显示“正在关闭”，并且不要阻塞主线程。
- **回收站到期清理**：启动时和每天调用一次 `Manager::purge_expired`。
- **标题栏**：macOS 用 `titleBarStyle: "Overlay"` 加 `hiddenTitle: true`。界面在顶部留了 28px，并标了 `data-tauri-drag-region`，需要 `core:window:allow-start-dragging` 权限。建议窗口最小宽度 720、默认 1180×780。
- **Tab 键**：macOS 的 WKWebView 默认只在输入框之间切换。要让按钮和链接也能用 Tab 到达，需把 `WKPreferences.tabFocusesLinks` 设为 `true`，接线后要在真机上验证。
- **开发地址**：`devUrl` 用 `http://127.0.0.1:1430`，`frontendDist` 用 `../dist`。
- **内容安全策略**：界面不加载任何外部资源，可以用 `default-src 'self'; style-src 'self' 'unsafe-inline'; connect-src ipc: http://ipc.localhost`。
