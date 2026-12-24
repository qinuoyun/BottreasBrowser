import { useEffect, useState } from "react";
import { toBackendError, type ExtensionItem } from "../platform/types";
import { useBackend } from "../state/context";
import { Badge, Button, Field, Notice, Page } from "../ui/components";
import { toast } from "../ui/toast";

export function ExtensionsView() {
  const backend = useBackend();
  const [items, setItems] = useState<ExtensionItem[]>([]);
  const [translator, setTranslator] = useState(false);
  const [localPath, setLocalPath] = useState("");
  const [cwsTarget, setCwsTarget] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function load() {
    try {
      const [list, tr] = await Promise.all([
        backend.listExtensions(),
        backend.translatorEnabled(),
      ]);
      setItems(list);
      setTranslator(tr);
      setError(null);
    } catch (reason) {
      setError(toBackendError(reason).message);
    }
  }

  useEffect(() => {
    let active = true;
    Promise.all([backend.listExtensions(), backend.translatorEnabled()]).then(
      ([list, tr]) => {
        if (!active) return;
        setItems(list);
        setTranslator(tr);
        setError(null);
      },
      (reason: unknown) => {
        if (active) setError(toBackendError(reason).message);
      },
    );
    return () => {
      active = false;
    };
  }, [backend]);

  async function toggleTranslator(next: boolean) {
    try {
      setTranslator(await backend.setTranslatorEnabled(next));
      toast(next ? "已全局开启内置网页翻译插件" : "已关闭内置网页翻译插件");
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  async function importLocal() {
    if (!localPath.trim()) return;
    setBusy(true);
    try {
      const ext = await backend.importExtensionLocal(localPath.trim());
      setLocalPath("");
      await load();
      toast(`已导入扩展“${ext.name}”`);
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    } finally {
      setBusy(false);
    }
  }

  async function installCws() {
    if (!cwsTarget.trim()) return;
    setBusy(true);
    try {
      const ext = await backend.installExtensionCws(cwsTarget.trim());
      setCwsTarget("");
      await load();
      toast(`已从 Chrome 商店安装“${ext.name}”`);
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    } finally {
      setBusy(false);
    }
  }

  async function toggleDefault(ext: ExtensionItem) {
    try {
      await backend.setExtensionDefault(ext.id, !ext.enabled_by_default);
      await load();
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  async function remove(ext: ExtensionItem) {
    try {
      await backend.deleteExtension(ext.id);
      await load();
      toast(`已删除扩展“${ext.name}”`);
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  return (
    <Page title="扩展" subtitle="管理内置网页翻译、本地扩展与 Chrome 应用店扩展">
      {error ? <Notice>{error}</Notice> : null}

      <section className="card settings" aria-labelledby="ext-builtin">
        <div className="settings__head">
          <div>
            <h2 id="ext-builtin">内置网页翻译插件</h2>
            <p>开启后，所有环境启动时会自动加载 Bottreas 网页翻译插件，支持整页翻译与一键还原原文。</p>
          </div>
          <label className="row-actions">
            <input
              type="checkbox"
              checked={translator}
              onChange={(event) => void toggleTranslator(event.target.checked)}
            />
            <span>{translator ? "已开启" : "已关闭"}</span>
          </label>
        </div>
      </section>

      <section className="card settings" aria-labelledby="ext-install">
        <h2 id="ext-install">安装扩展</h2>
        <div className="inline-form">
          <Field label="从本地导入（文件夹 / .zip / .crx）">
            {(control) => (
              <input
                {...control}
                className="input"
                placeholder="输入扩展文件夹、.zip 或 .crx 的本地路径"
                value={localPath}
                onChange={(e) => setLocalPath(e.target.value)}
              />
            )}
          </Field>
          <Button disabled={busy || !localPath.trim()} onClick={() => void importLocal()}>
            本地导入
          </Button>
        </div>
        <div className="inline-form">
          <Field label="从 Chrome 网上应用店下载">
            {(control) => (
              <input
                {...control}
                className="input"
                placeholder="粘贴 32 位扩展 ID 或 Chrome 商店链接"
                value={cwsTarget}
                onChange={(e) => setCwsTarget(e.target.value)}
              />
            )}
          </Field>
          <Button disabled={busy || !cwsTarget.trim()} onClick={() => void installCws()}>
            商店安装
          </Button>
        </div>
      </section>

      <section className="card settings" aria-labelledby="ext-list">
        <h2 id="ext-list">已安装扩展（{items.length}）</h2>
        {items.length === 0 ? (
          <p className="muted">还没有导入第三方扩展。可在上方导入本地扩展包或 Chrome 商店扩展。</p>
        ) : (
          <div className="stack">
            {items.map((ext) => (
              <div key={ext.id} className="settings__head">
                <div>
                  <strong>{ext.name}</strong>{" "}
                  <Badge>{ext.version || "1.0"}</Badge>{" "}
                  <Badge tone={ext.enabled_by_default ? "ok" : undefined}>
                    {ext.enabled_by_default ? "默认启用" : "按环境启用"}
                  </Badge>
                  {ext.description ? <p className="muted">{ext.description}</p> : null}
                </div>
                <div className="row-actions">
                  <Button size="sm" onClick={() => void toggleDefault(ext)}>
                    {ext.enabled_by_default ? "改为按环境" : "设为默认启用"}
                  </Button>
                  <Button size="sm" onClick={() => void remove(ext)}>
                    删除
                  </Button>
                </div>
              </div>
            ))}
          </div>
        )}
      </section>
    </Page>
  );
}
