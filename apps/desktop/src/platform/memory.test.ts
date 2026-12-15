import { beforeEach, describe, expect, it } from "vitest";
import { createMemoryBackend, type MemoryBackend } from "./memory";
import type { EnvInput, ProxyInput, RunState } from "./types";

const env = (over: Partial<EnvInput> = {}): EnvInput => ({
  name: "店铺",
  color: "#4F7CFF",
  group_id: null,
  note: "",
  proxy_id: null,
  start_url: null,
  tags: [],
  ...over,
});

const proxy = (over: Partial<ProxyInput> = {}): ProxyInput => ({
  name: "出口",
  scheme: "socks5",
  host: "proxy.example",
  port: 1080,
  username: "user",
  password: "s3cret-pw",
  ...over,
});

let backend: MemoryBackend;
beforeEach(() => {
  backend = createMemoryBackend({ timeScale: 0.001 });
});

const find = async (id: string) => {
  const view = (await backend.environments(false)).find((e) => e.id === id);
  if (!view) throw new Error("列表里没有这个环境");
  return view;
};

describe("环境生命周期", () => {
  it("启动和停止依次经过中间状态，并记录启动时间", async () => {
    const { id } = await backend.createEnvironment(env());
    const seen: Promise<RunState>[] = [];
    await backend.subscribe((event) => {
      if (event.type === "environment") seen.push(find(id).then((e) => e.state));
    });
    await backend.startEnvironment(id);
    expect((await find(id)).last_started_at).toBeGreaterThan(0);
    await backend.stopEnvironment(id);
    expect(await Promise.all(seen)).toEqual(["starting", "running", "stopping", "stopped"]);
  });

  it("代理检测失败时不启动，状态回到已停止", async () => {
    const { id: proxy_id } = await backend.createProxy(proxy());
    const { id } = await backend.createEnvironment(env({ proxy_id }));
    backend.simulate.proxyFault(proxy_id, { kind: "auth" });
    await expect(backend.startEnvironment(id)).rejects.toMatchObject({ code: "proxy_auth" });
    expect(await find(id)).toMatchObject({ state: "stopped", last_started_at: null });
  });

  it("运行中改代理需要重启，改回去就不需要", async () => {
    const a = await backend.createProxy(proxy());
    const b = await backend.createProxy(proxy({ name: "另一个" }));
    const { id } = await backend.createEnvironment(env({ proxy_id: a.id }));
    await backend.startEnvironment(id);
    await backend.updateEnvironment(id, env({ proxy_id: b.id }));
    expect((await find(id)).restart_required).toBe(true);
    await backend.updateEnvironment(id, env({ proxy_id: a.id }));
    expect((await find(id)).restart_required).toBe(false);
    await backend.updateProxy(a.id, proxy({ port: 1081 }));
    expect((await find(id)).restart_required).toBe(true);
    await backend.stopEnvironment(id);
    await backend.startEnvironment(id);
    expect((await find(id)).restart_required).toBe(false);
  });

  it("运行中断开代理只标记异常，不停止环境", async () => {
    const { id: proxy_id } = await backend.createProxy(proxy());
    const { id } = await backend.createEnvironment(env({ proxy_id }));
    await backend.startEnvironment(id);
    backend.simulate.proxyFault(proxy_id, { kind: "connect", detail: "连接被拒绝" });
    expect(await find(id)).toMatchObject({ state: "running", proxy_error: { kind: "connect" } });
  });

  it("异常退出后可以再次启动", async () => {
    const { id } = await backend.createEnvironment(env());
    await backend.startEnvironment(id);
    backend.simulate.crash(id);
    expect((await find(id)).state).toBe("crashed");
    await backend.startEnvironment(id);
    expect((await find(id)).state).toBe("running");
  });

  it("内核缺失或损坏时不启动，重新安装后恢复", async () => {
    const { id } = await backend.createEnvironment(env());
    backend.simulate.kernel("missing");
    await expect(backend.startEnvironment(id)).rejects.toMatchObject({ code: "kernel_missing" });
    backend.simulate.kernel("corrupt");
    await expect(backend.startEnvironment(id)).rejects.toMatchObject({ code: "kernel_corrupt" });
    expect((await backend.installKernel()).state).toBe("ready");
    await backend.startEnvironment(id);
  });

  it("数据目录被占用时不启动", async () => {
    const { id } = await backend.createEnvironment(env());
    backend.simulate.environmentFault(id, "locked");
    await expect(backend.startEnvironment(id)).rejects.toMatchObject({ code: "conflict" });
  });

  it("运行中不能删除；只有回收站里的才能彻底删除", async () => {
    const { id } = await backend.createEnvironment(env());
    await backend.startEnvironment(id);
    await expect(backend.trashEnvironment(id)).rejects.toMatchObject({ code: "conflict" });
    await backend.stopEnvironment(id);
    await expect(backend.purgeEnvironment(id)).rejects.toMatchObject({ code: "conflict" });
    await backend.trashEnvironment(id);
    await expect(backend.startEnvironment(id)).rejects.toMatchObject({ code: "conflict" });
    await backend.purgeEnvironment(id);
    expect(await backend.environments(true)).toEqual([]);
  });
});

