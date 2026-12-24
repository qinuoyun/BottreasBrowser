/**
 * 界面与主控核心之间的约定。字段名和取值与 Rust 的 JSON 一致，改动时同步 COMMANDS.md。
 * 时间都是毫秒时间戳。
 */

export type RunState = "stopped" | "starting" | "running" | "stopping" | "crashed";

export type ProxyError =
  | { kind: "auth" }
  | { kind: "timeout" }
  | { kind: "connect"; detail: string }
  | { kind: "refused"; detail: string };

export type OsProfile = "windows11" | "windows10" | "macos_arm" | "macos_intel" | "linux_x64";

export type WebRtcMode = "proxy_only" | "disabled" | "default";

export interface FingerprintConfig {
  enabled: boolean;
  os: OsProfile;
  seed: number;
  user_agent: string;
  platform: string;
  vendor: string;
  languages: string[];
  timezone: string;
  follow_proxy_geo: boolean;
  screen_width: number;
  screen_height: number;
  device_pixel_ratio: number;
  hardware_concurrency: number;
  device_memory: number;
  webgl_vendor: string;
  webgl_renderer: string;
  canvas_noise: boolean;
  audio_noise: boolean;
  rects_noise?: boolean;
  webgpu_allow?: boolean;
  webrtc_mode: WebRtcMode;
  fonts: string[];
}

export interface ConsistencyIssue {
  severity: "error" | "warning";
  field: string;
  message: string;
}

export interface FingerprintTemplate {
  id: string;
  label: string;
  os: OsProfile;
  config: FingerprintConfig;
}

/** 用户能改的字段，创建和修改共用。修改时整体替换，所以每个字段都要传。 */
export interface EnvInput {
  name: string;
  /** #RRGGBB */
  color: string;
  group_id: string | null;
  note: string;
  /** null 表示不用代理，直接使用本机网络。 */
  proxy_id: string | null;
  start_url: string | null;
  extra_urls?: string[];
  starred?: boolean;
  extensions?: string[];
  tags: string[];
  fingerprint?: FingerprintConfig | null;
}

export interface EnvView extends EnvInput {
  id: string;
  kernel_major: number | null;
  created_at: number;
  last_started_at: number | null;
  deleted_at: number | null;
  state: RunState;
  /** 运行中代理出了故障。 */
  proxy_error: ProxyError | null;
  /** 代理在启动后改过，重启环境才生效。 */
  restart_required: boolean;
}

/** 网站在环境里读到的值，只读。名称和写法由核心生成。 */
export interface Overview {
  /** 读取时间。 */
  at: number;
  /** 最近一次启动没有读到，这里是更早的值。 */
  stale: boolean;
  rows: { label: string; value: string; hint: string | null }[];
}

export interface Group {
  id: string;
  name: string;
  sort: number;
}

export type Scheme = "http" | "https" | "socks5";

export interface ProxyInput {
  name: string;
  scheme: Scheme;
  host: string;
  port: number;
  username: string | null;
  /** 只写不读。省略或 null 表示不改，空字符串表示清除。 */
  password?: string | null;
  /** 可选到期时间（Unix 毫秒时间戳）。 */
  expires_at?: number | null;
}

export interface Proxy extends Omit<ProxyInput, "password"> {
  id: string;
  updated_at: number;
  last_check_at: number | null;
  /** 检测失败时为 null，此时 last_check_at 仍有值。 */
  last_exit_ip: string | null;
  last_exit_country: string | null;
}

export interface CheckResult {
  ip: string;
  /** 两位国家代码，检测服务可能不返回。 */
  country: string | null;
  latency_ms: number;
}

export interface Settings {
  check_url: string;
  default_check_url: string;
  log_dir: string;
  autostart?: boolean;
  language?: string;
}

export interface BatchCreateInput {
  prefix: string;
  count: number;
  start_index?: number | null;
  group_id?: string | null;
  color?: string | null;
  start_url?: string | null;
  tags?: string[];
  os?: OsProfile | null;
  auto_assign_proxy?: boolean;
}

export interface CsvImportReport {
  created: EnvView[];
  errors: string[];
}

