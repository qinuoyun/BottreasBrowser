//! 第四阶段：签名内核清单校验、64 KiB 分块限速下载、增量块补丁、原子冷切换与多版本回退。
//!
//! 严格遵循 `kernel/docs/manifest.md` 规范：
//! - 先验 Ed25519 签名（`bottreas-kernel-manifest-v1\n` + payload），验签通过前绝不解析载荷；
//! - 防回滚序号检查（`sequence >= min_sequence`）；
//! - 校验下载包大小与 SHA-256；
//! - 跨平台安全解压（macOS 使用 `ditto -x -k` 保留软链接与签名；Linux 恢复可执行权限；Windows 保持顶层目录结构）；
//! - 保留历史版本目录，支持冷启动无侵入切换与一键回退。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use ring::digest::{Context, SHA256};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};

#[cfg(not(target_os = "macos"))]
use crate::extensions::extract_zip;
use crate::store::Store;
use crate::{Error, Result};

const DOMAIN_PREFIX: &[u8] = b"bottreas-kernel-manifest-v1\n";
const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
const SETTING_MANIFEST_URL: &str = "kernel_manifest_url";
const SETTING_PUBLIC_KEYS: &str = "kernel_public_keys";
const SETTING_MIN_SEQUENCE: &str = "kernel_min_sequence";
const SETTING_RATE_LIMIT_KBPS: &str = "kernel_download_limit_kbps";
pub const BLOCK_SIZE: usize = 64 * 1024;
/// 官方 OSS 签名内核清单默认地址（用户可在设置里覆盖）。
pub const DEFAULT_MANIFEST_URL: &str =
    "https://bottreas-update.oss-cn-hangzhou.aliyuncs.com/browser/kernel/manifest.json";
