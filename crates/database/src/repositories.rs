use devora_domain::{
    AppSetting, InstallSource, ProcessRecord, ProcessStatus, Project, ProjectRuntimePin,
    ProjectServiceLink, RuntimeInstallation, RuntimeType, ServiceInstance, ServicePort,
    ServiceStatus, ServiceType, ValidationStatus,
};
use rusqlite::{params, Connection, OptionalExtension, Params, Row};

use crate::error::DatabaseError;
use crate::migrations::now_rfc3339;

fn parse_column<T>(
    column: &'static str,
    value: String,
    parser: impl FnOnce(&str) -> Option<T>,
) -> Result<T, DatabaseError> {
    parser(&value).ok_or(DatabaseError::InvalidColumnValue { column, value })
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

pub struct SettingsRepository<'a> {
    conn: &'a Connection,
}

impl<'a> SettingsRepository<'a> {
    pub(crate) fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn get(&self, key: &str) -> Result<Option<String>, DatabaseError> {
        self.conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                [key],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn set(&self, key: &str, value: &str) -> Result<(), DatabaseError> {
        self.conn.execute(
            "INSERT INTO app_settings (key, value, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET
                 value = excluded.value,
                 updated_at = excluded.updated_at",
            params![key, value, now_rfc3339()],
        )?;
        Ok(())
    }

    pub fn list_all(&self) -> Result<Vec<AppSetting>, DatabaseError> {
        let mut stmt = self
            .conn
            .prepare("SELECT key, value, updated_at FROM app_settings ORDER BY key")?;
        let rows = stmt.query_map([], |row| {
            Ok(AppSetting {
                key: row.get(0)?,
                value: row.get(1)?,
                updated_at: row.get(2)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Remove all user preferences while keeping first-run/platform metadata.
    pub fn clear_preferences(&self) -> Result<usize, DatabaseError> {
        let removed = self.conn.execute(
            "DELETE FROM app_settings
             WHERE key NOT IN (
                 'app.first_run_at',
                 'app.version',
                 'platform.os',
                 'platform.arch'
             )",
            [],
        )?;
        Ok(removed)
    }
}

// ---------------------------------------------------------------------------
// Services
// ---------------------------------------------------------------------------

pub struct ServiceRepository<'a> {
    conn: &'a Connection,
}

struct ServiceRow {
    id: String,
    service_type: String,
    name: String,
    source: String,
    version: String,
    binary_path: String,
    config_path: Option<String>,
    data_dir: Option<String>,
    ports_json: String,
    status: String,
    log_dir: String,
    is_active: bool,
    created_at: String,
    updated_at: String,
}

const SERVICE_COLUMNS: &str = "id, service_type, name, source, version, binary_path, \
     config_path, data_dir, ports_json, status, log_dir, is_active, created_at, updated_at";

impl ServiceRow {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            service_type: row.get(1)?,
            name: row.get(2)?,
            source: row.get(3)?,
            version: row.get(4)?,
            binary_path: row.get(5)?,
            config_path: row.get(6)?,
            data_dir: row.get(7)?,
            ports_json: row.get(8)?,
            status: row.get(9)?,
            log_dir: row.get(10)?,
            is_active: row.get::<_, i64>(11)? != 0,
            created_at: row.get(12)?,
            updated_at: row.get(13)?,
        })
    }

    fn into_domain(self) -> Result<ServiceInstance, DatabaseError> {
        let service_type = parse_column("service_type", self.service_type, ServiceType::parse)?;
        let source = parse_column("source", self.source, InstallSource::parse)?;
        let status = parse_column("status", self.status, ServiceStatus::parse)?;
        let ports: Vec<ServicePort> = serde_json::from_str(&self.ports_json)?;
        Ok(ServiceInstance {
            id: self.id,
            service_type,
            name: self.name,
            source,
            version: self.version,
            binary_path: self.binary_path,
            config_path: self.config_path,
            data_dir: self.data_dir,
            ports,
            status,
            log_dir: self.log_dir,
            is_active: self.is_active,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

impl<'a> ServiceRepository<'a> {
    pub(crate) fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn upsert(&self, instance: &ServiceInstance) -> Result<(), DatabaseError> {
        let ports_json = serde_json::to_string(&instance.ports)?;
        self.conn.execute(
            "INSERT INTO service_instances (
                 id, service_type, name, source, version, binary_path, config_path,
                 data_dir, ports_json, status, log_dir, is_active, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(id) DO UPDATE SET
                 service_type = excluded.service_type,
                 name = excluded.name,
                 source = excluded.source,
                 version = excluded.version,
                 binary_path = excluded.binary_path,
                 config_path = excluded.config_path,
                 data_dir = excluded.data_dir,
                 ports_json = excluded.ports_json,
                 status = excluded.status,
                 log_dir = excluded.log_dir,
                 is_active = excluded.is_active,
                 updated_at = excluded.updated_at",
            params![
                instance.id,
                instance.service_type.as_str(),
                instance.name,
                instance.source.as_str(),
                instance.version,
                instance.binary_path,
                instance.config_path,
                instance.data_dir,
                ports_json,
                instance.status.as_str(),
                instance.log_dir,
                i64::from(instance.is_active),
                instance.created_at,
                instance.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<ServiceInstance>, DatabaseError> {
        let sql = format!("SELECT {SERVICE_COLUMNS} FROM service_instances ORDER BY name, id");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], ServiceRow::from_row)?;
        let raw = rows.collect::<Result<Vec<_>, _>>()?;
        raw.into_iter().map(ServiceRow::into_domain).collect()
    }

    pub fn find_by_id(&self, id: &str) -> Result<Option<ServiceInstance>, DatabaseError> {
        let sql = format!("SELECT {SERVICE_COLUMNS} FROM service_instances WHERE id = ?1");
        let row = self
            .conn
            .query_row(&sql, [id], ServiceRow::from_row)
            .optional()?;
        row.map(ServiceRow::into_domain).transpose()
    }

    pub fn update_status(&self, id: &str, status: ServiceStatus) -> Result<bool, DatabaseError> {
        let updated = self.conn.execute(
            "UPDATE service_instances SET status = ?1, updated_at = ?2 WHERE id = ?3",
            params![status.as_str(), now_rfc3339(), id],
        )?;
        Ok(updated > 0)
    }

    pub fn set_active(&self, id: &str) -> Result<bool, DatabaseError> {
        let Some(target) = self.find_by_id(id)? else {
            return Ok(false);
        };
        let now = now_rfc3339();
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE service_instances SET is_active = 0, updated_at = ?1 WHERE service_type = ?2",
            params![now, target.service_type.as_str()],
        )?;
        tx.execute(
            "UPDATE service_instances SET is_active = 1, updated_at = ?1 WHERE id = ?2",
            params![now, id],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn delete(&self, id: &str) -> Result<bool, DatabaseError> {
        let existing = self.find_by_id(id)?;
        let deleted = self
            .conn
            .execute("DELETE FROM service_instances WHERE id = ?1", [id])?;
        if deleted > 0 {
            if let Some(removed) = existing {
                if removed.is_active {
                    // Promote another remaining sibling of the same service_type if any exist.
                    let next_id: Option<String> = self
                        .conn
                        .query_row(
                            "SELECT id FROM service_instances
                             WHERE service_type = ?1
                             ORDER BY CASE status WHEN 'running' THEN 0 ELSE 1 END, created_at ASC, id ASC
                             LIMIT 1",
                            [removed.service_type.as_str()],
                            |row| row.get(0),
                        )
                        .optional()?;
                    if let Some(next_id) = next_id {
                        let _ = self.set_active(&next_id);
                    }
                }
            }
        }
        Ok(deleted > 0)
    }

    pub fn set_auto_start(&self, id: &str, enabled: bool) -> Result<bool, DatabaseError> {
        let exists: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM service_instances WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(false);
        }
        if enabled {
            self.conn.execute(
                "INSERT OR IGNORE INTO service_autostart (service_instance_id, created_at)
                 VALUES (?1, ?2)",
                params![id, now_rfc3339()],
            )?;
        } else {
            self.conn.execute(
                "DELETE FROM service_autostart WHERE service_instance_id = ?1",
                [id],
            )?;
        }
        Ok(true)
    }

    pub fn auto_start_ids(&self) -> Result<Vec<String>, DatabaseError> {
        let mut stmt = self
            .conn
            .prepare("SELECT service_instance_id FROM service_autostart ORDER BY created_at, service_instance_id")?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

// ---------------------------------------------------------------------------
// Processes
// ---------------------------------------------------------------------------

pub struct ProcessRepository<'a> {
    conn: &'a Connection,
}

struct ProcessRow {
    id: String,
    owner_type: String,
    owner_id: String,
    pid: i64,
    process_start_token: Option<String>,
    executable_path: String,
    args_json: String,
    status: String,
    started_at: String,
    stopped_at: Option<String>,
    exit_code: Option<i32>,
}

const PROCESS_COLUMNS: &str = "id, owner_type, owner_id, pid, process_start_token, \
     executable_path, args_json, status, started_at, stopped_at, exit_code";

impl ProcessRow {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            owner_type: row.get(1)?,
            owner_id: row.get(2)?,
            pid: row.get(3)?,
            process_start_token: row.get(4)?,
            executable_path: row.get(5)?,
            args_json: row.get(6)?,
            status: row.get(7)?,
            started_at: row.get(8)?,
            stopped_at: row.get(9)?,
            exit_code: row.get(10)?,
        })
    }

    fn into_domain(self) -> Result<ProcessRecord, DatabaseError> {
        let status = parse_column("status", self.status, ProcessStatus::parse)?;
        let args: Vec<String> = serde_json::from_str(&self.args_json)?;
        let pid = u32::try_from(self.pid).map_err(|_| DatabaseError::InvalidColumnValue {
            column: "pid",
            value: self.pid.to_string(),
        })?;
        Ok(ProcessRecord {
            id: self.id,
            owner_type: self.owner_type,
            owner_id: self.owner_id,
            pid,
            process_start_token: self.process_start_token,
            executable_path: self.executable_path,
            args,
            status,
            started_at: self.started_at,
            stopped_at: self.stopped_at,
            exit_code: self.exit_code,
        })
    }
}

impl<'a> ProcessRepository<'a> {
    pub(crate) fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn insert(&self, record: &ProcessRecord) -> Result<(), DatabaseError> {
        let args_json = serde_json::to_string(&record.args)?;
        self.conn.execute(
            "INSERT INTO process_records (
                 id, owner_type, owner_id, pid, process_start_token, executable_path,
                 args_json, status, started_at, stopped_at, exit_code
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                record.id,
                record.owner_type,
                record.owner_id,
                i64::from(record.pid),
                record.process_start_token,
                record.executable_path,
                args_json,
                record.status.as_str(),
                record.started_at,
                record.stopped_at,
                record.exit_code,
            ],
        )?;
        Ok(())
    }

    /// Records whose process may still be alive and must be reconciled on startup.
    pub fn find_active(&self) -> Result<Vec<ProcessRecord>, DatabaseError> {
        let sql = format!(
            "SELECT {PROCESS_COLUMNS} FROM process_records
             WHERE status IN ('starting', 'running', 'stopping')
             ORDER BY started_at, id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], ProcessRow::from_row)?;
        let raw = rows.collect::<Result<Vec<_>, _>>()?;
        raw.into_iter().map(ProcessRow::into_domain).collect()
    }

    pub fn find_by_owner(
        &self,
        owner_type: &str,
        owner_id: &str,
    ) -> Result<Vec<ProcessRecord>, DatabaseError> {
        let sql = format!(
            "SELECT {PROCESS_COLUMNS} FROM process_records
             WHERE owner_type = ?1 AND owner_id = ?2
             ORDER BY started_at, id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![owner_type, owner_id], ProcessRow::from_row)?;
        let raw = rows.collect::<Result<Vec<_>, _>>()?;
        raw.into_iter().map(ProcessRow::into_domain).collect()
    }

    pub fn find_by_id(&self, id: &str) -> Result<Option<ProcessRecord>, DatabaseError> {
        let sql = format!("SELECT {PROCESS_COLUMNS} FROM process_records WHERE id = ?1");
        let row = self
            .conn
            .query_row(&sql, [id], ProcessRow::from_row)
            .optional()?;
        row.map(ProcessRow::into_domain).transpose()
    }

    pub fn update_status(&self, id: &str, status: ProcessStatus) -> Result<bool, DatabaseError> {
        let updated = self.conn.execute(
            "UPDATE process_records SET status = ?1 WHERE id = ?2",
            params![status.as_str(), id],
        )?;
        Ok(updated > 0)
    }

    pub fn mark_stopped(&self, id: &str, exit_code: Option<i32>) -> Result<bool, DatabaseError> {
        self.mark_finished(id, ProcessStatus::Stopped, exit_code)
    }

    /// Mark a process record as finished with an explicit final status and
    /// exit code, recording `stopped_at`.
    pub fn mark_finished(
        &self,
        id: &str,
        status: ProcessStatus,
        exit_code: Option<i32>,
    ) -> Result<bool, DatabaseError> {
        let updated = self.conn.execute(
            "UPDATE process_records
             SET status = ?1, stopped_at = ?2, exit_code = ?3
             WHERE id = ?4",
            params![status.as_str(), now_rfc3339(), exit_code, id],
        )?;
        Ok(updated > 0)
    }

    pub fn delete_by_owner(
        &self,
        owner_type: &str,
        owner_id: &str,
    ) -> Result<usize, DatabaseError> {
        let deleted = self.conn.execute(
            "DELETE FROM process_records WHERE owner_type = ?1 AND owner_id = ?2",
            params![owner_type, owner_id],
        )?;
        Ok(deleted)
    }
}

// ---------------------------------------------------------------------------
// Runtimes
// ---------------------------------------------------------------------------

pub struct RuntimeRepository<'a> {
    conn: &'a Connection,
}

struct RuntimeRow {
    id: String,
    runtime_type: String,
    version: String,
    source: String,
    executable_path: String,
    install_dir: Option<String>,
    os: String,
    arch: String,
    is_default: bool,
    validation_status: String,
    last_validated_at: Option<String>,
    created_at: String,
    updated_at: String,
}

const RUNTIME_COLUMNS: &str = "id, runtime_type, version, source, executable_path, install_dir, \
     os, arch, is_default, validation_status, last_validated_at, created_at, updated_at";

impl RuntimeRow {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            runtime_type: row.get(1)?,
            version: row.get(2)?,
            source: row.get(3)?,
            executable_path: row.get(4)?,
            install_dir: row.get(5)?,
            os: row.get(6)?,
            arch: row.get(7)?,
            is_default: row.get::<_, i64>(8)? != 0,
            validation_status: row.get(9)?,
            last_validated_at: row.get(10)?,
            created_at: row.get(11)?,
            updated_at: row.get(12)?,
        })
    }

    fn into_domain(self) -> Result<RuntimeInstallation, DatabaseError> {
        let runtime_type = parse_column("runtime_type", self.runtime_type, RuntimeType::parse)?;
        let source = parse_column("source", self.source, InstallSource::parse)?;
        let validation_status = parse_column(
            "validation_status",
            self.validation_status,
            ValidationStatus::parse,
        )?;
        Ok(RuntimeInstallation {
            id: self.id,
            runtime_type,
            version: self.version,
            source,
            executable_path: self.executable_path,
            install_dir: self.install_dir,
            os: self.os,
            arch: self.arch,
            is_default: self.is_default,
            validation_status,
            last_validated_at: self.last_validated_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

impl<'a> RuntimeRepository<'a> {
    pub(crate) fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn upsert(&self, runtime: &RuntimeInstallation) -> Result<(), DatabaseError> {
        self.conn.execute(
            "INSERT INTO runtime_installations (
                 id, runtime_type, version, source, executable_path, install_dir,
                 os, arch, is_default, validation_status, last_validated_at,
                 created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(id) DO UPDATE SET
                 runtime_type = excluded.runtime_type,
                 version = excluded.version,
                 source = excluded.source,
                 executable_path = excluded.executable_path,
                 install_dir = excluded.install_dir,
                 os = excluded.os,
                 arch = excluded.arch,
                 is_default = excluded.is_default,
                 validation_status = excluded.validation_status,
                 last_validated_at = excluded.last_validated_at,
                 updated_at = excluded.updated_at",
            params![
                runtime.id,
                runtime.runtime_type.as_str(),
                runtime.version,
                runtime.source.as_str(),
                runtime.executable_path,
                runtime.install_dir,
                runtime.os,
                runtime.arch,
                i64::from(runtime.is_default),
                runtime.validation_status.as_str(),
                runtime.last_validated_at,
                runtime.created_at,
                runtime.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<RuntimeInstallation>, DatabaseError> {
        let sql = format!(
            "SELECT {RUNTIME_COLUMNS} FROM runtime_installations
             ORDER BY runtime_type, version, id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], RuntimeRow::from_row)?;
        let raw = rows.collect::<Result<Vec<_>, _>>()?;
        raw.into_iter().map(RuntimeRow::into_domain).collect()
    }

    pub fn find_by_id(&self, id: &str) -> Result<Option<RuntimeInstallation>, DatabaseError> {
        let sql = format!("SELECT {RUNTIME_COLUMNS} FROM runtime_installations WHERE id = ?1");
        let row = self
            .conn
            .query_row(&sql, [id], RuntimeRow::from_row)
            .optional()?;
        row.map(RuntimeRow::into_domain).transpose()
    }

    pub fn find_by_type(
        &self,
        runtime_type: RuntimeType,
    ) -> Result<Vec<RuntimeInstallation>, DatabaseError> {
        let sql = format!(
            "SELECT {RUNTIME_COLUMNS} FROM runtime_installations
             WHERE runtime_type = ?1 ORDER BY version, id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([runtime_type.as_str()], RuntimeRow::from_row)?;
        let raw = rows.collect::<Result<Vec<_>, _>>()?;
        raw.into_iter().map(RuntimeRow::into_domain).collect()
    }

    /// Mark `id` as the default runtime for its type, clearing any previous
    /// default of the same type. Returns false when the runtime does not exist.
    pub fn set_default(&self, runtime_type: RuntimeType, id: &str) -> Result<bool, DatabaseError> {
        let tx = self.conn.unchecked_transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(
                 SELECT 1 FROM runtime_installations WHERE id = ?1 AND runtime_type = ?2
             )",
            params![id, runtime_type.as_str()],
            |row| row.get::<_, i64>(0),
        )? != 0;
        if !exists {
            return Ok(false);
        }
        let now = now_rfc3339();
        tx.execute(
            "UPDATE runtime_installations
             SET is_default = CASE WHEN id = ?2 THEN 1 ELSE 0 END,
                 updated_at = ?3
             WHERE runtime_type = ?1",
            params![runtime_type.as_str(), id, now],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn set_validation(
        &self,
        id: &str,
        status: ValidationStatus,
        validated_at: Option<&str>,
    ) -> Result<bool, DatabaseError> {
        let updated = self.conn.execute(
            "UPDATE runtime_installations
             SET validation_status = ?1, last_validated_at = ?2, updated_at = ?3
             WHERE id = ?4",
            params![status.as_str(), validated_at, now_rfc3339(), id],
        )?;
        Ok(updated > 0)
    }

    pub fn delete(&self, id: &str) -> Result<bool, DatabaseError> {
        let deleted = self
            .conn
            .execute("DELETE FROM runtime_installations WHERE id = ?1", [id])?;
        Ok(deleted > 0)
    }
}

// ---------------------------------------------------------------------------
// Projects
// ---------------------------------------------------------------------------

pub struct ProjectRepository<'a> {
    conn: &'a Connection,
}

const PROJECT_COLUMNS: &str = "id, name, path, last_opened_at, created_at, updated_at";

fn project_from_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        path: row.get(2)?,
        last_opened_at: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

impl<'a> ProjectRepository<'a> {
    pub(crate) fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn upsert(&self, project: &Project) -> Result<(), DatabaseError> {
        self.conn.execute(
            "INSERT INTO projects (
                 id, name, path, last_opened_at, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
                 name = excluded.name,
                 path = excluded.path,
                 last_opened_at = excluded.last_opened_at,
                 updated_at = excluded.updated_at",
            params![
                project.id,
                project.name,
                project.path,
                project.last_opened_at,
                project.created_at,
                project.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<Project>, DatabaseError> {
        let sql = format!(
            "SELECT {PROJECT_COLUMNS} FROM projects
             ORDER BY COALESCE(last_opened_at, updated_at) DESC, name ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], project_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn list_recent(&self, limit: usize) -> Result<Vec<Project>, DatabaseError> {
        let sql = format!(
            "SELECT {PROJECT_COLUMNS} FROM projects
             ORDER BY COALESCE(last_opened_at, updated_at) DESC, name ASC
             LIMIT ?1"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([limit as i64], project_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn find_by_id(&self, id: &str) -> Result<Option<Project>, DatabaseError> {
        let sql = format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1");
        Ok(self
            .conn
            .query_row(&sql, [id], project_from_row)
            .optional()?)
    }

    pub fn find_by_path(&self, path: &str) -> Result<Option<Project>, DatabaseError> {
        let sql = format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE path = ?1");
        Ok(self
            .conn
            .query_row(&sql, [path], project_from_row)
            .optional()?)
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<bool, DatabaseError> {
        let updated = self.conn.execute(
            "UPDATE projects SET name = ?1, updated_at = ?2 WHERE id = ?3",
            params![name, now_rfc3339(), id],
        )?;
        Ok(updated > 0)
    }

    pub fn touch_last_opened(&self, id: &str) -> Result<bool, DatabaseError> {
        let now = now_rfc3339();
        let updated = self.conn.execute(
            "UPDATE projects SET last_opened_at = ?1, updated_at = ?1 WHERE id = ?2",
            params![now, id],
        )?;
        Ok(updated > 0)
    }

    pub fn delete(&self, id: &str) -> Result<bool, DatabaseError> {
        let deleted = self
            .conn
            .execute("DELETE FROM projects WHERE id = ?1", [id])?;
        Ok(deleted > 0)
    }

    pub fn pin_runtime(
        &self,
        project_id: &str,
        runtime_type: RuntimeType,
        runtime_installation_id: &str,
    ) -> Result<(), DatabaseError> {
        self.conn.execute(
            "INSERT INTO project_runtimes (project_id, runtime_type, runtime_installation_id)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(project_id, runtime_type) DO UPDATE SET
                 runtime_installation_id = excluded.runtime_installation_id",
            params![project_id, runtime_type.as_str(), runtime_installation_id],
        )?;
        Ok(())
    }

    pub fn unpin_runtime(
        &self,
        project_id: &str,
        runtime_type: RuntimeType,
    ) -> Result<bool, DatabaseError> {
        let deleted = self.conn.execute(
            "DELETE FROM project_runtimes WHERE project_id = ?1 AND runtime_type = ?2",
            params![project_id, runtime_type.as_str()],
        )?;
        Ok(deleted > 0)
    }

    pub fn list_runtime_pins(
        &self,
        project_id: &str,
    ) -> Result<Vec<ProjectRuntimePin>, DatabaseError> {
        self.query_runtime_pins(
            "SELECT project_id, runtime_type, runtime_installation_id
             FROM project_runtimes
             WHERE project_id = ?1
             ORDER BY runtime_type",
            [project_id],
        )
    }

    pub fn list_all_runtime_pins(&self) -> Result<Vec<ProjectRuntimePin>, DatabaseError> {
        self.query_runtime_pins(
            "SELECT project_id, runtime_type, runtime_installation_id
             FROM project_runtimes
             ORDER BY project_id, runtime_type",
            [],
        )
    }

    fn query_runtime_pins(
        &self,
        sql: &str,
        params: impl Params,
    ) -> Result<Vec<ProjectRuntimePin>, DatabaseError> {
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(params, |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        let raw = rows.collect::<Result<Vec<_>, _>>()?;
        raw.into_iter()
            .map(|(project_id, runtime_type, runtime_installation_id)| {
                let runtime_type = parse_column("runtime_type", runtime_type, RuntimeType::parse)?;
                Ok(ProjectRuntimePin {
                    project_id,
                    runtime_type,
                    runtime_installation_id,
                })
            })
            .collect()
    }

    pub fn find_projects_using_runtime(
        &self,
        runtime_installation_id: &str,
    ) -> Result<Vec<Project>, DatabaseError> {
        let mut stmt = self.conn.prepare(
            "SELECT p.id, p.name, p.path, p.last_opened_at, p.created_at, p.updated_at
             FROM projects p
             INNER JOIN project_runtimes pr ON pr.project_id = p.id
             WHERE pr.runtime_installation_id = ?1
             ORDER BY p.name ASC",
        )?;
        let rows = stmt.query_map([runtime_installation_id], project_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn link_service(
        &self,
        project_id: &str,
        service_instance_id: &str,
    ) -> Result<(), DatabaseError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO project_services (project_id, service_instance_id)
             VALUES (?1, ?2)",
            params![project_id, service_instance_id],
        )?;
        Ok(())
    }

    pub fn unlink_service(
        &self,
        project_id: &str,
        service_instance_id: &str,
    ) -> Result<bool, DatabaseError> {
        let deleted = self.conn.execute(
            "DELETE FROM project_services
             WHERE project_id = ?1 AND service_instance_id = ?2",
            params![project_id, service_instance_id],
        )?;
        Ok(deleted > 0)
    }

    pub fn list_service_links(
        &self,
        project_id: &str,
    ) -> Result<Vec<ProjectServiceLink>, DatabaseError> {
        self.query_service_links(
            "SELECT project_id, service_instance_id
             FROM project_services
             WHERE project_id = ?1
             ORDER BY service_instance_id",
            [project_id],
        )
    }

    pub fn list_all_service_links(&self) -> Result<Vec<ProjectServiceLink>, DatabaseError> {
        self.query_service_links(
            "SELECT project_id, service_instance_id
             FROM project_services
             ORDER BY project_id, service_instance_id",
            [],
        )
    }

    fn query_service_links(
        &self,
        sql: &str,
        params: impl Params,
    ) -> Result<Vec<ProjectServiceLink>, DatabaseError> {
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(params, |row| {
            Ok(ProjectServiceLink {
                project_id: row.get(0)?,
                service_instance_id: row.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Assign a `.test` local domain to a project, or clear it when `domain` is empty.
    pub fn set_local_domain(
        &self,
        project_id: &str,
        domain: Option<&str>,
    ) -> Result<bool, DatabaseError> {
        let exists: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1)",
            [project_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(false);
        }
        match domain.map(str::trim).filter(|value| !value.is_empty()) {
            Some(domain) => {
                self.conn.execute(
                    "INSERT INTO project_domains (project_id, domain, updated_at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(project_id) DO UPDATE SET
                         domain = excluded.domain,
                         updated_at = excluded.updated_at",
                    params![project_id, domain, now_rfc3339()],
                )?;
            }
            None => {
                self.conn.execute(
                    "DELETE FROM project_domains WHERE project_id = ?1",
                    [project_id],
                )?;
            }
        }
        Ok(true)
    }

    pub fn local_domain(&self, project_id: &str) -> Result<Option<String>, DatabaseError> {
        Ok(self
            .conn
            .query_row(
                "SELECT domain FROM project_domains WHERE project_id = ?1",
                [project_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// All configured project domains ordered by domain name.
    pub fn list_local_domains(&self) -> Result<Vec<(String, String)>, DatabaseError> {
        let mut stmt = self
            .conn
            .prepare("SELECT project_id, domain FROM project_domains ORDER BY domain")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn find_project_using_domain(&self, domain: &str) -> Result<Option<String>, DatabaseError> {
        Ok(self
            .conn
            .query_row(
                "SELECT project_id FROM project_domains WHERE domain = ?1",
                [domain],
                |row| row.get(0),
            )
            .optional()?)
    }
}
