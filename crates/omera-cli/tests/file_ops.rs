//! End-to-end tests for M4 folder registration, scan, import, move, trash and
//! stack-draft cull (#508).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use omera_domain::{Container, ImageFile};
use omera_storage::locks::{library_identity_hash, try_acquire, LockClass};
use omera_storage::Database;
use serde_json::{json, Value};
use tempfile::TempDir;

const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89, 0, 0, 0, 10, b'I', b'D', b'A', b'T',
    0x78, 0x9C, b'c', 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0, 0, 0, 0,
    b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
];

struct Base {
    _dir: TempDir,
    data_dir: PathBuf,
    db_path: PathBuf,
    root: PathBuf,
}

fn base() -> Base {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let data_dir = root.join("appdata");
    fs::create_dir_all(&data_dir).unwrap();
    let db_path = data_dir.join("omera.db");
    Database::connect(&db_path).unwrap();
    Base {
        _dir: dir,
        data_dir,
        db_path,
        root,
    }
}

fn png(path: &Path) {
    fs::write(path, TINY_PNG).unwrap();
}

fn managed_folder(db: &Database, dir: &Path) -> i64 {
    fs::create_dir_all(dir).unwrap();
    db.add_folder_with_mode(
        dir.to_string_lossy().as_ref(),
        "managed",
        None,
        None,
        None,
        false,
    )
    .unwrap()
    .id
}

fn link_folder(db: &Database, dir: &Path) -> i64 {
    fs::create_dir_all(dir).unwrap();
    db.add_folder_with_mode(
        dir.to_string_lossy().as_ref(),
        "link",
        None,
        None,
        None,
        false,
    )
    .unwrap()
    .id
}

fn insert_file(
    db: &Database,
    folder_id: i64,
    path: &Path,
    stack: Option<(&str, i32)>,
    rating: Option<u8>,
) -> i64 {
    let metadata = fs::metadata(path).unwrap();
    db.upsert_file(&ImageFile {
        id: None,
        folder_id: Some(folder_id),
        path: path.to_string_lossy().to_string(),
        size_bytes: metadata.len(),
        modified_at: 100,
        container: Container::Png,
        metadata: None,
        rating,
        aesthetic_score: None,
        motion_score: None,
        is_favorite: false,
        is_nsfw: false,
        stack_id: stack.map(|(id, _)| id.to_string()),
        stack_order: stack.map(|(_, order)| order).unwrap_or(0),
        notes: None,
        source_url: None,
        content_hash: None,
        source_title: None,
        captured_at: None,
        capture_channel: None,
        missing_at: None,
    })
    .unwrap()
}

