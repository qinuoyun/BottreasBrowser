# Bottreas 浏览器

多账号浏览器环境：每个环境有独立的登录数据和代理。设计见 `docs/superpowers/specs/`。

| 目录 | 内容 |
|---|---|
| `crates/core` | 主控核心：环境、代理、Chromium 进程、CDP |
| `crates/api` | 本机 HTTP API |
| `apps/desktop` | 桌面界面；`src-tauri` 是应用外壳，运行方法见[它的说明](apps/desktop/src-tauri/README.md) |
| `kernel` | Chromium 内核的补丁、编译脚本和 CI |
| `e2e` | 用 Playwright 通过 API 操作环境的测试 |

## 测试

需要 Rust 1.95、Node.js 22 以上，以及一个 Chromium：

```bash
cd e2e && npm install && npx playwright-core install chromium
export BOTTREAS_KERNEL="$(node -p 'require("playwright-core").chromium.executablePath()')"
cd ..
cargo test --workspace
cargo build -p bottreas-api --example serve && npm --prefix e2e test
```

e2e 默认不显示窗口，并用启动参数模拟内核的 `webdriver` 补丁。有自编内核时，把 `BOTTREAS_KERNEL` 指向它，
再加 `BOTTREAS_HEADED=1`，就会显示窗口并测真实的补丁。
