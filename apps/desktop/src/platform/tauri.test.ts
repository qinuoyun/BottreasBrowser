import { readFileSync } from "node:fs";
import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
const listen = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen }));

import { COMMANDS, createTauriBackend, EVENTS } from "./tauri";
import type { BackendEvent, EnvInput } from "./types";

const backend = createTauriBackend();
beforeEach(() => {
  invoke.mockReset().mockResolvedValue(null);
  listen.mockReset();
});

describe("Tauri 后端", () => {
  it("按约定传命令名和参数", async () => {
    const input = { name: "店铺" } as EnvInput;
    await backend.environments(true);
    await backend.updateEnvironment("e1", input);
    await backend.configureApi(true, 17890);
    await backend.setCheckUrl(null);
    expect(invoke.mock.calls).toEqual([
      ["env_list", { filter: { deleted: true } }],
      ["env_update", { id: "e1", input }],
      ["api_configure", { enabled: true, port: 17890 }],
      ["settings_set_check_url", { url: null }],
    ]);
  });

  it("把各种错误统一成代码加说明", async () => {
    invoke.mockRejectedValueOnce({ code: "proxy_auth", message: "代理用户名或密码不正确" });
    await expect(backend.startEnvironment("e1")).rejects.toMatchObject({
      code: "proxy_auth",
      message: "代理用户名或密码不正确",
    });
    invoke.mockRejectedValueOnce("command env_stop not found");
    await expect(backend.stopEnvironment("e1")).rejects.toMatchObject({ code: "unknown" });
  });

  it("转发两种事件，取消订阅时都停止监听", async () => {
    const handlers = new Map<string, (event: { payload: unknown }) => void>();
    const stop = vi.fn();
    listen.mockImplementation((name: string, handler: (event: { payload: unknown }) => void) => {
      handlers.set(name, handler);
      return Promise.resolve(stop);
    });
    const events: BackendEvent[] = [];
    const unsubscribe = await backend.subscribe((event) => events.push(event));
    handlers.get(EVENTS.environment)?.({ payload: { id: "e1" } });
    handlers.get(EVENTS.kernel)?.({ payload: { state: "missing" } });
    expect(events).toEqual([
      { type: "environment", id: "e1" },
      { type: "kernel", status: { state: "missing" } },
    ]);
    unsubscribe();
    expect(stop).toHaveBeenCalledTimes(2);
  });

  it("COMMANDS.md 写全了所有命令和事件，没有多余的命令", () => {
    const doc = readFileSync("COMMANDS.md", "utf8");
    const documented = [...doc.matchAll(/^\| `([a-z_]+)` \|/gm)].map((match) => match[1]);
    expect(documented.toSorted()).toEqual(Object.values(COMMANDS).toSorted());
    for (const event of Object.values(EVENTS)) expect(doc).toContain(`\`${event}\``);
  });
});
