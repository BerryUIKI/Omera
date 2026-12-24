//! End-to-end tests for M3 metadata writes (CLI + MCP `organize`) / #507.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use omera_domain::{Container, ExtractedMetadata, ImageFile};
use omera_storage::Database;
use serde_json::{json, Value};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    data_dir: PathBuf,
    db_path: PathBuf,
    id_one: i64,
    id_two: i64,
    id_nsfw: i64,
    album_id: i64,
}

fn image_file(folder_id: i64, path: &str, modified_at: i64, nsfw: bool) -> ImageFile {
    ImageFile {
        id: None,
        folder_id: Some(folder_id),
        path: path.to_string(),
        size_bytes: 120 + modified_at as u64,
        modified_at,
        container: Container::Png,
        metadata: Some(ExtractedMetadata {
            prompt: Some("metadata write fixture".to_string()),
            model_name: Some("sdxl".to_string()),
            ..Default::default()
        }),
        rating: None,
        aesthetic_score: None,
        motion_score: None,
        is_favorite: false,
        is_nsfw: nsfw,
        stack_id: None,
        stack_order: 0,
        notes: None,
        source_url: None,
        content_hash: Some(format!("hash-{modified_at}")),
        source_title: None,
        captured_at: None,
        capture_channel: None,
        missing_at: None,
    }
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("appdata");
    fs::create_dir_all(&data_dir).unwrap();
    let db_path = data_dir.join("omera.db");
    let db = Database::connect(&db_path).unwrap();
    let folder = db.add_folder("/lib/organize").unwrap();
    let id_one = db
        .upsert_file(&image_file(folder.id, "/lib/organize/one.png", 10, false))
        .unwrap();
    let id_two = db
        .upsert_file(&image_file(folder.id, "/lib/organize/two.png", 20, false))
        .unwrap();
    let id_nsfw = db
        .upsert_file(&image_file(folder.id, "/lib/organize/secret.png", 30, true))
        .unwrap();
    let tag = db.create_tag("portrait", Some("#fff")).unwrap();
    db.tag_file(id_one, tag.id).unwrap();
    let album = db.create_album("Refs", None).unwrap();
    db.add_file_to_album(album.id, id_one).unwrap();
    Fixture {
        _dir: dir,
        data_dir,
        db_path,
        id_one,
        id_two,
        id_nsfw,
        album_id: album.id,
    }
}

