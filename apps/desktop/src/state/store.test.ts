import { beforeEach, describe, expect, it } from "vitest";
import { createMemoryBackend, type MemoryBackend } from "../platform/memory";
import type { EnvInput } from "../platform/types";
import { createAppStore, shownState, type AppStore } from "./store";

const input = (name: string): EnvInput => ({
  name,
  color: "#4F7CFF",
  group_id: null,
  note: "",
  proxy_id: null,
  start_url: null,
  tags: [],
});

let backend: MemoryBackend;
let store: AppStore;
let ids: string[];

beforeEach(async () => {
  backend = createMemoryBackend({ timeScale: 0.005 });
  const created = [];
  for (let i = 1; i <= 8; i++) created.push(await backend.createEnvironment(input(`店铺 ${i}`)));
  ids = created.map((env) => env.id);
  store = createAppStore(backend);
  await store.getState().refresh();
});

const states = async () => (await backend.environments(false)).map((env) => env.state);

async function watchPeak(action: () => Promise<unknown>): Promise<number> {
  let peak = 0;
  const reads: Promise<void>[] = [];
  const stop = await backend.subscribe(() => {
    reads.push(
      states().then((all) => {
        peak = Math.max(peak, all.filter((state) => state === "starting").length);
      }),
    );
  });
  await action();
  await Promise.all(reads);
  stop();
  return peak;
}

describe("批量启动", () => {
  it("同时启动中的不超过 3 个，期间单独启动的也算在内", async () => {
    const { startMany, start } = store.getState();
    const peak = await watchPeak(() => Promise.all([startMany(ids.slice(0, 6)), start(ids[7]!)]));
    expect(peak).toBe(3);
    expect((await states()).filter((s) => s === "running")).toHaveLength(7);
  });

  it("失败的不影响其余，结束后汇总名称和原因", async () => {
    backend.simulate.environmentFault(ids[0]!, "locked");
    backend.simulate.environmentFault(ids[4]!, "timeout");
    await store.getState().startMany(ids);
    const { batch, startErrors } = store.getState();
    expect(batch).toMatchObject({ kind: "start", total: 8, succeeded: 6, finished: true });
    expect(batch?.failed.map((f) => [f.name, f.error.code]).toSorted()).toEqual([
      ["店铺 1", "conflict"],
      ["店铺 5", "browser"],
    ]);
    expect(startErrors[ids[0]!]?.message).toContain("4821");
    await store.getState().start(ids[0]!);
    expect(store.getState().startErrors[ids[0]!]).toBeUndefined();
  });

  it("取消后不再启动排队的，已经开始的继续完成", async () => {
    const run = store.getState().startMany(ids);
    await new Promise((resolve) => setTimeout(resolve));
    expect(store.getState().environments.map((e) => shownState(e, store.getState().pending)))
      .toContain("queued");
    store.getState().cancelBatch();
    await run;
    expect(store.getState().batch).toMatchObject({ succeeded: 3, cancelled: 5, failed: [] });
    expect((await states()).filter((s) => s === "running")).toHaveLength(3);
    expect(store.getState().pending).toEqual({});
  });
});

it("批量停止全部停下", async () => {
  await store.getState().startMany(ids.slice(0, 4));
  await store.getState().stopMany(ids.slice(0, 4));
  expect(store.getState().batch).toMatchObject({ kind: "stop", succeeded: 4, finished: true });
  expect(new Set(await states())).toEqual(new Set(["stopped"]));
});

it("重启后环境在运行", async () => {
  await store.getState().start(ids[0]!);
  await store.getState().restart(ids[0]!);
  expect((await states())[0]).toBe("running");
});

it("连续的刷新请求合并，结果包含最后一次修改", async () => {
  const first = store.getState().refresh();
  await backend.createEnvironment(input("新的"));
  await Promise.all([first, store.getState().refresh(), store.getState().refresh()]);
  expect(store.getState().environments.at(-1)?.name).toBe("新的");
});

it("读取失败时保留旧数据并给出原因", async () => {
  backend.environments = () => Promise.reject(new Error("数据库错误"));
  await store.getState().refresh();
  expect(store.getState().loadError?.message).toBe("数据库错误");
  expect(store.getState().environments).toHaveLength(8);
});
