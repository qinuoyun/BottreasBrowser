# 桌面界面 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 做出主控的完整界面：环境、代理、回收站、设置。先用内存后端跑通，Rust 核心合并后只需实现约定好的 Tauri 命令。

**Architecture:** 页面只读写一个 zustand store，store 只通过 `Backend` 接口访问后端。接口有两个实现：`TauriBackend` 调用命令，`MemoryBackend` 在浏览器里模拟状态变化和失败。批量启动的并发限制放在 store 里，所有启动（包括单个启动和重启）共用一个 3 位的队列。

**Tech Stack:** React 19、TypeScript、Vite、zustand、`@tauri-apps/api`；测试用 Vitest（逻辑）和 Playwright（真实浏览器里的界面流程）。不引入组件库，弹窗用原生 `<dialog>`。

**Spec:** `docs/superpowers/specs/2026-12-14-multi-env-browser-design.md`（第 5、6、9、10 节）。字段和错误代码以 `docs/superpowers/plans/2026-12-14-manager-core-and-api.md` 的 `model.rs`、`manager.rs`、`error.rs` 为准。

## Global Constraints

- 只改 `apps/desktop/` 和本文档；依赖和锁文件都在 `apps/desktop/` 内，用 npm（与 `e2e/` 一致）。
- 不创建 `src-tauri`。
- 界面文字、注释、文档用中文；提交信息用 `type(scope): summary`。
- 界面不得宣称“防关联”或类似效果。
- 代理密码只写不读：任何返回值、提示、日志和导入预览都不出现密码。
- 没绑代理的环境明确标为“直连”。
- 批量启动时，处于 `starting` 的环境最多 3 个；一个失败不影响其余；结束后汇总原因。
- 运行中的环境不能删除；彻底删除必须确认。
- 支持浅色、深色和窄窗口（最低按 420px 宽检查）；所有操作能用键盘完成。

## 需要说明的取舍

| 问题 | 做法 |
|---|---|
| `EnvView` 不保存启动失败的原因，失败后状态直接回到 `stopped` | 界面在内存里记住每个环境最近一次启动失败的原因，显示在该行，下次启动时清除 |
| `Manager::subscribe` 只在启停时通知，代理中途断开、API 新建环境都没有事件 | 收到事件、窗口重新获得焦点时重读；有环境在运行时每 5 秒重读一次 |
| `restart_required` 只反映代理变化，但名称和颜色也是启动参数 | 编辑运行中的环境时，表单里直接说明哪些改动重启后生效 |
| 核心没有返回“代理是否存有密码” | 编辑时写明“留空表示不修改”，另给“清除已保存的密码”选项 |
| 核心没有分组改名 | 只做新建和删除，改名列为后续 |
| 退出时的确认 | 由 Rust 用系统对话框处理，不依赖网页是否还在响应；写进 `COMMANDS.md` |

## File Structure

| 文件（均在 `apps/desktop/`） | 职责 |
|---|---|
| `src/platform/types.ts` | 与 Rust JSON 一致的数据类型、`Backend` 接口、错误类型 |
| `src/platform/validate.ts` | 与 `model.rs` 相同的输入校验，表单和内存后端共用 |
| `src/platform/tauri.ts` | 命令名表、`TauriBackend` |
| `src/platform/memory.ts` | `MemoryBackend` 和故障开关 |
| `src/platform/demo.ts` | 内存后端的演示数据 |
| `src/platform/index.ts` | 按运行环境选择实现 |
| `src/lib/queue.ts` | 限并发队列 |
| `src/lib/importProxies.ts` | 代理批量粘贴的解析 |
| `src/lib/format.ts` | 时间、国家、错误的显示文字 |
| `src/state/store.ts` | 全局状态和操作 |
| `src/ui/*` | 基础组件、图标、样式变量 |
| `src/views/*` | 环境、代理、回收站、设置四个页面和各自的弹窗 |
| `src/App.tsx`、`src/main.tsx` | 外壳、导航、启动 |
| `COMMANDS.md` | Tauri 命令和事件的约定 |
| `tests/*.spec.ts` | Playwright 界面测试 |

---

### Task 1: 工程、后端接口与内存实现

**Files:** Create `package.json`、`tsconfig.json`、`vite.config.ts`、`eslint.config.js`、`index.html`、`.gitignore`、`src/platform/*`；Test `src/platform/memory.test.ts`、`src/platform/tauri.test.ts`

**Interfaces:**
- Consumes: 无
- Produces: 下面的类型和 `Backend`；`createMemoryBackend(options)`、`createTauriBackend()`、`createBackend()`

````ts
export type RunState = "stopped" | "starting" | "running" | "stopping" | "crashed";
export type ProxyError =
  | { kind: "auth" } | { kind: "timeout" }
  | { kind: "connect"; detail: string } | { kind: "refused"; detail: string };