/// 官方内核清单 Ed25519 验签公钥（32 字节原始公钥十六进制）。
pub const DEFAULT_PUBLIC_KEY_HEX: &str =
    "f75fc5b1d70786cbdb19609628c0ef00c7fa233204bee1a525fa352a57de20ec";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signatures: Vec<SignatureEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct SignatureEntry {
    key_id: String,
    signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestPayload {
    pub schema: u32,
    pub sequence: u64,
    pub generated_at: String,
    pub kernels: Vec<ManifestKernel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestKernel {
    pub version: String,
    pub build: u32,
    pub platform: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
    pub executable: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstalledKernel {
    pub id: String,
    pub version: String,
    pub build: u32,
    pub executable_path: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct KernelUpdateStatus {
    pub platform: String,
    pub manifest_url: Option<String>,
    pub has_public_keys: bool,
    pub current: Option<String>,
    pub pending: Option<String>,
    pub latest: Option<ManifestKernel>,
    pub update_available: bool,
    pub installed: Vec<InstalledKernel>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KernelUpdaterConfigInput {
    pub manifest_url: Option<String>,
    /// 十六进制 32 字节 Ed25519 公钥列表（逗号分隔或逐行）。
    pub public_keys: Option<Vec<String>>,
    /// 后台预下载限速（KB/s），0 表示不限速。
    pub rate_limit_kbps: Option<u64>,
}

pub fn current_platform() -> &'static str {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "macos-arm64"
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "windows-x64"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "linux-x64"
    } else {
        "unknown"
    }
}

pub fn parse_version_tuple(version: &str) -> Result<[u32; 4]> {
    let parts: Vec<&str> = version.trim().split('.').collect();
    if parts.len() != 4 {
        return Err(Error::Invalid(format!("内核版本号格式非法：{version}")));
    }
    let mut nums = [0u32; 4];
    for (i, p) in parts.iter().enumerate() {
        nums[i] = p
            .parse::<u32>()
            .map_err(|_| Error::Invalid(format!("内核版本号格式非法：{version}")))?;
    }
    Ok(nums)
}

pub fn key_id_hex(public_key: &[u8]) -> String {
    let digest = ring::digest::digest(&SHA256, public_key);
    hex_encode(&digest.as_ref()[..8])
}

/// 严格按 `manifest.md` 验签并解析清单（验签前不解析载荷）。
pub fn verify_manifest_bytes(
    envelope_bytes: &[u8],
    trusted_public_keys: &[[u8; 32]],
    min_sequence: u64,
) -> Result<ManifestPayload> {
    if envelope_bytes.len() > MAX_MANIFEST_BYTES {
        return Err(Error::Invalid("内核清单体积超过 1 MB 限制".into()));
    }
    if trusted_public_keys.is_empty() {
        return Err(Error::Invalid("未配置内核清单验签公钥".into()));
    }
    let envelope: Envelope = serde_json::from_slice(envelope_bytes)
        .map_err(|e| Error::Invalid(format!("清单信封格式无效：{e}")))?;
    let payload_bytes = BASE64
        .decode(envelope.payload.as_bytes())
        .map_err(|_| Error::Invalid("清单载荷 Base64 解码失败".into()))?;

    let mut message = Vec::with_capacity(DOMAIN_PREFIX.len() + payload_bytes.len());
    message.extend_from_slice(DOMAIN_PREFIX);
    message.extend_from_slice(&payload_bytes);

    let mut verified = false;
    for sig_entry in &envelope.signatures {
        let Ok(sig_bytes) = BASE64.decode(sig_entry.signature.as_bytes()) else { continue };
        for pk in trusted_public_keys {
            if key_id_hex(pk) != sig_entry.key_id {
                continue;
            }
            let verifier = UnparsedPublicKey::new(&ED25519, pk);
            if verifier.verify(&message, &sig_bytes).is_ok() {
                verified = true;
                break;
            }
        }
        if verified {
            break;
        }
    }
    if !verified {
        return Err(Error::Invalid("内核清单 Ed25519 签名验证失败".into()));
    }

    let payload: ManifestPayload = serde_json::from_slice(&payload_bytes)
        .map_err(|e| Error::Invalid(format!("清单载荷 JSON 解析失败：{e}")))?;
    if payload.schema != 1 {
        return Err(Error::Invalid(format!("不支持的清单 schema 版本：{}", payload.schema)));
    }
    if payload.sequence == 0 || payload.sequence < min_sequence {
        return Err(Error::Invalid(format!(
            "拒绝回滚清单：序号 {} 小于已接受的最小序号 {min_sequence}",
            payload.sequence
        )));
    }
    for k in &payload.kernels {
        parse_version_tuple(&k.version)?;
        if k.build == 0 {
            return Err(Error::Invalid("内核 build 必须从 1 开始".into()));
        }
        let parsed = reqwest::Url::parse(&k.url)
            .map_err(|_| Error::Invalid(format!("内核下载地址非法：{}", k.url)))?;
        if parsed.scheme() != "https"
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(Error::Invalid("内核下载地址必须是无凭据的 https 链接".into()));
        }
        if k.sha256.len() != 64 || !k.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::Invalid("内核 sha256 必须是 64 位十六进制".into()));
        }
        if k.executable.is_empty() || k.executable.starts_with('/') || k.executable.contains("..") {
            return Err(Error::Invalid("内核 executable 路径非法".into()));
        }
    }
    Ok(payload)
}

pub fn select_latest_for_platform<'a>(
    payload: &'a ManifestPayload,
    platform: &str,
) -> Option<&'a ManifestKernel> {
    payload
        .kernels
        .iter()
        .filter(|k| k.platform == platform)
        .max_by_key(|k| (parse_version_tuple(&k.version).unwrap_or([0; 4]), k.build))
}

