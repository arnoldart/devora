use devora_database::Database;
use devora_domain::{
    InstallSource, PortProtocol, ProcessRecord, ProcessStatus, RuntimeInstallation, RuntimeType,
    ServiceInstance, ServicePort, ServiceStatus, ServiceType, ValidationStatus,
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
        is_active: false,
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
        assert_eq!(applied, 5);
    }

    // Re-open: migrations must not run again or fail.
    let db = Database::open(&db_path).unwrap();
    let applied: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(applied, 5);

    for table in [
        "schema_migrations",
        "app_settings",
        "service_instances",
        "process_records",
        "runtime_installations",
        "project_domains",
        "service_autostart",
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

fn sample_runtime(id: &str, runtime_type: RuntimeType, version: &str) -> RuntimeInstallation {
    RuntimeInstallation {
        id: id.to_string(),
        runtime_type,
        version: version.to_string(),
        source: InstallSource::External,
        executable_path: format!("/opt/devora/{id}/bin/node"),
        install_dir: Some(format!("/opt/devora/{id}")),
        os: "macOS".to_string(),
        arch: "aarch64".to_string(),
        is_default: false,
        validation_status: ValidationStatus::Valid,
        last_validated_at: Some("2026-12-21T00:00:00.000Z".to_string()),
        created_at: "2026-12-21T00:00:00.000Z".to_string(),
        updated_at: "2026-12-21T00:00:00.000Z".to_string(),
    }
}

#[test]
fn runtime_repository_crud_and_single_default_per_type() {
    let db = Database::open_in_memory().unwrap();
    let repo = db.runtimes();

    let node_a = sample_runtime("node-a", RuntimeType::Nodejs, "22.24.0");
    let node_b = sample_runtime("node-b", RuntimeType::Nodejs, "24.24.0");
    let php = sample_runtime("php-a", RuntimeType::Php, "8.4.29");
    repo.upsert(&node_a).unwrap();
    repo.upsert(&node_b).unwrap();
    repo.upsert(&php).unwrap();

    assert_eq!(repo.list().unwrap().len(), 3);
    assert_eq!(repo.find_by_type(RuntimeType::Nodejs).unwrap().len(), 2);
    assert_eq!(repo.find_by_type(RuntimeType::Php).unwrap().len(), 1);
    assert_eq!(repo.find_by_id("node-a").unwrap().unwrap(), node_a);

    // Upsert updates fields but keeps created_at.
    let mut updated = node_a.clone();
    updated.version = "22.24.1".to_string();
    updated.updated_at = "2026-12-22T00:00:00.000Z".to_string();
    repo.upsert(&updated).unwrap();
    let stored = repo.find_by_id("node-a").unwrap().unwrap();
    assert_eq!(stored.version, "22.24.1");
    assert_eq!(stored.created_at, "2026-12-21T00:00:00.000Z");

    // Setting a default clears the previous default of the same type only.
    assert!(repo.set_default(RuntimeType::Nodejs, "node-a").unwrap());
    assert!(repo.set_default(RuntimeType::Php, "php-a").unwrap());
    assert!(repo.set_default(RuntimeType::Nodejs, "node-b").unwrap());
    let nodes = repo.find_by_type(RuntimeType::Nodejs).unwrap();
    assert!(!nodes.iter().find(|r| r.id == "node-a").unwrap().is_default);
    assert!(nodes.iter().find(|r| r.id == "node-b").unwrap().is_default);
    assert!(
        repo.find_by_id("php-a").unwrap().unwrap().is_default,
        "default of another runtime type must be untouched"
    );
    assert!(!repo.set_default(RuntimeType::Nodejs, "missing").unwrap());
    // A runtime of another type cannot become the default for Node.js, and
    // the failed attempt must not clear the current Node.js default.
    assert!(!repo.set_default(RuntimeType::Nodejs, "php-a").unwrap());
    assert!(repo.find_by_id("php-a").unwrap().unwrap().is_default);
    assert!(repo.find_by_id("node-b").unwrap().unwrap().is_default);

    assert!(repo
        .set_validation("node-a", ValidationStatus::Invalid, None)
        .unwrap());
    assert_eq!(
        repo.find_by_id("node-a")
            .unwrap()
            .unwrap()
            .validation_status,
        ValidationStatus::Invalid
    );

    assert!(repo.delete("node-a").unwrap());
    assert!(!repo.delete("node-a").unwrap());
    assert_eq!(repo.list().unwrap().len(), 2);
}

#[test]
fn service_set_active_switches_and_promotes_on_delete() {
    let db = Database::open_in_memory().unwrap();
    let repo = db.services();

    let mut pg15 = sample_service("pg-15", ServiceStatus::Stopped);
    pg15.service_type = ServiceType::Postgresql;
    pg15.version = "15.8".to_string();
    pg15.is_active = true;

    let mut pg16 = sample_service("pg-16", ServiceStatus::Stopped);
    pg16.service_type = ServiceType::Postgresql;
    pg16.version = "16.16.0".to_string();
    pg16.is_active = false;

    let mut mailpit = sample_service("mailpit-1", ServiceStatus::Stopped);
    mailpit.is_active = true;

    repo.upsert(&pg15).unwrap();
    repo.upsert(&pg16).unwrap();
    repo.upsert(&mailpit).unwrap();

    assert!(repo.set_active("pg-16").unwrap());
    assert!(!repo.find_by_id("pg-15").unwrap().unwrap().is_active);
    assert!(repo.find_by_id("pg-16").unwrap().unwrap().is_active);
    assert!(
        repo.find_by_id("mailpit-1").unwrap().unwrap().is_active,
        "switching postgresql must not affect mailpit active flag"
    );

    // Deleting active pg-16 promotes remaining sibling pg-15.
    assert!(repo.delete("pg-16").unwrap());
    assert!(repo.find_by_id("pg-15").unwrap().unwrap().is_active);
}
