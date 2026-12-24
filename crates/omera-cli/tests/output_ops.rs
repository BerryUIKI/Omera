//! End-to-end tests for M4 batch transform, export, estimate and manifest (#510).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use omera_domain::{
    Container, ExportFormat, ExportOptions, ExportSidecar, ExtractedMetadata, ImageFile,
    MetadataPrivacyMode,
};
use omera_storage::jobs;
use omera_storage::Database;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89, 0, 0, 0, 10, b'I', b'D', b'A', b'T',
    0x78, 0x9C, b'c', 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0, 0, 0, 0,
    b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
];

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    data_dir: PathBuf,
    db_path: PathBuf,
    folder_id: i64,
    folder_path: PathBuf,
    root_id: String,
    one_id: i64,
    two_id: i64,
    one_path: PathBuf,
}

fn png(path: &Path) {
    fs::write(path, TINY_PNG).unwrap();
}

fn image_file(folder_id: i64, path: &Path, prompt: Option<&str>) -> ImageFile {
    let metadata = fs::metadata(path).unwrap();
    ImageFile {
        id: None,
        folder_id: Some(folder_id),
        path: path.to_string_lossy().to_string(),
        size_bytes: metadata.len(),
        modified_at: 500,
        container: Container::Png,
        metadata: prompt.map(|prompt| ExtractedMetadata {
            prompt: Some(prompt.to_string()),
            model_name: Some("sdxl".to_string()),
            ..Default::default()
        }),
        rating: None,
        aesthetic_score: None,
        motion_score: None,
        is_favorite: false,
        is_nsfw: false,
        stack_id: None,
        stack_order: 0,
        notes: None,
        source_url: None,
        content_hash: None,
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
    let root_id = db.folder_root_ids().unwrap().remove(&folder.id).unwrap();
    let one_path = folder_path.join("one.png");
    let two_path = folder_path.join("two.png");
    png(&one_path);
    png(&two_path);
    let one_id = db
        .upsert_file(&image_file(folder.id, &one_path, Some("a cat")))
        .unwrap();
    let two_id = db
        .upsert_file(&image_file(folder.id, &two_path, Some("a dog")))
        .unwrap();
    Fixture {
        _dir: dir,
        root,
        data_dir,
        db_path,
        folder_id: folder.id,
        folder_path,
        root_id,
        one_id,
        two_id,
        one_path,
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
    let value = serde_json::from_str(&stdout).unwrap_or_else(|error| {
        panic!(
            "non-JSON stdout ({error}): {stdout:?}; stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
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

fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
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
    if let Some(error) = response.get("error") {
        return format!("protocol:{}", error["code"]);
    }
    let parsed: Value =
        serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    parsed["error"]["code"].as_str().unwrap().to_string()
}

#[test]
fn transform_requires_out_and_uses_bound_plans_and_conflict_overwrites() {
    let fx = fixture();
    let out_dir = fx.root.join("transformed");
    let out_str = out_dir.to_string_lossy().to_string();

    // Explicit --out and --format are required; read-only refuses.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["transform", &id_str(fx.one_id), "--format", "png"]),
    );
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["transform", &id_str(fx.one_id), "--out", &out_str]),
    );
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");
    let output = Command::new(env!("CARGO_BIN_EXE_omera-cli"))
        .args([
            "--json",
            "--read-only",
            "--data-dir",
            fx.data_dir.to_string_lossy().as_ref(),
            "transform",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            &out_str,
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(5));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["error"]["code"], "read_only");

    let original = fs::read(&fx.one_path).unwrap();

    // Dry-run persists a plan and writes no output or source change.
    let dry = cli_ok(
        &fx.data_dir,
        &args(&[
            "transform",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            &out_str,
            "--dry-run",
        ]),
    );
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["matched"], 1);
    assert_eq!(dry["conflict_count"], 0);
    assert!(dry["items"][0]["destination"]
        .as_str()
        .unwrap()
        .ends_with("one.png"));
    assert!(dry["plan_id"].as_str().unwrap().starts_with("plan_"));
    assert!(!out_dir.exists());
    assert_eq!(fs::read(&fx.one_path).unwrap(), original);

    let plan_id = dry["plan_id"].as_str().unwrap().to_string();
    let executed = cli_ok(
        &fx.data_dir,
        &args(&[
            "transform",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            &out_str,
            "--plan",
            &plan_id,
        ]),
    );
    assert_eq!(executed["detached"], false);
    assert_eq!(executed["job"]["state"], "succeeded");
    assert_eq!(executed["succeeded"], 1);
    assert_eq!(executed["total"], 1);
    let output_path = executed["items"][0]["output_path"].as_str().unwrap();
    assert!(output_path.ends_with("one.png"));
    assert!(Path::new(output_path).is_file());
    assert_eq!(
        fs::read(&fx.one_path).unwrap(),
        original,
        "source untouched"
    );
    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert_eq!(db.count_files(fx.folder_id).unwrap(), 2);
    drop(db);

    // Existing destination without --overwrite fails destination_exists.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "transform",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            &out_str,
        ]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "destination_exists");

    // --overwrite without a plan returns a conflict plan; nothing is replaced.
    let saved = fs::read(out_dir.join("one.png")).unwrap();
    let conflict_plan = cli_ok(
        &fx.data_dir,
        &args(&[
            "transform",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            &out_str,
            "--overwrite",
        ]),
    );
    assert_eq!(conflict_plan["dry_run"], true);
    assert_eq!(conflict_plan["plan_required"], true);
    assert_eq!(
        conflict_plan["conflicts"],
        json!([out_dir.join("one.png").to_string_lossy()])
    );
    assert_eq!(fs::read(out_dir.join("one.png")).unwrap(), saved);
    let conflict_plan_id = conflict_plan["plan_id"].as_str().unwrap().to_string();

    // Executing the conflict plan without --overwrite is still refused.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "transform",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            &out_str,
            "--plan",
            &conflict_plan_id,
        ]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "destination_exists");

    let overwritten = cli_ok(
        &fx.data_dir,
        &args(&[
            "transform",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            &out_str,
            "--overwrite",
            "--plan",
            &conflict_plan_id,
        ]),
    );
    assert_eq!(overwritten["succeeded"], 1);
    assert!(out_dir.join("one.png").is_file());

    // Changed parameters are a plan mismatch; changed source state is stale.
    let fresh = fx.root.join("fresh");
    let fresh_str = fresh.to_string_lossy().to_string();
    let dry = cli_ok(
        &fx.data_dir,
        &args(&[
            "transform",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            &fresh_str,
            "--dry-run",
        ]),
    );
    let mismatch_plan = dry["plan_id"].as_str().unwrap().to_string();
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "transform",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            &fresh_str,
            "--max-edge",
            "1",
            "--plan",
            &mismatch_plan,
        ]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "plan_mismatch");
    assert!(!fresh.exists());

    // Stale source state.
    let stale_file = fx.folder_path.join("stale.png");
    fs::write(&stale_file, b"v1").unwrap();
    let db = Database::connect(&fx.db_path).unwrap();
    let stale_id = db
        .upsert_file(&image_file(fx.folder_id, &stale_file, None))
        .unwrap();
    drop(db);
    let stale_out = fx.root.join("stale-out");
    let stale_out_str = stale_out.to_string_lossy().to_string();
    let dry = cli_ok(
        &fx.data_dir,
        &args(&[
            "transform",
            &id_str(stale_id),
            "--format",
            "png",
            "--out",
            &stale_out_str,
            "--dry-run",
        ]),
    );
    let stale_plan = dry["plan_id"].as_str().unwrap().to_string();
    fs::write(&stale_file, b"changed bytes").unwrap();
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "transform",
            &id_str(stale_id),
            "--format",
            "png",
            "--out",
            &stale_out_str,
            "--plan",
            &stale_plan,
        ]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "plan_stale");
    assert!(!stale_out.exists());

    // Transforming into the source directory would overwrite the original.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "transform",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            fx.folder_path.to_string_lossy().as_ref(),
            "--overwrite",
        ]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "destination_overwrites_source");

    // AVIF is export-only for transforms.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "transform",
            &id_str(fx.one_id),
            "--format",
            "avif",
            "--out",
            &out_str,
        ]),
    );
    assert_eq!(code, 1, "{error}");
    assert_eq!(error, "avif_export_only");
}

