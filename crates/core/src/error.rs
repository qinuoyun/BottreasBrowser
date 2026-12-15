use serde::Serialize;

/// 代理失败的原因。界面要能区分，所以不合并成一句话。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum ProxyError {
    #[error("代理用户名或密码不正确")]
    Auth,
    #[error("连接不上代理：{0}")]
    Connect(String),
    #[error("连接代理超时")]
    Timeout,
    #[error("代理拒绝了请求：{0}")]
    Refused(String),
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("找不到{0}")]
    NotFound(&'static str),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Proxy(#[from] ProxyError),
    #[error("{0}")]
    Browser(String),
    #[error("还没有安装浏览器内核")]
    KernelMissing,
    #[error("下载失败：{0}")]
    Network(String),
    #[error("端口 {0} 已被其他程序占用")]
    PortInUse(u16),
    #[error("无法访问系统钥匙串：{0}")]
    Secret(String),
    #[error("数据库错误：{0}")]
    Db(#[from] rusqlite::Error),
    #[error("文件错误：{0}")]
    Io(#[from] std::io::Error),
}

impl Error {
    /// 给 API 调用方判断用的稳定代码。
    pub fn code(&self) -> &'static str {
        match self {
            Error::NotFound(_) => "not_found",
            Error::Conflict(_) => "conflict",
            Error::Invalid(_) => "invalid",
            Error::Proxy(ProxyError::Auth) => "proxy_auth",
            Error::Proxy(ProxyError::Connect(_)) => "proxy_connect",
            Error::Proxy(ProxyError::Timeout) => "proxy_timeout",
            Error::Proxy(ProxyError::Refused(_)) => "proxy_refused",
            Error::Browser(_) => "browser",
            Error::KernelMissing => "kernel_missing",
            Error::Network(_) => "network",
            Error::PortInUse(_) => "port_in_use",
            Error::Secret(_) => "secret",
            Error::Db(_) => "database",
            Error::Io(_) => "io",
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;
