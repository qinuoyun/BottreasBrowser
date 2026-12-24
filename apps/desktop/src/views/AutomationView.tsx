import { useEffect, useState } from "react";
import {
  toBackendError,
  type RpaFlow,
  type RpaRunReport,
  type RpaSchedule,
  type RpaStep,
  type SyncStatus,
} from "../platform/types";
import { useAppState, useBackend } from "../state/context";
import { Badge, Button, Field, Notice, Page } from "../ui/components";
import { toast } from "../ui/toast";

const SAMPLE_STEPS: RpaStep[] = [
  { type: "navigate", url: "https://example.com" },
  { type: "wait", ms: 800 },
  { type: "extract", selector: "h1" },
];

export function AutomationView() {
  const backend = useBackend();
  const environments = useAppState((state) => state.environments);
  const runningEnvs = environments.filter((env) => env.state === "running");

  const [broadcastUrl, setBroadcastUrl] = useState("https://example.com");
  const [sync, setSync] = useState<SyncStatus | null>(null);
  const [masterId, setMasterId] = useState("");
  const [followerIds, setFollowerIds] = useState<string[]>([]);

  const [flows, setFlows] = useState<RpaFlow[]>([]);
  const [schedules, setSchedules] = useState<RpaSchedule[]>([]);
  const [flowName, setFlowName] = useState("");
  const [flowDesc, setFlowDesc] = useState("");
  const [stepsJson, setStepsJson] = useState(JSON.stringify(SAMPLE_STEPS, null, 2));
  const [runEnvId, setRunEnvId] = useState("");
  const [lastReport, setLastReport] = useState<RpaRunReport | null>(null);

  const [schedFlowId, setSchedFlowId] = useState("");
  const [schedInterval, setSchedInterval] = useState("300");

  async function load() {
    try {
      const [s, fl, sc] = await Promise.all([
        backend.syncStatus(),
        backend.listRpaFlows(),
        backend.listRpaSchedules(),
      ]);
      setSync(s);
      setFlows(fl);
      setSchedules(sc);
      if (!schedFlowId && fl[0]) setSchedFlowId(fl[0].id);
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  useEffect(() => {
    let active = true;
    Promise.all([backend.syncStatus(), backend.listRpaFlows(), backend.listRpaSchedules()]).then(
      ([s, fl, sc]) => {
        if (!active) return;
        setSync(s);
        setFlows(fl);
        setSchedules(sc);
        setSchedFlowId((cur) => cur || fl[0]?.id || "");
      },
      (reason: unknown) => {
        if (active) toast(toBackendError(reason).message, { tone: "error" });
      },
    );
    return () => {
      active = false;
    };
  }, [backend]);

  async function tileAll() {
    try {
      const n = await backend.tileWindows({
        screen_width: window.screen.availWidth || 1920,
        screen_height: window.screen.availHeight || 1040,
        columns: null,
        gap: 8,
      });
      toast(`已平铺排列 ${n} 个运行中的窗口`);
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  async function broadcast() {
    try {
      const n = await backend.broadcastOpenUrl(broadcastUrl.trim());
      toast(`已在 ${n} 个运行中的窗口打开该网址`);
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  async function startSync() {
    if (!masterId) return toast("请选择主控环境", { tone: "error" });
    const followers = followerIds.filter((id) => id !== masterId);
    if (!followers.length) return toast("请至少选择一个跟随环境", { tone: "error" });
    try {
      setSync(await backend.startSync(masterId, followers));
      toast("已开启跨窗口 DOM 群控同步");
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  async function stopSync() {
    try {
      setSync(await backend.stopSync());
      toast("已停止群控同步");
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  async function saveFlow() {
    try {
      const parsed = JSON.parse(stepsJson) as RpaStep[];
      await backend.saveRpaFlow(null, {
        name: flowName.trim(),
        description: flowDesc.trim(),
        steps: parsed,
      });
      setFlowName("");
      setFlowDesc("");
      await load();
      toast("已保存 RPA 流程");
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  async function runFlow(flowId: string) {
    const target = runEnvId || runningEnvs[0]?.id;
    if (!target) return toast("请先启动至少一个环境", { tone: "error" });
    try {
      const report = await backend.runRpaFlow(flowId, target);
      setLastReport(report);
      toast(report.ok ? "RPA 流程执行成功" : "RPA 流程执行中断", {
        tone: report.ok ? "info" : "error",
      });
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  async function addSchedule() {
    if (!schedFlowId) return toast("请先创建并选择 RPA 流程", { tone: "error" });
    const envIds = runningEnvs.length ? runningEnvs.map((e) => e.id) : environments.slice(0, 1).map((e) => e.id);
    if (!envIds.length) return toast("请先创建环境", { tone: "error" });
    try {
      await backend.createRpaSchedule({
        flow_id: schedFlowId,
        env_ids: envIds,
        interval_secs: Math.max(10, Number.parseInt(schedInterval, 10) || 300),
        enabled: true,
      });
      await load();
      toast("已创建 RPA 定时任务");
    } catch (reason) {
      toast(toBackendError(reason).message, { tone: "error" });
    }
  }

  return (
    <Page title="自动化" subtitle={`运行中环境 ${runningEnvs.length} 个 · 窗口平铺、DOM 群控同步与 RPA 调度`}>
      <section className="card settings" aria-labelledby="auto-windows">
        <div className="settings__head">
          <div>
            <h2 id="auto-windows">多窗口联动与一键平铺</h2>
            <p>跨 macOS / Windows / Linux 基于 CDP 协议统一排布窗口并同步打开目标网址。</p>
          </div>
          <Button variant="primary" disabled={!runningEnvs.length} onClick={() => void tileAll()}>
            一键平铺窗口
          </Button>
        </div>
        <div className="inline-form">
          <Field label="多窗口同时打开网址">
            {(control) => (
              <input
                {...control}
                className="input"
                value={broadcastUrl}
                onChange={(e) => setBroadcastUrl(e.target.value)}
                placeholder="https://..."
              />
            )}
          </Field>
          <Button disabled={!runningEnvs.length} onClick={() => void broadcast()}>
            批量打开
          </Button>
        </div>
      </section>

      <section className="card settings" aria-labelledby="auto-sync">
        <div className="settings__head">
          <div>
            <h2 id="auto-sync">跨窗口 DOM 群控同步</h2>
            <p>
              状态：
              {sync?.active ? (
                <Badge tone="ok">同步中（已重放 {sync.events_replayed} 次操作）</Badge>
              ) : (
                <Badge>未开启</Badge>
              )}
            </p>
          </div>
          {sync?.active ? (
            <Button onClick={() => void stopSync()}>停止同步</Button>
          ) : (
            <Button variant="primary" disabled={runningEnvs.length < 2} onClick={() => void startSync()}>
              开始同步
            </Button>
          )}
        </div>
        <div className="inline-form">
          <Field label="主控窗口">
            {(control) => (
              <select
                {...control}
                className="input"
                value={masterId}
                onChange={(e) => setMasterId(e.target.value)}
              >
                <option value="">选择运行中的主控环境</option>
                {runningEnvs.map((e) => (
                  <option key={e.id} value={e.id}>
                    {e.name}
                  </option>
                ))}
              </select>
            )}
          </Field>
          <Field label="跟随窗口（多选）">
            {() => (
              <div className="row-actions">
                {runningEnvs
                  .filter((e) => e.id !== masterId)
                  .map((e) => {
                    const on = followerIds.includes(e.id);
                    return (
                      <label key={e.id}>
                        <input
                          type="checkbox"
                          checked={on}
                          onChange={(ev) =>
                            setFollowerIds((cur) =>
                              ev.target.checked ? [...cur, e.id] : cur.filter((x) => x !== e.id),
                            )
                          }
                        />{" "}
                        {e.name}
                      </label>
                    );
                  })}
                {runningEnvs.length < 2 ? <span className="muted">需同时运行至少 2 个环境</span> : null}
              </div>
            )}
          </Field>
        </div>
      </section>

      <section className="card settings" aria-labelledby="auto-rpa">
        <h2 id="auto-rpa">RPA 自动化流程</h2>
        <div className="stack">
          <div className="inline-form">
            <Field label="流程名称">
              {(control) => (
                <input
                  {...control}
                  className="input"
                  value={flowName}
                  onChange={(e) => setFlowName(e.target.value)}
                  placeholder="例如：每日首页巡检"
                />
              )}
            </Field>
            <Field label="说明">
              {(control) => (
                <input
                  {...control}
                  className="input"
                  value={flowDesc}
                  onChange={(e) => setFlowDesc(e.target.value)}
                  placeholder="可选备注"
                />
              )}
            </Field>
          </div>
          <Field label="步骤列表（JSON：navigate / click / type / wait / scroll / extract / screenshot）">
            {(control) => (
              <textarea
                {...control}
                className="input"
                rows={5}
                value={stepsJson}
                onChange={(e) => setStepsJson(e.target.value)}
              />
            )}
          </Field>
          <div className="row-actions">
            <Button variant="primary" disabled={!flowName.trim()} onClick={() => void saveFlow()}>
              保存流程
            </Button>
            <select
              className="input"
              aria-label="选择执行环境"
              value={runEnvId}
              onChange={(e) => setRunEnvId(e.target.value)}
            >
              <option value="">默认第一个运行中环境</option>
              {runningEnvs.map((e) => (
                <option key={e.id} value={e.id}>
                  {e.name}
                </option>
              ))}
            </select>
          </div>
        </div>

        {flows.length ? (
          <div className="stack">
            {flows.map((f) => (
              <div key={f.id} className="settings__head">
                <div>
                  <strong>{f.name}</strong> <Badge>{f.steps.length} 步</Badge>
                  {f.description ? <p className="muted">{f.description}</p> : null}
                </div>
                <div className="row-actions">
                  <Button size="sm" variant="primary" onClick={() => void runFlow(f.id)}>
                    立即执行
                  </Button>
                  <Button
                    size="sm"
                    onClick={() => void backend.deleteRpaFlow(f.id).then(load)}
                  >
                    删除
                  </Button>
                </div>
              </div>
            ))}
          </div>
        ) : (
          <p className="muted">暂无保存的 RPA 流程。</p>
        )}

        {lastReport ? (
          <Notice tone={lastReport.ok ? "info" : "danger"}>
            最近执行结果（{lastReport.ok ? "成功" : "失败"}）：
            {lastReport.logs.map((l) => `#${l.step_index + 1} ${l.action}:${l.output ?? ""}`).join(" → ")}
          </Notice>
        ) : null}
      </section>

      <section className="card settings" aria-labelledby="auto-sched">
        <h2 id="auto-sched">定时任务调度</h2>
        <div className="inline-form">
          <Field label="选择流程">
            {(control) => (
              <select
                {...control}
                className="input"
                value={schedFlowId}
                onChange={(e) => setSchedFlowId(e.target.value)}
              >
                <option value="">选择流程</option>
                {flows.map((f) => (
                  <option key={f.id} value={f.id}>
                    {f.name}
                  </option>
                ))}
              </select>
            )}
          </Field>
          <Field label="执行间隔（秒）">
            {(control) => (
              <input
                {...control}
                className="input"
                type="number"
                min={10}
                value={schedInterval}
                onChange={(e) => setSchedInterval(e.target.value)}
              />
            )}
          </Field>
          <Button disabled={!schedFlowId} onClick={() => void addSchedule()}>
            添加定时任务
          </Button>
        </div>
        {schedules.map((s) => (
          <div key={s.id} className="settings__head">
            <div>
              <strong>{flows.find((f) => f.id === s.flow_id)?.name ?? s.flow_id}</strong>{" "}
              <Badge tone={s.enabled ? "ok" : undefined}>{s.enabled ? "运行中" : "已暂停"}</Badge>{" "}
              <span className="muted">
                每 {s.interval_secs} 秒 · {s.env_ids.length} 个环境
                {s.last_status ? ` · 上次：${s.last_status}` : ""}
              </span>
            </div>
            <div className="row-actions">
              <Button
                size="sm"
                onClick={() => void backend.toggleRpaSchedule(s.id, !s.enabled).then(load)}
              >
                {s.enabled ? "暂停" : "启用"}
              </Button>
              <Button
                size="sm"
                onClick={() => void backend.deleteRpaSchedule(s.id).then(load)}
              >
                删除
              </Button>
            </div>
          </div>
        ))}
      </section>
    </Page>
  );
}
