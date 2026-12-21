CREATE TABLE IF NOT EXISTS runtime_installations (
    id TEXT PRIMARY KEY,
    runtime_type TEXT NOT NULL,
    version TEXT NOT NULL,
    source TEXT NOT NULL,
    executable_path TEXT NOT NULL,
    install_dir TEXT,
    os TEXT NOT NULL,
    arch TEXT NOT NULL,
    is_default INTEGER NOT NULL DEFAULT 0,
    validation_status TEXT NOT NULL,
    last_validated_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_runtime_installations_type
    ON runtime_installations (runtime_type, is_default);
