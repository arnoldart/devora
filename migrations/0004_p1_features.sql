CREATE TABLE IF NOT EXISTS project_domains (
    project_id TEXT PRIMARY KEY,
    domain TEXT NOT NULL UNIQUE,
    updated_at TEXT NOT NULL,
    FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS service_autostart (
    service_instance_id TEXT PRIMARY KEY,
    created_at TEXT NOT NULL,
    FOREIGN KEY (service_instance_id) REFERENCES service_instances(id) ON DELETE CASCADE
);
