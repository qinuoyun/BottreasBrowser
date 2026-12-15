use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use bottreas_core::cdp::Cdp;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::sync::mpsc::UnboundedReceiver;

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
    let messages = cdp.attach().await?;
    let failed = cdp.clone();
    Ok(upgrade
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_failed_upgrade(move |_| {
            tokio::spawn(async move { failed.release().await });
        })
        .on_upgrade(move |socket| run(socket, cdp, messages)))
}

async fn run(socket: WebSocket, cdp: Arc<Cdp>, mut messages: UnboundedReceiver<String>) {
    let (mut sink, mut stream) = socket.split();
    loop {
        tokio::select! {
            message = messages.recv() => match message {
                Some(text) => if sink.send(Message::Text(text.into())).await.is_err() { break },
                // 浏览器退出了。
                None => break,
            },
            message = stream.next() => match message {
                Some(Ok(Message::Text(text))) => cdp.forward(&text),
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
        }
    }
    let _ = sink.close().await;
    cdp.release().await;
}
