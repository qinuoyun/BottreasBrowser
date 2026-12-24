//! 本地全量加密备份与恢复（PBKDF2-HMAC-SHA256 + AES-256-GCM + Gzip）。
//!
//! 文件格式（二进制，跨 macOS / Windows / Linux 通用）：
//! - Magic: `BTRSBK01` (8 bytes)
//! - Salt: 16 bytes
//! - Nonce: 12 bytes
//! - Ciphertext + 16-byte GCM tag (plaintext is gzip-compressed JSON)

use std::io::{Read, Write};
use std::num::NonZeroU32;
use std::path::Path;

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use crate::model::{EnvFilter, EnvInput, ProxyInput};
use crate::secrets::SecretStore;
use crate::store::Store;
use crate::vault;
use crate::{Error, Result};

const MAGIC: &[u8; 8] = b"BTRSBK01";
const PBKDF2_ITERS: u32 = 100_000;

#[derive(Debug, Serialize, Deserialize)]
struct BackupPayload {
    version: u32,
    groups: Vec<BackupGroup>,
    proxies: Vec<BackupProxy>,
    environments: Vec<BackupEnv>,
    settings: Vec<(String, String)>,
}

#[derive(Debug, Serialize, Deserialize)]
struct BackupGroup {
    old_id: String,
    name: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct BackupProxy {
    old_id: String,
    input: ProxyInput,
    password: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct BackupEnv {
    input: EnvInput,
    accounts: Vec<BackupAccount>,
}

#[derive(Debug, Serialize, Deserialize)]
struct BackupAccount {
    site: String,
    username: String,
    note: String,
    password: Option<String>,
    totp_secret: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupSummary {
    pub groups: usize,
    pub proxies: usize,
    pub environments: usize,
    pub accounts: usize,
    pub bytes: usize,
}

/// 导出当前主控的全部配置与密钥为加密备份文件。
pub fn export_encrypted(
    store: &Store,
    secrets: &dyn SecretStore,
    passphrase: &str,
    dest: &Path,
) -> Result<BackupSummary> {
    if passphrase.len() < 6 {
        return Err(Error::Invalid("备份口令至少需要 6 位字符".into()));
    }
    let groups = store.groups()?;
    let proxies = store.proxies()?;
    let envs = store.environments(&EnvFilter::default())?;
    let settings = store.all_settings()?;

    let mut b_proxies = Vec::with_capacity(proxies.len());
    for p in proxies {
        let pwd = secrets.get(&format!("proxy:{}", p.id))?;
        b_proxies.push(BackupProxy { old_id: p.id, input: p.input, password: pwd });
    }

    let mut account_total = 0;
    let mut b_envs = Vec::with_capacity(envs.len());
    for e in envs {
        let accs = vault::list_accounts(store, secrets, &e.id)?;
        let mut b_accs = Vec::with_capacity(accs.len());
        for a in accs {
            let password = secrets.get(&vault::password_secret_key(&a.id))?;
            let totp_secret = secrets.get(&vault::totp_secret_key(&a.id))?;
            b_accs.push(BackupAccount {
                site: a.site,
                username: a.username,
                note: a.note,
                password,
                totp_secret,
            });
            account_total += 1;
        }
        b_envs.push(BackupEnv { input: e.input, accounts: b_accs });
    }

    let payload = BackupPayload {
        version: 1,
        groups: groups.into_iter().map(|g| BackupGroup { old_id: g.id, name: g.name }).collect(),
        proxies: b_proxies,
        environments: b_envs,
        settings,
    };
    let summary_counts =
        (payload.groups.len(), payload.proxies.len(), payload.environments.len(), account_total);

    let json = serde_json::to_vec(&payload).map_err(|e| Error::Invalid(e.to_string()))?;
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&json)?;
    let mut plaintext = gz.finish()?;

    let rng = SystemRandom::new();
    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    rng.fill(&mut salt).map_err(|_| Error::Invalid("随机数生成失败".into()))?;
    rng.fill(&mut nonce_bytes).map_err(|_| Error::Invalid("随机数生成失败".into()))?;

    let mut key_bytes = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(PBKDF2_ITERS).unwrap(),
        &salt,
        passphrase.as_bytes(),
        &mut key_bytes,
    );
    let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes)
        .map_err(|_| Error::Invalid("初始化加密密钥失败".into()))?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    key.seal_in_place_append_tag(nonce, Aad::from(MAGIC.as_slice()), &mut plaintext)
        .map_err(|_| Error::Invalid("加密备份失败".into()))?;

    let mut out = Vec::with_capacity(8 + 16 + 12 + plaintext.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&plaintext);

    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = dest.with_extension("btrsbk.tmp");
    std::fs::write(&tmp, &out)?;
    std::fs::rename(&tmp, dest)?;

    Ok(BackupSummary {
        groups: summary_counts.0,
        proxies: summary_counts.1,
        environments: summary_counts.2,
        accounts: summary_counts.3,
        bytes: out.len(),
    })
}