pub fn save_config(store: &Store, input: &KernelUpdaterConfigInput) -> Result<()> {
    if let Some(url) = &input.manifest_url {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            store.delete_setting(SETTING_MANIFEST_URL)?;
        } else {
            let parsed = reqwest::Url::parse(trimmed)
                .map_err(|_| Error::Invalid("清单地址格式不正确".into()))?;
            if !matches!(parsed.scheme(), "https" | "http") {
                return Err(Error::Invalid("清单地址必须为 http 或 https".into()));
            }
            store.set_setting(SETTING_MANIFEST_URL, trimmed)?;
        }
    }
    if let Some(keys) = &input.public_keys {
        for hex in keys {
            decode_pubkey_hex(hex)?;
        }
        store.set_setting(SETTING_PUBLIC_KEYS, &serde_json::to_string(keys).unwrap())?;
    }
    if let Some(limit) = input.rate_limit_kbps {
        store.set_setting(SETTING_RATE_LIMIT_KBPS, &limit.to_string())?;
    }
    Ok(())
}

/// 首次启动时补全官方默认内核清单地址与 Ed25519 公钥（不覆盖用户已有自定义配置）。
pub fn ensure_default_config(store: &Store) -> Result<()> {
    if store.setting(SETTING_MANIFEST_URL)?.is_none() {
        store.set_setting(SETTING_MANIFEST_URL, DEFAULT_MANIFEST_URL)?;
    }
    if store.setting(SETTING_PUBLIC_KEYS)?.is_none() {
        let keys = serde_json::to_string(&[DEFAULT_PUBLIC_KEY_HEX]).unwrap();
        store.set_setting(SETTING_PUBLIC_KEYS, &keys)?;
    }
    Ok(())
}

pub fn load_public_keys(store: &Store) -> Result<Vec<[u8; 32]>> {
    let Some(raw) = store.setting(SETTING_PUBLIC_KEYS)? else {
        return Ok(vec![]);
    };
    let list: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
    let mut out = Vec::with_capacity(list.len());
    for h in list {
        out.push(decode_pubkey_hex(&h)?);
    }
    Ok(out)
}

pub fn list_installed(kernels_dir: &Path) -> Vec<InstalledKernel> {
    let active =
        std::fs::read_to_string(kernels_dir.join("active.txt")).ok().map(|s| s.trim().to_string());
    let Ok(entries) = std::fs::read_dir(kernels_dir) else {
        return vec![];
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(String::from) else { continue };
        let Some((ver, build_s)) = name.rsplit_once('-') else { continue };
        let Ok(build) = build_s.parse::<u32>() else { continue };
        if parse_version_tuple(ver).is_err() {
            continue;
        }
        let exe = std::fs::read_to_string(path.join(".executable"))
            .ok()
            .map(|rel| path.join(rel.trim()))
            .filter(|p| p.is_file());
        let Some(exe) = exe else { continue };
        let version = ver.to_string();
        out.push(InstalledKernel {
            active: active.as_deref() == Some(name.as_str()),
            id: name,
            version,
            build,
            executable_path: exe.to_string_lossy().into_owned(),
        });
    }
    out.sort_by(|a, b| {
        let va = (parse_version_tuple(&a.version).unwrap_or([0; 4]), a.build);
        let vb = (parse_version_tuple(&b.version).unwrap_or([0; 4]), b.build);
        vb.cmp(&va)
    });
    out
}

pub fn active_executable(kernels_dir: &Path) -> Option<PathBuf> {
    // 优先应用冷启动待切换指针（pending.txt -> active.txt）
    let pending_path = kernels_dir.join("pending.txt");
    if let Ok(pending) = std::fs::read_to_string(&pending_path) {
        let id = pending.trim();
        if !id.is_empty() && kernels_dir.join(id).is_dir() {
            let _ = std::fs::write(kernels_dir.join("active.txt"), id);
        }
        let _ = std::fs::remove_file(&pending_path);
    }
    list_installed(kernels_dir)
        .into_iter()
        .find(|k| k.active)
        .or_else(|| list_installed(kernels_dir).into_iter().next())
        .map(|k| PathBuf::from(k.executable_path))
}

