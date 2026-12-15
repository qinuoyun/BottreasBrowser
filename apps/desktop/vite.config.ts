import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  // Tauri 按固定地址加载开发页面，端口被占用时直接报错。
  server: { host: "127.0.0.1", port: 1430, strictPort: true },
  preview: { host: "127.0.0.1", port: 1431, strictPort: true },
  build: { target: "safari16" },
  test: { include: ["src/**/*.test.ts"] },
});
