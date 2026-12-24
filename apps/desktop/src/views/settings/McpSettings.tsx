import { useEffect, useState } from "react";
import {
  toBackendError,
  type McpDiscoveryResult,
  type McpServer,
  type McpToolCallResult,
  type McpTransport,
} from "../../platform/types";
import { useBackend } from "../../state/context";
import { Badge, Button, Field, Notice } from "../../ui/components";
import { toast } from "../../ui/toast";

export function McpSettings() {
  const backend = useBackend();
  const [servers, setServers] = useState<McpServer[]>([]);
  const [name, setName] = useState("");
  const [transport, setTransport] = useState<McpTransport>("stdio");
  const [command, setCommand] = useState("");
  const [argsText, setArgsText] = useState("");
  const [url, setUrl] = useState("");
  const [authToken, setAuthToken] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [discoveries, setDiscoveries] = useState<Record<string, McpDiscoveryResult>>({});
  const [callResult, setCallResult] = useState<McpToolCallResult | null>(null);

  async function reload() {
    try {
      setServers(await backend.listMcpServers());
    } catch (reason) {
      setError(toBackendError(reason).message);
    }
  }

  useEffect(() => {
    let active = true;
    backend.listMcpServers().then(
      (list) => {
        if (active) setServers(list);
      },
      () => {},
    );
    return () => {
      active = false;
    };
  }, [backend]);

  async function addServer() {
    setBusy(true);
    setError(null);
    try {
      const args = argsText
        .split(/\s+/)
        .map((s) => s.trim())
        .filter(Boolean);
      await backend.saveMcpServer(null, {
        name: name.trim(),
        transport,
        command: transport === "stdio" ? command.trim() : "",
        args: transport === "stdio" ? args : [],
        url: transport === "http" ? url.trim() : "",
        enabled: true,
        auth_token: transport === "http" && authToken.trim() ? authToken.trim() : null,
      });
      setName("");
      setCommand("");
      setArgsText("");
      setUrl("");
      setAuthToken("");
      await reload();
      toast("已添加通用 MCP 服务");
    } catch (reason) {
      setError(toBackendError(reason).message);
    } finally {
      setBusy(false);
    }
  }

  async function discover(id: string) {
    setBusy(true);
    setError(null);
    try {
      const res = await backend.discoverMcpServer(id);
      setDiscoveries((cur) => ({ ...cur, [id]: res }));
      toast(`已连接 ${res.server_info_name}，发现 ${res.tools.length} 个工具（${res.latency_ms}ms）`);
    } catch (reason) {
      setError(toBackendError(reason).message);
    } finally {
      setBusy(false);
    }
  }

  async function testTool(serverId: string, toolName: string) {
    setBusy(true);
    setError(null);
    try {
      const res = await backend.callMcpTool(serverId, toolName, {});
      setCallResult(res);
      toast(res.is_error ? `工具 ${toolName} 返回错误` : `工具 ${toolName} 调用成功`, {
        tone: res.is_error ? "error" : "info",
      });
    } catch (reason) {
      setError(toBackendError(reason).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="card settings" aria-labelledby="settings-mcp">
      <div className="settings__head">
        <div>
          <h2 id="settings-mcp">通用 MCP Client</h2>
          <p>
            接入任意标准 Model Context Protocol 服务（Stdio 或 Streamable HTTP / SSE），
            启用后会自动挂载到内置 AI 侧栏与本机开放接口（/v1/mcp/*）。令牌仅存系统钥匙串。
          </p>
        </div>
        <Badge>{servers.filter((s) => s.enabled).length} 个已启用</Badge>
      </div>

      {error ? <Notice>{error}</Notice> : null}

      <div className="field-pair">
        <Field label="服务名称">
          {(control) => (
            <input
              {...control}
              className="input"
              placeholder="例如：filesystem / fetch / 自定义 MCP"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        <Field label="传输协议">
          {(control) => (
            <select
              {...control}
              className="input"
              value={transport}
              onChange={(e) => setTransport(e.target.value as McpTransport)}
            >
              <option value="stdio">Stdio（本地子进程）</option>
              <option value="http">Streamable HTTP / SSE</option>
            </select>
          )}
        </Field>
      </div>

      {transport === "stdio" ? (
        <div className="field-pair">
          <Field label="启动命令">
            {(control) => (
              <input
                {...control}
                className="input"
                placeholder="例如：npx 或 python3"
                value={command}
                onChange={(e) => setCommand(e.target.value)}
              />
            )}
          </Field>
          <Field label="命令行参数（空格分隔）">
            {(control) => (
              <input
                {...control}
                className="input"
                placeholder="例如：-y @modelcontextprotocol/server-memory"
                value={argsText}
                onChange={(e) => setArgsText(e.target.value)}
              />
            )}
          </Field>
        </div>
      ) : (
        <div className="field-pair">
          <Field label="HTTP MCP 端点地址">
            {(control) => (
              <input
                {...control}
                className="input"
                placeholder="https://example.com/mcp"
                value={url}
                onChange={(e) => setUrl(e.target.value)}
              />
            )}
          </Field>
          <Field label="Bearer 鉴权令牌（可选，仅存钥匙串）">
            {(control) => (
              <input
                {...control}
                className="input"
                type="password"
                value={authToken}
                onChange={(e) => setAuthToken(e.target.value)}
              />
            )}
          </Field>
        </div>
      )}

      <div>
        <Button variant="primary" disabled={busy || !name.trim()} onClick={() => void addServer()}>
          添加 MCP 服务
        </Button>
      </div>

      {servers.length ? (
        <div className="stack">
          {servers.map((s) => {
            const disc = discoveries[s.id];
            return (
              <div key={s.id} className="stack">
                <div className="settings__head">
                  <div>
                    <strong>{s.name}</strong>{" "}
                    <Badge>{s.transport.toUpperCase()}</Badge>{" "}
                    <Badge tone={s.enabled ? "ok" : undefined}>
                      {s.enabled ? "已启用" : "已停用"}
                    </Badge>
                    <p className="muted">
                      {s.transport === "stdio"
                        ? `${s.command} ${s.args.join(" ")}`.trim()
                        : s.url}
                    </p>
                  </div>
                  <div className="row-actions">
                    <Button size="sm" disabled={busy} onClick={() => void discover(s.id)}>
                      发现工具
                    </Button>
                    <Button
                      size="sm"
                      onClick={() => void backend.toggleMcpServer(s.id, !s.enabled).then(reload)}
                    >
                      {s.enabled ? "停用" : "启用"}
                    </Button>
                    <Button
                      size="sm"
                      onClick={() => void backend.deleteMcpServer(s.id).then(reload)}
                    >
                      删除
                    </Button>
                  </div>
                </div>
                {disc ? (
                  <div className="row-actions">
                    <small className="muted">
                      {disc.server_info_name} ({disc.protocol_version})：
                    </small>
                    {disc.tools.map((tool) => (
                      <Button
                        key={tool.name}
                        size="sm"
                        disabled={busy}
                        onClick={() => void testTool(s.id, tool.name)}
                      >
                        调用 {tool.name}
                      </Button>
                    ))}
                  </div>
                ) : null}
              </div>
            );
          })}
        </div>
      ) : null}

      {callResult ? (
        <Notice tone={callResult.is_error ? "danger" : "info"}>
          工具 {callResult.tool_name} 返回：{callResult.content.slice(0, 300)}
        </Notice>
      ) : null}
    </section>
  );
}
