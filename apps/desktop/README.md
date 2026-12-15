# Bottreas 浏览器桌面界面

React 19、TypeScript、Vite。以后由 Tauri 2 承载，命令和事件的约定见 [COMMANDS.md](COMMANDS.md)。

```bash
npm install
npm run dev       # http://127.0.0.1:1430
npm run check     # 类型检查、代码检查、单元测试、构建
npm run test:ui   # Playwright 界面测试，Chromium 和 WebKit
```

不在 Tauri 里运行时使用内存后端和演示数据，刷新后恢复原样。右上角的“演示数据”可以模拟代理失败、异常退出、内核缺失等情况。

界面测试需要 Playwright 的浏览器：`npx playwright install chromium webkit`。已经有其他版本的 WebKit 时，可以用环境变量 `WEBKIT_PATH` 指定。

| 目录 | 内容 |
|---|---|
| `src/platform` | 后端接口、Tauri 实现、内存实现 |
| `src/state` | 全局状态，批量启动的排队 |
| `src/lib` | 筛选与排序、代理导入、显示格式 |
| `src/ui` | 基础组件、侧栏、分页和样式 |
| `src/views` | 环境、代理、分组、回收站、设置 |
| `tests` | 界面测试 |