export interface AccountEntry {
  id: string;
  environment_id: string;
  site: string;
  username: string;
  note: string;
  has_password: boolean;
  has_totp: boolean;
  created_at: number;
}

export interface AccountInput {
  site: string;
  username: string;
  note: string;
  password?: string | null;
  totp_secret?: string | null;
}

export interface TotpCode {
  code: string;
  remaining_secs: number;
  period: number;
}

export interface ProxySubscription {
  id: string;
  name: string;
  url: string;
  default_scheme: Scheme;
  last_fetched_at: number | null;
  last_count: number;
  created_at: number;
}

export interface ProxySubscriptionInput {
  name: string;
  url: string;
  default_scheme: Scheme;
}

export interface SubscriptionPullResult {
  imported: number;
  skipped: number;
  proxies: Proxy[];
}

export interface ExtensionItem {
  id: string;
  name: string;
  version: string;
  description: string;
  path: string;
  enabled_by_default: boolean;
  source: string;
  created_at: number;
}

export type RpaStep =
  | { type: "navigate"; url: string }
  | { type: "click"; selector: string }
  | { type: "type"; selector: string; text: string; clear?: boolean }
  | { type: "wait"; ms: number }
  | { type: "scroll"; x: number; y: number }
  | { type: "extract"; selector: string; attribute?: string | null }
  | { type: "screenshot" };

export interface RpaFlow {
  id: string;
  name: string;
  description: string;
  steps: RpaStep[];
  created_at: number;
  updated_at: number;
}

export interface RpaFlowInput {
  name: string;
  description: string;
  steps: RpaStep[];
}

export interface RpaStepLog {
  step_index: number;
  action: string;
  ok: boolean;
  output: string | null;
}

export interface RpaRunReport {
  flow_id: string;
  env_id: string;
  ok: boolean;
  logs: RpaStepLog[];
}

export interface RpaSchedule {
  id: string;
  flow_id: string;
  env_ids: string[];
  interval_secs: number;
  enabled: boolean;
  last_run_at: number | null;
  last_status: string | null;
  created_at: number;
}

export interface RpaScheduleInput {
  flow_id: string;
  env_ids: string[];
  interval_secs: number;
  enabled?: boolean;
}

export interface TileOptions {
  screen_width: number;
  screen_height: number;
  columns?: number | null;
  gap: number;
}

export interface SyncStatus {
  active: boolean;
  master_env_id: string | null;
  follower_env_ids: string[];
  events_replayed: number;
}

export interface BackupSummary {
  groups: number;
  proxies: number;
  environments: number;
  accounts: number;
  bytes: number;
}

export interface InstalledKernel {
  id: string;
  version: string;
  build: number;
  executable_path: string;
  active: boolean;
}

export interface KernelUpdateStatus {
  platform: string;
  manifest_url: string | null;
  has_public_keys: boolean;
  current: string | null;
  pending: string | null;
  latest: { version: string; build: number; url: string; size: number; sha256: string } | null;
  update_available: boolean;
  installed: InstalledKernel[];
}

export interface KernelUpdaterConfigInput {
  manifest_url?: string | null;
  public_keys?: string[] | null;
  rate_limit_kbps?: number | null;
}

export interface ApiStatus {
  enabled: boolean;
  port: number;
  /** 已开启但没能监听的原因，例如应用启动时端口被占用。 */
  error: ErrorBody | null;
}

export interface AiConfigView {
  enabled: boolean;
  base_url: string;
  model: string;
  system_prompt: string;
  has_api_key: boolean;
}

export interface AiConfigInput {
  enabled: boolean;
  base_url: string;
  model: string;
  system_prompt: string;
  /** 只写不读。省略或 null 表示不改，空字符串表示清除。 */
  api_key?: string | null;
}

export interface AiTestResult {
  ok: boolean;
  latency_ms: number;
  reply: string;
}

export type McpTransport = "stdio" | "http";

export interface McpServer {
  id: string;
  name: string;
  transport: McpTransport;
  command: string;
  args: string[];
  env: Record<string, string>;
  url: string;
  enabled: boolean;
  has_auth_token: boolean;
  created_at: number;
  updated_at: number;
}

