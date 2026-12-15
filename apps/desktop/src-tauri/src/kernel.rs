//! 查找可用的内核。下载和安装要等内核发布后再做，正式版目前总是“缺失”。

use bottreas_core::process::Kernel;

#[cfg(not(debug_assertions))]
pub fn find() -> Option<Kernel> {
    None
}

/// 开发版用环境变量 `BOTTREAS_KERNEL` 指定的浏览器，没有就用 Playwright 下载的最新一个。
#[cfg(debug_assertions)]
pub fn find() -> Option<Kernel> {
    let path = std::env::var_os("BOTTREAS_KERNEL").map(Into::into).or_else(playwright)?;
    // 不碰系统钥匙串里其他 Chromium 的条目。开发版的登录数据因此没有真正加密。
    Kernel::detect(&path, vec!["--use-mock-keychain".into()])
        .inspect_err(|error| log::warn!("{error}"))
        .ok()
}

#[cfg(debug_assertions)]
fn playwright() -> Option<std::path::PathBuf> {
    let home = std::path::PathBuf::from(std::env::var_os("HOME")?);
    let version = |name: &str| name.strip_prefix("chromium-")?.parse::<u32>().ok();
    let app =
        "chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing";
    std::fs::read_dir(home.join("Library/Caches/ms-playwright"))
        .ok()?
        .flatten()
        .filter_map(|entry| Some((version(entry.file_name().to_str()?)?, entry.path().join(app))))
        .filter(|(_, path)| path.exists())
        .max()
        .map(|(_, path)| path)
}
