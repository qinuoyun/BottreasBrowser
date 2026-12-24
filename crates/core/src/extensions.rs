//! 浏览器扩展管理：支持本地文件夹、`.zip`、`.crx`（CRX2/CRX3）导入、Chrome 商店下载与内置网页翻译插件。

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use flate2::read::DeflateDecoder;
use rusqlite::params;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::store::{Store, now_ms};
use crate::{Error, Result};

const TRANSLATOR_MANIFEST: &str = include_str!("../assets/translator/manifest.json");
const TRANSLATOR_POPUP_HTML: &str = include_str!("../assets/translator/popup.html");
const TRANSLATOR_POPUP_JS: &str = include_str!("../assets/translator/popup.js");
const TRANSLATOR_CONTENT_JS: &str = include_str!("../assets/translator/content.js");

pub const BUILTIN_TRANSLATOR_ID: &str = "builtin-translator";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExtensionItem {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub path: String,
    pub enabled_by_default: bool,
    pub source: String,
    pub created_at: i64,
}

pub fn list_extensions(store: &Store) -> Result<Vec<ExtensionItem>> {
    store.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, name, version, description, path, enabled_by_default, source, created_at \
             FROM extensions ORDER BY created_at DESC, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ExtensionItem {
                id: r.get(0)?,
                name: r.get(1)?,
                version: r.get(2)?,
                description: r.get(3)?,
                path: r.get(4)?,
                enabled_by_default: r.get::<_, i32>(5)? != 0,
                source: r.get(6)?,
                created_at: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

pub fn set_default_enabled(store: &Store, id: &str, enabled: bool) -> Result<ExtensionItem> {
    let changed = store.with_conn(|conn| {
        Ok(conn.execute(
            "UPDATE extensions SET enabled_by_default = ?2 WHERE id = ?1",
            params![id, i32::from(enabled)],
        )?)
    })?;
    if changed == 0 {
        return Err(Error::NotFound("扩展"));
    }
    list_extensions(store)?.into_iter().find(|e| e.id == id).ok_or(Error::NotFound("扩展"))
}

pub fn delete_extension(store: &Store, id: &str) -> Result<()> {
    let item =
        list_extensions(store)?.into_iter().find(|e| e.id == id).ok_or(Error::NotFound("扩展"))?;
    store.with_conn(|conn| {
        conn.execute("DELETE FROM extensions WHERE id = ?1", [id])?;
        Ok(())
    })?;
    let p = PathBuf::from(&item.path);
    if p.exists() && item.source != "unpacked-link" {
        let _ = std::fs::remove_dir_all(&p);
    }
    Ok(())
}

/// 从本地路径导入扩展（支持已解压目录、`.zip` 压缩包或 `.crx` 安装包）。
pub fn import_local(store: &Store, extensions_root: &Path, src: &Path) -> Result<ExtensionItem> {
    if !src.exists() {
        return Err(Error::Invalid(format!("找不到扩展文件或目录：{}", src.display())));
    }
    let id = Uuid::new_v4().to_string();
    let dest = extensions_root.join(&id);
    std::fs::create_dir_all(&dest)?;

    let source_kind = if src.is_dir() {
        copy_dir_recursive(src, &dest)?;
        "folder"
    } else {
        let bytes = std::fs::read(src)?;
        let zip_slice = strip_crx_header(&bytes)?;
        extract_zip(zip_slice, &dest)?;
        if src.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("crx")) {
            "crx"
        } else {
            "zip"
        }
    };

    let root = find_manifest_root(&dest).ok_or_else(|| {
        let _ = std::fs::remove_dir_all(&dest);
        Error::Invalid("扩展包里缺少 manifest.json".into())
    })?;
    let (name, version, description) = read_manifest_meta(&root)?;

    let item = ExtensionItem {
        id: id.clone(),
        name,
        version,
        description,
        path: root.to_string_lossy().into_owned(),
        enabled_by_default: true,
        source: source_kind.into(),
        created_at: now_ms(),
    };
    insert_extension(store, &item)?;
    Ok(item)
}

/// 从 Chrome 网上应用店按 32 位扩展 ID（或商店链接）下载 `.crx` 并解压安装。
pub async fn install_from_cws(
    store: &Store,
    extensions_root: &Path,
    id_or_url: &str,
) -> Result<ExtensionItem> {
    let ext_id = parse_cws_id(id_or_url)
        .ok_or_else(|| Error::Invalid("请输入有效的 32 位 Chrome 扩展 ID 或商店链接".into()))?;
    let url = format!(
        "https://clients2.google.com/service/update2/crx?response=redirect&prodversion=160.0.0.0&acceptformat=crx2,crx3&x=id%3D{ext_id}%26uc"
    );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| Error::Invalid(e.to_string()))?;
    let bytes = client
        .get(&url)
        .send()
        .await
        .map_err(|e| Error::Invalid(format!("下载 Chrome 商店扩展失败：{e}")))?
        .error_for_status()
        .map_err(|e| Error::Invalid(format!("Chrome 商店返回错误：{e}")))?
        .bytes()
        .await
        .map_err(|e| Error::Invalid(format!("读取扩展包失败：{e}")))?;

    let id = Uuid::new_v4().to_string();
    let dest = extensions_root.join(&id);
    std::fs::create_dir_all(&dest)?;
    let zip_slice = strip_crx_header(&bytes)?;
    if let Err(err) = extract_zip(zip_slice, &dest) {
        let _ = std::fs::remove_dir_all(&dest);
        return Err(err);
    }
    let root = find_manifest_root(&dest).ok_or_else(|| {
        let _ = std::fs::remove_dir_all(&dest);
        Error::Invalid("下载的扩展包缺少 manifest.json".into())
    })?;
    let (name, version, description) = read_manifest_meta(&root)?;
    let item = ExtensionItem {
        id,
        name,
        version,
        description,
        path: root.to_string_lossy().into_owned(),
        enabled_by_default: true,
        source: format!("cws:{ext_id}"),
        created_at: now_ms(),
    };
    insert_extension(store, &item)?;
    Ok(item)
}

