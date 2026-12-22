import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { toBackendError, type Backend, type BackendEvent, type KernelStatus } from "./types";

/** 命令名。约定见 COMMANDS.md，测试会检查两边一致。 */
export const COMMANDS = {
  environments: "env_list",
  createEnvironment: "env_create",
  updateEnvironment: "env_update",
  startEnvironment: "env_start",
  stopEnvironment: "env_stop",
  trashEnvironment: "env_trash",
  restoreEnvironment: "env_restore",
  purgeEnvironment: "env_purge",
  overview: "env_overview",
  fingerprintTemplates: "fingerprint_templates",
  generateFingerprint: "fingerprint_generate",
  validateFingerprint: "fingerprint_validate",
  groups: "group_list",
  createGroup: "group_create",
  deleteGroup: "group_delete",
  proxies: "proxy_list",
  createProxy: "proxy_create",
  updateProxy: "proxy_update",
  deleteProxy: "proxy_delete",
  checkProxy: "proxy_check",
  testProxy: "proxy_test",
  settings: "settings_get",
  setCheckUrl: "settings_set_check_url",
  apiStatus: "api_status",
  configureApi: "api_configure",
  apiToken: "api_token",
  rotateApiToken: "api_token_rotate",
  aiConfig: "ai_config_get",
  setAiConfig: "ai_config_set",
  testAiConfig: "ai_config_test",
  kernelStatus: "kernel_status",
  checkKernelUpdate: "kernel_check_update",
  installKernel: "kernel_install",
  openLogDir: "log_open_dir",
} as const satisfies Record<Exclude<keyof Backend, "kind" | "subscribe">, string>;

export const EVENTS = {
  environment: "environment-changed",
  kernel: "kernel-changed",
} as const satisfies Record<BackendEvent["type"], string>;

async function call<T>(name: keyof typeof COMMANDS, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(COMMANDS[name], args);
  } catch (error) {
    throw toBackendError(error);
  }
}

export function createTauriBackend(): Backend {
  return {
    kind: "tauri",
    environments: (deleted) => call("environments", { filter: { deleted } }),
    createEnvironment: (input) => call("createEnvironment", { input }),
    updateEnvironment: (id, input) => call("updateEnvironment", { id, input }),
    startEnvironment: (id) => call("startEnvironment", { id }),
    stopEnvironment: (id) => call("stopEnvironment", { id }),
    trashEnvironment: (id) => call("trashEnvironment", { id }),
    restoreEnvironment: (id) => call("restoreEnvironment", { id }),
    purgeEnvironment: (id) => call("purgeEnvironment", { id }),
    overview: (id) => call("overview", { id }),
    fingerprintTemplates: () => call("fingerprintTemplates"),
    generateFingerprint: (os, seed = null) => call("generateFingerprint", { os, seed }),
    validateFingerprint: (config) => call("validateFingerprint", { config }),
    groups: () => call("groups"),
    createGroup: (name) => call("createGroup", { name }),
    deleteGroup: (id) => call("deleteGroup", { id }),
    proxies: () => call("proxies"),
    createProxy: (input) => call("createProxy", { input }),
    updateProxy: (id, input) => call("updateProxy", { id, input }),
    deleteProxy: (id) => call("deleteProxy", { id }),
    checkProxy: (id) => call("checkProxy", { id }),
    testProxy: (input, id) => call("testProxy", { input, id }),
    settings: () => call("settings"),
    setCheckUrl: (url) => call("setCheckUrl", { url }),
    apiStatus: () => call("apiStatus"),
    configureApi: (enabled, port) => call("configureApi", { enabled, port }),
    apiToken: () => call("apiToken"),
    rotateApiToken: () => call("rotateApiToken"),
    aiConfig: () => call("aiConfig"),
    setAiConfig: (input) => call("setAiConfig", { input }),
    testAiConfig: (input) => call("testAiConfig", { input }),
    kernelStatus: () => call("kernelStatus"),
    checkKernelUpdate: () => call("checkKernelUpdate"),
    installKernel: () => call("installKernel"),
    openLogDir: () => call("openLogDir"),
    subscribe: async (listener) => {
      const stops = await Promise.all([
        listen<{ id: string }>(EVENTS.environment, ({ payload }) =>
          listener({ type: "environment", id: payload.id }),
        ),
        listen<KernelStatus>(EVENTS.kernel, ({ payload }) =>
          listener({ type: "kernel", status: payload }),
        ),
      ]);
      return () => stops.forEach((stop) => stop());
    },
  };
}
