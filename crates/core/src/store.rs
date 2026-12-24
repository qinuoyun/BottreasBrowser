use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Row, params};
use uuid::Uuid;

use crate::fingerprint::FingerprintConfig;
use crate::model::{EnvFilter, EnvInput, Environment, Group, Proxy, ProxyInput, Scheme};
use crate::overview::{Overview, Values};
use crate::{Error, Result};

/// 按顺序执行，只能在末尾追加。`user_version` 记录已执行到第几个。
const MIGRATIONS: &[&str] = &[
    include_str!("schema.sql"),
    include_str!("migrations/2-overview.sql"),
    include_str!("migrations/3-fingerprint.sql"),
    include_str!("migrations/4-pillar2.sql"),
    include_str!("migrations/5-mcp.sql"),
];

const ENV_COLUMNS: &str = "id, name, color, group_id, note, proxy_id, start_url, kernel_major, \
                           created_at, last_started_at, deleted_at, fingerprint, \
                           starred, extra_urls, extensions";
const PROXY_COLUMNS: &str = "id, name, scheme, host, port, username, updated_at, last_check_at, \
                             last_exit_ip, last_exit_country, expires_at";

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64
}

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let mut conn = Connection::open(path)?;
        conn.pragma_update(None, "foreign_keys", true)?;
        let version: usize = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > MIGRATIONS.len() {
            return Err(Error::Invalid("数据由更新版本的应用创建，请先升级应用".into()));
        }
        if version > 0 && version < MIGRATIONS.len() {
            std::fs::copy(path, path.with_extension(format!("v{version}.bak")))?;
        }
        for (index, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", index + 1)?;
            tx.commit()?;
        }
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---- 环境 ----

    pub fn create_environment(&self, input: &EnvInput) -> Result<Environment> {
        input.validate()?;
        let id = Uuid::new_v4().to_string();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        check_links(&tx, input)?;
        let fp_json = input
            .fingerprint
            .as_ref()
            .map(|fp| serde_json::to_string(fp).expect("指纹配置总能转成 JSON"));
        let extra_urls_json = if input.extra_urls.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&input.extra_urls).expect("URL 列表总能转成 JSON"))
        };
        let extensions_json = if input.extensions.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&input.extensions).expect("扩展列表总能转成 JSON"))
        };
        tx.execute(
            "INSERT INTO environments (id, name, color, group_id, note, proxy_id, start_url, \
             created_at, fingerprint, starred, extra_urls, extensions) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                id,
                input.name,
                input.color,
                input.group_id,
                input.note,
                input.proxy_id,
                input.start_url,
                now_ms(),
                fp_json,
                i32::from(input.starred),
                extra_urls_json,
                extensions_json,
            ],
        )?;
        set_tags(&tx, &id, &input.tags)?;
        tx.commit()?;
        drop(conn);
        self.environment(&id)
    }

    pub fn update_environment(&self, id: &str, input: &EnvInput) -> Result<Environment> {
        input.validate()?;
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        check_links(&tx, input)?;
        let fp_json = input
            .fingerprint
            .as_ref()
            .map(|fp| serde_json::to_string(fp).expect("指纹配置总能转成 JSON"));
        let extra_urls_json = if input.extra_urls.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&input.extra_urls).expect("URL 列表总能转成 JSON"))
        };
        let extensions_json = if input.extensions.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&input.extensions).expect("扩展列表总能转成 JSON"))
        };
        let changed = tx.execute(
            "UPDATE environments SET name = ?2, color = ?3, group_id = ?4, note = ?5, \
             proxy_id = ?6, start_url = ?7, fingerprint = ?8, starred = ?9, \
             extra_urls = ?10, extensions = ?11 WHERE id = ?1",
            params![
                id,
                input.name,
                input.color,
                input.group_id,
                input.note,
                input.proxy_id,
                input.start_url,
                fp_json,
                i32::from(input.starred),
                extra_urls_json,
                extensions_json,
            ],
        )?;
        if changed == 0 {
            return Err(Error::NotFound("环境"));
        }
        set_tags(&tx, id, &input.tags)?;
        tx.commit()?;
        drop(conn);
        self.environment(id)
    }

    pub fn environment(&self, id: &str) -> Result<Environment> {
        let conn = self.conn();
        let sql = format!("SELECT {ENV_COLUMNS} FROM environments WHERE id = ?1");
        let mut env =
            conn.query_row(&sql, [id], env_from_row).optional()?.ok_or(Error::NotFound("环境"))?;
        env.input.tags = tags_of(&conn, id)?;
        Ok(env)
    }

    pub fn environments(&self, filter: &EnvFilter) -> Result<Vec<Environment>> {
        let conn = self.conn();
        let sql = format!(
            "SELECT {ENV_COLUMNS} FROM environments e \
             WHERE (deleted_at IS NOT NULL) = ?1 AND (?2 IS NULL OR group_id = ?2) \
             AND (?3 IS NULL OR EXISTS (SELECT 1 FROM environment_tags et JOIN tags t \
                  ON t.id = et.tag_id WHERE et.environment_id = e.id AND t.name = ?3)) \
             ORDER BY starred DESC, created_at, id"
        );
        let mut envs = conn
            .prepare(&sql)?
            .query_map(params![filter.deleted, filter.group_id, filter.tag], env_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for env in &mut envs {
            env.input.tags = tags_of(&conn, &env.id)?;
        }
        Ok(envs)
    }

    pub fn set_deleted(&self, id: &str, deleted_at: Option<i64>) -> Result<()> {
        let sql = "UPDATE environments SET deleted_at = ?2 WHERE id = ?1";
        found(self.conn().execute(sql, params![id, deleted_at])?, "环境")
    }

    pub fn mark_started(&self, id: &str, kernel_major: u32) -> Result<()> {
        let sql = "UPDATE environments SET last_started_at = ?2, kernel_major = ?3 WHERE id = ?1";
        found(self.conn().execute(sql, params![id, now_ms(), kernel_major])?, "环境")
    }

    /// `None` 表示这次没有读到，留着上次的值。
    pub fn save_overview(&self, id: &str, values: Option<&Values>) -> Result<()> {
        let json = values.map(|v| serde_json::to_string(v).expect("总能转成 JSON"));
        let sql = "UPDATE environments SET overview = COALESCE(?2, overview), \
                   overview_at = IIF(?2 IS NULL, overview_at, ?3), overview_failed = ?2 IS NULL \
                   WHERE id = ?1";
        found(self.conn().execute(sql, params![id, json, now_ms()])?, "环境")
    }

    /// 从来没有读到过时返回 `None`。
    pub fn overview(&self, id: &str) -> Result<Option<Overview>> {
        let sql = "SELECT overview, overview_at, overview_failed FROM environments WHERE id = ?1";
        let row = |r: &Row| -> rusqlite::Result<(Option<String>, Option<i64>, bool)> {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        };
        let (json, at, stale) =
            self.conn().query_row(sql, [id], row).optional()?.ok_or(Error::NotFound("环境"))?;
        let values = json.and_then(|json| serde_json::from_str::<Values>(&json).ok());
        Ok(values.zip(at).map(|(values, at)| Overview { at, stale, rows: values.rows() }))
    }

    /// 只删记录；数据目录由调用方先删。
    pub fn purge_environment(&self, id: &str) -> Result<()> {
        found(self.conn().execute("DELETE FROM environments WHERE id = ?1", [id])?, "环境")
    }

    // ---- 分组 ----

    pub fn create_group(&self, name: &str) -> Result<Group> {
        if name.trim().is_empty() {
            return Err(Error::Invalid("分组名称不能为空".into()));
        }
        let conn = self.conn();
        let sort: i64 =
            conn.query_row("SELECT COALESCE(MAX(sort), 0) + 1 FROM groups", [], |r| r.get(0))?;
        let group = Group { id: Uuid::new_v4().to_string(), name: name.into(), sort };
        conn.execute(
            "INSERT INTO groups (id, name, sort) VALUES (?1, ?2, ?3)",
            params![group.id, group.name, group.sort],
        )?;
        Ok(group)
    }

    pub fn groups(&self) -> Result<Vec<Group>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id, name, sort FROM groups ORDER BY sort, id")?;
        let rows =
            stmt.query_map([], |r| Ok(Group { id: r.get(0)?, name: r.get(1)?, sort: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// 组内的环境变为未分组。
    pub fn delete_group(&self, id: &str) -> Result<()> {
        found(self.conn().execute("DELETE FROM groups WHERE id = ?1", [id])?, "分组")
    }

    // ---- 代理 ----

    pub fn create_proxy(&self, input: &ProxyInput) -> Result<Proxy> {
        input.validate()?;
        let id = Uuid::new_v4().to_string();
        self.conn().execute(
            "INSERT INTO proxies (id, name, scheme, host, port, username, updated_at, expires_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                input.name,
                input.scheme.as_str(),
                input.host,
                input.port,
                input.username,
                now_ms(),
                input.expires_at,
            ],
        )?;
        self.proxy(&id)
    }

    pub fn update_proxy(&self, id: &str, input: &ProxyInput) -> Result<Proxy> {
        input.validate()?;
        let changed = self.conn().execute(
            "UPDATE proxies SET name = ?2, scheme = ?3, host = ?4, port = ?5, username = ?6, \
             updated_at = MAX(updated_at + 1, ?7), expires_at = ?8 WHERE id = ?1",
            params![
                id,
                input.name,
                input.scheme.as_str(),
                input.host,
                input.port,
                input.username,
                now_ms(),
                input.expires_at,
            ],
        )?;
        found(changed, "代理")?;
        self.proxy(id)
    }

    pub fn proxy(&self, id: &str) -> Result<Proxy> {
        let sql = format!("SELECT {PROXY_COLUMNS} FROM proxies WHERE id = ?1");
        self.conn().query_row(&sql, [id], proxy_from_row).optional()?.ok_or(Error::NotFound("代理"))
    }

    pub fn proxies(&self) -> Result<Vec<Proxy>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare(&format!("SELECT {PROXY_COLUMNS} FROM proxies ORDER BY name, id"))?;
        let rows = stmt.query_map([], proxy_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn record_check(&self, id: &str, ip: Option<&str>, country: Option<&str>) -> Result<()> {
        let sql = "UPDATE proxies SET last_check_at = ?2, last_exit_ip = ?3, \
                   last_exit_country = ?4 WHERE id = ?1";
        found(self.conn().execute(sql, params![id, now_ms(), ip, country])?, "代理")
    }

    /// 回收站里的环境也算在用，否则恢复后会变成直连。
    pub fn delete_proxy(&self, id: &str) -> Result<()> {
        let conn = self.conn();
        let sql = "SELECT COUNT(*) FROM environments WHERE proxy_id = ?1";
        let used: i64 = conn.query_row(sql, [id], |r| r.get(0))?;
        if used > 0 {
            return Err(Error::Conflict(format!("还有 {used} 个环境在使用这个代理（含回收站）")));
        }
        found(conn.execute("DELETE FROM proxies WHERE id = ?1", [id])?, "代理")
    }

    // ---- 设置 ----

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        let sql = "SELECT value FROM settings WHERE key = ?1";
        Ok(self.conn().query_row(sql, [key], |r| r.get(0)).optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let sql = "INSERT INTO settings (key, value) VALUES (?1, ?2) \
                   ON CONFLICT (key) DO UPDATE SET value = excluded.value";
        self.conn().execute(sql, [key, value])?;
        Ok(())
    }

    /// 恢复默认。本来就没有也算成功。
    pub fn delete_setting(&self, key: &str) -> Result<()> {
        self.conn().execute("DELETE FROM settings WHERE key = ?1", [key])?;
        Ok(())
    }

    /// 供同 crate 扩展模块（vault / proxy_pool / extensions / rpa / backup）复用数据库连接。
    pub(crate) fn with_conn<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let conn = self.conn();
        f(&conn)
    }

    /// 批量设置星标置顶。
    pub fn set_starred(&self, id: &str, starred: bool) -> Result<Environment> {
        found(
            self.conn().execute(
                "UPDATE environments SET starred = ?2 WHERE id = ?1",
                params![id, i32::from(starred)],
            )?,
            "环境",
        )?;
        self.environment(id)
    }

    /// 批量改代理。
    pub fn batch_set_proxy(&self, env_ids: &[String], proxy_id: Option<&str>) -> Result<usize> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if let Some(pid) = proxy_id
            && !tx.prepare("SELECT 1 FROM proxies WHERE id = ?1")?.exists([pid])?
        {
            return Err(Error::NotFound("代理"));
        }
        let mut updated = 0;
        for id in env_ids {
            updated += tx.execute(
                "UPDATE environments SET proxy_id = ?2 WHERE id = ?1",
                params![id, proxy_id],
            )?;
        }
        tx.commit()?;
        Ok(updated)
    }

    /// 批量改分组。
    pub fn batch_set_group(&self, env_ids: &[String], group_id: Option<&str>) -> Result<usize> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if let Some(gid) = group_id
            && !tx.prepare("SELECT 1 FROM groups WHERE id = ?1")?.exists([gid])?
        {
            return Err(Error::NotFound("分组"));
        }
        let mut updated = 0;
        for id in env_ids {
            updated += tx.execute(
                "UPDATE environments SET group_id = ?2 WHERE id = ?1",
                params![id, group_id],
            )?;
        }
        tx.commit()?;
        Ok(updated)
    }

    /// 批量追加标签（保留原有标签）。
    pub fn batch_add_tags(&self, env_ids: &[String], tags: &[String]) -> Result<usize> {
        let clean: Vec<&str> = tags.iter().map(|t| t.trim()).filter(|t| !t.is_empty()).collect();
        if clean.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let mut updated = 0;
        for id in env_ids {
            if !tx.prepare("SELECT 1 FROM environments WHERE id = ?1")?.exists([id])? {
                continue;
            }
            for tag in &clean {
                tx.execute("INSERT OR IGNORE INTO tags (name) VALUES (?1)", [tag])?;
                tx.execute(
                    "INSERT OR IGNORE INTO environment_tags SELECT ?1, id FROM tags WHERE name = ?2",
                    [id.as_str(), *tag],
                )?;
            }
            updated += 1;
        }
        tx.commit()?;
        Ok(updated)
    }

    /// 列出全部键值对设置（用于全量备份）。
    pub fn all_settings(&self) -> Result<Vec<(String, String)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT key, value FROM settings ORDER BY key")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn found(changed: usize, what: &'static str) -> Result<()> {
    if changed == 0 { Err(Error::NotFound(what)) } else { Ok(()) }
}