fn run_cli_raw(data_dir: &Path, extra: &[&str], args: &[&str]) -> (i32, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_omera-cli"))
        .arg("--json")
        .arg("--data-dir")
        .arg(data_dir)
        .args(extra)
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

fn run_cli(data_dir: &Path, args: &[String]) -> (i32, Value) {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_cli_raw(data_dir, &[], &refs)
}

fn cli_ok(data_dir: &Path, args: &[String]) -> Value {
    let (code, value) = run_cli(data_dir, args);
    assert_eq!(code, 0, "unexpected failure for {args:?}: {value}");
    assert_eq!(value["ok"], true);
    value["data"].clone()
}

fn cli_error(data_dir: &Path, args: &[String]) -> (i32, String) {
    let (code, value) = run_cli(data_dir, args);
    assert_eq!(value["ok"], false, "expected error envelope: {value}");
    (
        code,
        value["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    )
}

fn args(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| part.to_string()).collect()
}

fn id_str(id: i64) -> String {
    id.to_string()
}

fn request_line(id: u64, method: &str, params: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

fn tool_line(id: u64, name: &str, arguments: Value) -> String {
    request_line(
        id,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
}

fn run_mcp(data_dir: &Path, extra_args: &[&str], lines: &[String]) -> Vec<Value> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_omera-cli"));
    command
        .arg("--data-dir")
        .arg(data_dir)
        .arg("mcp")
        .args(extra_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for line in lines {
            stdin.write_all(line.as_bytes()).unwrap();
            stdin.write_all(b"\n").unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(0),
        "MCP server failed; stdout: {stdout:?}; stderr: {stderr:?}"
    );
    stdout
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            serde_json::from_str::<Value>(line).unwrap_or_else(|error| panic!("{error}: {line}"))
        })
        .collect()
}

fn response_by_id(responses: &[Value], id: u64) -> &Value {
    responses
        .iter()
        .find(|response| response["id"] == id)
        .unwrap_or_else(|| panic!("no response for id {id}: {responses:?}"))
}

fn tool_data(response: &Value) -> Value {
    assert!(
        response.get("error").is_none(),
        "protocol error: {response}"
    );
    let result = &response["result"];
    assert_ne!(result["isError"], true, "tool error: {response}");
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

fn tool_error_code(response: &Value) -> String {
    assert!(
        response.get("error").is_none(),
        "protocol error: {response}"
    );
    let parsed: Value =
        serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    parsed["error"]["code"].as_str().unwrap().to_string()
}

#[test]
fn folders_add_and_scan_validate_paths_and_run_jobs() {
    let fx = base();
    let managed_dir = fx.root.join("vault");
    let db = Database::connect(&fx.db_path).unwrap();

    // A missing link path is rejected without creating anything.
    let missing = fx.root.join("does-not-exist");
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["folders", "add", missing.to_string_lossy().as_ref()]),
    );
    assert_eq!(code, 1, "{error}");
    assert_eq!(error, "invalid_path");
    assert!(!missing.exists());

    // Managed mode creates the directory and canonicalizes it.
    let added = cli_ok(
        &fx.data_dir,
        &args(&[
            "folders",
            "add",
            managed_dir.to_string_lossy().as_ref(),
            "--mode",
            "managed",
        ]),
    );
    assert_eq!(added["folder"]["folder_type"], "managed");
    assert_eq!(added["mode"], "managed");
    assert!(added["root_id"].as_str().unwrap().len() == 36);
    let folder = added["folder"]["path"].as_str().unwrap().to_string();
    assert!(Path::new(&folder).is_dir());

    // Duplicate registration is a conflict.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["folders", "add", &folder, "--mode", "managed"]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "already_exists");

    // Unknown mode is a usage error.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["folders", "add", &folder, "--mode", "bogus"]),
    );
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");

    // A managed folder that does not exist yet is created.
    let auto_dir = fx.root.join("auto-vault");
    let auto = cli_ok(
        &fx.data_dir,
        &args(&[
            "folders",
            "add",
            auto_dir.to_string_lossy().as_ref(),
            "--mode",
            "managed",
        ]),
    );
    assert!(auto_dir.is_dir());
    assert_eq!(auto["folder"]["folder_type"], "managed");

    // Scan indexes the folder inline by default.
    png(&Path::new(&folder).join("avatar.png"));
    let folder_id = added["folder"]["id"].as_i64().unwrap();
    let scanned = cli_ok(
        &fx.data_dir,
        &args(&["scan", "--folder", &id_str(folder_id)]),
    );
    assert_eq!(scanned["detached"], false);
    assert_eq!(scanned["job"]["state"], "succeeded");
    assert_eq!(scanned["job"]["result"]["folders"][0]["found"], 1);
    let db_read = Database::open_read_only(&fx.db_path).unwrap();
    assert_eq!(db_read.count_files(folder_id).unwrap(), 1);
    drop(db_read);

    // --wait and --detach cannot be combined.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["scan", "--folder", &id_str(folder_id), "--wait", "--detach"]),
    );
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");

    // Detached scan runs in a worker process and completes.
    png(&Path::new(&folder).join("second.png"));
    let detached = cli_ok(
        &fx.data_dir,
        &args(&["scan", "--folder", &id_str(folder_id), "--detach"]),
    );
    assert_eq!(detached["detached"], true);
    assert!(detached["worker_pid"].as_u64().unwrap() > 0);
    let job_id = detached["job"]["id"].as_str().unwrap().to_string();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let status = cli_ok(&fx.data_dir, &args(&["jobs", "status", &job_id]));
        let state = status["job"]["state"].as_str().unwrap();
        if state == "succeeded" {
            break;
        }
        assert!(
            state == "queued" || state == "running",
            "unexpected detached scan state {state}: {status}"
        );
        assert!(Instant::now() < deadline, "detached scan never finished");
        std::thread::sleep(Duration::from_millis(100));
    }
    let db_read = Database::open_read_only(&fx.db_path).unwrap();
    assert_eq!(db_read.count_files(folder_id).unwrap(), 2);

    // Read-only refuses scan.
    let (code, value) = run_cli_raw(
        &fx.data_dir,
        &["--read-only"],
        &["scan", "--folder", &id_str(folder_id)],
    );
    assert_eq!(code, 5, "{value}");
    assert_eq!(value["error"]["code"], "read_only");
    drop(db);
}

