CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS service_instances (
    id TEXT PRIMARY KEY,
    service_type TEXT NOT NULL,
    name TEXT NOT NULL,
    source TEXT NOT NULL,
    version TEXT NOT NULL,
    binary_path TEXT NOT NULL,
    config_path TEXT,
    data_dir TEXT,
    ports_json TEXT NOT NULL,
    status TEXT NOT NULL,
    log_dir TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS process_records (
    id TEXT PRIMARY KEY,
    owner_type TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    pid INTEGER NOT NULL,
    process_start_token TEXT,
    executable_path TEXT NOT NULL,
    args_json TEXT NOT NULL,
    status TEXT NOT NULL,
    started_at TEXT NOT NULL,
    stopped_at TEXT,
    exit_code INTEGER
);

CREATE INDEX IF NOT EXISTS idx_process_records_owner
    ON process_records (owner_type, owner_id);

CREATE INDEX IF NOT EXISTS idx_process_records_status
    ON process_records (status);