#[test]
fn export_returns_per_item_paths_and_handles_conflicts_sidecars_and_plans() {
    let fx = fixture();
    let out_dir = fx.root.join("exported");
    let out_str = out_dir.to_string_lossy().to_string();

    let dry = cli_ok(
        &fx.data_dir,
        &args(&[
            "export",
            &id_str(fx.one_id),
            &id_str(fx.two_id),
            "--format",
            "png",
            "--out",
            &out_str,
            "--filename-template",
            "{name}",
            "--dry-run",
        ]),
    );
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["matched"], 2);
    assert_eq!(dry["conflict_count"], 0);
    assert!(!out_dir.exists());
    let plan_id = dry["plan_id"].as_str().unwrap().to_string();

    let executed = cli_ok(
        &fx.data_dir,
        &args(&[
            "export",
            &id_str(fx.one_id),
            &id_str(fx.two_id),
            "--format",
            "png",
            "--out",
            &out_str,
            "--filename-template",
            "{name}",
            "--plan",
            &plan_id,
        ]),
    );
    assert_eq!(executed["job"]["state"], "succeeded");
    assert_eq!(executed["total"], 2);
    assert_eq!(executed["succeeded"], 2);
    let outputs: Vec<String> = executed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["output_path"].as_str().unwrap().to_string())
        .collect();
    assert!(outputs.iter().any(|path| path.ends_with("one.png")));
    assert!(outputs.iter().any(|path| path.ends_with("two.png")));
    assert!(out_dir.join("one.png").is_file());
    assert!(out_dir.join("two.png").is_file());
    assert!(fs::metadata(out_dir.join("one.png")).unwrap().len() > 0);

    // Existing destination fails without --overwrite, even with a saved copy.
    let saved = fs::read(out_dir.join("one.png")).unwrap();
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "export",
            &id_str(fx.one_id),
            &id_str(fx.two_id),
            "--format",
            "png",
            "--out",
            &out_str,
            "--filename-template",
            "{name}",
        ]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "destination_exists");

    // Overwrite without a plan returns a conflict plan naming conflicts.
    fs::write(out_dir.join("one.png"), b"user file").unwrap();
    let conflict = cli_ok(
        &fx.data_dir,
        &args(&[
            "export",
            &id_str(fx.one_id),
            &id_str(fx.two_id),
            "--format",
            "png",
            "--out",
            &out_str,
            "--filename-template",
            "{name}",
            "--overwrite",
        ]),
    );
    assert_eq!(conflict["dry_run"], true);
    assert_eq!(conflict["plan_required"], true);
    let conflicts = conflict["conflicts"].as_array().unwrap();
    assert!(conflicts
        .iter()
        .any(|item| item.as_str().unwrap().ends_with("one.png")));
    assert_eq!(fs::read(out_dir.join("one.png")).unwrap(), b"user file");
    let conflict_plan = conflict["plan_id"].as_str().unwrap().to_string();

    let overwritten = cli_ok(
        &fx.data_dir,
        &args(&[
            "export",
            &id_str(fx.one_id),
            &id_str(fx.two_id),
            "--format",
            "png",
            "--out",
            &out_str,
            "--filename-template",
            "{name}",
            "--overwrite",
            "--plan",
            &conflict_plan,
        ]),
    );
    assert_eq!(overwritten["succeeded"], 2);
    assert_ne!(fs::read(out_dir.join("one.png")).unwrap(), b"user file");
    assert_eq!(fs::read(out_dir.join("two.png")).unwrap(), saved);

    // Options are bound into the plan hash.
    let fresh = fx.root.join("export-fresh");
    let fresh_str = fresh.to_string_lossy().to_string();
    let dry = cli_ok(
        &fx.data_dir,
        &args(&[
            "export",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            &fresh_str,
            "--dry-run",
        ]),
    );
    let plan_id = dry["plan_id"].as_str().unwrap().to_string();
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "export",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            &fresh_str,
            "--filename-template",
            "{id}",
            "--plan",
            &plan_id,
        ]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "plan_mismatch");
    assert!(!fresh.exists());

    // Sidecars are exported under keep_all and conflict plans name them too.
    let sidecar_out = fx.root.join("export-sidecar");
    let sidecar_out_str = sidecar_out.to_string_lossy().to_string();
    let exported = cli_ok(
        &fx.data_dir,
        &args(&[
            "export",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            &sidecar_out_str,
            "--privacy",
            "keep_all",
            "--sidecar",
            "text_prompt",
            "--filename-template",
            "{name}",
        ]),
    );
    assert_eq!(exported["succeeded"], 1);
    assert!(sidecar_out.join("one.png").is_file());
    assert!(sidecar_out.join("one.txt").is_file());
    assert_eq!(
        fs::read_to_string(sidecar_out.join("one.txt")).unwrap(),
        "a cat"
    );
    fs::write(sidecar_out.join("one.txt"), b"keep me").unwrap();
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "export",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            &sidecar_out_str,
            "--privacy",
            "keep_all",
            "--sidecar",
            "text_prompt",
            "--filename-template",
            "{name}",
        ]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "destination_exists");
    let conflict = cli_ok(
        &fx.data_dir,
        &args(&[
            "export",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            &sidecar_out_str,
            "--privacy",
            "keep_all",
            "--sidecar",
            "text_prompt",
            "--filename-template",
            "{name}",
            "--overwrite",
        ]),
    );
    let conflicts = conflict["conflicts"].as_array().unwrap();
    assert!(conflicts
        .iter()
        .any(|item| item.as_str().unwrap().ends_with("one.txt")));
    assert_eq!(fs::read(sidecar_out.join("one.txt")).unwrap(), b"keep me");

    // Exporting into the source directory is refused even with --overwrite.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "export",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--out",
            fx.folder_path.to_string_lossy().as_ref(),
            "--overwrite",
        ]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "destination_overwrites_source");
}