/// 将内置网页翻译扩展写入环境目录，并注入主控 AI 桥接地址。
pub fn write_translator_extension(env_dir: &Path, bridge_url: Option<&str>) -> Result<PathBuf> {
    let dir = env_dir.join("bottreas-translator");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("manifest.json"), TRANSLATOR_MANIFEST)?;
    std::fs::write(dir.join("popup.html"), TRANSLATOR_POPUP_HTML)?;
    std::fs::write(dir.join("popup.js"), TRANSLATOR_POPUP_JS)?;
    let content =
        TRANSLATOR_CONTENT_JS.replace("__BOTTREAS_BRIDGE_URL__", bridge_url.unwrap_or(""));
    std::fs::write(dir.join("content.js"), content)?;
    Ok(dir)
}

/// 解析某个环境启动时应加载的全部扩展目录路径。
pub fn resolve_env_extension_dirs(
    store: &Store,
    env_extensions: &[String],
    env_dir: &Path,
    bridge_url: Option<&str>,
) -> Result<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    let translator_enabled = env_extensions.iter().any(|id| id == BUILTIN_TRANSLATOR_ID)
        || store.setting("builtin_translator_enabled")?.as_deref() == Some("true");
    if translator_enabled {
        dirs.push(write_translator_extension(env_dir, bridge_url)?);
    }

    let installed = list_extensions(store)?;
    for ext in installed {
        let selected = env_extensions.iter().any(|id| id == &ext.id) || ext.enabled_by_default;
        if selected {
            let p = PathBuf::from(&ext.path);
            if p.join("manifest.json").is_file() {
                dirs.push(p);
            }
        }
    }
    Ok(dirs)
}

