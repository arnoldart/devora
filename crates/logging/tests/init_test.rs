use std::io::Read;

#[test]
fn init_writes_timestamped_log_to_file() {
    let temp = tempfile::tempdir().unwrap();
    let logs_dir = temp.path().join("logs");

    let guard = devora_logging::init(&logs_dir, "info").expect("logging init should succeed");
    tracing::info!(target: "devora_test", "hello from logging integration test");
    drop(guard);

    let log_path = logs_dir.join("devora.log");
    assert!(log_path.is_file(), "devora.log should be created");

    let mut contents = String::new();
    std::fs::File::open(&log_path)
        .unwrap()
        .read_to_string(&mut contents)
        .unwrap();
    assert!(
        contents.contains("hello from logging integration test"),
        "log file should contain the emitted message, got: {contents:?}"
    );
    assert!(contents.contains("devora_test"));
}
