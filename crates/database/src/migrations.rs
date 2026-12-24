use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection};

use crate::DatabaseError;

pub(crate) fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

struct Migration {
    version: i64,
    name: &'static str,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "0001_init",
        sql: include_str!("../../../migrations/0001_init.sql"),
    },
    Migration {
        version: 2,
        name: "0002_runtimes",
        sql: include_str!("../../../migrations/0002_runtimes.sql"),
    },
    Migration {
        version: 3,
        name: "0003_projects",
        sql: include_str!("../../../migrations/0003_projects.sql"),
    },
    Migration {
        version: 4,
        name: "0004_p1_features",
        sql: include_str!("../../../migrations/0004_p1_features.sql"),
    },
    Migration {
        version: 5,
        name: "0005_active_service_version",
        sql: include_str!("../../../migrations/0005_active_service_version.sql"),
    },
];

/// Run all pending migrations, each inside its own transaction. Idempotent.
pub(crate) fn run(conn: &Connection) -> Result<(), DatabaseError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at TEXT NOT NULL
        );",
    )?;

    for migration in MIGRATIONS {
        let already_applied: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE version = ?1)",
            [migration.version],
            |row| row.get(0),
        )?;
        if already_applied {
            continue;
        }

        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(migration.sql)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
            params![migration.version, migration.name, now_rfc3339()],
        )?;
        tx.commit()?;
    }

    Ok(())
}
