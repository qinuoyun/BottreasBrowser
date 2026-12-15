use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::forwarder::Forwarder;
use crate::{Error, ProxyError, Result};

/// 返回 `{"ip": "...", "country": "..."}` 的服务。可在设置 `check_url` 里改。
pub const DEFAULT_CHECK_URL: &str = "https://ipinfo.io/json";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckResult {
    pub ip: String,
    pub country: Option<String>,
    pub latency_ms: u64,
}

#[derive(Deserialize)]
struct Answer {
    ip: String,
    country: Option<String>,
}

/// 走环境实际会用的那个转发端口去查出口 IP。
pub async fn check(forwarder: &Forwarder, url: &str) -> Result<CheckResult> {
    let proxy = reqwest::Proxy::all(format!("socks5h://127.0.0.1:{}", forwarder.port()))
        .map_err(|e| Error::Invalid(e.to_string()))?;
    let client = reqwest::Client::builder()
        .proxy(proxy)
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| Error::Invalid(e.to_string()))?;
    let started = Instant::now();
    let failed = |e: reqwest::Error| match forwarder.last_error() {
        Some(error) => error,
        None if e.is_timeout() => ProxyError::Timeout,
        None => ProxyError::Refused("检测服务没有返回可用的结果".into()),
    };
    let response =
        client.get(url).send().await.and_then(|r| r.error_for_status()).map_err(failed)?;
    let answer: Answer = response.json().await.map_err(failed)?;
    let latency_ms = started.elapsed().as_millis() as u64;
    Ok(CheckResult { ip: answer.ip, country: answer.country, latency_ms })
}