export interface McpServerInput {
  name: string;
  transport: McpTransport;
  command?: string;
  args?: string[];
  env?: Record<string, string>;
  url?: string;
  enabled?: boolean;
  auth_token?: string | null;
}

export interface McpTool {
  server_id: string;
  server_name: string;
  name: string;
  description: string;
  input_schema: unknown;
}

export interface McpResource {
  uri: string;
  name: string;
  description: string | null;
  mime_type: string | null;
}

export interface McpDiscoveryResult {
  server_id: string;
  server_info_name: string;
  server_info_version: string;
  protocol_version: string;
  latency_ms: number;
  tools: McpTool[];
  resources: McpResource[];
}

export interface McpToolCallResult {
  server_id: string;
  tool_name: string;
  is_error: boolean;
  content: string;
  raw: unknown;
}

export interface KernelStatus {
  state: "ready" | "missing" | "corrupt";
  version: string | null;
  /** 可安装的新版本。没有更新或还没检查时为 null。 */
  latest: string | null;
  /** 正在下载安装时有值，单位是字节。升级期间 state 仍是 ready，旧内核照常可用。 */
  progress: { received: number; total: number } | null;
}

export interface ErrorBody {
  code: string;
  message: string;
}

export type BackendEvent =
  | { type: "environment"; id: string }
  | { type: "kernel"; status: KernelStatus };

/** 所有方法失败时都抛 BackendError。 */
export interface Backend {
  readonly kind: "tauri" | "memory";

  environments(deleted: boolean): Promise<EnvView[]>;
  createEnvironment(input: EnvInput): Promise<EnvView>;
  updateEnvironment(id: string, input: EnvInput): Promise<EnvView>;
  /** 环境就绪后才完成。 */
  startEnvironment(id: string): Promise<void>;
  /** 进程退出后才完成。 */
  stopEnvironment(id: string): Promise<void>;
  trashEnvironment(id: string): Promise<void>;
  restoreEnvironment(id: string): Promise<void>;
  purgeEnvironment(id: string): Promise<void>;
  /** 每次启动时更新，从未读到过时返回 null。 */
  overview(id: string): Promise<Overview | null>;
  batchCreateEnvironments(input: BatchCreateInput): Promise<EnvView[]>;
  cloneEnvironment(id: string, name?: string | null): Promise<EnvView>;
  resetEnvironmentFingerprint(id: string, os?: OsProfile | null): Promise<EnvView>;
  setStarred(id: string, starred: boolean): Promise<EnvView>;
  batchSetProxy(ids: string[], proxy: string | null): Promise<number>;
  batchSetGroup(ids: string[], group: string | null): Promise<number>;
  batchAddTags(ids: string[], tags: string[]): Promise<number>;
  exportEnvironmentsCsv(): Promise<string>;
  importEnvironmentsCsv(csv: string): Promise<CsvImportReport>;
  csvTemplate(): Promise<string>;
  exportCookies(id: string): Promise<unknown[]>;
  importCookies(id: string, cookies: unknown[]): Promise<number>;
  broadcastOpenUrl(url: string, ids?: string[] | null): Promise<number>;
  tileWindows(options: TileOptions, ids?: string[] | null): Promise<number>;

  listAccounts(env: string): Promise<AccountEntry[]>;
  createAccount(env: string, input: AccountInput): Promise<AccountEntry>;
  deleteAccount(id: string): Promise<void>;
  accountPassword(id: string): Promise<string | null>;
  accountTotp(id: string): Promise<TotpCode>;

  fingerprintTemplates(): Promise<FingerprintTemplate[]>;
  generateFingerprint(os: OsProfile, seed?: number | null): Promise<FingerprintConfig>;
  validateFingerprint(config: FingerprintConfig): Promise<ConsistencyIssue[]>;

  groups(): Promise<Group[]>;
  createGroup(name: string): Promise<Group>;
  deleteGroup(id: string): Promise<void>;

