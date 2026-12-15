//! 本机 API 的开关。配置存在设置表里，令牌在钥匙串里。

use std::sync::Arc;

use bottreas_api::{DEFAULT_PORT, Server, serve};
use bottreas_core::manager::Manager;
use bottreas_core::secrets::SecretStore;
use bottreas_core::{Error, Result};
use serde::Serialize;
use tokio::sync::{MappedMutexGuard, Mutex, MutexGuard};

use crate::commands::CommandError;

const ENABLED_KEY: &str = "api_enabled";
const PORT_KEY: &str = "api_port";

#[derive(Debug, Clone, Serialize)]
pub struct ApiStatus {
    enabled: bool,
    port: u16,
    /// 已开启但没能监听的原因。
    error: Option<CommandError>,
}

pub struct ApiControl {
    manager: Arc<Manager>,
    secrets: Arc<dyn SecretStore>,
    state: Mutex<Option<State>>,
}

struct State {
    status: ApiStatus,
    server: Option<Server>,
}

impl ApiControl {
    pub fn new(manager: Arc<Manager>, secrets: Arc<dyn SecretStore>) -> Self {
        Self { manager, secrets, state: Mutex::default() }
    }

    /// 第一次访问时按保存的配置启动，所以界面不会看到启动到一半的状态。
    async fn state(&self) -> Result<MappedMutexGuard<'_, State>> {
        let mut guard = self.state.lock().await;
        if guard.is_none() {
            let store = &self.manager.store;
            let enabled = store.setting(ENABLED_KEY)?.as_deref() == Some("true");
            let port = store.setting(PORT_KEY)?.and_then(|p| p.parse().ok());
            let port = port.unwrap_or(DEFAULT_PORT);
            let (server, error) = match enabled {
                true => match self.serve(port).await {
                    Ok(server) => (Some(server), None),
                    Err(error) => {
                        log::warn!("本机 API 没能启动：{}", error.code());
                        (None, Some(error.into()))
                    }
                },
                false => (None, None),
            };
            *guard = Some(State { status: ApiStatus { enabled, port, error }, server });
        }
        Ok(MutexGuard::map(guard, |state| state.as_mut().expect("上面已经填好")))
    }

    async fn serve(&self, port: u16) -> Result<Server> {
        serve(self.manager.clone(), self.secrets.clone(), port).await
    }

    pub async fn status(&self) -> Result<ApiStatus> {
        Ok(self.state().await?.status.clone())
    }

    /// 新配置可用才替换旧的；失败时原来的配置和监听都不变。
    pub async fn configure(&self, enabled: bool, port: u16) -> Result<ApiStatus> {
        if port == 0 {
            return Err(Error::Invalid("端口应为 1 到 65535".into()));
        }
        let mut state = self.state().await?;
        let keep = enabled && state.server.as_ref().is_some_and(|s| s.port() == port);
        let server = if enabled && !keep { Some(self.serve(port).await?) } else { None };
        self.manager.store.set_setting(PORT_KEY, &port.to_string())?;
        self.manager.store.set_setting(ENABLED_KEY, &enabled.to_string())?;
        if !keep {
            state.server = server;
        }
        state.status = ApiStatus { enabled, port, error: None };
        Ok(state.status.clone())
    }

    pub async fn token(&self) -> Result<String> {
        Ok(running(&*self.state().await?)?.token())
    }

    pub async fn rotate_token(&self) -> Result<String> {
        running(&*self.state().await?)?.rotate_token()
    }

    /// 退出应用时断开所有客户端，不改保存的配置。
    pub async fn close(&self) {
        if let Some(state) = self.state.lock().await.as_mut() {
            state.server = None;
        }
    }
}

fn running(state: &State) -> Result<&Server> {
    state.server.as_ref().ok_or_else(|| Error::Conflict("本机 API 没有开启".into()))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use bottreas_core::manager::Config;
    use bottreas_core::secrets::MemoryStore;
    use tokio::net::{TcpListener, TcpStream};

    use super::*;

    fn control(dir: &Path) -> ApiControl {
        let secrets = Arc::new(MemoryStore::default());
        let config = Config { data_dir: dir.into(), kernel: None, secrets: secrets.clone() };
        ApiControl::new(Manager::open(config).unwrap(), secrets)
    }

    async fn free_port() -> u16 {
        TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port()
    }

    async fn listening(port: u16) -> bool {
        TcpStream::connect(("127.0.0.1", port)).await.is_ok()
    }

    #[tokio::test]
    async fn is_off_by_default_and_hides_the_token() {
        let dir = tempfile::tempdir().unwrap();
        let api = control(dir.path());
        let status = api.status().await.unwrap();
        assert!(!status.enabled);
        assert_eq!(status.port, DEFAULT_PORT);
        assert_eq!(api.token().await.unwrap_err().code(), "conflict");
        assert_eq!(api.rotate_token().await.unwrap_err().code(), "conflict");
        assert_eq!(api.configure(true, 0).await.unwrap_err().code(), "invalid");
    }

    #[tokio::test]
    async fn a_failed_change_keeps_the_old_listener() {
        let dir = tempfile::tempdir().unwrap();
        let api = control(dir.path());
        let port = free_port().await;
        api.configure(true, port).await.unwrap();
        let token = api.token().await.unwrap();

        let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let taken_port = taken.local_addr().unwrap().port();
        assert_eq!(api.configure(true, taken_port).await.unwrap_err().code(), "port_in_use");
        assert_eq!(api.status().await.unwrap().port, port);
        assert!(listening(port).await);

        // 重复保存同一个端口不会和自己冲突；换端口后旧的不再监听，令牌不变。
        api.configure(true, port).await.unwrap();
        let next = free_port().await;
        api.configure(true, next).await.unwrap();
        assert!(listening(next).await);
        assert!(!listening(port).await);
        assert_eq!(api.token().await.unwrap(), token);
        assert_ne!(api.rotate_token().await.unwrap(), token);

        api.configure(false, next).await.unwrap();
        assert!(!listening(next).await);
    }

    #[tokio::test]
    async fn restores_the_saved_choice_and_reports_a_taken_port() {
        let dir = tempfile::tempdir().unwrap();
        let port = free_port().await;
        control(dir.path()).configure(true, port).await.unwrap();

        // 旧的监听随对象丢弃而关闭，让出端口需要一点时间。
        while listening(port).await {
            tokio::task::yield_now().await;
        }
        let blocker = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
        let status = control(dir.path()).status().await.unwrap();
        assert!(status.enabled);
        assert_eq!(status.error.unwrap().code, "port_in_use");

        drop(blocker);
        let api = control(dir.path());
        assert!(api.status().await.unwrap().error.is_none());
        assert!(listening(port).await);
        api.close().await;
        assert!(api.status().await.unwrap().enabled);
    }
}
