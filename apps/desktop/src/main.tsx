import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { initTheme } from "./lib/theme";
import { createBackend } from "./platform";
import { AppContext } from "./state/context";
import { createAppStore } from "./state/store";
import "./ui/styles.css";

initTheme();
// macOS 的红绿灯叠在内容上，顶部要让出位置。
if ("__TAURI_INTERNALS__" in window && navigator.userAgent.includes("Mac")) {
  document.documentElement.dataset.titlebar = "overlay";
}

const root = document.getElementById("root");
if (!root) throw new Error("页面缺少 #root");

const backend = await createBackend();
createRoot(root).render(
  <StrictMode>
    <AppContext value={{ backend, store: createAppStore(backend) }}>
      <App />
    </AppContext>
  </StrictMode>,
);
