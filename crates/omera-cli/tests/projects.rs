//! End-to-end tests for M8+ multi-file project assets (#515).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
    project_dir: PathBuf,
}

fn write(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let data_dir = root.join("appdata");
    fs::create_dir_all(&data_dir).unwrap();
    let db_path = data_dir.join("omera.db");
    Database::connect(&db_path).unwrap();
    let vault = root.join("vault");
    let project_dir = vault.join("characters").join("hero");
    write(&project_dir.join("hero.model3.json"), b"{}");
    write(&project_dir.join("hero.moc3"), b"moc3-bytes");
    write(
        &project_dir.join("textures").join("texture_00.png"),
        TINY_PNG,
    );
    write(
        &project_dir.join("motions").join("idle.motion3.json"),
        b"{}",
    );
    write(&project_dir.join("physics3.json"), b"{}");
    write(
        &project_dir.join("expressions").join("smile.exp3.json"),
        b"{}",
    );
    let generic = vault.join("game");
    write(&generic.join("game.omera-project.json"), b"{}");
    write(&generic.join("cover.png"), TINY_PNG);
    Fixture {
        _dir: dir,
        data_dir,
        db_path,
        root,
        project_dir,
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

#[test]
fn scan_indexes_projects_as_one_asset_with_members_and_show_exposes_membership() {
    let fx = fixture();
    let vault = fx.root.join("vault");
    cli_ok(
        &fx.data_dir,
        &args(&[
            "folders",
            "add",
            vault.to_string_lossy().as_ref(),
            "--mode",
            "managed",
        ]),
    );
    let scanned = cli_ok(&fx.data_dir, &args(&["scan"]));
    assert_eq!(scanned["job"]["state"], "succeeded");
    assert_eq!(scanned["job"]["result"]["folders"][0]["projects"], 2);
    // Only media files (textures and covers) are indexed as file rows.
    assert_eq!(scanned["job"]["result"]["folders"][0]["found"], 2);

    let listed = cli_ok(&fx.data_dir, &args(&["projects"]));
    assert_eq!(listed["total"], 2);
    let projects = listed["projects"].as_array().unwrap();
    let hero = projects
        .iter()
        .find(|project| project["kind"] == "live2d")
        .unwrap();
    assert_eq!(hero["name"], "hero");
    assert_eq!(hero["relative_dir"], "characters/hero");
    assert_eq!(hero["member_count"], 6);
    assert_eq!(hero["linked_media_count"], 1);
    assert!(hero["project_id"].as_str().unwrap().len() == 36);
    assert!(hero["asset_id"].as_str().unwrap().len() == 36);
    let generic = projects
        .iter()
        .find(|project| project["kind"] == "generic")
        .unwrap();
    assert_eq!(generic["name"], "game");
    assert_eq!(generic["member_count"], 2);
    assert_eq!(generic["linked_media_count"], 1);

    let project_id = hero["project_id"].as_str().unwrap().to_string();
    let shown = cli_ok(&fx.data_dir, &args(&["projects", "show", &project_id]));
    assert_eq!(shown["project_id"], project_id);
    assert_eq!(shown["member_count"], 6);
    let members = shown["members"].as_array().unwrap();
    let roles: std::collections::HashMap<&str, &str> = members
        .iter()
        .map(|member| {
            (
                member["relative_path"].as_str().unwrap(),
                member["role"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(roles["hero.model3.json"], "manifest");
    assert_eq!(roles["hero.moc3"], "model");
    assert_eq!(roles["textures/texture_00.png"], "texture");
    assert_eq!(roles["motions/idle.motion3.json"], "motion");
    assert_eq!(roles["physics3.json"], "physics");
    assert_eq!(roles["expressions/smile.exp3.json"], "expression");
    let texture = members
        .iter()
        .find(|member| member["relative_path"] == "textures/texture_00.png")
        .unwrap();
    assert_eq!(texture["linked"], true);
    assert!(texture["file_id"].as_i64().is_some());
    assert_eq!(texture["media_file"]["container"], "png");
    assert_eq!(texture["exists_on_disk"], true);
    let moc = members
        .iter()
        .find(|member| member["relative_path"] == "hero.moc3")
        .unwrap();
    assert_eq!(moc["linked"], false);
    assert!(moc["file_id"].is_null());

    // Show by asset id and by manifest path.
    let by_asset = cli_ok(
        &fx.data_dir,
        &args(&["projects", "show", hero["asset_id"].as_str().unwrap()]),
    );
    assert_eq!(by_asset["project_id"], project_id);
    let manifest_path = fx
        .project_dir
        .join("hero.model3.json")
        .to_string_lossy()
        .to_string();
    let by_manifest = cli_ok(&fx.data_dir, &args(&["projects", "show", &manifest_path]));
    assert_eq!(by_manifest["project_id"], project_id);
    let (code, error) = cli_error(&fx.data_dir, &args(&["projects", "show", "missing"]));
    assert_eq!((code, error.as_str()), (3, "project_not_found"));

    // File DTOs expose project membership for media members.
    let search = cli_ok(&fx.data_dir, &args(&["search"]));
    let texture_item = search["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["path"].as_str().unwrap().ends_with("texture_00.png"))
        .unwrap();
    assert_eq!(texture_item["project"]["project_id"], project_id);
    assert_eq!(texture_item["project"]["kind"], "live2d");
    assert_eq!(texture_item["project"]["member_count"], 6);
    let cover_item = search["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["path"].as_str().unwrap().ends_with("cover.png"))
        .unwrap();
    assert_eq!(cover_item["project"]["kind"], "generic");

    // Export manifest JSON includes project members for selected assets.
    let manifest_path = fx.root.join("manifest.json");
    let texture_id = texture_item["id"].as_i64().unwrap().to_string();
    let manifest = cli_ok(
        &fx.data_dir,
        &args(&[
            "export-manifest",
            &texture_id,
            "--out",
            manifest_path.to_string_lossy().as_ref(),
        ]),
    );
    assert_eq!(manifest["projects"].as_array().unwrap().len(), 1);
    assert_eq!(manifest["projects"][0]["member_count"], 6);
    assert!(manifest["projects"][0]["members"]
        .as_array()
        .unwrap()
        .iter()
        .any(|member| member["relative_path"] == "hero.moc3"));

    // Portable manifest exports projects with member asset links.
    let portable_path = fx.root.join("portable.json");
    let portable = cli_ok(
        &fx.data_dir,
        &args(&[
            "libraries",
            "export-manifest",
            "--out",
            portable_path.to_string_lossy().as_ref(),
        ]),
    );
    assert_eq!(portable["project_count"], 2);
    let document: Value = serde_json::from_slice(&fs::read(&portable_path).unwrap()).unwrap();
    let portable_projects = document["projects"].as_array().unwrap();
    let portable_hero = portable_projects
        .iter()
        .find(|project| project["project_id"] == project_id)
        .unwrap();
    let texture_member = portable_hero["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|member| member["relative_path"] == "textures/texture_00.png")
        .unwrap();
    assert_eq!(texture_member["asset_id"], texture_item["asset_id"]);
}

#[test]
fn project_identity_and_members_survive_rescans_and_member_moves() {
    let fx = fixture();
    let vault = fx.root.join("vault");
    cli_ok(
        &fx.data_dir,
        &args(&[
            "folders",
            "add",
            vault.to_string_lossy().as_ref(),
            "--mode",
            "managed",
        ]),
    );
    cli_ok(&fx.data_dir, &args(&["scan"]));
    let first = cli_ok(&fx.data_dir, &args(&["projects"]));
    let hero_first = first["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|project| project["kind"] == "live2d")
        .unwrap()
        .clone();
    let project_id = hero_first["project_id"].as_str().unwrap().to_string();
    let asset_id = hero_first["asset_id"].as_str().unwrap().to_string();

    // A rescan keeps the same project/asset ids.
    cli_ok(&fx.data_dir, &args(&["scan"]));
    let second = cli_ok(&fx.data_dir, &args(&["projects"]));
    let hero_second = second["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|project| project["kind"] == "live2d")
        .unwrap();
    assert_eq!(hero_second["project_id"], project_id);
    assert_eq!(hero_second["asset_id"], asset_id);

    // Add a new member file inside the project and rescan: it appears.
    write(&fx.project_dir.join("new_part.txt"), b"part");
    cli_ok(&fx.data_dir, &args(&["scan"]));
    let third = cli_ok(&fx.data_dir, &args(&["projects", "show", &project_id]));
    assert_eq!(third["member_count"], 7);
    assert!(third["members"]
        .as_array()
        .unwrap()
        .iter()
        .any(|member| member["relative_path"] == "new_part.txt"));

    // Removing a non-media member from disk removes it on rescan.
    fs::remove_file(fx.project_dir.join("new_part.txt")).unwrap();
    cli_ok(&fx.data_dir, &args(&["scan"]));
    let fourth = cli_ok(&fx.data_dir, &args(&["projects", "show", &project_id]));
    assert_eq!(fourth["member_count"], 6);

    // Move the texture media file out of the project directory to another
    // folder. The project member keeps its file_id link and updates its path
    // after rescan, so the project stays intact. Move requires a managed
    // destination, so the move target is a managed folder on the same vault
    // root (outside the project directory).
    let db = Database::connect(&fx.db_path).unwrap();
    let dest_dir = vault.join("moved-textures");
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
    let texture = db
        .list_all_files()
        .unwrap()
        .into_iter()
        .find(|file| file.path.ends_with("texture_00.png"))
        .unwrap();
    let texture_id = texture.id.unwrap();
    drop(db);
    let dry = cli_ok(
        &fx.data_dir,
        &args(&[
            "move",
            &texture_id.to_string(),
            "--to",
            &dest.id.to_string(),
        ]),
    );
    let plan_id = dry["plan_id"].as_str().unwrap().to_string();
    let moved = cli_ok(
        &fx.data_dir,
        &args(&[
            "move",
            &texture_id.to_string(),
            "--to",
            &dest.id.to_string(),
            "--plan",
            &plan_id,
        ]),
    );
    assert_eq!(moved["succeeded"], 1, "move failed: {moved}");
    cli_ok(&fx.data_dir, &args(&["scan"]));
    let after_move = cli_ok(&fx.data_dir, &args(&["projects", "show", &project_id]));
    assert_eq!(after_move["member_count"], 6);
    let texture_member = after_move["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|member| member["relative_path"] == "textures/texture_00.png")
        .unwrap();
    assert_eq!(texture_member["file_id"], texture_id);
    assert_eq!(texture_member["linked"], true);
    assert!(texture_member["path"]
        .as_str()
        .unwrap()
        .starts_with(dest_dir.to_string_lossy().as_ref()));

    // Removing the manifest from disk prunes the project on rescan.
    fs::remove_file(fx.project_dir.join("hero.model3.json")).unwrap();
    cli_ok(&fx.data_dir, &args(&["scan"]));
    let after_remove = cli_ok(&fx.data_dir, &args(&["projects"]));
    assert_eq!(after_remove["total"], 1);
    assert!(after_remove["projects"]
        .as_array()
        .unwrap()
        .iter()
        .all(|project| project["kind"] == "generic"));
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
fn mcp_project_tools_list_show_and_report_missing_projects() {
    let fx = fixture();
    let vault = fx.root.join("vault");
    cli_ok(
        &fx.data_dir,
        &args(&[
            "folders",
            "add",
            vault.to_string_lossy().as_ref(),
            "--mode",
            "managed",
        ]),
    );
    cli_ok(&fx.data_dir, &args(&["scan"]));
    let listed = cli_ok(&fx.data_dir, &args(&["projects"]));
    let project_id = listed["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|project| project["kind"] == "live2d")
        .unwrap()["project_id"]
        .as_str()
        .unwrap()
        .to_string();

    let lines = vec![
        tool_line(1, "list_projects", json!({})),
        tool_line(2, "get_project", json!({ "project_id": project_id })),
        tool_line(3, "get_project", json!({ "project_id": "missing" })),
        tool_line(4, "list_projects", json!({ "unexpected": true })),
    ];
    let (code, responses, stderr) = run_mcp(&fx.data_dir, &[], &lines);
    assert_eq!(code, 0, "stderr: {stderr}");
    let list = tool_data(response_by_id(&responses, 1));
    assert_eq!(list["total"], 2);
    let project = tool_data(response_by_id(&responses, 2));
    assert_eq!(project["project_id"], project_id);
    assert_eq!(project["member_count"], 6);
    assert_eq!(
        tool_error_code(response_by_id(&responses, 3)),
        "project_not_found"
    );
    assert_eq!(
        response_by_id(&responses, 4)["error"]["code"],
        json!(-32602)
    );
}
