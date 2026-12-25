//! End-to-end tests for M7 external generation record import (#517).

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
    bare_id: i64,
    bare_asset_id: String,
    bare_hash: String,
    embedded_id: i64,
    dup_a_id: i64,
    dup_hash: String,
}

fn image_file(
    folder_id: i64,
    path: &str,
    metadata: Option<ExtractedMetadata>,
    content_hash: Option<&str>,
) -> ImageFile {
    ImageFile {
        id: None,
        folder_id: Some(folder_id),
        path: path.to_string(),
        size_bytes: 100,
        modified_at: 10,
        container: Container::Png,
        metadata,
        rating: None,
        aesthetic_score: None,
        motion_score: None,
        is_favorite: false,
        is_nsfw: false,
        stack_id: None,
        stack_order: 0,
        notes: None,
        source_url: None,
        content_hash: content_hash.map(str::to_string),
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
    let folder = db.add_folder("/lib/import").unwrap();
    let bare_id = db
        .upsert_file(&image_file(
            folder.id,
            "/lib/import/bare.png",
            None,
            Some("hash-bare"),
        ))
        .unwrap();
    let embedded_id = db
        .upsert_file(&image_file(
            folder.id,
            "/lib/import/embedded.png",
            Some(ExtractedMetadata {
                prompt: Some("embedded prompt".to_string()),
                model_name: Some("sdxl".to_string()),
                ..Default::default()
            }),
            Some("hash-embedded"),
        ))
        .unwrap();
    let dup_a_id = db
        .upsert_file(&image_file(
            folder.id,
            "/lib/import/dup-a.png",
            None,
            Some("hash-dup"),
        ))
        .unwrap();
    let dup_b_id = db
        .upsert_file(&image_file(
            folder.id,
            "/lib/import/dup-b.png",
            None,
            Some("hash-dup"),
        ))
        .unwrap();
    let identities = db
        .file_asset_identities(&[bare_id, embedded_id, dup_a_id, dup_b_id])
        .unwrap();
    let bare_asset_id = identities[&bare_id].asset_id.clone().unwrap();
    Fixture {
        _dir: dir,
        data_dir,
        db_path,
        root,
        bare_id,
        bare_asset_id,
        bare_hash: "hash-bare".to_string(),
        embedded_id,
        dup_a_id,
        dup_hash: "hash-dup".to_string(),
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

fn write_records(fx: &Fixture, name: &str, records: Value) -> String {
    let path = fx.root.join(name);
    fs::write(&path, serde_json::to_vec(&records).unwrap()).unwrap();
    path.to_string_lossy().to_string()
}

#[test]
fn metadata_import_matches_by_file_asset_hash_reports_outcomes_and_makes_records_searchable() {
    let fx = fixture();
    let bare_asset = fx.bare_asset_id.clone();
    let bare_hash = fx.bare_hash.clone();
    let embedded = fx.embedded_id;
    let dup_hash = fx.dup_hash.clone();
    let records = json!([
        {
            "file_id": fx.bare_id,
            "prompt": "external prompt zebra",
            "negative_prompt": "blurry",
            "model_name": "external-model",
            "sampler": "DPM++ 2M",
            "steps": 28,
            "cfg_scale": 6.5,
            "seed": 1234567890123456789_i64,
            "width": 1024,
            "height": 768,
            "format": "a1111",
            "parameters": "external prompt zebra\nNegative prompt: blurry\nSteps: 28"
        },
        {
            "asset_id": bare_asset,
            "prompt": "updated by asset id"
        },
        {
            "content_sha256": bare_hash,
            "prompt": "updated by hash"
        },
        {
            "content_sha256": dup_hash,
            "prompt": "ambiguous target"
        },
        {
            "file_id": 999999,
            "prompt": "missing target"
        },
        {
            "prompt": "no target key"
        },
        {
            "file_id": embedded,
            "prompt": "replacement prompt"
        },
        {
            "file_id": fx.bare_id
        }
    ]);
    let path = write_records(&fx, "records.json", records);

    // Dry run changes nothing.
    let dry = cli_ok(
        &fx.data_dir,
        &args(&["metadata", "import", &path, "--dry-run"]),
    );
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["records"], 8);
    assert_eq!(dry["imported"], 3);
    assert_eq!(dry["skipped_existing"], 1);
    assert_eq!(dry["ambiguous"], 1);
    assert_eq!(dry["unmatched"], 1);
    // Record 6 has no target key and record 8 has no metadata fields: both invalid.
    assert_eq!(dry["invalid"], 2);
    assert_eq!(dry["changed"], 0);
    {
        let db = Database::open_read_only(&fx.db_path).unwrap();
        let file = db.get_file_by_id(fx.bare_id).unwrap().unwrap();
        assert!(file.metadata.is_none());
    }

    // Actual import: the first record matches by file_id and imports; the
    // later records targeting the same file (asset_id / content hash) now see
    // existing metadata and are skipped without --overwrite.
    let imported = cli_ok(&fx.data_dir, &args(&["metadata", "import", &path]));
    assert_eq!(imported["imported"], 1);
    assert_eq!(imported["skipped_existing"], 3);
    assert_eq!(imported["ambiguous"], 1);
    assert_eq!(imported["unmatched"], 1);
    assert_eq!(imported["invalid"], 2);
    assert_eq!(imported["changed"], 1);
    let items = imported["items"].as_array().unwrap();
    assert_eq!(items[0]["status"], "imported");
    assert_eq!(items[0]["file_id"], fx.bare_id);
    assert!(items[0]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .any(|field| field == "prompt"));
    assert_eq!(items[1]["status"], "skipped_existing");
    assert_eq!(items[2]["status"], "skipped_existing");
    assert_eq!(items[3]["status"], "ambiguous");
    assert_eq!(items[4]["status"], "unmatched");
    assert_eq!(items[5]["status"], "invalid");
    assert_eq!(items[5]["reason"], "no_target_key");
    assert_eq!(items[6]["status"], "skipped_existing");
    assert_eq!(items[7]["status"], "invalid");
    assert_eq!(items[7]["reason"], "no_metadata_fields");

    let db = Database::open_read_only(&fx.db_path).unwrap();
    let file = db.get_file_by_id(fx.bare_id).unwrap().unwrap();
    let metadata = file.metadata.expect("imported metadata stored");
    assert_eq!(metadata.prompt.as_deref(), Some("external prompt zebra"));
    assert_eq!(metadata.model_name.as_deref(), Some("external-model"));
    assert_eq!(metadata.sampler.as_deref(), Some("DPM++ 2M"));
    assert_eq!(metadata.steps, Some(28));
    assert_eq!(metadata.cfg_scale, Some(6.5));
    assert_eq!(metadata.seed.as_deref(), Some("1234567890123456789"));
    assert_eq!(metadata.width, Some(1024));
    assert_eq!(metadata.height, Some(768));
    assert_eq!(metadata.negative_prompt.as_deref(), Some("blurry"));
    // The existing embedded metadata was not overwritten.
    let embedded_file = db.get_file_by_id(fx.embedded_id).unwrap().unwrap();
    assert_eq!(
        embedded_file.metadata.unwrap().prompt.as_deref(),
        Some("embedded prompt")
    );
    // Ambiguous hash targets were not touched.
    let dup_a = db.get_file_by_id(fx.dup_a_id).unwrap().unwrap();
    assert!(dup_a.metadata.is_none());

    // Imported records are searchable like embedded metadata.
    let search = cli_ok(&fx.data_dir, &args(&["search", "external-model"]));
    assert_eq!(search["total"], 1);
    assert_eq!(search["items"][0]["id"], fx.bare_id);
    let search_sampler = cli_ok(&fx.data_dir, &args(&["search", "sampler:\"DPM++ 2M\""]));
    assert_eq!(search_sampler["total"], 1);
    let search_prompt = cli_ok(&fx.data_dir, &args(&["search", "external prompt zebra"]));
    assert_eq!(search_prompt["total"], 1);

    // With --overwrite, matching by asset_id and content hash updates the
    // existing record in order and merges fields.
    let update_records = json!([
        { "asset_id": bare_asset, "prompt": "updated by asset id" },
        { "content_sha256": bare_hash, "prompt": "updated by hash", "steps": 32 }
    ]);
    let update_path = write_records(&fx, "update.json", update_records);
    let updated = cli_ok(
        &fx.data_dir,
        &args(&["metadata", "import", &update_path, "--overwrite"]),
    );
    assert_eq!(updated["imported"], 2);
    assert_eq!(updated["items"][0]["overwrote_existing"], true);
    let db = Database::open_read_only(&fx.db_path).unwrap();
    let metadata = db
        .get_file_by_id(fx.bare_id)
        .unwrap()
        .unwrap()
        .metadata
        .unwrap();
    assert_eq!(metadata.prompt.as_deref(), Some("updated by hash"));
    assert_eq!(metadata.steps, Some(32));
    assert_eq!(metadata.model_name.as_deref(), Some("external-model"));

    // --overwrite replaces an existing embedded prompt.
    let overwrite_records = json!([
        { "file_id": embedded, "prompt": "replacement prompt", "steps": 40 }
    ]);
    let overwrite_path = write_records(&fx, "overwrite.json", overwrite_records);
    let skipped = cli_ok(
        &fx.data_dir,
        &args(&["metadata", "import", &overwrite_path]),
    );
    assert_eq!(skipped["skipped_existing"], 1);
    assert_eq!(skipped["imported"], 0);
    let overwritten = cli_ok(
        &fx.data_dir,
        &args(&["metadata", "import", &overwrite_path, "--overwrite"]),
    );
    assert_eq!(overwritten["imported"], 1);
    assert_eq!(overwritten["items"][0]["overwrote_existing"], true);
    let db = Database::open_read_only(&fx.db_path).unwrap();
    let embedded_file = db.get_file_by_id(fx.embedded_id).unwrap().unwrap();
    let metadata = embedded_file.metadata.unwrap();
    assert_eq!(metadata.prompt.as_deref(), Some("replacement prompt"));
    assert_eq!(metadata.steps, Some(40));
    // Existing fields not present in the record remain.
    assert_eq!(metadata.model_name.as_deref(), Some("sdxl"));

    // Records may also be wrapped in `{ "records": [...] }` or nested under
    // `metadata`; a single object works too.
    let wrapped = json!({
        "records": [
            { "file_id": embedded, "metadata": { "prompt": "nested prompt", "model_name": "nested-model" } }
        ]
    });
    let wrapped_path = write_records(&fx, "wrapped.json", wrapped);
    let nested = cli_ok(
        &fx.data_dir,
        &args(&["metadata", "import", &wrapped_path, "--overwrite"]),
    );
    assert_eq!(nested["imported"], 1);
    let db = Database::open_read_only(&fx.db_path).unwrap();
    let metadata = db
        .get_file_by_id(fx.embedded_id)
        .unwrap()
        .unwrap()
        .metadata
        .unwrap();
    assert_eq!(metadata.prompt.as_deref(), Some("nested prompt"));
    assert_eq!(metadata.model_name.as_deref(), Some("nested-model"));

    // Invalid input and read-only handling.
    let bad_path = fx.root.join("bad.json");
    fs::write(&bad_path, b"not json").unwrap();
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["metadata", "import", &bad_path.to_string_lossy()]),
    );
    assert_eq!((code, error.as_str()), (1, "invalid_metadata_import"));
    let (code, value) = run_cli_raw(
        &fx.data_dir,
        &["--read-only"],
        &args(&["metadata", "import", &path]),
    );
    assert_eq!(code, 5);
    assert_eq!(value["error"]["code"], "read_only");
    // --read-only with --dry-run is allowed (reads only).
    let (code, value) = run_cli_raw(
        &fx.data_dir,
        &["--read-only"],
        &args(&["metadata", "import", &path, "--dry-run"]),
    );
    assert_eq!(code, 0, "{value}");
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
fn mcp_import_metadata_requires_organize_and_imports_searchable_records() {
    let fx = fixture();
    let records = json!([
        {
            "file_id": fx.bare_id,
            "prompt": "mcp imported prompt",
            "model_name": "mcp-model",
            "steps": 12
        },
        { "file_id": 999999, "prompt": "missing" }
    ]);

    // Read-only session: tool not listed and call refused.
    let lines = vec![
        request_line(1, "tools/list", json!({})),
        tool_line(2, "import_metadata", json!({ "records": records })),
    ];
    let (code, responses, stderr) = run_mcp(&fx.data_dir, &[], &lines);
    assert_eq!(code, 0, "stderr: {stderr}");
    let names: Vec<String> = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect();
    assert!(!names.contains(&"import_metadata".to_string()));
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "permission_denied"
    );

    // With organize: listed, non-destructive write, and imports.
    let lines = vec![
        request_line(1, "tools/list", json!({})),
        tool_line(
            2,
            "import_metadata",
            json!({ "records": records, "dry_run": true }),
        ),
        tool_line(3, "import_metadata", json!({ "records": records })),
        tool_line(4, "search_files", json!({ "query": "mcp-model" })),
        tool_line(5, "import_metadata", json!({ "records": "bad" })),
        tool_line(6, "import_metadata", json!({})),
    ];
    let (code, responses, stderr) = run_mcp(&fx.data_dir, &["--allow", "organize"], &lines);
    assert_eq!(code, 0, "stderr: {stderr}");
    let tools = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap();
    let import_tool = tools
        .iter()
        .find(|tool| tool["name"] == "import_metadata")
        .unwrap();
    assert_eq!(import_tool["annotations"]["readOnlyHint"], false);
    assert_eq!(import_tool["annotations"]["destructiveHint"], false);

    let dry = tool_data(response_by_id(&responses, 2));
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["imported"], 1);
    assert_eq!(dry["unmatched"], 1);
    let imported = tool_data(response_by_id(&responses, 3));
    assert_eq!(imported["imported"], 1);
    assert_eq!(imported["unmatched"], 1);
    assert_eq!(imported["items"][0]["status"], "imported");
    let search = tool_data(response_by_id(&responses, 4));
    assert_eq!(search["total"], 1);
    assert_eq!(search["items"][0]["id"], fx.bare_id);
    assert_eq!(search["items"][0]["metadata"]["model_name"], "mcp-model");
    assert_eq!(search["items"][0]["metadata"]["steps"], 12);
    assert_eq!(
        response_by_id(&responses, 5)["error"]["code"],
        json!(-32602)
    );
    assert_eq!(
        response_by_id(&responses, 6)["error"]["code"],
        json!(-32602)
    );
}
