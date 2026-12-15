import { expect, it } from "vitest";
import { demoData } from "../platform/demo";
import type { EnvView } from "../platform/types";
import { EMPTY_QUERY, filterRows, type EnvQuery, type EnvRow } from "./filter";

const { environments, proxies, states } = demoData();
const rows: EnvRow[] = environments
  .filter((env) => env.deleted_at === null)
  .map((env) => {
    const state = states?.[env.id] ?? "stopped";
    const restart_required = env.id === "env-2";
    const view: EnvView = { ...env, state, proxy_error: null, restart_required };
    return {
      env: view,
      state,
      proxy: proxies.find((proxy) => proxy.id === env.proxy_id) ?? null,
      startError: null,
    };
  });

const ids = (query: Partial<EnvQuery>) =>
  filterRows(rows, { ...EMPTY_QUERY, ...query }).map((row) => row.env.id);

it("按文字、分组、标签、状态和网络筛选，条件同时生效", () => {
  expect(ids({})).toHaveLength(11);
  expect(ids({ text: "木里 美国" })).toEqual(["env-1", "env-9"]);
  expect(ids({ text: "203.0.113.24" })).toEqual(["env-1", "env-9"]);
  expect(ids({ text: "办公室" })).toEqual(["env-4"]);
  expect(ids({ group: "none" })).toEqual(["env-11"]);
  expect(ids({ network: "direct" })).toEqual(["env-4", "env-11"]);
  expect(ids({ status: "attention" })).toEqual(["env-2", "env-3"]);
  expect(ids({ group: "g-home", tag: "店铺", status: "running" })).toEqual(["env-1", "env-2"]);
});