#[test]
fn move_requires_a_plan_and_reports_sidecar_and_collision_outcomes() {
    let fx = base();
    let db = Database::connect(&fx.db_path).unwrap();
    let source_dir = fx.root.join("source");
    let dest_dir = fx.root.join("dest");
    let source_id = managed_folder(&db, &source_dir);
    let dest_folder = managed_folder(&db, &dest_dir);
    let dest_id = dest_folder;

    let photo = source_dir.join("photo.png");
    png(&photo);
    fs::write(
        source_dir.join("photo.txt"),
        b"a cat\nSteps: 20, Sampler: Euler",
    )
    .unwrap();
    let conflict = source_dir.join("conflict.png");
    fs::write(&conflict, b"source bytes").unwrap();
    let existing = dest_dir.join("conflict.png");
    fs::write(&existing, b"original destination").unwrap();
    let photo_id = insert_file(&db, source_id, &photo, None, None);
    let conflict_id = insert_file(&db, source_id, &conflict, None, None);
    drop(db);

    // Dry-run by default: only the plan record is written.
    let dry = cli_ok(
        &fx.data_dir,
        &args(&[
            "move",
            &id_str(photo_id),
            &id_str(conflict_id),
            "--to",
            &id_str(dest_id),
        ]),
    );
    assert_eq!(dry["dry_run"], true);
    assert!(dry["plan_id"].as_str().unwrap().starts_with("plan_"));
    assert_eq!(dry["matched"], 2);
    assert_eq!(dry["allowed"], 1);
    assert_eq!(dry["blocked"], 1);
    let photo_preview = &dry["items"][0];
    assert_eq!(photo_preview["file_id"], photo_id);
    assert_eq!(photo_preview["allowed"], true);
    assert!(photo_preview["included_sidecars"][0]
        .as_str()
        .unwrap()
        .ends_with("photo.txt"));
    let conflict_preview = &dry["items"][1];
    assert_eq!(conflict_preview["allowed"], false);
    assert_eq!(conflict_preview["reason"], "destination_exists");
    assert!(photo.exists());
    assert!(!dest_dir.join("photo.png").exists());
    assert!(existing.exists());
    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert_eq!(
        db.get_file_by_id(photo_id).unwrap().unwrap().folder_id,
        Some(source_id)
    );
    let plan_count: i64 = db
        .connection()
        .query_row("SELECT COUNT(*) FROM operation_plans", [], |row| row.get(0))
        .unwrap();
    assert_eq!(plan_count, 1);
    drop(db);

    let plan_id = dry["plan_id"].as_str().unwrap().to_string();
    let executed = cli_ok(
        &fx.data_dir,
        &args(&[
            "move",
            &id_str(photo_id),
            &id_str(conflict_id),
            "--to",
            &id_str(dest_id),
            "--plan",
            &plan_id,
        ]),
    );
    assert_eq!(executed["dry_run"], false);
    assert_eq!(executed["succeeded"], 1);
    assert_eq!(executed["failed"], 1);
    assert_eq!(executed["items"][0]["ok"], true);
    assert_eq!(executed["items"][1]["ok"], false);
    assert_eq!(executed["items"][1]["reason"], "destination_exists");
    assert!(!photo.exists());
    assert!(!source_dir.join("photo.txt").exists());
    assert!(dest_dir.join("photo.png").exists());
    assert!(dest_dir.join("photo.txt").exists());
    assert!(conflict.exists());
    assert_eq!(fs::read(&existing).unwrap(), b"original destination");
    let db = Database::open_read_only(&fx.db_path).unwrap();
    let moved = db.get_file_by_id(photo_id).unwrap().unwrap();
    assert_eq!(moved.folder_id, Some(dest_id));
    assert!(moved.path.ends_with("photo.png"));
    drop(db);

    // The plan is single-use.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "move",
            &id_str(photo_id),
            &id_str(conflict_id),
            "--to",
            &id_str(dest_id),
            "--plan",
            &plan_id,
        ]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "plan_used");

    // A changed target is stale; changed parameters are a mismatch.
    let stale_file = source_dir.join("stale.png");
    fs::write(&stale_file, b"v1").unwrap();
    let db = Database::connect(&fx.db_path).unwrap();
    let stale_id = insert_file(&db, source_id, &stale_file, None, None);
    drop(db);
    let dry = cli_ok(
        &fx.data_dir,
        &args(&["move", &id_str(stale_id), "--to", &id_str(dest_id)]),
    );
    let stale_plan = dry["plan_id"].as_str().unwrap().to_string();
    fs::write(&stale_file, b"version two").unwrap();
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "move",
            &id_str(stale_id),
            "--to",
            &id_str(dest_id),
            "--plan",
            &stale_plan,
        ]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "plan_stale");
    assert!(stale_file.exists());

    let third_dir = fx.root.join("third");
    let db = Database::connect(&fx.db_path).unwrap();
    let third_id = managed_folder(&db, &third_dir);
    drop(db);
    fs::write(&stale_file, b"v1").unwrap();
    let dry = cli_ok(
        &fx.data_dir,
        &args(&["move", &id_str(stale_id), "--to", &id_str(dest_id)]),
    );
    let mismatch_plan = dry["plan_id"].as_str().unwrap().to_string();
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "move",
            &id_str(stale_id),
            "--to",
            &id_str(third_id),
            "--plan",
            &mismatch_plan,
        ]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "plan_mismatch");
    assert!(stale_file.exists());

    // --dry-run and --plan cannot be combined.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "move",
            &id_str(stale_id),
            "--to",
            &id_str(third_id),
            "--dry-run",
            "--plan",
            &mismatch_plan,
        ]),
    );
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");
}