#[test]
fn estimate_export_and_manifest_report_identity_fields_and_caps() {
    let fx = fixture();
    let estimates = cli_ok(
        &fx.data_dir,
        &args(&[
            "estimate-export",
            &id_str(fx.one_id),
            "--format",
            "png",
            "--quality",
            "80",
        ]),
    );
    let item = &estimates["estimates"][0];
    assert_eq!(item["file_id"], fx.one_id);
    assert!(item["original_bytes"].as_u64().unwrap() > 0);
    assert!(item["estimated_bytes"].as_u64().unwrap() > 0);
    assert_eq!(item["format"], "png");
    assert!(estimates["total_original_bytes"].as_u64().unwrap() > 0);

    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["estimate-export", "99999", "--format", "png"]),
    );
    assert_eq!(code, 3, "{error}");
    assert_eq!(error, "file_not_found");

    let manifest_path = fx.root.join("manifest.json");
    let manifest = cli_ok(
        &fx.data_dir,
        &args(&[
            "export-manifest",
            &id_str(fx.one_id),
            &id_str(fx.two_id),
            "--out",
            manifest_path.to_string_lossy().as_ref(),
        ]),
    );
    assert_eq!(manifest["format"], "json");
    assert_eq!(manifest["count"], 2);
    let document: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    assert_eq!(document["manifest_version"], 1);
    assert_eq!(document["count"], 2);
    let asset = &document["assets"][0];
    assert_eq!(asset["file_id"], fx.one_id);
    assert_eq!(asset["library_id"], document["library_id"]);
    assert_eq!(asset["root_id"], fx.root_id);
    assert_eq!(asset["relative_path"], "one.png");
    assert_eq!(asset["availability"], "local");
    assert_eq!(asset["storage_backend"], "local");
    assert!(asset.get("asset_id").is_some());
    assert!(asset.get("content_sha256").is_some());
    assert_eq!(asset["path"], fx.one_path.to_string_lossy().as_ref());

    let csv_path = fx.root.join("manifest.csv");
    let csv = cli_ok(
        &fx.data_dir,
        &args(&[
            "export-manifest",
            &id_str(fx.one_id),
            &id_str(fx.two_id),
            "--out",
            csv_path.to_string_lossy().as_ref(),
        ]),
    );
    assert_eq!(csv["format"], "csv");
    let csv_text = fs::read_to_string(&csv_path).unwrap();
    assert!(csv_text.starts_with(
        "file_id,asset_id,library_id,root_id,relative_path,content_sha256,availability,storage_backend,path"
    ));
    assert_eq!(csv_text.lines().count(), 3);
    assert!(csv_text.contains("one.png"));

    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "export-manifest",
            &id_str(fx.one_id),
            "--out",
            manifest_path.to_string_lossy().as_ref(),
        ]),
    );
    assert_eq!(code, 4, "{error}");
    assert_eq!(error, "destination_exists");
    let overwritten = cli_ok(
        &fx.data_dir,
        &args(&[
            "export-manifest",
            &id_str(fx.one_id),
            "--out",
            manifest_path.to_string_lossy().as_ref(),
            "--overwrite",
        ]),
    );
    assert_eq!(overwritten["overwritten"], true);
    assert_eq!(overwritten["count"], 1);

    let mut too_many = args(&["export-manifest"]);
    for _ in 0..101 {
        too_many.push(id_str(fx.one_id));
    }
    too_many.push("--out".into());
    too_many.push(fx.root.join("cap.json").to_string_lossy().to_string());
    let (code, error) = cli_error(&fx.data_dir, &too_many);
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "payload_too_large");
    assert!(!fx.root.join("cap.json").exists());

    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "export-manifest",
            &id_str(fx.one_id),
            "--out",
            manifest_path.to_string_lossy().as_ref(),
            "--format",
            "yaml",
        ]),
    );
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");

    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&[
            "export-manifest",
            "99999",
            "--out",
            manifest_path.to_string_lossy().as_ref(),
            "--overwrite",
        ]),
    );
    assert_eq!(code, 3, "{error}");
    assert_eq!(error, "file_not_found");
}

