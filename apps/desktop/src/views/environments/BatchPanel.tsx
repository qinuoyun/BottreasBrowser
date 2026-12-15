import { useActions, useAppState } from "../../state/context";
import { Button } from "../../ui/components";

/** 批量操作的进度和结果汇总。结果留到用户关闭。 */
export function BatchPanel() {
  const batch = useAppState((state) => state.batch);
  const pending = useAppState((state) => state.pending);
  const { cancelBatch, dismissBatch, startMany, stopMany } = useActions();
  if (!batch) return null;

  const verb = batch.kind === "start" ? "启动" : "停止";
  const done = batch.succeeded + batch.failed.length + batch.cancelled;
  const queued = Object.values(pending).filter((value) => value === "queued").length;

  const parts = [`${batch.succeeded} 个成功`];
  if (batch.failed.length) parts.push(`${batch.failed.length} 个失败`);
  if (batch.cancelled) parts.push(`${batch.cancelled} 个已取消`);

  async function retry() {
    const ids = batch?.failed.map((item) => item.id) ?? [];
    await (batch?.kind === "start" ? startMany(ids) : stopMany(ids));
  }

  return (
    <section className="card batch" aria-label={`批量${verb}`}>
      <div className="batch__head">
        <strong role="status">
          {batch.finished
            ? `批量${verb}完成：${parts.join("，")}`
            : `正在${verb} ${batch.total} 个环境，已完成 ${done} 个`}
        </strong>
        <div className="row-actions">
          {!batch.finished && batch.kind === "start" ? (
            <Button size="sm" onClick={cancelBatch} disabled={queued === 0}>
              取消排队
            </Button>
          ) : null}
          {batch.finished && batch.failed.length ? (
            <Button size="sm" onClick={retry}>
              重试失败的
            </Button>
          ) : null}
          {batch.finished ? (
            <Button size="sm" onClick={dismissBatch}>
              知道了
            </Button>
          ) : null}
        </div>
      </div>
      {batch.finished ? null : (
        <progress aria-label={`批量${verb}进度`} max={batch.total} value={done} />
      )}
      {batch.failed.length ? (
        <ul className="batch__failed">
          {batch.failed.map(({ id, name, error }) => (
            <li key={id}>
              <b>{name}</b>
              <span>{error.message}</span>
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}
