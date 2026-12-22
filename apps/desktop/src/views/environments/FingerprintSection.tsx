import { useEffect, useState } from "react";
import type {
  ConsistencyIssue,
  FingerprintConfig,
  FingerprintTemplate,
  OsProfile,
  WebRtcMode,
} from "../../platform/types";
import { useBackend } from "../../state/context";
import { Button, Field, Notice } from "../../ui/components";

const OS_OPTIONS: [OsProfile, string][] = [
  ["windows11", "Windows 11"],
  ["windows10", "Windows 10"],
  ["macos_arm", "macOS (Apple Silicon)"],
  ["macos_intel", "macOS (Intel)"],
  ["linux_x64", "Linux x64"],
];

const WEBRTC_OPTIONS: [WebRtcMode, string][] = [
  ["proxy_only", "仅走代理链路（推荐）"],
  ["disabled", "始终禁用非代理 UDP"],
  ["default", "直连默认（绑定代理时仍防泄露）"],
];

const MEMORIES = [0.25, 0.5, 1, 2, 4, 8];

export function FingerprintSection({
  value,
  onChange,
}: {
  value: FingerprintConfig | null;
  onChange: (next: FingerprintConfig | null) => void;
}) {
  const backend = useBackend();
  const [templates, setTemplates] = useState<FingerprintTemplate[]>([]);
  const [issues, setIssues] = useState<ConsistencyIssue[]>([]);

  useEffect(() => {
    let active = true;
    backend
      .fingerprintTemplates()
      .then((list) => {
        if (active) setTemplates(list);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [backend]);

  useEffect(() => {
    if (!value || !value.enabled) return;
    let active = true;
    backend
      .validateFingerprint(value)
      .then((found) => {
        if (active) setIssues(found);
      })
      .catch(() => {
        if (active) setIssues([]);
      });
    return () => {
      active = false;
    };
  }, [backend, value]);

  const visibleIssues = value?.enabled ? issues : [];

  async function toggleEnabled(checked: boolean) {
    if (!checked) {
      onChange(null);
      return;
    }
    const generated = await backend.generateFingerprint("windows11");
    onChange(generated);
  }

  async function regenerate(os: OsProfile) {
    const next = await backend.generateFingerprint(os);
    onChange(next);
  }

  function update(patch: Partial<FingerprintConfig>) {
    if (!value) return;
    onChange({ ...value, ...patch });
  }

  return (
    <fieldset className="field">
      <legend>内核级指纹（第二阶段）</legend>
      <label className="check">
        <input
          type="checkbox"
          checked={Boolean(value?.enabled)}
          onChange={(event) => void toggleEnabled(event.target.checked)}
        />
        <span>启用独立内核指纹（未启用时沿用本机真实特征）</span>
      </label>

      {value?.enabled ? (
        <div style={{ display: "grid", gap: "10px", marginTop: "10px" }}>
          <div style={{ display: "flex", gap: "8px", flexWrap: "wrap", alignItems: "end" }}>
            <div style={{ flex: "1 1 200px" }}>
              <Field label="系统模板">
                {(control) => (
                  <select
                    {...control}
                    className="input"
                    value={value.os}
                    onChange={(event) => void regenerate(event.target.value as OsProfile)}
                  >
                    {OS_OPTIONS.map(([id, label]) => (
                      <option key={id} value={id}>
                        {label}
                      </option>
                    ))}
                  </select>
                )}
              </Field>
            </div>
            <Button onClick={() => void regenerate(value.os)}>随机生成一致指纹</Button>
          </div>

          {templates.length > 0 ? (
            <Field label="快速套用预置设备">
              {(control) => (
                <select
                  {...control}
                  className="input"
                  value=""
                  onChange={(event) => {
                    const tpl = templates.find((t) => t.id === event.target.value);
                    if (tpl) onChange({ ...tpl.config, seed: Math.floor(Math.random() * 900_000) + 1 });
                  }}
                >
                  <option value="">选择预置模板…</option>
                  {templates.map((tpl) => (
                    <option key={tpl.id} value={tpl.id}>
                      {tpl.label}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          ) : null}

          <label className="check">
            <input
              type="checkbox"
              checked={value.follow_proxy_geo}
              onChange={(event) => update({ follow_proxy_geo: event.target.checked })}
            />
            <span>根据代理出口国家自动对齐时区与语言</span>
          </label>

          <div className="field-pair">
            <Field label="时区（IANA）">
              {(control) => (
                <input
                  {...control}
                  className="input"
                  value={value.timezone}
                  onChange={(event) => update({ timezone: event.target.value })}
                />
              )}
            </Field>
            <Field label="首选语言">
              {(control) => (
                <input
                  {...control}
                  className="input"
                  value={value.languages.join(", ")}
                  onChange={(event) =>
                    update({
                      languages: event.target.value
                        .split(",")
                        .map((s) => s.trim())
                        .filter(Boolean),
                    })
                  }
                />
              )}
            </Field>
          </div>

          <div className="field-pair">
            <Field label="屏幕分辨率">
              {(control) => (
                <input
                  {...control}
                  className="input"
                  value={`${value.screen_width}x${value.screen_height}`}
                  onChange={(event) => {
                    const [w, h] = event.target.value.split(/[x×]/i).map((v) => Number(v.trim()));
                    if (
                      w !== undefined &&
                      h !== undefined &&
                      Number.isInteger(w) &&
                      Number.isInteger(h) &&
                      w >= 800 &&
                      h >= 600
                    ) {
                      update({ screen_width: w, screen_height: h });
                    }
                  }}
                />
              )}
            </Field>
            <Field label="CPU 核数 / 内存 (GB)">
              {(control) => (
                <div style={{ display: "flex", gap: "6px" }}>
                  <input
                    {...control}
                    type="number"
                    min={2}
                    max={32}
                    step={2}
                    className="input"
                    aria-label="CPU 核心数"
                    value={value.hardware_concurrency}
                    onChange={(event) =>
                      update({ hardware_concurrency: Math.max(1, Number(event.target.value) || 8) })
                    }
                  />
                  <select
                    className="input"
                    aria-label="设备内存"
                    value={value.device_memory}
                    onChange={(event) => update({ device_memory: Number(event.target.value) })}
                  >
                    {MEMORIES.map((m) => (
                      <option key={m} value={m}>
                        {m} GB
                      </option>
                    ))}
                  </select>
                </div>
              )}
            </Field>
          </div>

          <Field label="WebRTC 策略">
            {(control) => (
              <select
                {...control}
                className="input"
                value={value.webrtc_mode}
                onChange={(event) => update({ webrtc_mode: event.target.value as WebRtcMode })}
              >
                {WEBRTC_OPTIONS.map(([mode, label]) => (
                  <option key={mode} value={mode}>
                    {label}
                  </option>
                ))}
              </select>
            )}
          </Field>

          <Field label="WebGL Renderer">
            {(control) => (
              <input
                {...control}
                className="input"
                value={value.webgl_renderer}
                onChange={(event) => update({ webgl_renderer: event.target.value })}
              />
            )}
          </Field>

          <div style={{ display: "flex", gap: "14px", flexWrap: "wrap" }}>
            <label className="check">
              <input
                type="checkbox"
                checked={value.canvas_noise}
                onChange={(event) => update({ canvas_noise: event.target.checked })}
              />
              <span>Canvas 确定性微扰（种子 #{value.seed}）</span>
            </label>
            <label className="check">
              <input
                type="checkbox"
                checked={value.audio_noise}
                onChange={(event) => update({ audio_noise: event.target.checked })}
              />
              <span>AudioContext 确定性微扰</span>
            </label>
          </div>

          {visibleIssues.length > 0 ? (
            <Notice tone={visibleIssues.some((i) => i.severity === "error") ? "danger" : "warn"}>
              一致性检查提醒：{visibleIssues.map((i) => i.message).join("；")}
            </Notice>
          ) : null}
        </div>
      ) : null}
    </fieldset>
  );
}