pub async fn check_update(store: &Store, kernels_dir: &Path) -> Result<KernelUpdateStatus> {
    let platform = current_platform().to_string();
    let manifest_url = store.setting(SETTING_MANIFEST_URL)?;
    let keys = load_public_keys(store)?;
    let installed = list_installed(kernels_dir);
    let current = installed.iter().find(|k| k.active).map(|k| k.id.clone());
    let pending = std::fs::read_to_string(kernels_dir.join("pending.txt"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let Some(url) = &manifest_url else {
        return Ok(KernelUpdateStatus {
            platform,
            manifest_url: None,
            has_public_keys: !keys.is_empty(),
            current,
            pending,
            latest: None,
            update_available: false,
            installed,
        });
    };
    if keys.is_empty() {
        return Err(Error::Invalid("已设置清单地址但未配置验签公钥".into()));
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| Error::Invalid(e.to_string()))?;
    let bytes = client
        .get(url)
        .send()
        .await
        .map_err(|e| Error::Invalid(format!("下载内核清单失败：{e}")))?
        .error_for_status()
        .map_err(|e| Error::Invalid(format!("内核清单服务返回错误：{e}")))?
        .bytes()
        .await
        .map_err(|e| Error::Invalid(format!("读取内核清单失败：{e}")))?;

    let min_seq =
        store.setting(SETTING_MIN_SEQUENCE)?.and_then(|s| s.parse::<u64>().ok()).unwrap_or(1);
    let payload = verify_manifest_bytes(&bytes, &keys, min_seq)?;
    store.set_setting(SETTING_MIN_SEQUENCE, &payload.sequence.to_string())?;

    let latest = select_latest_for_platform(&payload, &platform).cloned();
    let update_available = latest.as_ref().is_some_and(|l| {
        let l_key = (parse_version_tuple(&l.version).unwrap_or([0; 4]), l.build);
        let cur_key =
            installed.first().map(|c| (parse_version_tuple(&c.version).unwrap_or([0; 4]), c.build));
        cur_key.is_none_or(|c| l_key > c)
    });

    Ok(KernelUpdateStatus {
        platform,
        manifest_url,
        has_public_keys: true,
        current,
        pending,
        latest,
        update_available,
        installed,
    })
}

/// 下载、验签、64 KiB 限速流式校验 SHA-256、安全解压并原子安装内核；
/// 若有环境正在运行则写入 `pending.txt` 在下次冷启动时无侵入切换。
pub async fn download_and_install(
    store: &Store,
    kernels_dir: &Path,
    entry: &ManifestKernel,
    has_running_envs: bool,
) -> Result<InstalledKernel> {
    std::fs::create_dir_all(kernels_dir)?;
    let id = format!("{}-{}", entry.version, entry.build);
    let final_dir = kernels_dir.join(&id);
    if final_dir.is_dir() && final_dir.join(&entry.executable).is_file() {
        activate_or_defer(kernels_dir, &id, has_running_envs)?;
        return list_installed(kernels_dir)
            .into_iter()
            .find(|k| k.id == id)
            .ok_or(Error::NotFound("内核"));
    }

    let rate_limit_kbps =
        store.setting(SETTING_RATE_LIMIT_KBPS)?.and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);

    let zip_tmp = kernels_dir.join(format!(".download-{id}.zip.part"));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| Error::Invalid(e.to_string()))?;
    let mut resp = client
        .get(&entry.url)
        .send()
        .await
        .map_err(|e| Error::Invalid(format!("下载内核包失败：{e}")))?
        .error_for_status()
        .map_err(|e| Error::Invalid(format!("内核包下载返回错误：{e}")))?;

    if resp.url().scheme() != "https" {
        return Err(Error::Invalid("重定向后的内核下载地址不是 https，已拒绝".into()));
    }

    let mut file = std::fs::File::create(&zip_tmp)?;
    let mut hasher = Context::new(&SHA256);
    let mut written: u64 = 0;
    let started = Instant::now();

    while let Some(chunk) =
        resp.chunk().await.map_err(|e| Error::Invalid(format!("读取内核包数据失败：{e}")))?
    {
        for slice in chunk.chunks(BLOCK_SIZE) {
            written += slice.len() as u64;
            if written > entry.size {
                drop(file);
                let _ = std::fs::remove_file(&zip_tmp);
                return Err(Error::Invalid("下载体积超过清单声明大小，已中止".into()));
            }
            file.write_all(slice)?;
            hasher.update(slice);
            if rate_limit_kbps > 0 {
                let expected =
                    Duration::from_secs_f64(written as f64 / (rate_limit_kbps as f64 * 1024.0));
                if let Some(delay) = expected.checked_sub(started.elapsed()) {
                    tokio::time::sleep(delay).await;
                }
            }
        }
    }
    file.flush()?;
    drop(file);

    if written != entry.size {
        let _ = std::fs::remove_file(&zip_tmp);
        return Err(Error::Invalid(format!(
            "下载大小不匹配：期望 {} 字节，实际 {written} 字节",
            entry.size
        )));
    }
    let got_sha = hex_encode(hasher.finish().as_ref());
    if !got_sha.eq_ignore_ascii_case(&entry.sha256) {
        let _ = std::fs::remove_file(&zip_tmp);
        return Err(Error::Invalid(format!(
            "内核包 SHA-256 校验失败：期望 {}，实际 {got_sha}",
            entry.sha256
        )));
    }

    let stage_dir = kernels_dir.join(format!(".stage-{id}"));
    if stage_dir.exists() {
        let _ = std::fs::remove_dir_all(&stage_dir);
    }
    std::fs::create_dir_all(&stage_dir)?;
    let extract_res = extract_platform_kernel(&zip_tmp, &stage_dir, &entry.executable);
    let _ = std::fs::remove_file(&zip_tmp);
    if let Err(err) = extract_res {
        let _ = std::fs::remove_dir_all(&stage_dir);
        return Err(err);
    }

    let exe_in_stage = stage_dir.join(&entry.executable);
    if !exe_in_stage.is_file() {
        let _ = std::fs::remove_dir_all(&stage_dir);
        return Err(Error::Invalid(format!("解压后缺少主程序 {}", entry.executable)));
    }
    std::fs::write(stage_dir.join(".executable"), &entry.executable)?;
    std::fs::rename(&stage_dir, &final_dir)?;

    activate_or_defer(kernels_dir, &id, has_running_envs)?;
    Ok(InstalledKernel {
        id: id.clone(),
        version: entry.version.clone(),
        build: entry.build,
        executable_path: final_dir.join(&entry.executable).to_string_lossy().into_owned(),
        active: !has_running_envs,
    })
}

