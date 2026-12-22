import { useEffect, useState } from "react";
import { toBackendError, type AiConfigInput, type AiConfigView } from "../../platform/types";
import { isHttpUrl } from "../../platform/validate";
import { useBackend } from "../../state/context";
import { Button, Field, Notice } from "../../ui/components";
import { toast } from "../../ui/toast";

const PRESETS: { label: string; base_url: string; model: string }[] = [
  { label: "OpenAI", base_url: "https://api.openai.com/v1", model: "gpt-4o-mini" },
  {
    label: "火山方舟 Ark",
    base_url: "https://ark.cn-beijing.volces.com/api/v3",
    model: "doubao-seed-1-6-250615",
  },
  { label: "DeepSeek", base_url: "https://api.deepseek.com/v1", model: "deepseek-chat" },
  { label: "本地 Ollama", base_url: "http://127.0.0.1:11434/v1", model: "qwen2.5:7b" },
];

export function AiSettings() {
  const backend = useBackend();
  const [saved, setSaved] = useState<AiConfigView | null>(null);
  const [enabled, setEnabled] = useState(false);
  const [baseUrl, setBaseUrl] = useState("https://api.openai.com/v1");
  const [model, setModel] = useState("gpt-4o-mini");
  const [systemPrompt, setSystemPrompt] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [clearKey, setClearKey] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [testing, setTesting] = useState(false);

  useEffect(() => {
    let active = true;
    backend
      .aiConfig()
      .then((cfg) => {
        if (!active) return;
        setSaved(cfg);
        setEnabled(cfg.enabled);
        setBaseUrl(cfg.base_url);
        setModel(cfg.model);
        setSystemPrompt(cfg.system_prompt);
      })
      .catch((reason: unknown) => {
        if (active) setError(toBackendError(reason).message);
      });
    return () => {
      active = false;
    };
  }, [backend]);

  function buildInput(): AiConfigInput {
    return {
      enabled,
      base_url: baseUrl.trim(),
      model: model.trim(),
      system_prompt: systemPrompt.trim(),
      api_key: clearKey ? "" : apiKey.trim() ? apiKey.trim() : null,
    };
  }

  async function save(event: React.FormEvent) {
    event.preventDefault();
    if (!isHttpUrl(baseUrl.trim())) return setError("AI 接口地址只支持 http 和 https");
    if (!model.trim()) return setError("模型名称不能为空");
    setBusy(true);
    setError(null);
    try {
      const next = await backend.setAiConfig(buildInput());
      setSaved(next);
      setApiKey("");
      setClearKey(false);
      toast("已保存 AI 侧栏配置，新启动的环境将自动加载");
    } catch (reason) {
      setError(toBackendError(reason).message);
    } finally {
      setBusy(false);
    }
  }

  async function test() {
    if (!isHttpUrl(baseUrl.trim())) return setError("AI 接口地址只支持 http 和 https");
    if (!model.trim()) return setError("模型名称不能为空");
    setTesting(true);
    setError(null);
    try {
      const res = await backend.testAiConfig(buildInput());
      toast(`模型连接成功（${res.latency_ms} ms）：${res.reply}`);
    } catch (reason) {
      setError(toBackendError(reason).message);
    } finally {
      setTesting(false);
    }
  }

  return (
    <section className="card settings" aria-labelledby="settings-ai">
      <div className="settings__head">
        <div>
          <h2 id="settings-ai">AI 侧栏（第三阶段）</h2>
          <p>
            开启后，浏览器环境会自动加载原生 Side Panel 侧栏，支持总结当前页、多轮问答和网页操作。API Key 仅保存在系统钥匙串，不会暴露给网页或浏览器扩展。
          </p>
        </div>
        <label className="check">
          <input
            type="checkbox"
            checked={enabled}
            onChange={(event) => setEnabled(event.target.checked)}
          />
          <span>启用内置 AI 侧栏</span>
        </label>
      </div>

      {error ? <Notice tone="danger">{error}</Notice> : null}

      <div style={{ display: "flex", gap: "6px", flexWrap: "wrap", marginBottom: "8px" }}>
        {PRESETS.map((preset) => (
          <Button
            key={preset.label}
            onClick={() => {
              setBaseUrl(preset.base_url);
              setModel(preset.model);
              setError(null);
            }}
          >
            {preset.label}
          </Button>
        ))}
      </div>

      <form onSubmit={(event) => void save(event)} style={{ display: "grid", gap: "10px" }}>
        <div className="field-pair">
          <Field label="OpenAI 兼容接口地址">
            {(control) => (
              <input
                {...control}
                className="input"
                inputMode="url"
                spellCheck={false}
                value={baseUrl}
                onChange={(event) => {
                  setBaseUrl(event.target.value);
                  setError(null);
                }}
              />
            )}
          </Field>
          <Field label="模型名称">
            {(control) => (
              <input
                {...control}
                className="input"
                spellCheck={false}
                value={model}
                onChange={(event) => {
                  setModel(event.target.value);
                  setError(null);
                }}
              />
            )}
          </Field>
        </div>

        <Field
          label="API Key"
          hint={
            saved?.has_api_key && !clearKey
              ? "已保存在系统钥匙串（留空则保持不变）。本地 Ollama 可不填。"
              : "仅写入系统钥匙串，不回显、不进数据库和日志。"
          }
        >
          {(control) => (
            <div style={{ display: "flex", gap: "8px" }}>
              <input
                {...control}
                type="password"
                className="input"
                autoComplete="off"
                placeholder={saved?.has_api_key && !clearKey ? "已配置（输入新密钥可覆盖）" : "sk-..."}
                value={apiKey}
                onChange={(event) => {
                  setApiKey(event.target.value);
                  setClearKey(false);
                }}
              />
              {saved?.has_api_key && !clearKey ? (
                <Button onClick={() => setClearKey(true)}>清除密钥</Button>
              ) : null}
            </div>
          )}
        </Field>

        <Field label="系统提示词">
          {(control) => (
            <textarea
              {...control}
              className="input"
              rows={2}
              value={systemPrompt}
              onChange={(event) => setSystemPrompt(event.target.value)}
            />
          )}
        </Field>

        <div style={{ display: "flex", gap: "8px", justifyContent: "flex-end" }}>
          <Button disabled={testing || busy} onClick={() => void test()}>
            {testing ? "测试中…" : "测试连接"}
          </Button>
          <Button variant="primary" type="submit" disabled={busy}>
            {busy ? "保存中…" : "保存配置"}
          </Button>
        </div>
      </form>
    </section>
  );
}
