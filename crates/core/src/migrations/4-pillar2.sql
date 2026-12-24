ALTER TABLE environments ADD COLUMN starred INTEGER NOT NULL DEFAULT 0;
ALTER TABLE environments ADD COLUMN extra_urls TEXT;
ALTER TABLE environments ADD COLUMN extensions TEXT;

ALTER TABLE proxies ADD COLUMN expires_at INTEGER;

CREATE TABLE env_accounts (
    id TEXT PRIMARY KEY,
    environment_id TEXT NOT NULL REFERENCES environments(id) ON DELETE CASCADE,
    site TEXT NOT NULL DEFAULT '',
    username TEXT NOT NULL,
    note TEXT NOT NULL DEFAULT '',
    has_totp INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

CREATE TABLE proxy_subscriptions (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    url TEXT NOT NULL,
    default_scheme TEXT NOT NULL DEFAULT 'http',
    last_fetched_at INTEGER,
    last_count INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

CREATE TABLE extensions (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    version TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    path TEXT NOT NULL,
    enabled_by_default INTEGER NOT NULL DEFAULT 0,
    source TEXT NOT NULL DEFAULT 'local',
    created_at INTEGER NOT NULL
);

CREATE TABLE rpa_flows (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    steps_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE rpa_schedules (
    id TEXT PRIMARY KEY,
    flow_id TEXT NOT NULL REFERENCES rpa_flows(id) ON DELETE CASCADE,
    env_ids_json TEXT NOT NULL,
    interval_secs INTEGER NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    last_run_at INTEGER,
    last_status TEXT,
    created_at INTEGER NOT NULL
);
