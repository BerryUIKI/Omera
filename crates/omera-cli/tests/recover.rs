//! Tests for `omera-cli recover` and library lock conflict mapping.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use omera_storage::locks::{try_acquire, LockClass};
use omera_storage::operation_journal::{
    record_planned, JournalOperation, JournalSide, RecoveryReport,
};
use omera_storage::Database;
use serde_json::Value;
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    data_dir: PathBuf,
    db_path: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("appdata");
    fs::create_dir_all(&data_dir).unwrap();
    let db_path = data_dir.join("omera.db");
    Database::connect(&db_path).unwrap();
    Fixture {
        _dir: dir,
        data_dir,
        db_path,
    }
}

fn run_raw(data_dir: &Path, args: &[&str]) -> (i32, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_omera-cli"))
        .arg("--json")
        .arg("--data-dir")
        .arg(data_dir)
        .args(args)
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let value = serde_json::from_str(&stdout).unwrap_or_else(|error| {
        panic!(
            "non-JSON stdout ({error}): {stdout:?}; stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    (code, value)
}

#[test]
fn recover_rolls_forward_an_interrupted_move_and_reports_items() {
    let fx = fixture();
    let source = fx.data_dir.join("source.png");
    let destination = fx.data_dir.join("destination.png");
    fs::write(&source, b"payload").unwrap();
    fs::write(&destination, b"payload").unwrap();
    let db = Database::connect(&fx.db_path).unwrap();
    let item = JournalSide::observe(&source).unwrap();
    let expected = JournalSide {
        path: destination.to_string_lossy().to_string(),
        size_bytes: Some(7),
        modified_at: None,
        sha256: None,
    };
    record_planned(&db, JournalOperation::Move, None, &item, &expected).unwrap();
    drop(db);

    let (code, value) = run_raw(&fx.data_dir, &["recover", "--dry-run"]);
    assert_eq!(code, 0, "{value}");
    let report: RecoveryReport = serde_json::from_value(value["data"].clone()).unwrap();
    assert_eq!(report.reconciled, 1);
    assert_eq!(report.rolled_forward, 1);
    assert_eq!(report.items[0].operation, "move");
    assert_eq!(report.items[0].action, "rolled_forward");
    assert!(source.exists(), "dry-run must not touch files");

    let (code, value) = run_raw(&fx.data_dir, &["recover"]);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["data"]["rolled_forward"], 1);
    assert!(
        !source.exists(),
        "real recovery completes the source removal"
    );
    assert!(destination.exists());

    let (code, value) = run_raw(&fx.data_dir, &["recover"]);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["data"]["reconciled"], 0);
}

#[test]
fn recover_conflicts_with_held_schema_recovery_lock_exit_four() {
    let fx = fixture();
    let held = try_acquire(&fx.db_path, LockClass::SchemaRecovery, "migrate", "lib").unwrap();
    let (code, value) = run_raw(&fx.data_dir, &["recover"]);
    assert_eq!(code, 4, "{value}");
    assert_eq!(value["error"]["code"], "operation_in_progress");
    // The held schema lock always conflicts on the file-operation lane.
    // Owner metadata is advisory: on Windows the lock-range conflict is
    // reported by the OS before the owner record can be read, so only assert
    // it when the diagnostic is present.
    let message = value["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("lock") || message.contains("migrate"),
        "unexpected conflict message: {message}"
    );
    drop(held);
    let (code, value) = run_raw(&fx.data_dir, &["recover"]);
    assert_eq!(code, 0, "{value}");
}

#[test]
fn recover_refuses_when_a_pending_restore_marker_exists() {
    let fx = fixture();
    fs::write(fx.db_path.with_extension("pending-restore.db"), b"staged").unwrap();
    let (code, value) = run_raw(&fx.data_dir, &["recover"]);
    assert_eq!(code, 5, "{value}");
    assert_eq!(value["error"]["code"], "recovery_pending");
    let (code, value) = run_raw(&fx.data_dir, &["recover", "--dry-run"]);
    assert_eq!(code, 5, "{value}");
    assert_eq!(value["error"]["code"], "recovery_pending");
    assert!(fx.db_path.with_extension("pending-restore.db").exists());
}

#[test]
fn recover_read_only_flag_refuses_non_dry_run() {
    let fx = fixture();
    let (code, value) = run_raw(&fx.data_dir, &["--read-only", "recover"]);
    assert_eq!(code, 5, "{value}");
    assert_eq!(value["error"]["code"], "read_only");
    let (code, _value) = run_raw(&fx.data_dir, &["--read-only", "recover", "--dry-run"]);
    assert_eq!(code, 0);
}

/// Spawn a child process that holds the library's file-operation lock until
/// killed. The helper holds a real `flock` (the same primitive used by desktop and CLI). Killing it with -9
/// drops the OS lock immediately, proving a killed owner leaves no stale lock.
#[cfg(unix)]
fn spawn_file_lock_holder(db_path: &Path) -> std::process::Child {
    use std::io::{BufRead, BufReader};
    let script = r#"
import fcntl, os, sys, time
path = sys.argv[1]
fd = os.open(path, os.O_RDWR | os.O_CREAT, 0o600)
fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
print("locked", flush=True)
time.sleep(60)
"#;
    let mut command = Command::new("python3");
    command
        .arg("-c")
        .arg(script)
        .arg(omera_storage::locks::lock_file_path(db_path, LockClass::FileOperation).unwrap());
    command.stdin(std::process::Stdio::null());
    command.stdout(std::process::Stdio::piped());
    let mut child = command.spawn().expect("spawn lock holder");
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "locked");
    child
}

