import { useEffect, useState } from "react";
import { countryName, proxyAddress, timeAgo } from "../../lib/format";
import {
  toBackendError,
  type Proxy,
  type ProxySubscription,
  type Scheme,
} from "../../platform/types";
import { useActions, useAppState, useBackend } from "../../state/context";
import type { ProxyCheck } from "../../state/store";
import { Badge, Button, ConfirmDialog, Field, IconButton, Page, SelectAll } from "../../ui/components";
import { Icon } from "../../ui/icons";
import { Pager, usePager } from "../../ui/Pager";
import { toast } from "../../ui/toast";
import { ImportDialog } from "./ImportDialog";
import { ProxyDialog } from "./ProxyDialog";

type Open =
  | { type: "new" | "import" }
  | { type: "edit" | "delete"; proxy: Proxy }
  | null;

export function ProxiesView() {
  const backend = useBackend();
  const { checkProxies, refresh } = useActions();
  const loaded = useAppState((state) => state.loaded);
  const proxies = useAppState((state) => state.proxies);
  const environments = useAppState((state) => state.environments);
  const trash = useAppState((state) => state.trash);
  const checks = useAppState((state) => state.checks);
  const [text, setText] = useState("");
  const [checked, setChecked] = useState<ReadonlySet<string>>(new Set());
  const [open, setOpen] = useState<Open>(null);
  const [subs, setSubs] = useState<ProxySubscription[]>([]);
  const [subName, setSubName] = useState("");
  const [subUrl, setSubUrl] = useState("");
  const [subScheme, setSubScheme] = useState<Scheme>("http");

  async function loadSubs() {
    try {
      setSubs(await backend.listProxySubscriptions());
    } catch {
      // ignore
    }
  }

  useEffect(() => {
    let active = true;
    backend.listProxySubscriptions().then(
      (list) => {
        if (active) setSubs(list);
      },
      () => {},
    );
    return () => {
      active = false;
    };
  }, [backend]);

  async function addSub() {
    try {
      await backend.createProxySubscription({
        name: subName.trim(),
        url: subUrl.trim(),
        default_scheme: subScheme,
      });
      setSubName("");
      setSubUrl("");
      await loadSubs();
      toast("已添加代理商提取链接");
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  async function pullSub(id: string) {
    try {
      const res = await backend.pullProxySubscription(id);
      await Promise.all([loadSubs(), refresh()]);
      toast(`已拉取入池 ${res.imported} 个新代理（去重跳过 ${res.skipped} 个）`);
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  const visible = proxies.filter((proxy) =>
    [proxy.name, proxy.host, proxy.last_exit_ip ?? "", countryName(proxy.last_exit_country)]
      .join("\n")
      .toLowerCase()
      .includes(text.trim().toLowerCase()),
  );
  const pager = usePager(visible);
  const pageIds = pager.items.map((proxy) => proxy.id);
  const selected = visible.filter((proxy) => checked.has(proxy.id));
  const targets = selected.length ? selected : visible;
  const checking = targets.some((proxy) => checks[proxy.id]?.status === "checking");
  const select = (ids: string[], on: boolean) =>
    setChecked((current) => {
      const next = new Set(current);
      for (const id of ids) {
        if (on) next.add(id);
        else next.delete(id);
      }
      return next;
    });

  async function checkMany() {
    const { ok, failed } = await checkProxies(targets.map((proxy) => proxy.id));
    toast(failed ? `检测完成：${ok} 个可用，${failed} 个失败` : `检测完成：${ok} 个都可用`, {
      tone: failed ? "error" : "info",
    });
  }

  return (
    <Page
      fill
      title="代理"
      subtitle={loaded ? `共 ${proxies.length} 个` : "正在读取…"}
      actions={
        <>
          <IconButton icon="refresh" label="刷新" onClick={() => void refresh()} />
          {proxies.length ? (
            <label className="searchbox">
              <Icon name="search" size={16} />
              <input
                type="search"
                data-search
                aria-label="搜索代理"
                placeholder="搜索名称、地址、国家或 IP"
                value={text}
                onChange={(event) => {
                  setText(event.target.value);
                  pager.setPage(1);
                }}
              />
            </label>
          ) : null}
          <Button onClick={() => setOpen({ type: "import" })}>批量导入</Button>
          <Button variant="primary" onClick={() => setOpen({ type: "new" })}>
            <Icon name="plus" size={16} />
            添加代理
          </Button>
        </>
      }
    >
      {proxies.length ? (
        <section className="card tablecard" aria-label="代理列表">
          {visible.length ? (
            <div className="table-scroll">
              <div role="table" aria-label="代理" className="table table--proxy">
                <div role="row" className="table__head">
                  <span role="columnheader" className="cell-check">
                    <SelectAll
                      label="选择本页全部代理"
                      selected={pageIds.filter((id) => checked.has(id)).length}
                      total={pageIds.length}
                      onChange={(all) => select(pageIds, all)}
                    />
                  </span>
                  <span role="columnheader">序号</span>
                  <span role="columnheader">名称与地址</span>
                  <span role="columnheader">出口</span>
                  <span role="columnheader">检测结果</span>
                  <span role="columnheader">使用情况</span>
                  <span role="columnheader">操作</span>
                </div>
                {pager.items.map((proxy, index) => (
                  <ProxyItem
                    key={proxy.id}
                    proxy={proxy}
                    index={pager.offset + index + 1}
                    check={checks[proxy.id]}
                    active={environments.filter((env) => env.proxy_id === proxy.id).length}
                    trashed={trash.filter((env) => env.proxy_id === proxy.id).length}
                    selected={checked.has(proxy.id)}
                    onSelect={(on) => select([proxy.id], on)}
                    onCheck={() => void checkProxies([proxy.id])}
                    onEdit={() => setOpen({ type: "edit", proxy })}
                    onDelete={() => setOpen({ type: "delete", proxy })}
                  />
                ))}
              </div>
            </div>
          ) : (
            <div className="empty">
              <p>没有符合条件的代理。</p>
              <Button onClick={() => setText("")}>清除搜索</Button>
            </div>
          )}
          <footer className="tablefoot">
            <div className="row-actions">
              <Button size="sm" disabled={checking || !targets.length} onClick={() => void checkMany()}>
                {checking ? "检测中…" : selected.length ? `检测所选 ${selected.length} 个` : "检测全部"}
              </Button>
              <span className="muted" aria-live="polite">
                {selected.length ? `已选 ${selected.length} 个` : ""}
              </span>
            </div>
            <Pager pager={pager} />
          </footer>
        </section>
      ) : loaded ? (
        <section className="card empty">
          <h2>还没有代理</h2>
          <p>添加代理后，在环境里选择它，这个环境的网络就从代理出去。没选代理的环境是直连。</p>
          <Button variant="primary" onClick={() => setOpen({ type: "new" })}>
            添加第一个代理
          </Button>
        </section>
      ) : null}
      <details className="card settings">
        <summary style={{ cursor: "pointer", fontWeight: 600 }}>
          代理商 API 提取链接入池（{subs.length}）
        </summary>
        <div className="field-pair">
          <Field label="提取源名称">
            {(control) => (
              <input
                {...control}
                className="input"
                placeholder="例如：美区静态住宅池"
                value={subName}
                onChange={(e) => setSubName(e.target.value)}
              />
            )}
          </Field>
          <Field label="默认协议">
            {(control) => (
              <select
                {...control}
                className="input"
                value={subScheme}
                onChange={(e) => setSubScheme(e.target.value as Scheme)}
              >
                <option value="http">HTTP</option>
                <option value="https">HTTPS</option>
                <option value="socks5">SOCKS5</option>
              </select>
            )}
          </Field>
        </div>
        <div className="inline-form">
          <Field label="代理商提取 API 链接">
            {(control) => (
              <input
                {...control}
                className="input"
                placeholder="https://api.provider.example/get?num=10"
                value={subUrl}
                onChange={(e) => setSubUrl(e.target.value)}
              />
            )}
          </Field>
          <Button disabled={!subName.trim() || !subUrl.trim()} onClick={() => void addSub()}>
            添加链接
          </Button>
        </div>
        {subs.map((s) => (
          <div key={s.id} className="settings__head">
            <div>
              <strong>{s.name}</strong> <Badge>{s.default_scheme.toUpperCase()}</Badge>
              <p className="muted">
                {s.url} {s.last_fetched_at ? `· 上次入池 ${s.last_count} 条` : ""}
              </p>
            </div>
            <div className="row-actions">
              <Button size="sm" variant="primary" onClick={() => void pullSub(s.id)}>
                拉取入池
              </Button>
              <Button size="sm" onClick={() => void backend.deleteProxySubscription(s.id).then(loadSubs)}>
                删除
              </Button>
            </div>
          </div>
        ))}
      </details>
      {open?.type === "import" ? <ImportDialog onClose={() => setOpen(null)} /> : null}
      {open?.type === "new" || open?.type === "edit" ? (
        <ProxyDialog
          proxy={open.type === "edit" ? open.proxy : null}
          onClose={() => setOpen(null)}
        />
      ) : null}
      {open?.type === "delete" ? (
        <ConfirmDialog
          title="删除代理"
          confirmLabel="删除"
          onClose={() => setOpen(null)}
          onConfirm={async () => {
            await backend.deleteProxy(open.proxy.id);
            select([open.proxy.id], false);
            await refresh();
            toast(`已删除“${open.proxy.name}”`);
          }}
        >
          <p>
            删除“{open.proxy.name}”和它保存的密码，不能撤销。仍有环境在使用的代理不能删除，回收站里的也算。
          </p>
        </ConfirmDialog>
      ) : null}
    </Page>
  );
}

function ProxyItem({
  proxy,
  index,
  check,
  active,
  trashed,
  selected,
  onSelect,
  onCheck,
  onEdit,
  onDelete,
}: {
  proxy: Proxy;
  index: number;
  check: ProxyCheck | undefined;
  active: number;
  trashed: number;
  selected: boolean;
  onSelect: (on: boolean) => void;
  onCheck: () => void;
  onEdit: () => void;
  onDelete: () => void;
}) {
  const address = proxyAddress(proxy);
  const usage = [active ? `${active} 个环境` : "", trashed ? `回收站 ${trashed} 个` : ""];
  return (
    <div role="row" className="table__row" data-selected={selected || undefined} data-testid="proxy-row">
      <div role="cell" className="cell-check">
        <input
          type="checkbox"
          aria-label={`选择 ${proxy.name}`}
          checked={selected}
          onChange={(event) => onSelect(event.target.checked)}
        />
      </div>
      <div role="cell" className="cell-index muted">
        {index}
      </div>
      <div role="rowheader" className="cell-main">
        <div className="stack">
          <span className="cell-title" title={proxy.name}>
            {proxy.name}
          </span>
          <small title={address}>
            {address}
            {proxy.username ? ` · ${proxy.username}` : ""}
          </small>
        </div>
      </div>
      <div role="cell" className="cell-net stack">
        {proxy.last_exit_ip ? (
          <>
            <span>{countryName(proxy.last_exit_country)}</span>
            <small>{proxy.last_exit_ip}</small>
          </>
        ) : (
          <span className="muted">未知</span>
        )}
      </div>
      <div role="cell" className="cell-state stack">
        <CheckState proxy={proxy} check={check} />
      </div>
      <div role="cell" className="cell-group muted">
        {usage.filter(Boolean).join("，") || "未使用"}
      </div>
      <div role="cell" className="cell-actions row-actions">
        <Button
          size="sm"
          aria-label={`检测 ${proxy.name}`}
          disabled={check?.status === "checking"}
          onClick={onCheck}
        >
          检测
        </Button>
        <IconButton icon="edit" label={`编辑 ${proxy.name}`} onClick={onEdit} />
        <IconButton icon="trash" label={`删除 ${proxy.name}`} onClick={onDelete} />
      </div>
    </div>
  );
}

function CheckState({ proxy, check }: { proxy: Proxy; check: ProxyCheck | undefined }) {
  if (check?.status === "checking") return <span><Badge tone="busy">检测中</Badge></span>;
  if (check?.status === "failed") {
    return (
      <>
        <span><Badge tone="danger">不可用</Badge></span>
        <small className="text-danger">{check.error.message}</small>
      </>
    );
  }
  if (proxy.last_check_at === null) return <span><Badge>未检测</Badge></span>;
  const when = timeAgo(proxy.last_check_at);
  return (
    <>
      <span>
        {proxy.last_exit_ip ? <Badge tone="ok">可用</Badge> : <Badge tone="danger">不可用</Badge>}
      </span>
      <small>{check?.status === "ok" ? `${check.result.latency_ms} 毫秒 · ${when}` : when}</small>
    </>
  );
}
