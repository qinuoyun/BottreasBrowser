//! 启动和清理 Chromium 进程。只有这个文件和平台有关，目前只支持 macOS（和其他 Unix）。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};

use command_fds::{CommandFdExt, FdMapping};
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use tokio::net::unix::pipe;
use tokio::process::{Child, Command};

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
        // 形如 "Google Chrome for Testing 159.0.8154.6"
        let (version, major) = String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .filter(|word| word.contains('.'))
            .find_map(|word| Some((word.to_string(), word.split('.').next()?.parse().ok()?)))
            .ok_or_else(unusable)?;
        Ok(Self { executable: executable.into(), version, major, extra_args })
    }
}

/// 启动 Chromium，并把调试管道接到它的 3、4 号文件描述符。
/// 子进程自成一个进程组，组号就是它的进程号。
///
/// 崩溃记录写到环境目录里。macOS 和 Linux 上它不跟随 `--user-data-dir`，不设这个变量就会
/// 写到所有环境共用的目录；Windows 上本来就跟随，也不读这个变量。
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
    let output = StdCommand::new("/bin/ps")
        .args(["-ww", "-o", "command=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let command = String::from_utf8_lossy(&output.stdout).to_string();
    command.contains(&format!("--user-data-dir={}", data_dir.display())).then_some(pid)
}
