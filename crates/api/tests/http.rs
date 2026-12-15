//! 不启动浏览器的部分：鉴权、增删改、错误格式。

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bottreas_api::{Server, serve};
use bottreas_core::manager::{Config, Manager};
use bottreas_core::process::Kernel;
use bottreas_core::secrets::MemoryStore;
use futures_util::StreamExt;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Fixture {
    server: Server,
    client: Client,
    _dir: tempfile::TempDir,
}

impl Fixture {
    async fn new() -> Self {
        Self::with_kernel("/nonexistent".into()).await
    }

    async fn with_kernel(executable: PathBuf) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let secrets = Arc::new(MemoryStore::default());
        let kernel = Kernel { executable, version: "1.0".into(), major: 1, extra_args: vec![] };
        let config =
            Config { data_dir: dir.path().into(), kernel: Some(kernel), secrets: secrets.clone() };
        let server = serve(Manager::open(config).unwrap(), secrets, 0).await.unwrap();
        Self { server, client: Client::new(), _dir: dir }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.server.port())
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let request = self.client.request(method, self.url(path)).bearer_auth(self.server.token());
        let response = request.body(body.to_string()).send().await.unwrap();
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }
}

#[tokio::test]
async fn rejects_missing_token_web_pages_and_foreign_hosts() {
    let f = Fixture::new().await;
    let url = f.url("/v1/environments");
    let token = f.server.token();
    let status = |r: reqwest::RequestBuilder| async { r.send().await.unwrap().status() };

    assert_eq!(status(f.client.get(&url)).await, StatusCode::UNAUTHORIZED);
    assert_eq!(status(f.client.get(&url).bearer_auth("x")).await, StatusCode::UNAUTHORIZED);
    assert_eq!(status(f.client.get(&url).bearer_auth(&token)).await, StatusCode::OK);
    let page = f.client.get(&url).bearer_auth(&token).header("Origin", "https://evil.test");
    assert_eq!(status(page).await, StatusCode::FORBIDDEN);
    let rebound = f.client.get(&url).bearer_auth(&token).header("Host", "evil.test");
    assert_eq!(status(rebound).await, StatusCode::FORBIDDEN);

    let fresh = f.server.rotate_token().unwrap();
    assert_eq!(status(f.client.get(&url).bearer_auth(&token)).await, StatusCode::UNAUTHORIZED);
    assert_eq!(status(f.client.get(&url).bearer_auth(&fresh)).await, StatusCode::OK);
}

#[tokio::test]
async fn cdp_needs_a_valid_ticket() {
    let f = Fixture::new().await;
    let (_, env) = f.call(Method::POST, "/v1/environments", json!({"name": "a"})).await;
    let path = format!("/v1/environments/{}/cdp?ticket=", env["id"].as_str().unwrap());
    let (status, body) = f.call(Method::GET, &path, Value::Null).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "unauthorized");
}

