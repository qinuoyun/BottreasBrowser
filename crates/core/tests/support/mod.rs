//! 本地模拟的上游代理，和操作真实浏览器的工具。
//! 代理要求账号 `user`、密码 `pass`，所有目标都转到同一个网页服务。
#![allow(dead_code)]

use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bottreas_core::cdp::Cdp;
use bottreas_core::manager::{Manager, RunState};
use bottreas_core::model::Scheme;
use bottreas_core::process::{kill_group, owner};
use bottreas_core::upstream::{Stream, Upstream, default_tls, tls_with_roots};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::pki_types::PrivateKeyDer;
use tokio_rustls::rustls::{RootCertStore, ServerConfig, crypto::aws_lc_rs};

/// 回答任何 HTTP 请求的网页服务，返回出口检测用的 JSON。不允许别的网页读取。
pub async fn web() -> SocketAddr {
    serve_web("").await
}

/// 同上，但和默认检测服务一样允许别的网页读取。
pub async fn open_web() -> SocketAddr {
    serve_web("\r\nAccess-Control-Allow-Origin: *").await
}

async fn serve_web(extra_headers: &'static str) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buffer = [0u8; 4096];
                let _ = stream.read(&mut buffer).await;
                let body = r#"{"ip":"203.0.113.9","country":"HK"}"#;
                let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close";
                let response = format!(
                    "{head}{extra_headers}\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    addr
}

pub struct FakeProxy {
    pub upstream: Upstream,
    /// 代理收到的目标地址，按收到的原样记录。
    pub seen: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

impl FakeProxy {
    /// 关闭监听并断开所有连接。
    pub async fn kill(self) {
        self.task.abort();
        let _ = self.task.await;
    }

    pub fn with_password(&self, password: &str) -> Upstream {
        Upstream { password: Some(password.into()), ..self.upstream.clone() }
    }
}

pub async fn proxy(scheme: Scheme, web: SocketAddr) -> FakeProxy {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(vec![]));
    let (tls, acceptor) = match scheme {
        Scheme::Https => {
            let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
            let mut roots = RootCertStore::empty();
            roots.add(cert.cert.der().clone()).unwrap();
            let key = PrivateKeyDer::Pkcs8(cert.key_pair.serialize_der().into());
            let config =
                ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
                    .with_safe_default_protocol_versions()
                    .unwrap()
                    .with_no_client_auth()
                    .with_single_cert(vec![cert.cert.der().clone()], key)
                    .unwrap();
            (tls_with_roots(roots), Some(TlsAcceptor::from(Arc::new(config))))
        }
        _ => (default_tls(), None),
    };
    let log = seen.clone();
    let task = tokio::spawn(async move {
        let mut connections = JoinSet::new();
        while let Ok((tcp, _)) = listener.accept().await {
            let (log, acceptor) = (log.clone(), acceptor.clone());
            connections.spawn(async move {
                let stream: Box<dyn Stream> = match acceptor {
                    Some(acceptor) => Box::new(acceptor.accept(tcp).await?),
                    None => Box::new(tcp),
                };
                match scheme {
                    Scheme::Socks5 => socks5(stream, web, log).await,
                    _ => http(stream, web, log).await,
                }
            });
        }
    });
    let upstream = Upstream {
        scheme,
        host: "localhost".into(),
        port,
        username: Some("user".into()),
        password: Some("pass".into()),
        tls,
    };
    FakeProxy { upstream, seen, task }
}

async fn http(
    mut stream: Box<dyn Stream>,
    web: SocketAddr,
    log: Arc<Mutex<Vec<String>>>,
) -> std::io::Result<()> {
    let mut head = vec![];
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await?);
    }
    let head = String::from_utf8_lossy(&head).to_string();
    // "user:pass" 的 base64
    if !head.contains("Proxy-Authorization: Basic dXNlcjpwYXNz\r\n") {
        return stream.write_all(b"HTTP/1.1 407 Auth\r\nContent-Length: 0\r\n\r\n").await;
    }
    log.lock().unwrap().push(head.split(' ').nth(1).unwrap().to_string());
    stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await?;
    let mut remote = TcpStream::connect(web).await?;
    copy_bidirectional(&mut stream, &mut remote).await.map(|_| ())
}

async fn socks5(
    mut stream: Box<dyn Stream>,
    web: SocketAddr,
    log: Arc<Mutex<Vec<String>>>,
) -> std::io::Result<()> {
    let mut hello = [0u8; 4];
    stream.read_exact(&mut hello).await?;
    stream.write_all(&[5, 2]).await?;
    let mut auth = [0u8; 11];
    stream.read_exact(&mut auth).await?;
    if &auth != b"\x01\x04user\x04pass" {
        return stream.write_all(&[1, 1]).await;
    }
    stream.write_all(&[1, 0]).await?;
    let mut head = [0u8; 4];
    stream.read_exact(&mut head).await?;
    let host = match head[3] {
        3 => {
            let mut name = vec![0u8; stream.read_u8().await? as usize];
            stream.read_exact(&mut name).await?;
            String::from_utf8_lossy(&name).to_string()
        }
        _ => {
            let mut ip = [0u8; 4];
            stream.read_exact(&mut ip).await?;
            std::net::Ipv4Addr::from(ip).to_string()
        }
    };
    let port = stream.read_u16().await?;
    log.lock().unwrap().push(format!("{host}:{port}"));
    stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
    let mut remote = TcpStream::connect(web).await?;
    copy_bidirectional(&mut stream, &mut remote).await.map(|_| ())
}

pub async fn pages(cdp: &Cdp) -> Vec<Value> {
    let result = cdp.call("Target.getTargets", json!({})).await.unwrap();
    let targets = result["targetInfos"].as_array().unwrap().iter();
    targets.filter(|t| t["type"] == "page").cloned().collect()
}

/// 等这个网址的标签页出现，返回它的编号。
pub async fn wait_page(cdp: &Cdp, url: &str) -> String {
    for _ in 0..50 {
        if let Some(page) = pages(cdp).await.iter().find(|page| page["url"] == url) {
            return page["targetId"].as_str().unwrap().into();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("没有等到 {url}：{:?}", pages(cdp).await);
}

/// 强制结束浏览器，等主控发现。
pub async fn crash(manager: &Manager, data_dir: &Path, id: &str) {
    let dir = data_dir.join("envs").join(id);
    // 浏览器启动十秒左右才把配置写到磁盘，标签页记录比它早。
    let preferences = dir.join("Default").join("Preferences");
    wait_until(|| {
        std::fs::read_to_string(&preferences).is_ok_and(|text| text.contains(r#""Crashed""#))
    })
    .await;
    kill(manager, data_dir, id).await;
}

/// 立刻强制结束浏览器，等主控发现。
pub async fn kill(manager: &Manager, data_dir: &Path, id: &str) {
    kill_group(owner(&data_dir.join("envs").join(id)).unwrap());
    wait_until(|| manager.environment(id).unwrap().state == RunState::Crashed).await;
}

pub async fn wait_until(ready: impl Fn() -> bool) {
    for _ in 0..300 {
        if ready() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("等了 30 秒仍不满足条件");
}

pub async fn wait_until_async(ready: impl AsyncFn() -> bool) {
    for _ in 0..50 {
        if ready().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("等了 5 秒仍不满足条件");
}
