//! 本地 RPA 流程编辑、执行（基于 CDP 无痕指令）与定时调度。

use std::time::Duration;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::cdp::Cdp;
use crate::store::{Store, now_ms};
use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RpaStep {
    Navigate {
        url: String,
    },
    Click {
        selector: String,
    },
    Type {
        selector: String,
        text: String,
        #[serde(default)]
        clear: bool,
    },
    Wait {
        ms: u64,
    },
    Scroll {
        x: i32,
        y: i32,
    },
    Extract {
        selector: String,
        #[serde(default)]
        attribute: Option<String>,
    },
    Screenshot,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RpaFlow {
    pub id: String,
    pub name: String,
    pub description: String,
    pub steps: Vec<RpaStep>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RpaFlowInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub steps: Vec<RpaStep>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RpaSchedule {
    pub id: String,
    pub flow_id: String,
    pub env_ids: Vec<String>,
    pub interval_secs: u64,
    pub enabled: bool,
    pub last_run_at: Option<i64>,
    pub last_status: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RpaScheduleInput {
    pub flow_id: String,
    pub env_ids: Vec<String>,
    pub interval_secs: u64,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
pub struct RpaStepLog {
    pub step_index: usize,
    pub action: String,
    pub ok: bool,
    pub output: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RpaRunReport {
    pub flow_id: String,
    pub env_id: String,
    pub ok: bool,
    pub logs: Vec<RpaStepLog>,
}

pub fn list_flows(store: &Store) -> Result<Vec<RpaFlow>> {
    store.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, name, description, steps_json, created_at, updated_at \
             FROM rpa_flows ORDER BY updated_at DESC, id",
        )?;
        let rows = stmt.query_map([], |r| {
            let steps_json: String = r.get(3)?;
            let steps = serde_json::from_str::<Vec<RpaStep>>(&steps_json).unwrap_or_default();
            Ok(RpaFlow {
                id: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
                steps,
                created_at: r.get(4)?,
                updated_at: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

pub fn save_flow(store: &Store, id: Option<&str>, input: &RpaFlowInput) -> Result<RpaFlow> {
    if input.name.trim().is_empty() {
        return Err(Error::Invalid("RPA 流程名称不能为空".into()));
    }
    if input.steps.is_empty() {
        return Err(Error::Invalid("RPA 流程至少需要一个步骤".into()));
    }
    let steps_json =
        serde_json::to_string(&input.steps).map_err(|e| Error::Invalid(e.to_string()))?;
    let now = now_ms();
    let flow_id = match id {
        Some(existing) => {
            let changed = store.with_conn(|conn| {
                Ok(conn.execute(
                    "UPDATE rpa_flows SET name = ?2, description = ?3, steps_json = ?4, updated_at = ?5 WHERE id = ?1",
                    params![existing, input.name.trim(), input.description.trim(), steps_json, now],
                )?)
            })?;
            if changed == 0 {
                return Err(Error::NotFound("RPA 流程"));
            }
            existing.to_string()
        }
        None => {
            let new_id = Uuid::new_v4().to_string();
            store.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO rpa_flows (id, name, description, steps_json, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![new_id, input.name.trim(), input.description.trim(), steps_json, now, now],
                )?;
                Ok(())
            })?;
            new_id
        }
    };
    list_flows(store)?.into_iter().find(|f| f.id == flow_id).ok_or(Error::NotFound("RPA 流程"))
}

pub fn delete_flow(store: &Store, id: &str) -> Result<()> {
    let changed =
        store.with_conn(|conn| Ok(conn.execute("DELETE FROM rpa_flows WHERE id = ?1", [id])?))?;
    if changed == 0 {
        return Err(Error::NotFound("RPA 流程"));
    }
    Ok(())
}

pub fn list_schedules(store: &Store) -> Result<Vec<RpaSchedule>> {
    store.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, flow_id, env_ids_json, interval_secs, enabled, last_run_at, last_status, created_at \
             FROM rpa_schedules ORDER BY created_at DESC, id",
        )?;
        let rows = stmt.query_map([], |r| {
            let env_ids_json: String = r.get(2)?;
            Ok(RpaSchedule {
                id: r.get(0)?,
                flow_id: r.get(1)?,
                env_ids: serde_json::from_str(&env_ids_json).unwrap_or_default(),
                interval_secs: r.get::<_, i64>(3)?.max(10) as u64,
                enabled: r.get::<_, i32>(4)? != 0,
                last_run_at: r.get(5)?,
                last_status: r.get(6)?,
                created_at: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

pub fn create_schedule(store: &Store, input: &RpaScheduleInput) -> Result<RpaSchedule> {
    if input.interval_secs < 10 {
        return Err(Error::Invalid("定时任务最小间隔为 10 秒".into()));
    }
    if input.env_ids.is_empty() {
        return Err(Error::Invalid("请至少选择一个执行环境".into()));
    }
    let id = Uuid::new_v4().to_string();
    let now = now_ms();
    let env_ids_json = serde_json::to_string(&input.env_ids).unwrap_or_else(|_| "[]".into());
    store.with_conn(|conn| {
        conn.execute(
            "INSERT INTO rpa_schedules (id, flow_id, env_ids_json, interval_secs, enabled, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                input.flow_id,
                env_ids_json,
                input.interval_secs as i64,
                i32::from(input.enabled),
                now,
            ],
        )?;
        Ok(())
    })?;
    list_schedules(store)?.into_iter().find(|s| s.id == id).ok_or(Error::NotFound("RPA 定时任务"))
}

pub fn set_schedule_enabled(store: &Store, id: &str, enabled: bool) -> Result<()> {
    let changed = store.with_conn(|conn| {
        Ok(conn.execute(
            "UPDATE rpa_schedules SET enabled = ?2 WHERE id = ?1",
            params![id, i32::from(enabled)],
        )?)
    })?;
    if changed == 0 {
        return Err(Error::NotFound("RPA 定时任务"));
    }
    Ok(())
}

pub fn delete_schedule(store: &Store, id: &str) -> Result<()> {
    let changed = store
        .with_conn(|conn| Ok(conn.execute("DELETE FROM rpa_schedules WHERE id = ?1", [id])?))?;
    if changed == 0 {
        return Err(Error::NotFound("RPA 定时任务"));
    }
    Ok(())
}

pub fn record_schedule_run(store: &Store, id: &str, status: &str) -> Result<()> {
    store.with_conn(|conn| {
        conn.execute(
            "UPDATE rpa_schedules SET last_run_at = ?2, last_status = ?3 WHERE id = ?1",
            params![id, now_ms(), status],
        )?;
        Ok(())
    })
}

/// 在已运行环境的当前活动页面上顺序执行 RPA 步骤。
pub async fn run_steps_on_cdp(
    cdp: &Cdp,
    flow_id: &str,
    env_id: &str,
    steps: &[RpaStep],
) -> Result<RpaRunReport> {
    let session_id = attach_first_page(cdp).await?;
    let mut logs = Vec::with_capacity(steps.len());
    let mut all_ok = true;

    for (idx, step) in steps.iter().enumerate() {
        let (action, result) = match step {
            RpaStep::Navigate { url } => {
                let res = cdp
                    .call_session(&session_id, "Page.navigate", json!({ "url": url }))
                    .await
                    .map(|_| Some(url.clone()));
                ("navigate", res)
            }
            RpaStep::Wait { ms } => {
                tokio::time::sleep(Duration::from_millis((*ms).min(60_000))).await;
                ("wait", Ok(Some(format!("{ms}ms"))))
            }
            RpaStep::Click { selector } => {
                let expr = format!(
                    "(() => {{ const el = document.querySelector({}); if (!el) throw new Error('未找到元素'); el.click(); return 'clicked'; }})()",
                    serde_json::to_string(selector).unwrap_or_else(|_| "\"\"".into())
                );
                ("click", eval_string(cdp, &session_id, &expr).await)
            }
            RpaStep::Type { selector, text, clear } => {
                let expr = format!(
                    "(() => {{ const el = document.querySelector({}); if (!el) throw new Error('未找到元素'); el.focus(); if ({}) el.value = ''; el.value = (el.value || '') + {}; el.dispatchEvent(new Event('input', {{ bubbles: true }})); el.dispatchEvent(new Event('change', {{ bubbles: true }})); return 'typed'; }})()",
                    serde_json::to_string(selector).unwrap_or_else(|_| "\"\"".into()),
                    if *clear { "true" } else { "false" },
                    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into())
                );
                ("type", eval_string(cdp, &session_id, &expr).await)
            }
            RpaStep::Scroll { x, y } => {
                let expr = format!("(() => {{ window.scrollBy({x}, {y}); return 'scrolled'; }})()");
                ("scroll", eval_string(cdp, &session_id, &expr).await)
            }
            RpaStep::Extract { selector, attribute } => {
                let attr_js = match attribute {
                    Some(a) => format!(
                        "el.getAttribute({})",
                        serde_json::to_string(a).unwrap_or_else(|_| "\"\"".into())
                    ),
                    None => "(el.innerText || el.textContent || '').trim()".into(),
                };
                let expr = format!(
                    "(() => {{ const el = document.querySelector({}); if (!el) throw new Error('未找到元素'); return String({attr_js} ?? ''); }})()",
                    serde_json::to_string(selector).unwrap_or_else(|_| "\"\"".into())
                );
                ("extract", eval_string(cdp, &session_id, &expr).await)
            }
            RpaStep::Screenshot => {
                let res = cdp
                    .call_session(&session_id, "Page.captureScreenshot", json!({ "format": "png" }))
                    .await
                    .map(|v| {
                        v["data"].as_str().map(|b64| format!("png:{}bytes", b64.len() * 3 / 4))
                    });
                ("screenshot", res)
            }
        };

        match result {
            Ok(out) => logs.push(RpaStepLog {
                step_index: idx,
                action: action.into(),
                ok: true,
                output: out,
            }),
            Err(err) => {
                all_ok = false;
                logs.push(RpaStepLog {
                    step_index: idx,
                    action: action.into(),
                    ok: false,
                    output: Some(err.to_string()),
                });
                break;
            }
        }
    }

    let _ = cdp.call("Target.detachFromTarget", json!({ "sessionId": session_id })).await;
    Ok(RpaRunReport { flow_id: flow_id.into(), env_id: env_id.into(), ok: all_ok, logs })
}

async fn attach_first_page(cdp: &Cdp) -> Result<String> {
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

async fn eval_string(cdp: &Cdp, session_id: &str, expression: &str) -> Result<Option<String>> {
    let v: Value = cdp
        .call_session(
            session_id,
            "Runtime.evaluate",
            json!({
                "expression": expression,
                "returnByValue": true,
                "awaitPromise": true,
            }),
        )
        .await?;
    if let Some(exc) = v.get("exceptionDetails") {
        let msg = exc["exception"]["description"]
            .as_str()
            .or_else(|| exc["text"].as_str())
            .unwrap_or("脚本执行异常");
        return Err(Error::Browser(msg.into()));
    }
    Ok(v["result"]["value"].as_str().map(String::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flow_and_schedule_crud() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("test.db")).unwrap();
        let flow = save_flow(
            &store,
            None,
            &RpaFlowInput {
                name: "每日签到".into(),
                description: "打开首页并提取标题".into(),
                steps: vec![
                    RpaStep::Navigate { url: "https://example.com".into() },
                    RpaStep::Wait { ms: 500 },
                    RpaStep::Extract { selector: "h1".into(), attribute: None },
                ],
            },
        )
        .unwrap();
        assert_eq!(flow.steps.len(), 3);

        let sched = create_schedule(
            &store,
            &RpaScheduleInput {
                flow_id: flow.id.clone(),
                env_ids: vec!["env-1".into()],
                interval_secs: 60,
                enabled: true,
            },
        )
        .unwrap();
        assert!(sched.enabled);
        record_schedule_run(&store, &sched.id, "ok").unwrap();
        let list = list_schedules(&store).unwrap();
        assert_eq!(list[0].last_status.as_deref(), Some("ok"));
    }
}
