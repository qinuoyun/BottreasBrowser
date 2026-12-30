import {
  BackendError,
  type AccountEntry,
  type AiConfigView,
  type ApiStatus,
  type Backend,
  type BackendEvent,
  type CheckResult,
  type ConsistencyIssue,
  type EnvInput,
  type EnvView,
  type ExtensionItem,
  type FingerprintConfig,
  type FingerprintTemplate,
  type Group,
  type InstalledKernel,
  type KernelStatus,
  type McpServer,
  type OsProfile,
  type Overview,
  type Proxy,
  type ProxyError,
  type ProxyInput,
  type ProxySubscription,
  type RpaFlow,
  type RpaSchedule,
  type RunState,
  type SyncStatus,
} from "./types";
import { sampleOverview, withoutSlowRows } from "./sample";
import { checkEnvInput, checkProxyInput, isHttpUrl } from "./validate";

/**
 * 不连接主控时使用的后端：数据只在内存里，刷新页面就恢复原样。
 * 状态变化、校验和错误代码照着 crates/core 的 manager.rs 写，方便提前发现界面问题。
 */

type EnvRecord = Omit<EnvView, "state" | "proxy_error" | "restart_required">;

export interface MemoryData {
  environments: EnvRecord[];
  groups: Group[];
  proxies: Proxy[];
  /** 一开始就处于运行或异常退出状态的环境。 */
  states?: Record<string, "running" | "crashed">;
  overviews?: Record<string, Overview>;
}

export type EnvFault = "locked" | "timeout";

/** 演示面板和测试用的故障开关。 */
export interface Simulator {
  crash: (id: string) => void;
  /** 影响之后的检测和启动；正在用它的环境立即显示代理异常。null 表示恢复。 */
  proxyFault: (id: string, fault: ProxyError | null) => void;
  proxyFaultOf: (id: string) => ProxyError | null;
  /** 让下一次启动失败。 */
  environmentFault: (id: string, fault: EnvFault) => void;
  /** 让下一次启动时概述先缺几项，环境运行后才读全。 */
  slowOverview: (id: string) => void;
  kernel: (state: "ready" | "missing" | "corrupt") => void;
  keychainDenied: (denied: boolean) => void;
  portBusy: (busy: boolean) => void;
  diskFull: (full: boolean) => void;
  hasPassword: (proxyId: string) => boolean;
}

export interface MemoryBackend extends Backend {
  readonly kind: "memory";
  readonly simulate: Simulator;
}

interface Live {
  proxyId: string | null;
  proxyVersion: number | null;
  proxyError: ProxyError | null;
  fingerprintJson: string;
}

interface Slot {
  state: RunState;
  live: Live | null;
}

const VERSION = "160.0.8195.20";
const NEXT_VERSION = "160.0.8195.34";
const DEFAULT_CHECK_URL = "https://ipinfo.io/json";
const KERNEL_SIZE = 186 * 1024 * 1024;
const SLOW_OVERVIEW_MS = 4000;

const conflict = (message: string) => new BackendError("conflict", message);
const notFound = (what: string) => new BackendError("not_found", `找不到${what}`);

function proxyFailure(error: ProxyError): BackendError {
  switch (error.kind) {
    case "auth":
      return new BackendError("proxy_auth", "代理用户名或密码不正确");
    case "connect":
      return new BackendError("proxy_connect", `连接不上代理：${error.detail}`);
    case "timeout":
      return new BackendError("proxy_timeout", "连接代理超时");
    case "refused":
      return new BackendError("proxy_refused", `代理拒绝了请求：${error.detail}`);
  }
}

function validate(problem: { message: string } | null): void {
  if (problem) throw new BackendError("invalid", problem.message);
}

/** 同一个代理每次得到同一个出口。地址取自文档专用网段。 */
function fakeExit(proxy: Pick<Proxy, "host" | "port">): { ip: string; country: string } {
  let hash = 0;
  for (const char of proxy.host + proxy.port) hash = (hash * 31 + char.charCodeAt(0)) >>> 0;
  const countries = ["US", "DE", "JP", "GB", "SG"];
  return {
    ip: `203.0.113.${(hash % 250) + 1}`,
    country: countries[hash % countries.length] ?? "US",
  };
}

const newToken = () => (crypto.randomUUID() + crypto.randomUUID()).replaceAll("-", "");