#[tokio::test]
async fn environment_crud() {
    let f = Fixture::new().await;
    let input = json!({"name": "一号店", "tags": ["主号"], "note": "备注"});
    let (status, env) = f.call(Method::POST, "/v1/environments", input).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(env["state"], "stopped");
    let path = format!("/v1/environments/{}", env["id"].as_str().unwrap());

    let change = json!({"name": "二号店", "start_url": "https://example.com/"});
    let (_, env) = f.call(Method::PATCH, &path, change).await;
    assert_eq!(env["name"], "二号店");
    assert_eq!(env["note"], "备注");
    let (_, env) = f.call(Method::PATCH, &path, json!({"start_url": null})).await;
    assert_eq!(env["start_url"], Value::Null);

    let (_, list) =
        f.call(Method::GET, "/v1/environments?tag=%E4%B8%BB%E5%8F%B7", Value::Null).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    let (_, list) = f.call(Method::GET, "/v1/environments?state=running", Value::Null).await;
    assert!(list.as_array().unwrap().is_empty());

    assert_eq!(f.call(Method::DELETE, &path, Value::Null).await.0, StatusCode::NO_CONTENT);
    let (_, list) = f.call(Method::GET, "/v1/environments", Value::Null).await;
    assert!(list.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn proxy_crud_never_returns_the_password() {
    let f = Fixture::new().await;
    let input = json!({"name": "p", "scheme": "socks5", "host": "proxy.test", "port": 1080,
                       "username": "u", "password": "secret-pw"});
    let (status, proxy) = f.call(Method::POST, "/v1/proxies", input).await;
    assert_eq!(status, StatusCode::CREATED);
    let id = proxy["id"].as_str().unwrap();
    let (_, list) = f.call(Method::GET, "/v1/proxies", Value::Null).await;
    assert!(!list.to_string().contains("password") && !list.to_string().contains("secret-pw"));

    let env = json!({"name": "a", "proxy_id": id});
    f.call(Method::POST, "/v1/environments", env).await;
    let path = format!("/v1/proxies/{id}");
    let (_, changed) = f.call(Method::PATCH, &path, json!({"port": 1081})).await;
    assert_eq!(changed["port"], 1081);
    let (status, body) = f.call(Method::DELETE, &path, Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "conflict");
}

#[tokio::test]
async fn errors_share_one_shape() {
    let f = Fixture::new().await;
    let cases = [
        (Method::GET, "/v1/nope", Value::Null, StatusCode::NOT_FOUND, "not_found"),
        (Method::GET, "/v1/environments/nope", Value::Null, StatusCode::NOT_FOUND, "not_found"),
        (Method::POST, "/v1/environments", json!({"nme": 1}), StatusCode::BAD_REQUEST, "invalid"),
        (Method::POST, "/v1/environments", json!({"name": ""}), StatusCode::BAD_REQUEST, "invalid"),
        (Method::GET, "/v1/environments?state=x", Value::Null, StatusCode::BAD_REQUEST, "invalid"),
        // 下面几种由 axum 在进入处理函数之前拒绝。
        (
            Method::GET,
            "/v1/environments?tag=a&tag=b",
            Value::Null,
            StatusCode::BAD_REQUEST,
            "invalid",
        ),
        (Method::GET, "/v1/environments/%FF", Value::Null, StatusCode::BAD_REQUEST, "invalid"),
    ];
    for (method, path, body, status, code) in cases {
        let (actual, answer) = f.call(method, path, body).await;
        assert_eq!((actual, answer["error"]["code"].as_str()), (status, Some(code)), "{path}");
        assert!(answer["error"]["message"].is_string());
    }
}

#[tokio::test]
async fn an_oversized_body_is_refused() {
    let f = Fixture::new().await;
    let port = f.server.port();
    let mut connection = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    // 声明 3 MB，只发到刚超过 2 MB 的上限：多发的没人读，连接可能在读到回答之前就被重置。
    let head = format!(
        "POST /v1/environments HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\
         Authorization: Bearer {}\r\nContent-Length: 3145728\r\n\r\n",
        f.server.token()
    );
    connection.write_all(head.as_bytes()).await.unwrap();
    connection.write_all(&vec![b'a'; 2 * 1024 * 1024 + 1]).await.unwrap();
    let mut buffer = [0; 1024];
    let read = connection.read(&mut buffer).await.unwrap();
    let answer = String::from_utf8_lossy(&buffer[..read]);
    assert!(answer.starts_with("HTTP/1.1 413"), "{answer}");
    assert!(answer.contains(r#""code":"invalid""#), "{answer}");
}

/// 只会应答调试命令的假内核；建立调试会话要半秒，好在中途断开。
const SLOW_KERNEL: &str = r#"#!/bin/bash
while IFS= read -r -d '' message <&3; do
  id=${message#*\"id\":}; id=${id%%[,\}]*}
  result='{}'
  case $message in *attachToBrowserTarget*) sleep 0.5; result='{"sessionId":"ROOT"}' ;; esac
  printf '{"id":%s,"result":%s}\0' "$id" "$result" >&4
  case $message in *Browser.close*) exit 0 ;; esac
done
"#;

/// 返回环境的接口路径和调试地址。
async fn with_running_environment() -> (Fixture, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let kernel = dir.path().join("kernel");
    std::fs::write(&kernel, SLOW_KERNEL).unwrap();
    std::fs::set_permissions(&kernel, std::fs::Permissions::from_mode(0o755)).unwrap();
    let f = Fixture::with_kernel(kernel).await;
    let (_, env) = f.call(Method::POST, "/v1/environments", json!({"name": "a"})).await;
    let path = format!("/v1/environments/{}", env["id"].as_str().unwrap());
    let (status, started) = f.call(Method::POST, &format!("{path}/start"), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let url = started["cdp_url"].as_str().unwrap().to_string();
    (f, path, url)
}

#[tokio::test]
async fn leaving_during_the_cdp_handshake_frees_the_slot() {
    let (f, path, url) = with_running_environment().await;

    let first = tokio_tungstenite::connect_async(&url);
    assert!(tokio::time::timeout(Duration::from_millis(200), first).await.is_err());

    // 会话建好后才能释放，所以给一点时间。
    let mut connected = false;
    for _ in 0..30 {
        if tokio_tungstenite::connect_async(&url).await.is_ok() {
            connected = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(connected, "调试名额没有释放");
    f.call(Method::POST, &format!("{path}/stop"), Value::Null).await;
}

#[tokio::test]
async fn closing_the_server_disconnects_debugging_clients() {
    let (f, _, url) = with_running_environment().await;
    let (mut client, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    drop(f.server);
    let ended = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(Ok(_)) = client.next().await {}
    });
    assert!(ended.await.is_ok(), "API 关闭后调试连接还在");
}

#[tokio::test]
async fn a_taken_port_is_reported_as_such() {
    let f = Fixture::new().await;
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let config = Config { data_dir: dir.path().into(), kernel: None, secrets: secrets.clone() };
    let result = serve(Manager::open(config).unwrap(), secrets, f.server.port()).await;
    assert_eq!(result.err().unwrap().code(), "port_in_use");
}
