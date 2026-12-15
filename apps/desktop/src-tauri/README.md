# 桌面外壳

用 Tauri 2 承载 `apps/desktop` 的界面，并接到 `crates/core` 和 `crates/api`。

| 文件 | 内容 |
|---|---|
| `src/commands.rs` | 界面调用的命令，约定见 [COMMANDS.md](../COMMANDS.md) |
| `src/api.rs` | 本机 API 的开关和保存 |
| `src/shell.rs` | 窗口、菜单、托盘、退出 |
| `src/kernel.rs` | 查找内核 |
| `tests/commands.rs` | 经过 Tauri IPC 检查每个命令 |

## 运行开发版

在 `apps/desktop` 里：

```bash
npm install
npm run app
```

- 内核用环境变量 `BOTTREAS_KERNEL` 指定的 Chromium；没有指定时，用 Playwright 下载的最新一个（`npx playwright install chromium`）。
- 数据在 `~/Library/Application Support/com.bottreas.browser.dev/`，可以用 `BOTTREAS_DATA_DIR` 换成别的目录。代理密码和 API 令牌在系统钥匙串的 `com.bottreas.browser.dev` 下。
- 开发版的 Chromium 带 `--use-mock-keychain`，Cookie 没有真正加密，**不要登录真实账号**。

## 现状

- 正式版（`npm run app:build`）还没有内核可用，设置页显示“还没有安装”。下载、验签、升级前备份要等内核发布后再做。
- 从菜单或托盘退出会先确认。从程序坞退出、注销或关机时不询问，最多等 15 秒让环境保存数据。
- 只支持 macOS。Windows 要先实现 `crates/core/src/process.rs` 的对应部分。