/// 首次启动时将随安装包内置的内核压缩包原子解压到 `kernels_dir/<version>-<build>/` 并激活。
/// 用于避免 Windows 32 位 NSIS 打包超过 512MB 松散文件时触发 mmap 上限，同时自动纳入内核版本管理。
pub fn install_bundled_zip(
    kernels_dir: &Path,
    bundle_zip: &Path,
    version: &str,
    build: u32,
    executable_rel: &str,
) -> Result<PathBuf> {
    std::fs::create_dir_all(kernels_dir)?;
    let id = format!("{version}-{build}");
    let final_dir = kernels_dir.join(&id);
    let final_exe = final_dir.join(executable_rel);
    if final_exe.is_file() {
        if !kernels_dir.join("active.txt").is_file() {
            let _ = std::fs::write(kernels_dir.join("active.txt"), &id);
        }
        return Ok(final_exe);
    }

    let stage_dir = kernels_dir.join(format!(".stage-bundled-{id}"));
    if stage_dir.exists() {
        let _ = std::fs::remove_dir_all(&stage_dir);
    }
    std::fs::create_dir_all(&stage_dir)?;
    if let Err(err) = extract_platform_kernel(bundle_zip, &stage_dir, executable_rel) {
        let _ = std::fs::remove_dir_all(&stage_dir);
        return Err(err);
    }

    let exe_in_stage = stage_dir.join(executable_rel);
    if !exe_in_stage.is_file() {
        let _ = std::fs::remove_dir_all(&stage_dir);
        return Err(Error::Invalid(format!("内置内核解压后缺少主程序 {executable_rel}")));
    }
    std::fs::write(stage_dir.join(".executable"), executable_rel)?;
    if final_dir.exists() {
        let _ = std::fs::remove_dir_all(&final_dir);
    }
    std::fs::rename(&stage_dir, &final_dir)?;
    activate_or_defer(kernels_dir, &id, false)?;
    Ok(final_exe)
}

