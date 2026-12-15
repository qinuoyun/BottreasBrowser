//! 经过真实的 Tauri IPC 调用命令，检查参数名和返回值与 COMMANDS.md 一致。

use std::sync::Arc;

use bottreas_core::manager::{Config, Manager};
use bottreas_core::secrets::MemoryStore;
use bottreas_desktop::api::ApiControl;
use bottreas_desktop::commands::{Desktop, handler};
use serde_json::{Value, json};
use tauri::WebviewWindow;
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{
    INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets,
};
use tauri::webview::InvokeRequest;

const DOC: &str = include_str!("../../COMMANDS.md");

struct Fixture {
    window: WebviewWindow<MockRuntime>,
    _app: tauri::App<MockRuntime>,
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let secrets = Arc::new(MemoryStore::default());
        let config = Config { data_dir: dir.path().into(), kernel: None, secrets: secrets.clone() };
        let manager = Manager::open(config).unwrap();
        let api = ApiControl::new(manager.clone(), secrets);
        let app = mock_builder()
            .invoke_handler(handler())
            .manage(Desktop { manager, api, log_dir: dir.path().join("logs") })
            .build(mock_context(noop_assets()))
            .unwrap();
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default());
        Self { window: window.build().unwrap(), _app: app, _dir: dir }
    }

    fn call(&self, command: &str, args: Value) -> Result<Value, Value> {
        let request = InvokeRequest {
            cmd: command.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: if cfg!(windows) { "http://tauri.localhost" } else { "tauri://localhost" }
                .parse()
                .unwrap(),
            body: InvokeBody::Json(args),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.into(),
        };
        get_ipc_response(&self.window, request).map(|body| body.deserialize().unwrap())
    }
}

fn environment(name: &str) -> Value {
    json!({"name": name, "color": "#4F7CFF", "group_id": null, "note": "", "proxy_id": null,
           "start_url": null, "tags": ["主号"]})
}

#[test]
fn every_documented_command_exists() {
    let f = Fixture::new();
    let commands: Vec<&str> = DOC
        .lines()
        .filter_map(|line| line.strip_prefix("| `")?.split_once("` |"))
        .map(|(name, _)| name)
        .filter(|name| name.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
        .collect();
    assert!(commands.len() > 20);
    // 会打开访达，不在测试里调用。
    for command in commands.into_iter().filter(|name| *name != "log_open_dir") {
        // 不带参数，存在的命令要么成功，要么抱怨参数。
        if let Err(Value::String(error)) = f.call(command, json!({})) {
            assert!(!error.contains("not found"), "{command}：{error}");
        }
    }
}

#[test]
fn environments_groups_and_trash() {
    let f = Fixture::new();
    let group = f.call("group_create", json!({"name": "美区"})).unwrap();
    let mut input = environment("一号店");
    input["group_id"] = group["id"].clone();
    let env = f.call("env_create", json!({"input": input})).unwrap();
    for (field, value) in [
        ("state", json!("stopped")),
        ("proxy_error", Value::Null),
        ("restart_required", json!(false)),
        ("kernel_major", Value::Null),
        ("group_id", group["id"].clone()),
        ("tags", json!(["主号"])),
    ] {
        assert_eq!(env.get(field), Some(&value), "{field}");
    }
    let id = &env["id"];

    input["name"] = json!("二号店");
    let updated = f.call("env_update", json!({"id": id, "input": input})).unwrap();
    assert_eq!(updated["name"], "二号店");
    let error = f.call("env_start", json!({"id": id})).unwrap_err();
    assert_eq!(error, json!({"code": "kernel_missing", "message": "还没有安装浏览器内核"}));
    assert_eq!(f.call("env_stop", json!({"id": id})), Ok(Value::Null));

    f.call("env_trash", json!({"id": id})).unwrap();
    let list = |deleted: bool| {
        let list = f.call("env_list", json!({"filter": {"deleted": deleted}})).unwrap();
        list.as_array().unwrap().len()
    };
    assert_eq!((list(false), list(true)), (0, 1));
    f.call("env_restore", json!({"id": id})).unwrap();
    assert_eq!((list(false), list(true)), (1, 0));
    assert_eq!(f.call("env_overview", json!({"id": id})), Ok(Value::Null));
    f.call("env_trash", json!({"id": id})).unwrap();
    f.call("env_purge", json!({"id": id})).unwrap();
    let error = f.call("env_overview", json!({"id": id})).unwrap_err();
    assert_eq!(error["code"], "not_found");
    assert_eq!((list(false), list(true)), (0, 0));

    f.call("group_delete", json!({"id": group["id"]})).unwrap();
    assert_eq!(f.call("group_list", json!({})), Ok(json!([])));
}

#[test]
fn proxies_never_return_the_password() {
    let f = Fixture::new();
    // 9 号端口上没有服务，连接会立即被拒绝。
    let mut input = json!({"name": "p", "scheme": "socks5", "host": "127.0.0.1", "port": 9,
                           "username": "u", "password": "secret-pw"});
    let proxy = f.call("proxy_create", json!({"input": input})).unwrap();
    assert!(!proxy.to_string().contains("secret-pw"));
    assert!(proxy.get("password").is_none());
    let id = &proxy["id"];

    let error = f.call("proxy_check", json!({"id": id})).unwrap_err();
    assert_eq!(error["code"], "proxy_connect");
    let checked = &f.call("proxy_list", json!({})).unwrap()[0];
    assert!(checked["last_check_at"].is_i64());
    assert_eq!(checked["last_exit_ip"], Value::Null);

    for id in [json!(null), id.clone()] {
        let error = f.call("proxy_test", json!({"input": input, "id": id})).unwrap_err();
        assert_eq!(error["code"], "proxy_connect");
    }
    input["password"] = Value::Null;
    input["name"] = json!("q");
    let updated = f.call("proxy_update", json!({"id": id, "input": input})).unwrap();
    assert_eq!(updated["name"], "q");
    f.call("proxy_delete", json!({"id": id})).unwrap();
}

#[test]
fn settings_api_and_kernel() {
    let f = Fixture::new();
    let url = json!({"url": "https://check.test/"});
    let settings = f.call("settings_set_check_url", url).unwrap();
    assert_eq!(settings["check_url"], "https://check.test/");
    let error = f.call("settings_set_check_url", json!({"url": "ftp://x"})).unwrap_err();
    assert_eq!(error["code"], "invalid");
    let settings = f.call("settings_set_check_url", json!({"url": null})).unwrap();
    assert_eq!(settings["check_url"], settings["default_check_url"]);
    assert_eq!(f.call("settings_get", json!({})).unwrap(), settings);
    assert!(settings["log_dir"].as_str().unwrap().ends_with("logs"));

    let status = f.call("api_status", json!({})).unwrap();
    assert_eq!(status, json!({"enabled": false, "port": 17890, "error": null}));
    assert_eq!(f.call("api_token", json!({})).unwrap_err()["code"], "conflict");

    let missing = json!({"state": "missing", "version": null, "latest": null, "progress": null});
    assert_eq!(f.call("kernel_status", json!({})).unwrap(), missing);
    assert_eq!(f.call("kernel_install", json!({})).unwrap_err()["code"], "network");
}
