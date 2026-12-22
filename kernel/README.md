# Bottreas 内核

以 Extended Stable 为基线、带少量补丁的完整 Chromium。设计见
[多账号环境设计](../docs/superpowers/specs/2026-12-14-multi-env-browser-design.md) 第 8 节。

> **状态（2026-12-21）**：三个平台均已在 160.0.8195.45（包序号 2）上编译并打成测试包，并全部完成真机实测：
> - **macOS arm64**（Apple 芯片 Mac）：完整实测（含 4 项有界面 e2e、23 项核心沙箱集成测试、补丁 0007/0008 与机器人图标）；
> - **Linux x64**（BottreasOS / Debian 13，Wayland）：真机实测通过（非 root 沙箱启动、中文语言包、`--remote-debugging-pipe`、补丁 0007/0008）；
> - **Windows x64**（Windows 10 `10.0.18363`）：真机实测通过（免安装 zip 解压后沙箱 Lockdown 启动、`--remote-debugging-io-pipes` 可继承匿名管道握手、中文语言包、补丁 0007/0008）。
> 正式签名、公证和真实钥匙串尚未验证。

支持 `macos-arm64`、`windows-x64` 和 `linux-x64`，三者用同一个源码标签和同一组补丁。Mac Intel 和 Linux arm64 还没有支持。

## 目录

| 路径 | 内容 |
|---|---|
| `VERSION` | Chromium 基线版本 |
| `args/` | GN 参数：共用的 `common.gn` 和各平台的文件 |
| `patches/` | 补丁，按序号应用；每个文件开头写明目的、影响文件和验证情况 |
| `branding/` | 图标，要求见 [branding/README.md](branding/README.md) |
| `scripts/kernel.py` | 检查新版本、应用补丁、改名、生成 GN 参数、清单签名与校验 |
| `scripts/build.sh` | 取源码、编译、打包编译树 |
| `scripts/sign-*.sh`、`package-linux.sh` | 签名并打成 zip；Linux 没有系统级签名，只打包 |
| `scripts/assemble.sh` | 在本机把图标套到编译好的核心上再签名打包，见下文“本地组装” |
| `docs/manifest.md` | 版本清单格式，供主控实现下载 |

界面文字里的 “Chromium” 有几千处，分布在几十种语言里，做成补丁每次升级都会冲突，所以由 `kernel.py rebrand-strings` 在编译前改写。
通用文字里指浏览器的 “Chrome” 也一并改成 Bottreas（约 1100 条消息）；提到 Chrome 应用商店、企业版、ChromeOS 等专有名词的消息整条不改，
指谷歌服务的 “Google” 不改，因为那些是数据确实发给谷歌的说明。

## 补丁的验证情况

0001–0008（含扩展改名和机器人图标）已在三个平台的 160.0.8195.45（包序号 2）上编译完成，macOS 包已真机实测；0008 新增的设置首页默认落点修复及 0009–0011 第二阶段内核指纹补丁均已通过 `verify-patches` 校验，等待下一轮 CI 编译实测。

| 补丁 | 编译 | 实测 |
|---|---|---|
| 0001 品牌名称与系统标识 | 是 | 产品名、包标识、机器人图标、三平台中文语言包与默认数据目录正确 |
| 0002 钥匙串和 Linux 密钥环条目名 | 是 | 未实测，测试时用了模拟钥匙串 |
| 0003 工具栏环境标识 | 是 | 能显示名称和颜色 |
| 0004 关闭大模型执行、质量日志等 | 是 | 未实测 |
| 0005 关闭自动填充服务器 | 是 | 未实测 |
| 0006 关闭定时查询时间 | 是 | 未实测 |
| 0007 管道调试不标记为自动化 | 是 | macOS / Linux（Wayland）/ Windows 10 三平台有界面实测全部通过：纯管道为 `false`；接管后为 `true`，断开恢复 `false` |
| 0008 不使用谷歌账号（隐藏“我与 Google”“Chrome 中的 AI”，默认不允许登录，修正设置根路由） | 部分 | 隐藏与默认禁登录已在 macOS / Linux / Windows 三平台实测生效；`route.ts` 默认落点修复未编译 |
| 0009 内核级指纹配置通道（`--bottreas-fingerprint` 与沙箱安全传递） | 否 | 已验证可应用到 160.0.8195.45，未编译 |
| 0010 内核级指纹：Navigator 硬件参数与 Screen 尺寸原生覆盖 | 否 | 已验证可应用到 160.0.8195.45，未编译 |
| 0011 内核级指纹：WebGL 显卡元数据与 Canvas/Audio 确定性噪声 | 否 | 已验证可应用到 160.0.8195.45，未编译 |

0007 要在有界面模式下检查 `navigator.webdriver`（`--headless` 本身会设为 `true`）：只带 `--remote-debugging-pipe` 时为 `false`；
加上 `--enable-automation` 时为 `true`；对页面会话调用 `Emulation.setAutomationOverride` 后为 `true`，断开会话后恢复 `false`。

UMA 统计上报、崩溃上传和实验配置拉取，在非谷歌品牌的构建里本来就是关闭的，不需要补丁。安全浏览和扩展商店没有改动。

## 本地检查

需要 Python 3.12 以上，不需要 Chromium 源码：

```bash
python3 -m pip install -r kernel/requirements.txt
```

```bash
python3 -m unittest discover -s kernel/tests -t kernel
```

```bash
python3 kernel/scripts/kernel.py verify-patches
```

最后一条会从 chromium.googlesource.com 下载补丁涉及的源文件，其他命令见 `kernel.py --help`。

`build.sh prepare` 会删除机器上的 Xcode 和各种工具，只能在 GitHub 托管机上运行；在本机、自托管机器和 Gitea runner 上，脚本会拒绝执行。

