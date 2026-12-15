use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore, crypto::aws_lc_rs};

use crate::ProxyError;
use crate::model::Scheme;

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_HEAD: usize = 16 * 1024;

pub trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

#[derive(Clone)]
pub struct Upstream {
    pub scheme: Scheme,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub tls: Arc<ClientConfig>,
}

/// 默认的 TLS 配置：只信任公共根证书。
pub fn default_tls() -> Arc<ClientConfig> {
    let roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    tls_with_roots(roots)
}

pub fn tls_with_roots(roots: RootCertStore) -> Arc<ClientConfig> {
    let config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .expect("aws-lc-rs 支持默认的 TLS 版本")
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(config)
}

impl Upstream {
    fn credentials(&self) -> Option<(&str, &str)> {
        let user = self.username.as_deref().filter(|u| !u.is_empty())?;
        Some((user, self.password.as_deref().unwrap_or("")))
    }

    /// 经代理连到目标。目标是域名时原样交给代理，本机不解析。
    pub async fn connect(&self, host: &str, port: u16) -> Result<Box<dyn Stream>, ProxyError> {
        timeout(CONNECT_TIMEOUT, self.connect_inner(host, port))
            .await
            .map_err(|_| ProxyError::Timeout)?
    }

    async fn connect_inner(&self, host: &str, port: u16) -> Result<Box<dyn Stream>, ProxyError> {
        let tcp = TcpStream::connect((self.host.as_str(), self.port)).await.map_err(io)?;
        tcp.set_nodelay(true).ok();
        match self.scheme {
            Scheme::Http => self.http_connect(Box::new(tcp), host, port).await,
            Scheme::Socks5 => self.socks5_connect(Box::new(tcp), host, port).await,
            Scheme::Https => {
                let name = ServerName::try_from(self.host.clone())
                    .map_err(|e| ProxyError::Connect(e.to_string()))?;
                let tls =
                    TlsConnector::from(self.tls.clone()).connect(name, tcp).await.map_err(io)?;
                self.http_connect(Box::new(tls), host, port).await
            }
        }
    }

    async fn http_connect(
        &self,
        mut stream: Box<dyn Stream>,
        host: &str,
        port: u16,
    ) -> Result<Box<dyn Stream>, ProxyError> {
        let target =
            if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
        let mut request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
        if let Some((user, password)) = self.credentials() {
            let token = STANDARD.encode(format!("{user}:{password}"));
            request.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
        }
        request.push_str("\r\n");
        stream.write_all(request.as_bytes()).await.map_err(io)?;
        stream.flush().await.map_err(io)?;

        // 逐字节读到空行为止，避免吞掉隧道里的第一段数据。
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            if head.len() >= MAX_HEAD {
                return Err(ProxyError::Connect("代理的响应过长".into()));
            }
            head.push(stream.read_u8().await.map_err(io)?);
        }
        let line = String::from_utf8_lossy(&head).lines().next().unwrap_or("").to_string();
        match line.split(' ').nth(1) {
            Some("200") => Ok(stream),
            Some("407") => Err(ProxyError::Auth),
            Some(status) => Err(ProxyError::Refused(format!("HTTP {status}"))),
            None => Err(ProxyError::Connect("对方不是 HTTP 代理".into())),
        }
    }

    async fn socks5_connect(
        &self,
        mut stream: Box<dyn Stream>,
        host: &str,
        port: u16,
    ) -> Result<Box<dyn Stream>, ProxyError> {
        let credentials = self.credentials();
        let hello: &[u8] = if credentials.is_some() { &[5, 2, 0, 2] } else { &[5, 1, 0] };
        stream.write_all(hello).await.map_err(io)?;
        let mut reply = [0u8; 2];
        stream.read_exact(&mut reply).await.map_err(io)?;
        match (reply, credentials) {
            ([5, 0], _) => {}
            ([5, 2], Some((user, password))) => {
                let mut auth = vec![1, user.len() as u8];
                auth.extend(user.as_bytes());
                auth.push(password.len() as u8);
                auth.extend(password.as_bytes());
                stream.write_all(&auth).await.map_err(io)?;
                stream.read_exact(&mut reply).await.map_err(io)?;
                if reply[1] != 0 {
                    return Err(ProxyError::Auth);
                }
            }
            ([5, _], _) => return Err(ProxyError::Auth),
            _ => return Err(ProxyError::Connect("对方不是 SOCKS5 代理".into())),
        }

        let mut request = vec![5, 1, 0];
        match host.parse::<IpAddr>() {
            Ok(IpAddr::V4(ip)) => {
                request.push(1);
                request.extend(ip.octets());
            }
            Ok(IpAddr::V6(ip)) => {
                request.push(4);
                request.extend(ip.octets());
            }
            Err(_) => {
                let len =
                    u8::try_from(host.len()).map_err(|_| ProxyError::Refused("域名过长".into()))?;
                request.extend([3, len]);
                request.extend(host.as_bytes());
            }
        }
        request.extend(port.to_be_bytes());
        stream.write_all(&request).await.map_err(io)?;

        let mut head = [0u8; 4];
        stream.read_exact(&mut head).await.map_err(io)?;
        if head[1] != 0 {
            return Err(ProxyError::Refused(format!("SOCKS5 错误 {}", head[1])));
        }
        let address_len = match head[3] {
            1 => 4,
            4 => 16,
            3 => stream.read_u8().await.map_err(io)? as usize,
            _ => return Err(ProxyError::Connect("代理的响应格式不正确".into())),
        };
        let mut rest = vec![0u8; address_len + 2];
        stream.read_exact(&mut rest).await.map_err(io)?;
        Ok(stream)
    }
}

fn io(error: std::io::Error) -> ProxyError {
    ProxyError::Connect(error.to_string())
}
