//! 开发和端到端测试用：启动 API，第一行输出端口和令牌。
//! 密码只存在内存里，浏览器默认以无界面方式运行，不要用来管理真实账号。
//!
//! 用法：cargo run -p bottreas-api --example serve -- <数据目录>
//! 环境变量：
//! - BOTTREAS_KERNEL：浏览器内核，必需
//! - BOTTREAS_CHECK_URL：检测服务地址
//! - BOTTREAS_HEADED=1：显示窗口，并且不模拟内核补丁。只适合自有内核

use std::path::Path;
use std::sync::Arc;

use bottreas_core::manager::{Config, Manager};
use bottreas_core::process::Kernel;
use bottreas_core::secrets::MemoryStore;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let data_dir = std::env::args().nth(1).ok_or("缺少数据目录")?;
    let path = std::env::var("BOTTREAS_KERNEL").map_err(|_| "请设置 BOTTREAS_KERNEL")?;
    let mut extra = vec!["--use-mock-keychain".into()];
    if std::env::var("BOTTREAS_HEADED").as_deref() != Ok("1") {
        extra.push("--headless=new".into());
        // 无界面模式和未打补丁的内核总让 navigator.webdriver 为 true，测不出主控设置的值。
        extra.push("--disable-blink-features=AutomationControlled".into());
    }
    let kernel = Kernel::detect(Path::new(&path), extra)?;
    let secrets = Arc::new(MemoryStore::default());
    let config =
        Config { data_dir: data_dir.into(), kernel: Some(kernel), secrets: secrets.clone() };
    let manager = Manager::open(config)?;
    if let Ok(url) = std::env::var("BOTTREAS_CHECK_URL") {
        manager.set_check_url(Some(&url))?;
    }
    let server = bottreas_api::serve(manager.clone(), secrets, 0).await?;
    println!("{}", serde_json::json!({"port": server.port(), "token": server.token()}));
    tokio::signal::ctrl_c().await?;
    manager.stop_all().await;
    Ok(())
}
