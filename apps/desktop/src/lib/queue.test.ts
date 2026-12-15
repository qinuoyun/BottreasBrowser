import { expect, it } from "vitest";
import { createQueue } from "./queue";

it("同时执行的任务不超过上限，失败的任务会让出位置", async () => {
  const queue = createQueue(3);
  let active = 0;
  let peak = 0;
  const results = await Promise.allSettled(
    Array.from({ length: 9 }, (_, index) =>
      queue.run(async () => {
        peak = Math.max(peak, ++active);
        await new Promise((resolve) => setTimeout(resolve, 2));
        active--;
        if (index % 3 === 0) throw new Error("失败");
        return index;
      }),
    ),
  );
  expect(peak).toBe(3);
  expect(results.filter((r) => r.status === "rejected")).toHaveLength(3);
});

it("取消只影响还没开始的任务", async () => {
  const queue = createQueue(1);
  const controller = new AbortController();
  const started: number[] = [];
  const task = (id: number) =>
    queue.run(async () => {
      started.push(id);
      await new Promise((resolve) => setTimeout(resolve, 2));
    }, controller.signal);
  const runs = [task(1), task(2), task(3)];
  await new Promise((resolve) => setTimeout(resolve));
  controller.abort();
  const results = await Promise.allSettled(runs);
  expect(started).toEqual([1]);
  expect(results.map((r) => r.status)).toEqual(["fulfilled", "rejected", "rejected"]);
  await queue.run(async () => void started.push(4));
  expect(started).toEqual([1, 4]);
});
