import type { BackendError, EnvView, Proxy } from "../platform/types";
import type { ShownState } from "../state/store";

export interface EnvQuery {
  text: string;
  /** "" 表示全部，"none" 表示未分组。 */
  group: string;
  tag: string;
  status: "" | "running" | "stopped" | "attention";
  network: "" | "direct" | "proxy";
}

export const EMPTY_QUERY: EnvQuery = { text: "", group: "", tag: "", status: "", network: "" };

export interface EnvRow {
  env: EnvView;
  state: ShownState;
  proxy: Proxy | null;
  startError: BackendError | null;
}

/** 需要用户处理：异常退出、启动失败、代理异常、需要重启。 */
export function needsAttention({ env, state, startError }: EnvRow): boolean {
  return (
    state === "crashed" || startError !== null || env.proxy_error !== null || env.restart_required
  );
}

export function filterRows(rows: readonly EnvRow[], query: EnvQuery): EnvRow[] {
  const words = query.text.toLowerCase().split(/\s+/).filter(Boolean);
  return rows.filter((row) => {
    const { env, state, proxy } = row;
    if (query.group && (env.group_id ?? "none") !== query.group) return false;
    if (query.tag && !env.tags.includes(query.tag)) return false;
    if (query.network && (env.proxy_id === null) !== (query.network === "direct")) return false;
    if (query.status === "running" && state !== "running") return false;
    if (query.status === "stopped" && state !== "stopped" && state !== "crashed") return false;
    if (query.status === "attention" && !needsAttention(row)) return false;
    const haystack = [env.name, env.note, ...env.tags, proxy?.name, proxy?.last_exit_ip]
      .join("\n")
      .toLowerCase();
    return words.every((word) => haystack.includes(word));
  });
}

export const canStart = ({ state }: EnvRow) => state === "stopped" || state === "crashed";
export const canStop = ({ state }: EnvRow) => state === "running";
