# Bottreas 浏览器第二阶段：内核级指纹与跨平台支持设计

日期：2026-12-21  
基线内核：Chromium Extended Stable `160.0.8195.45`

## 1. 目标

1. **跨平台主控支持（Windows / Linux / macOS）**：补齐 `crates/core/src/process.rs` 与 `apps/desktop/src-tauri/src/kernel.rs` 的 Windows 和 Linux 适配，并提供可直接在 Windows / Linux 真机运行的自动化内核验收脚本。
2. **内核级指纹体系**：在 Chromium C++ 源码层按环境独立输出一致的设备与浏览器指纹，配合 Rust 端指纹引擎、模板库、一致性校验与代理地域自动对齐，同时提供 CDP 即时生效桥接（未重编内核前即可部分生效，重编内核后全量由 C++ 原生层输出）。

## 2. 指纹配置模型（`FingerprintConfig`）

每个环境保存一份可选的 `FingerprintConfig`（SQLite 迁移 v3：`environments.fingerprint TEXT` JSON 列；未配置时沿用本机真实特征）：

```json
{
  "enabled": true,
  "os": "windows11",
  "seed": 183920411,
  "user_agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/160.0.0.0 Safari/537.36",
  "platform": "Win32",
  "vendor": "Google Inc.",
  "languages": ["en-US", "en"],
  "timezone": "America/New_York",
  "follow_proxy_geo": true,
  "screen_width": 1920,
  "screen_height": 1080,
  "device_pixel_ratio": 1.0,
  "hardware_concurrency": 8,
  "device_memory": 8,
  "webgl_vendor": "Google Inc. (NVIDIA)",
  "webgl_renderer": "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060 Direct3D11 vs_5_0 ps_5_0, D3D11)",
  "canvas_noise": true,
  "audio_noise": true,
  "webrtc_mode": "proxy_only",
  "fonts": ["Arial", "Segoe UI", "Calibri", "Consolas", "Times New Roman"]
}
```

### 一致性校验规则
- `os` 与 `platform` 必须匹配：`windows11` / `windows10` → `Win32`；`macos_arm` / `macos_intel` → `MacIntel`；`linux_x64` → `Linux x86_64`。
- `user_agent` 必须包含对应 OS 标记（`Windows NT 10.0` / `Macintosh; Intel Mac OS X` / `X11; Linux x86_64`）。
- `webgl_renderer` 与 `os` 必须一致（例如 Windows 不能出现 `Apple M*`，macOS 不能出现 `Direct3D11`）。
- `device_pixel_ratio` 范围 `0.5..=4.0`（macOS Retina 常见 `2.0`，Windows 桌面常见 `1.0`/`1.25`/`1.5`）；`hardware_concurrency` 常见 `2..=32` 偶数；`device_memory` 必须为 Chromium 规范合法值 `{0.25, 0.5, 1, 2, 4, 8}`。
- 代理地域自动对齐（`follow_proxy_geo = true`）：启动前根据代理出口国家码（`US` / `GB` / `JP` / `DE` / `SG` / `HK` / `TW` / `KR` / `FR` / `CA` / `AU` / `CN` 等）自动解析默认时区与 `languages` 并写入实际生效配置。

### WebRTC 模式三选一
- `proxy_only`（默认）：绑定代理时传 `--webrtc-ip-handling-policy=disable_non_proxied_udp`。
- `disabled`：始终传 `--webrtc-ip-handling-policy=disable_non_proxied_udp` 并在指纹配置中标记禁用本机 ICE 候选。
- `default`：仅直连环境允许（绑定代理时为防泄露仍强制 `disable_non_proxied_udp`）。

## 3. 主控与内核传递方式

1. 环境启动前，若 `fingerprint.enabled == true`，主控将解析后的最终配置（已合并代理出口国家对应时区/语言）写入 `<env_dir>/bottreas_fingerprint.json`，启动参数附加：
   - `--bottreas-fingerprint=<env_dir>/bottreas_fingerprint.json`
   - `--lang=<languages[0]>`
   - `--window-size=<screen_width>,<screen_height>`
2. **CDP 立即生效桥接**：在内核 C++ 补丁尚未重编前，主控启动后通过 CDP 辅助下发 `Emulation.setTimezoneOverride` / `Emulation.setLocaleOverride` / `Emulation.setUserAgentOverride`（含完整 `userAgentMetadata` Client Hints），新编译内核上线后由 C++ 层原生统一接管。

## 4. Chromium `160.0.8195.45` 内核补丁规划

所有补丁基于上游 `160.0.8195.45` 真实源码编写，并通过 `python3 kernel/scripts/kernel.py verify-patches` 验证：

- **修复补丁 `0008-no-google-account.patch`**：隐藏 `people` / `ai` 后，同时修正设置页默认首页落点，避免打开 `chrome://settings/` 根路径时右侧空白。
- **补丁 `0009-fingerprint-config.patch`**：在 `base/` / `content/public/common/` 增加 `--bottreas-fingerprint=<json路径>` 命令行参数与单例只读配置加载器（支持跨渲染进程通过命令行继承，遵守沙箱规则：浏览器主进程读取 JSON 后将精简配置序列化到子进程开关或由渲染进程只读解析）。
- **补丁 `0010-fingerprint-navigator-screen.patch`**：在 Blink C++ 层接管 `NavigatorID::platform`、`NavigatorConcurrentHardware::hardwareConcurrency`、`NavigatorDeviceMemory::deviceMemory`、`Screen::width/height/availWidth/availHeight` 及 `User-Agent / Client Hints`。
- **补丁 `0011-fingerprint-webgl-canvas-audio.patch`**：在 Blink WebGL（`UNMASKED_VENDOR_WEBGL` / `UNMASKED_RENDERER_WEBGL`）、Canvas 2D `getImageData` / `toDataURL`（基于 `seed` 的稳定低比特像素微扰）、WebAudio `AudioBuffer::getChannelData` / `AnalyserNode`（基于 `seed` 的稳定极微浮点扰动）实现原生 C++ 确定性指纹输出。

## 5. 跨平台主控与真机验收工具

- `crates/core/src/process.rs` 拆分 `#[cfg(unix)]` 与 `#[cfg(windows)]` 实现：
  - Linux：自动设置 `BREAKPAD_DUMP_LOCATION` 与 `CHROME_DESKTOP=bottreas.desktop`（若未显式设置）。
  - Windows：使用匿名管道继承 + `--remote-debugging-pipe`（Windows 侧使用 `--remote-debugging-pipe` 对应的可继承句柄 `3/4` 或 `stdin/stdout` 句柄传递，配合 Job Object 实现进程树清理）和基于命令行校验的 `owner()`。
- 新增 `kernel/scripts/verify_kernel_package.py`：跨平台（Windows / Linux / macOS）零外部依赖一键验收脚本，可在真机上验证包哈希、`--version`、语言包、补丁 0007/0008、沙箱与无头/有头启动。
