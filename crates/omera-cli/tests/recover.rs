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
    assert!(value["error"]["message"]
        .as_str()
        .unwrap()
        .contains("migrate"));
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
