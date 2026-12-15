import { useState } from "react";
import type { Proxy, ProxyInput, Scheme } from "../../platform/types";
import { checkProxyInput } from "../../platform/validate";
import { useActions, useBackend } from "../../state/context";
import { Dialog, DialogForm, Field, focusField } from "../../ui/components";
import { toast } from "../../ui/toast";

export function ProxyDialog({ proxy, onClose }: { proxy: Proxy | null; onClose: () => void }) {
  const backend = useBackend();
  const { refresh, forgetCheck } = useActions();
  const [form, setForm] = useState({
    name: proxy?.name ?? "",
    scheme: proxy?.scheme ?? ("socks5"),
    host: proxy?.host ?? "",
    port: proxy ? String(proxy.port) : "",
    username: proxy?.username ?? "",
    password: "",
    clearPassword: false,
  });
  const [problem, setProblem] = useState<{ field: string; message: string } | null>(null);
  const errorOf = (field: string) => (problem?.field === field ? problem.message : null);
  const change = (patch: Partial<typeof form>) => {
    setForm((current) => ({ ...current, ...patch }));
    setProblem(null);
  };

  async function save(element: HTMLFormElement) {
    const host = form.host.trim().replace(/^\[(.*)\]$/, "$1");
    const input: ProxyInput = {
      name: form.name.trim() || (host && form.port ? `${host}:${form.port.trim()}` : ""),
      scheme: form.scheme,
      host,
      port: Number(form.port),
      username: form.username.trim() || null,
    };
    if (form.clearPassword) input.password = "";
    else if (form.password) input.password = form.password;
    // 地址没填时先提示地址，名称会自动取地址。
    const found = checkProxyInput({ ...input, name: input.name || "-" });
    if (found) {
      setProblem(found);
      focusField(element, found.field);
      return false;
    }
    if (proxy) {
      await backend.updateProxy(proxy.id, input);
      forgetCheck(proxy.id);
    } else {
      await backend.createProxy(input);
    }
    await refresh();
    toast(proxy ? `已保存“${input.name}”` : `已添加“${input.name}”`);
  }

  return (
    <Dialog title={proxy ? "编辑代理" : "添加代理"} onClose={onClose}>
      <DialogForm submitLabel={proxy ? "保存" : "添加"} onSubmit={save} onClose={onClose}>
        <Field label="名称" hint="留空则使用地址和端口。">
          {(control) => (
            <input
              {...control}
              name="name"
              className="input"
              data-autofocus
              autoComplete="off"
              value={form.name}
              onChange={(event) => change({ name: event.target.value })}
            />
          )}
        </Field>
        <div className="field-address">
          <Field label="协议">
            {(control) => (
              <select
                {...control}
                name="scheme"
                className="input"
                value={form.scheme}
                onChange={(event) => change({ scheme: event.target.value as Scheme })}
              >
                <option value="socks5">SOCKS5</option>
                <option value="http">HTTP</option>
                <option value="https">HTTPS</option>
              </select>
            )}
          </Field>
          <Field label="地址" error={errorOf("host")}>
            {(control) => (
              <input
                {...control}
                name="host"
                className="input"
                autoComplete="off"
                spellCheck={false}
                value={form.host}
                onChange={(event) => change({ host: event.target.value })}
              />
            )}
          </Field>
          <Field label="端口" error={errorOf("port")}>
            {(control) => (
              <input
                {...control}
                name="port"
                className="input"
                inputMode="numeric"
                autoComplete="off"
                value={form.port}
                onChange={(event) => change({ port: event.target.value })}
              />
            )}
          </Field>
        </div>
        <Field label="用户名" error={errorOf("username")}>
          {(control) => (
            <input
              {...control}
              name="username"
              className="input"
              autoComplete="off"
              spellCheck={false}
              value={form.username}
              onChange={(event) => change({ username: event.target.value })}
            />
          )}
        </Field>
        <Field
          label={proxy ? "新密码" : "密码"}
          error={errorOf("password")}
          hint={
            proxy
              ? "留空表示不修改。密码存在系统钥匙串里，不会再显示。"
              : "密码存在系统钥匙串里，保存后不会再显示。"
          }
        >
          {(control) => (
            <input
              {...control}
              name="password"
              type="password"
              className="input"
              autoComplete="new-password"
              disabled={form.clearPassword}
              value={form.clearPassword ? "" : form.password}
              onChange={(event) => change({ password: event.target.value })}
            />
          )}
        </Field>
        {proxy ? (
          <label className="check">
            <input
              type="checkbox"
              checked={form.clearPassword}
              onChange={(event) => change({ clearPassword: event.target.checked })}
            />
            清除已保存的密码
          </label>
        ) : null}
      </DialogForm>
    </Dialog>
  );
}
