//! 启动和清理 Chromium 进程。支持 macOS、Linux 与 Windows。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;

use tokio::process::Child;

use crate::cdp::Cdp;
use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct Kernel {
    pub executable: PathBuf,
    /// 完整版本号，只用来显示。
    pub version: String,
    pub major: u32,
    /// 每次启动都附加的参数。正式应用留空，测试用它加 `--headless=new`。
    pub extra_args: Vec<String>,
}

impl Kernel {
    /// 运行 `--version` 取大版本号，同时确认它能执行。
    pub fn detect(executable: &Path, extra_args: Vec<String>) -> Result<Self> {
        let unusable = || Error::Browser(format!("浏览器内核不可用：{}", executable.display()));
        let output =
            StdCommand::new(executable).arg("--version").output().map_err(|_| unusable())?;
        // 形如 "Bottreas 160.0.8195.45" 或 "Google Chrome for Testing 159.0.8154.6"
        let combined = format!(
            "{} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let (version, major) = parse_version(&combined).ok_or_else(unusable)?;
        Ok(Self { executable: executable.into(), version, major, extra_args })
    }
}

pub(crate) fn parse_version(text: &str) -> Option<(String, u32)> {
    text.split_whitespace()
        .filter(|word| word.contains('.'))
        .find_map(|word| Some((word.to_string(), word.split('.').next()?.parse().ok()?)))
}

#[cfg(unix)]
mod platform {
    use std::ffi::OsString;
    use std::path::Path;
    use std::process::{Command as StdCommand, Stdio};

    use command_fds::{CommandFdExt, FdMapping};
    use nix::sys::signal::{Signal, killpg};
    use nix::unistd::Pid;
    use tokio::net::unix::pipe;
    use tokio::process::{Child, Command};

    use super::Kernel;
    use crate::cdp::Cdp;
    use crate::{Error, Result};

