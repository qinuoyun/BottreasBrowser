export interface Queue {
  /** 轮到时才执行。还没轮到就被取消时，以 signal.reason 失败。 */
  run<T>(task: () => Promise<T>, signal?: AbortSignal): Promise<T>;
}

/** 同时最多执行 limit 个任务，其余按先后排队。 */
export function createQueue(limit: number): Queue {
  let active = 0;
  const waiting: (() => void)[] = [];

  function release() {
    const next = waiting.shift();
    // 有人在等就把位置直接交给他，active 不变。
    if (next) next();
    else active--;
  }

  return {
    async run(task, signal) {
      if (active < limit) active++;
      else await new Promise<void>((resolve) => waiting.push(resolve));
      try {
        signal?.throwIfAborted();
        return await task();
      } finally {
        release();
      }
    },
  };
}