## 第一次编译前的准备

测试编译（不签名）只需要前两项。

1. **GitHub 仓库**。每段结束都会把整棵编译树作为 artifact 上传。私有仓库的 macOS 运行时间和 artifact 存储都要计费；
   公开仓库不计这些费用，但编译树和未签名产物任何登录用户都能下载。
2. **时间**。参考 bottreas-cef，macOS arm64 约 16 小时、4 段；完整 Chromium 会更久，没有实测。最多支持 16 段。
3. **`GOOGLE_API_KEY`**（仓库 Secret）。没有它，安全浏览等服务不可用。它会写进编译树和产物，不能当作秘密，请在谷歌控制台限制它能调用的服务和配额。
4. **签名**。新建名为 `kernel-signing` 的 Environment，设置审批人，放入：

   | Secret | 用途 |
   |---|---|
   | `MACOS_IDENTITY`、`MACOS_CERTIFICATE`、`MACOS_CERTIFICATE_PASSWORD` | Developer ID 证书 |
   | `NOTARY_KEY`、`NOTARY_KEY_ID`、`NOTARY_ISSUER` | 公证用的 App Store Connect API 密钥 |
   | `SIGNTOOL_ARGS` | Windows 选择证书的参数，一行一个 |

   Windows 公开代码签名证书的私钥在硬件或云端。确定服务商后，还要在 `kernel.yml` 的 Windows 签名步骤前加上它的登录和组件安装。
5. **图标**，见 [branding/README.md](branding/README.md)。
6. **H.264、AAC、HEVC 专利许可**，正式发布前确认。

启动：Actions → 内核 → Run workflow。建议先只编译 `macos-arm64`，不勾选正式签名。

某一段失败时用 “Re-run failed jobs”。需要改脚本再继续的，填写 `resume_run` 和 `resume_part` 接着编译树编译；
编译树只保留 7 天。这样接着编译时会更新到现在的补丁，只重新编译受影响的文件。**图标、GN 参数和 Chromium 版本不会更新**，
改了这些，或者让某个文件不再由补丁修改，要重新取源码。

编译完成、只有打包或签名失败时，修好后填写 `package_run`（那次运行的 ID）重新打包，不用再编译。未签名产物保留 30 天。
测试编译不检查图标是否齐全，所以不要拿它的产物做正式签名。

## 本地组装

内核分成两部分：

- **核心**：要在 GitHub 上编译 8–14 小时。只有升级 Chromium、改补丁或 GN 参数时才需要重新编译。
  产物是 GitHub 上的 `kernel-unsigned-<平台>`，只保留 30 天，要长期使用请另存一份。
- **外壳**：图标等不需要编译的部分，在本机几十秒就能套到核心上，再签名打包。

```bash
kernel/scripts/assemble.sh <kernel-unsigned-平台.zip 或 unsigned.tar.gz> <平台> <输出目录> <包序号>
```

签名用的环境变量与 `sign-macos.sh`、`sign-windows.sh` 相同，不设置时打测试包。macOS 包要在 macOS 上组装；
Linux 包可以在 macOS 上组装，但只有在 Linux 上才会试运行一次；Windows 包要正式签名时必须在 Windows 的 Git Bash 里组装。

| 外壳内容 | macOS | Windows | Linux |
|---|---|---|---|
| 程序图标（程序坞、任务栏） | 换 `app.icns`、`Assets.car` | **不换**，`chrome.exe` 里的图标随核心编译 | 窗口图标在 `.pak` 里，会换 |
| 界面里的图标（设置页、菜单） | 换 `.pak` 里的图片 | 同左 | 同左 |

`.pak` 里的图片按内容认：凡是和 Chromium 原图或仓库历史上任意一版 Bottreas 图标完全相同的，换成 `branding/theme/` 里的新图。
所以改了图标以后，用旧图标编译的核心也能组装。认不出必需的图片时会报错，不会打出半新半旧的包。

还没有做的：默认设置、浏览器策略（macOS 和 Windows 上读的是系统位置，不在程序包里）、预装扩展。

验证（2026-12-16）：用包序号 2 的 macOS 核心（Chromium 图标）在本机组装，33 秒；程序坞、Finder 和“关于”页面都显示机器人图标，
`navigator.webdriver` 为 `false`，渲染、GPU、网络进程都在沙箱里。Windows 和 Linux 的核心还没有实际组装过。

## 发布后不能再改的名称

以下标识现在写在补丁里，第一次正式发布前请确认：

- 包标识 `com.bottreas.browser.kernel`
- 钥匙串条目 `Bottreas Safe Storage`：改名后，已有环境的 Cookie 和密码都无法解密
- Windows 的产品目录 `Bottreas` 和 COM 类标识
- Linux 密钥环里的 `Bottreas Safe Storage`、`Bottreas Keys` 和应用名 `bottreas`：改名的后果与钥匙串相同
- Linux 的桌面文件名 `bottreas.desktop`，决定任务栏图标和窗口分组；主控可以用环境变量 `CHROME_DESKTOP` 指定别的

## 升级基线

`kernel-check.yml` 每天检查 macOS 和 Windows 的 Extended Stable，有新版本就创建或更新 issue。
谷歌没有给 Linux 发布 Extended Stable，Linux 跟随这个版本。

1. 验证补丁：`python3 kernel/scripts/kernel.py verify-patches --version <新版本>`
2. 不能应用的补丁，对照新版本源码重写。换大版本时，还要复查 “默认已关闭” 的上报是否仍然关闭，以及有没有新增的谷歌后台服务。
3. 修改 `VERSION`，更新补丁头部的验证情况，运行本地检查。
4. 启动编译，包序号从 1 开始。Chromium 版本不变、只是重新打包时，包序号加一。
