CREATE TABLE groups (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  sort INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE proxies (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  scheme TEXT NOT NULL CHECK (scheme IN ('http', 'https', 'socks5')),
  host TEXT NOT NULL,
  port INTEGER NOT NULL,
  username TEXT,
  updated_at INTEGER NOT NULL,
  last_check_at INTEGER,
  last_exit_ip TEXT,
  last_exit_country TEXT
);
CREATE TABLE environments (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  color TEXT NOT NULL,
  group_id TEXT REFERENCES groups(id) ON DELETE SET NULL,
  note TEXT NOT NULL DEFAULT '',
  proxy_id TEXT REFERENCES proxies(id) ON DELETE RESTRICT,
  start_url TEXT,
  kernel_major INTEGER,
  created_at INTEGER NOT NULL,
  last_started_at INTEGER,
  deleted_at INTEGER
);
CREATE TABLE tags (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE
);
CREATE TABLE environment_tags (
  environment_id TEXT NOT NULL REFERENCES environments(id) ON DELETE CASCADE,
  tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  PRIMARY KEY (environment_id, tag_id)
);
CREATE TABLE settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
