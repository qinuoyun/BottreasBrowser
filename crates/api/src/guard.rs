use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use subtle::ConstantTimeEq;

use crate::Api;
use crate::error::ApiError;

pub fn same(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

/// 挡住网页：浏览器发起的跨站请求带 `Origin`，DNS 重绑定的请求 `Host` 不是本机。
pub async fn local_only(
    State(api): State<Api>,
    headers: HeaderMap,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let local = ["127.0.0.1", "localhost"].iter().any(|h| host == format!("{h}:{}", api.port));
    if !local || headers.contains_key(header::ORIGIN) {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "forbidden", "只接受本机程序的请求"));
    }
    Ok(next.run(request).await)
}

pub async fn require_token(
    State(api): State<Api>,
    headers: HeaderMap,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let given = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .unwrap_or("");
    if !same(given, &api.token.read().unwrap()) {
        return Err(ApiError::new(StatusCode::UNAUTHORIZED, "unauthorized", "令牌不正确"));
    }
    Ok(next.run(request).await)
}
