//! 环境首页：没有设置启动页时，环境打开的第一个网页。
//! 每个环境一个只监听本机的随机端口，路径里带随机值，别的网页猜不到也读不到。

use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, HeaderName, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use uuid::Uuid;

use crate::cdp::Cdp;
use crate::check::CheckResult;
use crate::forwarder::Forwarder;
use crate::manager::Manager;
use crate::model::Proxy;
use crate::overview::Values;
use crate::process;
use crate::store::now_ms;
use crate::{Error, Result};

const HTML: &str = include_str!("home.html");
const PROBE: &str = include_str!("probe.html");
/// 单独启动约需 0.7 秒，同时启动多个时实测最长 2.4 秒。
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_REPORT: usize = 32 * 1024;

/// 丢弃它会关闭端口。
pub struct Home {
    page: Arc<Page>,
    task: JoinHandle<()>,
}

struct Page {
    env_id: String,
    manager: Weak<Manager>,
    host: String,
    secret: String,
    /// `None` 表示直连。
    link: Mutex<Option<Link>>,
    checking: tokio::sync::Mutex<()>,
    /// 这次启动的环境信息还没读完。
    reading: AtomicBool,
    /// 只在读取页打开期间有值，收到一次就取走。
    report: Mutex<Option<oneshot::Sender<Values>>>,
}

/// 让浏览器打开一个隐藏页面，读取网站能看到的值。
pub struct Reader(Arc<Page>);

impl Reader {
    /// 最多等 5 秒，读不到返回 `None`。
    /// 隐藏页面不在标签栏里，也不进历史和会话记录。
    pub async fn read(self, cdp: &Cdp) -> Option<Values> {
        let page = self.0;
        let (sender, receiver) = oneshot::channel();
        *page.report() = Some(sender);
        let mut target = None;
        let read = timeout(READ_TIMEOUT, async {
            let params = json!({"url": format!("{}probe", page.url()), "hidden": true});
            target = Some(cdp.call("Target.createTarget", params).await.ok()?);
            receiver.await.ok()
        });
        let values = read.await.ok().flatten();
        page.report().take();
        if let Some(target) = target {
            let params = json!({"targetId": target["targetId"]});
            let _ = timeout(READ_TIMEOUT, cdp.call("Target.closeTarget", params)).await;
        }
        let proxied = page.link().is_some();
        values.map(|values| Values { proxied, device_name: process::device_name(), ..values })
    }
}

/// 环境启动时用的代理和最近一次检测结果。
#[derive(Clone)]
pub struct Link {
    pub proxy: Proxy,
    /// 弱引用：环境停止时转发端口照常关闭。
    pub forwarder: Weak<Forwarder>,
    pub check: Checked,
}

#[derive(Clone, Serialize)]
pub struct Checked {
    #[serde(flatten)]
    outcome: Outcome,
    at: i64,
}

#[derive(Clone, Serialize)]
#[serde(untagged)]
enum Outcome {
    Ok(CheckResult),
    Failed { error: Value },
}

impl Checked {
    pub fn new(result: Result<CheckResult>) -> Self {
        let outcome = match result {
            Ok(result) => Outcome::Ok(result),
            Err(e) => {
                Outcome::Failed { error: json!({"code": e.code(), "message": e.to_string()}) }
            }
        };
        Self { outcome, at: now_ms() }
    }
}