#[test]
fn export_jobs_resume_by_skipping_verified_outputs_and_regenerating_stale_ones() {
    let fx = fixture();
    let out_dir = fx.root.join("resume-out");
    let out_str = out_dir.to_string_lossy().to_string();

    // Produce the outputs once to know the verified output bytes, then remove
    // the second output to simulate an interruption after the first item.
    let exported = cli_ok(
        &fx.data_dir,
        &args(&[
            "export",
            &id_str(fx.one_id),
            &id_str(fx.two_id),
            "--format",
            "png",
            "--out",
            &out_str,
            "--filename-template",
            "{name}",
        ]),
    );
    assert_eq!(exported["succeeded"], 2);
    let one_out = out_dir.join("one.png");
    let two_out = out_dir.join("two.png");
    let first_bytes = fs::read(&one_out).unwrap();
    let first_sha = sha256_bytes(&first_bytes);
    fs::remove_file(&two_out).unwrap();

    let options = ExportOptions {
        file_ids: vec![fx.one_id, fx.two_id],
        format: ExportFormat::Png,
        quality: 85,
        privacy: MetadataPrivacyMode::StripAllAiMetadata,
        sidecar: ExportSidecar::None,
        filename_template: "{name}".to_string(),
        destination_path: out_str.clone(),
        as_zip: false,
        max_edge: None,
        export_html_showcase: false,
        html_title: None,
    };
    let params = json!({
        "file_ids": [fx.one_id, fx.two_id],
        "out": out_str,
        "options": options,
        "overwrite": false,
    });
    let job_id = {
        let db = Database::connect(&fx.db_path).unwrap();
        let library_id = db.meta_get("library_id").unwrap().unwrap();
        let job = jobs::create_job(
            &db,
            "export",
            &params,
            &["export".into()],
            Some(&library_id),
        )
        .unwrap();
        jobs::claim_job(&db, &job.id).unwrap();
        let checkpoint = json!({
            "completed": {
                fx.one_id.to_string(): {
                    "output_path": one_out.to_string_lossy(),
                    "sha256": first_sha,
                    "sidecars": [],
                    "item": {
                        "file_id": fx.one_id,
                        "status": "succeeded",
                        "source_path": fx.one_path.to_string_lossy(),
                        "output_path": one_out.to_string_lossy(),
                        "error_code": null,
                        "error": null,
                    }
                }
            }
        });
        jobs::update_job_progress(
            &db,
            &job.id,
            &json!({ "stage": "export", "current": 1, "total": 2 }),
            Some(&checkpoint),
        )
        .unwrap();
        jobs::finish_job(&db, &job.id, "failed", Some("simulated interruption"), None).unwrap();
        job.id
    };

    let resumed = cli_ok(&fx.data_dir, &args(&["jobs", "resume", &job_id]));
    assert_eq!(resumed["job"]["state"], "succeeded");
    assert_eq!(resumed["job"]["result"]["total"], 2);
    assert_eq!(resumed["job"]["result"]["succeeded"], 2);
    assert_eq!(resumed["job"]["result"]["failed"], 0);
    assert_eq!(
        fs::read(&one_out).unwrap(),
        first_bytes,
        "verified output skipped"
    );
    assert!(two_out.is_file(), "remaining item produced on resume");

    // A recorded output that no longer verifies is regenerated, while the
    // other missing output is produced normally.
    fs::write(&one_out, b"tampered").unwrap();
    fs::remove_file(&two_out).unwrap();
    let resumed_job = {
        let db = Database::connect(&fx.db_path).unwrap();
        let library_id = db.meta_get("library_id").unwrap().unwrap();
        let job = jobs::create_job(
            &db,
            "export",
            &params,
            &["export".into()],
            Some(&library_id),
        )
        .unwrap();
        jobs::claim_job(&db, &job.id).unwrap();
        let checkpoint = json!({
            "completed": {
                fx.one_id.to_string(): {
                    "output_path": one_out.to_string_lossy(),
                    "sha256": first_sha,
                    "sidecars": [],
                    "item": {
                        "file_id": fx.one_id,
                        "status": "succeeded",
                        "output_path": one_out.to_string_lossy(),
                    }
                }
            }
        });
        jobs::update_job_progress(
            &db,
            &job.id,
            &json!({ "stage": "export" }),
            Some(&checkpoint),
        )
        .unwrap();
        jobs::finish_job(&db, &job.id, "failed", Some("simulated interruption"), None).unwrap();
        job.id
    };
    let replayed = cli_ok(&fx.data_dir, &args(&["jobs", "resume", &resumed_job]));
    assert_eq!(replayed["job"]["state"], "succeeded");
    assert_eq!(replayed["job"]["result"]["succeeded"], 2);
    assert_ne!(fs::read(&one_out).unwrap(), b"tampered");
    assert!(two_out.is_file());
}