fn check_links(conn: &Connection, input: &EnvInput) -> Result<()> {
    if let Some(id) = &input.proxy_id
        && !conn.prepare("SELECT 1 FROM proxies WHERE id = ?1")?.exists([id])?
    {
        return Err(Error::NotFound("代理"));
    }
    if let Some(id) = &input.group_id
        && !conn.prepare("SELECT 1 FROM groups WHERE id = ?1")?.exists([id])?
    {
        return Err(Error::NotFound("分组"));
    }
    Ok(())
}

fn set_tags(conn: &Connection, id: &str, tags: &[String]) -> Result<()> {
    conn.execute("DELETE FROM environment_tags WHERE environment_id = ?1", [id])?;
    for tag in tags.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
        conn.execute("INSERT OR IGNORE INTO tags (name) VALUES (?1)", [tag])?;
        conn.execute(
            "INSERT OR IGNORE INTO environment_tags SELECT ?1, id FROM tags WHERE name = ?2",
            [id, tag],
        )?;
    }
    conn.execute("DELETE FROM tags WHERE id NOT IN (SELECT tag_id FROM environment_tags)", [])?;
    Ok(())
}

fn tags_of(conn: &Connection, id: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT t.name FROM tags t JOIN environment_tags et ON et.tag_id = t.id \
         WHERE et.environment_id = ?1 ORDER BY t.name",
    )?;
    let rows = stmt.query_map([id], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn env_from_row(r: &Row) -> rusqlite::Result<Environment> {
    let fp_json: Option<String> = r.get(11)?;
    let fingerprint = fp_json.and_then(|s| serde_json::from_str::<FingerprintConfig>(&s).ok());
    let starred: i32 = r.get(12)?;
    let extra_urls_json: Option<String> = r.get(13)?;
    let extra_urls = extra_urls_json
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default();
    let extensions_json: Option<String> = r.get(14)?;
    let extensions = extensions_json
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default();
    Ok(Environment {
        id: r.get(0)?,
        input: EnvInput {
            name: r.get(1)?,
            color: r.get(2)?,
            group_id: r.get(3)?,
            note: r.get(4)?,
            proxy_id: r.get(5)?,
            start_url: r.get(6)?,
            extra_urls,
            starred: starred != 0,
            extensions,
            tags: vec![],
            fingerprint,
        },
        kernel_major: r.get(7)?,
        created_at: r.get(8)?,
        last_started_at: r.get(9)?,
        deleted_at: r.get(10)?,
    })
}

fn proxy_from_row(r: &Row) -> rusqlite::Result<Proxy> {
    let scheme: String = r.get(2)?;
    Ok(Proxy {
        id: r.get(0)?,
        input: ProxyInput {
            name: r.get(1)?,
            // 表上的 CHECK 保证只有这三种值。
            scheme: Scheme::parse(&scheme).unwrap_or(Scheme::Http),
            host: r.get(3)?,
            port: r.get(4)?,
            username: r.get(5)?,
            password: None,
            expires_at: r.get(10)?,
        },
        updated_at: r.get(6)?,
        last_check_at: r.get(7)?,
        last_exit_ip: r.get(8)?,
        last_exit_country: r.get(9)?,
    })
}
