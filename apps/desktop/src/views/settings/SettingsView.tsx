import { useEffect, useState } from "react";
import { LOCALES, setLocale, useLocale, type LocaleCode } from "../../lib/i18n";
import { setTheme, useTheme, type ThemeChoice } from "../../lib/theme";
import { toBackendError, type Settings } from "../../platform/types";
import { isHttpUrl } from "../../platform/validate";
import { useActions, useBackend } from "../../state/context";
import { Button, Field, Notice, Page } from "../../ui/components";
import { toast } from "../../ui/toast";
import { AiSettings } from "./AiSettings";
import { ApiSettings } from "./ApiSettings";
import { KernelSettings } from "./KernelSettings";
import { McpSettings } from "./McpSettings";

const THEMES: [ThemeChoice, string][] = [
  ["system", "跟随系统"],
  ["light", "浅色"],
  ["dark", "深色"],
];

export function SettingsView() {
  const backend = useBackend();
  const { refresh } = useActions();
  const theme = useTheme();
  const locale = useLocale();
  const [settings, setSettings] = useState<Settings | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [backupPass, setBackupPass] = useState("");
  const [backupPath, setBackupPath] = useState("");

  useEffect(() => {
    backend
      .settings()
      .then(setSettings, (reason: unknown) => setLoadError(toBackendError(reason).message));
  }, [backend]);

  async function toggleAutostart(enabled: boolean) {
    try {
      const next = await backend.setAutostart(enabled);
      setSettings(next);
      toast(enabled ? "已开启开机自启" : "已关闭开机自启");
    } catch (error) {
      toast(toBackendError(error).message, { tone: "error" });
    }
  }

  async function changeLanguage(code: LocaleCode) {
    try {
      const next = await backend.setLanguage(code);
      setSettings(next);
      setLocale(code);
      toast("已切换界面语言");
    } catch (error) {
      toast(toBackendError(error).message, { tone: "error" });
    }
  }

  async function doBackup(mode: "export" | "import") {
    if (backupPass.length < 6) return toast("备份口令至少需要 6 位字符", { tone: "error" });
    if (!backupPath.trim()) return toast("请输入备份文件路径", { tone: "error" });
    try {
      const summary =
        mode === "export"
          ? await backend.exportBackup(backupPass, backupPath.trim())
          : await backend.importBackup(backupPass, backupPath.trim());
      if (mode === "import") await refresh();
      toast(
        mode === "export"
          ? `加密备份完成：${summary.environments} 个环境、${summary.proxies} 个代理、${summary.accounts} 组账号`
          : `加密恢复完成：导入 ${summary.environments} 个环境、${summary.proxies} 个代理`,
      );
    } catch (error) {
      toast(toBackendError(error).message, { tone: "error" });
    }
  }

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
      <McpSettings />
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
        <div className="settings__head">
          <label htmlFor="settings-language">界面语言（7 国语言）</label>
          <select
            id="settings-language"
            className="input"
            style={{ width: "auto" }}
            value={locale}
            onChange={(e) => void changeLanguage(e.target.value as LocaleCode)}
          >
            {LOCALES.map((loc) => (
              <option key={loc.code} value={loc.code}>
                {loc.label}
              </option>
            ))}
          </select>
        </div>
        {settings ? (
          <div className="settings__head">
            <div>
              <strong>开机自启</strong>
              <p className="muted">登录系统时自动启动 Bottreas 主控（支持 macOS / Windows / Linux）。</p>
            </div>
            <label className="row-actions">
              <input
                type="checkbox"
                checked={Boolean(settings.autostart)}
                onChange={(e) => void toggleAutostart(e.target.checked)}
              />
              <span>{settings.autostart ? "已开启" : "未开启"}</span>
            </label>
          </div>
        ) : null}
      </section>
      <section className="card settings" aria-labelledby="settings-backup">
        <div className="settings__head">
          <div>
            <h2 id="settings-backup">本地加密备份与恢复</h2>
            <p>使用 PBKDF2-SHA256 + AES-256-GCM 加密导出全部环境、代理、账号密码与 2FA 密钥。</p>
          </div>
        </div>
        <div className="field-pair">
          <Field label="加密口令（至少 6 位）">
            {(control) => (
              <input
                {...control}
                className="input"
                type="password"
                value={backupPass}
                onChange={(e) => setBackupPass(e.target.value)}
              />
            )}
          </Field>
          <Field label="备份文件路径（.btrsbk）">
            {(control) => (
              <input
                {...control}
                className="input"
                placeholder="/path/to/bottreas-backup.btrsbk"
                value={backupPath}
                onChange={(e) => setBackupPath(e.target.value)}
              />
            )}
          </Field>
        </div>
        <div className="row-actions">
          <Button onClick={() => void doBackup("export")}>导出加密备份</Button>
          <Button onClick={() => void doBackup("import")}>从备份恢复</Button>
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
