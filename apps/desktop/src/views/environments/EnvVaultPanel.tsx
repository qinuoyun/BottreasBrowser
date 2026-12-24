import { useEffect, useState } from "react";
import { toBackendError, type AccountEntry, type EnvView, type TotpCode } from "../../platform/types";
import { useActions, useBackend } from "../../state/context";
import { Badge, Button, Field } from "../../ui/components";
import { toast } from "../../ui/toast";

export function EnvVaultPanel({ env, onClose }: { env: EnvView; onClose: () => void }) {
  const backend = useBackend();
  const { refresh } = useActions();
  const [accounts, setAccounts] = useState<AccountEntry[]>([]);
  const [totps, setTotps] = useState<Record<string, TotpCode>>({});
  const [site, setSite] = useState("");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [totpSecret, setTotpSecret] = useState("");
  const [cookieJson, setCookieJson] = useState("");

  async function load() {
    try {
      setAccounts(await backend.listAccounts(env.id));
    } catch {
      // ignore on transient unload
    }
  }

  useEffect(() => {
    let active = true;
    backend.listAccounts(env.id).then(
      (list) => {
        if (active) setAccounts(list);
      },
      () => {},
    );
    return () => {
      active = false;
    };
  }, [backend, env.id]);

  async function addAccount() {
    if (!username.trim()) return;
    try {
      await backend.createAccount(env.id, {
        site: site.trim(),
        username: username.trim(),
        note: "",
        password: password || null,
        totp_secret: totpSecret.trim() || null,
      });
      setSite("");
      setUsername("");
      setPassword("");
      setTotpSecret("");
      await load();
      toast("已加密保存账号与 2FA 密钥");
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  async function copyPassword(id: string) {
    try {
      const pw = await backend.accountPassword(id);
      if (!pw) return toast("该账号未保存密码");
      await navigator.clipboard.writeText(pw);
      toast("密码已复制（不落盘、仅存于系统钥匙串）");
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  async function fetchTotp(id: string) {
    try {
      const code = await backend.accountTotp(id);
      setTotps((cur) => ({ ...cur, [id]: code }));
      await navigator.clipboard.writeText(code.code).catch(() => {});
      toast(`2FA 验证码 ${code.code}（剩余 ${code.remaining_secs} 秒，已复制）`);
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  async function exportCookies() {
    try {
      const list = await backend.exportCookies(env.id);
      setCookieJson(JSON.stringify(list, null, 2));
      toast(`已导出 ${list.length} 条 Cookie`);
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  async function importCookies() {
    try {
      const parsed: unknown = JSON.parse(cookieJson);
      if (!Array.isArray(parsed)) throw new Error("Cookie 必须是 JSON 数组");
      const n = await backend.importCookies(env.id, parsed as unknown[]);
      toast(`已导入 ${n} 条 Cookie`);
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  async function cloneEnv() {
    try {
      const copy = await backend.cloneEnvironment(env.id, null);
      await refresh();
      toast(`已克隆新环境“${copy.name}”（已重置指纹且不复制代理与登录态）`);
      onClose();
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  async function resetFp() {
    try {
      await backend.resetEnvironmentFingerprint(env.id, env.fingerprint?.os ?? null);
      await refresh();
      toast("已为该环境生成全新硬件指纹种子");
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  return (
    <details className="stack">
      <summary style={{ cursor: "pointer", fontWeight: 600 }}>
        高级工具：账号密码 / 2FA、Cookie、克隆与重置指纹
      </summary>

      <div className="row-actions">
        <Button size="sm" onClick={() => void cloneEnv()}>
          克隆环境（全新指纹）
        </Button>
        <Button size="sm" disabled={env.state === "running"} onClick={() => void resetFp()}>
          一键重置指纹
        </Button>
      </div>

      <div className="stack">
        <strong>账号与 2FA（TOTP 6 位动态码）加密库</strong>
        <div className="field-pair">
          <Field label="站点">
            {(control) => (
              <input
                {...control}
                className="input"
                placeholder="https://..."
                value={site}
                onChange={(e) => setSite(e.target.value)}
              />
            )}
          </Field>
          <Field label="用户名 / 邮箱">
            {(control) => (
              <input
                {...control}
                className="input"
                value={username}
                onChange={(e) => setUsername(e.target.value)}
              />
            )}
          </Field>
        </div>
        <div className="field-pair">
          <Field label="密码（仅存钥匙串）">
            {(control) => (
              <input
                {...control}
                className="input"
                type="password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
              />
            )}
          </Field>
          <Field label="2FA Base32 密钥（可选）">
            {(control) => (
              <input
                {...control}
                className="input"
                placeholder="例如 JBSWY3DPEHPK3PXP"
                value={totpSecret}
                onChange={(e) => setTotpSecret(e.target.value)}
              />
            )}
          </Field>
        </div>
        <Button size="sm" disabled={!username.trim()} onClick={() => void addAccount()}>
          添加账号
        </Button>

        {accounts.map((a) => {
          const totp = totps[a.id];
          return (
            <div key={a.id} className="settings__head">
              <div>
                <strong>{a.username}</strong> {a.site ? <span className="muted">({a.site})</span> : null}{" "}
                {totp ? <Badge tone="ok">{totp.code}</Badge> : null}
              </div>
              <div className="row-actions">
                {a.has_password ? (
                  <Button size="sm" onClick={() => void copyPassword(a.id)}>
                    复制密码
                  </Button>
                ) : null}
                {a.has_totp ? (
                  <Button size="sm" onClick={() => void fetchTotp(a.id)}>
                    获取 2FA
                  </Button>
                ) : null}
                <Button size="sm" onClick={() => void backend.deleteAccount(a.id).then(load)}>
                  删除
                </Button>
              </div>
            </div>
          );
        })}
      </div>

      <div className="stack">
        <strong>Cookie 导入 / 导出（需先启动环境）</strong>
        <div className="row-actions">
          <Button size="sm" disabled={env.state !== "running"} onClick={() => void exportCookies()}>
            导出 Cookie
          </Button>
          <Button
            size="sm"
            disabled={env.state !== "running" || !cookieJson.trim()}
            onClick={() => void importCookies()}
          >
            导入 Cookie
          </Button>
        </div>
        <textarea
          className="input"
          rows={3}
          aria-label="Cookie JSON"
          placeholder="点击导出，或粘贴 JSON 数组格式 Cookie 后导入"
          value={cookieJson}
          onChange={(e) => setCookieJson(e.target.value)}
        />
      </div>
    </details>
  );
}
