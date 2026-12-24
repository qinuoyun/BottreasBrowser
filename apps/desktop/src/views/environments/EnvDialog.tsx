import { useState } from "react";
import { proxyAddress } from "../../lib/format";
import type { EnvInput, EnvView } from "../../platform/types";
import { checkEnvInput } from "../../platform/validate";
import { useActions, useAppState, useBackend } from "../../state/context";
import { Dialog, DialogForm, Field, focusField, Notice } from "../../ui/components";
import { toast } from "../../ui/toast";
import { EnvVaultPanel } from "./EnvVaultPanel";
import { FingerprintSection } from "./FingerprintSection";
import { OverviewPanel } from "./OverviewPanel";
import { TagInput } from "./TagInput";

const COLORS: [string, string][] = [
  ["#4F7CFF", "蓝色"],
  ["#12A594", "青色"],
  ["#30A46C", "绿色"],
  ["#FFB224", "黄色"],
  ["#F76B15", "橙色"],
  ["#E5484D", "红色"],
  ["#D6409F", "粉色"],
  ["#8E4EC6", "紫色"],
  ["#6E6E73", "灰色"],
];
const NEW_GROUP = "__new__";

export function EnvDialog({
  env,
  knownTags,
  onClose,
}: {
  /** null 表示新建。 */
  env: EnvView | null;
  knownTags: string[];
  onClose: () => void;
}) {
  const backend = useBackend();
  const { refresh } = useActions();
  const groups = useAppState((state) => state.groups);
  const proxies = useAppState((state) => state.proxies);
  const [input, setInput] = useState<EnvInput>(() => ({
    name: env?.name ?? "",
    color: env?.color ?? "#4F7CFF",
    group_id: env?.group_id ?? null,
    note: env?.note ?? "",
    proxy_id: env?.proxy_id ?? null,
    start_url: env?.start_url ?? null,
    extra_urls: env?.extra_urls ?? [],
    starred: env?.starred ?? false,
    extensions: env?.extensions ?? [],
    tags: env?.tags ?? [],
    fingerprint: env?.fingerprint ?? null,
  }));
  const [newGroup, setNewGroup] = useState<string | null>(null);
  const [problem, setProblem] = useState<{ field: string; message: string } | null>(null);
  const errorOf = (field: string) => (problem?.field === field ? problem.message : null);
  const change = (patch: Partial<EnvInput>) => {
    setInput((current) => ({ ...current, ...patch }));
    setProblem(null);
  };
  const custom = !COLORS.some(([value]) => value.toLowerCase() === input.color.toLowerCase());

  async function save(form: HTMLFormElement) {
    const cleaned: EnvInput = {
      ...input,
      name: input.name.trim(),
      start_url: input.start_url?.trim() || null,
    };
    const groupName = newGroup?.trim();
    const found =
      checkEnvInput(cleaned) ??
      (newGroup !== null && !groupName ? { field: "new_group", message: "请输入分组名称" } : null);
    if (found) {
      setProblem(found);
      focusField(form, found.field);
      return false;
    }
    if (groupName) {
      const existing = groups.find((group) => group.name === groupName);
      cleaned.group_id = (existing ?? (await backend.createGroup(groupName))).id;
      // 后面保存失败时，再次提交不会重复建分组。
      setNewGroup(null);
      change({ group_id: cleaned.group_id });
    }
    if (env) await backend.updateEnvironment(env.id, cleaned);
    else await backend.createEnvironment(cleaned);
    await refresh();
    toast(env ? `已保存“${cleaned.name}”` : `已新建“${cleaned.name}”`);
  }

  return (
    <Dialog title={env ? "编辑环境" : "新建环境"} split={env !== null} onClose={onClose}>
      <DialogForm submitLabel={env ? "保存" : "新建"} onSubmit={save} onClose={onClose} aside={env ? <OverviewPanel env={env} /> : null}>
        {env && env.state !== "stopped" && env.state !== "crashed" ? (
          <Notice tone="info">环境正在运行。名称、颜色、代理和启动页的修改在重启后生效。</Notice>
        ) : null}
        <Field label="名称" error={errorOf("name")}>
          {(control) => (
            <input
              {...control}
              name="name"
              className="input"
              data-autofocus
              autoComplete="off"
              value={input.name}
              onChange={(event) => change({ name: event.target.value })}
            />
          )}
        </Field>
        <fieldset className="field">
          <legend>颜色</legend>
          <div className="colors">
            {COLORS.map(([value, name]) => (
              <input
                key={value}
                type="radio"
                name="color"
                aria-label={name}
                title={name}
                style={{ backgroundColor: value }}
                checked={value.toLowerCase() === input.color.toLowerCase()}
                onChange={() => change({ color: value })}
              />
            ))}
            <input
              type="color"
              aria-label="自定义颜色"
              title="自定义颜色"
              data-active={custom || undefined}
              value={input.color}
              onChange={(event) => change({ color: event.target.value })}
            />
          </div>
        </fieldset>
        <Field
          label="代理"
          hint={
            input.proxy_id === null
              ? "直连：网站会看到这台电脑的网络出口。"
              : "启动前会先检测代理，不可用时不会启动，也不会改走直连。"
          }
        >
          {(control) => (
            <select
              {...control}
              name="proxy"
              className="input"
              value={input.proxy_id ?? ""}
              onChange={(event) => change({ proxy_id: event.target.value || null })}
            >
              <option value="">不使用代理（直连）</option>
              {proxies.map((proxy) => (
                <option key={proxy.id} value={proxy.id}>
                  {proxy.name}（{proxyAddress(proxy)}）
                </option>
              ))}
            </select>
          )}
        </Field>
        <div className="field-pair">
          <Field label="分组">
            {(control) => (
              <select
                {...control}
                name="group"
                className="input"
                value={newGroup === null ? (input.group_id ?? "") : NEW_GROUP}
                onChange={({ target }) => {
                  const creating = target.value === NEW_GROUP;
                  setNewGroup(creating ? "" : null);
                  change({ group_id: creating ? null : target.value || null });
                }}
              >
                <option value="">未分组</option>
                {groups.map((group) => (
                  <option key={group.id} value={group.id}>
                    {group.name}
                  </option>
                ))}
                <option value={NEW_GROUP}>新建分组…</option>
              </select>
            )}
          </Field>
          {newGroup === null ? null : (
            <Field label="新分组名称" error={errorOf("new_group")}>
              {(control) => (
                <input
                  {...control}
                  name="new_group"
                  className="input"
                  autoFocus
                  value={newGroup}
                  onChange={(event) => {
                    setNewGroup(event.target.value);
                    setProblem(null);
                  }}
                />
              )}
            </Field>
          )}
        </div>
        <Field label="标签">
          {(control) => (
            <TagInput
              control={control}
              tags={input.tags}
              suggestions={knownTags}
              onChange={(tags) => change({ tags })}
            />
          )}
        </Field>
        <Field label="启动页" hint="留空则打开环境首页，显示出口 IP 和环境信息。" error={errorOf("start_url")}>
          {(control) => (
            <input
              {...control}
              name="start_url"
              className="input"
              inputMode="url"
              autoComplete="off"
              placeholder="https://"
              value={input.start_url ?? ""}
              onChange={(event) => change({ start_url: event.target.value || null })}
            />
          )}
        </Field>
        <Field label="备注">
          {(control) => (
            <textarea
              {...control}
              name="note"
              className="input"
              rows={2}
              value={input.note}
              onChange={(event) => change({ note: event.target.value })}
            />
          )}
        </Field>
        <FingerprintSection
          value={input.fingerprint ?? null}
          onChange={(fingerprint) => change({ fingerprint })}
        />
        {env ? <EnvVaultPanel env={env} onClose={onClose} /> : null}
      </DialogForm>
    </Dialog>
  );
}