export interface EnvInput {
  name: string; color: string; group_id: string | null; note: string;
  proxy_id: string | null; start_url: string | null; tags: string[];
}
export interface EnvView extends EnvInput {
  id: string; kernel_major: number | null; created_at: number;
  last_started_at: number | null; deleted_at: number | null;
  state: RunState; proxy_error: ProxyError | null; restart_required: boolean;
}
export interface Group { id: string; name: string; sort: number }
export interface ProxyInput {
  name: string; scheme: "http" | "https" | "socks5"; host: string; port: number;
  username: string | null; password?: string | null; // 省略或 null 不改，"" 清除
}
export interface Proxy extends Omit<ProxyInput, "password"> {
  id: string; updated_at: number; last_check_at: number | null;
  last_exit_ip: string | null; last_exit_country: string | null;
}
export interface CheckResult { ip: string; country: string | null; latency_ms: number }
export interface Backend {
  readonly kind: "tauri" | "memory";
  environments(deleted: boolean): Promise<EnvView[]>;
  createEnvironment(input: EnvInput): Promise<EnvView>;
  updateEnvironment(id: string, input: EnvInput): Promise<EnvView>;
  startEnvironment(id: string): Promise<void>;   // 就绪后才完成
  stopEnvironment(id: string): Promise<void>;    // 进程退出后才完成
  trashEnvironment(id: string): Promise<void>;
  restoreEnvironment(id: string): Promise<void>;
  purgeEnvironment(id: string): Promise<void>;
  groups(): Promise<Group[]>;
  createGroup(name: string): Promise<Group>;
  deleteGroup(id: string): Promise<void>;
  proxies(): Promise<Proxy[]>;
  createProxy(input: ProxyInput): Promise<Proxy>;
  updateProxy(id: string, input: ProxyInput): Promise<Proxy>;
  deleteProxy(id: string): Promise<void>;
  checkProxy(id: string): Promise<CheckResult>;
  settings(): Promise<Settings>;
  setCheckUrl(url: string | null): Promise<Settings>; // null 恢复默认
  apiStatus(): Promise<ApiStatus>;
  configureApi(enabled: boolean, port: number): Promise<ApiStatus>;
  apiToken(): Promise<string>;
  rotateApiToken(): Promise<string>;
  kernelStatus(): Promise<KernelStatus>;
  checkKernelUpdate(): Promise<KernelStatus>;
  installKernel(): Promise<KernelStatus>;
  openLogDir(): Promise<void>;
  subscribe(listener: (event: BackendEvent) => void): Promise<() => void>;
}
````

- [x] 写失败测试，覆盖：
  - 启动经过 `starting → running` 且写入 `last_started_at`；停止经过 `stopping → stopped`
  - 代理认证失败时启动拒绝，错误代码 `proxy_auth`，状态回到 `stopped`
  - 运行中改代理后 `restart_required` 为真，重启后为假；改回原代理也为假
  - 运行中移入回收站、彻底删除不在回收站的环境，都返回 `conflict`
  - 代理仍被环境（含回收站）使用时删除返回 `conflict`
  - 代理密码不出现在任何返回值中；省略密码保持原密码，空字符串清除
  - 钥匙串拒绝访问时，新建带密码的代理失败且不留下记录
  - 内核缺失返回 `kernel_missing`，校验失败返回 `kernel_corrupt`
  - Tauri 实现把每个方法映射到正确的命令名和参数；错误统一转换为 `{ code, message }`；`COMMANDS` 表里的每个名字都写进了 `COMMANDS.md`
- [x] 运行 `npm test`，确认失败
- [x] 实现，运行 `npm test`，确认通过
- [x] 提交 `feat(desktop): add the backend contract with a simulated implementation`

### Task 2: 队列、批量操作和代理导入

**Files:** Create `src/lib/queue.ts`、`src/lib/importProxies.ts`、`src/lib/format.ts`、`src/state/store.ts`；Test 同名 `.test.ts`

**Interfaces:**
- Consumes: Task 1 的 `Backend`
- Produces:

````ts
createQueue(limit: number): { run<T>(task: () => Promise<T>, signal?: AbortSignal): Promise<T> }
parseProxies(text: string, defaultScheme: Scheme, existing: Proxy[]): ImportLine[]
// ImportLine = { line: number; input: ProxyInput } | { line: number; problem: string; skip: boolean }
createAppStore(backend: Backend): StoreApi<AppState>
// AppState 的操作：refresh、start、stop、restart、startMany、stopMany、cancelBatch、dismissBatch、checkProxies
interface Batch {
  kind: "start" | "stop"; total: number; succeeded: number; cancelled: number;
  failed: { id: string; name: string; error: BackendError }[]; finished: boolean;
}
````

- [x] 写失败测试，覆盖：
  - 一次启动 8 个，任何时刻 `starting` 不超过 3 个；批量期间再单独启动一个，也不超过 3 个
  - 其中两个失败，其余照常运行，`failed` 里有名称和原因
  - 取消后，未开始的不再启动，已开始的继续完成
  - 解析 `host:port`、`host:port:user:pass`、`user:pass@host:port`、`scheme://user:pass@host:port#名称`、IPv6、百分号编码的密码、空行和注释
  - 端口错误、协议不支持、与已有代理重复、文本内部重复都给出行号和原因，且原因里没有密码
