import { useState } from "react";
import { useAppState } from "../state/context";
import { IconButton } from "./components";
import { Icon, type IconName } from "./icons";

export interface NavItem {
  hash: string;
  label: string;
  icon: IconName;
  /** 排在“其它”小标题下面。 */
  other?: boolean;
}

const KEY = "bottreas-sidebar";

export function Sidebar({ items, current }: { items: readonly NavItem[]; current: string }) {
  const [collapsed, setCollapsed] = useState(() => localStorage.getItem(KEY) === "collapsed");

  function toggle() {
    localStorage.setItem(KEY, collapsed ? "open" : "collapsed");
    setCollapsed(!collapsed);
  }

  const links = (other: boolean) =>
    items
      .filter((item) => Boolean(item.other) === other)
      .map(({ hash, label, icon }) => (
        <a key={hash} href={hash} title={label} aria-current={hash === current ? "page" : undefined}>
          <Icon name={icon} size={19} />
          <span className="sidebar__label">{label}</span>
        </a>
      ));

  return (
    <aside className="sidebar" data-collapsed={collapsed || undefined}>
      <div className="sidebar__head" data-tauri-drag-region>
        <span className="logo">
          <img src="/logo.png" alt="" />
          <span className="sidebar__label">BottreasBrowser</span>
        </span>
      </div>
      <nav aria-label="主导航">
        {links(false)}
        <p className="sidebar__group">其它</p>
        {links(true)}
      </nav>
      <Summary />
      <div className="sidebar__toggle">
        <IconButton
          icon={collapsed ? "forward" : "back"}
          label={collapsed ? "展开侧栏" : "收起侧栏"}
          aria-expanded={!collapsed}
          onClick={toggle}
        />
      </div>
    </aside>
  );
}

function Summary() {
  const total = useAppState((state) => state.environments.length);
  const running = useAppState(
    (state) => state.environments.filter((env) => env.state === "running").length,
  );
  const kernel = useAppState((state) => state.kernel);
  const version =
    kernel?.state === "missing" ? "未安装" : kernel?.state === "corrupt" ? "需重新下载" : kernel?.version;
  return (
    <dl className="summary">
      <div>
        <dt>环境数</dt>
        <dd>{total}</dd>
      </div>
      <div>
        <dt>启动数</dt>
        <dd>{running}</dd>
      </div>
      <div>
        <dt>内核</dt>
        <dd>{version ?? "—"}</dd>
      </div>
    </dl>
  );
}
