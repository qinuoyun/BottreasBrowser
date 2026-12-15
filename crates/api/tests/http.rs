//! 不启动浏览器的部分：鉴权、增删改、错误格式。

use std::sync::Arc;

use bottreas_api::{Server, serve};
use bottreas_core::manager::{Config, Manager};
use bottreas_core::process::Kernel;
use bottreas_core::secrets::MemoryStore;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};

struct Fixture {
    server: Server,
    client: Client,
    _dir: tempfile::TempDir,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let secrets = Arc::new(MemoryStore::default());
        let kernel = Kernel { executable: "/nonexistent".into(), major: 1, extra_args: vec![] };
        let config = Config { data_dir: dir.path().into(), kernel, secrets: secrets.clone() };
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
    ];
    for (method, path, body, status, code) in cases {
        let (actual, answer) = f.call(method, path, body).await;
        assert_eq!((actual, answer["error"]["code"].as_str()), (status, Some(code)), "{path}");
        assert!(answer["error"]["message"].is_string());
    }
}
