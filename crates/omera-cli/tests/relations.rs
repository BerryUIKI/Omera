//! End-to-end tests for M7 explicit asset relations (#513): create/read/remove,
//! `related` merging stacks and relations, manifests and compare across
//! related versions, and survival across rescans and moves.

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
    original_id: i64,
    cutout_id: i64,
    pixel_id: i64,
    nsfw_id: i64,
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
        content_hash: Some(format!("hash-{prompt}")),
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
    let original_path = write("original.png");
    let cutout_path = write("cutout.png");
    let pixel_path = write("pixel.png");
    let nsfw_path = write("nsfw.png");
    let stack_path = write("stack-mate.png");
    let original_id = db
        .upsert_file(&image_file(folder.id, &original_path, "a cat", 30, false))
        .unwrap();
    let cutout_id = db
        .upsert_file(&image_file(folder.id, &cutout_path, "a cat", 30, false))
        .unwrap();
    let pixel_id = db
        .upsert_file(&image_file(
            folder.id,
            &pixel_path,
            "a cat pixel",
            20,
            false,
        ))
        .unwrap();
    let nsfw_id = db
        .upsert_file(&image_file(folder.id, &nsfw_path, "nsfw cat", 30, true))
        .unwrap();
    let stack_mate_id = db
        .upsert_file(&image_file(folder.id, &stack_path, "a cat", 30, false))
        .unwrap();
    db.stack_images(&[original_id, stack_mate_id], Some("stack-1"))
        .unwrap();
    Fixture {
        _dir: dir,
        data_dir,
        db_path,
        root,
        original_id,
        cutout_id,
        pixel_id,
        nsfw_id,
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
fn relations_are_created_listed_removed_and_survive_moves_and_rescans() {
    let fx = fixture();
    let original = id_str(fx.original_id);
    let cutout = id_str(fx.cutout_id);
    let pixel = id_str(fx.pixel_id);

    let added = cli_ok(
        &fx.data_dir,
        &args(&[
            "relations",
            "add",
            &original,
            &cutout,
            "--kind",
            "transparent",
            "--note",
            "cutout",
        ]),
    );
    assert_eq!(added["relation"]["kind"], "transparent");
    assert_eq!(added["relation"]["note"], "cutout");
    let relation_id = added["relation"]["id"].as_i64().unwrap();
    assert_eq!(added["from"]["file_id"], fx.original_id);
    assert_eq!(added["to"]["file_id"], fx.cutout_id);

    // Duplicate edge and self-relation are rejected.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "relations",
            "add",
            &original,
            &cutout,
            "--kind",
            "transparent",
        ]),
    );
    assert_eq!((code, error.as_str()), (4, "relation_exists"));
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "relations",
            "add",
            &original,
            &original,
            "--kind",
            "derived",
        ]),
    );
    assert_eq!((code, error.as_str()), (1, "self_relation"));
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["relations", "add", &original, "999999", "--kind", "derived"]),
    );
    assert_eq!((code, error.as_str()), (3, "file_not_found"));
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["relations", "add", &original, &cutout, "--kind", "bogus"]),
    );
    assert_eq!((code, error.as_str()), (2, "usage_error"));
    cli_ok(
        &fx.data_dir,
        &args(&["relations", "add", &original, &pixel, "--kind", "pixel"]),
    );
    // A reverse edge is distinct from the forward edge.
    cli_ok(
        &fx.data_dir,
        &args(&["relations", "add", &cutout, &original, "--kind", "original"]),
    );

    let related = cli_ok(&fx.data_dir, &args(&["related", &original]));
    assert_eq!(related["stack_id"], "stack-1");
    assert_eq!(related["members"].as_array().unwrap().len(), 2);
    let relations = related["relations"].as_array().unwrap();
    assert_eq!(relations.len(), 3);
    assert!(relations.iter().any(|relation| {
        relation["kind"] == "transparent"
            && relation["direction"] == "outgoing"
            && relation["file_id"] == fx.cutout_id
    }));
    assert!(relations.iter().any(|relation| {
        relation["kind"] == "pixel"
            && relation["direction"] == "outgoing"
            && relation["file_id"] == fx.pixel_id
    }));
    assert!(relations.iter().any(|relation| {
        relation["kind"] == "original"
            && relation["direction"] == "incoming"
            && relation["file_id"] == fx.cutout_id
    }));
    assert_eq!(related["relations_total"], 3);

    let cutout_related = cli_ok(&fx.data_dir, &args(&["related", &cutout]));
    assert!(cutout_related["stack_id"].is_null());
    assert!(cutout_related["members"].as_array().unwrap().is_empty());
    let cutout_relations = cutout_related["relations"].as_array().unwrap();
    assert_eq!(cutout_relations.len(), 2);

    let listed = cli_ok(&fx.data_dir, &args(&["relations", "list"]));
    assert_eq!(listed["total"], 3);
    let listed_for_pixel = cli_ok(
        &fx.data_dir,
        &args(&["relations", "list", "--file", &pixel]),
    );
    assert_eq!(listed_for_pixel["total"], 1);
    assert_eq!(listed_for_pixel["relations"][0]["to_file_id"], fx.pixel_id);

    // Relations are keyed by asset_id and survive a move + rescan.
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
        &args(&["move", &cutout, "--to", &id_str(dest.id)]),
    );
    let plan_id = dry["plan_id"].as_str().unwrap().to_string();
    let moved = cli_ok(
        &fx.data_dir,
        &args(&[
            "move",
            &cutout,
            "--to",
            &id_str(dest.id),
            "--plan",
            &plan_id,
        ]),
    );
    assert_eq!(moved["succeeded"], 1);
    let after_move = cli_ok(&fx.data_dir, &args(&["related", &original]));
    assert_eq!(after_move["relations"].as_array().unwrap().len(), 3);
    assert!(after_move["relations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|relation| relation["file_id"] == fx.cutout_id));

    // Rescanning the vault does not drop relations.
    let scanned = cli_ok(&fx.data_dir, &args(&["scan"]));
    assert_eq!(scanned["job"]["state"], "succeeded");
    let after_scan = cli_ok(&fx.data_dir, &args(&["related", &original]));
    assert_eq!(after_scan["relations"].as_array().unwrap().len(), 3);

    // Remove by relation id and by edge; files are never deleted.
    let removed = cli_ok(
        &fx.data_dir,
        &args(&["relations", "remove", &relation_id.to_string()]),
    );
    assert_eq!(removed["removed"], true);
    assert_eq!(removed["files_deleted"], 0);
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["relations", "remove", &relation_id.to_string()]),
    );
    assert_eq!((code, error.as_str()), (3, "relation_not_found"));
    let removed_edge = cli_ok(
        &fx.data_dir,
        &args(&["relations", "remove", &original, &pixel, "--kind", "pixel"]),
    );
    assert_eq!(removed_edge["removed"], true);
    assert_eq!(removed_edge["kind"], "pixel");
    let remaining = cli_ok(&fx.data_dir, &args(&["relations", "list"]));
    assert_eq!(remaining["total"], 1);
    assert!(fx.root.join("vault").join("original.png").is_file());

    // Read-only refuses mutations.
    let (code, value) = run_cli_raw(
        &fx.data_dir,
        &["--read-only"],
        &args(&["relations", "add", &original, &cutout, "--kind", "derived"]),
    );
    assert_eq!(code, 5);
    assert_eq!(value["error"]["code"], "read_only");
}