  proxies(): Promise<Proxy[]>;
  createProxy(input: ProxyInput): Promise<Proxy>;
  updateProxy(id: string, input: ProxyInput): Promise<Proxy>;
  deleteProxy(id: string): Promise<void>;
  checkProxy(id: string): Promise<CheckResult>;
  testProxy(input: ProxyInput, id: string | null): Promise<CheckResult>;
  listProxySubscriptions(): Promise<ProxySubscription[]>;
  createProxySubscription(input: ProxySubscriptionInput): Promise<ProxySubscription>;
  deleteProxySubscription(id: string): Promise<void>;
  pullProxySubscription(id: string): Promise<SubscriptionPullResult>;
  autoAssignProxies(ids: string[]): Promise<number>;

  listExtensions(): Promise<ExtensionItem[]>;
  importExtensionLocal(path: string): Promise<ExtensionItem>;
  installExtensionCws(target: string): Promise<ExtensionItem>;
  setExtensionDefault(id: string, enabled: boolean): Promise<ExtensionItem>;
  deleteExtension(id: string): Promise<void>;
  translatorEnabled(): Promise<boolean>;
  setTranslatorEnabled(enabled: boolean): Promise<boolean>;

  listRpaFlows(): Promise<RpaFlow[]>;
  saveRpaFlow(id: string | null, input: RpaFlowInput): Promise<RpaFlow>;
  deleteRpaFlow(id: string): Promise<void>;
  runRpaFlow(flow: string, env: string): Promise<RpaRunReport>;
  listRpaSchedules(): Promise<RpaSchedule[]>;
  createRpaSchedule(input: RpaScheduleInput): Promise<RpaSchedule>;
  toggleRpaSchedule(id: string, enabled: boolean): Promise<void>;
  deleteRpaSchedule(id: string): Promise<void>;

  syncStatus(): Promise<SyncStatus>;
  startSync(master: string, followers: string[]): Promise<SyncStatus>;
  stopSync(): Promise<SyncStatus>;

  exportBackup(passphrase: string, path: string): Promise<BackupSummary>;
  importBackup(passphrase: string, path: string): Promise<BackupSummary>;

  settings(): Promise<Settings>;
  /** null 恢复默认地址。 */
  setCheckUrl(url: string | null): Promise<Settings>;
  setAutostart(enabled: boolean): Promise<Settings>;
  setLanguage(lang: string): Promise<Settings>;
  apiStatus(): Promise<ApiStatus>;
  configureApi(enabled: boolean, port: number): Promise<ApiStatus>;
  apiToken(): Promise<string>;
  rotateApiToken(): Promise<string>;
  aiConfig(): Promise<AiConfigView>;
  setAiConfig(input: AiConfigInput): Promise<AiConfigView>;
  testAiConfig(input: AiConfigInput): Promise<AiTestResult>;
  listMcpServers(): Promise<McpServer[]>;
  saveMcpServer(id: string | null, input: McpServerInput): Promise<McpServer>;
  toggleMcpServer(id: string, enabled: boolean): Promise<McpServer>;
  deleteMcpServer(id: string): Promise<void>;
  discoverMcpServer(id: string): Promise<McpDiscoveryResult>;
  callMcpTool(server: string, name: string, argumentsObj: Record<string, unknown>): Promise<McpToolCallResult>;
  listMcpTools(): Promise<McpTool[]>;
  kernelStatus(): Promise<KernelStatus>;
  checkKernelUpdate(): Promise<KernelStatus>;
  installKernel(): Promise<KernelStatus>;
  configureKernelUpdater(input: KernelUpdaterConfigInput): Promise<void>;
  rollbackKernel(target: string): Promise<InstalledKernel>;
  kernelUpdaterStatus(): Promise<KernelUpdateStatus>;
  openLogDir(): Promise<void>;

  subscribe(listener: (event: BackendEvent) => void): Promise<() => void>;
}

export class BackendError extends Error {
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.name = "BackendError";
    this.code = code;
  }
}

export function toBackendError(value: unknown): BackendError {
  if (value instanceof BackendError) return value;
  if (typeof value === "object" && value !== null) {
    const { code, message } = value as Partial<ErrorBody>;
    if (typeof message === "string") {
      return new BackendError(typeof code === "string" ? code : "unknown", message);
    }
  }
  // Tauri 自己的错误（命令不存在、参数不对）是字符串。
  return new BackendError("unknown", typeof value === "string" ? value : "发生了未知错误");
}
