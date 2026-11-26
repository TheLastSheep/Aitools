use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use tracing_subscriber::prelude::*;

use super::{ChronologicalJsonlLayer, ExportFilter, TelemetryConfig, TelemetryHandle};

#[test]
fn spec_010_r2a_wake_close_does_not_wait_for_the_writer() {
    let dir = tempfile::tempdir().unwrap();
    let handle = TelemetryHandle::open_standalone(TelemetryConfig::new(dir.path())).unwrap();
    let finished_without_writer = std::thread::scope(|scope| {
        let writer = handle.storage.writer.lock().unwrap();
        let (done, finished) = mpsc::channel();
        let handle = Arc::clone(&handle);
        scope.spawn(move || {
            let subscriber =
                tracing_subscriber::registry().with(ChronologicalJsonlLayer { handle });
            tracing::subscriber::with_default(subscriber, || {
                tracing::info_span!("wake_to_paint", trace_id = "wake-test", plugin_id = "")
                    .in_scope(|| tracing::info_span!("pre_focus_capture").in_scope(|| {}));
            });
            let _ = done.send(());
        });
        let returned = finished.recv_timeout(Duration::from_secs(1)).is_ok();
        drop(writer);
        returned
    });
    assert!(
        finished_without_writer,
        "wake close waited for the disk writer lock"
    );
    let records = handle.query_records(&ExportFilter::default()).unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].span.as_deref(), Some("pre_focus_capture"));
    assert_eq!(records[1].span.as_deref(), Some("wake_to_paint"));
    assert!(records
        .iter()
        .all(|r| r.trace_id.as_deref() == Some("wake-test")));
}

#[test]
fn spec_010_r2a_wake_queue_overflow_is_counted_and_flush_drains() {
    use super::wake_writer::WAKE_QUEUE_CAPACITY;

    let dir = tempfile::tempdir().unwrap();
    let handle = TelemetryHandle::open_standalone(TelemetryConfig::new(dir.path())).unwrap();
    let finished_while_blocked = std::thread::scope(|scope| {
        let writer = handle.storage.writer.lock().unwrap();
        let (done, finished) = mpsc::channel();
        let handle = &handle;
        scope.spawn(move || {
            let subscriber = tracing_subscriber::registry().with(ChronologicalJsonlLayer {
                handle: Arc::clone(handle),
            });
            let produced = tracing::subscriber::with_default(subscriber, || {
                let wake = || {
                    tracing::info_span!("wake_to_paint", trace_id = "wake-flood").in_scope(|| {})
                };
                wake();
                let deadline = Instant::now() + Duration::from_secs(2);
                while handle.storage.recent(1).is_empty() {
                    if Instant::now() >= deadline {
                        return false;
                    }
                    std::thread::yield_now();
                }
                // The first record is now in flight behind the held writer lock.
                for _ in 0..WAKE_QUEUE_CAPACITY + 7 {
                    wake();
                }
                true
            });
            let _ = done.send(produced);
        });
        let produced = finished
            .recv_timeout(Duration::from_secs(3))
            .unwrap_or(false);
        drop(writer);
        produced
    });
    assert!(
        finished_while_blocked,
        "overflow producer waited on persistence"
    );
    handle.flush().unwrap();
    let records = persisted_records(dir.path());
    let accepted = records
        .iter()
        .filter(|r| r.span.as_deref() == Some("wake_to_paint"))
        .count();
    assert_eq!(accepted, WAKE_QUEUE_CAPACITY + 1);
    let notices: Vec<_> = records
        .iter()
        .filter_map(|r| r.fields.get("dropped_wake_records"))
        .collect();
    assert_eq!(notices, [&serde_json::json!(7)]);
}

#[test]
fn spec_010_r4_panic_hook_drains_or_defers_to_previous_hook() {
    use std::process::{Command, Stdio};

    const CASE: &str = "AITOOLS_TEST_PANIC_FLUSH_CASE";
    const LOGS: &str = "AITOOLS_TEST_PANIC_FLUSH_DIR";
    const PREVIOUS_HOOK_EXIT: i32 = 71;
    const WAKES: usize = 32;

    if let Some(case) = std::env::var_os(CASE) {
        let logs = std::env::var_os(LOGS).unwrap();
        // Terminate from the previous hook without unwinding or dropping the writer.
        std::panic::set_hook(Box::new(|_| std::process::exit(PREVIOUS_HOOK_EXIT)));
        let mut config = TelemetryConfig::new(logs);
        config.default_filter = "info".into();
        let handle = super::init(config).unwrap();
        if case == "locked" {
            let _writer = handle.storage.writer.lock().unwrap();
            panic!("synthetic panic while holding the writer");
        }
        for _ in 0..WAKES {
            tracing::info_span!("wake_to_paint", trace_id = "panic-wake").in_scope(|| {});
        }
        panic!("synthetic panic with Bearer example-secret-token");
    }

    for case in ["healthy", "locked"] {
        let dir = tempfile::tempdir().unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "wake_write_tests::spec_010_r4_panic_hook_drains_or_defers_to_previous_hook",
            ])
            .env(CASE, case)
            .env(LOGS, dir.path())
            .env_remove("RUST_LOG")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                child.wait().unwrap();
                panic!("{case}: the previous panic hook was not reached");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(status.code(), Some(PREVIOUS_HOOK_EXIT), "{case}");
        if case == "healthy" {
            let records = persisted_records(dir.path());
            assert_eq!(records.len(), WAKES + 1);
            let (fatal, wakes) = records.split_last().unwrap();
            assert!(wakes
                .iter()
                .all(|r| r.trace_id.as_deref() == Some("panic-wake")));
            assert_eq!(fatal.level, "FATAL");
            assert!(fatal.fields.contains_key("location"));
            assert!(fatal.msg.contains("[REDACTED]"));
            assert!(!fatal.msg.contains("example-secret-token"));
        }
    }
}

fn persisted_records(dir: &std::path::Path) -> Vec<super::LogRecord> {
    let mut records: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .flat_map(|contents| {
            contents
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect::<Vec<super::LogRecord>>()
        })
        .collect();
    records.sort_by_key(|r| r.seq);
    records
}
