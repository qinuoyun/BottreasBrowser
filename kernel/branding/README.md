# 图标

把 Bottreas 图标放进 `theme/`，编译时会覆盖源码 `chrome/app/theme/` 下相同路径的文件。
只能替换已有的文件，多出来的文件会报错。

正式发布必须有：

| 文件 | 平台 | 内容 |
|---|---|---|
| `chromium/mac/app.icns` | macOS | 应用图标 |
| `chromium/mac/Assets.car` | macOS | 由 Xcode 的 actool 编译出的图标资源，里面也有应用图标，要与 `app.icns` 一起换 |
| `chromium/win/chromium.ico` | Windows | 应用图标，文件名不能改 |
| `chromium/win/tiles/Logo.png`、`SmallLogo.png` | Windows | 开始菜单磁贴 |
| `chromium/linux/product_logo_{64,128,256}.png` | Linux | 窗口图标，边长等于文件名里的数字 |
| `chromium/product_logo.svg` | 全部 | 矢量标志 |
| `chromium/product_logo_{16,24,48,64,128,256}.png` | 全部 | 边长等于文件名里的数字 |
| `default_100_percent/chromium/product_logo_{16,32}.png` | 全部 | 界面里的小图标 |
| `default_100_percent/chromium/product_logo_name_22.png`、`product_logo_name_22_white.png` | 全部 | 带产品名的横排标志，分别用于浅色和深色背景 |
| `default_200_percent/chromium/` 下同名的四个文件 | 全部 | 像素尺寸是上面两行的两倍 |

PNG 的尺寸和透明边距以源码里原来的文件为准。

现在还没有图标。测试编译会给出警告并沿用 Chromium 图标；勾选正式签名的编译会直接失败。

检查：`python3 kernel/scripts/kernel.py apply-branding <src 目录> --platform macos-arm64 --require`
