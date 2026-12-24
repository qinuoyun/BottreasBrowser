import { useMemo, useState } from "react";
import {
  canStart,
  canStop,
  EMPTY_QUERY,
  filterRows,
  nextSort,
  sortRows,
  type EnvQuery,
  type EnvRow,
  type EnvSort,
} from "../../lib/filter";
import { toBackendError, type EnvView } from "../../platform/types";
import { useActions, useAppState, useBackend } from "../../state/context";
import { shownState } from "../../state/store";
import { Button, IconButton, Notice, Page, SelectAll } from "../../ui/components";
import { Icon } from "../../ui/icons";
import { Pager, usePager } from "../../ui/Pager";
import { toast } from "../../ui/toast";
import { BatchPanel } from "./BatchPanel";
import { EnvBulkDialog } from "./EnvBulkDialog";
import { EnvDialog } from "./EnvDialog";
import { EnvItem } from "./EnvItem";

type Open = { type: "new" | "bulk" } | { type: "edit"; env: EnvView } | null;

export function EnvironmentsView() {
  const backend = useBackend();
  const { start, stop, restart, startMany, stopMany, refresh } = useActions();
  const loaded = useAppState((state) => state.loaded);
  const environments = useAppState((state) => state.environments);
  const proxies = useAppState((state) => state.proxies);
  const groups = useAppState((state) => state.groups);
  const pending = useAppState((state) => state.pending);
  const startErrors = useAppState((state) => state.startErrors);
  const kernel = useAppState((state) => state.kernel);
  const batchBusy = useAppState((state) => state.batch !== null && !state.batch.finished);

  const [query, setQuery] = useState<EnvQuery>(EMPTY_QUERY);
  const [checked, setChecked] = useState<ReadonlySet<string>>(new Set());
  const [open, setOpen] = useState<Open>(null);

  const rows = useMemo<EnvRow[]>(
    () =>
      environments.map((env) => ({
        env,
        state: shownState(env, pending),
        proxy: proxies.find((proxy) => proxy.id === env.proxy_id) ?? null,
        startError: startErrors[env.id] ?? null,
      })),
    [environments, pending, proxies, startErrors],
  );
  const [sort, setSort] = useState<EnvSort>(null);
  const [filterOpen, setFilterOpen] = useState(false);
  const visible = useMemo(() => sortRows(filterRows(rows, query), sort), [rows, query, sort]);
  const pager = usePager(visible);
  const pageIds = pager.items.map((row) => row.env.id);
  const tags = useMemo(
    () => [...new Set(environments.flatMap((env) => env.tags))].sort((a, b) => a.localeCompare(b, "zh")),
    [environments],
  );
  // 被筛掉的不参与批量操作，免得动到看不见的环境。
  const selected = visible.filter((row) => checked.has(row.env.id));
  const startable = selected.filter(canStart);
  const stoppable = selected.filter(canStop);
  const running = rows.filter((row) => row.state === "running").length;
  const filterCount = [query.group, query.tag, query.status, query.network].filter(Boolean).length;
  const filtered = JSON.stringify(query) !== JSON.stringify(EMPTY_QUERY);
  const change = (patch: Partial<EnvQuery>) => {
    setQuery((current) => ({ ...current, ...patch }));
    pager.setPage(1);
  };
  const sortHeader = (key: "name" | "started", label: string, className?: string) => {
    const active = sort?.key === key;
    return (
      <span
        role="columnheader"
        className={className}
        data-sort
        aria-sort={active ? (sort.desc ? "descending" : "ascending") : "none"}
      >
        <button type="button" className="sort" onClick={() => setSort(nextSort(sort, key))}>
          {label}
          <span className="sort__arrows" aria-hidden="true" />
        </button>
      </span>
    );
  };

  const select = (ids: string[], on: boolean) =>
    setChecked((current) => {
      const next = new Set(current);
      for (const id of ids) {
        if (on) next.add(id);
        else next.delete(id);
      }
      return next;
    });

  async function report(env: EnvView, verb: string, action: (id: string) => ReturnType<typeof start>) {
    const error = await action(env.id);
    if (error) toast(`“${env.name}”${verb}失败：${error.message}`, { tone: "error" });
  }

  async function trash(env: EnvView) {
    try {
      await backend.trashEnvironment(env.id);
      select([env.id], false);
      toast(`已把“${env.name}”移入回收站`, {
        action: {
          label: "撤销",
          run: () => void backend.restoreEnvironment(env.id).then(refresh, showError),
        },
      });
    } catch (error) {
      showError(error);
    }
    await refresh();
  }

  return (
    <Page
      fill
      title="环境"
      subtitle={loaded ? `共 ${rows.length} 个，${running} 个运行中` : "正在读取…"}
      actions={
        <>
          <IconButton icon="refresh" label="刷新" onClick={() => void refresh()} />
          {rows.length ? (
            <>
              <label className="searchbox">
                <Icon name="search" size={16} />
                <input
                  type="search"
                  data-search
                  aria-label="搜索环境"
                  placeholder="搜索名称、备注、标签或 IP"
                  value={query.text}
                  onChange={(event) => change({ text: event.target.value })}
                />
              </label>
              <Button aria-expanded={filterOpen} onClick={() => setFilterOpen(!filterOpen)}>
                <Icon name="filter" size={16} />
                筛选{filterCount ? ` ${filterCount}` : ""}
              </Button>
            </>
          ) : null}
          <Button onClick={() => setOpen({ type: "bulk" })}>批量与 CSV</Button>
          <Button variant="primary" onClick={() => setOpen({ type: "new" })}>
            <Icon name="plus" size={16} />
            新建环境
          </Button>
        </>
      }
    >
      {kernel && kernel.state !== "ready" ? (
        <Notice action={<a href="#/settings">去设置</a>}>
          {kernel.state === "missing"
            ? "还没有安装浏览器内核，环境暂时不能启动。"
            : "浏览器内核校验失败，需要重新下载后才能启动环境。"}
        </Notice>
      ) : null}
      <BatchPanel />
      {rows.length ? (
        <section className="card tablecard" aria-label="环境列表">
          {filterOpen ? (
            <div className="filters" role="group" aria-label="筛选条件">
              <select
                className="input"
                aria-label="按分组筛选"
                value={query.group}
                onChange={(event) => change({ group: event.target.value })}
              >
                <option value="">全部分组</option>
                {groups.map((group) => (
                  <option key={group.id} value={group.id}>
                    {group.name}
                  </option>
                ))}
                <option value="none">未分组</option>
              </select>
              <select
                className="input"
                aria-label="按标签筛选"
                value={query.tag}
                onChange={(event) => change({ tag: event.target.value })}
              >
                <option value="">全部标签</option>
                {tags.map((tag) => (
                  <option key={tag}>{tag}</option>
                ))}
              </select>
              <select
                className="input"
                aria-label="按状态筛选"
                value={query.status}
                onChange={(event) => change({ status: event.target.value as EnvQuery["status"] })}
              >
                <option value="">全部状态</option>
                <option value="running">运行中</option>
                <option value="stopped">未运行</option>
                <option value="attention">需要处理</option>
              </select>
              <select
                className="input"
                aria-label="按网络筛选"
                value={query.network}
                onChange={(event) => change({ network: event.target.value as EnvQuery["network"] })}
              >
                <option value="">全部网络</option>
                <option value="direct">直连</option>
                <option value="proxy">使用代理</option>
              </select>
            </div>
          ) : null}
          {visible.length ? (
            <div className="table-scroll">
              <div role="table" aria-label="环境" className="table table--env">
                <div role="row" className="table__head">
                  <span role="columnheader" className="cell-check">
                    <SelectAll
                      label="选择本页全部环境"
                      selected={pageIds.filter((id) => checked.has(id)).length}
                      total={pageIds.length}
                      onChange={(all) => select(pageIds, all)}
                    />
                  </span>
                  <span role="columnheader">序号</span>
                  {sortHeader("name", "环境")}
                  <span role="columnheader">启停</span>
                  <span role="columnheader">代理</span>
                  <span role="columnheader">分组与标签</span>
                  <span role="columnheader" className="cell-note">
                    备注
                  </span>
                  {sortHeader("started", "最近启动")}
                  <span role="columnheader">操作</span>
                </div>
                {pager.items.map((row, index) => (
                  <EnvItem
                    key={row.env.id}
                    row={row}
                    index={pager.offset + index + 1}
                    group={groups.find((group) => group.id === row.env.group_id)}
                    selected={checked.has(row.env.id)}
                    onSelect={(on) => select([row.env.id], on)}
                    onStart={() => void report(row.env, "启动", start)}
                    onStop={() => void report(row.env, "停止", stop)}
                    onRestart={() => void report(row.env, "重启", restart)}
                    onEdit={() => setOpen({ type: "edit", env: row.env })}
                    onTrash={() => void trash(row.env)}
                  />
                ))}
              </div>
            </div>
          ) : (
            <div className="empty">
              <p>没有符合条件的环境。</p>
              {filtered ? <Button onClick={() => change(EMPTY_QUERY)}>清除筛选</Button> : null}
            </div>
          )}
          <footer className="tablefoot">
            <div className="row-actions">
              <Button
                size="sm"
                disabled={!startable.length || batchBusy}
                onClick={() => startMany(startable.map((row) => row.env.id))}
              >
                批量启动{startable.length ? ` ${startable.length} 个` : ""}
              </Button>
              <Button
                size="sm"
                disabled={!stoppable.length || batchBusy}
                onClick={() => stopMany(stoppable.map((row) => row.env.id))}
              >
                批量停止{stoppable.length ? ` ${stoppable.length} 个` : ""}
              </Button>
              {selected.length ? (
                <Button
                  size="sm"
                  onClick={() =>
                    void backend
                      .autoAssignProxies(selected.map((r) => r.env.id))
                      .then((n) => {
                        toast(`已为 ${n} 个环境自动分配代理`);
                        return refresh();
                      }, showError)
                  }
                >
                  自动配代理
                </Button>
              ) : null}
              <span className="muted" aria-live="polite">
                {selected.length ? `已选 ${selected.length} 个` : ""}
              </span>
            </div>
            <Pager pager={pager} />
          </footer>
        </section>
      ) : loaded ? (
        <section className="card empty">
          <h2>还没有环境</h2>
          <p>每个环境有自己的登录状态和代理。给每个店铺或账号建一个，登录后互不影响。</p>
          <Button variant="primary" onClick={() => setOpen({ type: "new" })}>
            新建第一个环境
          </Button>
        </section>
      ) : null}
      {open?.type === "bulk" ? <EnvBulkDialog onClose={() => setOpen(null)} /> : null}
      {open?.type === "new" || open?.type === "edit" ? (
        <EnvDialog
          env={open.type === "edit" ? open.env : null}
          knownTags={tags}
          onClose={() => setOpen(null)}
        />
      ) : null}
    </Page>
  );
}

function showError(error: unknown) {
  toast(toBackendError(error).message, { tone: "error" });
}
