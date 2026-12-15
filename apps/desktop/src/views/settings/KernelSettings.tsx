import { useState } from "react";
import { megabytes } from "../../lib/format";
import { toBackendError, type KernelStatus } from "../../platform/types";
import { useActions, useAppState, useBackend } from "../../state/context";
import { Badge, Button, Notice } from "../../ui/components";

export function KernelSettings() {
  const backend = useBackend();
  const { setKernel } = useActions();
  const kernel = useAppState((state) => state.kernel);
  const [busy, setBusy] = useState(false);
  const [checked, setChecked] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function run(action: () => Promise<KernelStatus>) {
    setBusy(true);
    setError(null);
    try {
      setKernel(await action());
      return true;
    } catch (reason) {
      setError(toBackendError(reason).message);
      return false;
    } finally {
      setBusy(false);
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
    </section>
  );
}