fn run_raw(data_dir: &Path, extra: &[&str], args: &[&str]) -> (i32, Value) {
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

fn run_ok(fx: &Fixture, args: &[&str]) -> Value {
    let (code, value) = run_raw(&fx.data_dir, &[], args);
    assert_eq!(code, 0, "unexpected failure: {value}");
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema_version"], 1);
    value["data"].clone()
}

fn run_error(fx: &Fixture, extra: &[&str], args: &[&str]) -> (i32, String) {
    let (code, value) = run_raw(&fx.data_dir, extra, args);
    assert_eq!(value["ok"], false, "expected error envelope: {value}");
    (
        code,
        value["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    )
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
            serde_json::from_str::<Value>(line)
                .unwrap_or_else(|error| panic!("non-JSON MCP stdout line ({error}): {line:?}"))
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
        "unexpected protocol error: {response}"
    );
    let result = &response["result"];
    assert_ne!(
        result["isError"],
        json!(true),
        "unexpected tool error: {response}"
    );
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

fn tool_error_code(response: &Value) -> String {
    assert!(
        response.get("error").is_none(),
        "expected tool error, got protocol error: {response}"
    );
    let text = response["result"]["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(text).unwrap();
    parsed["error"]["code"].as_str().unwrap().to_string()
}

#[test]
fn cli_tag_create_tag_untag_is_per_item_and_idempotent() {
    let fx = fixture();

    let created = run_ok(&fx, &["tags", "create", "hero", "--color", "#abc"]);
    let hero_id = created["tag"]["id"].as_i64().unwrap();
    assert_eq!(created["tag"]["name"], "hero");
    assert_eq!(created["tag"]["color"], "#abc");

    let (code, error) = run_error(&fx, &[], &["tags", "create", "Hero"]);
    assert_eq!(code, 4);
    assert_eq!(error, "already_exists");

    // One present file, one already tagged file, one missing id.
    let tagged = run_ok(
        &fx,
        &[
            "files",
            "tag",
            "hero",
            &fx.id_one.to_string(),
            &fx.id_two.to_string(),
            "999999",
        ],
    );
    assert_eq!(tagged["matched"], 3);
    assert_eq!(tagged["succeeded"], 2);
    assert_eq!(tagged["failed"], 1);
    assert_eq!(tagged["changed"], 2);
    assert_eq!(tagged["items"][2]["ok"], false);
    assert_eq!(tagged["items"][2]["error"]["code"], "file_not_found");

    // Re-tagging is an idempotent success with no new rows.
    let again = run_ok(
        &fx,
        &["files", "tag", &hero_id.to_string(), &fx.id_one.to_string()],
    );
    assert_eq!(again["succeeded"], 1);
    assert_eq!(again["changed"], 0);

    // Tagging by numeric id works too.
    let untagged = run_ok(
        &fx,
        &[
            "files",
            "untag",
            &hero_id.to_string(),
            &fx.id_two.to_string(),
        ],
    );
    assert_eq!(untagged["changed"], 1);

    // Deleting a tag removes memberships but never files.
    let deleted = run_ok(&fx, &["tags", "delete", "hero"]);
    assert_eq!(deleted["tag_id"], hero_id);
    assert_eq!(deleted["files_deleted"], 0);
    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert!(db.get_file_by_id(fx.id_one).unwrap().is_some());
    assert!(db.get_tag(hero_id).unwrap().is_none());
    let (code, error) = run_error(&fx, &[], &["files", "tag", "hero", &fx.id_one.to_string()]);
    assert_eq!(code, 3);
    assert_eq!(error, "tag_not_found");
}

#[test]
fn cli_albums_lifecycle_never_deletes_files() {
    let fx = fixture();
    let created = run_ok(
        &fx,
        &["albums", "create", "Shots", "--description", "selected"],
    );
    let album_id = created["album"]["id"].as_i64().unwrap();
    assert_eq!(created["album"]["name"], "Shots");
    assert_eq!(created["album"]["description"], "selected");

    let (code, error) = run_error(&fx, &[], &["albums", "create", "shots"]);
    assert_eq!(code, 4);
    assert_eq!(error, "already_exists");

    let added = run_ok(
        &fx,
        &[
            "albums",
            "add",
            &album_id.to_string(),
            &fx.id_one.to_string(),
            &fx.id_two.to_string(),
            "999999",
        ],
    );
    assert_eq!(added["succeeded"], 2);
    assert_eq!(added["failed"], 1);
    assert_eq!(added["items"][2]["error"]["code"], "file_not_found");

    let removed = run_ok(
        &fx,
        &[
            "albums",
            "remove",
            &album_id.to_string(),
            &fx.id_one.to_string(),
        ],
    );
    assert_eq!(removed["changed"], 1);

    let renamed = run_ok(
        &fx,
        &["albums", "rename", &album_id.to_string(), "Best", "shots"],
    );
    assert_eq!(renamed["album"]["name"], "Best shots");

    let deleted = run_ok(&fx, &["albums", "delete", &album_id.to_string()]);
    assert_eq!(deleted["files_deleted"], 0);
    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert!(db.get_album(album_id).unwrap().is_none());
    assert!(db.get_file_by_id(fx.id_one).unwrap().is_some());
    assert!(db.get_file_by_id(fx.id_two).unwrap().is_some());

    let (code, error) = run_error(&fx, &[], &["albums", "delete", &album_id.to_string()]);
    assert_eq!(code, 3);
    assert_eq!(error, "album_not_found");
}

#[test]
fn cli_rate_favorite_and_nsfw_writes_and_read_only_refusal() {
    let fx = fixture();
    let rated = run_ok(
        &fx,
        &[
            "rate",
            &fx.id_one.to_string(),
            &fx.id_two.to_string(),
            "999999",
            "8",
        ],
    );
    assert_eq!(rated["rating"], 8);
    assert_eq!(rated["succeeded"], 2);
    assert_eq!(rated["failed"], 1);

    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert_eq!(
        db.get_file_by_id(fx.id_one).unwrap().unwrap().rating,
        Some(8)
    );
    assert_eq!(
        db.get_file_by_id(fx.id_two).unwrap().unwrap().rating,
        Some(8)
    );

    // `rate 0` clears to NULL; `rating:0` is not a query value.
    let cleared = run_ok(&fx, &["rate", &fx.id_one.to_string(), "0"]);
    assert_eq!(cleared["rating"], Value::Null);
    assert_eq!(db.get_file_by_id(fx.id_one).unwrap().unwrap().rating, None);

    let (code, error) = run_error(&fx, &[], &["rate", &fx.id_one.to_string(), "11"]);
    assert_eq!(code, 1);
    assert_eq!(error, "invalid_rating");

    let favorite = run_ok(&fx, &["favorite", &fx.id_one.to_string(), "on"]);
    assert_eq!(favorite["favorite"], true);
    let unfavorite = run_ok(&fx, &["favorite", &fx.id_one.to_string(), "off"]);
    assert_eq!(unfavorite["favorite"], false);

    let nsfw = run_ok(&fx, &["nsfw", &fx.id_two.to_string(), "on"]);
    assert_eq!(nsfw["nsfw"], true);
    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert!(!db.get_file_by_id(fx.id_one).unwrap().unwrap().is_favorite);
    assert!(db.get_file_by_id(fx.id_two).unwrap().unwrap().is_nsfw);

    // `--read-only` refuses writes without touching the library.
    let (code, error) = run_error(
        &fx,
        &["--read-only"],
        &["rate", &fx.id_two.to_string(), "3"],
    );
    assert_eq!(code, 5);
    assert_eq!(error, "read_only");
    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert_eq!(
        db.get_file_by_id(fx.id_two).unwrap().unwrap().rating,
        Some(8)
    );
}

#[test]
fn mcp_organize_tools_require_permission_and_write_through_the_cli_path() {
    let fx = fixture();

    // Default server: organize tools are neither listed nor callable.
    let lines = vec![
        request_line(1, "tools/list", json!({})),
        tool_line(
            2,
            "set_rating",
            json!({ "file_ids": [fx.id_one], "rating": 5 }),
        ),
    ];
    let responses = run_mcp(&fx.data_dir, &[], &lines);
    let tools = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    assert!(!tools.iter().any(|name| name == "set_rating"));
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "permission_denied"
    );

    // With --allow organize the tools are listed with correct annotations and work.
    let lines = vec![
        request_line(1, "tools/list", json!({})),
        tool_line(
            2,
            "tag_files",
            json!({ "tag": "portrait", "file_ids": [fx.id_two, 999999] }),
        ),
        tool_line(
            3,
            "set_rating",
            json!({ "file_ids": [fx.id_one, fx.id_two], "rating": 9 }),
        ),
        tool_line(
            4,
            "set_rating",
            json!({ "file_ids": [fx.id_one], "rating": 0 }),
        ),
        tool_line(5, "create_album", json!({ "name": "Agent pick" })),
        tool_line(
            6,
            "set_favorite",
            json!({ "file_ids": [fx.id_two], "favorite": true }),
        ),
        tool_line(
            7,
            "set_nsfw",
            json!({ "file_ids": [fx.id_nsfw], "nsfw": false }),
        ),
    ];
    let responses = run_mcp(&fx.data_dir, &["--allow", "organize"], &lines);
    let tools = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap()
        .to_vec();
    let rating_tool = tools
        .iter()
        .find(|tool| tool["name"] == "set_rating")
        .expect("set_rating listed with organize");
    assert_eq!(rating_tool["annotations"]["readOnlyHint"], false);
    assert_eq!(rating_tool["annotations"]["destructiveHint"], false);
    let delete_tool = tools
        .iter()
        .find(|tool| tool["name"] == "delete_album")
        .expect("delete_album listed with organize");
    assert_eq!(delete_tool["annotations"]["destructiveHint"], true);
    assert!(
        !tools.iter().any(|tool| tool["name"] == "get_thumbnail"),
        "organize never implies preview"
    );

    let tagged = tool_data(response_by_id(&responses, 2));
    assert_eq!(tagged["succeeded"], 1);
    assert_eq!(tagged["failed"], 1);
    let rated = tool_data(response_by_id(&responses, 3));
    assert_eq!(rated["rating"], 9);
    let cleared = tool_data(response_by_id(&responses, 4));
    assert_eq!(cleared["rating"], Value::Null);

    let db = Database::open_read_only(&fx.db_path).unwrap();
    let portrait = db.get_tag_by_name("portrait").unwrap().unwrap();
    assert!(db
        .get_file_tags(fx.id_two)
        .unwrap()
        .iter()
        .any(|tag| tag.id == portrait.id));
    assert_eq!(db.get_file_by_id(fx.id_one).unwrap().unwrap().rating, None);
    assert_eq!(
        db.get_file_by_id(fx.id_two).unwrap().unwrap().rating,
        Some(9)
    );
    assert!(db.get_file_by_id(fx.id_two).unwrap().unwrap().is_favorite);
    assert!(!db.get_file_by_id(fx.id_nsfw).unwrap().unwrap().is_nsfw);
    assert!(db
        .list_albums()
        .unwrap()
        .iter()
        .any(|album| album.name == "Agent pick"));
}

#[test]
fn mcp_organize_rejects_invalid_rating_and_over_limit_batches() {
    let fx = fixture();
    let too_many: Vec<i64> = (1..=10_001).collect();
    let lines = vec![
        tool_line(
            1,
            "set_rating",
            json!({ "file_ids": [fx.id_one], "rating": 11 }),
        ),
        tool_line(
            2,
            "set_rating",
            json!({ "file_ids": too_many, "rating": 5 }),
        ),
        tool_line(3, "set_rating", json!({ "file_ids": [], "rating": 5 })),
        tool_line(
            4,
            "rename_album",
            json!({ "album_id": fx.album_id, "name": "Renamed" }),
        ),
        tool_line(
            5,
            "add_files_to_album",
            json!({ "album_id": fx.album_id, "file_ids": [fx.id_two] }),
        ),
        tool_line(
            6,
            "remove_files_from_album",
            json!({ "album_id": fx.album_id, "file_ids": [fx.id_one] }),
        ),
        tool_line(7, "delete_album", json!({ "album_id": fx.album_id })),
    ];
    let responses = run_mcp(&fx.data_dir, &["--allow", "organize"], &lines);

    assert_eq!(
        tool_error_code(response_by_id(&responses, 1)),
        "invalid_rating"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "payload_too_large"
    );
    // Empty id lists are a protocol validation error.
    assert_eq!(
        response_by_id(&responses, 3)["error"]["code"],
        json!(-32602)
    );

    assert_eq!(
        tool_data(response_by_id(&responses, 4))["album"]["name"],
        "Renamed"
    );
    assert_eq!(tool_data(response_by_id(&responses, 5))["changed"], 1);
    assert_eq!(tool_data(response_by_id(&responses, 6))["changed"], 1);
    assert_eq!(tool_data(response_by_id(&responses, 7))["deleted"], true);

    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert_eq!(db.get_file_by_id(fx.id_one).unwrap().unwrap().rating, None);
    assert!(db.get_file_by_id(fx.id_one).unwrap().is_some());
    assert!(db.get_album(fx.album_id).unwrap().is_none());
}
