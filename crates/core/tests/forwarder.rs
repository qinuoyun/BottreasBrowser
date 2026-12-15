mod support;

use std::time::Duration;

use bottreas_core::ProxyError;
use bottreas_core::check::check;
use bottreas_core::forwarder::Forwarder;
use bottreas_core::model::Scheme;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const SCHEMES: [Scheme; 3] = [Scheme::Http, Scheme::Https, Scheme::Socks5];

#[tokio::test]
async fn every_scheme_authenticates_and_passes_the_domain_through() {
    let web = support::web().await;
    for scheme in SCHEMES {
        let proxy = support::proxy(scheme, web).await;
        let forwarder = Forwarder::start(proxy.upstream.clone()).await.unwrap();
        let result = check(&forwarder, "http://exit-check.invalid/").await.unwrap();
        assert_eq!(result.ip, "203.0.113.9", "{scheme:?}");
        assert_eq!(result.country.as_deref(), Some("HK"));
        // 这个域名在本机解析不了，代理收到原样的域名才可能成功。
        assert_eq!(*proxy.seen.lock().unwrap(), ["exit-check.invalid:80"]);
        assert_eq!(forwarder.last_error(), None);
    }
}

#[tokio::test]
async fn wrong_password_is_reported_as_auth() {
    let web = support::web().await;
    for scheme in SCHEMES {
        let proxy = support::proxy(scheme, web).await;
        let forwarder = Forwarder::start(proxy.with_password("nope")).await.unwrap();
        let error = check(&forwarder, "http://exit-check.invalid/").await.unwrap_err();
        assert_eq!(error.code(), "proxy_auth", "{scheme:?}");
        assert!(proxy.seen.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn never_connects_directly_when_the_proxy_dies() {
    let web = support::web().await;
    for scheme in SCHEMES {
        let proxy = support::proxy(scheme, web).await;
        let forwarder = Forwarder::start(proxy.upstream.clone()).await.unwrap();
        // 目标用网页服务的真实地址：如果有直连，这里就会成功。
        let url = format!("http://{web}/");
        check(&forwarder, &url).await.unwrap();
        proxy.kill().await;
        let error = check(&forwarder, &url).await.unwrap_err();
        assert_eq!(error.code(), "proxy_connect", "{scheme:?}");
        assert!(matches!(forwarder.last_error(), Some(ProxyError::Connect(_))));
    }
}

#[tokio::test]
async fn dropping_closes_the_port_and_open_connections() {
    let web = support::web().await;
    let proxy = support::proxy(Scheme::Http, web).await;
    let forwarder = Forwarder::start(proxy.upstream.clone()).await.unwrap();
    let port = forwarder.port();
    let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    client.write_all(&[5, 1, 0]).await.unwrap();
    let mut reply = [0u8; 2];
    client.read_exact(&mut reply).await.unwrap();
    drop(forwarder);
    let closed = tokio::time::timeout(Duration::from_secs(2), client.read_u8()).await.unwrap();
    assert!(closed.is_err());
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
}

#[tokio::test]
async fn a_web_page_cannot_use_the_port() {
    let web = support::web().await;
    let proxy = support::proxy(Scheme::Http, web).await;
    let forwarder = Forwarder::start(proxy.upstream.clone()).await.unwrap();
    let mut client = TcpStream::connect(("127.0.0.1", forwarder.port())).await.unwrap();
    client.write_all(b"GET http://example.com/ HTTP/1.1\r\n\r\n").await.unwrap();
    let mut answer = vec![];
    let _ = client.read_to_end(&mut answer).await;
    assert!(answer.is_empty());
    assert!(proxy.seen.lock().unwrap().is_empty());
}
