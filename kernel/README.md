# Bottreas 内核

以 Extended Stable 为基线、带少量补丁的完整 Chromium。设计见
[多账号环境设计](../docs/superpowers/specs/2026-12-14-multi-env-browser-design.md) 第 8 节。

> **状态（2026-12-16）**：三个平台都能编译并打成测试包。macOS 测试包已在 Apple 芯片的 Mac 上启动过，网页、沙箱、Cookie 保留、中文界面和环境标识都正常。
> Linux 测试包只运行过 `--version`，没有打开过界面。Windows 测试包还没有运行过。正式签名、公证和真实钥匙串都没有验证过。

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
| `docs/manifest.md` | 版本清单格式，供主控实现下载 |

界面文字里的 “Chromium” 有几千处，分布在几十种语言里，做成补丁每次升级都会冲突，所以由 `kernel.py rebrand-strings` 在编译前改写。

## 补丁的验证情况

0001–0006 已在三个平台上编译，0007 已在 macOS arm64 和 Windows x64 上编译，“实测”一列是在 macOS 测试包上看到的。

| 补丁 | 编译 | 实测 |
|---|---|---|
| 0001 品牌名称与系统标识 | 是 | 产品名、包标识和默认数据目录正确；Linux 部分未实测 |
| 0002 钥匙串和 Linux 密钥环条目名 | 是 | 未实测，测试时用了模拟钥匙串 |
| 0003 工具栏环境标识 | 是 | 能显示名称和颜色 |
| 0004 关闭大模型执行、质量日志等 | 是 | 未实测 |
| 0005 关闭自动填充服务器 | 是 | 未实测 |
| 0006 关闭定时查询时间 | 是 | 未实测 |
| 0007 管道调试不标记为自动化 | 是 | 只用管道时 `navigator.webdriver` 为 `false`；加 `--enable-automation`，或调用 `Emulation.setAutomationOverride` 后为 `true`，断开后恢复 `false` |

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