/// 从加密备份文件恢复（合并导入：保留现有数据并重建分组/代理/环境映射）。
pub fn import_encrypted(
    store: &Store,
    secrets: &dyn SecretStore,
    passphrase: &str,
    src: &Path,
) -> Result<BackupSummary> {
    let data = std::fs::read(src)?;
    if data.len() < 8 + 16 + 12 + 16 || &data[0..8] != MAGIC {
        return Err(Error::Invalid("不是有效的 Bottreas 加密备份文件".into()));
    }
    let salt = &data[8..24];
    let mut nonce_bytes = [0u8; 12];
    nonce_bytes.copy_from_slice(&data[24..36]);
    let mut buf = data[36..].to_vec();

    let mut key_bytes = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(PBKDF2_ITERS).unwrap(),
        salt,
        passphrase.as_bytes(),
        &mut key_bytes,
    );
    let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes)
        .map_err(|_| Error::Invalid("初始化解密密钥失败".into()))?;
    let key = LessSafeKey::new(unbound);
    let decrypted = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(MAGIC.as_slice()),
            &mut buf,
        )
        .map_err(|_| Error::Invalid("备份口令错误或文件已损坏".into()))?;

    let mut gz = GzDecoder::new(&*decrypted);
    let mut json = Vec::new();
    gz.read_to_end(&mut json)
        .map_err(|_| Error::Invalid("备份内容解压失败，文件可能已损坏".into()))?;
    let payload: BackupPayload =
        serde_json::from_slice(&json).map_err(|e| Error::Invalid(format!("备份格式无效：{e}")))?;

    let existing_groups = store.groups()?;
    let mut group_map = std::collections::HashMap::new();
    for g in &payload.groups {
        if let Some(found) = existing_groups.iter().find(|eg| eg.name == g.name) {
            group_map.insert(g.old_id.clone(), found.id.clone());
        } else {
            let created = store.create_group(&g.name)?;
            group_map.insert(g.old_id.clone(), created.id);
        }
    }

    let mut proxy_map = std::collections::HashMap::new();
    for p in &payload.proxies {
        let created = store.create_proxy(&p.input)?;
        if let Some(pwd) = &p.password {
            secrets.set(&format!("proxy:{}", created.id), pwd)?;
        }
        proxy_map.insert(p.old_id.clone(), created.id);
    }

    let mut restored_accounts = 0;
    for e in &payload.environments {
        let mut input = e.input.clone();
        input.group_id = input.group_id.and_then(|old| group_map.get(&old).cloned());
        input.proxy_id = input.proxy_id.and_then(|old| proxy_map.get(&old).cloned());
        let env = store.create_environment(&input)?;
        for a in &e.accounts {
            vault::create_account(
                store,
                secrets,
                &env.id,
                &vault::AccountInput {
                    site: a.site.clone(),
                    username: a.username.clone(),
                    note: a.note.clone(),
                    password: a.password.clone(),
                    totp_secret: a.totp_secret.clone(),
                },
            )?;
            restored_accounts += 1;
        }
    }

    for (k, v) in &payload.settings {
        let _ = store.set_setting(k, v);
    }

    Ok(BackupSummary {
        groups: payload.groups.len(),
        proxies: payload.proxies.len(),
        environments: payload.environments.len(),
        accounts: restored_accounts,
        bytes: data.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ProxyInput, Scheme};
    use crate::secrets::MemoryStore;

    #[test]
    fn encrypted_backup_roundtrip_and_wrong_passphrase_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let store1 = Store::open(&dir.path().join("s1.db")).unwrap();
        let secrets1 = MemoryStore::default();

        let grp = store1.create_group("北美组").unwrap();
        let prx = store1
            .create_proxy(&ProxyInput {
                name: "美西节点".into(),
                scheme: Scheme::Socks5,
                host: "1.2.3.4".into(),
                port: 1080,
                username: Some("u".into()),
                password: None,
                expires_at: Some(1_900_000_000_000),
            })
            .unwrap();
        secrets1.set(&format!("proxy:{}", prx.id), "p@ss").unwrap();
        let mut env_in = EnvInput::named("北美一号");
        env_in.group_id = Some(grp.id);
        env_in.proxy_id = Some(prx.id);
        let env = store1.create_environment(&env_in).unwrap();
        vault::create_account(
            &store1,
            &secrets1,
            &env.id,
            &vault::AccountInput {
                site: "shop.example".into(),
                username: "alice".into(),
                note: "".into(),
                password: Some("alice-pw".into()),
                totp_secret: Some("JBSWY3DPEHPK3PXP".into()),
            },
        )
        .unwrap();

        let bk_path = dir.path().join("backup.btrsbk");
        let exp = export_encrypted(&store1, &secrets1, "passphrase123", &bk_path).unwrap();
        assert_eq!(exp.environments, 1);
        assert_eq!(exp.accounts, 1);

        let store2 = Store::open(&dir.path().join("s2.db")).unwrap();
        let secrets2 = MemoryStore::default();
        assert!(import_encrypted(&store2, &secrets2, "wrongpass", &bk_path).is_err());

        let imp = import_encrypted(&store2, &secrets2, "passphrase123", &bk_path).unwrap();
        assert_eq!(imp.environments, 1);
        assert_eq!(imp.proxies, 1);
        assert_eq!(imp.accounts, 1);
        let envs2 = store2.environments(&EnvFilter::default()).unwrap();
        assert_eq!(envs2.len(), 1);
        assert!(envs2[0].input.proxy_id.is_some());
    }
}