#[test]
fn shared_sidecars_and_linked_folders_keep_existing_protection_rules() {
    let fx = base();
    let db = Database::connect(&fx.db_path).unwrap();
    let source_dir = fx.root.join("frames");
    let dest_dir = fx.root.join("moved");
    let linked_dir = fx.root.join("linked");
    let source_id = managed_folder(&db, &source_dir);
    let dest_id = managed_folder(&db, &dest_dir);
    let linked_id = link_folder(&db, &linked_dir);

    let png_file = source_dir.join("frame.png");
    let jpg_file = source_dir.join("frame.jpg");
    png(&png_file);
    fs::write(&jpg_file, b"jpg bytes").unwrap();
    let shared_sidecar = source_dir.join("frame.json");
    fs::write(&shared_sidecar, br#"{"prompt":"shared"}"#).unwrap();
    let png_id = insert_file(&db, source_id, &png_file, None, None);
    insert_file(&db, source_id, &jpg_file, None, None);

    let linked_file = linked_dir.join("linked.png");
    png(&linked_file);
    let linked_file_id = insert_file(&db, linked_id, &linked_file, None, None);
    drop(db);

    // Moving one of two sibling media leaves the shared sidecar behind.
    let dry = cli_ok(
        &fx.data_dir,
        &args(&["move", &id_str(png_id), "--to", &id_str(dest_id)]),
    );
    assert_eq!(dry["allowed"], 1);
    assert_eq!(
        dry["items"][0]["included_sidecars"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    let excluded = &dry["items"][0]["excluded_sidecars"][0];
    assert_eq!(excluded["reason"], "ambiguous_sibling_media");
    let plan_id = dry["plan_id"].as_str().unwrap().to_string();
    let executed = cli_ok(
        &fx.data_dir,
        &args(&[
            "move",
            &id_str(png_id),
            "--to",
            &id_str(dest_id),
            "--plan",
            &plan_id,
        ]),
    );
    assert_eq!(executed["succeeded"], 1);
    assert!(dest_dir.join("frame.png").exists());
    assert!(!dest_dir.join("frame.json").exists());
    assert!(shared_sidecar.exists());
    assert!(jpg_file.exists());

    // A linked source is read-only: blocked in the preview and never trashed.
    let dry = cli_ok(&fx.data_dir, &args(&["trash", &id_str(linked_file_id)]));
    assert_eq!(dry["allowed"], 0);
    assert_eq!(dry["blocked"], 1);
    assert_eq!(dry["items"][0]["reason"], "linked_source_read_only");
    let plan_id = dry["plan_id"].as_str().unwrap().to_string();
    let executed = cli_ok(
        &fx.data_dir,
        &args(&["trash", &id_str(linked_file_id), "--plan", &plan_id]),
    );
    assert_eq!(executed["succeeded"], 0);
    assert_eq!(executed["failed"], 1);
    assert_eq!(executed["items"][0]["reason"], "linked_source_read_only");
    assert!(linked_file.exists());
}

#[test]
fn trash_and_cull_mirror_stack_draft_selection_and_use_os_trash() {
    let fx = base();
    let db = Database::connect(&fx.db_path).unwrap();
    let dir = fx.root.join("stack-vault");
    let folder_id = managed_folder(&db, &dir);
    let hero = dir.join("hero.png");
    let low = dir.join("draft_low.png");
    let mid = dir.join("draft_mid.png");
    let high = dir.join("draft_high.png");
    let equal = dir.join("draft_equal.png");
    png(&hero);
    png(&low);
    png(&mid);
    png(&high);
    png(&equal);
    insert_file(&db, folder_id, &hero, Some(("stack-1", 0)), None);
    let low_id = insert_file(&db, folder_id, &low, Some(("stack-1", 1)), None);
    let mid_id = insert_file(&db, folder_id, &mid, Some(("stack-1", 2)), Some(2));
    insert_file(&db, folder_id, &high, Some(("stack-1", 3)), Some(5));
    insert_file(&db, folder_id, &equal, Some(("stack-1", 4)), Some(3));
    drop(db);

    // Invalid threshold is a domain error.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["cull", "--stack", "stack-1", "--min-rating", "0"]),
    );
    assert_eq!(code, 1, "{error}");
    assert_eq!(error, "invalid_rating");

    // Dry-run selects exactly the drafts below the threshold.
    let dry = cli_ok(
        &fx.data_dir,
        &args(&["cull", "--stack", "stack-1", "--min-rating", "3"]),
    );
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["matched"], 2);
    let selected: Vec<i64> = dry["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["file_id"].as_i64().unwrap())
        .collect();
    assert!(selected.contains(&low_id));
    assert!(selected.contains(&mid_id));
    assert!(hero.exists() && low.exists() && mid.exists());
    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert!(db.get_file_by_id(low_id).unwrap().is_some());
    drop(db);

    // Mismatched threshold/stack parameters cannot reuse the plan.
    let plan_id = dry["plan_id"].as_str().unwrap().to_string();
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "cull",
            "--stack",
            "stack-1",
            "--min-rating",
            "4",
            "--plan",
            &plan_id,
        ]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "plan_mismatch");

    let executed = cli_ok(
        &fx.data_dir,
        &args(&[
            "cull",
            "--stack",
            "stack-1",
            "--min-rating",
            "3",
            "--plan",
            &plan_id,
        ]),
    );
    assert_eq!(executed["succeeded"], 2);
    assert_eq!(executed["failed"], 0);
    assert!(!low.exists(), "culled draft should be moved to OS trash");
    assert!(!mid.exists());
    assert!(hero.exists() && high.exists() && equal.exists());
    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert!(db
        .get_file_by_id(low_id)
        .unwrap()
        .unwrap()
        .missing_at
        .is_some());
    assert!(db
        .get_file_by_id(mid_id)
        .unwrap()
        .unwrap()
        .missing_at
        .is_some());
    assert!(db
        .get_file_by_path(&low.to_string_lossy())
        .unwrap()
        .is_none());
    assert!(db
        .get_file_by_path(&mid.to_string_lossy())
        .unwrap()
        .is_none());
    let present: i64 = db
        .connection()
        .query_row(
            "SELECT COUNT(*) FROM files WHERE folder_id = ?1 AND missing_at IS NULL",
            [folder_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(present, 3);
    drop(db);

    // Trash sends the file to the OS trash and marks the row missing.
    let trash_file = dir.join("trash-me.png");
    png(&trash_file);
    let db = Database::connect(&fx.db_path).unwrap();
    let trash_id = insert_file(&db, folder_id, &trash_file, None, None);
    drop(db);
    let dry = cli_ok(&fx.data_dir, &args(&["trash", &id_str(trash_id)]));
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["allowed"], 1);
    let plan_id = dry["plan_id"].as_str().unwrap().to_string();
    let executed = cli_ok(
        &fx.data_dir,
        &args(&["trash", &id_str(trash_id), "--plan", &plan_id]),
    );
    assert_eq!(executed["succeeded"], 1);
    assert!(!trash_file.exists());
    let db = Database::open_read_only(&fx.db_path).unwrap();
    let remaining = db.get_file_by_id(trash_id).unwrap().unwrap();
    assert!(remaining.missing_at.is_some());
}

#[test]
fn import_plans_copy_and_move_import_and_validates_targets() {
    let fx = base();
    let db = Database::connect(&fx.db_path).unwrap();
    let target_dir = fx.root.join("vault");
    let target_id = managed_folder(&db, &target_dir);
    let link_dir = fx.root.join("linked");
    let link_id = link_folder(&db, &link_dir);
    drop(db);

    let external = fx.root.join("incoming");
    fs::create_dir_all(&external).unwrap();
    let first = external.join("incoming.png");
    let second = external.join("second.png");
    png(&first);
    fs::write(&second, b"second file").unwrap();
    fs::write(external.join("incoming.txt"), b"sidecar prompt").unwrap();

    // Non-managed destinations are rejected.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "import",
            first.to_string_lossy().as_ref(),
            "--folder",
            &id_str(link_id),
        ]),
    );
    assert_eq!(code, 1, "{error}");
    assert_eq!(error, "invalid_destination");
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "import",
            first.to_string_lossy().as_ref(),
            "--folder",
            "9999",
        ]),
    );
    assert_eq!(code, 3, "{error}");
    assert_eq!(error, "folder_not_found");

    // Default is a dry-run plan and changes nothing but the plan row.
    let dry = cli_ok(
        &fx.data_dir,
        &args(&[
            "import",
            first.to_string_lossy().as_ref(),
            second.to_string_lossy().as_ref(),
            "--folder",
            &id_str(target_id),
        ]),
    );
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["matched"], 2);
    assert_eq!(dry["target_folder_id"], target_id);
    assert_eq!(dry["items"][0]["is_file"], true);
    assert!(!target_dir.join("incoming.png").exists());
    assert!(first.exists());
    let plan_id = dry["plan_id"].as_str().unwrap().to_string();
    let executed = cli_ok(
        &fx.data_dir,
        &args(&[
            "import",
            first.to_string_lossy().as_ref(),
            second.to_string_lossy().as_ref(),
            "--folder",
            &id_str(target_id),
            "--plan",
            &plan_id,
        ]),
    );
    assert_eq!(executed["succeeded"], 2);
    assert_eq!(executed["failed"], 0);
    assert!(target_dir.join("incoming.png").is_file());
    assert!(target_dir.join("incoming.txt").is_file());
    assert!(target_dir.join("second.png").is_file());
    assert!(
        first.exists() && second.exists(),
        "copy-import preserves sources"
    );
    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert_eq!(db.count_files(target_id).unwrap(), 2);
    drop(db);

    // Move-import moves the source to the OS trash after publishing the copy.
    let moving = external.join("move-me.png");
    png(&moving);
    let dry = cli_ok(
        &fx.data_dir,
        &args(&[
            "import",
            moving.to_string_lossy().as_ref(),
            "--folder",
            &id_str(target_id),
            "--move",
        ]),
    );
    let plan_id = dry["plan_id"].as_str().unwrap().to_string();
    let executed = cli_ok(
        &fx.data_dir,
        &args(&[
            "import",
            moving.to_string_lossy().as_ref(),
            "--folder",
            &id_str(target_id),
            "--move",
            "--plan",
            &plan_id,
        ]),
    );
    assert_eq!(executed["succeeded"], 1);
    assert_eq!(executed["items"][0]["source_moved"], true);
    assert!(!moving.exists());
    assert!(target_dir.join("move-me.png").is_file());
    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert_eq!(db.count_files(target_id).unwrap(), 3);
    drop(db);

    // A source that changes after the dry run makes the plan stale.
    let stale = external.join("stale.png");
    fs::write(&stale, b"one").unwrap();
    let dry = cli_ok(
        &fx.data_dir,
        &args(&[
            "import",
            stale.to_string_lossy().as_ref(),
            "--folder",
            &id_str(target_id),
        ]),
    );
    let plan_id = dry["plan_id"].as_str().unwrap().to_string();
    fs::write(&stale, b"much longer content").unwrap();
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "import",
            stale.to_string_lossy().as_ref(),
            "--folder",
            &id_str(target_id),
            "--plan",
            &plan_id,
        ]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "plan_stale");
    assert!(!target_dir.join("stale.png").exists());

    // Conflicting flags and caps are rejected.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "import",
            stale.to_string_lossy().as_ref(),
            "--folder",
            &id_str(target_id),
            "--copy",
            "--move",
        ]),
    );
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "import",
            stale.to_string_lossy().as_ref(),
            "--folder",
            &id_str(target_id),
            "--dry-run",
            "--plan",
            &plan_id,
        ]),
    );
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");
}

