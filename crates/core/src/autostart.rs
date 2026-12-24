//! 跨平台开机自启（macOS LaunchAgents / Linux XDG autostart / Windows HKCU Run）。

use std::path::Path;

use crate::{Error, Result};

#[cfg(target_os = "macos")]
const LAUNCH_AGENT_LABEL: &str = "com.bottreas.browser";

#[cfg(target_os = "macos")]
fn plist_path() -> Result<std::path::PathBuf> {
    let home =
        std::env::var_os("HOME").ok_or_else(|| Error::Invalid("无法获取 HOME 目录".into()))?;
    Ok(std::path::PathBuf::from(home)
        .join("Library/LaunchAgents")
        .join(format!("{LAUNCH_AGENT_LABEL}.plist")))
}

#[cfg(target_os = "linux")]
fn desktop_path() -> Result<std::path::PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
        .ok_or_else(|| Error::Invalid("无法获取用户配置目录".into()))?;
    Ok(base.join("autostart/bottreas-browser.desktop"))
}

pub fn is_enabled() -> Result<bool> {
    #[cfg(target_os = "macos")]
    {
        Ok(plist_path()?.is_file())
    }
    #[cfg(target_os = "linux")]
    {
        Ok(desktop_path()?.is_file())
    }
    #[cfg(target_os = "windows")]
    {
        let out = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "BottreasBrowser",
            ])
            .output()?;
        Ok(out.status.success())
    }
}

pub fn set_enabled(enabled: bool, exe_path: &Path) -> Result<bool> {
    #[cfg(target_os = "macos")]
    {
        let path = plist_path()?;
        if !enabled {
            if path.exists() {
                std::fs::remove_file(&path)?;
            }
            return Ok(false);
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let exe = exe_path.to_string_lossy();
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LAUNCH_AGENT_LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exe}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
</dict>
</plist>
"#
        );
        std::fs::write(&path, plist)?;
        Ok(true)
    }

    #[cfg(target_os = "linux")]
    {
        let path = desktop_path()?;
        if !enabled {
            if path.exists() {
                std::fs::remove_file(&path)?;
            }
            return Ok(false);
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let exe = exe_path.to_string_lossy();
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=Bottreas Browser\nExec=\"{exe}\"\nX-GNOME-Autostart-enabled=true\n"
        );
        std::fs::write(&path, entry)?;
        Ok(true)
    }

    #[cfg(target_os = "windows")]
    {
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        if !enabled {
            let _ = std::process::Command::new("reg")
                .args(["delete", key, "/v", "BottreasBrowser", "/f"])
                .output()?;
            return Ok(false);
        }
        let val = format!("\"{}\"", exe_path.to_string_lossy());
        let out = std::process::Command::new("reg")
            .args(["add", key, "/v", "BottreasBrowser", "/t", "REG_SZ", "/d", &val, "/f"])
            .output()?;
        if !out.status.success() {
            return Err(Error::Invalid("写入 Windows 开机自启注册表失败".into()));
        }
        Ok(true)
    }
}