pub fn parse_cws_id(input: &str) -> Option<String> {
    let s = input.trim();
    if s.len() == 32 && s.bytes().all(|b| (b'a'..=b'p').contains(&b)) {
        return Some(s.to_string());
    }
    for segment in s.split(['/', '?', '&', '#']) {
        if segment.len() == 32 && segment.bytes().all(|b| (b'a'..=b'p').contains(&b)) {
            return Some(segment.to_string());
        }
    }
    None
}

fn insert_extension(store: &Store, item: &ExtensionItem) -> Result<()> {
    store.with_conn(|conn| {
        conn.execute(
            "INSERT INTO extensions (id, name, version, description, path, enabled_by_default, source, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                item.id,
                item.name,
                item.version,
                item.description,
                item.path,
                i32::from(item.enabled_by_default),
                item.source,
                item.created_at,
            ],
        )?;
        Ok(())
    })
}

fn read_manifest_meta(dir: &Path) -> Result<(String, String, String)> {
    let raw = std::fs::read_to_string(dir.join("manifest.json"))?;
    let val: Value = serde_json::from_str(&raw)
        .map_err(|e| Error::Invalid(format!("manifest.json 解析失败：{e}")))?;
    let name = val["name"].as_str().unwrap_or("未命名扩展").trim().to_string();
    let version = val["version"].as_str().unwrap_or("0.0.0").trim().to_string();
    let description = val["description"].as_str().unwrap_or("").trim().to_string();
    Ok((name, version, description))
}

