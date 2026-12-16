use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

use crate::{Error, Result};

const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// 一条 Chromium 调试管道。消息是以 `\0` 结尾的 JSON。
/// 主控自己的调用和一个外部客户端共用它，靠换编号区分。
/// 丢弃它会关闭管道，Chromium 随之退出。
pub struct Cdp {
    out: mpsc::UnboundedSender<String>,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    next_id: u64,
    closed: bool,
    pending: HashMap<u64, Pending>,
    relay: RelaySlot,
}

enum Pending {
    Call(oneshot::Sender<Value>),
    /// 外部客户端的请求：原编号和原会话。
    Relay {
        id: Value,
        session: Option<String>,
    },
}

#[derive(Default)]
enum RelaySlot {
    #[default]
    Free,
    /// 正在建立或释放。
    Busy,
    Active(Client),
}

struct Client {
    /// 中继专用的浏览器会话，客户端看不到它。
    root: String,
    /// 由它派生的会话（页面、iframe、worker）。
    sessions: HashSet<String>,
    out: mpsc::UnboundedSender<String>,
}

impl Cdp {
    pub fn new(
        reader: impl AsyncRead + Send + Unpin + 'static,
        mut writer: impl AsyncWrite + Send + Unpin + 'static,
    ) -> Self {
        let state = Arc::new(Mutex::new(State::default()));
        let (out, mut queue) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(mut message) = queue.recv().await {
                message.push('\0');
                if writer.write_all(message.as_bytes()).await.is_err() {
                    break;
                }
            }
        });
        let shared = state.clone();
        // 只留弱引用：丢弃 `Cdp` 时发送端要全部消失，管道才会关闭。
        let weak = out.downgrade();
        tokio::spawn(async move {
            let mut reader = BufReader::new(reader);
            let mut buffer = vec![];
            while let Ok(1..) = reader.read_until(0, &mut buffer).await {
                buffer.pop_if(|b| *b == 0);
                if let Ok(message) = serde_json::from_slice(&buffer) {
                    // 在锁内发送，客户端随后的请求才会排在后面。
                    let mut state = lock(&shared);
                    if let Some(command) = state.receive(message)
                        && let Some(out) = weak.upgrade()
                    {
                        let _ = out.send(command.to_string());
                    }
                }
                buffer.clear();
            }
            // 丢弃等待者和客户端的发送端，让它们立刻知道连接已断。
            *lock(&shared) = State { closed: true, ..Default::default() };
        });
        Self { out, state }
    }

    /// 在浏览器级别调用一个方法，返回 `result`。
    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let (sender, receiver) = oneshot::channel();
        let id = {
            let mut state = lock(&self.state);
            let id = state.register(Pending::Call(sender))?;
            let _ =
                self.out.send(json!({"id": id, "method": method, "params": params}).to_string());
            id
        };
        let answer = match timeout(CALL_TIMEOUT, receiver).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => return Err(Error::Browser("浏览器已断开".into())),
            Err(_) => {
                lock(&self.state).pending.remove(&id);
                return Err(Error::Browser(format!("浏览器没有响应 {method}")));
            }
        };
        match answer.get("error") {
            Some(error) => Err(Error::Browser(format!("{method} 失败：{error}"))),
            None => Ok(answer["result"].clone()),
        }
    }

    /// 接入一个外部客户端。发给它的消息从返回的接收端取。
    /// 同一时间只能有一个。用完必须调 `release`。
    pub async fn attach(&self) -> Result<mpsc::UnboundedReceiver<String>> {
        {
            let mut state = lock(&self.state);
            if !matches!(state.relay, RelaySlot::Free) {
                return Err(Error::Conflict("这个环境已有一个调试客户端".into()));
            }
            state.relay = RelaySlot::Busy;
        }
        let attached = self.call("Target.attachToBrowserTarget", json!({})).await;
        let mut state = lock(&self.state);
        match attached.map(|r| r["sessionId"].as_str().map(String::from)) {
            Ok(Some(root)) if !state.closed => {
                let (out, receiver) = mpsc::unbounded_channel();
                state.relay = RelaySlot::Active(Client { root, sessions: HashSet::new(), out });
                Ok(receiver)
            }
            Err(error) => {
                state.relay = RelaySlot::Free;
                Err(error)
            }
            _ => {
                state.relay = RelaySlot::Free;
                Err(Error::Browser("浏览器没有建立调试会话".into()))
            }
        }
    }

    /// 转发外部客户端发来的一条消息。格式不对的直接忽略。
    pub fn forward(&self, text: &str) {
        let Ok(Value::Object(mut message)) = serde_json::from_str::<Value>(text) else { return };
        // 没有编号就无法对应回复。用 get 取，直接索引会 panic，中继随之卡住。
        let Some(original_id) = message.get("id").cloned() else { return };
        let mut state = lock(&self.state);
        let RelaySlot::Active(client) = &state.relay else { return };
        let session = match message.get("sessionId") {
            Some(Value::String(session)) => Some(session.clone()),
            _ => None,
        };
        let target = session.clone().unwrap_or_else(|| client.root.clone());
        let pending = Pending::Relay { id: original_id, session };
        let Ok(id) = state.register(pending) else { return };
        message.insert("id".into(), id.into());
        message.insert("sessionId".into(), target.into());
        let _ = self.out.send(Value::Object(message).to_string());
    }

    /// 释放客户端的会话。它设置的请求拦截、断点等随之失效。
    pub async fn release(&self) {
        let root = {
            let mut state = lock(&self.state);
            let RelaySlot::Active(client) = std::mem::replace(&mut state.relay, RelaySlot::Busy)
            else {
                return;
            };
            state.pending.retain(|_, p| matches!(p, Pending::Call(_)));
            client.root
        };
        let _ = self.call("Target.detachFromTarget", json!({"sessionId": root})).await;
        lock(&self.state).relay = RelaySlot::Free;
    }
}

