import { countryName, proxyErrorText, timeAgo } from "../../lib/format";
import type { EnvRow } from "../../lib/filter";
import type { Group } from "../../platform/types";
import type { ShownState } from "../../state/store";
import { Badge, Button, IconButton, type Tone } from "../../ui/components";
import { Icon } from "../../ui/icons";

const STATES: Record<ShownState, { label: string; tone: Tone }> = {
  stopped: { label: "已停止", tone: "neutral" },
  queued: { label: "排队中", tone: "busy" },
  starting: { label: "启动中", tone: "busy" },
  running: { label: "运行中", tone: "ok" },
  stopping: { label: "停止中", tone: "busy" },
  crashed: { label: "异常退出", tone: "danger" },
};

export function EnvItem({
  row,
  index,
  group,
  selected,
  onSelect,
  onStart,
  onStop,
  onRestart,
  onEdit,
  onTrash,
}: {
  row: EnvRow;
  index: number;
  group: Group | undefined;
  selected: boolean;
  onSelect: (selected: boolean) => void;
  onStart: () => void;
  onStop: () => void;
  onRestart: () => void;
  onEdit: () => void;
  onTrash: () => void;
}) {
  const { env, state, proxy, startError } = row;
  const { label, tone } = STATES[state];
  const idle = state === "stopped" || state === "crashed";

  return (
    <div role="row" className="table__row" data-selected={selected || undefined} data-testid="env-row">
      <div role="cell" className="cell-check">
        <input
          type="checkbox"
          aria-label={`选择 ${env.name}`}
          checked={selected}
          onChange={(event) => onSelect(event.target.checked)}
        />
      </div>
      <div role="cell" className="cell-index muted">
        {index}
      </div>
      <div role="rowheader" className="cell-main">
        <span className="swatch" style={{ backgroundColor: env.color }} />
        <div className="stack">
          <span className="cell-title" title={env.name}>
            {env.name}
          </span>
          <span className="badges">
            <Badge tone={tone}>{label}</Badge>
            {env.proxy_error ? <Badge tone="danger">代理异常</Badge> : null}
          </span>
          {env.proxy_error ? (
            <small className="text-danger">{proxyErrorText(env.proxy_error)}</small>
          ) : null}
          {env.restart_required ? (
            <small className="text-warn">
              代理已改，需重启生效{" "}
              {state === "running" ? (
                <button type="button" className="link" aria-label={`重启 ${env.name}`} onClick={onRestart}>
                  重启
                </button>
              ) : null}
            </small>
          ) : null}
          {startError ? <small className="text-danger">启动失败：{startError.message}</small> : null}
          {/* 备注列收起时在这里显示，两处不会同时出现。 */}
          {env.note ? (
            <small className="note-inline" title={env.note}>
              {env.note}
            </small>
          ) : null}
        </div>
      </div>
      <div role="cell" className="cell-run">
        {state === "running" ? (
          <Button size="sm" aria-label={`停止 ${env.name}`} onClick={onStop}>
            <Icon name="stop" size={14} />
            停止
          </Button>
        ) : (
          <Button
            size="sm"
            variant={state === "crashed" ? "primary" : "secondary"}
            disabled={!idle}
            aria-label={`${state === "crashed" ? "重新打开" : "启动"} ${env.name}`}
            onClick={onStart}
          >
            <Icon name="play" size={14} />
            {state === "crashed" ? "重新打开" : "启动"}
          </Button>
        )}
      </div>
      <div role="cell" className="cell-net stack">
        {env.proxy_id === null ? (
          <>
            <span>
              <Badge>直连</Badge>
            </span>
            <small>使用本机网络</small>
          </>
        ) : (
          <>
            <span className="cell-ellipsis">{proxy?.name ?? "代理"}</span>
            <small>
              {proxy?.last_exit_ip
                ? `${countryName(proxy.last_exit_country)} · ${proxy.last_exit_ip}`
                : proxy?.last_check_at
                  ? "上次检测失败"
                  : "尚未检测出口"}
            </small>
          </>
        )}
      </div>
      <div role="cell" className="cell-group">
        <span className="muted">{group?.name ?? "未分组"}</span>
        {env.tags.map((tag) => (
          <span key={tag} className="tag">
            {tag}
          </span>
        ))}
      </div>
      <div role="cell" className="cell-note" title={env.note || undefined}>
        {env.note || <span className="muted">—</span>}
      </div>
      <div role="cell" className="cell-last muted">
        {env.last_started_at ? timeAgo(env.last_started_at) : "从未启动"}
      </div>
      <div role="cell" className="cell-actions row-actions">
        <IconButton icon="edit" label={`编辑 ${env.name}`} onClick={onEdit} />
        <IconButton
          icon="trash"
          label={idle ? `移入回收站 ${env.name}` : `先停止才能删除 ${env.name}`}
          disabled={!idle}
          onClick={onTrash}
        />
      </div>
    </div>
  );
}
