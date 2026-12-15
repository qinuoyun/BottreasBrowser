import { useState } from "react";
import { trashDaysLeft } from "../lib/format";
import { toBackendError, type EnvView } from "../platform/types";
import { useActions, useAppState, useBackend } from "../state/context";
import { Button, ConfirmDialog, Page } from "../ui/components";
import { toast } from "../ui/toast";

export function TrashView() {
  const backend = useBackend();
  const { refresh } = useActions();
  const loaded = useAppState((state) => state.loaded);
  const trash = useAppState((state) => state.trash);
  const [purging, setPurging] = useState<EnvView | null>(null);

  async function restore(env: EnvView) {
    try {
      await backend.restoreEnvironment(env.id);
      toast(`已恢复“${env.name}”`);
    } catch (error) {
      toast(toBackendError(error).message, { tone: "error" });
    }
    await refresh();
  }

  return (
    <Page fill title="回收站" subtitle="环境在这里保留 30 天，到期后连同登录数据一起删除。">
      {trash.length ? (
        <section className="card tablecard" aria-label="回收站">
          <div className="table-scroll">
            <div role="table" aria-label="已删除的环境" className="table table--trash">
              <div role="row" className="table__head">
                <span role="columnheader">名称</span>
                <span role="columnheader">剩余时间</span>
                <span role="columnheader">操作</span>
              </div>
              {trash.map((env) => {
                const days = trashDaysLeft(env.deleted_at ?? 0);
                return (
                  <div role="row" className="table__row" key={env.id} data-testid="trash-row">
                    <div role="rowheader" className="cell-main">
                      <span className="swatch" style={{ backgroundColor: env.color }} />
                      <span className="cell-title">{env.name}</span>
                    </div>
                    <div role="cell" className={days <= 3 ? "cell-state text-warn" : "cell-state muted"}>
                      {days ? `${days} 天后删除` : "即将删除"}
                    </div>
                    <div role="cell" className="cell-actions row-actions">
                      <Button size="sm" aria-label={`恢复 ${env.name}`} onClick={() => void restore(env)}>
                        恢复
                      </Button>
                      <Button
                        size="sm"
                        variant="danger"
                        aria-label={`彻底删除 ${env.name}`}
                        onClick={() => setPurging(env)}
                      >
                        彻底删除
                      </Button>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        </section>
      ) : loaded ? (
        <section className="card empty">
          <p>回收站是空的。</p>
        </section>
      ) : null}
      {purging ? (
        <ConfirmDialog
          title="彻底删除环境"
          confirmLabel="彻底删除"
          onClose={() => setPurging(null)}
          onConfirm={async () => {
            await backend.purgeEnvironment(purging.id);
            await refresh();
            toast(`已彻底删除“${purging.name}”`);
          }}
        >
          <p>
            “{purging.name}”的登录状态、书签、历史记录和扩展都会删除，<b>不能恢复</b>。
          </p>
        </ConfirmDialog>
      ) : null}
    </Page>
  );
}