impl State {
    fn register(&mut self, pending: Pending) -> Result<u64> {
        if self.closed {
            return Err(Error::Browser("浏览器已断开".into()));
        }
        self.next_id += 1;
        self.pending.insert(self.next_id, pending);
        Ok(self.next_id)
    }

    /// 处理浏览器发来的一条消息。有返回值时要发给浏览器。
    fn receive(&mut self, mut message: Value) -> Option<Value> {
        if let Some(id) = message["id"].as_u64() {
            match self.pending.remove(&id) {
                Some(Pending::Call(sender)) => {
                    let _ = sender.send(message);
                }
                Some(Pending::Relay { id, session }) => {
                    let RelaySlot::Active(client) = &self.relay else { return None };
                    message["id"] = id;
                    client.deliver(message, session);
                }
                None => {}
            }
            return None;
        }
        let RelaySlot::Active(client) = &mut self.relay else { return None };
        let session = message["sessionId"].as_str()?.to_string();
        let is_root = session == client.root;
        if !is_root && !client.sessions.contains(&session) {
            return None;
        }
        let mut command = None;
        if let Some(child) = message["params"]["sessionId"].as_str() {
            match message["method"].as_str() {
                Some("Target.attachedToTarget") => {
                    client.sessions.insert(child.to_string());
                    // 脚本从这时起能操作这个页面，让 navigator.webdriver 如实为 true。
                    // 会话结束后自动失效。编号没有登记，回复会被忽略。
                    let kind = message["params"]["targetInfo"]["type"].as_str();
                    if matches!(kind, Some("page" | "iframe")) {
                        self.next_id += 1;
                        command = Some(json!({
                            "id": self.next_id,
                            "method": "Emulation.setAutomationOverride",
                            "params": {"enabled": true},
                            "sessionId": child,
                        }));
                    }
                }
                Some("Target.detachedFromTarget") => {
                    client.sessions.remove(child);
                }
                _ => {}
            }
        }
        client.deliver(message, (!is_root).then_some(session));
        command
    }
}

