import { useMemo, useState } from "react";
import { proxyAddress } from "../../lib/format";
import { parseProxies } from "../../lib/importProxies";
import { toBackendError, type Scheme } from "../../platform/types";
import { useActions, useAppState, useBackend } from "../../state/context";
import { Badge, Dialog, DialogForm, Field, Notice } from "../../ui/components";
import { toast } from "../../ui/toast";

export function ImportDialog({ onClose }: { onClose: () => void }) {
  const backend = useBackend();
  const { refresh } = useActions();
  const proxies = useAppState((state) => state.proxies);
  // 导入过程中列表会变，按打开时的列表判断重复，免得刚导入的变成“已有”。
  const [existing, setExisting] = useState(proxies);
  const [text, setText] = useState("");
  const [scheme, setScheme] = useState<Scheme>("socks5");
  const [failures, setFailures] = useState<string[]>([]);

  const lines = useMemo(() => parseProxies(text, scheme, existing), [text, scheme, existing]);
  const ready = lines.filter((line) => "input" in line);
  const broken = lines.filter((line) => "problem" in line && !line.skip).length;
  const skipped = lines.length - ready.length - broken;

  async function submit() {
    const failed: string[] = [];
    for (const { line, input } of ready) {
      try {
        await backend.createProxy(input);
      } catch (error) {
        failed.push(`第 ${line} 行：${toBackendError(error).message}`);
      }
    }
    const added = ready.length - failed.length;
    await refresh();
    if (added) toast(`已导入 ${added} 个代理`);
    if (!failed.length) return;
    // 留在弹窗里，已经导入的会标为重复，可以直接重试其余的。
    setExisting(await backend.proxies());
    setFailures(failed);
    return false;
  }

  return (
    <Dialog wide title="批量导入代理" onClose={onClose}>
      <DialogForm
        submitLabel={ready.length ? `导入 ${ready.length} 个` : "导入"}
        disabled={ready.length === 0}
        onSubmit={submit}
        onClose={onClose}
      >
        <Field
          label="代理列表"
          hint={
            <>
              每行一个，支持 <code>地址:端口</code>、<code>地址:端口:用户名:密码</code>、
              <code>用户名:密码@地址:端口</code>，前面可加 <code>socks5://</code>，末尾可加{" "}
              <code>#名称</code>。
            </>
          }
        >
          {(control) => (
            <textarea
              {...control}
              className="input input--code"
              rows={6}
              data-autofocus
              spellCheck={false}
              autoComplete="off"
              value={text}
              onChange={(event) => {
                setText(event.target.value);
                setFailures([]);
              }}
            />
          )}
        </Field>
        <Field label="没写协议的按">
          {(control) => (
            <select
              {...control}
              className="input input--short"
              value={scheme}
              onChange={(event) => setScheme(event.target.value as Scheme)}
            >
              <option value="socks5">SOCKS5</option>
              <option value="http">HTTP</option>
              <option value="https">HTTPS</option>
            </select>
          )}
        </Field>
        {failures.length ? (
          <Notice>
            {failures.map((failure) => (
              <div key={failure}>{failure}</div>
            ))}
          </Notice>
        ) : null}
        {lines.length ? (
          <>
            <p className="muted" role="status">
              可导入 {ready.length} 个
              {broken ? `，${broken} 行有错` : ""}
              {skipped ? `，${skipped} 行重复` : ""}
            </p>
            <ul className="preview" aria-label="导入预览" tabIndex={0}>
              {lines.map((line) => (
                <li key={line.line}>
                  <span className="muted">{line.line}</span>
                  {"input" in line ? (
                    <>
                      <span className="cell-ellipsis">
                        {line.input.name === `${line.input.host}:${line.input.port}`
                          ? null
                          : `${line.input.name} · `}
                        {proxyAddress(line.input)}
                        {line.input.username ? ` · ${line.input.username}` : ""}
                      </span>
                      <Badge>{line.input.password ? "含密码" : "无密码"}</Badge>
                    </>
                  ) : (
                    <span className={line.skip ? "muted" : "text-danger"}>{line.problem}</span>
                  )}
                </li>
              ))}
            </ul>
          </>
        ) : null}
      </DialogForm>
    </Dialog>
  );
}