- [x] 运行 `npm test`，确认失败
- [x] 实现，运行 `npm test`，确认通过
- [x] 提交 `feat(desktop): queue environment starts and parse proxy lists`

### Task 3: 外壳与环境页

**Files:** Create `src/ui/*`、`src/App.tsx`、`src/main.tsx`、`src/views/environments/*`；Test `tests/environments.spec.ts`

**Interfaces:**
- Consumes: Task 2 的 store
- Produces: `Button`、`Dialog`、`ConfirmDialog`、`Field`、`Page`、`Badge`、`toast()`，供 Task 4 使用

- [x] 写 Playwright 测试，覆盖：列表显示直连、代理异常、需重启；搜索和各筛选；新建并编辑环境；名称为空时报错并聚焦；批量启动后汇总失败原因并可重试；异常退出后“重新打开”；移入回收站后撤销；只用键盘完成新建
- [x] 运行 `npm run test:ui`，确认失败
- [x] 实现外壳（顶栏、左侧圆形导航、`Cmd/Ctrl+F` 聚焦搜索）和环境页。已选中但被筛掉的环境不参与批量操作
- [x] 运行 `npm run test:ui`，确认通过
- [x] 提交 `feat(desktop): manage environments`

### Task 4: 代理、回收站、设置

**Files:** Create `src/views/proxies/*`、`src/views/TrashView.tsx`、`src/views/settings/*`、`src/views/DemoPanel.tsx`；Test `tests/proxies.spec.ts`、`tests/trash-settings.spec.ts`

- [x] 写 Playwright 测试，覆盖：代理增删改；编辑时密码框为空；导入预览不显示密码，错误行标出行号，只导入正确的行；单个和批量检测区分认证失败、连接失败、超时；被使用的代理不能删除并说明原因；恢复环境；彻底删除需确认且取消不删除；开启 API、查看和重新生成令牌；端口被占用的提示；内核缺失提示和重新下载；修改检测服务；主题切换
- [x] 运行 `npm run test:ui`，确认失败；实现；再运行，确认通过
- [x] 演示面板只在内存后端下出现，用来切换各种故障
- [x] 提交 `feat(desktop): manage proxies, trash and settings`

### Task 5: 接线约定与验收

**Files:** Create `COMMANDS.md`、`README.md`、`tests/layout.spec.ts`

- [x] 写 `COMMANDS.md`：每个命令的名称、参数、返回值、对应的核心方法、可能的错误代码；事件名称和载荷；错误格式；核心目前没有、需要补充的能力
- [x] 写布局测试：浅色、深色、420px 宽下四个页面都没有横向溢出；运行 axe 检查可访问性
- [x] 运行 `npm run check`（类型检查、代码检查、单元测试、构建）和 `npm run test:ui`，确认全部通过
- [x] 在浏览器里走一遍主要流程并截图
- [x] 提交 `docs(desktop): specify the Tauri commands`

## 合并后的任务（不在本会话做）

依赖 Rust 核心合并到 main：

1. 建 `apps/desktop/src-tauri`，加入根 `Cargo.toml` 的工作区；按 `COMMANDS.md` 实现命令和事件。
2. 补核心缺少的能力：API 端口和开关的保存、日志目录、`purge_expired` 的定时调用。
3. 内核下载、验签和进度事件，依赖内核计划。
4. 托盘、关闭主窗口收到托盘、退出确认、单实例。
5. 用真实 Chromium 和真实钥匙串重跑主要流程。

## 自查

- 第 9 节的五个页面、第 10 节的六种失败都有对应任务。磁盘空间不足由内核安装返回 `disk_full`，内存后端可模拟。
- Task 2～4 用到的名称都在 Task 1、2 的接口里定义。
- 没有改变设计决定；新增的错误代码和命令是接线约定，写在 `COMMANDS.md` 中供合并时核对。

## 执行记录

- 内核状态没有用 `installing`，改为 `progress` 不为空表示正在安装：升级期间旧内核仍然可用。
- Playwright 固定在 1.65.2，因为本机已有对应的 Chromium。WebKit 用本机的 2336 版通过 `WEBKIT_PATH` 指定，没有下载新浏览器。
- 已与 `claude/core-api-796f28` 分支上的 `model.rs`、`manager.rs`、`error.rs`、`check.rs` 核对，字段、状态和错误代码一致。

### 2026-12-15：改为侧栏加密集表格的布局

用户给了 MoreLogin 的截图，要求整体仿照它的布局，换成自己的品牌。上文任务里的圆形导航、磨砂卡片和“管理分组”弹窗已被替换：

- 可收起的宽侧栏，底部显示环境数、启动数和内核版本；分组单独成页。
- 表格在卡片里滚动，表头固定、可排序，底部是批量操作和分页。全选只选本页，已选的翻页后保留。
- 列数按表格自身宽度决定：先收起备注列，再变成卡片式。
- 代理弹窗可以在保存前检测，新增命令 `proxy_test`。核心目前只能检测已保存的代理，接 Tauri 前要补。
- 没有放团队、同步器、自动化、费用等入口，第一阶段没有这些功能；配色和标志仍是 Bottreas 的。
- 环境窗口的信息首页没有做，它需要改核心和设计文档。