impl Client {
    fn deliver(&self, mut message: Value, session: Option<String>) {
        let Some(object) = message.as_object_mut() else { return };
        match session {
            Some(session) => object.insert("sessionId".into(), session.into()),
            None => object.remove("sessionId"),
        };
        let _ = self.out.send(message.to_string());
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{DuplexStream, ReadHalf, WriteHalf, split};

    struct Browser {
        reader: BufReader<ReadHalf<DuplexStream>>,
        writer: WriteHalf<DuplexStream>,
    }

    impl Browser {
        async fn next(&mut self) -> Value {
            let mut buffer = vec![];
            self.reader.read_until(0, &mut buffer).await.unwrap();
            buffer.pop();
            serde_json::from_slice(&buffer).unwrap()
        }

        async fn send(&mut self, message: Value) {
            self.writer.write_all(format!("{message}\0").as_bytes()).await.unwrap();
        }

        async fn answer(&mut self, method: &str, result: Value) {
            let request = self.next().await;
            assert_eq!(request["method"], method);
            self.send(json!({"id": request["id"], "result": result})).await;
        }
    }

    fn connect() -> (Cdp, Browser) {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (reader, writer) = split(ours);
        let (their_reader, their_writer) = split(theirs);
        let browser = Browser { reader: BufReader::new(their_reader), writer: their_writer };
        (Cdp::new(reader, writer), browser)
    }

    async fn attached() -> (Cdp, Browser, mpsc::UnboundedReceiver<String>) {
        let (cdp, mut browser) = connect();
        let (receiver, ()) = tokio::join!(
            cdp.attach(),
            browser.answer("Target.attachToBrowserTarget", json!({"sessionId": "ROOT"}))
        );
        (cdp, browser, receiver.unwrap())
    }

    async fn recv(receiver: &mut mpsc::UnboundedReceiver<String>) -> Value {
        serde_json::from_str(&receiver.recv().await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn relay_rewrites_ids_and_hides_its_session() {
        let (cdp, mut browser, mut client) = attached().await;
        cdp.forward(r#"{"method":"没有编号，应忽略"}"#);
        cdp.forward(r#"{"id":1,"method":"Browser.getVersion"}"#);
        let request = browser.next().await;
        assert_eq!(request["sessionId"], "ROOT");
        assert_ne!(request["id"], 1);
        browser.send(json!({"id": request["id"], "result": {}, "sessionId": "ROOT"})).await;
        assert_eq!(recv(&mut client).await, json!({"id": 1, "result": {}}));
    }

    #[tokio::test]
    async fn relay_only_sees_events_of_its_own_sessions() {
        let (_cdp, mut browser, mut client) = attached().await;
        browser.send(json!({"method": "Page.other", "sessionId": "STRANGER"})).await;
        browser.send(json!({"method": "Target.targetCreated", "params": {}})).await;
        let attach = json!({"method": "Target.attachedToTarget", "sessionId": "ROOT",
                            "params": {"sessionId": "PAGE"}});
        browser.send(attach).await;
        browser.send(json!({"method": "Page.loaded", "sessionId": "PAGE"})).await;
        assert_eq!(recv(&mut client).await["method"], "Target.attachedToTarget");
        let event = json!({"method": "Page.loaded", "sessionId": "PAGE"});
        assert_eq!(recv(&mut client).await, event);
    }

    #[tokio::test]
    async fn pages_a_client_attaches_to_are_marked_as_automated() {
        let (cdp, mut browser, mut client) = attached().await;
        let attach = |session: &str, kind: &str| {
            json!({"method": "Target.attachedToTarget", "sessionId": "ROOT",
                   "params": {"sessionId": session, "targetInfo": {"type": kind}}})
        };
        browser.send(attach("WORKER", "worker")).await;
        browser.send(attach("PAGE", "page")).await;
        browser.send(attach("FRAME", "iframe")).await;
        for kind in ["worker", "page", "iframe"] {
            let event = recv(&mut client).await;
            assert_eq!(event["params"]["targetInfo"]["type"], kind);
        }
        // 客户端收到通知后才可能让页面继续运行，它的请求必须排在标记后面。
        cdp.forward(r#"{"id":1,"method":"Runtime.runIfWaitingForDebugger","sessionId":"PAGE"}"#);
        for session in ["PAGE", "FRAME"] {
            let mark = browser.next().await;
            assert_eq!(mark["method"], "Emulation.setAutomationOverride");
            assert_eq!(mark["params"], json!({"enabled": true}));
            assert_eq!(mark["sessionId"], session);
            browser.send(json!({"id": mark["id"], "result": {}, "sessionId": session})).await;
        }
        // 标记的回复不会发给客户端。
        let request = browser.next().await;
        assert_eq!(request["method"], "Runtime.runIfWaitingForDebugger");
        browser.send(json!({"id": request["id"], "result": {}, "sessionId": "PAGE"})).await;
        assert_eq!(recv(&mut client).await["id"], 1);
    }

    #[tokio::test]
    async fn dropping_the_connection_closes_the_pipe() {
        // 和真实情况一样，收发是两条管道。
        let (reader, _their_writer) = tokio::io::duplex(1024);
        let (writer, mut their_reader) = tokio::io::duplex(1024);
        drop(Cdp::new(reader, writer));
        let read = tokio::io::AsyncReadExt::read_u8(&mut their_reader);
        let error = timeout(Duration::from_secs(1), read).await.unwrap().unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof);
    }

    #[tokio::test]
    async fn one_client_at_a_time_and_release_frees_the_slot() {
        let (cdp, mut browser, _client) = attached().await;
        assert_eq!(cdp.attach().await.unwrap_err().code(), "conflict");
        tokio::join!(cdp.release(), browser.answer("Target.detachFromTarget", json!({})));
        let (again, ()) = tokio::join!(
            cdp.attach(),
            browser.answer("Target.attachToBrowserTarget", json!({"sessionId": "ROOT2"}))
        );
        again.unwrap();
    }

    #[tokio::test]
    async fn closing_the_pipe_fails_calls_and_ends_the_client() {
        let (cdp, browser, mut client) = attached().await;
        drop(browser);
        assert!(client.recv().await.is_none());
        assert_eq!(cdp.call("Browser.getVersion", json!({})).await.unwrap_err().code(), "browser");
    }
}