#[test]
fn related_hides_nsfw_relations_by_default_and_include_nsfw_reveals_them() {
    let fx = fixture();
    let original = id_str(fx.original_id);
    let nsfw = id_str(fx.nsfw_id);
    cli_ok(
        &fx.data_dir,
        &args(&["relations", "add", &original, &nsfw, "--kind", "edit"]),
    );
    let hidden = cli_ok(&fx.data_dir, &args(&["related", &original]));
    assert_eq!(hidden["relations"].as_array().unwrap().len(), 0);
    assert_eq!(hidden["relations_nsfw_excluded"], 1);
    let shown = cli_ok(
        &fx.data_dir,
        &args(&["related", &original, "--include-nsfw"]),
    );
    assert_eq!(shown["relations"].as_array().unwrap().len(), 1);
    assert_eq!(shown["relations_nsfw_excluded"], 0);
    assert_eq!(shown["relations"][0]["file_id"], fx.nsfw_id);
    assert_eq!(shown["relations"][0]["is_nsfw"], true);
}

#[test]
fn relations_appear_in_export_manifests_and_portable_manifests_and_compare_works_across_versions() {
    let fx = fixture();
    let original = id_str(fx.original_id);
    let cutout = id_str(fx.cutout_id);
    let pixel = id_str(fx.pixel_id);
    cli_ok(
        &fx.data_dir,
        &args(&[
            "relations",
            "add",
            &original,
            &cutout,
            "--kind",
            "transparent",
        ]),
    );
    cli_ok(
        &fx.data_dir,
        &args(&["relations", "add", &original, &pixel, "--kind", "pixel"]),
    );

    // Per-file manifest JSON includes relations touching the selected assets.
    let manifest_path = fx.root.join("manifest.json");
    let manifest = cli_ok(
        &fx.data_dir,
        &args(&[
            "export-manifest",
            &original,
            &cutout,
            "--out",
            manifest_path.to_string_lossy().as_ref(),
        ]),
    );
    assert_eq!(manifest["relations"].as_array().unwrap().len(), 2);
    let document: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    assert_eq!(document["relations"].as_array().unwrap().len(), 2);
    let kinds: Vec<&str> = document["relations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|relation| relation["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"transparent"));
    assert!(kinds.contains(&"pixel"));
    assert!(document["relations"]
        .as_array()
        .unwrap()
        .iter()
        .all(
            |relation| relation["from_asset_id"].is_string() && relation["to_asset_id"].is_string()
        ));

    // Portable manifest carries relations and import restores them.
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
    assert_eq!(exported["relation_count"], 2);
    let portable: Value = serde_json::from_slice(&fs::read(&portable_path).unwrap()).unwrap();
    assert_eq!(portable["relations"].as_array().unwrap().len(), 2);
    assert_eq!(portable["assets"].as_array().unwrap().len(), 5);

    // Compare across related versions uses the shared comparison semantics.
    let compared = cli_ok(&fx.data_dir, &args(&["compare", &original, &pixel]));
    assert_eq!(compared["all_equal"], false);
    let differences = compared["differences"].as_object().unwrap();
    assert!(differences.contains_key("metadata.prompt"));
    assert!(differences.contains_key("metadata.steps"));
    assert!(compared["equal_fields"]
        .as_array()
        .unwrap()
        .iter()
        .any(|field| field == "metadata.model_name"));
    let compared_same = cli_ok(&fx.data_dir, &args(&["compare", &original, &cutout]));
    assert_eq!(compared_same["all_equal"], true);
    let (code, error) = cli_error(&fx.data_dir, &args(&["compare", &original]));
    assert_eq!((code, error.as_str()), (2, "usage_error"));
}

