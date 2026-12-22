//! Local SQLite registry for Devora.

mod error;
mod migrations;
mod repositories;

use std::path::Path;

use rusqlite::Connection;

pub use error::DatabaseError;
pub use repositories::{
    ProcessRepository, ProjectRepository, RuntimeRepository, ServiceRepository, SettingsRepository,
};

pub struct Database {
    conn: Connection,
}

impl Database {
    /// Open (or create) the SQLite database at `path`, configure pragmas, and
    /// run pending migrations.
    pub fn open(path: &Path) -> Result<Self, DatabaseError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|source| {
                    DatabaseError::CreateDirectory {
                        path: parent.to_path_buf(),
                        source,
                    }
                })?;
            }
        }
        let conn = Connection::open(path)?;
        Self::configure(&conn)?;
        migrations::run(&conn)?;
        Ok(Self { conn })
    }

    /// Open an in-memory database with migrations applied (used by tests).
    pub fn open_in_memory() -> Result<Self, DatabaseError> {
        let conn = Connection::open_in_memory()?;
        Self::configure(&conn)?;
        migrations::run(&conn)?;
        Ok(Self { conn })
    }

    fn configure(conn: &Connection) -> Result<(), DatabaseError> {
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA cache_size = -512;
             PRAGMA mmap_size = 0;
             PRAGMA temp_store = FILE;",
        )?;
        Ok(())
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn settings(&self) -> SettingsRepository<'_> {
        SettingsRepository::new(&self.conn)
    }

    pub fn services(&self) -> ServiceRepository<'_> {
        ServiceRepository::new(&self.conn)
    }

    pub fn processes(&self) -> ProcessRepository<'_> {
        ProcessRepository::new(&self.conn)
    }

    pub fn runtimes(&self) -> RuntimeRepository<'_> {
        RuntimeRepository::new(&self.conn)
    }

    pub fn projects(&self) -> ProjectRepository<'_> {
        ProjectRepository::new(&self.conn)
    }
}