const MEMORY_TEMPLATES: FingerprintTemplate[] = [
  {
    id: "win11-rtx3060",
    label: "Windows 11 · RTX 3060 (1920×1080)",
    os: "windows11",
    config: {
      enabled: true,
      os: "windows11",
      seed: 100001,
      user_agent:
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/160.0.0.0 Safari/537.36",
      platform: "Win32",
      vendor: "Google Inc.",
      languages: ["en-US", "en"],
      timezone: "America/New_York",
      follow_proxy_geo: true,
      screen_width: 1920,
      screen_height: 1080,
      device_pixel_ratio: 1,
      hardware_concurrency: 12,
      device_memory: 8,
      webgl_vendor: "Google Inc. (NVIDIA)",
      webgl_renderer:
        "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060 (0x00002504) Direct3D11 vs_5_0 ps_5_0, D3D11)",
      canvas_noise: true,
      audio_noise: true,
      webrtc_mode: "proxy_only",
      fonts: ["Arial", "Calibri", "Segoe UI", "Microsoft YaHei", "Consolas"],
    },
  },
  {
    id: "macos-m2",
    label: "macOS Apple Silicon · M2 (1512×982 Retina)",
    os: "macos_arm",
    config: {
      enabled: true,
      os: "macos_arm",
      seed: 100004,
      user_agent:
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/160.0.0.0 Safari/537.36",
      platform: "MacIntel",
      vendor: "Google Inc.",
      languages: ["en-US", "en"],
      timezone: "America/Los_Angeles",
      follow_proxy_geo: true,
      screen_width: 1512,
      screen_height: 982,
      device_pixel_ratio: 2,
      hardware_concurrency: 8,
      device_memory: 8,
      webgl_vendor: "Google Inc. (Apple)",
      webgl_renderer: "ANGLE (Apple, ANGLE Metal Renderer: Apple M2, Unspecified Version)",
      canvas_noise: true,
      audio_noise: true,
      webrtc_mode: "proxy_only",
      fonts: ["Arial", "Helvetica Neue", "Menlo", "PingFang SC", "San Francisco"],
    },
  },
  {
    id: "linux-x64-mesa",
    label: "Linux x64 · Mesa Intel (1920×1080)",
    os: "linux_x64",
    config: {
      enabled: true,
      os: "linux_x64",
      seed: 100006,
      user_agent:
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/160.0.0.0 Safari/537.36",
      platform: "Linux x86_64",
      vendor: "Google Inc.",
      languages: ["en-US", "en"],
      timezone: "Europe/Berlin",
      follow_proxy_geo: true,
      screen_width: 1920,
      screen_height: 1080,
      device_pixel_ratio: 1,
      hardware_concurrency: 8,
      device_memory: 8,
      webgl_vendor: "Google Inc. (Intel)",
      webgl_renderer: "ANGLE (Intel, Mesa Intel(R) UHD Graphics 770 (ADL-S GT1), OpenGL 4.6)",
      canvas_noise: true,
      audio_noise: true,
      webrtc_mode: "proxy_only",
      fonts: ["DejaVu Sans", "Liberation Sans", "Noto Sans", "Ubuntu"],
    },
  },
];

function validateMemoryFingerprint(config: FingerprintConfig): ConsistencyIssue[] {
  const issues: ConsistencyIssue[] = [];
  const expected: Record<OsProfile, string> = {
    windows11: "Win32",
    windows10: "Win32",
    macos_arm: "MacIntel",
    macos_intel: "MacIntel",
    linux_x64: "Linux x86_64",
  };
  if (config.platform !== expected[config.os]) {
    issues.push({
      severity: "error",
      field: "platform",
      message: `系统模板与 platform 不一致：应为 ${expected[config.os]}`,
    });
  }
  const lower = config.webgl_renderer.toLowerCase();
  if ((config.os === "windows11" || config.os === "windows10") && lower.includes("apple")) {
    issues.push({
      severity: "error",
      field: "webgl_renderer",
      message: "Windows 系统不应使用 Apple WebGL 渲染器",
    });
  }
  return issues;
}

