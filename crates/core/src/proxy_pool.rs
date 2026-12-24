//! 代理池进阶能力：代理商 API 提取链接入池、到期提醒与批量自动分配。

use std::time::Duration;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::model::{Proxy, ProxyInput, Scheme};
use crate::secrets::SecretStore;
use crate::store::{Store, now_ms};
use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProxySubscription {
    pub id: String,
    pub name: String,
    pub url: String,
    pub default_scheme: Scheme,
    pub last_fetched_at: Option<i64>,
    pub last_count: usize,
    pub created_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProxySubscriptionInput {
    pub name: String,
    pub url: String,
    #[serde(default = "default_scheme")]
    pub default_scheme: Scheme,
}

fn default_scheme() -> Scheme {
    Scheme::Http
}

#[derive(Debug, Clone, Serialize)]
pub struct SubscriptionPullResult {
    pub imported: usize,
    pub skipped: usize,
    pub proxies: Vec<Proxy>,
}

pub fn list_subscriptions(store: &Store) -> Result<Vec<ProxySubscription>> {
    store.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, name, url, default_scheme, last_fetched_at, last_count, created_at \
             FROM proxy_subscriptions ORDER BY created_at DESC, id",
        )?;
        let rows = stmt.query_map([], |r| {
            let scheme_str: String = r.get(3)?;
            Ok(ProxySubscription {
                id: r.get(0)?,
                name: r.get(1)?,
                url: r.get(2)?,
                default_scheme: Scheme::parse(&scheme_str).unwrap_or(Scheme::Http),
                last_fetched_at: r.get(4)?,
                last_count: r.get::<_, i64>(5)?.max(0) as usize,
                created_at: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

pub fn create_subscription(
    store: &Store,
    input: &ProxySubscriptionInput,
) -> Result<ProxySubscription> {
    if input.name.trim().is_empty() {
        return Err(Error::Invalid("提取链接名称不能为空".into()));
    }
    let parsed = reqwest::Url::parse(input.url.trim())
        .map_err(|_| Error::Invalid("代理商提取链接格式不正确".into()))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(Error::Invalid("提取链接只支持 http 和 https".into()));
    }
    let sub = ProxySubscription {
        id: Uuid::new_v4().to_string(),
        name: input.name.trim().into(),
        url: input.url.trim().into(),
        default_scheme: input.default_scheme,
        last_fetched_at: None,
        last_count: 0,
        created_at: now_ms(),
    };
    store.with_conn(|conn| {
        conn.execute(
            "INSERT INTO proxy_subscriptions (id, name, url, default_scheme, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![sub.id, sub.name, sub.url, sub.default_scheme.as_str(), sub.created_at],
        )?;
        Ok(())
    })?;
    Ok(sub)
}

pub fn delete_subscription(store: &Store, id: &str) -> Result<()> {
    let changed = store.with_conn(|conn| {
        Ok(conn.execute("DELETE FROM proxy_subscriptions WHERE id = ?1", [id])?)
    })?;
    if changed == 0 {
        return Err(Error::NotFound("代理订阅"));
    }
    Ok(())
}

/// 解析代理商 API 返回的文本或 JSON 列表，支持：
/// - `socks5://user:pass@1.2.3.4:1080` / `http://1.2.3.4:8080`
/// - `1.2.3.4:8080:user:pass` / `1.2.3.4:8080`
/// - JSON 数组 `[{"host":"...","port":8080,"username":"...","password":"...","scheme":"socks5"}]`
/// - 常见包裹 JSON `{"data":[...]}` / `{"list":[...]}`
pub fn parse_proxy_lines(body: &str, prefix: &str, default_scheme: Scheme) -> Vec<ProxyInput> {
    let trimmed = body.trim();
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
    {
        let arr = val
            .as_array()
            .or_else(|| val.get("data").and_then(|v| v.as_array()))
            .or_else(|| val.get("list").and_then(|v| v.as_array()))
            .or_else(|| val.get("proxies").and_then(|v| v.as_array()));
        if let Some(items) = arr {
            let mut out = Vec::new();
            for (idx, item) in items.iter().enumerate() {
                if let Some(s) = item.as_str() {
                    if let Some(p) =
                        parse_single_line(s, &format!("{prefix}-{}", idx + 1), default_scheme)
                    {
                        out.push(p);
                    }
                    continue;
                }
                let host = item
                    .get("host")
                    .or_else(|| item.get("ip"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                let port = item
                    .get("port")
                    .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                    .and_then(|p| u16::try_from(p).ok())
                    .unwrap_or(0);
                if host.is_empty() || port == 0 {
                    continue;
                }
                let scheme = item
                    .get("scheme")
                    .or_else(|| item.get("protocol"))
                    .and_then(|v| v.as_str())
                    .and_then(|s| Scheme::parse(&s.to_ascii_lowercase()))
                    .unwrap_or(default_scheme);
                let username = item
                    .get("username")
                    .or_else(|| item.get("user"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                let password = item
                    .get("password")
                    .or_else(|| item.get("pass"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                let expires_at = item.get("expires_at").and_then(|v| v.as_i64());
                let name = item
                    .get("name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .unwrap_or_else(|| format!("{prefix}-{}", idx + 1));
                let candidate = ProxyInput {
                    name,
                    scheme,
                    host: host.into(),
                    port,
                    username,
                    password,
                    expires_at,
                };
                if candidate.validate().is_ok() {
                    out.push(candidate);
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
    }

    let mut out = Vec::new();
    for (idx, line) in body.lines().enumerate() {
        let s = line.trim();
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        if let Some(p) = parse_single_line(s, &format!("{prefix}-{}", idx + 1), default_scheme) {
            out.push(p);
        }
    }
    out
}

fn parse_single_line(line: &str, name: &str, default_scheme: Scheme) -> Option<ProxyInput> {
    if line.contains("://") {
        let url = reqwest::Url::parse(line).ok()?;
        let scheme = Scheme::parse(url.scheme())?;
        let host = url.host_str()?.to_string();
        let port = url.port_or_known_default()?;
        let username = (!url.username().is_empty()).then(|| url.username().to_string());
        let password = url.password().map(String::from);
        let p = ProxyInput {
            name: name.into(),
            scheme,
            host,
            port,
            username,
            password,
            expires_at: None,
        };
        return p.validate().ok().map(|()| p);
    }

    let parts: Vec<&str> = line.split(':').collect();
    let (host, port_str, username, password) = match parts.as_slice() {
        [h, p] => (*h, *p, None, None),
        [h, p, u, pw] => (*h, *p, Some((*u).to_string()), Some((*pw).to_string())),
        _ => return None,
    };
    let port: u16 = port_str.trim().parse().ok()?;
    let p = ProxyInput {
        name: name.into(),
        scheme: default_scheme,
        host: host.trim().into(),
        port,
        username: username.filter(|s| !s.is_empty()),
        password: password.filter(|s| !s.is_empty()),
        expires_at: None,
    };
    p.validate().ok().map(|()| p)
}

/// 从代理商提取链接拉取最新代理并去重入池。
pub async fn pull_subscription(
    store: &Store,
    secrets: &dyn SecretStore,
    subscription_id: &str,
) -> Result<SubscriptionPullResult> {
    let subs = list_subscriptions(store)?;
    let sub =
        subs.into_iter().find(|s| s.id == subscription_id).ok_or(Error::NotFound("代理订阅"))?;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .no_proxy()
        .build()
        .map_err(|e| Error::Invalid(e.to_string()))?;
    let body = client
        .get(&sub.url)
        .send()
        .await
        .map_err(|e| Error::Invalid(format!("拉取代理提取链接失败：{e}")))?
        .error_for_status()
        .map_err(|e| Error::Invalid(format!("代理商接口返回错误：{e}")))?
        .text()
        .await
        .map_err(|e| Error::Invalid(format!("读取响应失败：{e}")))?;

    let parsed = parse_proxy_lines(&body, &sub.name, sub.default_scheme);
    let existing = store.proxies()?;
    let mut imported = Vec::new();
    let mut skipped = 0;

    for item in parsed {
        let dup = existing.iter().any(|p| {
            p.input.scheme == item.scheme
                && p.input.host == item.host
                && p.input.port == item.port
                && p.input.username == item.username
        });
        if dup {
            skipped += 1;
            continue;
        }
        let created = store.create_proxy(&item)?;
        if let Some(pwd) = item.password.as_deref().filter(|s| !s.is_empty()) {
            secrets.set(&format!("proxy:{}", created.id), pwd)?;
        }
        imported.push(created);
    }

    let fetched_at = now_ms();
    let count = imported.len() as i64;
    store.with_conn(|conn| {
        conn.execute(
            "UPDATE proxy_subscriptions SET last_fetched_at = ?2, last_count = ?3 WHERE id = ?1",
            params![subscription_id, fetched_at, count],
        )?;
        Ok(())
    })?;

    Ok(SubscriptionPullResult { imported: imported.len(), skipped, proxies: imported })
}

/// 将代理池中未过期的代理自动分配给指定环境列表（优先使用当前绑定环境最少的代理）。
pub fn auto_assign_proxies(store: &Store, env_ids: &[String]) -> Result<usize> {
    let now = now_ms();
    let proxies: Vec<Proxy> = store
        .proxies()?
        .into_iter()
        .filter(|p| p.input.expires_at.is_none_or(|exp| exp > now))
        .collect();
    if proxies.is_empty() {
        return Err(Error::Conflict("代理池中没有可用（未过期）的代理".into()));
    }
    let all_envs = store.environments(&crate::model::EnvFilter::default())?;
    let mut usage: std::collections::HashMap<String, usize> =
        proxies.iter().map(|p| (p.id.clone(), 0)).collect();
    for env in &all_envs {
        if let Some(pid) = &env.input.proxy_id
            && let Some(cnt) = usage.get_mut(pid)
        {
            *cnt += 1;
        }
    }

    let mut assigned = 0;
    for env_id in env_ids {
        let Some((best_id, _)) = usage.iter().min_by_key(|(_, c)| **c) else { break };
        let best_id = best_id.clone();
        assigned += store.batch_set_proxy(std::slice::from_ref(env_id), Some(&best_id))?;
        if let Some(cnt) = usage.get_mut(&best_id) {
            *cnt += 1;
        }
    }
    Ok(assigned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_text_and_json_proxy_lists() {
        let txt = "socks5://u1:p1@10.0.0.1:1080\n10.0.0.2:8080:u2:p2\n10.0.0.3:3128\n";
        let list = parse_proxy_lines(txt, "pool", Scheme::Http);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].scheme, Scheme::Socks5);
        assert_eq!(list[0].username.as_deref(), Some("u1"));
        assert_eq!(list[1].port, 8080);
        assert_eq!(list[2].host, "10.0.0.3");

        let json_body =
            r#"{"data":[{"ip":"1.1.1.1","port":9000,"protocol":"socks5","user":"a","pass":"b"}]}"#;
        let list2 = parse_proxy_lines(json_body, "api", Scheme::Http);
        assert_eq!(list2.len(), 1);
        assert_eq!(list2[0].scheme, Scheme::Socks5);
        assert_eq!(list2[0].port, 9000);
    }
}
