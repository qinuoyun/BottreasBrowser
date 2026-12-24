import { useEffect, useState } from "react";
import { megabytes } from "../../lib/format";
import {
  toBackendError,
  type KernelStatus,
  type KernelUpdateStatus,
} from "../../platform/types";
import { useActions, useAppState, useBackend } from "../../state/context";
import { Badge, Button, Field, Notice } from "../../ui/components";
import { toast } from "../../ui/toast";

export function KernelSettings() {
  const backend = useBackend();
  const { setKernel } = useActions();
  const kernel = useAppState((state) => state.kernel);
  const [busy, setBusy] = useState(false);
  const [checked, setChecked] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [updater, setUpdater] = useState<KernelUpdateStatus | null>(null);
  const [manifestUrl, setManifestUrl] = useState("");
  const [pubKey, setPubKey] = useState("");
  const [rateLimit, setRateLimit] = useState("0");

  useEffect(() => {
    void backend
      .kernelUpdaterStatus()
      .then((s) => {
        setUpdater(s);
        setManifestUrl(s.manifest_url ?? "");
      })
      .catch(() => {});
  }, [backend]);

  async function run(action: () => Promise<KernelStatus>) {
    setBusy(true);
    setError(null);
    try {
      setKernel(await action());
      void backend.kernelUpdaterStatus().then(setUpdater).catch(() => {});
      return true;
    } catch (reason) {
      setError(toBackendError(reason).message);
      return false;
    } finally {
      setBusy(false);
    }
  }

  async function saveUpdaterConfig() {
    try {
      await backend.configureKernelUpdater({
        manifest_url: manifestUrl.trim() || null,
        public_keys: pubKey.trim()
          ? pubKey
              .split(/[\s,]+/)
              .map((s) => s.trim())
              .filter(Boolean)
          : null,
        rate_limit_kbps: Math.max(0, Number.parseInt(rateLimit, 10) || 0),
      });
      toast("已保存签名内核更新配置");
      void backend.kernelUpdaterStatus().then(setUpdater).catch(() => {});
    } catch (reason) {
      setError(toBackendError(reason).message);
    }
  }

  async function rollback(id: string) {
    try {
      const res = await backend.rollbackKernel(id);
      toast(
        res.active
          ? `已切换内核至 ${res.id}`
          : `已安排冷启动切换至 ${res.id}（重启主控后生效）`,
      );
      void backend.kernelUpdaterStatus().then(setUpdater).catch(() => {});
    } catch (reason) {
      setError(toBackendError(reason).message);
    }
  }

  const progress = kernel?.progress;
  const broken = kernel !== null && kernel.state !== "ready";
  const install = () => run(() => backend.installKernel());

  return (
    <section className="card settings" aria-labelledby="settings-kernel">
      <div className="settings__head">
        <div>
          <h2 id="settings-kernel">浏览器内核</h2>
          <p>
            {kernel?.version ? `当前版本 ${kernel.version}` : "还没有安装"}{" "}
            {kernel?.state === "corrupt" ? <Badge tone="danger">校验失败</Badge> : null}
            {checked && !broken && !kernel?.latest ? <Badge tone="ok">已是最新</Badge> : null}
            {updater?.pending ? <Badge tone="busy">待切换 {updater.pending}</Badge> : null}
          </p>
        </div>
        {broken ? (
          <Button variant="primary" disabled={busy || !!progress} onClick={() => void install()}>
            {kernel.state === "missing" ? "下载内核" : "重新下载"}
          </Button>
        ) : (
          <Button
            disabled={busy || !!progress}
            onClick={async () => setChecked(await run(() => backend.checkKernelUpdate()))}
          >
            检查更新
          </Button>
        )}
      </div>
      {error ? <Notice>{error}</Notice> : null}
      {progress ? (
        <div className="stack">
          <progress aria-label="内核下载进度" max={progress.total} value={progress.received} />
          <small>
            正在下载和校验，{megabytes(progress.received)} / {megabytes(progress.total)}
          </small>
        </div>
      ) : kernel?.latest && !broken ? (
        <Notice
          tone="info"
          action={
            <Button size="sm" variant="primary" disabled={busy} onClick={() => void install()}>
              安装更新
            </Button>
          }
        >
          新版本 {kernel.latest} 可以安装。正在运行的环境不受影响，下次启动时使用新版本。
        </Notice>
      ) : null}

      <details className="stack">
        <summary style={{ cursor: "pointer" }}>签名清单源、限速与多版本回退</summary>
        <div className="field-pair">
          <Field label="签名清单地址（manifest.json）">
            {(control) => (
              <input
                {...control}
                className="input"
                placeholder="https://example.com/kernel/manifest.json"
                value={manifestUrl}
                onChange={(e) => setManifestUrl(e.target.value)}
              />
            )}
          </Field>
          <Field label="后台限速（KB/s，0 为不限）">
            {(control) => (
              <input
                {...control}
                className="input"
                type="number"
                min={0}
                value={rateLimit}
                onChange={(e) => setRateLimit(e.target.value)}
              />
            )}
          </Field>
        </div>
        <Field label="Ed25519 验签公钥（64 位十六进制，留空保持现有）">
          {(control) => (
            <input
              {...control}
              className="input"
              placeholder={updater?.has_public_keys ? "已配置公钥" : "粘贴 64 位十六进制公钥"}
              value={pubKey}
              onChange={(e) => setPubKey(e.target.value)}
            />
          )}
        </Field>
        <div>
          <Button size="sm" onClick={() => void saveUpdaterConfig()}>
            保存更新源配置
          </Button>
        </div>
        {updater?.installed?.length ? (
          <div className="stack">
            <strong>已保留的本机内核版本</strong>
            {updater.installed.map((item) => (
              <div key={item.id} className="settings__head">
                <span>
                  {item.id} {item.active ? <Badge tone="ok">当前使用</Badge> : null}
                </span>
                {!item.active ? (
                  <Button size="sm" onClick={() => void rollback(item.id)}>
                    回退到此版本
                  </Button>
                ) : null}
              </div>
            ))}
          </div>
        ) : null}
      </details>
    </section>
  );
}
