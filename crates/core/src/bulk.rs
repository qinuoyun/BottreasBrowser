//! 环境批量创建、克隆、一键重置指纹与 CSV 导入导出。

use serde::{Deserialize, Serialize};

use crate::fingerprint::{self, OsProfile};
use crate::model::{EnvFilter, EnvInput, Environment};
use crate::store::Store;
use crate::{Error, Result};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchCreateInput {
    pub prefix: String,
    pub count: usize,
    #[serde(default)]
    pub start_index: Option<usize>,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub start_url: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub os: Option<OsProfile>,
    /// 若为 true，从可用代理池按轮询自动分配给每个新建环境。
    #[serde(default)]
    pub auto_assign_proxy: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CsvImportReport {
    pub created: Vec<Environment>,
    pub errors: Vec<String>,
}

pub const CSV_TEMPLATE: &str = "name,group,proxy,start_url,os,tags,note\n\
工作环境-1,北美,,https://example.com,windows11,\"北美;常用\",通用 Windows 指纹示例\n\
工作环境-2,欧洲,,https://example.org,macos_arm,\"欧洲\",通用 macOS 指纹示例\n";

pub fn batch_create(store: &Store, input: &BatchCreateInput) -> Result<Vec<Environment>> {
    if input.prefix.trim().is_empty() {
        return Err(Error::Invalid("名称前缀不能为空".into()));
    }
    if input.count == 0 || input.count > 200 {
        return Err(Error::Invalid("单次批量创建数量应在 1 到 200 之间".into()));
    }
    let os = input.os.unwrap_or(OsProfile::Windows11);
    let start_idx = input.start_index.unwrap_or(1);
    let proxies = if input.auto_assign_proxy { store.proxies()? } else { vec![] };
    let color = input.color.clone().unwrap_or_else(|| "#4F7CFF".into());

    let mut created = Vec::with_capacity(input.count);
    for i in 0..input.count {
        let num = start_idx + i;
        let proxy_id =
            if !proxies.is_empty() { Some(proxies[i % proxies.len()].id.clone()) } else { None };
        let mut env_input = EnvInput::named(&format!("{}-{num}", input.prefix.trim()));
        env_input.color = color.clone();
        env_input.group_id = input.group_id.clone();
        env_input.proxy_id = proxy_id;
        env_input.start_url = input.start_url.clone().filter(|u| !u.trim().is_empty());
        env_input.tags = input.tags.clone();
        env_input.fingerprint = Some(fingerprint::generate(os, None));
        created.push(store.create_environment(&env_input)?);
    }
    Ok(created)
}

/// 克隆环境：复制名称、颜色、分组、标签、启动页与扩展开关，但**清空代理绑定并生成全新指纹种子**，
/// 也不复制浏览器用户目录（Cookies / 登录态完全隔离）。
pub fn clone_environment(
    store: &Store,
    source_id: &str,
    new_name: Option<&str>,
) -> Result<Environment> {
    let src = store.environment(source_id)?;
    let mut input = src.input.clone();
    input.name = new_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| format!("{} (副本)", src.input.name));
    input.proxy_id = None;
    input.starred = false;
    let os = src.input.fingerprint.as_ref().map(|f| f.os).unwrap_or(OsProfile::Windows11);
    input.fingerprint = Some(fingerprint::generate(os, None));
    store.create_environment(&input)
}

/// 一键重置环境指纹：保留原 OS 类型（或按指定 OS），生成全新自洽种子与硬件指纹。
pub fn reset_fingerprint(
    store: &Store,
    env_id: &str,
    os: Option<OsProfile>,
) -> Result<Environment> {
    let env = store.environment(env_id)?;
    let target_os =
        os.or_else(|| env.input.fingerprint.as_ref().map(|f| f.os)).unwrap_or(OsProfile::Windows11);
    let mut input = env.input.clone();
    input.fingerprint = Some(fingerprint::generate(target_os, None));
    store.update_environment(env_id, &input)
}

/// 导出当前非回收站环境为 CSV 文本。
pub fn export_csv(store: &Store) -> Result<String> {
    let envs = store.environments(&EnvFilter::default())?;
    let groups = store.groups()?;
    let proxies = store.proxies()?;

    let mut out = String::from("name,group,proxy,start_url,os,tags,note\n");
    for env in envs {
        let group_name = env
            .input
            .group_id
            .as_deref()
            .and_then(|gid| groups.iter().find(|g| g.id == gid))
            .map(|g| g.name.as_str())
            .unwrap_or("");
        let proxy_name = env
            .input
            .proxy_id
            .as_deref()
            .and_then(|pid| proxies.iter().find(|p| p.id == pid))
            .map(|p| p.input.name.as_str())
            .unwrap_or("");
        let os_str = env
            .input
            .fingerprint
            .as_ref()
            .map(|f| match f.os {
                OsProfile::Windows11 => "windows11",
                OsProfile::Windows10 => "windows10",
                OsProfile::MacosArm => "macos_arm",
                OsProfile::MacosIntel => "macos_intel",
                OsProfile::LinuxX64 => "linux_x64",
            })
            .unwrap_or("windows11");
        let tags = env.input.tags.join(";");
        let fields = [
            env.input.name.as_str(),
            group_name,
            proxy_name,
            env.input.start_url.as_deref().unwrap_or(""),
            os_str,
            &tags,
            env.input.note.as_str(),
        ];
        out.push_str(&fields.iter().map(|f| csv_escape(f)).collect::<Vec<_>>().join(","));
        out.push('\n');
    }
    Ok(out)
}

