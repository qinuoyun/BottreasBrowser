use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use bottreas_core::Error;
use bottreas_core::cdp::Cdp;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;

use crate::Api;
use crate::error::ApiError;
use crate::guard::same;

/// 截图、PDF 的消息可能很大。
const MAX_MESSAGE: usize = 256 * 1024 * 1024;

#[derive(Deserialize)]
pub struct Ticket {
    #[serde(default)]
    ticket: String,
}

pub async fn connect(
    State(api): State<Api>,
    Path(id): Path<String>,
    Query(query): Query<Ticket>,
    upgrade: Result<WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>,
) -> Result<Response, ApiError> {
    // 环境不存在、没运行、票据不对都是同一个回答，不透露是哪一种。
    let valid = api.manager.ticket(&id).is_some_and(|ticket| same(&ticket, &query.ticket));
    let cdp = api.manager.cdp(&id).filter(|_| valid).ok_or_else(|| {
        ApiError::new(StatusCode::UNAUTHORIZED, "unauthorized", "票据不正确或已失效")
    })?;
    let upgrade = upgrade.map_err(|_| {
        ApiError::new(StatusCode::BAD_REQUEST, "invalid", "这个地址只接受 WebSocket 连接")
    })?;
    // 放进独立任务：对方在握手途中断开时，这个函数会被直接丢弃。
    // 任务仍会做完，结果没人取就随即丢弃，名额也就还回去了。
    let session =
        tokio::spawn(Session::open(cdp)).await.map_err(|e| Error::Browser(e.to_string()))??;
    Ok(upgrade
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| run(socket, session, api.open)))
}

/// 占用着环境唯一的调试名额。无论怎样结束，丢弃它都会归还名额。
struct Session {
    cdp: Arc<Cdp>,
    messages: UnboundedReceiver<String>,
}

impl Session {
    async fn open(cdp: Arc<Cdp>) -> Result<Self, Error> {
        let messages = cdp.attach().await?;
        Ok(Self { cdp, messages })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let cdp = self.cdp.clone();
        // 运行时已经关闭的话，浏览器也会随管道断开而退出，不必归还。
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move { cdp.release().await });
        }
    }
}

async fn run(socket: WebSocket, mut session: Session, mut open: watch::Receiver<()>) {
    let (mut sink, mut stream) = socket.split();
    loop {
        tokio::select! {
            // 从不发送消息，有结果就说明 API 关闭了。
            _ = open.changed() => break,
            message = session.messages.recv() => match message {
                Some(text) => if sink.send(Message::Text(text.into())).await.is_err() { break },
                // 浏览器退出了。
                None => break,
            },
            message = stream.next() => match message {
                Some(Ok(Message::Text(text))) => session.cdp.forward(&text),
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
        }
    }
    let _ = sink.close().await;
}