#[test]
fn file_commands_conflict_with_the_shared_file_lock_and_keep_the_plan() {
    let fx = base();
    let db = Database::connect(&fx.db_path).unwrap();
    let dir = fx.root.join("vault");
    let folder_id = managed_folder(&db, &dir);
    let file_path = dir.join("locked.png");
    png(&file_path);
    let file_id = insert_file(&db, folder_id, &file_path, None, None);
    drop(db);

    let dry = cli_ok(&fx.data_dir, &args(&["trash", &id_str(file_id)]));
    let plan_id = dry["plan_id"].as_str().unwrap().to_string();
    let identity = library_identity_hash(&fx.db_path).unwrap();
    let held = try_acquire(
        &fx.db_path,
        LockClass::FileOperation,
        "desktop-move",
        &identity,
    )
    .unwrap();

    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["trash", &id_str(file_id), "--plan", &plan_id]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "operation_in_progress");
    assert!(
        file_path.exists(),
        "locked operation must not touch the file"
    );
    assert_eq!(fs::read(&file_path).unwrap(), TINY_PNG);

    drop(held);
    let executed = cli_ok(
        &fx.data_dir,
        &args(&["trash", &id_str(file_id), "--plan", &plan_id]),
    );
    assert_eq!(executed["succeeded"], 1);
    assert!(!file_path.exists());
}

