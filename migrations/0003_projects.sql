CREATE TABLE IF NOT EXISTS projects (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE,
    last_opened_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS project_runtimes (
    project_id TEXT NOT NULL,
    runtime_type TEXT NOT NULL,
    runtime_installation_id TEXT NOT NULL,
    PRIMARY KEY (project_id, runtime_type),
    FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE,
    FOREIGN KEY (runtime_installation_id) REFERENCES runtime_installations(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS project_services (
    project_id TEXT NOT NULL,
    service_instance_id TEXT NOT NULL,
    PRIMARY KEY (project_id, service_instance_id),
    FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE,
    FOREIGN KEY (service_instance_id) REFERENCES service_instances(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_projects_last_opened
    ON projects (last_opened_at DESC, updated_at DESC);

CREATE INDEX IF NOT EXISTS idx_project_runtimes_installation
    ON project_runtimes (runtime_installation_id);

CREATE INDEX IF NOT EXISTS idx_project_services_instance
    ON project_services (service_instance_id);
