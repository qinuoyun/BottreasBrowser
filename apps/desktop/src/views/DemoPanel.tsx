import { useState } from "react";
import type { EnvFault, MemoryBackend } from "../platform/memory";
import type { ProxyError } from "../platform/types";
import { useActions, useAppState } from "../state/context";
import { Button, Dialog, Field, Switch } from "../ui/components";
import { toast } from "../ui/toast";

const PROXY_FAULTS: Record<ProxyError["kind"], { label: string; error: ProxyError }> = {
  auth: { label: "认证失败", error: { kind: "auth" } },
  connect: { label: "连接失败", error: { kind: "connect", detail: "连接被拒绝" } },
  timeout: { label: "超时", error: { kind: "timeout" } },
  refused: { label: "拒绝请求", error: { kind: "refused", detail: "403 Forbidden" } },
};

/** 开关的状态要在面板关闭后保留，所以放在组件外面。 */
const toggles = { keychain: false, port: false, disk: false };

/** 只在内存后端下出现，用来演示和检查各种失败。 */
export function DemoPanel({ backend, onClose }: { backend: MemoryBackend; onClose: () => void }) {
  const { refresh } = useActions();
  const environments = useAppState((state) => state.environments);
  const proxies = useAppState((state) => state.proxies);
  const kernel = useAppState((state) => state.kernel);
  const [envId, setEnvId] = useState(environments[0]?.id ?? "");
  const [, redraw] = useState(0);
  const { simulate } = backend;
  const state = environments.find((env) => env.id === envId)?.state;

  function apply(action: () => void) {
    action();
    redraw((count) => count + 1);
    void refresh();
  }

  function failNext(fault: EnvFault, text: string) {
    simulate.environmentFault(envId, fault);
    toast(`下次启动会失败：${text}`);
  }

  return (
    <Dialog wide title="演示数据" onClose={onClose}>
      <div className="dialog__body">
        <p className="muted">
          当前没有连接主控，数据只在这个页面里，刷新后恢复原样。下面可以模拟各种故障。
        </p>
        <Field label="环境">
          {(control) => (
            <select
              {...control}
              className="input"
              value={envId}
              onChange={(event) => setEnvId(event.target.value)}
            >
              {environments.map((env) => (
                <option key={env.id} value={env.id}>
                  {env.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        <div className="row-actions">
          <Button
            size="sm"
            disabled={state !== "running"}
            onClick={() => apply(() => simulate.crash(envId))}
          >
            异常退出
          </Button>
          <Button size="sm" onClick={() => failNext("locked", "数据目录被占用")}>
            下次启动：目录被占用
          </Button>
          <Button size="sm" onClick={() => failNext("timeout", "浏览器没有就绪")}>
            下次启动：超时
          </Button>
          <Button
            size="sm"
            onClick={() => {
              simulate.slowOverview(envId);
              toast("下次启动后，概述会晚几秒读全");
            }}
          >
            下次启动：概述读得慢
          </Button>
        </div>
        <div className="demo-grid">
          {proxies.map((proxy) => (
            <Field key={proxy.id} label={`代理 ${proxy.name}`}>
              {(control) => (
                <select
                  {...control}
                  className="input"
                  value={simulate.proxyFaultOf(proxy.id)?.kind ?? ""}
                  onChange={({ target }) =>
                    apply(() =>
                      simulate.proxyFault(
                        proxy.id,
                        target.value ? PROXY_FAULTS[target.value as ProxyError["kind"]].error : null,
                      ),
                    )
                  }
                >
                  <option value="">正常</option>
                  {Object.entries(PROXY_FAULTS).map(([kind, { label }]) => (
                    <option key={kind} value={kind}>
                      {label}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          ))}
          <Field label="浏览器内核">
            {(control) => (
              <select
                {...control}
                className="input"
                value={kernel?.state ?? "ready"}
                onChange={({ target }) =>
                  apply(() => simulate.kernel(target.value as "ready" | "missing" | "corrupt"))
                }
              >
                <option value="ready">正常</option>
                <option value="missing">未安装</option>
                <option value="corrupt">校验失败</option>
              </select>
            )}
          </Field>
        </div>
        <Switch
          label="钥匙串拒绝访问"
          checked={toggles.keychain}
          onChange={(on) => apply(() => simulate.keychainDenied((toggles.keychain = on)))}
        />
        <Switch
          label="API 端口被占用"
          checked={toggles.port}
          onChange={(on) => apply(() => simulate.portBusy((toggles.port = on)))}
        />
        <Switch
          label="磁盘空间不足"
          checked={toggles.disk}
          onChange={(on) => apply(() => simulate.diskFull((toggles.disk = on)))}
        />
      </div>
    </Dialog>
  );
}