export function createMemoryBackend({
  data = { environments: [], groups: [], proxies: [] },
  timeScale = 1,
}: { data?: MemoryData; timeScale?: number } = {}): MemoryBackend {
  const initial = structuredClone(data);
  const envs = new Map(initial.environments.map((env) => [env.id, env]));
  const groups = new Map(initial.groups.map((group) => [group.id, group]));
  const proxies = new Map(initial.proxies.map((proxy) => [proxy.id, proxy]));
  const overviews = new Map(Object.entries(initial.overviews ?? {}));
  const passwords = new Map<string, string>();
  const slots = new Map<string, Slot>();
  const proxyFaults = new Map<string, ProxyError>();
  const envFaults = new Map<string, EnvFault>();
  const slowOverviews = new Set<string>();
  /** 演示数据里写好的出口。代理地址改了之后不再适用。 */
  const exits = new Map(
    initial.proxies.flatMap((proxy) =>
      proxy.last_exit_ip
        ? [[proxy.id, { ip: proxy.last_exit_ip, country: proxy.last_exit_country ?? "US" }]]
        : [],
    ),
  );
  const listeners = new Set<(event: BackendEvent) => void>();

  let kernel: KernelStatus = { state: "ready", version: VERSION, latest: null, progress: null };
  let api: ApiStatus = { enabled: false, port: 17890, error: null };
  let aiConfig: AiConfigView = {
    enabled: false,
    base_url: "https://api.openai.com/v1",
    model: "gpt-4o-mini",
    system_prompt:
      "你是 BottreasBrowser 内置的 AI 助手，请使用简洁准确的中文回答用户关于当前网页的问题或协助完成网页操作。",
    has_api_key: false,
  };
  let token = newToken();
  let checkUrl = DEFAULT_CHECK_URL;
  let autostart = false;
  let language = "zh-CN";
  let translatorOn = false;
  let manifestUrl: string | null = null;
  let hasPubKeys = false;
  let syncState: SyncStatus = {
    active: false,
    master_env_id: null,
    follower_env_ids: [],
    events_replayed: 0,
  };
  const accounts = new Map<string, AccountEntry & { password?: string; totp?: string }>();
  const proxySubs = new Map<string, ProxySubscription>();
  const extensionsMap = new Map<string, ExtensionItem>();
  const rpaFlows = new Map<string, RpaFlow>();
  const rpaSchedules = new Map<string, RpaSchedule>();
  const mcpServers = new Map<string, McpServer>();
  const cookiesMap = new Map<string, unknown[]>();
  const installedKernels: InstalledKernel[] = [
    {
      id: `${VERSION}-2`,
      version: VERSION,
      build: 2,
      executable_path: "/Applications/Bottreas.app/Contents/MacOS/Bottreas",
      active: true,
    },
  ];
  let keychainDenied = false;
  let portBusy = false;
  let diskFull = false;

  const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms * timeScale));
  const jitter = (ms: number) => ms * (0.7 + Math.random() * 0.6);
  const emit = (event: BackendEvent) => listeners.forEach((listener) => listener(event));
  const stateOf = (id: string): RunState => slots.get(id)?.state ?? "stopped";

  function setSlot(id: string, state: RunState, live: Live | null) {
    slots.set(id, { state, live });
    emit({ type: "environment", id });
  }

  function setKernel(next: KernelStatus) {
    kernel = next;
    emit({ type: "kernel", status: { ...kernel } });
    return { ...kernel };
  }

  function envOf(id: string): EnvRecord {
    const env = envs.get(id);
    if (!env) throw notFound("环境");
    return env;
  }

  function proxyOf(id: string): Proxy {
    const proxy = proxies.get(id);
    if (!proxy) throw notFound("代理");
    return proxy;
  }

  function view(env: EnvRecord): EnvView {
    const live = slots.get(env.id)?.live ?? null;
    const version = env.proxy_id === null ? null : proxyOf(env.proxy_id).updated_at;
    return structuredClone({
      ...env,
      state: stateOf(env.id),
      proxy_error: live?.proxyError ?? null,
      restart_required:
        live !== null &&
        (live.proxyId !== env.proxy_id ||
          live.proxyVersion !== version ||
          live.fingerprintJson !== JSON.stringify(env.fingerprint ?? null)),
    });
  }

  /** 只取约定的字段，和 Rust 那边的 deny_unknown_fields 对应。 */
  function envFields(input: EnvInput): EnvInput {
    validate(checkEnvInput(input));
    if (input.proxy_id !== null) proxyOf(input.proxy_id);
    if (input.group_id !== null && !groups.has(input.group_id)) throw notFound("分组");
    return {
      name: input.name,
      color: input.color,
      group_id: input.group_id,
      note: input.note,
      proxy_id: input.proxy_id,
      start_url: input.start_url,
      extra_urls: input.extra_urls ?? [],
      starred: input.starred ?? false,
      extensions: input.extensions ?? [],
      tags: [...new Set(input.tags.map((tag) => tag.trim()).filter(Boolean))].sort(),
      fingerprint: input.fingerprint ?? null,
    };
  }

  function requireStopped(id: string) {
    const state = stateOf(id);
    if (state !== "stopped" && state !== "crashed") throw conflict("环境正在运行，请先停止");
  }

  function savePassword(id: string, { password }: ProxyInput) {
    if (password === undefined || password === null) return;
    if (keychainDenied) throw new BackendError("secret", "无法访问系统钥匙串：用户拒绝了访问");
    if (password === "") passwords.delete(id);
    else passwords.set(id, password);
  }

  const proxyFields = ({ name, scheme, host, port, username, expires_at }: ProxyInput) => ({
    name,
    scheme,
    host,
    port,
    username,
    expires_at: expires_at ?? null,
  });

  const liveOf = (env: EnvRecord): Live => ({
    proxyId: env.proxy_id,
    proxyVersion: env.proxy_id === null ? null : proxyOf(env.proxy_id).updated_at,
    proxyError: null,
    fingerprintJson: JSON.stringify(env.fingerprint ?? null),
  });

  for (const [id, state] of Object.entries(initial.states ?? {})) {
    slots.set(id, { state, live: state === "running" ? liveOf(envOf(id)) : null });
  }

  async function checkExit(id: string): Promise<CheckResult> {
    const proxy = proxyOf(id);
    const latency = Math.round(jitter(380));
    await sleep(latency);
    const fault = proxyFaults.get(id);
    const found = exits.get(id) ?? fakeExit(proxy);
    const exit = fault ? null : found;
    const current = proxies.get(id);
    if (current) {
      proxies.set(id, {
        ...current,
        last_check_at: Date.now(),
        last_exit_ip: exit?.ip ?? null,
        last_exit_country: exit?.country ?? null,
      });
    }
    if (fault) throw proxyFailure(fault);
    return { ...found, latency_ms: latency };
  }

  async function launch(id: string): Promise<Live> {
    if (kernel.state === "missing") {
      throw new BackendError("kernel_missing", "浏览器内核还没有安装，请先下载");
    }
    if (kernel.state === "corrupt") {
      throw new BackendError("kernel_corrupt", "浏览器内核校验失败，请重新下载");
    }
    const fault = envFaults.get(id);
    envFaults.delete(id);
    if (fault === "locked") throw conflict("环境数据正被另一个进程（4821）使用");

    const env = envOf(id);
    const live = liveOf(env);
    if (env.proxy_id !== null) await checkExit(env.proxy_id);
    await sleep(jitter(1100));
    if (fault === "timeout") throw new BackendError("browser", "浏览器 30 秒内没有就绪");

    const major = Number.parseInt(kernel.version ?? VERSION, 10);
    envs.set(id, { ...envOf(id), last_started_at: Date.now(), kernel_major: major });
    const overview = sampleOverview(env.proxy_id !== null, Date.now());
    if (slowOverviews.delete(id)) {
      overviews.set(id, withoutSlowRows(overview));
      void sleep(SLOW_OVERVIEW_MS).then(() => {
        if (slots.get(id)?.live !== live) return;
        overviews.set(id, overview);
        emit({ type: "environment", id });
      });
    } else {
      overviews.set(id, overview);
    }
    return live;
  }

  const backend: Omit<MemoryBackend, "kind" | "simulate" | "subscribe"> = {
    environments: async (deleted) =>
      [...envs.values()]
        .filter((env) => (env.deleted_at !== null) === deleted)
        .sort((a, b) => a.created_at - b.created_at)
        .map(view),

    createEnvironment: async (input) => {
      const env: EnvRecord = {
        ...envFields(input),
        id: crypto.randomUUID(),
        kernel_major: null,
        created_at: Date.now(),
        last_started_at: null,
        deleted_at: null,
      };
      envs.set(env.id, env);
      return view(env);
    },

    updateEnvironment: async (id, input) => {
      const env = { ...envOf(id), ...envFields(input) };
      envs.set(id, env);
      return view(env);
    },

    startEnvironment: async (id) => {
      if (envOf(id).deleted_at !== null) throw conflict("环境在回收站里，请先恢复");
      const state = stateOf(id);
      if (state === "running") return;
      if (state === "starting") throw conflict("环境正在启动");
      if (state === "stopping") throw conflict("环境正在停止");
      setSlot(id, "starting", null);
      try {
        setSlot(id, "running", await launch(id));
      } catch (error) {
        setSlot(id, "stopped", null);
        throw error;
      }
    },

    stopEnvironment: async (id) => {
      envOf(id);
      const slot = slots.get(id);
      if (slot?.state === "starting") throw conflict("环境正在启动，请稍后再停止");
      if (!slot?.live || slot.state === "stopping") return;
      setSlot(id, "stopping", slot.live);
      await sleep(jitter(700));
      if (stateOf(id) === "stopping") setSlot(id, "stopped", null);
    },

    trashEnvironment: async (id) => {
      const env = envOf(id);
      requireStopped(id);
      envs.set(id, { ...env, deleted_at: Date.now() });
    },

    restoreEnvironment: async (id) => {
      envs.set(id, { ...envOf(id), deleted_at: null });
    },

    purgeEnvironment: async (id) => {
      requireStopped(id);
      if (envOf(id).deleted_at === null) throw conflict("请先把环境移入回收站");
      envs.delete(id);
      slots.delete(id);
      overviews.delete(id);
    },

    overview: async (id) => {
      envOf(id);
      return structuredClone(overviews.get(id) ?? null);
    },

    fingerprintTemplates: async () => structuredClone(MEMORY_TEMPLATES),

    generateFingerprint: async (os, seed) => {
      const tpl = MEMORY_TEMPLATES.find((t) => t.os === os) ?? MEMORY_TEMPLATES[0]!;
      const nextSeed = seed ?? Math.floor(Math.random() * 900_000) + 100_000;
      return structuredClone({ ...tpl.config, os, seed: nextSeed });
    },

    validateFingerprint: async (config) => validateMemoryFingerprint(config),

    groups: async () => structuredClone([...groups.values()].sort((a, b) => a.sort - b.sort)),

    createGroup: async (name) => {
      if (!name.trim()) throw new BackendError("invalid", "分组名称不能为空");
      const sort = Math.max(0, ...[...groups.values()].map((group) => group.sort)) + 1;
      const group = { id: crypto.randomUUID(), name, sort };
      groups.set(group.id, group);
      return { ...group };
    },

    deleteGroup: async (id) => {
      if (!groups.delete(id)) throw notFound("分组");
      for (const env of envs.values()) {
        if (env.group_id === id) envs.set(env.id, { ...env, group_id: null });
      }
    },

    proxies: async () =>
      structuredClone([...proxies.values()].sort((a, b) => a.name.localeCompare(b.name, "zh"))),

    createProxy: async (input) => {
      validate(checkProxyInput(input));
      const proxy: Proxy = {
        ...proxyFields(input),
        id: crypto.randomUUID(),
        updated_at: Date.now(),
        last_check_at: null,
        last_exit_ip: null,
        last_exit_country: null,
      };
      savePassword(proxy.id, input);
      proxies.set(proxy.id, proxy);
      return { ...proxy };
    },

    updateProxy: async (id, input) => {
      validate(checkProxyInput(input));
      const current = proxyOf(id);
      savePassword(id, input);
      const proxy = {
        ...current,
        ...proxyFields(input),
        updated_at: Math.max(current.updated_at + 1, Date.now()),
      };
      if (proxy.host !== current.host || proxy.port !== current.port) exits.delete(id);
      proxies.set(id, proxy);
      return { ...proxy };
    },

    deleteProxy: async (id) => {
      const used = [...envs.values()].filter((env) => env.proxy_id === id).length;
      if (used > 0) throw conflict(`还有 ${used} 个环境在使用这个代理（含回收站）`);
      if (!proxies.delete(id)) throw notFound("代理");
      passwords.delete(id);
      proxyFaults.delete(id);
    },

    checkProxy: (id) => checkExit(id),

    testProxy: async (input, id) => {
      validate(checkProxyInput(input));
      if (id !== null) proxyOf(id);
      const latency = Math.round(jitter(380));
      await sleep(latency);
      // 地址和已有代理相同时，出口和模拟的故障也相同。
      const same = [...proxies.values()].find(
        ({ host, port }) => host === input.host && port === input.port,
      );
      const fault = same && proxyFaults.get(same.id);
      if (fault) throw proxyFailure(fault);
      return { ...((same && exits.get(same.id)) ?? fakeExit(input)), latency_ms: latency };
    },

    settings: async () => ({
      check_url: checkUrl,
      default_check_url: DEFAULT_CHECK_URL,
      log_dir: "~/Library/Application Support/com.bottreas.browser/logs",
      autostart,
      language,
    }),

    setCheckUrl: async (url) => {
      if (url !== null && !isHttpUrl(url)) {
        throw new BackendError("invalid", "检测服务地址只支持 http 和 https");
      }
      checkUrl = url ?? DEFAULT_CHECK_URL;
      return backend.settings();
    },

    setAutostart: async (enabled) => {
      autostart = enabled;
      return backend.settings();
    },

    setLanguage: async (lang) => {
      language = lang;
      return backend.settings();
    },

    batchCreateEnvironments: async (input) => {
      const count = Math.max(1, Math.min(200, input.count));
      const start = input.start_index ?? 1;
      const created: EnvView[] = [];
      const proxyList = input.auto_assign_proxy ? [...proxies.values()] : [];
      for (let i = 0; i < count; i++) {
        const proxy_id = proxyList[i % proxyList.length]?.id ?? null;
        const env = await backend.createEnvironment({
          name: `${input.prefix}-${start + i}`,
          color: input.color ?? "#4F7CFF",
          group_id: input.group_id ?? null,
          note: "",
          proxy_id,
          start_url: input.start_url ?? null,
          tags: input.tags ?? [],
          fingerprint: await backend.generateFingerprint(input.os ?? "windows11", null),
        });
        created.push(env);
      }
      return created;
    },

    cloneEnvironment: async (id, name) => {
      const src = envOf(id);
      return backend.createEnvironment({
        name: name?.trim() || `${src.name} (副本)`,
        color: src.color,
        group_id: src.group_id,
        note: src.note,
        proxy_id: null,
        start_url: src.start_url,
        extra_urls: src.extra_urls ?? [],
        starred: false,
        extensions: src.extensions ?? [],
        tags: [...src.tags],
        fingerprint: await backend.generateFingerprint(src.fingerprint?.os ?? "windows11", null),
      });
    },

    resetEnvironmentFingerprint: async (id, os) => {
      requireStopped(id);
      const src = envOf(id);
      return backend.updateEnvironment(id, {
        ...src,
        fingerprint: await backend.generateFingerprint(os ?? src.fingerprint?.os ?? "windows11", null),
      });
    },

    setStarred: async (id, starred) => {
      const src = envOf(id);
      const next = { ...src, starred };
      envs.set(id, next);
      emit({ type: "environment", id });
      return view(next);
    },

    batchSetProxy: async (ids, proxy) => {
      if (proxy !== null) proxyOf(proxy);
      let n = 0;
      for (const id of ids) {
        const env = envs.get(id);
        if (env) {
          envs.set(id, { ...env, proxy_id: proxy });
          emit({ type: "environment", id });
          n++;
        }
      }
      return n;
    },

    batchSetGroup: async (ids, group) => {
      if (group !== null && !groups.has(group)) throw notFound("分组");
      let n = 0;
      for (const id of ids) {
        const env = envs.get(id);
        if (env) {
          envs.set(id, { ...env, group_id: group });
          emit({ type: "environment", id });
          n++;
        }
      }
      return n;
    },

    batchAddTags: async (ids, tags) => {
      const clean = tags.map((t) => t.trim()).filter(Boolean);
      let n = 0;
      for (const id of ids) {
        const env = envs.get(id);
        if (env) {
          envs.set(id, { ...env, tags: [...new Set([...env.tags, ...clean])].sort() });
          emit({ type: "environment", id });
          n++;
        }
      }
      return n;
    },

    exportEnvironmentsCsv: async () => {
      const lines = ["name,group,proxy,start_url,os,tags,note"];
      for (const e of envs.values()) {
        if (e.deleted_at !== null) continue;
        lines.push(`${e.name},,,${e.start_url ?? ""},${e.fingerprint?.os ?? "windows11"},${e.tags.join(";")},${e.note}`);
      }
      return lines.join("\n") + "\n";
    },

    importEnvironmentsCsv: async (csv) => {
      const lines = csv.split(/\r?\n/).filter((l) => l.trim());
      const created: EnvView[] = [];
      const errors: string[] = [];
      for (let i = 1; i < lines.length; i++) {
        const line = lines[i] ?? "";
        const cols = line.split(",");
        const name = (cols[0] ?? "").trim();
        if (!name) {
          errors.push(`第 ${i + 1} 行：环境名称为空`);
          continue;
        }
        created.push(
          await backend.createEnvironment({
            name,
            color: "#4F7CFF",
            group_id: null,
            note: (cols[6] ?? "").trim(),
            proxy_id: null,
            start_url: (cols[3] ?? "").trim() || null,
            tags: (cols[5] ?? "")
              .split(";")
              .map((t) => t.trim())
              .filter(Boolean),
            fingerprint: await backend.generateFingerprint("windows11", null),
          }),
        );
      }
      return { created, errors };
    },

    csvTemplate: async () =>
      "name,group,proxy,start_url,os,tags,note\n工作环境-1,北美,,https://example.com,windows11,\"美区;主力\",通用示例备注\n",

    exportCookies: async (id) => {
      if (stateOf(id) !== "running") throw conflict("环境未在运行，请先启动环境");
      return cookiesMap.get(id) ?? [];
    },

    importCookies: async (id, cookies) => {
      if (stateOf(id) !== "running") throw conflict("环境未在运行，请先启动环境");
      cookiesMap.set(id, [...cookies]);
      return cookies.length;
    },

    broadcastOpenUrl: async (url, ids) => {
      if (!isHttpUrl(url)) throw new BackendError("invalid", "网址必须以 http:// 或 https:// 开头");
      const targets = [...envs.keys()].filter(
        (id) => stateOf(id) === "running" && (!ids || ids.includes(id)),
      );
      return targets.length;
    },

    tileWindows: async (_options, ids) => {
      return [...envs.keys()].filter(
        (id) => stateOf(id) === "running" && (!ids || ids.includes(id)),
      ).length;
    },

    listAccounts: async (envId) => {
      envOf(envId);
      return [...accounts.values()]
        .filter((a) => a.environment_id === envId)
        .map((a) => ({
          id: a.id,
          environment_id: a.environment_id,
          site: a.site,
          username: a.username,
          note: a.note,
          has_password: a.has_password,
          has_totp: a.has_totp,
          created_at: a.created_at,
        }));
    },

    createAccount: async (envId, input) => {
      envOf(envId);
      if (!input.username.trim()) throw new BackendError("invalid", "账号用户名不能为空");
      const entry: AccountEntry & { password?: string; totp?: string } = {
        id: crypto.randomUUID(),
        environment_id: envId,
        site: input.site.trim(),
        username: input.username.trim(),
        note: input.note.trim(),
        has_password: Boolean(input.password),
        has_totp: Boolean(input.totp_secret?.trim()),
        created_at: Date.now(),
        password: input.password ?? undefined,
        totp: input.totp_secret?.trim() || undefined,
      };
      accounts.set(entry.id, entry);
      return {
        id: entry.id,
        environment_id: entry.environment_id,
        site: entry.site,
        username: entry.username,
        note: entry.note,
        has_password: entry.has_password,
        has_totp: entry.has_totp,
        created_at: entry.created_at,
      };
    },

    deleteAccount: async (id) => {
      if (!accounts.delete(id)) throw notFound("账号");
    },

    accountPassword: async (id) => {
      const a = accounts.get(id);
      if (!a) throw notFound("账号");
      return a.password ?? null;
    },

    accountTotp: async (id) => {
      const a = accounts.get(id);
      if (!a || !a.totp) throw notFound("2FA 密钥");
      const rem = 30 - (Math.floor(Date.now() / 1000) % 30);
      return { code: String(100000 + (Math.floor(Date.now() / 30000) % 899999)), remaining_secs: rem, period: 30 };
    },

    listProxySubscriptions: async () => [...proxySubs.values()],

    createProxySubscription: async (input) => {
      if (!input.name.trim() || !isHttpUrl(input.url.trim())) {
        throw new BackendError("invalid", "请输入有效的名称和提取链接");
      }
      const sub: ProxySubscription = {
        id: crypto.randomUUID(),
        name: input.name.trim(),
        url: input.url.trim(),
        default_scheme: input.default_scheme,
        last_fetched_at: null,
        last_count: 0,
        created_at: Date.now(),
      };
      proxySubs.set(sub.id, sub);
      return sub;
    },

    deleteProxySubscription: async (id) => {
      if (!proxySubs.delete(id)) throw notFound("代理订阅");
    },

    pullProxySubscription: async (id) => {
      const sub = proxySubs.get(id);
      if (!sub) throw notFound("代理订阅");
      sub.last_fetched_at = Date.now();
      sub.last_count = 0;
      return { imported: 0, skipped: 0, proxies: [] };
    },

    autoAssignProxies: async (ids) => {
      const avail = [...proxies.values()];
      if (!avail.length) throw conflict("代理池中没有可用的代理");
      let n = 0;
      ids.forEach((id, i) => {
        const env = envs.get(id);
        const picked = avail[i % avail.length];
        if (env && picked) {
          envs.set(id, { ...env, proxy_id: picked.id });
          emit({ type: "environment", id });
          n++;
        }
      });
      return n;
    },

    listExtensions: async () => [...extensionsMap.values()],

    importExtensionLocal: async (path) => {
      if (!path.trim()) throw new BackendError("invalid", "路径不能为空");
      const item: ExtensionItem = {
        id: crypto.randomUUID(),
        name: path.split(/[\\/]/).pop() || "本地扩展",
        version: "1.0.0",
        description: "从本地导入",
        path,
        enabled_by_default: true,
        source: "folder",
        created_at: Date.now(),
      };
      extensionsMap.set(item.id, item);
      return item;
    },

    installExtensionCws: async (target) => {
      if (!target.trim()) throw new BackendError("invalid", "请输入扩展 ID 或商店链接");
      const item: ExtensionItem = {
        id: crypto.randomUUID(),
        name: `Chrome 扩展 (${target.slice(0, 8)})`,
        version: "1.0.0",
        description: "来自 Chrome 网上应用店",
        path: `/extensions/${target}`,
        enabled_by_default: true,
        source: "cws",
        created_at: Date.now(),
      };
      extensionsMap.set(item.id, item);
      return item;
    },

    setExtensionDefault: async (id, enabled) => {
      const ext = extensionsMap.get(id);
      if (!ext) throw notFound("扩展");
      const next = { ...ext, enabled_by_default: enabled };
      extensionsMap.set(id, next);
      return next;
    },

    deleteExtension: async (id) => {
      if (!extensionsMap.delete(id)) throw notFound("扩展");
    },

    translatorEnabled: async () => translatorOn,
    setTranslatorEnabled: async (enabled) => {
      translatorOn = enabled;
      return translatorOn;
    },

    listRpaFlows: async () => [...rpaFlows.values()],

    saveRpaFlow: async (id, input) => {
      if (!input.name.trim() || !input.steps.length) {
        throw new BackendError("invalid", "RPA 流程名称和步骤不能为空");
      }
      const now = Date.now();
      const flow: RpaFlow = {
        id: id ?? crypto.randomUUID(),
        name: input.name.trim(),
        description: input.description.trim(),
        steps: input.steps,
        created_at: id ? (rpaFlows.get(id)?.created_at ?? now) : now,
        updated_at: now,
      };
      rpaFlows.set(flow.id, flow);
      return flow;
    },

    deleteRpaFlow: async (id) => {
      if (!rpaFlows.delete(id)) throw notFound("RPA 流程");
    },

    runRpaFlow: async (flowId, envId) => {
      const flow = rpaFlows.get(flowId);
      if (!flow) throw notFound("RPA 流程");
      if (stateOf(envId) !== "running") throw conflict("环境未在运行，请先启动环境");
      return {
        flow_id: flowId,
        env_id: envId,
        ok: true,
        logs: flow.steps.map((s, idx) => ({
          step_index: idx,
          action: s.type,
          ok: true,
          output: "ok",
        })),
      };
    },

    listRpaSchedules: async () => [...rpaSchedules.values()],

    createRpaSchedule: async (input) => {
      const sched: RpaSchedule = {
        id: crypto.randomUUID(),
        flow_id: input.flow_id,
        env_ids: input.env_ids,
        interval_secs: input.interval_secs,
        enabled: input.enabled ?? true,
        last_run_at: null,
        last_status: null,
        created_at: Date.now(),
      };
      rpaSchedules.set(sched.id, sched);
      return sched;
    },

    toggleRpaSchedule: async (id, enabled) => {
      const s = rpaSchedules.get(id);
      if (!s) throw notFound("RPA 定时任务");
      rpaSchedules.set(id, { ...s, enabled });
    },

    deleteRpaSchedule: async (id) => {
      if (!rpaSchedules.delete(id)) throw notFound("RPA 定时任务");
    },

    syncStatus: async () => ({ ...syncState }),

    startSync: async (master, followers) => {
      if (stateOf(master) !== "running") throw conflict("主控环境未在运行");
      syncState = { active: true, master_env_id: master, follower_env_ids: followers, events_replayed: 0 };
      return { ...syncState };
    },

    stopSync: async () => {
      syncState = { active: false, master_env_id: null, follower_env_ids: [], events_replayed: 0 };
      return { ...syncState };
    },

    exportBackup: async (passphrase) => {
      if (passphrase.length < 6) throw new BackendError("invalid", "备份口令至少需要 6 位字符");
      return {
        groups: groups.size,
        proxies: proxies.size,
        environments: envs.size,
        accounts: accounts.size,
        bytes: 4096,
      };
    },

    importBackup: async (passphrase) => {
      if (passphrase.length < 6) throw new BackendError("invalid", "备份口令至少需要 6 位字符");
      return { groups: 0, proxies: 0, environments: 0, accounts: 0, bytes: 4096 };
    },

    configureKernelUpdater: async (input) => {
      if (input.manifest_url !== undefined) manifestUrl = input.manifest_url || null;
      if (input.public_keys !== undefined) hasPubKeys = Boolean(input.public_keys?.length);
    },

    rollbackKernel: async (target) => {
      const found = installedKernels.find((k) => k.id === target);
      if (!found) throw notFound("已安装的内核版本");
      installedKernels.forEach((k) => {
        k.active = k.id === target;
      });
      return { ...found, active: true };
    },

    kernelUpdaterStatus: async () => ({
      platform: "macos-arm64",
      manifest_url: manifestUrl,
      has_public_keys: hasPubKeys,
      current: installedKernels.find((k) => k.active)?.id ?? null,
      pending: null,
      latest: null,
      update_available: false,
      installed: installedKernels.map((k) => ({ ...k })),
    }),

    apiStatus: async () => ({ ...api }),

    configureApi: async (enabled, port) => {
      if (!Number.isInteger(port) || port < 1024 || port > 65535) {
        throw new BackendError("invalid", "端口应为 1024 到 65535");
      }
      if (enabled && portBusy) {
        throw new BackendError("port_in_use", `端口 ${port} 已被其他程序占用`);
      }
      api = { enabled, port, error: null };
      return { ...api };
    },

    apiToken: async () => token,

    rotateApiToken: async () => {
      if (keychainDenied) throw new BackendError("secret", "无法访问系统钥匙串：用户拒绝了访问");
      token = newToken();
      return token;
    },

    aiConfig: async () => ({ ...aiConfig }),

    setAiConfig: async (input) => {
      if (!isHttpUrl(input.base_url.trim())) {
        throw new BackendError("invalid", "AI 接口地址只支持 http 和 https");
      }
      if (!input.model.trim()) throw new BackendError("invalid", "模型名称不能为空");
      if (input.api_key !== undefined && input.api_key !== null && keychainDenied) {
        throw new BackendError("secret", "无法访问系统钥匙串：用户拒绝了访问");
      }
      const hasKey =
        input.api_key === undefined || input.api_key === null
          ? aiConfig.has_api_key
          : input.api_key.trim().length > 0;
      aiConfig = {
        enabled: input.enabled,
        base_url: input.base_url.trim().replace(/\/+$/, ""),
        model: input.model.trim(),
        system_prompt: input.system_prompt.trim(),
        has_api_key: hasKey,
      };
      return { ...aiConfig };
    },

    testAiConfig: async (input) => {
      if (!isHttpUrl(input.base_url.trim())) {
        throw new BackendError("invalid", "AI 接口地址只支持 http 和 https");
      }
      if (!input.model.trim()) throw new BackendError("invalid", "模型名称不能为空");
      await sleep(300);
      return { ok: true, latency_ms: 300, reply: "OK" };
    },

    listMcpServers: async () => [...mcpServers.values()],

    saveMcpServer: async (id, input) => {
      if (!input.name.trim()) throw new BackendError("invalid", "MCP 服务名称不能为空");
      if (input.transport === "stdio" && !input.command?.trim()) {
        throw new BackendError("invalid", "Stdio MCP 服务必须填写启动命令");
      }
      if (input.transport === "http" && !isHttpUrl(input.url?.trim() ?? "")) {
        throw new BackendError("invalid", "HTTP MCP 服务地址只支持 http 和 https");
      }
      const now = Date.now();
      const prev = id ? mcpServers.get(id) : undefined;
      const server: McpServer = {
        id: id ?? crypto.randomUUID(),
        name: input.name.trim(),
        transport: input.transport,
        command: input.command?.trim() ?? "",
        args: input.args ?? [],
        env: input.env ?? {},
        url: input.url?.trim() ?? "",
        enabled: input.enabled ?? true,
        has_auth_token:
          input.auth_token === undefined || input.auth_token === null
            ? (prev?.has_auth_token ?? false)
            : input.auth_token.trim().length > 0,
        created_at: prev?.created_at ?? now,
        updated_at: now,
      };
      mcpServers.set(server.id, server);
      return server;
    },

    toggleMcpServer: async (id, enabled) => {
      const s = mcpServers.get(id);
      if (!s) throw notFound("MCP 服务");
      const next = { ...s, enabled, updated_at: Date.now() };
      mcpServers.set(id, next);
      return next;
    },

    deleteMcpServer: async (id) => {
      if (!mcpServers.delete(id)) throw notFound("MCP 服务");
    },

    discoverMcpServer: async (id) => {
      const s = mcpServers.get(id);
      if (!s) throw notFound("MCP 服务");
      await sleep(150);
      return {
        server_id: s.id,
        server_info_name: s.name,
        server_info_version: "1.0.0",
        protocol_version: "2024-11-05",
        latency_ms: 150,
        tools: [
          {
            server_id: s.id,
            server_name: s.name,
            name: "ping",
            description: "演示通用 MCP 工具连通性",
            input_schema: { type: "object", properties: {} },
          },
        ],
        resources: [],
      };
    },

    callMcpTool: async (serverId, name, argumentsObj) => {
      if (!mcpServers.has(serverId)) throw notFound("MCP 服务");
      return {
        server_id: serverId,
        tool_name: name,
        is_error: false,
        content: JSON.stringify({ ok: true, tool: name, arguments: argumentsObj }),
        raw: { content: [{ type: "text", text: "ok" }] },
      };
    },

    listMcpTools: async () =>
      [...mcpServers.values()]
        .filter((s) => s.enabled)
        .map((s) => ({
          server_id: s.id,
          server_name: s.name,
          name: "ping",
          description: "演示通用 MCP 工具连通性",
          input_schema: { type: "object", properties: {} },
        })),

    kernelStatus: async () => ({ ...kernel }),

    checkKernelUpdate: async () => {
      await sleep(600);
      return setKernel({ ...kernel, latest: kernel.version === NEXT_VERSION ? null : NEXT_VERSION });
    },

    installKernel: async () => {
      if (kernel.progress) throw conflict("内核正在安装");
      if (diskFull) throw new BackendError("disk_full", "磁盘空间不足，安装内核需要 1.2 GB");
      const version = kernel.latest ?? kernel.version ?? VERSION;
      const total = KERNEL_SIZE;
      for (let step = 0; step <= 10; step++) {
        const progress = { received: (total / 10) * step, total };
        setKernel({ ...kernel, progress });
        await sleep(220);
      }
      return setKernel({ state: "ready", version, latest: null, progress: null });
    },

    openLogDir: async () => {},
  };

  return {
    ...backend,
    kind: "memory",
    subscribe: async (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    simulate: {
      crash: (id) => {
        if (slots.get(id)?.live) setSlot(id, "crashed", null);
      },
      proxyFault: (id, fault) => {
        if (fault) proxyFaults.set(id, fault);
        else proxyFaults.delete(id);
        // 和真实情况一样不发事件，界面靠定时重读发现。
        for (const { live } of slots.values()) {
          if (live?.proxyId === id) live.proxyError = fault;
        }
      },
      proxyFaultOf: (id) => proxyFaults.get(id) ?? null,
      environmentFault: (id, fault) => envFaults.set(id, fault),
      slowOverview: (id) => slowOverviews.add(id),
      kernel: (state) => {
        const version = state === "missing" ? null : VERSION;
        setKernel({ state, version, latest: null, progress: null });
      },
      keychainDenied: (denied) => (keychainDenied = denied),
      portBusy: (busy) => (portBusy = busy),
      diskFull: (full) => (diskFull = full),
      hasPassword: (id) => passwords.has(id),
    },
  };
}
