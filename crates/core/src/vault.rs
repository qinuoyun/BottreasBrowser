//! 环境多组账号密码与 2FA（RFC 6238 TOTP 6 位动态码）加密库。
//!
//! 站点、用户名、备注存入 SQLite `env_accounts` 表；密码与 TOTP 密钥仅存入系统钥匙串
//! （`SecretStore`），绝不落盘到数据库或日志。

use std::time::{SystemTime, UNIX_EPOCH};

use ring::hmac;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::secrets::SecretStore;
use crate::store::{Store, now_ms};
use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccountEntry {
    pub id: String,
    pub environment_id: String,
    pub site: String,
    pub username: String,
    pub note: String,
    pub has_password: bool,
    pub has_totp: bool,
    pub created_at: i64,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountInput {
    #[serde(default)]
    pub site: String,
    pub username: String,
    #[serde(default)]
    pub note: String,
    /// 只写不读：`None` 表示不改，空字符串表示清除。
    #[serde(default)]
    pub password: Option<String>,
    /// 只写不读（Base32 编码密钥）：`None` 表示不改，空字符串表示清除。
    #[serde(default)]
    pub totp_secret: Option<String>,
}

impl std::fmt::Debug for AccountInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AccountInput(site={}, username={})", self.site, self.username)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TotpCode {
    pub code: String,
    pub remaining_secs: u64,
    pub period: u64,
}

pub fn password_secret_key(account_id: &str) -> String {
    format!("account:{account_id}:password")
}

pub fn totp_secret_key(account_id: &str) -> String {
    format!("account:{account_id}:totp")
}

/// 解码标准 RFC 4648 Base32（忽略空格、连字符和填充 `=`，大小写不敏感）。
pub fn decode_base32(input: &str) -> Result<Vec<u8>> {
    let clean: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '=')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if clean.is_empty() {
        return Err(Error::Invalid("2FA 密钥不能为空".into()));
    }
    let mut out = Vec::with_capacity(clean.len() * 5 / 8);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for ch in clean.bytes() {
        let val = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'2'..=b'7' => ch - b'2' + 26,
            _ => return Err(Error::Invalid("2FA 密钥必须是有效的 Base32 字符串".into())),
        };
        buf = (buf << 5) | u32::from(val);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    if out.is_empty() {
        return Err(Error::Invalid("2FA 密钥过短".into()));
    }
    Ok(out)
}

/// 生成 RFC 6238 6 位 TOTP 动态验证码（HMAC-SHA1，步长 30 秒）。
pub fn totp_at(secret_b32: &str, unix_secs: u64) -> Result<TotpCode> {
    let key_bytes = decode_base32(secret_b32)?;
    let period = 30_u64;
    let counter = unix_secs / period;
    let remaining_secs = period - (unix_secs % period);

    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &key_bytes);
    let tag = hmac::sign(&key, &counter.to_be_bytes());
    let hash = tag.as_ref();
    let offset = usize::from(hash[hash.len() - 1] & 0x0F);
    let binary = (u32::from(hash[offset] & 0x7F) << 24)
        | (u32::from(hash[offset + 1]) << 16)
        | (u32::from(hash[offset + 2]) << 8)
        | u32::from(hash[offset + 3]);
    let otp = binary % 1_000_000;
    Ok(TotpCode { code: format!("{otp:06}"), remaining_secs, period })
}

pub fn totp_now(secret_b32: &str) -> Result<TotpCode> {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    totp_at(secret_b32, secs)
}

pub fn list_accounts(
    store: &Store,
    secrets: &dyn SecretStore,
    environment_id: &str,
) -> Result<Vec<AccountEntry>> {
    store.environment(environment_id)?;
    let rows = store.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, environment_id, site, username, note, has_totp, created_at \
             FROM env_accounts WHERE environment_id = ?1 ORDER BY created_at, id",
        )?;
        let iter = stmt.query_map([environment_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i32>(5)? != 0,
                r.get::<_, i64>(6)?,
            ))
        })?;
        Ok(iter.collect::<rusqlite::Result<Vec<_>>>()?)
    })?;

    let mut out = Vec::with_capacity(rows.len());
    for (id, env_id, site, username, note, has_totp, created_at) in rows {
        let has_password = secrets.get(&password_secret_key(&id))?.is_some();
        out.push(AccountEntry {
            id,
            environment_id: env_id,
            site,
            username,
            note,
            has_password,
            has_totp,
            created_at,
        });
    }
    Ok(out)
}

