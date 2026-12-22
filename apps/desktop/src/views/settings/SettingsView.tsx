import { useEffect, useState } from "react";
import { setTheme, useTheme, type ThemeChoice } from "../../lib/theme";
import { toBackendError, type Settings } from "../../platform/types";
import { isHttpUrl } from "../../platform/validate";
import { useBackend } from "../../state/context";
import { Button, Field, Notice, Page } from "../../ui/components";
import { toast } from "../../ui/toast";
import { AiSettings } from "./AiSettings";
import { ApiSettings } from "./ApiSettings";
import { KernelSettings } from "./KernelSettings";

const THEMES: [ThemeChoice, string][] = [
  ["system", "跟随系统"],
  ["light", "浅色"],
  ["dark", "深色"],
];

export function SettingsView() {
  const backend = useBackend();
  const theme = useTheme();
  const [settings, setSettings] = useState<Settings | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  useEffect(() => {
    backend
      .settings()
      .then(setSettings, (reason: unknown) => setLoadError(toBackendError(reason).message));
  }, [backend]);

  async function openLogs() {
    try {
      await backend.openLogDir();
      if (backend.kind === "memory") toast("在应用里会打开日志文件夹");
    } catch (error) {
      toast(toBackendError(error).message, { tone: "error" });
    }
  }

  return (
    <Page title="设置">
      {loadError ? <Notice>{loadError}</Notice> : null}
      <KernelSettings />
      <AiSettings />
      <ApiSettings />
      {settings ? <CheckService settings={settings} onChange={setSettings} /> : null}
      <section className="card settings" aria-labelledby="settings-theme">
        <div className="settings__head">
          <h2 id="settings-theme">外观</h2>
          <div className="segmented" role="radiogroup" aria-labelledby="settings-theme">
            {THEMES.map(([value, label]) => (
              <label key={value}>
                <input
                  type="radio"
                  name="theme"
                  checked={theme === value}
                  onChange={() => setTheme(value)}
                />
                <span>{label}</span>
              </label>
            ))}
          </div>
        </div>
      </section>
      {settings ? (
        <section className="card settings" aria-labelledby="settings-log">
          <div className="settings__head">
            <div>
              <h2 id="settings-log">日志</h2>
              <p>日志不记录密码、令牌、Cookie 和网页内容。</p>
              <p>
                <code className="path">{settings.log_dir}</code>
              </p>
            </div>
            <Button onClick={() => void openLogs()}>打开文件夹</Button>
          </div>
        </section>
      ) : null}
    </Page>
  );
}

function CheckService({
  settings,
  onChange,
}: {
  settings: Settings;
  onChange: (settings: Settings) => void;
}) {
  const backend = useBackend();
  const [url, setUrl] = useState(settings.check_url);
  const [error, setError] = useState<string | null>(null);

  async function save(value: string | null) {
    if (value !== null && !isHttpUrl(value)) return setError("请输入 http 或 https 地址");
    try {
      const next = await backend.setCheckUrl(value);
      onChange(next);
      setUrl(next.check_url);
      setError(null);
      toast("已保存检测服务");
    } catch (reason) {
      setError(toBackendError(reason).message);
    }
  }

  return (
    <section className="card settings" aria-labelledby="settings-check">
      <div className="settings__head">
        <div>
          <h2 id="settings-check">代理检测服务</h2>
          <p>
            查出口 IP 和国家，请求里不带环境和账号信息。直连环境的首页也会访问它，并要求它允许网页跨域读取。
          </p>
        </div>
      </div>
      <form
        className="inline-form"
        onSubmit={(event) => {
          event.preventDefault();
          void save(url.trim());
        }}
      >
        <Field label="服务地址" error={error} hint="需要返回包含 ip 和 country 的 JSON。">
          {(control) => (
            <input
              {...control}
              className="input"
              inputMode="url"
              spellCheck={false}
              value={url}
              onChange={(event) => {
                setUrl(event.target.value);
                setError(null);
              }}
            />
          )}
        </Field>
        <Button type="submit" disabled={url.trim() === settings.check_url}>
          保存地址
        </Button>
        {settings.check_url === settings.default_check_url ? null : (
          <Button onClick={() => void save(null)}>恢复默认</Button>
        )}
      </form>
    </section>
  );
}