impl Home {
    pub async fn start(manager: Weak<Manager>, env_id: &str, link: Option<Link>) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let page = Arc::new(Page {
            env_id: env_id.into(),
            manager,
            host: listener.local_addr()?.to_string(),
            secret: Uuid::new_v4().simple().to_string(),
            link: Mutex::new(link),
            checking: Default::default(),
            reading: AtomicBool::new(true),
            report: Default::default(),
        });
        let app = Router::new()
            .fallback(serve)
            .layer(DefaultBodyLimit::max(MAX_REPORT))
            .with_state(page.clone());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Ok(Self { page, task })
    }

    pub fn url(&self) -> String {
        self.page.url()
    }

    pub fn reader(&self) -> Reader {
        Reader(self.page.clone())
    }

    /// 读取结果已经存好（或确定读不到），首页不用再等。
    pub fn finish_reading(&self) {
        self.page.reading.store(false, Ordering::Relaxed);
    }

    /// 异常退出后重新启动：地址不变，换成新的转发器和检测结果。
    pub fn relink(&self, link: Option<Link>) {
        *self.page.link() = link;
        self.page.reading.store(true, Ordering::Relaxed);
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(
    State(page): State<Arc<Page>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: std::result::Result<Bytes, BytesRejection>,
) -> Response {
    let header = |name: HeaderName| headers.get(name).and_then(|v| v.to_str().ok());
    let path = uri.path().trim_start_matches('/');
    let (secret, rest) = path.split_once('/').unwrap_or((path, "?"));
    // `Host` 不对说明是 DNS 重绑定。
    let known = header(header::HOST) == Some(&page.host)
        && bool::from(secret.as_bytes().ct_eq(page.secret.as_bytes()));
    if !known {
        return StatusCode::NOT_FOUND.into_response();
    }
    let own = format!("http://{}", page.host);
    let same_origin = header(header::ORIGIN) == Some(&own);
    let mut response = match (&method, rest) {
        (&Method::GET, "probe") if page.report().is_some() => document(PROBE, "'self'"),
        (&Method::POST, "report") if same_origin => {
            page.receive(body, header(header::ACCEPT_LANGUAGE))
        }
        (&Method::GET, "") => page.html(),
        (&Method::GET, "data") => page.data().map_or_else(unavailable, json_response),
        (&Method::POST, "check") if same_origin => json_response(json!(page.check().await)),
        (&Method::POST, "check" | "report") => StatusCode::FORBIDDEN.into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    headers.insert(header::REFERRER_POLICY, "same-origin".parse().unwrap());
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    response
}

fn json_response(value: Value) -> Response {
    axum::Json(value).into_response()
}

fn unavailable(_: Error) -> Response {
    StatusCode::SERVICE_UNAVAILABLE.into_response()
}

/// `connect` 是页面可以访问的来源。
fn document(html: &str, connect: &str) -> Response {
    let nonce = Uuid::new_v4().simple().to_string();
    let policy = format!(
        "default-src 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; \
         connect-src {connect}; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    );
    let headers = [
        (header::CONTENT_TYPE, "text/html; charset=utf-8".into()),
        (header::CONTENT_SECURITY_POLICY, policy),
    ];
    (headers, html.replace("{{nonce}}", &nonce)).into_response()
}

impl Page {
    fn url(&self) -> String {
        format!("http://{}/{}/", self.host, self.secret)
    }

    fn report(&self) -> MutexGuard<'_, Option<oneshot::Sender<Values>>> {
        self.report.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 隐藏页面的 `navigator.languages` 不完整，语言以请求头为准。
    fn receive(
        &self,
        body: std::result::Result<Bytes, BytesRejection>,
        language: Option<&str>,
    ) -> Response {
        let body = match body {
            Ok(body) => body,
            Err(rejection) => return rejection.into_response(),
        };
        let Ok(values) = serde_json::from_slice::<Values>(&body) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        let Some(sender) = self.report().take() else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let _ = sender.send(Values { language: language.map(String::from), ..values });
        StatusCode::NO_CONTENT.into_response()
    }

    fn link(&self) -> MutexGuard<'_, Option<Link>> {
        self.link.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn manager(&self) -> Result<Arc<Manager>> {
        self.manager.upgrade().ok_or_else(not_running)
    }

    fn html(&self) -> Response {
        // 只有直连环境的页面需要访问检测服务。
        let service = match (&*self.link(), self.manager().and_then(|m| m.check_url())) {
            (None, Ok(url)) => reqwest::Url::parse(&url)
                .map(|url| url.origin().ascii_serialization())
                .unwrap_or_default(),
            _ => String::new(),
        };
        document(HTML, format!("'self' {service}").trim_end())
    }

    /// 名称、备注等每次都读最新的；代理是启动时用的那个。
    fn data(&self) -> Result<Value> {
        let manager = self.manager()?;
        let env = manager.store.environment(&self.env_id)?;
        let groups = manager.store.groups()?;
        let group = groups.into_iter().find(|g| Some(&g.id) == env.input.group_id.as_ref());
        let link = self.link().clone();
        let used = link.as_ref().map(|l| (l.proxy.id.clone(), l.proxy.updated_at));
        let restart_required = manager.proxy_version(&env)? != used;
        let check_url = if link.is_none() { Some(manager.check_url()?) } else { None };
        Ok(json!({
            "name": env.input.name,
            "color": env.input.color,
            "group": group.map(|g| g.name),
            "tags": env.input.tags,
            "note": env.input.note,
            "kernel": manager.kernel().map(|k| &k.version),
            "restart_required": restart_required,
            "proxy": link.as_ref().map(|l| json!({"name": l.proxy.input.name})),
            "check": link.as_ref().map(|l| &l.check),
            "check_url": check_url,
            "overview": manager.overview(&self.env_id)?,
            "reading": self.reading.load(Ordering::Relaxed),
        }))
    }

    /// 同时来的请求只检测一次，后到的等第一个的结果。
    async fn check(&self) -> Checked {
        let seen = self.link().as_ref().map(|l| l.check.at);
        let _guard = self.checking.lock().await;
        let Some(link) = self.link().clone() else { return Checked::new(Err(not_running())) };
        if Some(link.check.at) != seen {
            return link.check;
        }
        let (Some(forwarder), Ok(manager)) = (link.forwarder.upgrade(), self.manager()) else {
            return Checked::new(Err(not_running()));
        };
        let checked = Checked::new(manager.check_exit(&link.proxy, &forwarder).await);
        if let Some(current) = &mut *self.link() {
            // 检测期间环境可能已经重启，别覆盖新的结果。
            if Weak::ptr_eq(&current.forwarder, &link.forwarder) {
                current.check = checked.clone();
            }
        }
        manager.changed(&self.env_id);
        checked
    }
}

fn not_running() -> Error {
    Error::Conflict("环境没有在运行".into())
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use reqwest::Client;

    use super::*;
    use crate::manager::Config;
    use crate::model::{EnvInput, ProxyInput, Scheme};
    use crate::process::Kernel;
    use crate::secrets::MemoryStore;
    use crate::upstream::{Upstream, default_tls};

    fn manager(dir: &Path) -> Arc<Manager> {
        let kernel = Some(Kernel {
            executable: "/unused".into(),
            version: "160.0.8195.20".into(),
            major: 160,
            extra_args: vec![],
        });
        let secrets = Arc::new(MemoryStore::default());
        Manager::open(Config { data_dir: dir.into(), kernel, secrets }).unwrap()
    }

    fn found() -> Checked {
        let country = Some("US".into());
        Checked::new(Ok(CheckResult { ip: "203.0.113.24".into(), country, latency_ms: 412 }))
    }

    /// 接受连接、数一下次数、稍后断开的假代理。
    async fn broken_proxy(manager: &Manager) -> (Link, Arc<Forwarder>, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let count = Arc::new(AtomicUsize::new(0));
        let counter = count.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                counter.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(300)).await;
                drop(stream);
            }
        });
        let input = ProxyInput {
            name: "美国 1".into(),
            scheme: Scheme::Socks5,
            host: "127.0.0.1".into(),
            port,
            username: Some("someone".into()),
            password: Some("hunter2".into()),
        };
        let proxy = manager.create_proxy(&input).unwrap();
        let upstream = Upstream {
            scheme: Scheme::Socks5,
            host: "127.0.0.1".into(),
            port,
            username: None,
            password: None,
            tls: default_tls(),
        };
        let forwarder = Arc::new(Forwarder::start(upstream).await.unwrap());
        let link = Link { proxy, forwarder: Arc::downgrade(&forwarder), check: found() };
        (link, forwarder, count)
    }

    async fn status(request: reqwest::RequestBuilder) -> u16 {
        request.send().await.unwrap().status().as_u16()
    }

    #[tokio::test]
    async fn only_its_own_address_and_origin_are_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let manager = manager(dir.path());
        let id = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
        let home = Home::start(Arc::downgrade(&manager), &id, None).await.unwrap();
        let (url, http) = (home.url(), Client::new());
        let origin = format!("http://{}", home.page.host);

        assert_eq!(status(http.get(&url)).await, 200);
        assert_eq!(status(http.get(&origin)).await, 404);
        assert_eq!(status(http.get(format!("{origin}/{}/", "0".repeat(32)))).await, 404);
        assert_eq!(status(http.get(format!("{url}other"))).await, 404);
        assert_eq!(status(http.get(&url).header("Host", "evil.test")).await, 404);

        let check = format!("{url}check");
        assert_eq!(status(http.get(&check)).await, 404);
        assert_eq!(status(http.post(&check)).await, 403);
        assert_eq!(status(http.post(&check).header("Origin", "http://evil.test")).await, 403);
        assert_eq!(status(http.post(&check).header("Origin", &origin)).await, 200);

        drop(home);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(Client::new().get(&url).send().await.is_err());
    }

    #[tokio::test]
    async fn the_page_is_private_and_only_direct_pages_reach_the_check_service() {
        let dir = tempfile::tempdir().unwrap();
        let manager = manager(dir.path());
        let id = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
        let home = Home::start(Arc::downgrade(&manager), &id, None).await.unwrap();
        let direct = reqwest::get(home.url()).await.unwrap();
        let headers = direct.headers();
        assert_eq!(headers["cache-control"], "no-store");
        assert_eq!(headers["referrer-policy"], "same-origin");
        assert!(!headers.contains_key("access-control-allow-origin"));
        let policy = headers["content-security-policy"].to_str().unwrap();
        assert!(policy.contains("connect-src 'self' https://ipinfo.io;"));
        assert!(policy.contains("frame-ancestors 'none'"));
        assert!(!direct.text().await.unwrap().contains("{{nonce}}"));

        let (link, _forwarder, _) = broken_proxy(&manager).await;
        home.relink(Some(link));
        let proxied = reqwest::get(home.url()).await.unwrap();
        let policy = proxied.headers()["content-security-policy"].to_str().unwrap();
        assert!(policy.contains("connect-src 'self';"));
    }

    #[tokio::test]
    async fn data_is_current_and_has_no_proxy_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let manager = manager(dir.path());
        let (link, _forwarder, _) = broken_proxy(&manager).await;
        let group = manager.store.create_group("家居品牌").unwrap();
        let mut input = EnvInput::named("旧名称");
        input.proxy_id = Some(link.proxy.id.clone());
        input.group_id = Some(group.id);
        let id = manager.create_environment(&input).unwrap().env.id;
        let home = Home::start(Arc::downgrade(&manager), &id, Some(link)).await.unwrap();

        input.name = "新名称".into();
        manager.update_environment(&id, &input).unwrap();
        let data = format!("{}data", home.url());
        let text = reqwest::get(&data).await.unwrap().text().await.unwrap();
        for secret in ["127.0.0.1", "someone", "hunter2"] {
            assert!(!text.contains(secret), "不该出现 {secret}：{text}");
        }
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["name"], "新名称");
        assert_eq!(value["group"], "家居品牌");
        assert_eq!(value["kernel"], "160.0.8195.20");
        assert_eq!(value["proxy"], json!({"name": "美国 1"}));
        assert_eq!(value["check"]["ip"], "203.0.113.24");
        assert_eq!(value["check_url"], Value::Null);
        assert_eq!(value["restart_required"], false);

        input.proxy_id = None;
        manager.update_environment(&id, &input).unwrap();
        let value: Value = reqwest::get(&data).await.unwrap().json().await.unwrap();
        assert_eq!(value["restart_required"], true);
        assert_eq!(value["proxy"]["name"], "美国 1");
    }

    #[tokio::test]
    async fn simultaneous_checks_share_one_and_need_a_running_environment() {
        let dir = tempfile::tempdir().unwrap();
        let manager = manager(dir.path());
        manager.set_check_url(Some("http://exit-check.invalid/")).unwrap();
        let (link, forwarder, count) = broken_proxy(&manager).await;
        let id = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
        let home = Home::start(Arc::downgrade(&manager), &id, Some(link)).await.unwrap();
        let check = || async {
            let origin = format!("http://{}", home.page.host);
            let request = Client::new().post(format!("{}check", home.url()));
            let response = request.header("Origin", origin).send().await.unwrap();
            response.json::<Value>().await.unwrap()
        };
        let (a, b) = tokio::join!(check(), check());
        assert!(a["error"]["code"].as_str().unwrap().starts_with("proxy_"), "{a}");
        assert_eq!(a, b);
        assert_eq!(count.load(Ordering::SeqCst), 1);

        drop(forwarder);
        assert_eq!(check().await["error"]["message"], "环境没有在运行");
    }

    #[tokio::test]
    async fn a_report_is_taken_once_and_only_while_reading() {
        let dir = tempfile::tempdir().unwrap();
        let manager = manager(dir.path());
        let id = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
        let home = Home::start(Arc::downgrade(&manager), &id, None).await.unwrap();
        let (url, http) = (home.url(), Client::new());
        let origin = format!("http://{}", home.page.host);
        let report = |body: String| {
            let request = http.post(format!("{url}report")).header("Accept-Language", "zh-CN,zh");
            request.header("Origin", &origin).body(body)
        };
        let body = r#"{"timezone":"Asia/Shanghai","language":"假的","extra":"x"}"#.to_string();
        assert_eq!(status(http.get(format!("{url}probe"))).await, 404);
        assert_eq!(status(report(body.clone())).await, 404);

        let (sender, receiver) = oneshot::channel();
        *home.page.report() = Some(sender);
        assert_eq!(status(http.get(format!("{url}probe"))).await, 200);
        assert_eq!(status(http.post(format!("{url}report")).body(body.clone())).await, 403);
        assert_eq!(status(report("x".repeat(MAX_REPORT + 1))).await, 413);
        assert_eq!(status(report("不是 JSON".into())).await, 400);
        assert_eq!(status(report(body.clone())).await, 204);
        assert_eq!(status(report(body)).await, 404);
        let expected = Values {
            timezone: Some("Asia/Shanghai".into()),
            language: Some("zh-CN,zh".into()),
            ..Default::default()
        };
        assert_eq!(receiver.await.unwrap(), expected);
    }

    #[tokio::test]
    async fn a_silent_page_is_given_up() {
        let dir = tempfile::tempdir().unwrap();
        let manager = manager(dir.path());
        let id = manager.create_environment(&EnvInput::named("a")).unwrap().env.id;
        let home = Home::start(Arc::downgrade(&manager), &id, None).await.unwrap();
        // 没有回应的浏览器。
        let (ours, _theirs) = tokio::io::duplex(1024);
        let (reader, writer) = tokio::io::split(ours);
        let cdp = Cdp::new(reader, writer);
        let started = std::time::Instant::now();
        assert_eq!(home.reader().read(&cdp).await, None);
        assert!(started.elapsed() < Duration::from_secs(6));
        assert!(home.page.report().is_none());
    }
}