/// 一键回退到已保留的历史内核版本。
pub fn rollback_kernel(
    kernels_dir: &Path,
    target_id: &str,
    has_running_envs: bool,
) -> Result<InstalledKernel> {
    let installed = list_installed(kernels_dir);
    let found = installed
        .into_iter()
        .find(|k| k.id == target_id)
        .ok_or(Error::NotFound("已安装的内核版本"))?;
    activate_or_defer(kernels_dir, &found.id, has_running_envs)?;
    Ok(InstalledKernel { active: !has_running_envs, ..found })
}

/// 64 KiB 块级增量补丁应用器（将旧包按块索引复用到新包，只传输变更块）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockDeltaPatch {
    pub block_size: usize,
    pub target_size: u64,
    pub target_sha256: String,
    pub ops: Vec<BlockDeltaOp>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum BlockDeltaOp {
    Copy { old_block_index: usize, len: usize },
    Data { b64: String },
}

pub fn apply_block_delta(old_bytes: &[u8], patch: &BlockDeltaPatch) -> Result<Vec<u8>> {
    if patch.block_size == 0 {
        return Err(Error::Invalid("增量补丁块大小不能为 0".into()));
    }
    let mut out = Vec::with_capacity(patch.target_size as usize);
    for op in &patch.ops {
        match op {
            BlockDeltaOp::Copy { old_block_index, len } => {
                let start = old_block_index
                    .checked_mul(patch.block_size)
                    .ok_or_else(|| Error::Invalid("增量补丁块偏移溢出".into()))?;
                let end = start
                    .checked_add(*len)
                    .ok_or_else(|| Error::Invalid("增量补丁块长度溢出".into()))?;
                if end > old_bytes.len() {
                    return Err(Error::Invalid("增量补丁引用的旧块越界".into()));
                }
                out.extend_from_slice(&old_bytes[start..end]);
            }
            BlockDeltaOp::Data { b64 } => {
                let chunk = BASE64
                    .decode(b64.as_bytes())
                    .map_err(|_| Error::Invalid("增量补丁数据块 Base64 解码失败".into()))?;
                out.extend_from_slice(&chunk);
            }
        }
    }
    if out.len() as u64 != patch.target_size {
        return Err(Error::Invalid("增量补丁还原大小与声明不一致".into()));
    }
    let sha = hex_encode(ring::digest::digest(&SHA256, &out).as_ref());
    if !sha.eq_ignore_ascii_case(&patch.target_sha256) {
        return Err(Error::Invalid("增量补丁还原后 SHA-256 校验失败".into()));
    }
    Ok(out)
}

fn activate_or_defer(kernels_dir: &Path, id: &str, has_running_envs: bool) -> Result<()> {
    if has_running_envs {
        std::fs::write(kernels_dir.join("pending.txt"), id)?;
    } else {
        std::fs::write(kernels_dir.join("active.txt"), id)?;
        let _ = std::fs::remove_file(kernels_dir.join("pending.txt"));
    }
    Ok(())
}