    /// 启动 Chromium，并把调试管道接到它的 3、4 号文件描述符。
    /// 子进程自成一个进程组，组号就是它的进程号。
    ///
    /// 崩溃记录写到环境目录里。macOS 和 Linux 上它不跟随 `--user-data-dir`，不设这个变量就会
    /// 写到所有环境共用的目录。Linux 下默认设置 `CHROME_DESKTOP=bottreas.desktop` 便于任务栏归组。
    pub fn spawn(kernel: &Kernel, dir: &Path, args: &[OsString]) -> Result<(Child, Cdp)> {
        let (child_reads, we_write) = std::io::pipe()?;
        let (we_read, child_writes) = std::io::pipe()?;
        let mut command = StdCommand::new(&kernel.executable);
        command
            .args(args)
            .env("BREAKPAD_DUMP_LOCATION", dir.join("Crashpad"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .fd_mappings(vec![
                FdMapping { parent_fd: child_reads.into(), child_fd: 3 },
                FdMapping { parent_fd: child_writes.into(), child_fd: 4 },
            ])
            .map_err(|e| Error::Browser(e.to_string()))?;
        #[cfg(target_os = "linux")]
        if std::env::var_os("CHROME_DESKTOP").is_none() {
            command.env("CHROME_DESKTOP", "bottreas.desktop");
        }
        let mut command = Command::from(command);
        command.process_group(0);
        let child = command.spawn().map_err(|e| Error::Browser(format!("浏览器启动失败：{e}")))?;
        let reader = pipe::Receiver::from_owned_fd(we_read.into())?;
        let writer = pipe::Sender::from_owned_fd(we_write.into())?;
        Ok((child, Cdp::new(reader, writer)))
    }

    /// 这台电脑的名称。
    pub fn device_name() -> Option<String> {
        let name = nix::unistd::gethostname().ok()?.into_string().ok()?;
        Some(name.trim_end_matches(".local").into())
    }

    pub fn kill_group(pid: u32) {
        let _ = killpg(Pid::from_raw(pid as i32), Signal::SIGKILL);
    }

    /// 正在使用这个数据目录的进程。
    /// Chromium 在目录里留一个指向 `主机名-进程号` 的链接；进程号可能已被别的程序复用，
    /// 所以还要确认那个进程的命令行里确实是这个目录。
    pub fn owner(data_dir: &Path) -> Option<u32> {
        let link = std::fs::read_link(data_dir.join("SingletonLock")).ok()?;
        let pid: u32 = link.to_str()?.rsplit('-').next()?.parse().ok()?;
        let ps = if Path::new("/bin/ps").exists() { "/bin/ps" } else { "ps" };
        let output = StdCommand::new(ps)
            .args(["-ww", "-o", "command=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        let command = String::from_utf8_lossy(&output.stdout).to_string();
        command.contains(&format!("--user-data-dir={}", data_dir.display())).then_some(pid)
    }
}

#[cfg(windows)]
mod platform {
    use std::ffi::OsString;
    use std::os::windows::io::{AsRawHandle, OwnedHandle};
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::{Command as StdCommand, Stdio};

    use tokio::process::{Child, Command};

    use super::Kernel;
    use crate::cdp::Cdp;
    use crate::{Error, Result};

    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;

    unsafe extern "system" {
        fn SetHandleInformation(
            h_object: *mut std::ffi::c_void,
            dw_mask: u32,
            dw_flags: u32,
        ) -> i32;
    }

    fn set_inheritable(handle: &OwnedHandle, inheritable: bool) -> Result<()> {
        let flags = if inheritable { HANDLE_FLAG_INHERIT } else { 0 };
        // SAFETY: `handle` 是当前进程持有的有效 Win32 内核句柄。
        let ok =
            unsafe { SetHandleInformation(handle.as_raw_handle(), HANDLE_FLAG_INHERIT, flags) };
        if ok == 0 {
            return Err(Error::Browser(format!(
                "设置调试管道继承属性失败：{}",
                std::io::Error::last_os_error()
            )));
        }
        Ok(())
    }

    /// Windows 通过可继承匿名管道配合 `--remote-debugging-io-pipes=<in_u32>,<out_u32>`
    /// 连接 Chromium 调试通道（对应 Chromium `devtools_agent_host_impl.cc` 的 `AdoptPipes`）。
    /// Windows 上 Crashpad 默认跟随 `--user-data-dir`，不需要设置 `BREAKPAD_DUMP_LOCATION`。
    pub fn spawn(kernel: &Kernel, _dir: &Path, args: &[OsString]) -> Result<(Child, Cdp)> {
        let (child_reads, we_write) = std::io::pipe()?;
        let (we_read, child_writes) = std::io::pipe()?;

        let child_reads: OwnedHandle = child_reads.into();
        let child_writes: OwnedHandle = child_writes.into();
        let we_read: OwnedHandle = we_read.into();
        let we_write: OwnedHandle = we_write.into();

        set_inheritable(&child_reads, true)?;
        set_inheritable(&child_writes, true)?;
        set_inheritable(&we_read, false)?;
        set_inheritable(&we_write, false)?;

        let in_handle = child_reads.as_raw_handle() as usize as u32;
        let out_handle = child_writes.as_raw_handle() as usize as u32;

        let mut command = Command::new(&kernel.executable);
        command
            .args(args)
            .arg(format!("--remote-debugging-io-pipes={in_handle},{out_handle}"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NEW_PROCESS_GROUP);
        let child = command.spawn().map_err(|e| Error::Browser(format!("浏览器启动失败：{e}")))?;

        // 子进程已继承这两端，父进程立刻关闭，避免管道断开时读端无法收到 EOF。
        drop(child_reads);
        drop(child_writes);

        let reader = tokio::fs::File::from_std(std::fs::File::from(we_read));
        let writer = tokio::fs::File::from_std(std::fs::File::from(we_write));
        Ok((child, Cdp::new(reader, writer)))
    }

    pub fn device_name() -> Option<String> {
        std::env::var("COMPUTERNAME").ok().filter(|name| !name.is_empty())
    }

    pub fn kill_group(pid: u32) {
        let _ = StdCommand::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    /// 检查 Windows 上是否有进程以该 `--user-data-dir` 正在运行。
    pub fn owner(data_dir: &Path) -> Option<u32> {
        if !data_dir.join("lockfile").exists() {
            return None;
        }
        let needle = format!("--user-data-dir={}", data_dir.display());
        let script = format!(
            "Get-CimInstance Win32_Process | Where-Object {{ $_.CommandLine -and $_.CommandLine.Contains('{}') }} | Select-Object -First 1 -ExpandProperty ProcessId",
            needle.replace('\'', "''")
        );
        let output = StdCommand::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .ok()?;
        String::from_utf8_lossy(&output.stdout).trim().parse::<u32>().ok()
    }
}

pub fn spawn(kernel: &Kernel, dir: &Path, args: &[OsString]) -> Result<(Child, Cdp)> {
    platform::spawn(kernel, dir, args)
}

pub fn device_name() -> Option<String> {
    platform::device_name()
}

pub fn kill_group(pid: u32) {
    platform::kill_group(pid);
}

pub fn owner(data_dir: &Path) -> Option<u32> {
    platform::owner(data_dir)
}

#[cfg(test)]
mod tests {
    use super::parse_version;

    #[test]
    fn parses_bottreas_and_chromium_versions() {
        assert_eq!(parse_version("Bottreas 160.0.8195.45\n"), Some(("160.0.8195.45".into(), 160)));
        assert_eq!(
            parse_version("Google Chrome for Testing 159.0.8154.6"),
            Some(("159.0.8154.6".into(), 159))
        );
        assert_eq!(parse_version("no version here"), None);
    }
}