#[test]
fn portable_manifest_import_restores_relations_when_both_assets_resolve() {
    let fx = fixture();
    let original = id_str(fx.original_id);
    let cutout = id_str(fx.cutout_id);
    cli_ok(
        &fx.data_dir,
        &args(&["relations", "add", &original, &cutout, "--kind", "final"]),
    );
    let manifest_path = fx.root.join("portable.json");
    cli_ok(
        &fx.data_dir,
        &args(&[
            "libraries",
            "export-manifest",
            "--out",
            manifest_path.to_string_lossy().as_ref(),
        ]),
    );
    // Importing the same manifest back is idempotent: existing relations skip.
    let reimported = cli_ok(
        &fx.data_dir,
        &args(&[
            "libraries",
            "import-manifest",
            manifest_path.to_string_lossy().as_ref(),
        ]),
    );
    assert_eq!(reimported["relations_imported"], 0);
    assert_eq!(reimported["relations_skipped"], 1);

    // A fresh device library restores the relation once both assets exist.
    let device_dir = fx.root.join("device-b");
    fs::create_dir_all(&device_dir).unwrap();
    let device_db = Database::connect(&device_dir.join("omera.db")).unwrap();
    let src = Database::open_read_only(&fx.db_path).unwrap();
    let folder = src.list_folders().unwrap().into_iter().next().unwrap();
    let dest_folder = device_db.add_folder(&folder.path).unwrap();
    let mut files = src.list_all_files().unwrap();
    files.sort_by_key(|file| file.id);
    let identities = src
        .file_asset_identities(&files.iter().filter_map(|file| file.id).collect::<Vec<_>>())
        .unwrap();
    for file in &files {
        let mut copy = file.clone();
        copy.id = None;
        copy.folder_id = Some(dest_folder.id);
        let id = device_db.upsert_file(&copy).unwrap();
        let asset_id = identities[&file.id.unwrap()].asset_id.clone().unwrap();
        device_db.set_file_asset_id(id, &asset_id).unwrap();
    }
    let manifest_library_id = {
        let document: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        document["library_id"].as_str().unwrap().to_string()
    };
    device_db
        .meta_set("library_id", &manifest_library_id)
        .unwrap();
    drop(device_db);

    // The exported manifest contains absolute paths from the source device, so
    // only asset-id matching plus local presence is checked by this import:
    // mark all manifest paths as already registered under the same folder by
    // matching the location key (same folder path on this temp device).
    let imported = cli_ok(
        &device_dir,
        &args(&[
            "libraries",
            "import-manifest",
            manifest_path.to_string_lossy().as_ref(),
        ]),
    );
    assert_eq!(imported["relations_imported"], 1);
    let db = Database::open_read_only(&device_dir.join("omera.db")).unwrap();
    let relations = db.list_all_relations().unwrap();
    assert_eq!(relations.len(), 1);
    assert_eq!(relations[0].kind.as_str(), "final");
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
fn mcp_relation_tools_require_organize_and_related_and_compare_include_relations() {
    let fx = fixture();
    let original = fx.original_id;
    let cutout = fx.cutout_id;
    let pixel = fx.pixel_id;

    // Default read-only session: mutation tools are not listed and cannot be called.
    let lines = vec![
        request_line(1, "tools/list", json!({})),
        tool_line(
            2,
            "add_relation",
            json!({ "from_file_id": original, "to_file_id": cutout, "kind": "transparent" }),
        ),
    ];
    let (code, responses, stderr) = run_mcp(&fx.data_dir, &[], &lines);
    assert_eq!(code, 0, "stderr: {stderr}");
    let names: Vec<String> = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.contains(&"list_relations".to_string()));
    assert!(names.contains(&"get_related_files".to_string()));
    assert!(!names.contains(&"add_relation".to_string()));
    assert!(!names.contains(&"remove_relation".to_string()));
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "permission_denied"
    );

    // With organize: add, list, related, compare, remove.
    let lines = vec![
        request_line(1, "tools/list", json!({})),
        tool_line(
            2,
            "add_relation",
            json!({
                "from_file_id": original,
                "to_file_id": cutout,
                "kind": "transparent",
                "note": "cutout"
            }),
        ),
        tool_line(
            3,
            "add_relation",
            json!({ "from_file_id": original, "to_file_id": pixel, "kind": "pixel" }),
        ),
        tool_line(4, "list_relations", json!({ "file_id": original })),
        tool_line(5, "get_related_files", json!({ "file_id": original })),
        tool_line(6, "compare_files", json!({ "file_ids": [original, pixel] })),
        tool_line(
            7,
            "remove_relation",
            json!({ "from_file_id": original, "to_file_id": pixel, "kind": "pixel" }),
        ),
        tool_line(8, "list_relations", json!({})),
        tool_line(
            9,
            "add_relation",
            json!({ "from_file_id": original, "to_file_id": pixel, "kind": "nope" }),
        ),
    ];
    let (code, responses, stderr) = run_mcp(&fx.data_dir, &["--allow", "organize"], &lines);
    assert_eq!(code, 0, "stderr: {stderr}");
    let tools = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap();
    let add_tool = tools
        .iter()
        .find(|tool| tool["name"] == "add_relation")
        .unwrap();
    assert_eq!(add_tool["annotations"]["readOnlyHint"], false);
    assert_eq!(add_tool["annotations"]["destructiveHint"], false);
    let remove_tool = tools
        .iter()
        .find(|tool| tool["name"] == "remove_relation")
        .unwrap();
    assert_eq!(remove_tool["annotations"]["destructiveHint"], true);

    let added = tool_data(response_by_id(&responses, 2));
    assert_eq!(added["relation"]["kind"], "transparent");
    assert_eq!(added["relation"]["note"], "cutout");
    assert_eq!(
        tool_data(response_by_id(&responses, 3))["relation"]["kind"],
        "pixel"
    );
    let listed = tool_data(response_by_id(&responses, 4));
    assert_eq!(listed["total"], 2);
    let related = tool_data(response_by_id(&responses, 5));
    assert_eq!(related["relations"].as_array().unwrap().len(), 2);
    assert_eq!(related["members"].as_array().unwrap().len(), 2);
    let compared = tool_data(response_by_id(&responses, 6));
    assert_eq!(compared["all_equal"], false);
    assert!(compared["differences"].get("metadata.prompt").is_some());
    let removed = tool_data(response_by_id(&responses, 7));
    assert_eq!(removed["removed"], true);
    assert_eq!(tool_data(response_by_id(&responses, 8))["total"], 1);
    assert_eq!(
        response_by_id(&responses, 9)["error"]["code"],
        json!(-32602)
    );

    // Remove by relation id also works.
    let remaining = tool_data(response_by_id(&responses, 8))["relations"][0]["id"]
        .as_i64()
        .unwrap();
    let lines = vec![tool_line(
        1,
        "remove_relation",
        json!({ "relation_id": remaining }),
    )];
    let (code, responses, stderr) = run_mcp(&fx.data_dir, &["--allow", "organize"], &lines);
    assert_eq!(code, 0, "stderr: {stderr}");
    assert_eq!(tool_data(response_by_id(&responses, 1))["removed"], true);
}
