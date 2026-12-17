import { useEffect, useId, useState } from "react";
import { toBackendError, type EnvView, type Overview } from "../../platform/types";
import { useAppState, useBackend } from "../../state/context";
import { Notice } from "../../ui/components";

type Loaded = { overview: Overview | null } | { error: string };

/** 网站在这个环境里读到的值，只读。启动时更新，机器忙时会在运行后再补全。 */
export function OverviewPanel({ env }: { env: EnvView }) {
  const backend = useBackend();
  const titleId = useId();
  // 弹窗打开期间环境可能启动，所以跟着最新状态走，不用打开时的那份。
  const current = useAppState((state) => state.environments.find(({ id }) => id === env.id)) ?? env;
  const [loaded, setLoaded] = useState<Loaded | null>(null);

  useEffect(() => {
    let cancelled = false;
    backend.overview(env.id).then(
      (overview) => cancelled || setLoaded({ overview }),
      (reason: unknown) => cancelled || setLoaded({ error: toBackendError(reason).message }),
    );
    return () => {
      cancelled = true;
    };
    // 每次收到事件都会重读列表，current 随之换成新对象。后台读全概述时
    // 环境的字段都不变，所以依赖整个对象，不挑字段。读回来之前保留旧内容。
  }, [backend, env.id, current]);

  return (
    // 内容比弹窗长，要能用键盘滚动。
    <section className="overview" aria-labelledby={titleId} tabIndex={0}>
      <h3 id={titleId}>环境概述</h3>
      {loaded === null ? null : "error" in loaded ? (
        <Notice>{loaded.error}</Notice>
      ) : loaded.overview ? (
        <Values overview={loaded.overview} />
      ) : (
        <p className="overview__note">
          {current.last_started_at === null
            ? "启动环境后可见。"
            : "还没有读到，重新启动环境后再看。"}
        </p>
      )}
    </section>
  );
}

function Values({ overview }: { overview: Overview }) {
  const time = new Date(overview.at).toLocaleString("zh-CN", {
    dateStyle: "medium",
    timeStyle: "short",
  });
  return (
    <>
      <p className="overview__note">网站在这个环境里读到的值，{time} 启动时读取。</p>
      {overview.stale ? <Notice tone="info">最近一次启动没有读到，这里是之前的值。</Notice> : null}
      <dl>
        {overview.rows.map(({ label, value, hint }) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd>
              {value}
              {hint ? <small>{hint}</small> : null}
            </dd>
          </div>
        ))}
      </dl>
    </>
  );
}