fn find_manifest_root(dir: &Path) -> Option<PathBuf> {
    if dir.join("manifest.json").is_file() {
        return Some(dir.to_path_buf());
    }
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() && p.join("manifest.json").is_file() {
            return Some(p);
        }
    }
    None
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else if ty.is_file() {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// 剥离 CRX2 / CRX3 头部，返回内嵌 ZIP 切片；普通 ZIP 直接原样返回。
pub fn strip_crx_header(bytes: &[u8]) -> Result<&[u8]> {
    if bytes.len() >= 4 && &bytes[0..4] == b"PK\x03\x04" {
        return Ok(bytes);
    }
    if bytes.len() < 12 || &bytes[0..4] != b"Cr24" {
        return Err(Error::Invalid("不支持的扩展包格式（需要 .zip 或 .crx）".into()));
    }
    let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let offset = match version {
        2 => {
            if bytes.len() < 16 {
                return Err(Error::Invalid("CRX2 头部不完整".into()));
            }
            let pk_len = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
            let sig_len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
            16 + pk_len + sig_len
        }
        3 => {
            let hdr_len = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
            12 + hdr_len
        }
        _ => return Err(Error::Invalid(format!("不支持的 CRX 版本：{version}"))),
    };
    if offset >= bytes.len() {
        return Err(Error::Invalid("CRX 偏移越界".into()));
    }
    Ok(&bytes[offset..])
}

/// 纯 Rust ZIP 解压（支持 Stored 与 Deflate，防路径穿越）。
pub fn extract_zip(data: &[u8], dest: &Path) -> Result<()> {
    // 定位 End of Central Directory (0x06054b50)
    let eocd_pos = (0..=data.len().saturating_sub(22))
        .rev()
        .find(|&i| &data[i..i + 4] == b"PK\x05\x06")
        .ok_or_else(|| Error::Invalid("ZIP 缺少中央目录结束标记".into()))?;
    let cd_count = u16::from_le_bytes([data[eocd_pos + 10], data[eocd_pos + 11]]) as usize;
    let cd_offset = u32::from_le_bytes([
        data[eocd_pos + 16],
        data[eocd_pos + 17],
        data[eocd_pos + 18],
        data[eocd_pos + 19],
    ]) as usize;

    let mut pos = cd_offset;
    for _ in 0..cd_count {
        if pos + 46 > data.len() || &data[pos..pos + 4] != b"PK\x01\x02" {
            return Err(Error::Invalid("ZIP 中央目录损坏".into()));
        }
        let method = u16::from_le_bytes([data[pos + 10], data[pos + 11]]);
        let comp_size =
            u32::from_le_bytes([data[pos + 20], data[pos + 21], data[pos + 22], data[pos + 23]])
                as usize;
        let name_len = u16::from_le_bytes([data[pos + 28], data[pos + 29]]) as usize;
        let extra_len = u16::from_le_bytes([data[pos + 30], data[pos + 31]]) as usize;
        let comment_len = u16::from_le_bytes([data[pos + 32], data[pos + 33]]) as usize;
        let local_offset =
            u32::from_le_bytes([data[pos + 42], data[pos + 43], data[pos + 44], data[pos + 45]])
                as usize;

        if pos + 46 + name_len > data.len() {
            return Err(Error::Invalid("ZIP 条目名越界".into()));
        }
        let raw_name = std::str::from_utf8(&data[pos + 46..pos + 46 + name_len])
            .map_err(|_| Error::Invalid("ZIP 文件名不是有效 UTF-8".into()))?;
        pos += 46 + name_len + extra_len + comment_len;

        let rel = safe_rel_path(raw_name)?;
        if raw_name.ends_with('/') {
            std::fs::create_dir_all(dest.join(&rel))?;
            continue;
        }
        if local_offset + 30 > data.len() || &data[local_offset..local_offset + 4] != b"PK\x03\x04"
        {
            return Err(Error::Invalid("ZIP 本地文件头损坏".into()));
        }
        let l_name_len =
            u16::from_le_bytes([data[local_offset + 26], data[local_offset + 27]]) as usize;
        let l_extra_len =
            u16::from_le_bytes([data[local_offset + 28], data[local_offset + 29]]) as usize;
        let start = local_offset + 30 + l_name_len + l_extra_len;
        let end =
            start.checked_add(comp_size).ok_or_else(|| Error::Invalid("ZIP 大小溢出".into()))?;
        if end > data.len() {
            return Err(Error::Invalid("ZIP 数据越界".into()));
        }
        let compressed = &data[start..end];
        let content = match method {
            0 => compressed.to_vec(),
            8 => {
                let mut dec = DeflateDecoder::new(compressed);
                let mut out = Vec::new();
                dec.read_to_end(&mut out)
                    .map_err(|e| Error::Invalid(format!("ZIP Deflate 解压失败：{e}")))?;
                out
            }
            _ => return Err(Error::Invalid(format!("不支持的 ZIP 压缩方式：{method}"))),
        };
        let target = dest.join(&rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target, &content)?;
    }
    Ok(())
}

fn safe_rel_path(raw: &str) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for comp in Path::new(raw).components() {
        match comp {
            Component::Normal(c) => out.push(c),
            Component::CurDir => {}
            _ => return Err(Error::Invalid(format!("拒绝不安全的压缩包路径：{raw}"))),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cws_ids_and_imports_unpacked_extension() {
        assert_eq!(
            parse_cws_id(
                "https://chromewebstore.google.com/detail/foo/cjpalhdlnbpafiamejdnhcphjbkeiagm?hl=zh"
            ),
            Some("cjpalhdlnbpafiamejdnhcphjbkeiagm".into())
        );
        assert!(parse_cws_id("invalid").is_none());

        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("test.db")).unwrap();
        let ext_src = dir.path().join("my-ext");
        std::fs::create_dir_all(&ext_src).unwrap();
        std::fs::write(
            ext_src.join("manifest.json"),
            r#"{"manifest_version":3,"name":"Demo Ext","version":"1.2.0","description":"desc"}"#,
        )
        .unwrap();

        let item = import_local(&store, &dir.path().join("exts"), &ext_src).unwrap();
        assert_eq!(item.name, "Demo Ext");
        assert_eq!(item.version, "1.2.0");
        assert_eq!(list_extensions(&store).unwrap().len(), 1);
    }
}
