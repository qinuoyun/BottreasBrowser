# 环境概述 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** 在编辑窗口和环境首页只读显示网站在这个环境里实际读到的值。

**Architecture:** 每次启动时，核心让浏览器打开一个隐藏页面，页面把各项的原始值交回首页的本机服务，核心存进数据库。`overview` 模块把原始值变成“名称、值、说明”的列表，首页和应用只显示这份列表。

**Tech Stack:** Rust 1.95、axum 0.8、rusqlite；React 19、TypeScript。不加新依赖，只给 `nix` 打开 `hostname`。

**Spec:** `docs/superpowers/specs/2026-12-15-env-overview-design.md`

**执行方式：** 由写计划的会话直接执行，代码以提交为准，这里写接口、步骤和测试。

## Global Constraints

- 只读。不显示没有的功能（“噪音”“隐私”“基于 IP 匹配”），不出现“防关联”。
- 不弹权限请求；不打开可见的标签页；不占用外部 CDP 客户端的名额。
- 读取整体最多 5 秒，单项最多 3 秒（原定 3 秒和 1.5 秒，实测同时启动多个时不够）；失败不影响环境启动。
- 值只存本机，不写日志；不放进 `EnvView` 和本机 API。
- 提交前 `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`npm run check` 通过。不推送。

## Task 1: 字段和保存

**Files:** 新增 `crates/core/src/overview.rs`、`crates/core/src/migrations/2-overview.sql`；修改 `store.rs`、`process.rs`、`lib.rs`、根目录 `Cargo.toml`；测试 `crates/core/tests/store.rs` 和 `overview.rs` 内。

**Interfaces:**
- `Values`：可从 JSON 解析，缺少的字段为 `None`；`Values::rows(&self) -> Vec<Row>`
- `Row { label: &'static str, value: String, hint: Option<&'static str> }`
- `Overview { at: i64, stale: bool, rows: Vec<Row> }`
- `Store::save_overview(&self, id: &str, values: Option<&Values>) -> Result<()>`，`None` 表示这次没有读到
- `Store::overview(&self, id: &str) -> Result<Option<Overview>>`
- `process::device_name() -> Option<String>`

- [x] 写测试：第 1 版数据库升级后环境还在；没读到时保留旧值并标记 `stale`；从未读到返回 `None`；完整的值生成 26 行，空值全部显示“读不到”而不出错；软件渲染的判断。
- [x] 确认失败，实现，确认通过。
- [x] 提交 `feat(core): store what websites can read in an environment`

## Task 2: 启动时读取

**Files:** 新增 `crates/core/src/probe.html`；修改 `home.rs`、`home.html`、`manager.rs`；测试 `home.rs` 内和 `crates/core/tests/home.rs`。

**Interfaces:**
- `Home::reader(&self) -> Reader`；`Reader::read(self, cdp: &Cdp) -> Option<Values>`（async，最多 5 秒）
- `Manager::overview(&self, id: &str) -> Result<Option<Overview>>`
- 首页新增 `GET probe`、`POST report`；`data` 增加 `overview` 和 `reading`

- [x] 写测试（不用浏览器）：没在读取时 `probe` 和 `report` 返回 404；来源不对 403；超过 32 KB 413；只收一次；多余字段不保存。
- [x] 写测试（真实 Chromium）：直连、代理、有启动页都能读到；标签页数量不变，历史记录里没有读取页；和普通标签页读到的值一致；外部客户端能接入；首页显示概述。
- [x] 确认失败，实现，确认通过。
- [x] 提交 `feat(core): read what websites see each time an environment starts`

## Task 3: 应用里的概述面板

**Files:** 修改 `apps/desktop/src-tauri/src/commands.rs`、`src-tauri/tests/commands.rs`、`COMMANDS.md`、`src/platform/*`、`src/views/environments/EnvDialog.tsx`、`src/ui/styles.css`；新增 `src/views/environments/OverviewPanel.tsx`、`tests/overview.spec.ts`。

**Interfaces:**
- 命令 `env_overview`，参数 `id`，返回 `Overview | null`
- `Backend.overview(id: string): Promise<Overview | null>`

- [x] 写测试：新建时没有面板；从未启动过显示“启动环境后可见”；启动后出现内容；没读到时显示旧值和提示；窄窗口移到表单下方；axe 检查。
- [x] 确认失败，实现，确认通过。
- [x] 提交 `feat(desktop): show the environment overview when editing`

## Task 4: 整体验证

- [x] 整个工作区的 fmt、clippy、测试，`e2e`，`npm run check`，`npm run test:ui`。
- [x] 真实窗口：用临时数据目录启动应用，检查首页计划 Task 4 第 4 步的各项，以及启动时看不到多余的标签页、窗口和权限弹窗。结果写在本文末尾。

## 验证结果（2026-12-15）

自动检查全部通过：整个工作区的 fmt、clippy、测试，`e2e`，`npm run check`，以及 Chromium 和 WebKit 共 100 项界面测试。

真实窗口用调试包、临时数据目录和 Chrome for Testing 159.0.8154.6 检查：

- 第 1 版数据库在应用启动时升级成功，旧环境还在，留有备份。
- 直连和代理两个环境先后启动，各用约 0.6 秒读完，26 项都读到了。
- 代理环境启动时，每 50 毫秒查一次窗口列表，只出现过一个窗口；窗口里只有一个标签页，没有权限弹窗。
- 首页显示代理出口 IP 和概述，编辑窗口也能看到概述。

没有验证：自有内核 160（还没有编译出来）。首页计划里需要手动操作的几项见该计划末尾。