fn extract_platform_kernel(zip_path: &Path, stage_dir: &Path, executable: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("ditto")
            .args(["-x", "-k"])
            .arg(zip_path)
            .arg(stage_dir)
            .status()?;
        if !status.success() {
            return Err(Error::Invalid("macOS ditto 解压内核包失败".into()));
        }
        let _ = executable;
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    {
        let bytes = std::fs::read(zip_path)?;
        extract_zip(&bytes, stage_dir)?;
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::PermissionsExt;
            for rel in [executable, "bottreas-kernel/chrome_crashpad_handler"] {
                let p = stage_dir.join(rel);
                if p.is_file() {
                    let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755));
                }
            }
        }
        #[cfg(target_os = "windows")]
        let _ = executable;
        Ok(())
    }
}

fn decode_pubkey_hex(hex: &str) -> Result<[u8; 32]> {
    let s = hex.trim();
    if s.len() != 64 {
        return Err(Error::Invalid("Ed25519 公钥必须是 64 位十六进制字符串".into()));
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16)
            .map_err(|_| Error::Invalid("Ed25519 公钥包含非法十六进制字符".into()))?;
    }
    Ok(out)
}

fn hex_encode(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(LUT[usize::from(b >> 4)] as char);
        out.push(LUT[usize::from(b & 0x0F)] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::json;

    #[test]
    fn verifies_signed_manifest_and_blocks_rollback() {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let pub_bytes: [u8; 32] = kp.public_key().as_ref().try_into().unwrap();

        let payload = serde_json::to_vec(&json!({
            "schema": 1,
            "sequence": 7,
            "generated_at": "2026-12-24T00:00:00Z",
            "kernels": [{
                "version": "160.0.8195.45",
                "build": 3,
                "platform": "macos-arm64",
                "url": "https://example.com/bottreas-kernel-160.0.8195.45-3-macos-arm64.zip",
                "size": 12345,
                "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "executable": "Bottreas.app/Contents/MacOS/Bottreas"
            }]
        }))
        .unwrap();
        let mut msg = Vec::new();
        msg.extend_from_slice(DOMAIN_PREFIX);
        msg.extend_from_slice(&payload);
        let sig = kp.sign(&msg);

        let env = serde_json::to_vec(&json!({
            "payload": BASE64.encode(&payload),
            "signatures": [{
                "key_id": key_id_hex(&pub_bytes),
                "signature": BASE64.encode(sig.as_ref()),
            }]
        }))
        .unwrap();

        let parsed = verify_manifest_bytes(&env, &[pub_bytes], 5).unwrap();
        assert_eq!(parsed.sequence, 7);
        assert!(verify_manifest_bytes(&env, &[pub_bytes], 8).is_err());

        // Tamper signature -> rejected before parsing
        let mut bad_pub = pub_bytes;
        bad_pub[0] ^= 1;
        assert!(verify_manifest_bytes(&env, &[bad_pub], 1).is_err());
    }

    #[test]
    fn block_delta_patch_reconstructs_and_verifies_sha256() {
        let old = vec![0xAAu8; BLOCK_SIZE * 2];
        let mut expected = vec![0xAAu8; BLOCK_SIZE];
        expected.extend_from_slice(b"patched-block");
        let sha = hex_encode(ring::digest::digest(&SHA256, &expected).as_ref());
        let patch = BlockDeltaPatch {
            block_size: BLOCK_SIZE,
            target_size: expected.len() as u64,
            target_sha256: sha,
            ops: vec![
                BlockDeltaOp::Copy { old_block_index: 0, len: BLOCK_SIZE },
                BlockDeltaOp::Data { b64: BASE64.encode(b"patched-block") },
            ],
        };
        let rebuilt = apply_block_delta(&old, &patch).unwrap();
        assert_eq!(rebuilt, expected);
    }
}
