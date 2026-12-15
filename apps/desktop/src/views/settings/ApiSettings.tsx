import { useEffect, useState } from "react";
import { toBackendError, type ApiStatus } from "../../platform/types";
import { useBackend } from "../../state/context";
import { Button, ConfirmDialog, Field, Notice, Switch } from "../../ui/components";
import { toast } from "../../ui/toast";

export function ApiSettings() {
  const backend = useBackend();
  const [status, setStatus] = useState<ApiStatus | null>(null);
  const [port, setPort] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    backend.apiStatus().then(
      (loaded) => {
        setStatus(loaded);
        setPort(String(loaded.port));
      },
      (reason: unknown) => setError(toBackendError(reason).message),
    );
  }, [backend]);

  async function apply(enabled: boolean) {
    const number = Number(port);
    if (!Number.isInteger(number) || number < 1024 || number > 65535) {
      return setError("端口应为 1024 到 65535");
    }
    setBusy(true);
    setError(null);
    try {
      setStatus(await backend.configureApi(enabled, number));
    } catch (reason) {
      setError(toBackendError(reason).message);
    } finally {
      setBusy(false);
    }
  }

  const portChanged = status !== null && port !== String(status.port);

  return (
    <section className="card settings" aria-labelledby="settings-api">
      <div className="settings__head">
        <div>
          <h2 id="settings-api">本机 API</h2>
          <p>让这台电脑上的脚本启停环境、连接浏览器。只监听 127.0.0.1，其他设备访问不到。</p>
        </div>
        <Switch
          label="开启本机 API"
          checked={status?.enabled ?? false}
          disabled={busy || !status}
          onChange={(enabled) => void apply(enabled)}
        />
      </div>
      {error ? <Notice>{error}</Notice> : null}
      {status?.error ? <Notice>API 没有启动：{status.error.message}</Notice> : null}
      <form
        className="inline-form"
        onSubmit={(event) => {
          event.preventDefault();
          void apply(status?.enabled ?? false);
        }}
      >
        <Field label="端口">
          {(control) => (
            <input
              {...control}
              className="input input--short"
              inputMode="numeric"
              value={port}
              onChange={(event) => setPort(event.target.value)}
            />
          )}
        </Field>
        <Button type="submit" disabled={busy || !portChanged}>
          保存端口
        </Button>
      </form>
      {status?.enabled ? <Token /> : null}
    </section>
  );
}

function Token() {
  const backend = useBackend();
  const [token, setToken] = useState<string | null>(null);
  const [rotating, setRotating] = useState(false);

  async function read(then: (token: string) => void | Promise<void>) {
    try {
      await then(await backend.apiToken());
    } catch (error) {
      toast(toBackendError(error).message, { tone: "error" });
    }
  }

  return (
    <div className="field">
      <span className="field__label">访问令牌</span>
      <div className="token">
        <code data-testid="api-token">{token ?? "••••••••••••••••"}</code>
        <div className="row-actions">
          <Button size="sm" onClick={() => (token ? setToken(null) : void read(setToken))}>
            {token ? "隐藏" : "显示"}
          </Button>
          <Button
            size="sm"
            onClick={() =>
              void read(async (value) => {
                await navigator.clipboard.writeText(value);
                toast("已复制令牌");
              })
            }
          >
            复制
          </Button>
          <Button size="sm" variant="danger" onClick={() => setRotating(true)}>
            重新生成
          </Button>
        </div>
      </div>
      <div className="field__hint">有令牌的程序可以操作所有环境，不要发给别人。</div>
      {rotating ? (
        <ConfirmDialog
          title="重新生成令牌"
          confirmLabel="重新生成"
          onClose={() => setRotating(false)}
          onConfirm={async () => {
            setToken(await backend.rotateApiToken());
            toast("已生成新令牌");
          }}
        >
          <p>旧令牌立即失效，正在使用它的脚本需要换成新的。</p>
        </ConfirmDialog>
      ) : null}
    </div>
  );
}
