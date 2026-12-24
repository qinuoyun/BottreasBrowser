//! 本机 HTTP API。只有调用 `serve` 才会监听端口。

mod error;
mod guard;
mod relay;
mod routes;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, RwLock};

use axum::Router;
use axum::middleware::{from_fn, from_fn_with_state};
use axum::routing::{any, get, post};
use bottreas_core::manager::Manager;
use bottreas_core::secrets::SecretStore;
use bottreas_core::{Error, Result};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use uuid::Uuid;

pub const DEFAULT_PORT: u16 = 17890;
const TOKEN_KEY: &str = "api-token";

#[derive(Clone)]
pub(crate) struct Api {
    manager: Arc<Manager>,
    token: Arc<RwLock<String>>,
    port: u16,
    /// `Server` 丢弃后，发送端随之消失。
    open: watch::Receiver<()>,
}

/// 正在运行的 API。丢弃它会停止监听，并断开已经连上的客户端。
pub struct Server {
    addr: SocketAddr,
    token: Arc<RwLock<String>>,
    secrets: Arc<dyn SecretStore>,
    task: JoinHandle<()>,
    _open: watch::Sender<()>,
}

impl Server {
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn token(&self) -> String {
        self.token.read().unwrap().clone()
    }

    /// 换一个令牌，旧的立即失效。
    pub fn rotate_token(&self) -> Result<String> {
        let token = new_token();
        self.secrets.set(TOKEN_KEY, &token)?;
        *self.token.write().unwrap() = token.clone();
        Ok(token)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn new_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// 端口传 0 表示随机。
pub async fn serve(
    manager: Arc<Manager>,
    secrets: Arc<dyn SecretStore>,
    port: u16,
) -> Result<Server> {
    let token = match secrets.get(TOKEN_KEY)? {
        Some(token) => token,
        None => {
            let token = new_token();
            secrets.set(TOKEN_KEY, &token)?;
            token
        }
    };
    let listener =
        TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await.map_err(|e| match e.kind() {
            std::io::ErrorKind::AddrInUse => Error::PortInUse(port),
            _ => e.into(),
        })?;
    let addr = listener.local_addr()?;
    let token = Arc::new(RwLock::new(token));
    let (_open, open) = watch::channel(());
    let app = router(Api { manager, token: token.clone(), port: addr.port(), open });
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok(Server { addr, token, secrets, task, _open })
}

fn router(api: Api) -> Router {
    use routes::*;
    let authorized = Router::new()
        .route("/v1/environments", get(list_environments).post(create_environment))
        .route("/v1/environments/batch-create", post(batch_create_environments))
        .route("/v1/environments/batch-proxy", post(batch_set_proxy))
        .route("/v1/environments/batch-group", post(batch_set_group))
        .route("/v1/environments/batch-tags", post(batch_add_tags))
        .route("/v1/environments/export-csv", get(export_environments_csv))
        .route("/v1/environments/import-csv", post(import_environments_csv))
        .route("/v1/environments/broadcast-url", post(broadcast_open_url))
        .route(
            "/v1/environments/{id}",
            get(get_environment).patch(update_environment).delete(trash_environment),
        )
        .route("/v1/environments/{id}/start", post(start_environment))
        .route("/v1/environments/{id}/stop", post(stop_environment))
        .route("/v1/environments/{id}/clone", post(clone_environment))
        .route("/v1/environments/{id}/reset-fingerprint", post(reset_fingerprint))
        .route("/v1/environments/{id}/star", post(set_starred))
        .route("/v1/environments/{id}/cookies", get(export_cookies).post(import_cookies))
        .route("/v1/environments/{id}/accounts", get(list_accounts).post(create_account))
        .route("/v1/accounts/{id}", axum::routing::delete(delete_account))
        .route("/v1/accounts/{id}/totp", get(account_totp))
        .route("/v1/proxies", get(list_proxies).post(create_proxy))
        .route("/v1/proxies/auto-assign", post(auto_assign_proxies))
        .route("/v1/proxies/{id}", axum::routing::patch(update_proxy).delete(delete_proxy))
        .route("/v1/proxies/{id}/check", post(check_proxy))
        .route(
            "/v1/proxy-subscriptions",
            get(list_proxy_subscriptions).post(create_proxy_subscription),
        )
        .route("/v1/proxy-subscriptions/{id}", axum::routing::delete(delete_proxy_subscription))
        .route("/v1/proxy-subscriptions/{id}/pull", post(pull_proxy_subscription))
        .route("/v1/extensions", get(list_extensions))
        .route("/v1/extensions/import", post(import_extension_local))
        .route("/v1/extensions/cws", post(install_extension_cws))
        .route("/v1/extensions/{id}", axum::routing::delete(delete_extension))
        .route("/v1/rpa/flows", get(list_rpa_flows).post(create_rpa_flow))
        .route("/v1/rpa/flows/{id}", axum::routing::delete(delete_rpa_flow))
        .route("/v1/rpa/flows/{id}/run/{env_id}", post(run_rpa_flow))
        .route("/v1/windows/tile", post(tile_windows))
        .route("/v1/sync/status", get(sync_status))
        .route("/v1/sync/start", post(sync_start))
        .route("/v1/sync/stop", post(sync_stop))
        .route("/v1/openapi.json", get(openapi_spec))
        .route("/v1/mcp/servers", get(list_mcp_servers).post(create_mcp_server))
        .route(
            "/v1/mcp/servers/{id}",
            axum::routing::patch(update_mcp_server).delete(delete_mcp_server),
        )
        .route("/v1/mcp/servers/{id}/discover", post(discover_mcp_server))
        .route("/v1/mcp/servers/{id}/call", post(call_mcp_tool))
        .route("/v1/mcp/tools", get(list_mcp_tools))
        .route("/v1/fingerprint/templates", get(list_fingerprint_templates))
        .route("/v1/fingerprint/generate", post(generate_fingerprint))
        .route("/v1/fingerprint/validate", post(validate_fingerprint))
        .fallback(not_found)
        .method_not_allowed_fallback(not_found)
        .layer(from_fn_with_state(api.clone(), guard::require_token));
    Router::new()
        // 凭票据进入，不看令牌：很多调试客户端只接受一个地址。
        .route("/v1/environments/{id}/cdp", any(relay::connect))
        .merge(authorized)
        .layer(from_fn(guard::uniform_errors))
        .layer(from_fn_with_state(api.clone(), guard::local_only))
        .with_state(api)
}
