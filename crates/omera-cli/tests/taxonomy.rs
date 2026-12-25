//! End-to-end tests for M8+ IP character taxonomy (#516): structured
//! attributes, search filters, manifests and MCP tools.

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
    root: PathBuf,
    miku_id: i64,
    kuro_id: i64,
    plain_id: i64,
    nsfw_id: i64,
}

fn image_file(folder_id: i64, path: &str, prompt: &str, nsfw: bool) -> ImageFile {
    ImageFile {
        id: None,
        folder_id: Some(folder_id),
        path: path.to_string(),
        size_bytes: 100,
        modified_at: 10,
        container: Container::Png,
        metadata: Some(ExtractedMetadata {
            prompt: Some(prompt.to_string()),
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
    let folder = db.add_folder("/lib/taxonomy").unwrap();
    let miku_id = db
        .upsert_file(&image_file(
            folder.id,
            "/lib/taxonomy/miku.png",
            "miku",
            false,
        ))
        .unwrap();
    let kuro_id = db
        .upsert_file(&image_file(
            folder.id,
            "/lib/taxonomy/kuro.png",
            "kuro",
            false,
        ))
        .unwrap();
    let plain_id = db
        .upsert_file(&image_file(
            folder.id,
            "/lib/taxonomy/plain.png",
            "plain",
            false,
        ))
        .unwrap();
    let nsfw_id = db
        .upsert_file(&image_file(
            folder.id,
            "/lib/taxonomy/secret.png",
            "secret",
            true,
        ))
        .unwrap();
    Fixture {
        _dir: dir,
        data_dir,
        db_path,
        root,
        miku_id,
        kuro_id,
        plain_id,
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
fn taxonomy_set_list_values_clear_and_search_filters() {
    let fx = fixture();
    let miku = id_str(fx.miku_id);
    let kuro = id_str(fx.kuro_id);
    let plain = id_str(fx.plain_id);
    let nsfw = id_str(fx.nsfw_id);

    // Before classification, the list is empty.
    let empty = cli_ok(&fx.data_dir, &args(&["taxonomy", "list", &miku]));
    assert!(empty["character"].is_null());
    assert_eq!(empty["file_id"], fx.miku_id);

    // Set dimensions on multiple files.
    let set = cli_ok(
        &fx.data_dir,
        &args(&[
            "taxonomy",
            "set",
            &miku,
            &kuro,
            "--character",
            "Miku",
            "--costume",
            "school uniform",
            "--style",
            "anime",
        ]),
    );
    assert_eq!(set["succeeded"], 2);
    assert_eq!(set["failed"], 0);
    assert_eq!(set["changed"], 2);
    assert_eq!(set["items"][0]["taxonomy"]["character"], "Miku");
    let set_single = cli_ok(
        &fx.data_dir,
        &args(&[
            "taxonomy",
            "set",
            &miku,
            "--expression",
            "smile",
            "--action",
            "running",
        ]),
    );
    assert_eq!(set_single["changed"], 1);
    cli_ok(
        &fx.data_dir,
        &args(&["taxonomy", "set", &nsfw, "--character", "Miku"]),
    );

    // Re-setting the same values reports no change.
    let unchanged = cli_ok(
        &fx.data_dir,
        &args(&["taxonomy", "set", &miku, "--character", "Miku"]),
    );
    assert_eq!(unchanged["changed"], 0);

    // Missing file is a per-item failure.
    let with_missing = cli_ok(
        &fx.data_dir,
        &args(&["taxonomy", "set", "999999", &kuro, "--character", "Kuro"]),
    );
    assert_eq!(with_missing["failed"], 1);
    assert_eq!(with_missing["succeeded"], 1);
    assert_eq!(with_missing["items"][0]["error"]["code"], "file_not_found");

    let listed = cli_ok(&fx.data_dir, &args(&["taxonomy", "list", &miku]));
    assert_eq!(listed["character"], "Miku");
    assert_eq!(listed["costume"], "school uniform");
    assert_eq!(listed["expression"], "smile");
    assert_eq!(listed["action"], "running");
    assert_eq!(listed["style"], "anime");
    assert_eq!(listed["asset_id"].as_str().unwrap().len(), 36);

    // Distinct values with counts, case-insensitively merged.
    let values = cli_ok(&fx.data_dir, &args(&["taxonomy", "values"]));
    let values_list = values["values"].as_array().unwrap();
    let character_values: Vec<&Value> = values_list
        .iter()
        .filter(|value| value["dimension"] == "character")
        .collect();
    assert_eq!(character_values.len(), 2);
    let miku_value = character_values
        .iter()
        .find(|value| {
            value["value"]
                .as_str()
                .unwrap()
                .eq_ignore_ascii_case("miku")
        })
        .unwrap();
    assert_eq!(miku_value["count"], 2);
    let style_values = cli_ok(
        &fx.data_dir,
        &args(&["taxonomy", "values", "--dimension", "style"]),
    );
    assert_eq!(style_values["values"].as_array().unwrap().len(), 1);
    assert_eq!(style_values["values"][0]["value"], "anime");
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["taxonomy", "values", "--dimension", "mood"]),
    );
    assert_eq!((code, error.as_str()), (2, "usage_error"));

    // Search filters match case-insensitively and combine with other tokens.
    let by_character = cli_ok(&fx.data_dir, &args(&["search", "character:miku"]));
    assert_eq!(by_character["total"], 1, "NSFW excluded by default");
    assert_eq!(by_character["items"][0]["id"], fx.miku_id);
    assert_eq!(by_character["items"][0]["taxonomy"]["character"], "Miku");
    let with_nsfw = cli_ok(
        &fx.data_dir,
        &args(&["search", "character:Miku", "--include-nsfw"]),
    );
    // Kuro was reclassified to "Kuro" above, so only Miku and the NSFW row match.
    assert_eq!(with_nsfw["total"], 2);
    let by_costume = cli_ok(
        &fx.data_dir,
        &args(&["search", "costume:\"school uniform\""]),
    );
    assert_eq!(by_costume["total"], 2);
    let by_expression = cli_ok(&fx.data_dir, &args(&["search", "expression:smile"]));
    assert_eq!(by_expression["total"], 1);
    assert_eq!(by_expression["items"][0]["id"], fx.miku_id);
    let by_action = cli_ok(&fx.data_dir, &args(&["search", "action:running"]));
    assert_eq!(by_action["total"], 1);
    let by_style = cli_ok(
        &fx.data_dir,
        &args(&["search", "style:anime", "--include-nsfw"]),
    );
    assert_eq!(by_style["total"], 2);
    let combined = cli_ok(
        &fx.data_dir,
        &args(&["search", "character:Miku style:anime expression:smile"]),
    );
    assert_eq!(combined["total"], 1);
    let no_match = cli_ok(&fx.data_dir, &args(&["search", "character:Unknown"]));
    assert_eq!(no_match["total"], 0);
    // Files without taxonomy are not matched by taxonomy filters.
    let plain_shown = cli_ok(&fx.data_dir, &args(&["show", &plain]));
    assert!(plain_shown["files"][0].get("taxonomy").is_none());

    // Clear one dimension and then all dimensions.
    let cleared_one = cli_ok(
        &fx.data_dir,
        &args(&["taxonomy", "clear", &miku, "--dimension", "action"]),
    );
    assert_eq!(cleared_one["changed"], 1);
    assert_eq!(cleared_one["dimension"], "action");
    let after_one = cli_ok(&fx.data_dir, &args(&["taxonomy", "list", &miku]));
    assert!(after_one["action"].is_null());
    assert_eq!(after_one["character"], "Miku");
    let cleared_all = cli_ok(&fx.data_dir, &args(&["taxonomy", "clear", &miku]));
    assert_eq!(cleared_all["changed"], 1);
    let after_all = cli_ok(&fx.data_dir, &args(&["taxonomy", "list", &miku]));
    assert!(after_all["character"].is_null());
    assert!(after_all["style"].is_null());
    let no_taxonomy = cli_ok(&fx.data_dir, &args(&["show", &miku]));
    assert!(no_taxonomy["files"][0].get("taxonomy").is_none());

    // Usage and read-only errors.
    let (code, error) = cli_error(&fx.data_dir, &args(&["taxonomy", "set", &miku]));
    assert_eq!((code, error.as_str()), (2, "usage_error"));
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["taxonomy", "set", "--character", "X"]),
    );
    assert_eq!((code, error.as_str()), (2, "usage_error"));
    let (code, value) = run_cli_raw(
        &fx.data_dir,
        &["--read-only"],
        &args(&["taxonomy", "set", &miku, "--character", "Miku"]),
    );
    assert_eq!(code, 5);
    assert_eq!(value["error"]["code"], "read_only");
    let (code, value) = run_cli_raw(
        &fx.data_dir,
        &["--read-only"],
        &args(&["taxonomy", "clear", &miku]),
    );
    assert_eq!(code, 5);
    assert_eq!(value["error"]["code"], "read_only");
}

#[test]
fn taxonomy_survives_moves_rescans_and_is_included_in_manifests() {
    let fx = fixture();
    let miku = id_str(fx.miku_id);
    cli_ok(
        &fx.data_dir,
        &args(&[
            "taxonomy",
            "set",
            &miku,
            "--character",
            "Miku",
            "--costume",
            "kimono",
            "--expression",
            "smile",
            "--action",
            "dancing",
            "--style",
            "watercolor",
        ]),
    );

    // Taxonomy is keyed by asset_id, which survives path/folder updates.
    let db = Database::connect(&fx.db_path).unwrap();
    let dest = db.add_folder("/lib/moved").unwrap();
    db.move_file_record("/lib/taxonomy/miku.png", "/lib/moved/miku.png", dest.id)
        .unwrap();
    drop(db);
    let after = cli_ok(&fx.data_dir, &args(&["taxonomy", "list", &miku]));
    assert_eq!(after["character"], "Miku");
    assert_eq!(after["costume"], "kimono");
    let by_character = cli_ok(&fx.data_dir, &args(&["search", "character:Miku"]));
    assert_eq!(by_character["total"], 1);
    assert_eq!(by_character["items"][0]["id"], fx.miku_id);

    // Export manifest JSON includes taxonomy rows for selected assets.
    let manifest_path = fx.root.join("manifest.json");
    let manifest = cli_ok(
        &fx.data_dir,
        &args(&[
            "export-manifest",
            &miku,
            "--out",
            manifest_path.to_string_lossy().as_ref(),
        ]),
    );
    let rows = manifest["taxonomy"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["character"], "Miku");
    assert_eq!(rows[0]["style"], "watercolor");
    let document: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    assert_eq!(document["taxonomy"][0]["character"], "Miku");

    // Portable manifest carries taxonomy and import restores it idempotently.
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
    assert_eq!(exported["taxonomy_count"], 1);
    let portable: Value = serde_json::from_slice(&fs::read(&portable_path).unwrap()).unwrap();
    assert_eq!(portable["taxonomy"].as_array().unwrap().len(), 1);
    let reimported = cli_ok(
        &fx.data_dir,
        &args(&[
            "libraries",
            "import-manifest",
            portable_path.to_string_lossy().as_ref(),
        ]),
    );
    assert_eq!(reimported["taxonomy_imported"], 1);
    let after_import = cli_ok(&fx.data_dir, &args(&["taxonomy", "list", &miku]));
    assert_eq!(after_import["character"], "Miku");
    assert_eq!(after_import["action"], "dancing");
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
fn mcp_taxonomy_tools_require_organize_for_writes_and_filters_search() {
    let fx = fixture();
    let miku = fx.miku_id;
    let kuro = fx.kuro_id;

    // Read-only session: read tools available, writes not listed/callable.
    let lines = vec![
        request_line(1, "tools/list", json!({})),
        tool_line(
            2,
            "set_taxonomy",
            json!({ "file_ids": [miku], "character": "Miku" }),
        ),
        tool_line(3, "get_taxonomy", json!({ "file_id": miku })),
        tool_line(4, "list_taxonomy_values", json!({})),
    ];
    let (code, responses, stderr) = run_mcp(&fx.data_dir, &[], &lines);
    assert_eq!(code, 0, "stderr: {stderr}");
    let names: Vec<String> = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.contains(&"get_taxonomy".to_string()));
    assert!(names.contains(&"list_taxonomy_values".to_string()));
    assert!(!names.contains(&"set_taxonomy".to_string()));
    assert!(!names.contains(&"clear_taxonomy".to_string()));
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "permission_denied"
    );
    assert!(tool_data(response_by_id(&responses, 3))["character"].is_null());
    assert_eq!(tool_data(response_by_id(&responses, 4))["total"], 0);

    // With organize: set, values, search, clear.
    let lines = vec![
        request_line(1, "tools/list", json!({})),
        tool_line(
            2,
            "set_taxonomy",
            json!({
                "file_ids": [miku, kuro],
                "character": "Miku",
                "costume": "sailor",
                "expression": "happy",
                "action": "waving",
                "style": "cel-shaded"
            }),
        ),
        tool_line(3, "get_taxonomy", json!({ "file_id": miku })),
        tool_line(
            4,
            "list_taxonomy_values",
            json!({ "dimension": "character" }),
        ),
        tool_line(
            5,
            "search_files",
            json!({ "query": "character:Miku style:\"cel-shaded\"" }),
        ),
        tool_line(
            6,
            "set_taxonomy",
            json!({ "file_ids": [miku], "expression": "" }),
        ),
        tool_line(
            7,
            "clear_taxonomy",
            json!({ "file_ids": [kuro], "dimension": "action" }),
        ),
        tool_line(8, "get_taxonomy", json!({ "file_id": kuro })),
        tool_line(9, "clear_taxonomy", json!({ "file_ids": [miku] })),
        tool_line(13, "get_taxonomy", json!({ "file_id": miku })),
        tool_line(10, "set_taxonomy", json!({ "file_ids": [miku] })),
        tool_line(11, "list_taxonomy_values", json!({ "dimension": "mood" })),
        tool_line(
            12,
            "set_taxonomy",
            json!({ "file_ids": [miku], "character": "Miku" }),
        ),
        tool_line(14, "get_taxonomy", json!({ "file_id": miku })),
    ];
    let (code, responses, stderr) = run_mcp(&fx.data_dir, &["--allow", "organize"], &lines);
    assert_eq!(code, 0, "stderr: {stderr}");
    let tools = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap();
    let set_tool = tools
        .iter()
        .find(|tool| tool["name"] == "set_taxonomy")
        .unwrap();
    assert_eq!(set_tool["annotations"]["readOnlyHint"], false);
    assert_eq!(set_tool["annotations"]["destructiveHint"], false);

    let set = tool_data(response_by_id(&responses, 2));
    assert_eq!(set["succeeded"], 2);
    assert_eq!(set["changed"], 2);
    let got = tool_data(response_by_id(&responses, 3));
    assert_eq!(got["character"], "Miku");
    assert_eq!(got["costume"], "sailor");
    assert_eq!(got["style"], "cel-shaded");
    let values = tool_data(response_by_id(&responses, 4));
    assert_eq!(values["total"], 1);
    assert_eq!(values["values"][0]["value"], "Miku");
    assert_eq!(values["values"][0]["count"], 2);
    let search = tool_data(response_by_id(&responses, 5));
    assert_eq!(search["total"], 2);
    // Empty string clears one dimension.
    let cleared_expression = tool_data(response_by_id(&responses, 6));
    assert_eq!(cleared_expression["changed"], 1);
    let after_expression = tool_data(response_by_id(&responses, 14));
    assert!(after_expression["expression"].is_null());
    assert_eq!(after_expression["character"], "Miku");
    let cleared_dimension = tool_data(response_by_id(&responses, 7));
    assert_eq!(cleared_dimension["changed"], 1);
    assert_eq!(cleared_dimension["dimension"], "action");
    let kuro_after = tool_data(response_by_id(&responses, 8));
    assert!(kuro_after["action"].is_null());
    assert_eq!(kuro_after["character"], "Miku");
    let cleared_all = tool_data(response_by_id(&responses, 9));
    assert_eq!(cleared_all["changed"], 1);
    let miku_after = tool_data(response_by_id(&responses, 13));
    assert!(miku_after["character"].is_null());
    // Invalid parameters are protocol errors.
    assert_eq!(
        response_by_id(&responses, 10)["error"]["code"],
        json!(-32602)
    );
    assert_eq!(
        response_by_id(&responses, 11)["error"]["code"],
        json!(-32602)
    );
    let set_again = tool_data(response_by_id(&responses, 12));
    assert_eq!(set_again["changed"], 1);
}
