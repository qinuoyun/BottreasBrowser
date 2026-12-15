import { createStore, type StoreApi } from "zustand/vanilla";
import { createQueue } from "../lib/queue";
import {
  toBackendError,
  type Backend,
  type BackendError,
  type CheckResult,
  type EnvView,
  type Group,
  type KernelStatus,
  type Proxy,
  type RunState,
} from "../platform/types";

/** 处于启动中的环境最多几个。单个启动、重启和批量启动共用。 */
const MAX_STARTING = 3;
const MAX_CHECKING = 5;

export type Pending = "queued" | "starting" | "stopping";
export type ShownState = RunState | "queued";

export interface Batch {
  kind: "start" | "stop";
  total: number;
  succeeded: number;
  cancelled: number;
  failed: { id: string; name: string; error: BackendError }[];
  finished: boolean;
}

export type ProxyCheck =
  | { status: "checking" }
  | { status: "ok"; result: CheckResult }
  | { status: "failed"; error: BackendError };

export interface AppState {
  loaded: boolean;
  /** 最近一次读取失败的原因。此时列表里是旧数据。 */
  loadError: BackendError | null;
  environments: EnvView[];
  trash: EnvView[];
  groups: Group[];
  proxies: Proxy[];
  kernel: KernelStatus | null;
  /** 界面已发出、后端状态还没反映的操作。 */
  pending: Readonly<Record<string, Pending>>;
  /** 核心不保存启动失败的原因，由界面记到下次启动。 */
  startErrors: Readonly<Record<string, BackendError>>;
  /** 本次打开应用以来的检测结果。 */
  checks: Readonly<Record<string, ProxyCheck>>;
  batch: Batch | null;

  refresh: () => Promise<void>;
  setKernel: (kernel: KernelStatus) => void;
  /** 返回失败原因；成功或被取消时返回 null。 */
  start: (id: string) => Promise<BackendError | null>;
  stop: (id: string) => Promise<BackendError | null>;
  restart: (id: string) => Promise<BackendError | null>;
  startMany: (ids: readonly string[]) => Promise<void>;
  stopMany: (ids: readonly string[]) => Promise<void>;
  /** 不再启动还在排队的。 */
  cancelBatch: () => void;
  dismissBatch: () => void;
  checkProxies: (ids: readonly string[]) => Promise<{ ok: number; failed: number }>;
  /** 代理改过之后，旧的检测结果不再算数。 */
  forgetCheck: (id: string) => void;
}

export type AppStore = StoreApi<AppState>;

export function shownState(env: EnvView, pending: AppState["pending"]): ShownState {
  return pending[env.id] ?? env.state;
}

function without<T>(record: Readonly<Record<string, T>>, id: string): Record<string, T> {
  return Object.fromEntries(Object.entries(record).filter(([key]) => key !== id));
}

