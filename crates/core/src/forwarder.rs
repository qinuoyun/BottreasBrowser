use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};

use crate::upstream::Upstream;
use crate::{ProxyError, Result};

type LastError = Arc<Mutex<Option<ProxyError>>>;

/// 一个环境专用的本机 SOCKS5 端口，所有连接都交给上游代理。
/// 这里没有直连分支：上游连不上，连接就失败。
/// 丢弃它会关闭端口和所有连接。
pub struct Forwarder {
    port: u16,
    last_error: LastError,
    task: JoinHandle<()>,
}

impl Forwarder {
    pub async fn start(upstream: Upstream) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let last_error = LastError::default();
        let task = tokio::spawn(accept(listener, Arc::new(upstream), last_error.clone()));
        Ok(Self { port, last_error, task })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// 代理自身的故障；某个网站连不上不算。恢复后自动清除。
    pub fn last_error(&self) -> Option<ProxyError> {
        self.last_error.lock().unwrap().clone()
    }
}

impl Drop for Forwarder {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn accept(listener: TcpListener, upstream: Arc<Upstream>, last_error: LastError) {
    // JoinSet 随这个任务一起丢弃，已建立的连接也会断开。
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((client, _)) => {
                    connections.spawn(serve(client, upstream.clone(), last_error.clone()));
                }
                // 例如文件描述符用完：稍等再试，不空转。
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
            },
            Some(_) = connections.join_next() => {}
        }
    }
}

async fn serve(
    mut client: TcpStream,
    upstream: Arc<Upstream>,
    last_error: LastError,
) -> std::io::Result<()> {
    let Some((host, port)) = read_request(&mut client).await? else { return Ok(()) };
    let connected = upstream.connect(&host, port).await;
    *last_error.lock().unwrap() = match &connected {
        Ok(_) | Err(ProxyError::Refused(_)) => None,
        Err(e) => Some(e.clone()),
    };
    match connected {
        Ok(mut remote) => {
            client.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
            copy_bidirectional(&mut client, &mut remote).await?;
        }
        Err(_) => client.write_all(&[5, 1, 0, 1, 0, 0, 0, 0, 0, 0]).await?,
    }
    Ok(())
}

/// 读 SOCKS5 握手和请求。不认识的内容返回 `None`，连接随之关闭。
async fn read_request(client: &mut TcpStream) -> std::io::Result<Option<(String, u16)>> {
    if client.read_u8().await? != 5 {
        return Ok(None);
    }
    let mut methods = vec![0u8; client.read_u8().await? as usize];
    client.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        client.write_all(&[5, 0xff]).await?;
        return Ok(None);
    }
    client.write_all(&[5, 0]).await?;

    let mut head = [0u8; 4];
    client.read_exact(&mut head).await?;
    if head[..2] != [5, 1] {
        client.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        return Ok(None);
    }
    let host = match head[3] {
        1 => {
            let mut ip = [0u8; 4];
            client.read_exact(&mut ip).await?;
            Ipv4Addr::from(ip).to_string()
        }
        4 => {
            let mut ip = [0u8; 16];
            client.read_exact(&mut ip).await?;
            Ipv6Addr::from(ip).to_string()
        }
        3 => {
            let mut name = vec![0u8; client.read_u8().await? as usize];
            client.read_exact(&mut name).await?;
            // 域名会拼进 HTTP CONNECT 的请求头，不能带空白和控制字符。
            match String::from_utf8(name) {
                Ok(name) if !name.is_empty() && name.bytes().all(|b| b.is_ascii_graphic()) => name,
                _ => return Ok(None),
            }
        }
        _ => return Ok(None),
    };
    Ok(Some((host, client.read_u16().await?)))
}
