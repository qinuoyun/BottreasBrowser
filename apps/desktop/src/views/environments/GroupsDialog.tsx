import { useState } from "react";
import { toBackendError } from "../../platform/types";
import { useActions, useAppState, useBackend } from "../../state/context";
import { Button, Dialog, Field, Notice } from "../../ui/components";

export function GroupsDialog({ onClose }: { onClose: () => void }) {
  const backend = useBackend();
  const { refresh } = useActions();
  const groups = useAppState((state) => state.groups);
  const environments = useAppState((state) => state.environments);
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);

  async function run(action: () => Promise<unknown>) {
    setError(null);
    try {
      await action();
      await refresh();
    } catch (reason) {
      setError(toBackendError(reason).message);
    }
  }

  async function add() {
    const trimmed = name.trim();
    if (!trimmed) return setError("请输入分组名称");
    if (groups.some((group) => group.name === trimmed)) return setError("已经有同名分组");
    await run(() => backend.createGroup(trimmed));
    setName("");
  }

  return (
    <Dialog title="管理分组" onClose={onClose}>
      <div className="dialog__body">
        <form
          className="inline-form"
          onSubmit={(event) => {
            event.preventDefault();
            void add();
          }}
        >
          <Field label="新分组名称">
            {(control) => (
              <input
                {...control}
                className="input"
                data-autofocus
                value={name}
                onChange={(event) => setName(event.target.value)}
              />
            )}
          </Field>
          <Button type="submit" variant="primary">
            添加
          </Button>
        </form>
        {error ? <Notice>{error}</Notice> : null}
        {groups.length ? (
          <ul className="plain-list">
            {groups.map((group) => (
              <li key={group.id}>
                <span>
                  {group.name}
                  <small>{environments.filter((env) => env.group_id === group.id).length} 个环境</small>
                </span>
                <Button
                  size="sm"
                  variant="danger"
                  aria-label={`删除分组 ${group.name}`}
                  onClick={() => run(() => backend.deleteGroup(group.id))}
                >
                  删除
                </Button>
              </li>
            ))}
          </ul>
        ) : (
          <p className="muted">还没有分组。</p>
        )}
        <p className="muted">删除分组不会删除环境，组内环境变为未分组。</p>
      </div>
    </Dialog>
  );
}