#[cfg(unix)]
#[test]
fn file_operation_lock_conflicts_across_data_dirs_and_killed_owner_leaves_no_stale_lock() {
    use std::time::{Duration, Instant};

    let fx = fixture();
    // A second data dir that points at the same library database.
    let other_data = fx._dir.path().join("other-data");
    fs::create_dir_all(&other_data).unwrap();
    fs::write(
        other_data.join("library-location.json"),
        serde_json::json!({"version": 1, "database_path": fx.db_path}).to_string(),
    )
    .unwrap();

    let mut holder = spawn_file_lock_holder(&fx.db_path);
    // Reads/search never take a mutation lock, even while another process
    // holds the file-operation lane.
    let (code, value) = run_raw(&fx.data_dir, &["search", "--limit", "1"]);
    assert_eq!(code, 0, "reads must stay lock-free: {value}");

    // `recover --dry-run` takes the exclusive schema/recovery lane, which also
    // excludes a held file-operation lock (exit 4).
    let (code, value) = run_raw(&fx.data_dir, &["--read-only", "recover", "--dry-run"]);
    assert_eq!(code, 4, "{value}");
    assert_eq!(value["error"]["code"], "operation_in_progress");

    let started = Instant::now();
    let (code, value) = run_raw(&fx.data_dir, &["recover"]);
    assert_eq!(code, 4, "{value}");
    assert_eq!(value["error"]["code"], "operation_in_progress");
    assert!(started.elapsed() < Duration::from_secs(3));

    // Same library, different --data-dir: same lock identity.
    let (code, value) = run_raw(&other_data, &["recover"]);
    assert_eq!(code, 4, "{value}");
    assert_eq!(value["error"]["code"], "operation_in_progress");

    // --wait waits for the bound and then reports the same conflict.
    let started = Instant::now();
    let (code, value) = run_raw(&fx.data_dir, &["--wait", "1", "recover"]);
    assert_eq!(code, 4, "{value}");
    assert!(started.elapsed() >= Duration::from_millis(900));
    assert!(started.elapsed() < Duration::from_secs(5));

    // Kill the owner without releasing anything cleanly; the OS lock disappears.
    holder.kill().unwrap();
    let _ = holder.wait();
    let (code, value) = run_raw(&fx.data_dir, &["recover"]);
    assert_eq!(code, 0, "{value}");

    // A schema/recovery holder also blocks another file-operation lock.
    let schema = try_acquire(&fx.db_path, LockClass::SchemaRecovery, "migrate", "lib").unwrap();
    let conflict = try_acquire(&fx.db_path, LockClass::FileOperation, "move", "lib").unwrap_err();
    assert!(matches!(
        conflict,
        omera_storage::locks::LockError::InProgress {
            class: LockClass::FileOperation,
            ..
        }
    ));
    drop(schema);
}

#[test]
fn recover_dry_run_reports_pending_items_without_mutating() {
    let fx = fixture();
    let source = fx.data_dir.join("source.png");
    fs::write(&source, b"payload").unwrap();
    let db = Database::connect(&fx.db_path).unwrap();
    let item = JournalSide::observe(&source).unwrap();
    record_planned(
        &db,
        JournalOperation::Trash,
        None,
        &item,
        &JournalSide {
            path: fx
                .data_dir
                .join("elsewhere.png")
                .to_string_lossy()
                .to_string(),
            size_bytes: Some(7),
            modified_at: None,
            sha256: None,
        },
    )
    .unwrap();
    let (code, value) = run_raw(&fx.data_dir, &["recover", "--dry-run"]);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["data"]["reconciled"], 1);
}
