//! End-to-end tests for M7+ version management (#514): history list, add,
//! mark final, compare, manifests and MCP tools.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use omera_domain::{Container, ExtractedMetadata, ImageFile};
use omera_storage::Database;
use serde_json::{json, Value};
use tempfile::TempDir;

const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89, 0, 0, 0, 10, b'I', b'D', b'A', b'T',
    0x78, 0x9C, b'c', 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0, 0, 0, 0,
    b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
];

struct Fixture {
    _dir: TempDir,
    data_dir: PathBuf,
    db_path: PathBuf,
    root: PathBuf,
    v1_id: i64,
    v2_id: i64,
    v3_id: i64,
    nsfw_id: i64,
    lone_id: i64,
}

fn image_file(folder_id: i64, path: &Path, prompt: &str, steps: u32, nsfw: bool) -> ImageFile {
    ImageFile {
        id: None,
        folder_id: Some(folder_id),
        path: path.to_string_lossy().to_string(),
        size_bytes: TINY_PNG.len() as u64,
        modified_at: 100,
        container: Container::Png,
        metadata: Some(ExtractedMetadata {
            prompt: Some(prompt.to_string()),
            negative_prompt: Some("blurry".to_string()),
            model_name: Some("sdxl".to_string()),
            steps: Some(steps),
            cfg_scale: Some(7.0),
            seed: Some("42".to_string()),
            sampler: Some("Euler a".to_string()),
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
        content_hash: Some(format!("hash-{prompt}-{steps}")),
        source_title: None,
        captured_at: None,
        capture_channel: None,
        missing_at: None,
    }
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let data_dir = root.join("appdata");
    fs::create_dir_all(&data_dir).unwrap();
    let db_path = data_dir.join("omera.db");
    let db = Database::connect(&db_path).unwrap();
    let folder_path = root.join("vault");
    fs::create_dir_all(&folder_path).unwrap();
    let folder = db
        .add_folder_with_mode(
            folder_path.to_string_lossy().as_ref(),
            "managed",
            None,
            None,
            None,
            false,
        )
        .unwrap();
    let write = |name: &str| {
        let path = folder_path.join(name);
        fs::write(&path, TINY_PNG).unwrap();
        path
    };
    let v1_id = db
        .upsert_file(&image_file(folder.id, &write("v1.png"), "a cat", 30, false))
        .unwrap();
    let v2_id = db
        .upsert_file(&image_file(
            folder.id,
            &write("v2.png"),
            "a cat refined",
            25,
            false,
        ))
        .unwrap();
    let v3_id = db
        .upsert_file(&image_file(
            folder.id,
            &write("v3.png"),
            "a cat final",
            20,
            false,
        ))
        .unwrap();
    let nsfw_id = db
        .upsert_file(&image_file(
            folder.id,
            &write("nsfw.png"),
            "nsfw cat",
            30,
            true,
        ))
        .unwrap();
    let lone_id = db
        .upsert_file(&image_file(
            folder.id,
            &write("lone.png"),
            "lone",
            30,
            false,
        ))
        .unwrap();
    Fixture {
        _dir: dir,
        data_dir,
        db_path,
        root,
        v1_id,
        v2_id,
        v3_id,
        nsfw_id,
        lone_id,
    }
}

fn run_cli_raw(data_dir: &Path, extra: &[&str], args: &[String]) -> (i32, Value) {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = Command::new(env!("CARGO_BIN_EXE_omera-cli"))
        .arg("--json")
        .arg("--data-dir")
        .arg(data_dir)
        .args(extra)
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
    let (code, value) = run_cli_raw(data_dir, &[], args);
    assert_eq!(code, 0, "unexpected failure for {args:?}: {value}");
    assert_eq!(value["ok"], true);
    value["data"].clone()
}

fn cli_error(data_dir: &Path, args: &[String]) -> (i32, String) {
    let (code, value) = run_cli_raw(data_dir, &[], args);
    assert_eq!(value["ok"], false, "expected error for {args:?}: {value}");
    (
        code,
        value["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    )
}

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

fn id_str(id: i64) -> String {
    id.to_string()
}

#[test]
fn versions_add_list_mark_final_compare_and_survive_moves() {
    let fx = fixture();
    let v1 = id_str(fx.v1_id);
    let v2 = id_str(fx.v2_id);
    let v3 = id_str(fx.v3_id);

    // Before grouping, the list reports no group.
    let empty = cli_ok(&fx.data_dir, &args(&["versions", "list", &v1]));
    assert_eq!(empty["in_group"], false);
    assert!(empty["group_id"].is_null());
    assert!(empty["versions"].as_array().unwrap().is_empty());

    // Add v2 and v3 to v1's group with labels.
    let added_v2 = cli_ok(
        &fx.data_dir,
        &args(&["versions", "add", &v1, &v2, "--label", "v2 sketch"]),
    );
    assert_eq!(
        added_v2["version"]["group_id"],
        added_v2["anchor"]["asset_id"]
    );
    assert_eq!(added_v2["version"]["label"], "v2 sketch");
    assert_eq!(added_v2["version"]["is_final"], false);
    cli_ok(
        &fx.data_dir,
        &args(&["versions", "add", &v1, &v3, "--label", "v3 final"]),
    );
    // Re-adding relabels.
    let relabeled = cli_ok(
        &fx.data_dir,
        &args(&["versions", "add", &v1, &v2, "--label", "v2 refined"]),
    );
    assert_eq!(relabeled["version"]["label"], "v2 refined");

    let listed = cli_ok(&fx.data_dir, &args(&["versions", "list", &v1]));
    assert_eq!(listed["in_group"], true);
    assert_eq!(listed["total"], 3);
    assert_eq!(listed["is_final"], false);
    let members = listed["versions"].as_array().unwrap();
    assert_eq!(members.len(), 3);
    assert!(members
        .iter()
        .any(|member| member["file_id"] == fx.v1_id && member["is_current"] == true));
    assert!(members
        .iter()
        .any(|member| member["file_id"] == fx.v2_id && member["label"] == "v2 refined"));
    // Any group member can list the group.
    let listed_from_v3 = cli_ok(&fx.data_dir, &args(&["versions", "list", &v3]));
    assert_eq!(listed_from_v3["group_id"], listed["group_id"]);
    assert_eq!(listed_from_v3["total"], 3);

    // Self, missing, and cross-group errors.
    let (code, error) = cli_error(&fx.data_dir, &args(&["versions", "add", &v1, &v1]));
    assert_eq!((code, error.as_str()), (1, "self_version"));
    let (code, error) = cli_error(&fx.data_dir, &args(&["versions", "add", &v1, "999999"]));
    assert_eq!((code, error.as_str()), (3, "file_not_found"));
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["versions", "add", &id_str(fx.lone_id), &v2]),
    );
    assert_eq!((code, error.as_str()), (4, "version_exists"));

    // Mark final: the previous final is cleared automatically.
    let final_v2 = cli_ok(&fx.data_dir, &args(&["versions", "final", &v2]));
    assert_eq!(final_v2["final"]["is_final"], true);
    let final_v3 = cli_ok(&fx.data_dir, &args(&["versions", "final", &v3]));
    assert_eq!(final_v3["final"]["is_final"], true);
    let listed = cli_ok(&fx.data_dir, &args(&["versions", "list", &v1]));
    assert_eq!(listed["is_final"], false);
    assert_eq!(listed["final_asset_id"], final_v3["final"]["asset_id"]);
    let finals: Vec<_> = listed["versions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|member| member["is_final"] == true)
        .collect();
    assert_eq!(finals.len(), 1);
    assert_eq!(finals[0]["file_id"], fx.v3_id);

    // File DTOs expose the version marker (show).
    let shown = cli_ok(&fx.data_dir, &args(&["show", &v3]));
    assert_eq!(shown["files"][0]["version"]["is_final"], true);
    assert_eq!(shown["files"][0]["version"]["label"], "v3 final");
    let shown_plain = cli_ok(&fx.data_dir, &args(&["show", &id_str(fx.lone_id)]));
    assert!(
        shown_plain["files"][0].get("version").is_none(),
        "unexpected version field: {shown_plain}"
    );

    // Compare a version with the group's final version.
    let compared = cli_ok(&fx.data_dir, &args(&["versions", "compare", &v1]));
    assert_eq!(compared["all_equal"], false);
    let compared_ids: Vec<i64> = compared["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["id"].as_i64().unwrap())
        .collect();
    assert_eq!(compared_ids, vec![fx.v1_id, fx.v3_id]);
    let differences = compared["differences"].as_object().unwrap();
    assert!(differences.contains_key("metadata.prompt"));
    assert!(differences.contains_key("metadata.steps"));
    // Explicit ids compare like `compare`.
    let compared_explicit = cli_ok(&fx.data_dir, &args(&["versions", "compare", &v2, &v3]));
    assert_eq!(compared_explicit["all_equal"], false);
    // A lone asset has nothing to compare with.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["versions", "compare", &id_str(fx.lone_id)]),
    );
    assert_eq!((code, error.as_str()), (3, "version_not_found"));

    // Marking a lone asset final creates a single-member group.
    let lone_final = cli_ok(
        &fx.data_dir,
        &args(&["versions", "final", &id_str(fx.lone_id)]),
    );
    assert_eq!(lone_final["final"]["is_final"], true);
    let lone_list = cli_ok(
        &fx.data_dir,
        &args(&["versions", "list", &id_str(fx.lone_id)]),
    );
    assert_eq!(lone_list["total"], 1);
    assert_eq!(lone_list["is_final"], true);

    // Unmark and remove; files stay on disk.
    let unmarked = cli_ok(&fx.data_dir, &args(&["versions", "unmark", &v3]));
    assert_eq!(unmarked["cleared"], true);
    let unmarked_again = cli_ok(&fx.data_dir, &args(&["versions", "unmark", &v3]));
    assert_eq!(unmarked_again["cleared"], false);
    let removed = cli_ok(&fx.data_dir, &args(&["versions", "remove", &v2]));
    assert_eq!(removed["removed"], true);
    assert_eq!(removed["files_deleted"], 0);
    let (code, error) = cli_error(&fx.data_dir, &args(&["versions", "remove", &v2]));
    assert_eq!((code, error.as_str()), (3, "version_not_found"));
    assert!(fx.root.join("vault").join("v2.png").is_file());

    // A move and rescan keep the version group and marker (asset_id keyed).
    let db = Database::connect(&fx.db_path).unwrap();
    let dest_dir = fx.root.join("dest");
    fs::create_dir_all(&dest_dir).unwrap();
    let dest = db
        .add_folder_with_mode(
            dest_dir.to_string_lossy().as_ref(),
            "managed",
            None,
            None,
            None,
            false,
        )
        .unwrap();
    drop(db);
    let dry = cli_ok(
        &fx.data_dir,
        &args(&["move", &v1, "--to", &id_str(dest.id)]),
    );
    let plan_id = dry["plan_id"].as_str().unwrap().to_string();
    cli_ok(
        &fx.data_dir,
        &args(&["move", &v1, "--to", &id_str(dest.id), "--plan", &plan_id]),
    );
    let scanned = cli_ok(&fx.data_dir, &args(&["scan"]));
    assert_eq!(scanned["job"]["state"], "succeeded");
    let after = cli_ok(&fx.data_dir, &args(&["versions", "list", &v1]));
    assert_eq!(after["total"], 2);
    assert!(after["versions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|member| member["file_id"] == fx.v3_id));

    // Read-only refuses mutations.
    let (code, value) = run_cli_raw(
        &fx.data_dir,
        &["--read-only"],
        &args(&["versions", "final", &v1]),
    );
    assert_eq!(code, 5);
    assert_eq!(value["error"]["code"], "read_only");
}

#[test]
fn versions_hide_nsfw_members_by_default_and_manifests_record_final_version() {
    let fx = fixture();
    let v1 = id_str(fx.v1_id);
    let nsfw = id_str(fx.nsfw_id);
    cli_ok(&fx.data_dir, &args(&["versions", "add", &v1, &nsfw]));
    cli_ok(&fx.data_dir, &args(&["versions", "final", &nsfw]));

    let hidden = cli_ok(&fx.data_dir, &args(&["versions", "list", &v1]));
    assert_eq!(hidden["total"], 1);
    assert_eq!(hidden["nsfw_excluded"], 1);
    assert!(hidden["final_asset_id"].is_null());
    let shown = cli_ok(
        &fx.data_dir,
        &args(&["versions", "list", &v1, "--include-nsfw"]),
    );
    assert_eq!(shown["total"], 2);
    assert_eq!(shown["nsfw_excluded"], 0);
    assert!(shown["final_asset_id"].is_string());

    // Export manifest records versions and final_asset_ids.
    let manifest_path = fx.root.join("manifest.json");
    let manifest = cli_ok(
        &fx.data_dir,
        &args(&[
            "export-manifest",
            &v1,
            &nsfw,
            "--out",
            manifest_path.to_string_lossy().as_ref(),
        ]),
    );
    assert_eq!(manifest["final_asset_ids"].as_array().unwrap().len(), 1);
    let document: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    let final_asset = manifest["final_asset_ids"][0].as_str().unwrap();
    assert_eq!(document["versions"][final_asset]["is_final"], true);
    let final_asset_entry = document["assets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|asset| asset["asset_id"] == final_asset)
        .unwrap();
    assert_eq!(final_asset_entry["version"]["is_final"], true);

    // Portable manifest carries versions and import restores them.
    let portable_path = fx.root.join("portable.json");
    let exported = cli_ok(
        &fx.data_dir,
        &args(&[
            "libraries",
            "export-manifest",
            "--out",
            portable_path.to_string_lossy().as_ref(),
        ]),
    );
    assert_eq!(exported["version_count"], 2);
    let portable: Value = serde_json::from_slice(&fs::read(&portable_path).unwrap()).unwrap();
    assert_eq!(portable["versions"].as_array().unwrap().len(), 2);
    let reimported = cli_ok(
        &fx.data_dir,
        &args(&[
            "libraries",
            "import-manifest",
            portable_path.to_string_lossy().as_ref(),
        ]),
    );
    assert_eq!(reimported["versions_imported"], 2);
    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert_eq!(db.list_final_versions().unwrap().len(), 1);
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

fn run_mcp(data_dir: &Path, extra_args: &[&str], lines: &[String]) -> (i32, Vec<Value>, String) {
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

fn tool_error_code(response: &Value) -> String {
    let result = &response["result"];
    assert_eq!(result["isError"], true, "expected tool error: {response}");
    let text = result["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(text).unwrap();
    parsed["error"]["code"].as_str().unwrap().to_string()
}

#[test]
fn mcp_version_tools_enforce_permissions_and_share_compare_semantics() {
    let fx = fixture();
    let v1 = fx.v1_id;
    let v2 = fx.v2_id;
    let v3 = fx.v3_id;

    // Read-only session: list/compare are available, mutations are not.
    let lines = vec![
        request_line(1, "tools/list", json!({})),
        tool_line(2, "mark_final_version", json!({ "file_id": v1 })),
        tool_line(3, "list_versions", json!({ "file_id": v1 })),
    ];
    let (code, responses, stderr) = run_mcp(&fx.data_dir, &[], &lines);
    assert_eq!(code, 0, "stderr: {stderr}");
    let names: Vec<String> = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.contains(&"list_versions".to_string()));
    assert!(names.contains(&"compare_versions".to_string()));
    assert!(!names.contains(&"mark_final_version".to_string()));
    assert!(!names.contains(&"add_version".to_string()));
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "permission_denied"
    );
    assert_eq!(tool_data(response_by_id(&responses, 3))["in_group"], false);

    // With organize: add versions, mark final, compare, remove.
    let lines = vec![
        tool_line(
            1,
            "add_version",
            json!({ "anchor_file_id": v1, "file_id": v2, "label": "v2" }),
        ),
        tool_line(
            2,
            "add_version",
            json!({ "anchor_file_id": v1, "file_id": v3, "label": "v3" }),
        ),
        tool_line(3, "mark_final_version", json!({ "file_id": v3 })),
        tool_line(4, "list_versions", json!({ "file_id": v1 })),
        tool_line(5, "compare_versions", json!({ "file_id": v1 })),
        tool_line(
            6,
            "compare_versions",
            json!({ "file_ids": [v2, v3], "include_raw": true }),
        ),
        tool_line(7, "unmark_final_version", json!({ "file_id": v3 })),
        tool_line(8, "remove_version", json!({ "file_id": v2 })),
        tool_line(9, "list_versions", json!({ "file_id": v1 })),
        tool_line(
            10,
            "compare_versions",
            json!({ "file_id": v1, "file_ids": [v2, v3] }),
        ),
    ];
    let (code, responses, stderr) = run_mcp(&fx.data_dir, &["--allow", "organize"], &lines);
    assert_eq!(code, 0, "stderr: {stderr}");
    let added = tool_data(response_by_id(&responses, 1));
    assert_eq!(added["version"]["label"], "v2");
    assert_eq!(
        tool_data(response_by_id(&responses, 2))["version"]["label"],
        "v3"
    );
    let marked = tool_data(response_by_id(&responses, 3));
    assert_eq!(marked["final"]["is_final"], true);
    let listed = tool_data(response_by_id(&responses, 4));
    assert_eq!(listed["total"], 3);
    assert_eq!(listed["final_asset_id"], marked["final"]["asset_id"]);
    let compared = tool_data(response_by_id(&responses, 5));
    assert_eq!(compared["all_equal"], false);
    let compared_ids: Vec<i64> = compared["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["id"].as_i64().unwrap())
        .collect();
    assert_eq!(compared_ids, vec![v1, v3]);
    let compared_raw = tool_data(response_by_id(&responses, 6));
    assert_eq!(compared_raw["all_equal"], false);
    assert_eq!(tool_data(response_by_id(&responses, 7))["cleared"], true);
    let removed = tool_data(response_by_id(&responses, 8));
    assert_eq!(removed["removed"], true);
    assert_eq!(removed["files_deleted"], 0);
    let listed_after = tool_data(response_by_id(&responses, 9));
    assert_eq!(listed_after["total"], 2);
    assert_eq!(
        response_by_id(&responses, 10)["error"]["code"],
        json!(-32602)
    );

    // Annotations: mutation tools are writable; remove_version is destructive.
    let lines = vec![request_line(1, "tools/list", json!({}))];
    let (code, responses, stderr) = run_mcp(&fx.data_dir, &["--allow", "organize"], &lines);
    assert_eq!(code, 0, "stderr: {stderr}");
    let tools = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap();
    let add_tool = tools
        .iter()
        .find(|tool| tool["name"] == "add_version")
        .unwrap();
    assert_eq!(add_tool["annotations"]["readOnlyHint"], false);
    assert_eq!(add_tool["annotations"]["destructiveHint"], false);
    let remove_tool = tools
        .iter()
        .find(|tool| tool["name"] == "remove_version")
        .unwrap();
    assert_eq!(remove_tool["annotations"]["destructiveHint"], true);
    let list_tool = tools
        .iter()
        .find(|tool| tool["name"] == "list_versions")
        .unwrap();
    assert_eq!(list_tool["annotations"]["readOnlyHint"], true);
}