describe("代理", () => {
  it("从不返回密码；省略时保留，空字符串时清除", async () => {
    const created = await backend.createProxy(proxy());
    const { id } = created;
    const updated = await backend.updateProxy(id, proxy({ password: undefined }));
    expect(JSON.stringify([created, updated, await backend.proxies()])).not.toMatch(
      /s3cret|password/,
    );
    expect(backend.simulate.hasPassword(id)).toBe(true);
    await backend.updateProxy(id, proxy({ password: "" }));
    expect(backend.simulate.hasPassword(id)).toBe(false);
  });

  it("仍被使用时不能删除，回收站里的也算", async () => {
    const { id: proxy_id } = await backend.createProxy(proxy());
    const { id } = await backend.createEnvironment(env({ proxy_id }));
    await backend.trashEnvironment(id);
    await expect(backend.deleteProxy(proxy_id)).rejects.toMatchObject({ code: "conflict" });
    await backend.purgeEnvironment(id);
    await backend.deleteProxy(proxy_id);
    expect(await backend.proxies()).toEqual([]);
  });

  it("钥匙串拒绝访问时不留下没有密码的记录", async () => {
    backend.simulate.keychainDenied(true);
    await expect(backend.createProxy(proxy())).rejects.toMatchObject({ code: "secret" });
    expect(await backend.proxies()).toEqual([]);
  });

  it("检测失败会清掉旧的出口，但保留检测时间", async () => {
    const { id } = await backend.createProxy(proxy());
    await backend.checkProxy(id);
    expect((await backend.proxies())[0]?.last_exit_ip).toBeTruthy();
    backend.simulate.proxyFault(id, { kind: "timeout" });
    await expect(backend.checkProxy(id)).rejects.toMatchObject({ code: "proxy_timeout" });
    const [after] = await backend.proxies();
    expect(after).toMatchObject({ last_exit_ip: null, last_exit_country: null });
    expect(after?.last_check_at).toBeGreaterThan(0);
  });

  it("保存前检测不留下任何记录", async () => {
    const { id } = await backend.createProxy(proxy());
    const before = await backend.proxies();
    await expect(backend.testProxy(proxy(), null)).resolves.toHaveProperty("ip");
    backend.simulate.proxyFault(id, { kind: "auth" });
    await expect(backend.testProxy(proxy(), id)).rejects.toMatchObject({ code: "proxy_auth" });
    expect(await backend.proxies()).toEqual(before);
  });
});

describe("分组和设置", () => {
  it("删除分组后，组内环境变为未分组", async () => {
    const group = await backend.createGroup("欧洲站");
    const { id } = await backend.createEnvironment(env({ group_id: group.id }));
    await backend.deleteGroup(group.id);
    expect((await find(id)).group_id).toBeNull();
  });

  it("重新生成令牌后旧令牌失效", async () => {
    await backend.configureApi(true, 17890);
    const old = await backend.apiToken();
    expect(await backend.rotateApiToken()).not.toBe(old);
    expect(await backend.apiToken()).not.toBe(old);
  });

  it("端口被占用时保持原来的配置", async () => {
    backend.simulate.portBusy(true);
    await expect(backend.configureApi(true, 17890)).rejects.toMatchObject({ code: "port_in_use" });
    expect((await backend.apiStatus()).enabled).toBe(false);
  });

  it("磁盘空间不足时保留已安装的内核", async () => {
    const before = await backend.kernelStatus();
    backend.simulate.diskFull(true);
    await expect(backend.installKernel()).rejects.toMatchObject({ code: "disk_full" });
    expect(await backend.kernelStatus()).toEqual(before);
  });
});
