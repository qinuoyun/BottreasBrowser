//! 跨窗口群控同步（基于 DOM 元素选择器）、一键窗口平铺排列、批量打开网址与 Cookie 导入导出。
//!
//! 全部基于 CDP 协议实现，天然跨 macOS / Windows / Linux 无平台差异。

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cdp::Cdp;
use crate::{Error, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TileOptions {
    #[serde(default = "default_screen_w")]
    pub screen_width: i32,
    #[serde(default = "default_screen_h")]
    pub screen_height: i32,
    #[serde(default)]
    pub columns: Option<usize>,
    #[serde(default)]
    pub gap: i32,
}

fn default_screen_w() -> i32 {
    1920
}
fn default_screen_h() -> i32 {
    1040
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncStatus {
    pub active: bool,
    pub master_env_id: Option<String>,
    pub follower_env_ids: Vec<String>,
    pub events_replayed: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DomSyncEvent {
    pub kind: String,
    pub selector: String,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub scroll_x: Option<f64>,
    #[serde(default)]
    pub scroll_y: Option<f64>,
}

/// 群控会话状态（由 Manager 持有）。
#[derive(Default)]
pub struct SyncController {
    inner: Mutex<Option<SyncSession>>,
}

struct SyncSession {
    master_env_id: String,
    follower_env_ids: Vec<String>,
    events_replayed: u64,
    abort: tokio::task::AbortHandle,
}

impl SyncController {
    pub fn status(&self) -> SyncStatus {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            Some(s) => SyncStatus {
                active: true,
                master_env_id: Some(s.master_env_id.clone()),
                follower_env_ids: s.follower_env_ids.clone(),
                events_replayed: s.events_replayed,
            },
            None => SyncStatus {
                active: false,
                master_env_id: None,
                follower_env_ids: vec![],
                events_replayed: 0,
            },
        }
    }

    pub fn stop(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = guard.take() {
            s.abort.abort();
        }
    }

    /// 启动基于 DOM 元素选择器的主控 → 跟随窗口群控同步。
    /// 主窗口通过定时轮询事件队列（`window.__bottreasSyncQueue`）取出点击/输入/滚动事件并重放到所有跟随窗口。
    pub async fn start(
        self: &Arc<Self>,
        master_env_id: String,
        master_cdp: Arc<Cdp>,
        followers: Vec<(String, Arc<Cdp>)>,
    ) -> Result<SyncStatus> {
        if followers.is_empty() {
            return Err(Error::Invalid("请至少选择一个正在运行的跟随环境".into()));
        }
        self.stop();

        let master_session = attach_page(&master_cdp).await?;
        let inject_js = r#"(() => {
          if (window.__bottreasSyncInstalled) { window.__bottreasSyncQueue = []; return 'already'; }
          window.__bottreasSyncInstalled = true;
          window.__bottreasSyncQueue = [];
          function buildSelector(el) {
            if (!el || el.nodeType !== 1) return '';
            if (el.id) return '#' + CSS.escape(el.id);
            const testId = el.getAttribute('data-testid');
            if (testId) return `[data-testid="${CSS.escape(testId)}"]`;
            const name = el.getAttribute('name');
            if (name) return `${el.tagName.toLowerCase()}[name="${CSS.escape(name)}"]`;
            const parts = [];
            let cur = el;
            while (cur && cur.nodeType === 1 && parts.length < 6) {
              let seg = cur.tagName.toLowerCase();
              const parent = cur.parentElement;
              if (parent) {
                const same = Array.from(parent.children).filter(c => c.tagName === cur.tagName);
                if (same.length > 1) {
                  seg += `:nth-of-type(${same.indexOf(cur) + 1})`;
                }
              }
              parts.unshift(seg);
              cur = parent;
            }
            return parts.join(' > ');
          }
          document.addEventListener('click', (e) => {
            const sel = buildSelector(e.target);
            if (sel) window.__bottreasSyncQueue.push({ kind: 'click', selector: sel });
          }, true);
          document.addEventListener('input', (e) => {
            const sel = buildSelector(e.target);
            if (sel && 'value' in e.target) {
              window.__bottreasSyncQueue.push({ kind: 'input', selector: sel, value: String(e.target.value) });
            }
          }, true);
          let scrollTimer = null;
          window.addEventListener('scroll', () => {
            clearTimeout(scrollTimer);
            scrollTimer = setTimeout(() => {
              window.__bottreasSyncQueue.push({ kind: 'scroll', selector: '', scroll_x: window.scrollX, scroll_y: window.scrollY });
            }, 80);
          }, true);
          return 'installed';
        })()"#;

        let _ = master_cdp
            .call_session(&master_session, "Runtime.evaluate", json!({ "expression": inject_js }))
            .await?;

        let follower_ids: Vec<String> = followers.iter().map(|(id, _)| id.clone()).collect();
        let ctrl = self.clone();
        let handle = tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_millis(120));
            loop {
                interval.tick().await;
                let drained = master_cdp
                    .call_session(
                        &master_session,
                        "Runtime.evaluate",
                        json!({
                            "expression": "JSON.stringify((window.__bottreasSyncQueue || []).splice(0, 50))",
                            "returnByValue": true,
                        }),
                    )
                    .await;
                let Ok(val) = drained else { break };
                let Some(raw) = val["result"]["value"].as_str() else { continue };
                let Ok(events) = serde_json::from_str::<Vec<DomSyncEvent>>(raw) else { continue };
                if events.is_empty() {
                    continue;
                }
                let mut replayed = 0_u64;
                for ev in &events {
                    let script = replay_script(ev);
                    for (_, f_cdp) in &followers {
                        if let Ok(fsid) = attach_page(f_cdp).await {
                            let _ = f_cdp
                                .call_session(
                                    &fsid,
                                    "Runtime.evaluate",
                                    json!({ "expression": script }),
                                )
                                .await;
                            let _ = f_cdp
                                .call("Target.detachFromTarget", json!({ "sessionId": fsid }))
                                .await;
                            replayed += 1;
                        }
                    }
                }
                if let Some(s) = ctrl.inner.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                    s.events_replayed += replayed;
                }
            }
        });

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(SyncSession {
            master_env_id,
            follower_env_ids: follower_ids,
            events_replayed: 0,
            abort: handle.abort_handle(),
        });
        drop(guard);
        Ok(self.status())
    }
}

