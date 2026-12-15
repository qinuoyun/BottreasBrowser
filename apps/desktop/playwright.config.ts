import { defineConfig, devices } from "@playwright/test";

/** WebKit 与 macOS 上 Tauri 用的引擎相同，Chromium 与 Windows 上的 WebView2 相同。 */
export default defineConfig({
  testDir: "tests",
  fullyParallel: true,
  reporter: "list",
  use: {
    baseURL: "http://127.0.0.1:1431",
    viewport: { width: 1180, height: 780 },
    trace: "retain-on-failure",
  },
  projects: [
    { name: "chromium", use: { ...devices["Desktop Chrome"], viewport: { width: 1180, height: 780 } } },
    {
      name: "webkit",
      use: {
        ...devices["Desktop Safari"],
        viewport: { width: 1180, height: 780 },
        // 不想下载对应版本时，可以指定本机已有的 WebKit。
        launchOptions: { executablePath: process.env.WEBKIT_PATH },
      },
    },
  ],
  webServer: {
    command: "npm run build && npm run preview",
    url: "http://127.0.0.1:1431",
    reuseExistingServer: false,
  },
});