/// 从 CSV 文本批量导入环境（不存在的分组会自动创建，代理按名称匹配）。
pub fn import_csv(store: &Store, csv_text: &str) -> Result<CsvImportReport> {
    let mut lines = csv_text.lines().filter(|l| !l.trim().is_empty());
    let Some(header_line) = lines.next() else {
        return Err(Error::Invalid("CSV 内容为空".into()));
    };
    let headers: Vec<String> = parse_csv_row(header_line.trim_start_matches('\u{feff}'))
        .into_iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();
    let col = |name: &str| headers.iter().position(|h| h == name);
    let Some(name_idx) = col("name") else {
        return Err(Error::Invalid("CSV 表头缺少必需的 name 列".into()));
    };

    let mut groups = store.groups()?;
    let proxies = store.proxies()?;
    let mut created = Vec::new();
    let mut errors = Vec::new();

    for (line_no, raw) in lines.enumerate() {
        let row = parse_csv_row(raw);
        let get = |idx: Option<usize>| -> String {
            idx.and_then(|i| row.get(i)).map(|s| s.trim().to_string()).unwrap_or_default()
        };
        let name = get(Some(name_idx));
        if name.is_empty() {
            errors.push(format!("第 {} 行：环境名称为空，已跳过", line_no + 2));
            continue;
        }
        let group_name = get(col("group"));
        let group_id = if group_name.is_empty() {
            None
        } else if let Some(g) = groups.iter().find(|g| g.name == group_name) {
            Some(g.id.clone())
        } else {
            match store.create_group(&group_name) {
                Ok(g) => {
                    let id = g.id.clone();
                    groups.push(g);
                    Some(id)
                }
                Err(e) => {
                    errors.push(format!("第 {} 行：创建分组失败：{e}", line_no + 2));
                    None
                }
            }
        };
        let proxy_name = get(col("proxy"));
        let proxy_id = if proxy_name.is_empty() {
            None
        } else {
            proxies.iter().find(|p| p.input.name == proxy_name).map(|p| p.id.clone())
        };
        let start_url = {
            let u = get(col("start_url"));
            if u.is_empty() { None } else { Some(u) }
        };
        let os = match get(col("os")).to_ascii_lowercase().as_str() {
            "windows10" | "win10" => OsProfile::Windows10,
            "macos_arm" | "mac_arm" | "macos" => OsProfile::MacosArm,
            "macos_intel" | "mac_intel" => OsProfile::MacosIntel,
            "linux_x64" | "linux" => OsProfile::LinuxX64,
            _ => OsProfile::Windows11,
        };
        let tags: Vec<String> = get(col("tags"))
            .split([';', '|'])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let note = get(col("note"));

        let mut env_input = EnvInput::named(&name);
        env_input.group_id = group_id;
        env_input.proxy_id = proxy_id;
        env_input.start_url = start_url;
        env_input.tags = tags;
        env_input.note = note;
        env_input.fingerprint = Some(fingerprint::generate(os, None));

        match store.create_environment(&env_input) {
            Ok(env) => created.push(env),
            Err(e) => errors.push(format!("第 {} 行（{name}）：{e}", line_no + 2)),
        }
    }
    Ok(CsvImportReport { created, errors })
}

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

fn parse_csv_row(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    let mut in_quotes = false;
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            in_quotes = true;
        } else if c == ',' {
            fields.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    fields.push(cur);
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_create_clone_reset_and_csv_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("test.db")).unwrap();

        let created = batch_create(
            &store,
            &BatchCreateInput {
                prefix: "店铺".into(),
                count: 3,
                start_index: Some(1),
                group_id: None,
                color: None,
                start_url: Some("https://example.com".into()),
                tags: vec!["测试".into()],
                os: Some(OsProfile::Windows11),
                auto_assign_proxy: false,
            },
        )
        .unwrap();
        assert_eq!(created.len(), 3);
        assert_eq!(created[0].input.name, "店铺-1");

        let cloned = clone_environment(&store, &created[0].id, None).unwrap();
        assert!(cloned.input.proxy_id.is_none());
        assert_ne!(
            cloned.input.fingerprint.as_ref().unwrap().seed,
            created[0].input.fingerprint.as_ref().unwrap().seed
        );

        let reset = reset_fingerprint(&store, &created[0].id, Some(OsProfile::MacosArm)).unwrap();
        assert_eq!(reset.input.fingerprint.as_ref().unwrap().os, OsProfile::MacosArm);

        let csv = export_csv(&store).unwrap();
        let store2 = Store::open(&dir.path().join("test2.db")).unwrap();
        let report = import_csv(&store2, &csv).unwrap();
        assert_eq!(report.created.len(), 4);
        assert!(report.errors.is_empty());
    }
}
