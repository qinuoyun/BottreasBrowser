import { createContext, use } from "react";
import { useStore } from "zustand";
import type { Backend } from "../platform/types";
import type { AppState, AppStore } from "./store";

export const AppContext = createContext<{ backend: Backend; store: AppStore } | null>(null);

function useApp() {
  const app = use(AppContext);
  if (!app) throw new Error("缺少 AppContext");
  return app;
}

export const useBackend = (): Backend => useApp().backend;

export const useAppState = <T>(select: (state: AppState) => T): T => useStore(useApp().store, select);

/** 操作函数不会变，单独取出来，不引起重新渲染。 */
export const useActions = (): AppState => useApp().store.getState();
