import { isTauri } from "@tauri-apps/api/core";
import type { Backend } from "./types";

export * from "./types";

/** 在 Tauri 里连接主控核心；在普通浏览器里用带演示数据的内存实现。 */
export async function createBackend(): Promise<Backend> {
  if (isTauri()) return (await import("./tauri")).createTauriBackend();
  const [{ createMemoryBackend }, { demoData }] = await Promise.all([
    import("./memory"),
    import("./demo"),
  ]);
  return createMemoryBackend({ data: demoData() });
}