#[test]
fn mcp_transform_export_and_manifest_tools_enforce_permissions_plans_and_caps() {
    let fx = fixture();
    let out_dir = fx.root.join("mcp-export");
    let out_str = out_dir.to_string_lossy().to_string();

    // Read-only default: export tools are not listed and calls are denied.
    let responses = run_mcp(
        &fx.data_dir,
        &[],
        &[
            request_line(1, "tools/list", json!({})),
            tool_line(
                2,
                "export_manifest",
                json!({ "file_ids": [fx.one_id], "out": fx.root.join("m.json").to_string_lossy() }),
            ),
        ],
    );
    let tools = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap();
    for name in ["transform_files", "export_files", "export_manifest"] {
        assert!(!tools.iter().any(|tool| tool["name"] == name), "{name}");
    }
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "permission_denied"
    );

    // Export session sees all three tools with destructive annotations.
    let responses = run_mcp(
        &fx.data_dir,
        &["--allow", "export"],
        &[
            request_line(1, "tools/list", json!({})),
            tool_line(
                2,
                "transform_files",
                json!({
                    "file_ids": [fx.one_id],
                    "format": "png",
                    "out": fx.root.join("mcp-tx").to_string_lossy(),
                    "dry_run": true
                }),
            ),
            tool_line(
                3,
                "export_files",
                json!({
                    "file_ids": [fx.one_id, fx.two_id],
                    "format": "png",
                    "out": out_str,
                    "filename_template": "{name}",
                    "wait_seconds": 20
                }),
            ),
            tool_line(
                4,
                "export_files",
                json!({
                    "file_ids": [fx.one_id],
                    "format": "png",
                    "out": out_str,
                    "filename_template": "{name}",
                    "wait_seconds": 20
                }),
            ),
            tool_line(
                5,
                "export_manifest",
                json!({
                    "file_ids": (1..=101).collect::<Vec<i64>>(),
                    "out": fx.root.join("mcp-manifest.json").to_string_lossy()
                }),
            ),
            tool_line(
                6,
                "export_manifest",
                json!({
                    "file_ids": [],
                    "out": fx.root.join("mcp-manifest.json").to_string_lossy()
                }),
            ),
        ],
    );
    let tools = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap();
    for name in ["transform_files", "export_files", "export_manifest"] {
        let tool = tools
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("missing tool {name}"));
        assert_eq!(tool["annotations"]["readOnlyHint"], false, "{name}");
        assert_eq!(tool["annotations"]["destructiveHint"], true, "{name}");
    }
    let transform_dry = tool_data(response_by_id(&responses, 2));
    assert_eq!(transform_dry["dry_run"], true);
    assert!(transform_dry["plan_id"]
        .as_str()
        .unwrap()
        .starts_with("plan_"));
    assert!(!fx.root.join("mcp-tx").exists());

    let exported = tool_data(response_by_id(&responses, 3));
    assert_eq!(exported["detached"], true);
    assert_eq!(exported["timed_out"], false);
    assert_eq!(exported["job"]["state"], "succeeded");
    assert_eq!(exported["succeeded"], 2);
    assert_eq!(exported["items"].as_array().unwrap().len(), 2);
    assert!(out_dir.join("one.png").is_file());

    assert_eq!(
        tool_error_code(response_by_id(&responses, 4)),
        "destination_exists"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 5)),
        "payload_too_large"
    );
    let empty = response_by_id(&responses, 6);
    assert_eq!(empty["error"]["code"], -32602, "{empty}");

    // Overwrite flow: plan first, then execute with overwrite + plan_id.
    let responses = run_mcp(
        &fx.data_dir,
        &["--allow", "export"],
        &[tool_line(
            1,
            "export_files",
            json!({
                "file_ids": [fx.one_id],
                "format": "png",
                "out": out_str,
                "filename_template": "{name}",
                "overwrite": true,
                "dry_run": false
            }),
        )],
    );
    let conflict = tool_data(response_by_id(&responses, 1));
    assert_eq!(conflict["dry_run"], true);
    assert_eq!(conflict["plan_required"], true);
    let plan_id = conflict["plan_id"].as_str().unwrap().to_string();
    let responses = run_mcp(
        &fx.data_dir,
        &["--allow", "export"],
        &[
            tool_line(
                1,
                "export_files",
                json!({
                    "file_ids": [fx.one_id],
                    "format": "png",
                    "out": out_str,
                    "filename_template": "{name}",
                    "overwrite": true,
                    "plan_id": plan_id,
                    "wait_seconds": 20
                }),
            ),
            tool_line(
                2,
                "export_files",
                json!({
                    "file_ids": [fx.one_id],
                    "format": "png",
                    "out": out_str,
                    "overwrite": true,
                    "dry_run": true,
                    "plan_id": "plan_any"
                }),
            ),
        ],
    );
    let overwritten = tool_data(response_by_id(&responses, 1));
    assert_eq!(overwritten["job"]["state"], "succeeded");
    assert_eq!(overwritten["job"]["result"]["succeeded"], 1);
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "usage_error"
    );

    // Dry-run plan from transform_files can be executed with plan_id.
    let tx_out = fx.root.join("mcp-tx");
    let tx_out_str = tx_out.to_string_lossy().to_string();
    let responses = run_mcp(
        &fx.data_dir,
        &["--allow", "export"],
        &[tool_line(
            1,
            "transform_files",
            json!({
                "file_ids": [fx.one_id],
                "format": "png",
                "out": tx_out_str,
                "wait_seconds": 20
            }),
        )],
    );
    let transformed = tool_data(response_by_id(&responses, 1));
    assert_eq!(transformed["job"]["state"], "succeeded");
    assert_eq!(transformed["job"]["result"]["succeeded"], 1);
    assert!(tx_out.join("one.png").is_file());

    // Manifest tool writes the identity fields and has a separate 100-id cap.
    let manifest_path = fx.root.join("mcp-manifest.json");
    let responses = run_mcp(
        &fx.data_dir,
        &["--allow", "export"],
        &[tool_line(
            1,
            "export_manifest",
            json!({
                "file_ids": [fx.one_id, fx.two_id],
                "out": manifest_path.to_string_lossy()
            }),
        )],
    );
    let manifest = tool_data(response_by_id(&responses, 1));
    assert_eq!(manifest["count"], 2);
    assert_eq!(manifest["format"], "json");
    let document: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    assert_eq!(document["assets"][0]["relative_path"], "one.png");
    assert_eq!(document["assets"][0]["library_id"], manifest["library_id"]);

    // Move-only sessions still cannot use export tools.
    let responses = run_mcp(
        &fx.data_dir,
        &["--allow", "move"],
        &[tool_line(
            1,
            "export_manifest",
            json!({ "file_ids": [fx.one_id], "out": manifest_path.to_string_lossy() }),
        )],
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 1)),
        "permission_denied"
    );
}