fn replay_script(ev: &DomSyncEvent) -> String {
    match ev.kind.as_str() {
        "click" => format!(
            "(() => {{ const el = document.querySelector({}); if (el) el.click(); }})()",
            serde_json::to_string(&ev.selector).unwrap_or_else(|_| "\"\"".into())
        ),
        "input" => format!(
            "(() => {{ const el = document.querySelector({}); if (el && 'value' in el) {{ el.value = {}; el.dispatchEvent(new Event('input', {{ bubbles: true }})); el.dispatchEvent(new Event('change', {{ bubbles: true }})); }} }})()",
            serde_json::to_string(&ev.selector).unwrap_or_else(|_| "\"\"".into()),
            serde_json::to_string(ev.value.as_deref().unwrap_or(""))
                .unwrap_or_else(|_| "\"\"".into())
        ),
        "scroll" => format!(
            "window.scrollTo({}, {})",
            ev.scroll_x.unwrap_or(0.0),
            ev.scroll_y.unwrap_or(0.0)
        ),
        _ => String::new(),
    }
}

/// 一键平铺排列所有运行中的浏览器窗口（跨 macOS / Windows / Linux）。
pub async fn tile_windows(cdps: &[Arc<Cdp>], opts: &TileOptions) -> Result<usize> {
    let total = cdps.len();
    if total == 0 {
        return Ok(0);
    }
    let cols = opts
        .columns
        .filter(|&c| c > 0)
        .unwrap_or_else(|| (total as f64).sqrt().ceil() as usize)
        .max(1);
    let rows = total.div_ceil(cols).max(1);
    let gap = opts.gap.max(0);
    let cell_w = ((opts.screen_width - gap * (cols as i32 + 1)) / cols as i32).max(320);
    let cell_h = ((opts.screen_height - gap * (rows as i32 + 1)) / rows as i32).max(240);

    let mut tiled = 0;
    for (idx, cdp) in cdps.iter().enumerate() {
        let col = (idx % cols) as i32;
        let row = (idx / cols) as i32;
        let left = gap + col * (cell_w + gap);
        let top = gap + row * (cell_h + gap);

        let Ok(win) = cdp.call("Browser.getWindowForTarget", json!({})).await else { continue };
        let Some(window_id) = win["windowId"].as_i64() else { continue };
        let _ = cdp
            .call(
                "Browser.setWindowBounds",
                json!({
                    "windowId": window_id,
                    "bounds": {
                        "windowState": "normal",
                        "left": left,
                        "top": top,
                        "width": cell_w,
                        "height": cell_h,
                    }
                }),
            )
            .await;
        tiled += 1;
    }
    Ok(tiled)
}

/// 多窗口同时打开（或跳转到）指定网址。
pub async fn broadcast_open_url(cdps: &[Arc<Cdp>], url: &str) -> Result<usize> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(Error::Invalid("网址必须以 http:// 或 https:// 开头".into()));
    }
    let mut opened = 0;
    for cdp in cdps {
        if cdp.call("Target.createTarget", json!({ "url": url })).await.is_ok() {
            opened += 1;
        }
    }
    Ok(opened)
}

/// 导出运行中环境的全部 Cookie（JSON 数组，兼容 EditThisCookie / Playwright 格式）。
pub async fn export_cookies(cdp: &Cdp) -> Result<Vec<Value>> {
    let sid = attach_page(cdp).await?;
    let res = cdp.call_session(&sid, "Network.getAllCookies", json!({})).await;
    let _ = cdp.call("Target.detachFromTarget", json!({ "sessionId": sid })).await;
    let val = res?;
    Ok(val["cookies"].as_array().cloned().unwrap_or_default())
}

/// 向运行中环境批量导入 Cookie（JSON 数组）。
pub async fn import_cookies(cdp: &Cdp, cookies: &[Value]) -> Result<usize> {
    if cookies.is_empty() {
        return Ok(0);
    }
    let sid = attach_page(cdp).await?;
    let res = cdp.call_session(&sid, "Network.setCookies", json!({ "cookies": cookies })).await;
    let _ = cdp.call("Target.detachFromTarget", json!({ "sessionId": sid })).await;
    res?;
    Ok(cookies.len())
}

async fn attach_page(cdp: &Cdp) -> Result<String> {
    let targets = cdp.call("Target.getTargets", json!({})).await?;
    let page = targets["targetInfos"]
        .as_array()
        .and_then(|arr| arr.iter().find(|t| t["type"].as_str() == Some("page")))
        .and_then(|t| t["targetId"].as_str())
        .ok_or_else(|| Error::Browser("当前环境没有打开的网页标签".into()))?;
    let attached =
        cdp.call("Target.attachToTarget", json!({ "targetId": page, "flatten": true })).await?;
    attached["sessionId"]
        .as_str()
        .map(String::from)
        .ok_or_else(|| Error::Browser("无法附加到网页目标".into()))
}
