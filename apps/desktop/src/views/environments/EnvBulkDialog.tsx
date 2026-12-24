import { useState } from "react";
import { toBackendError, type OsProfile } from "../../platform/types";
import { useActions, useAppState, useBackend } from "../../state/context";
import { Button, Dialog, Field, Notice } from "../../ui/components";
import { toast } from "../../ui/toast";

export function EnvBulkDialog({ onClose }: { onClose: () => void }) {
  const backend = useBackend();
  const { refresh } = useActions();
  const groups = useAppState((state) => state.groups);

  const [tab, setTab] = useState<"batch" | "csv">("batch");
  const [prefix, setPrefix] = useState("店铺");
  const [count, setCount] = useState("5");
  const [os, setOs] = useState<OsProfile>("windows11");
  const [groupId, setGroupId] = useState("");
  const [startUrl, setStartUrl] = useState("");
  const [autoProxy, setAutoProxy] = useState(false);

  const [csvText, setCsvText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function doBatchCreate() {
    setBusy(true);
    setError(null);
    try {
      const created = await backend.batchCreateEnvironments({
        prefix: prefix.trim(),
        count: Math.max(1, Math.min(200, Number.parseInt(count, 10) || 1)),
        group_id: groupId || null,
        start_url: startUrl.trim() || null,
        os,
        auto_assign_proxy: autoProxy,
      });
      await refresh();
      toast(`已批量创建 ${created.length} 个独立指纹环境`);
      onClose();
    } catch (reason) {
      setError(toBackendError(reason).message);
    } finally {
      setBusy(false);
    }
  }

  async function loadTemplate() {
    try {
      setCsvText(await backend.csvTemplate());
    } catch (reason) {
      setError(toBackendError(reason).message);
    }
  }

  async function exportCsv() {
    try {
      const csv = await backend.exportEnvironmentsCsv();
      setCsvText(csv);
      toast("已导出当前环境 CSV 内容到下方文本框");
    } catch (reason) {
      setError(toBackendError(reason).message);
    }
  }

  async function importCsv() {
    setBusy(true);
    setError(null);
    try {
      const report = await backend.importEnvironmentsCsv(csvText);
      await refresh();
      toast(
        report.errors.length
          ? `导入 ${report.created.length} 个，跳过 ${report.errors.length} 行`
          : `已导入 ${report.created.length} 个环境`,
      );
      if (!report.errors.length) onClose();
      else setError(report.errors.slice(0, 3).join("；"));
    } catch (reason) {
      setError(toBackendError(reason).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog title="批量新建与 CSV 导入导出" onClose={onClose}>
      <div className="stack">
        <div className="row-actions">
          <Button
            size="sm"
            variant={tab === "batch" ? "primary" : undefined}
            onClick={() => setTab("batch")}
          >
            批量创建
          </Button>
          <Button
            size="sm"
            variant={tab === "csv" ? "primary" : undefined}
            onClick={() => setTab("csv")}
          >
            CSV 导入 / 导出
          </Button>
        </div>

        {error ? <Notice>{error}</Notice> : null}

        {tab === "batch" ? (
          <>
            <div className="field-pair">
              <Field label="名称前缀">
                {(control) => (
                  <input
                    {...control}
                    className="input"
                    value={prefix}
                    onChange={(e) => setPrefix(e.target.value)}
                  />
                )}
              </Field>
              <Field label="数量（1–200）">
                {(control) => (
                  <input
                    {...control}
                    className="input"
                    type="number"
                    min={1}
                    max={200}
                    value={count}
                    onChange={(e) => setCount(e.target.value)}
                  />
                )}
              </Field>
            </div>
            <div className="field-pair">
              <Field label="指纹系统模板">
                {(control) => (
                  <select
                    {...control}
                    className="input"
                    value={os}
                    onChange={(e) => setOs(e.target.value as OsProfile)}
                  >
                    <option value="windows11">Windows 11</option>
                    <option value="windows10">Windows 10</option>
                    <option value="macos_arm">macOS Apple Silicon</option>
                    <option value="macos_intel">macOS Intel</option>
                    <option value="linux_x64">Linux x64</option>
                  </select>
                )}
              </Field>
              <Field label="分组">
                {(control) => (
                  <select
                    {...control}
                    className="input"
                    value={groupId}
                    onChange={(e) => setGroupId(e.target.value)}
                  >
                    <option value="">未分组</option>
                    {groups.map((g) => (
                      <option key={g.id} value={g.id}>
                        {g.name}
                      </option>
                    ))}
                  </select>
                )}
              </Field>
            </div>
            <Field label="默认启动页（可选）">
              {(control) => (
                <input
                  {...control}
                  className="input"
                  placeholder="https://"
                  value={startUrl}
                  onChange={(e) => setStartUrl(e.target.value)}
                />
              )}
            </Field>
            <label className="row-actions">
              <input
                type="checkbox"
                checked={autoProxy}
                onChange={(e) => setAutoProxy(e.target.checked)}
              />
              <span>从代理池自动轮询分配代理</span>
            </label>
            <div className="row-actions">
              <Button variant="primary" disabled={busy || !prefix.trim()} onClick={() => void doBatchCreate()}>
                {busy ? "创建中…" : "确认批量创建"}
              </Button>
              <Button onClick={onClose}>取消</Button>
            </div>
          </>
        ) : (
          <>
            <div className="row-actions">
              <Button size="sm" onClick={() => void loadTemplate()}>
                填入模板
              </Button>
              <Button size="sm" onClick={() => void exportCsv()}>
                导出当前环境 CSV
              </Button>
            </div>
            <Field label="CSV 内容（表头：name,group,proxy,start_url,os,tags,note）">
              {(control) => (
                <textarea
                  {...control}
                  className="input"
                  rows={8}
                  value={csvText}
                  onChange={(e) => setCsvText(e.target.value)}
                  placeholder="粘贴 CSV 内容或点击「填入模板」"
                />
              )}
            </Field>
            <div className="row-actions">
              <Button variant="primary" disabled={busy || !csvText.trim()} onClick={() => void importCsv()}>
                {busy ? "导入中…" : "导入 CSV"}
              </Button>
              <Button onClick={onClose}>关闭</Button>
            </div>
          </>
        )}
      </div>
    </Dialog>
  );
}
