import { useState } from "react";
import type { Group } from "../platform/types";
import { useActions, useAppState, useBackend } from "../state/context";
import { Button, ConfirmDialog, Dialog, DialogForm, Field, focusField, Page } from "../ui/components";
import { Icon } from "../ui/icons";
import { toast } from "../ui/toast";

export function GroupsView() {
  const backend = useBackend();
  const { refresh } = useActions();
  const loaded = useAppState((state) => state.loaded);
  const groups = useAppState((state) => state.groups);
  const environments = useAppState((state) => state.environments);
  const [creating, setCreating] = useState(false);
  const [deleting, setDeleting] = useState<Group | null>(null);

  return (
    <Page
      fill
      title="分组"
      subtitle={loaded ? `共 ${groups.length} 个` : "正在读取…"}
      actions={
        <Button variant="primary" onClick={() => setCreating(true)}>
          <Icon name="plus" size={16} />
          新建分组
        </Button>
      }
    >
      {groups.length ? (
        <section className="card tablecard" aria-label="分组列表">
          <div className="table-scroll">
            <div role="table" aria-label="分组" className="table table--group">
              <div role="row" className="table__head">
                <span role="columnheader">序号</span>
                <span role="columnheader">名称</span>
                <span role="columnheader">环境数</span>
                <span role="columnheader">运行中</span>
                <span role="columnheader">操作</span>
              </div>
              {groups.map((group, index) => {
                const members = environments.filter((env) => env.group_id === group.id);
                return (
                  <div role="row" className="table__row" key={group.id} data-testid="group-row">
                    <div role="cell" className="muted">
                      {index + 1}
                    </div>
                    <div role="rowheader" className="cell-title" title={group.name}>
                      {group.name}
                    </div>
                    <div role="cell">{members.length}</div>
                    <div role="cell">{members.filter((env) => env.state === "running").length}</div>
                    <div role="cell" className="cell-actions row-actions">
                      <Button
                        size="sm"
                        variant="danger"
                        aria-label={`删除分组 ${group.name}`}
                        onClick={() => setDeleting(group)}
                      >
                        删除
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
          <h2>还没有分组</h2>
          <p>按品牌、平台或用途给环境分组，方便筛选和批量启停。</p>
          <Button variant="primary" onClick={() => setCreating(true)}>
            新建第一个分组
          </Button>
        </section>
      ) : null}
      {creating ? <CreateDialog groups={groups} onClose={() => setCreating(false)} /> : null}
      {deleting ? (
        <ConfirmDialog
          title="删除分组"
          confirmLabel="删除"
          onClose={() => setDeleting(null)}
          onConfirm={async () => {
            await backend.deleteGroup(deleting.id);
            await refresh();
            toast(`已删除分组“${deleting.name}”`);
          }}
        >
          <p>删除“{deleting.name}”不会删除环境，组内环境变为未分组。</p>
        </ConfirmDialog>
      ) : null}
    </Page>
  );
}

function CreateDialog({ groups, onClose }: { groups: Group[]; onClose: () => void }) {
  const backend = useBackend();
  const { refresh } = useActions();
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);

  async function save(form: HTMLFormElement) {
    const trimmed = name.trim();
    const problem = !trimmed
      ? "请输入分组名称"
      : groups.some((group) => group.name === trimmed)
        ? "已经有同名分组"
        : null;
    if (problem) {
      setError(problem);
      focusField(form, "name");
      return false;
    }
    await backend.createGroup(trimmed);
    await refresh();
    toast(`已新建分组“${trimmed}”`);
  }

  return (
    <Dialog title="新建分组" onClose={onClose}>
      <DialogForm submitLabel="新建" onSubmit={save} onClose={onClose}>
        <Field label="分组名称" error={error}>
          {(control) => (
            <input
              {...control}
              name="name"
              className="input"
              data-autofocus
              autoComplete="off"
              value={name}
              onChange={(event) => {
                setName(event.target.value);
                setError(null);
              }}
            />
          )}
        </Field>
      </DialogForm>
    </Dialog>
  );
}