pub fn create_account(
    store: &Store,
    secrets: &dyn SecretStore,
    environment_id: &str,
    input: &AccountInput,
) -> Result<AccountEntry> {
    if input.username.trim().is_empty() {
        return Err(Error::Invalid("账号用户名不能为空".into()));
    }
    store.environment(environment_id)?;
    if let Some(totp) = input.totp_secret.as_deref().filter(|s| !s.trim().is_empty()) {
        decode_base32(totp)?;
    }
    let id = Uuid::new_v4().to_string();
    let created_at = now_ms();
    let has_totp = input.totp_secret.as_deref().is_some_and(|s| !s.trim().is_empty());

    store.with_conn(|conn| {
        conn.execute(
            "INSERT INTO env_accounts (id, environment_id, site, username, note, has_totp, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id,
                environment_id,
                input.site.trim(),
                input.username.trim(),
                input.note.trim(),
                i32::from(has_totp),
                created_at,
            ],
        )?;
        Ok(())
    })?;

    if let Some(pwd) = input.password.as_deref().filter(|s| !s.is_empty()) {
        secrets.set(&password_secret_key(&id), pwd)?;
    }
    if let Some(totp) = input.totp_secret.as_deref().filter(|s| !s.trim().is_empty()) {
        secrets.set(&totp_secret_key(&id), totp.trim())?;
    }

    Ok(AccountEntry {
        id,
        environment_id: environment_id.into(),
        site: input.site.trim().into(),
        username: input.username.trim().into(),
        note: input.note.trim().into(),
        has_password: input.password.as_deref().is_some_and(|s| !s.is_empty()),
        has_totp,
        created_at,
    })
}

pub fn delete_account(store: &Store, secrets: &dyn SecretStore, account_id: &str) -> Result<()> {
    let changed = store.with_conn(|conn| {
        Ok(conn.execute("DELETE FROM env_accounts WHERE id = ?1", [account_id])?)
    })?;
    if changed == 0 {
        return Err(Error::NotFound("账号"));
    }
    let _ = secrets.delete(&password_secret_key(account_id));
    let _ = secrets.delete(&totp_secret_key(account_id));
    Ok(())
}

pub fn account_password(
    store: &Store,
    secrets: &dyn SecretStore,
    account_id: &str,
) -> Result<Option<String>> {
    ensure_account_exists(store, account_id)?;
    secrets.get(&password_secret_key(account_id))
}

pub fn account_totp_code(
    store: &Store,
    secrets: &dyn SecretStore,
    account_id: &str,
) -> Result<TotpCode> {
    ensure_account_exists(store, account_id)?;
    let secret =
        secrets.get(&totp_secret_key(account_id))?.ok_or_else(|| Error::NotFound("2FA 密钥"))?;
    totp_now(&secret)
}

fn ensure_account_exists(store: &Store, account_id: &str) -> Result<()> {
    let exists = store.with_conn(|conn| {
        Ok(conn
            .query_row("SELECT 1 FROM env_accounts WHERE id = ?1", [account_id], |_| Ok(()))
            .optional()?
            .is_some())
    })?;
    if !exists {
        return Err(Error::NotFound("账号"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::EnvInput;
    use crate::secrets::MemoryStore;

    #[test]
    fn rfc6238_sha1_test_vector_matches() {
        // RFC 6238 ASCII "12345678901234567890" -> Base32 "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"
        // At t = 59s, expected 8-digit TOTP is 94287082 -> 6-digit is 287082.
        let code = totp_at("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ", 59).unwrap();
        assert_eq!(code.code, "287082");
        assert_eq!(code.remaining_secs, 1);
    }

    #[test]
    fn account_crud_keeps_secrets_out_of_sqlite() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("test.db")).unwrap();
        let secrets = MemoryStore::default();
        let env = store.create_environment(&EnvInput::named("测试店铺")).unwrap();

        let entry = create_account(
            &store,
            &secrets,
            &env.id,
            &AccountInput {
                site: "https://seller.example.com".into(),
                username: "owner@example.com".into(),
                note: "主账号".into(),
                password: Some("s3cr3t!".into()),
                totp_secret: Some("JBSW Y3DP EHPK 3PXP".into()),
            },
        )
        .unwrap();
        assert!(entry.has_password);
        assert!(entry.has_totp);
        assert_eq!(
            account_password(&store, &secrets, &entry.id).unwrap().as_deref(),
            Some("s3cr3t!")
        );
        let totp = account_totp_code(&store, &secrets, &entry.id).unwrap();
        assert_eq!(totp.code.len(), 6);

        let list = list_accounts(&store, &secrets, &env.id).unwrap();
        assert_eq!(list.len(), 1);

        delete_account(&store, &secrets, &entry.id).unwrap();
        assert!(list_accounts(&store, &secrets, &env.id).unwrap().is_empty());
        assert!(secrets.get(&password_secret_key(&entry.id)).unwrap().is_none());
    }
}
