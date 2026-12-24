use bottreas_core::model::{EnvFilter, EnvInput, ProxyInput, Scheme};
use bottreas_core::overview::{Overview, Values};
use bottreas_core::secrets::{MemoryStore, SecretStore};
use bottreas_core::store::{Store, now_ms};

fn open() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("browser.db")).unwrap();
    (dir, store)
}

fn proxy_input() -> ProxyInput {
    ProxyInput {
        name: "香港".into(),
        scheme: Scheme::Socks5,
        host: "proxy.test".into(),
        port: 1080,
        username: Some("u".into()),
        password: Some("secret-pw".into()),
        expires_at: None,
    }
}

#[test]
fn environment_round_trips_and_survives_reopen() {
    let (dir, store) = open();
    let group = store.create_group("店铺").unwrap();
    let mut input = EnvInput::named("一号店");
    input.group_id = Some(group.id.clone());
    input.tags = vec!["小红书".into(), "主号".into(), "小红书".into()];
    let env = store.create_environment(&input).unwrap();
    assert_eq!(env.input.tags.len(), 2);
    drop(store);

    let store = Store::open(&dir.path().join("browser.db")).unwrap();
    assert_eq!(store.environment(&env.id).unwrap(), env);
    let by_tag = EnvFilter { tag: Some("主号".into()), ..Default::default() };
    assert_eq!(store.environments(&by_tag).unwrap().len(), 1);
    let other = EnvFilter { tag: Some("没有".into()), ..Default::default() };
    assert!(store.environments(&other).unwrap().is_empty());

    store.delete_group(&group.id).unwrap();
    assert_eq!(store.environment(&env.id).unwrap().input.group_id, None);
}

#[test]
fn trash_hides_and_restores() {
    let (_dir, store) = open();
    let env = store.create_environment(&EnvInput::named("a")).unwrap();
    store.set_deleted(&env.id, Some(now_ms())).unwrap();
    assert!(store.environments(&EnvFilter::default()).unwrap().is_empty());
    let trash = EnvFilter { deleted: true, ..Default::default() };
    assert_eq!(store.environments(&trash).unwrap().len(), 1);
    store.set_deleted(&env.id, None).unwrap();
    assert_eq!(store.environments(&EnvFilter::default()).unwrap().len(), 1);
}

#[test]
fn rejects_bad_input() {
    let (_dir, store) = open();
    let code = |input: &EnvInput| store.create_environment(input).unwrap_err().code();
    assert_eq!(code(&EnvInput::named("  ")), "invalid");
    let mut input = EnvInput::named("a");
    input.color = "red".into();
    assert_eq!(code(&input), "invalid");
    let mut input = EnvInput::named("a");
    input.start_url = Some("--no-sandbox".into());
    assert_eq!(code(&input), "invalid");
    let mut input = EnvInput::named("a");
    input.proxy_id = Some("missing".into());
    assert_eq!(code(&input), "not_found");
}

#[test]
fn proxy_in_use_cannot_be_deleted_even_from_trash() {
    let (_dir, store) = open();
    let proxy = store.create_proxy(&proxy_input()).unwrap();
    let mut input = EnvInput::named("a");
    input.proxy_id = Some(proxy.id.clone());
    let env = store.create_environment(&input).unwrap();
    store.set_deleted(&env.id, Some(now_ms())).unwrap();
    assert_eq!(store.delete_proxy(&proxy.id).unwrap_err().code(), "conflict");
    store.purge_environment(&env.id).unwrap();
    store.delete_proxy(&proxy.id).unwrap();
}

#[test]
fn check_result_does_not_count_as_proxy_change() {
    let (_dir, store) = open();
    let proxy = store.create_proxy(&proxy_input()).unwrap();
    store.record_check(&proxy.id, Some("1.2.3.4"), Some("HK")).unwrap();
    let checked = store.proxy(&proxy.id).unwrap();
    assert_eq!(checked.updated_at, proxy.updated_at);
    assert_eq!(checked.last_exit_ip.as_deref(), Some("1.2.3.4"));
    assert!(store.update_proxy(&proxy.id, &proxy_input()).unwrap().updated_at > proxy.updated_at);
}

#[test]
fn password_never_reaches_database_json_or_debug() {
    let (dir, store) = open();
    let proxy = store.create_proxy(&proxy_input()).unwrap();
    assert!(!serde_json::to_string(&proxy).unwrap().contains("password"));
    assert!(!format!("{:?}", proxy_input()).contains("secret-pw"));
    let bytes = std::fs::read(dir.path().join("browser.db")).unwrap();
    assert!(!bytes.windows(9).any(|w| w == b"secret-pw"));
}

#[test]
fn refuses_database_from_a_newer_app() {
    let (dir, store) = open();
    drop(store);
    let path = dir.path().join("browser.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.pragma_update(None, "user_version", 999).unwrap();
    drop(conn);
    assert!(Store::open(&path).is_err());
}

#[test]
fn memory_secrets() {
    let secrets = MemoryStore::default();
    secrets.delete("k").unwrap();
    secrets.set("k", "v").unwrap();
    assert_eq!(secrets.get("k").unwrap().as_deref(), Some("v"));
    secrets.delete("k").unwrap();
    assert_eq!(secrets.get("k").unwrap(), None);
}

#[test]
fn upgrading_keeps_data_and_overview_remembers_the_last_good_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("browser.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(include_str!("../src/schema.sql")).unwrap();
    conn.execute_batch(
        "INSERT INTO environments (id, name, color, created_at) VALUES ('e', '旧环境', '#4F7CFF', 1);
         PRAGMA user_version = 1;",
    )
    .unwrap();
    drop(conn);

    let store = Store::open(&path).unwrap();
    assert!(dir.path().join("browser.v1.bak").exists());
    assert_eq!(store.environment("e").unwrap().input.name, "旧环境");
    assert_eq!(store.overview("e").unwrap(), None);
    store.save_overview("e", None).unwrap();
    assert_eq!(store.overview("e").unwrap(), None);

    let values = Values { timezone: Some("Asia/Shanghai".into()), ..Default::default() };
    store.save_overview("e", Some(&values)).unwrap();
    let good = store.overview("e").unwrap().unwrap();
    assert!(!good.stale && good.rows.iter().any(|row| row.value == "Asia/Shanghai"));
    store.save_overview("e", None).unwrap();
    assert_eq!(store.overview("e").unwrap().unwrap(), Overview { stale: true, ..good });
    assert_eq!(store.overview("missing").unwrap_err().code(), "not_found");
}
