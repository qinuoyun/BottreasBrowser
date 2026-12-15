import { useEffect, useState, useSyncExternalStore } from "react";
import type { MemoryBackend } from "./platform/memory";
import type { Backend } from "./platform/types";
import { toggleTheme } from "./lib/theme";
import { useActions, useAppState, useBackend } from "./state/context";
import { Button, IconButton, Notice } from "./ui/components";
import { Sidebar, type NavItem } from "./ui/Sidebar";
import { Toasts } from "./ui/toast";
import { DemoPanel } from "./views/DemoPanel";
import { EnvironmentsView } from "./views/environments/EnvironmentsView";
import { GroupsView } from "./views/GroupsView";
import { ProxiesView } from "./views/proxies/ProxiesView";
import { SettingsView } from "./views/settings/SettingsView";
import { TrashView } from "./views/TrashView";

const PAGES = [
  { hash: "#/", label: "环境", icon: "environments", View: EnvironmentsView },
  { hash: "#/proxies", label: "代理", icon: "proxies", View: ProxiesView },
  { hash: "#/groups", label: "分组", icon: "groups", View: GroupsView },
  { hash: "#/trash", label: "回收站", icon: "trash", View: TrashView, other: true },
  { hash: "#/settings", label: "设置", icon: "settings", View: SettingsView, other: true },
] as const satisfies (NavItem & { View: () => React.ReactNode })[];

/** 核心不通知代理中途断开，有环境在运行时定时重读。 */
const POLL_MS = 5000;

function usePage() {
  const hash = useSyncExternalStore(
    (listener) => {
      window.addEventListener("hashchange", listener);
      return () => window.removeEventListener("hashchange", listener);
    },
    () => location.hash,
  );
  return PAGES.find((page) => page.hash === hash) ?? PAGES[0];
}

/** 首次读取、后端事件、窗口重新获得焦点和定时重读。 */
function useLiveData() {
  const backend = useBackend();
  const { refresh, setKernel } = useActions();
  const running = useAppState((state) => state.environments.some((env) => env.state === "running"));

  useEffect(() => {
    let stopped = false;
    let unsubscribe: (() => void) | undefined;
    const onFocus = () => void refresh();
    // 先订阅再读取，中间发生的变化才不会漏掉。
    backend
      .subscribe((event) => {
        if (event.type === "kernel") setKernel(event.status);
        else void refresh();
      })
      .then((stop) => {
        if (stopped) stop();
        else unsubscribe = stop;
      })
      .catch((error: unknown) => console.error("订阅后端事件失败", error))
      .finally(() => void refresh());
    window.addEventListener("focus", onFocus);
    return () => {
      stopped = true;
      unsubscribe?.();
      window.removeEventListener("focus", onFocus);
    };
  }, [backend, refresh, setKernel]);

  useEffect(() => {
    if (!running) return;
    const timer = setInterval(() => {
      if (!document.hidden) void refresh();
    }, POLL_MS);
    return () => clearInterval(timer);
  }, [running, refresh]);
}

/** Cmd/Ctrl+F 聚焦当前页面的搜索框。弹窗打开时不抢焦点。 */
function useSearchShortcut() {
  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      if (!(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== "f") return;
      const input = document.querySelector<HTMLInputElement>("[data-search]");
      if (!input || document.querySelector("dialog[open]")) return;
      event.preventDefault();
      input.focus();
      input.select();
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);
}

const isMemory = (backend: Backend): backend is MemoryBackend => backend.kind === "memory";

export function App() {
  const backend = useBackend();
  const { refresh } = useActions();
  const loadError = useAppState((state) => state.loadError);
  const { hash, label, View } = usePage();
  const [demoOpen, setDemoOpen] = useState(false);
  useLiveData();
  useSearchShortcut();
  useEffect(() => {
    document.title = `${label} · Bottreas 浏览器`;
  }, [label]);

  return (
    <div className="shell">
      <Sidebar items={PAGES} current={hash} />
      <div className="content">
        <header className="topbar" data-tauri-drag-region>
          {isMemory(backend) ? (
            <button type="button" className="pill" onClick={() => setDemoOpen(true)}>
              <span className="pill__dot" />
              演示数据
            </button>
          ) : null}
          <IconButton icon="theme" label="切换浅色或深色" onClick={toggleTheme} />
        </header>
        <main className="main">
          {loadError ? (
            <Notice
              action={
                <Button size="sm" onClick={() => void refresh()}>
                  重试
                </Button>
              }
            >
              读取数据失败：{loadError.message}
            </Notice>
          ) : null}
          <View key={hash} />
        </main>
      </div>
      <Toasts />
      {demoOpen && isMemory(backend) ? (
        <DemoPanel backend={backend} onClose={() => setDemoOpen(false)} />
      ) : null}
    </div>
  );
}
