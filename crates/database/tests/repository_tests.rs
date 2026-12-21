use devora_database::Database;
use devora_domain::{
    InstallSource, PortProtocol, ProcessRecord, ProcessStatus, ServiceInstance, ServicePort,
    ServiceStatus, ServiceType,
};

fn sample_service(id: &str, status: ServiceStatus) -> ServiceInstance {
    ServiceInstance {
        id: id.to_string(),
        service_type: ServiceType::Mailpit,
        name: "Mailpit Local".to_string(),
        source: InstallSource::Managed,
        version: "1.21.0".to_string(),
        binary_path: "/opt/devora/mailpit".to_string(),
        config_path: None,
        data_dir: Some("/opt/devora/data/mailpit".to_string()),
        ports: vec![
            ServicePort::new("SMTP", "127.0.0.1", 1025, PortProtocol::Tcp).unwrap(),
            ServicePort::new("Web UI", "127.0.0.1", 8025, PortProtocol::Tcp).unwrap(),
        ],
        status,
        log_dir: "/opt/devora/logs/mailpit".to_string(),
        created_at: "2026-12-21T00:00:00.000Z".to_string(),
        updated_at: "2026-12-21T00:00:00.000Z".to_string(),
    }
}

fn sample_process(id: &str, status: ProcessStatus, owner_id: &str) -> ProcessRecord {
    ProcessRecord {
        id: id.to_string(),
        owner_type: "service".to_string(),
        owner_id: owner_id.to_string(),
        pid: 4242,
        process_start_token: Some("start-token-1".to_string()),
        executable_path: "/opt/devora/mailpit".to_string(),
        args: vec![
            "--smtp".to_string(),
            "127.0.0.1:1025".to_string(),
            "--listen".to_string(),
            "127.0.0.1:8025".to_string(),
        ],
        status,
        started_at: "2026-12-21T00:00:00.000Z".to_string(),
        stopped_at: None,
        exit_code: None,
    }
}

#[test]
fn open_creates_file_applies_pragmas_and_migrations_idempotently() {
    let temp = tempfile::tempdir().unwrap();
    let db_path = temp.path().join("data").join("devora.db");

    {
        let db = Database::open(&db_path).unwrap();
        let foreign_keys: i64 = db
            .conn()
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .unwrap();
        assert_eq!(foreign_keys, 1);

        let journal_mode: String = db
            .conn()
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert_eq!(journal_mode.to_lowercase(), "wal");

        let applied: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(applied, 1);
    }

    // Re-open: migrations must not run again or fail.
    let db = Database::open(&db_path).unwrap();
    let applied: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(applied, 1);

    for table in [
        "schema_migrations",
        "app_settings",
        "service_instances",
        "process_records",
    ] {
        let exists: i64 = db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [table],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(exists, 1, "table {table} should exist");
    }
}

#[test]
fn settings_crud_and_transaction_rollback() {
    let db = Database::open_in_memory().unwrap();
    let settings = db.settings();

    assert_eq!(settings.get("ui.theme").unwrap(), None);

    settings.set("ui.theme", "light").unwrap();
    assert_eq!(settings.get("ui.theme").unwrap(), Some("light".to_string()));

    settings.set("ui.theme", "dark").unwrap();
    settings.set("app.log_level", "debug").unwrap();

    let all = settings.list_all().unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].key, "app.log_level");
    assert_eq!(all[1].key, "ui.theme");
    assert_eq!(all[1].value, "dark");
    assert!(!all[0].updated_at.is_empty());

    // Changes inside a rolled-back transaction must not persist.
    {
        let tx = db.conn().unchecked_transaction().unwrap();
        tx.execute(
            "INSERT INTO app_settings (key, value, updated_at) VALUES ('temp.key', 'x', 'now')",
            [],
        )
        .unwrap();
        tx.rollback().unwrap();
    }
    assert_eq!(settings.get("temp.key").unwrap(), None);
    assert_eq!(settings.list_all().unwrap().len(), 2);
}

#[test]
fn service_repository_crud() {
    let db = Database::open_in_memory().unwrap();
    let repo = db.services();

    let mut mailpit = sample_service("svc-mailpit", ServiceStatus::Stopped);
    repo.upsert(&mailpit).unwrap();

    let found = repo.find_by_id("svc-mailpit").unwrap().unwrap();
    assert_eq!(found, mailpit);
    assert_eq!(found.ports.len(), 2);
    assert_eq!(found.ports[0].port, 1025);
    assert_eq!(found.ports[1].label, "Web UI");

    // Upsert updates fields but keeps created_at.
    mailpit.name = "Mailpit Renamed".to_string();
    mailpit.status = ServiceStatus::Running;
    mailpit.updated_at = "2026-12-22T00:00:00.000Z".to_string();
    repo.upsert(&mailpit).unwrap();

    let updated = repo.find_by_id("svc-mailpit").unwrap().unwrap();
    assert_eq!(updated.name, "Mailpit Renamed");
    assert_eq!(updated.status, ServiceStatus::Running);
    assert_eq!(updated.created_at, "2026-12-21T00:00:00.000Z");

    let postgres = sample_service("svc-pg", ServiceStatus::Stopped);
    repo.upsert(&postgres).unwrap();
    let all = repo.list().unwrap();
    assert_eq!(all.len(), 2);
    // Ordered by name then id: "Mailpit Local" (svc-pg) comes before "Mailpit Renamed".
    assert_eq!(all[0].id, "svc-pg");
    assert_eq!(all[1].id, "svc-mailpit");

    assert!(repo.update_status("svc-pg", ServiceStatus::Failed).unwrap());
    assert_eq!(
        repo.find_by_id("svc-pg").unwrap().unwrap().status,
        ServiceStatus::Failed
    );
    assert!(!repo
        .update_status("missing", ServiceStatus::Failed)
        .unwrap());

    assert!(repo.delete("svc-pg").unwrap());
    assert!(!repo.delete("svc-pg").unwrap());
    assert!(repo.find_by_id("svc-pg").unwrap().is_none());
    assert_eq!(repo.list().unwrap().len(), 1);
}

#[test]
fn process_repository_crud() {
    let db = Database::open_in_memory().unwrap();
    let repo = db.processes();

    let running = sample_process("proc-1", ProcessStatus::Running, "svc-mailpit");
    let stopped = sample_process("proc-2", ProcessStatus::Stopped, "svc-mailpit");
    let other = sample_process("proc-3", ProcessStatus::Starting, "svc-pg");

    repo.insert(&running).unwrap();
    repo.insert(&stopped).unwrap();
    repo.insert(&other).unwrap();

    let active = repo.find_active().unwrap();
    assert_eq!(active.len(), 2);
    assert_eq!(active[0].id, "proc-1");
    assert_eq!(active[1].id, "proc-3");

    let mailpit_records = repo.find_by_owner("service", "svc-mailpit").unwrap();
    assert_eq!(mailpit_records.len(), 2);
    assert_eq!(mailpit_records[0].args[0], "--smtp");

    assert!(repo.mark_stopped("proc-1", Some(0)).unwrap());
    assert!(!repo.mark_stopped("missing", None).unwrap());

    let active = repo.find_active().unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, "proc-3");

    let records = repo.find_by_owner("service", "svc-mailpit").unwrap();
    let proc1 = records.iter().find(|r| r.id == "proc-1").unwrap();
    assert_eq!(proc1.status, ProcessStatus::Stopped);
    assert_eq!(proc1.exit_code, Some(0));
    assert!(proc1.stopped_at.is_some());
}