#[test]
fn mcp_file_tools_gate_permissions_annotations_and_dry_run_plans() {
    let fx = base();
    let db = Database::connect(&fx.db_path).unwrap();
    let source_dir = fx.root.join("source");
    let dest_dir = fx.root.join("dest");
    let source_id = managed_folder(&db, &source_dir);
    let dest_id = managed_folder(&db, &dest_dir);
    let movable = source_dir.join("agent.png");
    png(&movable);
    let movable_id = insert_file(&db, source_id, &movable, None, None);
    drop(db);

    // Default read-only server: none of the M4 file tools are listed.
    let responses = run_mcp(
        &fx.data_dir,
        &[],
        &[
            request_line(1, "tools/list", json!({})),
            tool_line(
                2,
                "move_files",
                json!({ "file_ids": [movable_id], "destination_folder_id": dest_id }),
            ),
            tool_line(3, "trash_files", json!({ "file_ids": [movable_id] })),
        ],
    );
    let tools = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap();
    for name in [
        "add_folder",
        "scan_folder",
        "import_files",
        "move_files",
        "trash_files",
        "cull_files",
    ] {
        assert!(!tools.iter().any(|tool| tool["name"] == name), "{name}");
    }
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "permission_denied"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 3)),
        "permission_denied"
    );

    // Ingest grants add_folder/scan_folder/import_files, not move/trash.
    let new_folder = fx.root.join("agent-vault");
    let responses = run_mcp(
        &fx.data_dir,
        &["--allow", "ingest"],
        &[
            request_line(1, "tools/list", json!({})),
            tool_line(
                2,
                "add_folder",
                json!({ "path": new_folder.to_string_lossy(), "mode": "managed" }),
            ),
            tool_line(
                3,
                "import_files",
                json!({
                    "paths": [movable.to_string_lossy()],
                    "folder_id": source_id,
                    "dry_run": false,
                    "transform_spec": null
                }),
            ),
            tool_line(
                4,
                "import_files",
                json!({
                    "paths": [movable.to_string_lossy()],
                    "folder_id": source_id,
                    "move": true
                }),
            ),
            tool_line(
                5,
                "move_files",
                json!({ "file_ids": [movable_id], "destination_folder_id": dest_id }),
            ),
            tool_line(6, "trash_files", json!({ "file_ids": [movable_id] })),
            tool_line(
                7,
                "cull_files",
                json!({ "stack_id": "stack-1", "min_rating": 3 }),
            ),
        ],
    );
    let tools = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap();
    for name in ["add_folder", "scan_folder", "import_files"] {
        let tool = tools
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("missing tool {name}"));
        assert_eq!(tool["annotations"]["readOnlyHint"], false, "{name}");
    }
    let import_tool = tools
        .iter()
        .find(|tool| tool["name"] == "import_files")
        .unwrap();
    assert_eq!(import_tool["annotations"]["destructiveHint"], true);
    let added = tool_data(response_by_id(&responses, 2));
    assert_eq!(added["folder"]["folder_type"], "managed");
    assert!(new_folder.is_dir());

    // Contradictory plan arguments are usage errors; move-import is denied.
    assert_eq!(
        tool_error_code(response_by_id(&responses, 3)),
        "usage_error"
    );
    let denied = response_by_id(&responses, 4);
    let envelope: Value =
        serde_json::from_str(denied["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(envelope["error"]["code"], "permission_denied");
    assert_eq!(
        tool_error_code(response_by_id(&responses, 5)),
        "permission_denied"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 6)),
        "permission_denied"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 7)),
        "permission_denied"
    );

    // Import dry-run by default returns a plan and leaves the vault empty.
    let import_source = fx.root.join("mcp-incoming.png");
    png(&import_source);
    let responses = run_mcp(
        &fx.data_dir,
        &["--allow", "ingest"],
        &[tool_line(
            1,
            "import_files",
            json!({
                "paths": [import_source.to_string_lossy()],
                "folder_id": source_id
            }),
        )],
    );
    let dry = tool_data(response_by_id(&responses, 1));
    assert_eq!(dry["dry_run"], true);
    assert!(dry["plan_id"].as_str().unwrap().starts_with("plan_"));
    assert!(!source_dir.join("mcp-incoming.png").exists());

    // Move session can plan and execute, but respects the payload cap.
    let responses = run_mcp(
        &fx.data_dir,
        &["--allow", "move"],
        &[
            tool_line(
                1,
                "move_files",
                json!({
                    "file_ids": [movable_id],
                    "destination_folder_id": dest_id
                }),
            ),
            tool_line(
                2,
                "move_files",
                json!({
                    "file_ids": [movable_id],
                    "destination_folder_id": dest_id,
                    "dry_run": false
                }),
            ),
            tool_line(
                3,
                "move_files",
                json!({
                    "file_ids": [movable_id],
                    "destination_folder_id": dest_id,
                    "plan_id": "plan_missing"
                }),
            ),
        ],
    );
    let dry = tool_data(response_by_id(&responses, 1));
    assert_eq!(dry["dry_run"], true);
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "usage_error"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 3)),
        "plan_not_found"
    );

    let plan_id = dry["plan_id"].as_str().unwrap().to_string();
    let responses = run_mcp(
        &fx.data_dir,
        &["--allow", "move"],
        &[
            tool_line(
                1,
                "move_files",
                json!({
                    "file_ids": [movable_id],
                    "destination_folder_id": dest_id,
                    "dry_run": false,
                    "plan_id": plan_id
                }),
            ),
            tool_line(
                2,
                "move_files",
                json!({
                    "file_ids": (1..=10001).collect::<Vec<i64>>(),
                    "destination_folder_id": dest_id
                }),
            ),
            tool_line(
                3,
                "move_files",
                json!({ "file_ids": [], "destination_folder_id": dest_id }),
            ),
        ],
    );
    let executed = tool_data(response_by_id(&responses, 1));
    assert_eq!(executed["succeeded"], 1);
    assert!(dest_dir.join("agent.png").is_file());
    assert!(!movable.exists());
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "payload_too_large"
    );
    let empty = response_by_id(&responses, 3);
    assert_eq!(empty["error"]["code"], -32602, "{empty}");

    // Trash session sees cull_files and gets an invalid_rating domain error.
    let responses = run_mcp(
        &fx.data_dir,
        &["--allow", "trash"],
        &[
            request_line(1, "tools/list", json!({})),
            tool_line(
                2,
                "cull_files",
                json!({ "stack_id": "stack-1", "min_rating": 11 }),
            ),
            tool_line(
                3,
                "cull_files",
                json!({ "stack_id": "stack-1", "min_rating": 3 }),
            ),
        ],
    );
    let tools = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap();
    let cull_tool = tools
        .iter()
        .find(|tool| tool["name"] == "cull_files")
        .unwrap();
    assert_eq!(cull_tool["annotations"]["destructiveHint"], true);
    assert_eq!(cull_tool["annotations"]["readOnlyHint"], false);
    assert!(!tools.iter().any(|tool| tool["name"] == "move_files"));
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "invalid_rating"
    );
    let cull_dry = tool_data(response_by_id(&responses, 3));
    assert_eq!(cull_dry["dry_run"], true);
    assert_eq!(cull_dry["matched"], 0);
}

#[test]
fn mcp_scan_folder_waits_inline_when_requested() {
    let fx = base();
    let db = Database::connect(&fx.db_path).unwrap();
    let dir = fx.root.join("scan-vault");
    let folder_id = managed_folder(&db, &dir);
    png(&dir.join("indexed.png"));
    drop(db);

    let responses = run_mcp(
        &fx.data_dir,
        &["--allow", "ingest"],
        &[tool_line(
            1,
            "scan_folder",
            json!({ "folder_id": folder_id, "wait_seconds": 20 }),
        )],
    );
    let scanned = tool_data(response_by_id(&responses, 1));
    assert_eq!(scanned["detached"], true);
    assert_eq!(scanned["timed_out"], false);
    assert_eq!(scanned["job"]["state"], "succeeded");
    assert_eq!(scanned["job"]["result"]["folders"][0]["found"], 1);
    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert_eq!(db.count_files(folder_id).unwrap(), 1);
}
