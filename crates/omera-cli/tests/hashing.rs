//! End-to-end tests for content-hash backfill (`assets hash`) and
//! `find-duplicates` (CLI + MCP) introduced during M2 field acceptance.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use omera_domain::{Container, ImageFile};
use omera_storage::Database;
use serde_json::{json, Value};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    data_dir: PathBuf,
    db_path: PathBuf,
    dup_a: i64,
    dup_b: i64,
    unique: i64,
    nsfw_dup: i64,
}

fn write_file(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
}

fn insert(db: &Database, folder_id: i64, path: &Path, nsfw: bool) -> i64 {
    let metadata = fs::metadata(path).unwrap();
    db.upsert_file(&ImageFile {
        id: None,
        folder_id: Some(folder_id),
        path: path.to_string_lossy().to_string(),
        size_bytes: metadata.len(),
        modified_at: 10,
        container: Container::Png,
        metadata: None,
        rating: None,
        aesthetic_score: None,
        motion_score: None,
        is_favorite: false,
        is_nsfw: nsfw,
        stack_id: None,
        stack_order: 0,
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

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let data_dir = root.join("appdata");
    fs::create_dir_all(&data_dir).unwrap();
    let db_path = data_dir.join("omera.db");
    let db = Database::connect(&db_path).unwrap();
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    let folder = db.add_folder(vault.to_string_lossy().as_ref()).unwrap();
    let dup_a_path = vault.join("dup-a.png");
    let dup_b_path = vault.join("dup-b.png");
    let unique_path = vault.join("unique.png");
    let nsfw_path = vault.join("secret.png");
    write_file(&dup_a_path, b"duplicate-bytes");
    write_file(&dup_b_path, b"duplicate-bytes");
    write_file(&unique_path, b"unique-bytes");
    write_file(&nsfw_path, b"duplicate-bytes");
    let dup_a = insert(&db, folder.id, &dup_a_path, false);
    let dup_b = insert(&db, folder.id, &dup_b_path, false);
    let unique = insert(&db, folder.id, &unique_path, false);
    let nsfw_dup = insert(&db, folder.id, &nsfw_path, true);
    Fixture {
        _dir: dir,
        data_dir,
        db_path,
        dup_a,
        dup_b,
        unique,
        nsfw_dup,
    }
}

fn run_cli(data_dir: &Path, args: &[String]) -> (i32, Value) {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = Command::new(env!("CARGO_BIN_EXE_omera-cli"))
        .arg("--json")
        .arg("--data-dir")
        .arg(data_dir)
        .args(&refs)
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let value = serde_json::from_str(&stdout)
        .unwrap_or_else(|error| panic!("non-JSON stdout ({error}): {stdout:?}; stderr: {stderr}"));
    (code, value)
}

fn cli_ok(data_dir: &Path, args: &[String]) -> Value {
    let (code, value) = run_cli(data_dir, args);
    assert_eq!(code, 0, "unexpected failure for {args:?}: {value}");
    assert_eq!(value["ok"], true);
    value["data"].clone()
}

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn assets_hash_populates_content_sha256_and_find_duplicates_groups_files() {
    let fx = fixture();

    // Before hashing: everything is unhashed.
    let before = cli_ok(&fx.data_dir, &args(&["find-duplicates"]));
    assert_eq!(before["total_groups"], 0);
    assert_eq!(before["unhashed_count"], 3, "NSFW excluded by default");
    assert_eq!(before["nsfw_excluded"], 1);

    // Hash a bounded batch, then the rest.
    let hashed = cli_ok(&fx.data_dir, &args(&["assets", "hash", "--limit", "2"]));
    assert_eq!(hashed["job"]["state"], "succeeded");
    assert_eq!(hashed["job"]["result"]["hashed"], 2);
    let hashed_rest = cli_ok(&fx.data_dir, &args(&["assets", "hash"]));
    assert_eq!(hashed_rest["job"]["result"]["hashed"], 2);

    // Hash the explicit ids too (idempotent: unchanged count).
    let explicit = cli_ok(
        &fx.data_dir,
        &args(&[
            "assets",
            "hash",
            &fx.dup_a.to_string(),
            &fx.dup_b.to_string(),
        ]),
    );
    assert_eq!(explicit["job"]["state"], "succeeded");
    assert_eq!(explicit["job"]["result"]["unchanged"], 2);

    let db = Database::open_read_only(&fx.db_path).unwrap();
    let stored = db.get_file_by_id(fx.dup_a).unwrap().unwrap();
    let stored_hash = stored.content_hash.expect("hash stored");
    assert_eq!(stored_hash.len(), 64);
    assert_eq!(
        db.get_file_by_id(fx.dup_b)
            .unwrap()
            .unwrap()
            .content_hash
            .as_deref(),
        Some(stored_hash.as_str())
    );
    assert!(db
        .get_file_by_id(fx.unique)
        .unwrap()
        .unwrap()
        .content_hash
        .is_some_and(|hash| hash != stored_hash));

    let after = cli_ok(&fx.data_dir, &args(&["find-duplicates"]));
    assert_eq!(after["total_groups"], 1);
    assert_eq!(after["unhashed_count"], 0);
    assert_eq!(after["nsfw_excluded"], 1);
    let group = &after["groups"][0];
    assert_eq!(group["file_count"], 2);
    let ids: Vec<i64> = group["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["id"].as_i64().unwrap())
        .collect();
    assert!(ids.contains(&fx.dup_a) && ids.contains(&fx.dup_b));
    assert!(!ids.contains(&fx.nsfw_dup));

    let with_nsfw = cli_ok(&fx.data_dir, &args(&["find-duplicates", "--include-nsfw"]));
    assert_eq!(with_nsfw["groups"][0]["file_count"], 3);
    assert_eq!(with_nsfw["nsfw_excluded"], 0);

    // --read-only refuses hashing.
    let (code, value) = run_cli(&fx.data_dir, &args(&["--read-only", "assets", "hash"]));
    assert_eq!(code, 5);
    assert_eq!(value["error"]["code"], "read_only");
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

fn run_mcp(data_dir: &Path, lines: &[String]) -> (i32, Vec<Value>, String) {
    use std::io::Write;
    use std::process::Stdio;
    let mut command = Command::new(env!("CARGO_BIN_EXE_omera-cli"));
    command
        .arg("--data-dir")
        .arg(data_dir)
        .arg("mcp")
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
    let responses: Vec<Value> = stdout
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            serde_json::from_str::<Value>(line)
                .unwrap_or_else(|error| panic!("non-JSON MCP stdout ({error}): {line:?}"))
        })
        .collect();
    (output.status.code().unwrap_or(-1), responses, stderr)
}

fn response_by_id(responses: &[Value], id: u64) -> &Value {
    responses
        .iter()
        .find(|response| response["id"] == id)
        .unwrap_or_else(|| panic!("no response for id {id}: {responses:?}"))
}

fn tool_data(response: &Value) -> Value {
    let result = &response["result"];
    assert_ne!(
        result["isError"],
        json!(true),
        "unexpected tool error: {response}"
    );
    result["structuredContent"].clone()
}

#[test]
fn mcp_find_duplicates_uses_the_hashed_groups() {
    let fx = fixture();
    cli_ok(&fx.data_dir, &args(&["assets", "hash"]));
    let lines = vec![
        tool_line(1, "find_duplicates", json!({})),
        tool_line(2, "find_duplicates", json!({ "include_nsfw": true })),
    ];
    let (code, responses, stderr) = run_mcp(&fx.data_dir, &lines);
    assert_eq!(code, 0, "stderr: {stderr}");
    let default = tool_data(response_by_id(&responses, 1));
    assert_eq!(default["total_groups"], 1);
    assert_eq!(default["groups"][0]["file_count"], 2);
    assert_eq!(default["nsfw_excluded"], 1);
    let with_nsfw = tool_data(response_by_id(&responses, 2));
    assert_eq!(with_nsfw["groups"][0]["file_count"], 3);
}
