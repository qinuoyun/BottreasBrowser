//! 查找可用的内核：优先使用已签名安装的冷切换内核，开发模式回退到 BOTTREAS_KERNEL / Playwright。

use std::path::Path;

use bottreas_core::kernel_updater;
use bottreas_core::process::Kernel;

pub fn find(data_dir: &Path) -> Option<Kernel> {
    let extra = if cfg!(all(debug_assertions, target_os = "macos")) {
        // 不碰系统钥匙串里其他 Chromium 的条目。开发版的登录数据因此没有真正加密。
        vec!["--use-mock-keychain".into()]
    } else {
        vec![]
    };

    if let Some(exe) = kernel_updater::active_executable(&data_dir.join("kernels"))
        && let Ok(kernel) = Kernel::detect(&exe, extra.clone())
    {
        return Some(kernel);
    }

    #[cfg(debug_assertions)]
    {
        let path = std::env::var_os("BOTTREAS_KERNEL").map(Into::into).or_else(playwright)?;
        Kernel::detect(&path, extra).inspect_err(|error| log::warn!("{error}")).ok()
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = extra;
        None
    }
}

#[cfg(debug_assertions)]
fn playwright() -> Option<std::path::PathBuf> {
    let cache = playwright_cache_dir()?;
    let version = |name: &str| name.strip_prefix("chromium-")?.parse::<u32>().ok();
    let candidates: &[&str] = if cfg!(target_os = "macos") {
        &[
            "chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
            "chrome-mac/Chromium.app/Contents/MacOS/Chromium",
        ]
    } else if cfg!(target_os = "windows") {
        &["chrome-win64/chrome.exe", "chrome-win/chrome.exe"]
    } else {
        &["chrome-linux64/chrome", "chrome-linux/chrome"]
    };
    std::fs::read_dir(cache)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let ver = version(entry.file_name().to_str()?)?;
            let found = candidates.iter().map(|rel| entry.path().join(rel)).find(|p| p.exists())?;
            Some((ver, found))
        })
        .max()
        .map(|(_, path)| path)
}

#[cfg(debug_assertions)]
fn playwright_cache_dir() -> Option<std::path::PathBuf> {
    if cfg!(target_os = "macos") {
        Some(
            std::path::PathBuf::from(std::env::var_os("HOME")?)
                .join("Library/Caches/ms-playwright"),
        )
    } else if cfg!(target_os = "windows") {
        Some(std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("ms-playwright"))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| Some(std::path::PathBuf::from(std::env::var_os("HOME")?).join(".cache")))
            .map(|dir| dir.join("ms-playwright"))
    }
}
