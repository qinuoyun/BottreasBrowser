use serde::{Deserialize, Serialize};

use crate::fingerprint::FingerprintConfig;
use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Environment {
    pub id: String,
    #[serde(flatten)]
    pub input: EnvInput,
    pub kernel_major: Option<u32>,
    pub created_at: i64,
    pub last_started_at: Option<i64>,
    pub deleted_at: Option<i64>,
}

/// 用户能改的字段。创建和修改共用。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvInput {
    pub name: String,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub proxy_id: Option<String>,
    #[serde(default)]
    pub start_url: Option<String>,
    #[serde(default)]
    pub extra_urls: Vec<String>,
    #[serde(default)]
    pub starred: bool,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub fingerprint: Option<FingerprintConfig>,
}

fn default_color() -> String {
    "#4F7CFF".into()
}

impl EnvInput {
    pub fn named(name: &str) -> Self {
        Self {
            name: name.into(),
            color: default_color(),
            group_id: None,
            note: String::new(),
            proxy_id: None,
            start_url: None,
            extra_urls: vec![],
            starred: false,
            extensions: vec![],
            tags: vec![],
            fingerprint: None,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() || self.name.chars().count() > 64 {
            return Err(Error::Invalid("环境名称应为 1 到 64 个字".into()));
        }
        let hex = self.color.strip_prefix('#').unwrap_or("");
        if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(Error::Invalid("颜色应写成 #RRGGBB".into()));
        }
        if let Some(url) = &self.start_url
            && !url.starts_with("https://")
            && !url.starts_with("http://")
        {
            return Err(Error::Invalid("启动页只支持 http 和 https 地址".into()));
        }
        for url in &self.extra_urls {
            if !url.starts_with("https://") && !url.starts_with("http://") {
                return Err(Error::Invalid("附加启动网址只支持 http 和 https 地址".into()));
            }
        }
        if let Some(fp) = &self.fingerprint {
            fp.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct EnvFilter {
    pub group_id: Option<String>,
    pub tag: Option<String>,
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub sort: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scheme {
    Http,
    Https,
    Socks5,
}

impl Scheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Scheme::Http => "http",
            Scheme::Https => "https",
            Scheme::Socks5 => "socks5",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "http" => Some(Scheme::Http),
            "https" => Some(Scheme::Https),
            "socks5" => Some(Scheme::Socks5),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Proxy {
    pub id: String,
    #[serde(flatten)]
    pub input: ProxyInput,
    /// 连接信息最后一次修改的时间；检测结果变化不算。
    pub updated_at: i64,
    pub last_check_at: Option<i64>,
    pub last_exit_ip: Option<String>,
    pub last_exit_country: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProxyInput {
    pub name: String,
    pub scheme: Scheme,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub username: Option<String>,
    /// 只写不读。`None` 表示不改，空字符串表示清除。
    #[serde(default, skip_serializing)]
    pub password: Option<String>,
    /// 可选到期时间（Unix 毫秒时间戳）。
    #[serde(default)]
    pub expires_at: Option<i64>,
}

impl std::fmt::Debug for ProxyInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ProxyInput({}://{}:{})", self.scheme.as_str(), self.host, self.port)
    }
}

impl ProxyInput {
    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return Err(Error::Invalid("代理名称不能为空".into()));
        }
        let bad = |c: char| c.is_whitespace() || c.is_control() || "/@?#".contains(c);
        if self.host.is_empty() || self.host.contains(bad) || self.port == 0 {
            return Err(Error::Invalid("代理地址或端口不正确".into()));
        }
        let too_long = |v: &Option<String>| v.as_ref().is_some_and(|v| v.len() > 255);
        if too_long(&self.username) || too_long(&self.password) {
            return Err(Error::Invalid("代理用户名和密码不能超过 255 字节".into()));
        }
        Ok(())
    }
}