export function createAppStore(backend: Backend): AppStore {
  const starts = createQueue(MAX_STARTING);
  const checks = createQueue(MAX_CHECKING);
  let reading: Promise<void> | null = null;
  let readAgain = false;
  let batchAbort: AbortController | null = null;

  return createStore<AppState>()((set, get) => {
    const setPending = (id: string, value: Pending | null) =>
      set(({ pending }) => ({
        pending: value ? { ...pending, [id]: value } : without(pending, id),
      }));

    async function readAll() {
      try {
        const [environments, trash, groups, proxies, kernel] = await Promise.all([
          backend.environments(false),
          backend.environments(true),
          backend.groups(),
          backend.proxies(),
          backend.kernelStatus(),
        ]);
        set({ loaded: true, loadError: null, environments, trash, groups, proxies, kernel });
      } catch (error) {
        set({ loaded: true, loadError: toBackendError(error) });
      }
    }

    type Outcome = { status: "ok" } | { status: "cancelled" } | { status: "failed"; error: BackendError };

    async function settle(id: string) {
      await get().refresh();
      setPending(id, null);
    }

    async function startOne(id: string, signal?: AbortSignal): Promise<Outcome> {
      setPending(id, "queued");
      set(({ startErrors }) => ({ startErrors: without(startErrors, id) }));
      try {
        await starts.run(async () => {
          setPending(id, "starting");
          try {
            await backend.startEnvironment(id);
          } finally {
            // 先更新显示再让出位置，否则界面上会短暂多出一个启动中的。
            await settle(id);
          }
        }, signal);
        return { status: "ok" };
      } catch (reason) {
        if (signal?.aborted && reason === signal.reason) {
          setPending(id, null);
          return { status: "cancelled" };
        }
        const error = toBackendError(reason);
        set(({ startErrors }) => ({ startErrors: { ...startErrors, [id]: error } }));
        return { status: "failed", error };
      }
    }

    async function stopOne(id: string): Promise<Outcome> {
      setPending(id, "stopping");
      try {
        await backend.stopEnvironment(id);
        return { status: "ok" };
      } catch (reason) {
        return { status: "failed", error: toBackendError(reason) };
      } finally {
        await settle(id);
      }
    }

    async function runBatch(
      kind: Batch["kind"],
      ids: readonly string[],
      run: (id: string, signal: AbortSignal) => Promise<Outcome>,
    ) {
      const { batch, pending, environments } = get();
      const targets = environments.filter((env) => ids.includes(env.id) && !pending[env.id]);
      if ((batch && !batch.finished) || targets.length === 0) return;
      const abort = new AbortController();
      batchAbort = abort;
      const update = (change: (batch: Batch) => Partial<Batch>) =>
        set(({ batch }) => (batch ? { batch: { ...batch, ...change(batch) } } : {}));
      set({
        batch: { kind, total: targets.length, succeeded: 0, cancelled: 0, failed: [], finished: false },
      });
      await Promise.all(
        targets.map(async ({ id, name }) => {
          const outcome = await run(id, abort.signal);
          update((batch) => {
            if (outcome.status === "ok") return { succeeded: batch.succeeded + 1 };
            if (outcome.status === "cancelled") return { cancelled: batch.cancelled + 1 };
            return { failed: [...batch.failed, { id, name, error: outcome.error }] };
          });
        }),
      );
      update(() => ({ finished: true }));
    }

    const failure = (outcome: Outcome) => (outcome.status === "failed" ? outcome.error : null);

    return {
      loaded: false,
      loadError: null,
      environments: [],
      trash: [],
      groups: [],
      proxies: [],
      kernel: null,
      pending: {},
      startErrors: {},
      checks: {},
      batch: null,

      refresh: () => {
        // 正在读取时再来的请求合并成一次：读完后再读一遍，保证看到最新的修改。
        readAgain = true;
        reading ??= (async () => {
          while (readAgain) {
            readAgain = false;
            await readAll();
          }
          reading = null;
        })();
        return reading;
      },

      setKernel: (kernel) => set({ kernel }),
      start: async (id) => (get().pending[id] ? null : failure(await startOne(id))),
      stop: async (id) => (get().pending[id] ? null : failure(await stopOne(id))),
      restart: async (id) => {
        if (get().pending[id]) return null;
        return failure(await stopOne(id)) ?? failure(await startOne(id));
      },
      startMany: (ids) => runBatch("start", ids, startOne),
      stopMany: (ids) => runBatch("stop", ids, stopOne),
      cancelBatch: () => batchAbort?.abort(),
      dismissBatch: () => set(({ batch }) => (batch?.finished ? { batch: null } : {})),

      checkProxies: async (ids) => {
        const targets = ids.filter((id) => get().checks[id]?.status !== "checking");
        const setCheck = (id: string, check: ProxyCheck) =>
          set(({ checks }) => ({ checks: { ...checks, [id]: check } }));
        targets.forEach((id) => setCheck(id, { status: "checking" }));
        const results = await Promise.all(
          targets.map((id) =>
            checks.run(async () => {
              try {
                setCheck(id, { status: "ok", result: await backend.checkProxy(id) });
                return true;
              } catch (error) {
                setCheck(id, { status: "failed", error: toBackendError(error) });
                return false;
              }
            }),
          ),
        );
        await get().refresh();
        const ok = results.filter(Boolean).length;
        return { ok, failed: results.length - ok };
      },

      forgetCheck: (id) => set(({ checks }) => ({ checks: without(checks, id) })),
    };
  });
}
