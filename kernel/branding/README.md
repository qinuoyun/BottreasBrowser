# 图标

`theme/` 里是 Bottreas 机器人图标，编译时会覆盖源码 `chrome/app/theme/` 下相同路径的文件。
只能替换已有的文件，多出来的文件会报错。

正式发布必须有：

| 文件 | 平台 | 内容 |
|---|---|---|
| `chromium/mac/app.icns` | macOS | 应用图标 |
| `chromium/mac/Assets.car` | macOS | 由 Xcode 的 actool 编译出的图标资源，里面也有应用图标，要与 `app.icns` 一起换 |
| `chromium/win/chromium.ico` | Windows | 应用图标，文件名不能改 |
| `chromium/win/tiles/Logo.png`、`SmallLogo.png` | Windows | 开始菜单磁贴 |
| `chromium/linux/product_logo_{24,48,64,128,256}.png` | Linux | 窗口图标，边长等于文件名里的数字 |
| `chromium/product_logo.svg` | 全部 | 矢量标志 |
| `chromium/product_logo_{16,24,48,64,128,256}.png` | 全部 | 边长等于文件名里的数字 |
| `default_100_percent/chromium/product_logo_{16,32}.png` | 全部 | 界面里的小图标 |
| `default_100_percent/chromium/product_logo_name_22.png`、`product_logo_name_22_white.png` | 全部 | 带产品名的横排标志，分别用于浅色和深色背景 |
| `default_200_percent/chromium/` 下同名的四个文件 | 全部 | 像素尺寸是上面两行的两倍 |

PNG 的尺寸和透明边距以源码里原来的文件为准。

缺少上表中的文件时，测试编译会给出警告并沿用 Chromium 图标；勾选正式签名的编译会直接失败。

## 重新生成

这些文件都由 `source/icon.png`（1211×1211，带透明圆角）生成，生成结果提交到仓库，编译时不再生成：

```bash
python3 kernel/scripts/make_icons.py --font <Roboto-Regular.ttf>
```

只能在 macOS 上运行，需要 Pillow 和 Xcode 26 以上。脚本会先从 googlesource 下载 Chromium 原来的图标，量出每个 PNG 的尺寸和透明边距再照着放。

- macOS：`Assets.car` 照上游的结构由 actool 编译。里面的 `AppIcon.icon` 用于 macOS 26，圆角用相邻背景色填满，由系统按自己的形状裁切；
  `AppIcon.appiconset` 和 `app.icns` 用于更早的系统，按 macOS 图标网格把图案缩到 1024 中的 824。
- Windows：`chromium.ico` 含 16、32、48、256 四种尺寸，256 用 PNG，其余用 32 位 BMP，与原来的一样。
- 横排标志由机器人图标和用 `--font` 渲染的 “Bottreas” 组成，字体本身不随内核分发。
- `product_logo.svg` 里嵌的是 256 像素的 PNG，不是矢量图。

没有换的图标：Windows 的 `chromium_doc.ico`、`chromium_pdf.ico`、`incognito.ico` 等（文件关联、无痕窗口用，内核不注册文件关联），
`product_logo_22_mono.png` 和 Linux 的 `product_logo_32.xpm`，以及 Chrome 应用商店图标。

接着编译不会更新编译树里的图标。只改图标时不用重新编译，用 `scripts/assemble.sh` 在本机组装，见 [../README.md](../README.md) 的“本地组装”；Windows 的 `chrome.exe` 图标例外，要随核心重新编译。Windows 上已经为用户资料创建过的桌面快捷方式不会自动换成新图标。

检查：`python3 kernel/scripts/kernel.py apply-branding <src 目录> --platform macos-arm64 --require`
