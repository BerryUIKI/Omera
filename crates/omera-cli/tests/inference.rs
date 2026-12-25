//! End-to-end tests for M5 model management, embeddings status, similarity and
//! inference permission/error paths (#511).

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
    ids: [i64; 3],
    unembedded_id: i64,
}

fn image_file(folder_id: i64, path: &Path, nsfw: bool) -> ImageFile {
    ImageFile {
        id: None,
        folder_id: Some(folder_id),
        path: path.to_string_lossy().to_string(),
        size_bytes: TINY_PNG.len() as u64,
        modified_at: 500,
        container: Container::Png,
        metadata: Some(ExtractedMetadata {
            prompt: Some("a cat".to_string()),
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
    let folder_path = root.join("library");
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
    let mut ids = [0i64; 3];
    for (index, nsfw) in [false, false, true].into_iter().enumerate() {
        let path = folder_path.join(format!("image-{index}.png"));
        fs::write(&path, TINY_PNG).unwrap();
        ids[index] = db.upsert_file(&image_file(folder.id, &path, nsfw)).unwrap();
    }
    let unembedded_path = folder_path.join("unembedded.png");
    fs::write(&unembedded_path, TINY_PNG).unwrap();
    let unembedded_id = db
        .upsert_file(&image_file(folder.id, &unembedded_path, false))
        .unwrap();
    let _ = &folder_path;
    Fixture {
        _dir: dir,
        data_dir,
        db_path,
        ids,
        unembedded_id,
    }
}

fn install_fake_clip_model(data_dir: &Path, id: &str) {
    let dir = data_dir.join("models").join("clip").join(id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("visual.onnx"), b"fake-visual").unwrap();
    fs::write(dir.join("textual.onnx"), b"fake-textual").unwrap();
    fs::write(dir.join("tokenizer.json"), b"{}").unwrap();
}

fn install_fake_tagger_model(data_dir: &Path, id: &str) {
    let dir = data_dir.join("models").join("wd14").join(id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("model.onnx"), b"fake-model").unwrap();
    fs::write(
        dir.join("selected_tags.csv"),
        b"tag_id,name,category,count\n0,1girl,0,100\n",
    )
    .unwrap();
}

fn seed_embeddings(fx: &Fixture, model_id: &str) {
    let db = Database::connect(&fx.db_path).unwrap();
    db.upsert_file_embedding(fx.ids[0], model_id, &[1.0, 0.0])
        .unwrap();
    db.upsert_file_embedding(fx.ids[1], model_id, &[0.8, 0.6])
        .unwrap();
    db.upsert_file_embedding(fx.ids[2], model_id, &[1.0, 0.0])
        .unwrap();
    db.upsert_file_embedding(fx.unembedded_id, "other-model", &[0.0, 1.0])
        .unwrap();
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
fn models_list_reports_installed_and_downloadable_shared_models() {
    let fx = fixture();
    install_fake_clip_model(&fx.data_dir, "fake-clip");
    install_fake_tagger_model(&fx.data_dir, "wd-test");

    let models = cli_ok(&fx.data_dir, &args(&["models"]));
    let listed = cli_ok(&fx.data_dir, &args(&["models", "list"]));
    assert_eq!(models, listed);
    assert_eq!(
        models["default_clip_model"],
        "siglip2-base-patch16-224-int8"
    );
    assert_eq!(models["default_tagger_model"], "wd-test");
    assert_eq!(models["clip_models"][0]["model_id"], "fake-clip");
    assert_eq!(models["clip_models"][0]["image_size"], 224);
    assert_eq!(models["tagger_models"][0]["id"], "wd-test");
    let downloadable_clip = models["downloadable_clip_models"].as_array().unwrap();
    assert_eq!(downloadable_clip[0]["id"], "siglip2-base-patch16-224-int8");
    assert_eq!(downloadable_clip[0]["installed"], false);
    let downloadable_tagger = models["downloadable_tagger_models"].as_array().unwrap();
    assert_eq!(downloadable_tagger[0]["id"], "wd-v1-4-convnext-tagger-v2");
    assert_eq!(downloadable_tagger[0]["installed"], false);
    assert!(models["inference_models"]
        .as_array()
        .unwrap()
        .iter()
        .any(|model| model["kind"] == "clip" && model["name"] == "fake-clip"));

    // Download refuses read-only, invalid mirrors, unsafe ids and unknown ids
    // before touching the network.
    let (code, value) = run_cli_raw(
        &fx.data_dir,
        &["--read-only"],
        &args(&["models", "download", "siglip2-base-patch16-224-int8"]),
    );
    assert_eq!(code, 5);
    assert_eq!(value["error"]["code"], "read_only");
    let (code, error) = cli_error(&fx.data_dir, &args(&["models", "download", "nope"]));
    assert_eq!(code, 3, "{error}");
    assert_eq!(error, "model_not_found");
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["models", "download", "wd-test", "--mirror", "bad"]),
    );
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");
    let (code, error) = cli_error(&fx.data_dir, &args(&["models", "download", "wd-bad/id"]));
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");
    let (code, error) = cli_error(&fx.data_dir, &args(&["models", "bogus"]));
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");
}

#[test]
fn embeddings_status_and_similar_use_stored_embeddings_and_model_selection() {
    let fx = fixture();
    seed_embeddings(&fx, "fake-clip");
    install_fake_clip_model(&fx.data_dir, "fake-clip");

    let status = cli_ok(&fx.data_dir, &args(&["embeddings", "status"]));
    assert_eq!(status["configured_model"], "fake-clip");
    assert_eq!(status["installed"], true);
    assert_eq!(status["indexed_count"], 3);
    assert_eq!(status["total_count"], 4);
    assert_eq!(status["unindexed_count"], 1);
    assert!(status["hint"].is_null());
    let models = status["models"].as_array().unwrap();
    let fake = models
        .iter()
        .find(|entry| entry["model_id"] == "fake-clip")
        .unwrap();
    assert_eq!(fake["installed"], true);
    assert_eq!(fake["indexed_count"], 3);
    let other = models
        .iter()
        .find(|entry| entry["model_id"] == "other-model")
        .unwrap();
    assert_eq!(other["installed"], false);
    assert_eq!(other["indexed_count"], 1);

    let other_status = cli_ok(
        &fx.data_dir,
        &args(&["embeddings", "status", "--model", "other-model"]),
    );
    assert_eq!(other_status["configured_model"], "other-model");
    assert_eq!(other_status["installed"], false);
    assert_eq!(other_status["indexed_count"], 1);
    assert!(other_status["hint"].is_string());
    assert!(other_status["expected_dir"]
        .as_str()
        .unwrap()
        .ends_with("other-model"));

    // Visual similarity: ranks by cosine, excludes the source and NSFW by
    // default, and reports nsfw_excluded.
    let similar = cli_ok(
        &fx.data_dir,
        &args(&["similar", &id_str(fx.ids[0]), "--limit", "10"]),
    );
    assert_eq!(similar["model_id"], "fake-clip");
    assert_eq!(similar["nsfw_excluded"], 1);
    let items = similar["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], fx.ids[1]);
    assert!((items[0]["score"].as_f64().unwrap() - 0.8).abs() < 1e-4);
    assert_eq!(similar["total"], 1);

    let with_nsfw = cli_ok(
        &fx.data_dir,
        &args(&[
            "similar",
            &id_str(fx.ids[0]),
            "--include-nsfw",
            "--threshold",
            "0.9",
        ]),
    );
    let items = with_nsfw["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], fx.ids[2]);
    assert_eq!(with_nsfw["nsfw_excluded"], 0);

    let limited = cli_ok(
        &fx.data_dir,
        &args(&[
            "similar",
            &id_str(fx.ids[0]),
            "--include-nsfw",
            "--limit",
            "1",
        ]),
    );
    assert_eq!(limited["items"].as_array().unwrap().len(), 1);
    assert_eq!(limited["total"], 2);
    assert_eq!(limited["has_more"], true);

    let (code, error) = cli_error(&fx.data_dir, &args(&["similar", &id_str(fx.unembedded_id)]));
    assert_eq!(code, 3, "{error}");
    assert_eq!(error, "embedding_not_found");
    let (code, error) = cli_error(&fx.data_dir, &args(&["similar", "99999"]));
    assert_eq!(code, 3, "{error}");
    assert_eq!(error, "file_not_found");
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["similar", &id_str(fx.ids[0]), "--threshold", "2"]),
    );
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");

    // When no embedding model is installed the default selection fails.
    let no_model = fixture();
    let (code, error) = cli_error(
        &no_model.data_dir,
        &args(&["similar", &id_str(no_model.ids[0])]),
    );
    assert_eq!(code, 5, "{error}");
    assert_eq!(error, "model_not_installed");
    let status = cli_ok(&no_model.data_dir, &args(&["embeddings", "status"]));
    assert_eq!(status["installed"], false);
    assert_eq!(status["indexed_count"], 0);
    assert_eq!(status["total_count"], 4);
    assert_eq!(status["unindexed_count"], 4);
    assert!(status["hint"].is_string());
    assert!(status["expected_dir"]
        .as_str()
        .unwrap()
        .ends_with("siglip2-base-patch16-224-int8"));
}

#[test]
fn embeddings_index_semantic_search_and_autotag_report_missing_models_and_read_only() {
    let fx = fixture();

    // Semantic search argument validation and missing model.
    let (code, error) = cli_error(&fx.data_dir, &args(&["search", "--semantic", "a cat"]));
    assert_eq!(code, 5, "{error}");
    assert_eq!(error, "model_not_installed");
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["search", "--model", "fake-clip", "cat"]),
    );
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["search", "--semantic", "a cat", "cat"]),
    );
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["search", "--semantic", "a cat", "--cursor", "{}"]),
    );
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");
    let (code, error) = cli_error(&fx.data_dir, &args(&["search", "--semantic", "   "]));
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");

    // Embeddings indexing refuses read-only and missing models; a fake model
    // lets selection pass so folder validation can be observed.
    let (code, value) = run_cli_raw(
        &fx.data_dir,
        &["--read-only"],
        &args(&["embeddings", "index"]),
    );
    assert_eq!(code, 5);
    assert_eq!(value["error"]["code"], "read_only");
    let (code, error) = cli_error(&fx.data_dir, &args(&["embeddings", "index"]));
    assert_eq!(code, 5, "{error}");
    assert_eq!(error, "model_not_installed");
    install_fake_clip_model(&fx.data_dir, "fake-clip");
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["embeddings", "index", "--folder", "99999"]),
    );
    assert_eq!(code, 3, "{error}");
    assert_eq!(error, "folder_not_found");
    let (code, error) = cli_error(&fx.data_dir, &args(&["embeddings", "bogus"]));
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");
    // A fake ONNX graph is resolvable for selection but fails model loading.
    let (code, error) = cli_error(
        &fx.data_dir,
        &args(&["search", "--semantic", "a cat", "--model", "fake-clip"]),
    );
    assert_eq!(code, 1, "{error}");
    assert_eq!(error, "model_load_failed");

    // Auto-tagging: read-only refuses writes/detached jobs, missing model is
    // reported without a job, and argument limits hold.
    let no_tagger = fixture();
    let (code, error) = cli_error(
        &no_tagger.data_dir,
        &args(&[
            "autotag",
            &id_str(no_tagger.ids[0]),
            "--model",
            "wd-v1-4-convnext-tagger-v2",
        ]),
    );
    assert_eq!(code, 5, "{error}");
    assert_eq!(error, "model_not_installed");
    let (code, value) = run_cli_raw(
        &no_tagger.data_dir,
        &["--read-only"],
        &args(&[
            "autotag",
            &id_str(no_tagger.ids[0]),
            "--write",
            "--model",
            "wd-v1-4-convnext-tagger-v2",
        ]),
    );
    assert_eq!(code, 5);
    assert_eq!(value["error"]["code"], "read_only");
    let (code, value) = run_cli_raw(
        &no_tagger.data_dir,
        &["--read-only"],
        &args(&[
            "autotag",
            &id_str(no_tagger.ids[0]),
            "--detach",
            "--model",
            "wd-v1-4-convnext-tagger-v2",
        ]),
    );
    assert_eq!(code, 5);
    assert_eq!(value["error"]["code"], "read_only");
    let (code, value) = run_cli_raw(
        &no_tagger.data_dir,
        &["--read-only"],
        &args(&[
            "autotag",
            &id_str(no_tagger.ids[0]),
            "--model",
            "wd-v1-4-convnext-tagger-v2",
        ]),
    );
    assert_eq!(code, 5);
    assert_eq!(value["error"]["code"], "model_not_installed");
    let (code, error) = cli_error(
        &no_tagger.data_dir,
        &args(&["autotag", &id_str(no_tagger.ids[0]), "--threshold", "1.5"]),
    );
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "usage_error");
    let (code, error) = cli_error(
        &no_tagger.data_dir,
        &args(&[
            "autotag",
            &id_str(no_tagger.ids[0]),
            "--model",
            "C:/does/not/exist/model.onnx",
        ]),
    );
    assert_eq!(code, 5, "{error}");
    assert_eq!(error, "model_not_installed");
    let mut huge = args(&["autotag"]);
    for _ in 0..=10_000 {
        huge.push(id_str(no_tagger.ids[0]));
    }
    let (code, error) = cli_error(&no_tagger.data_dir, &huge);
    assert_eq!(code, 2, "{error}");
    assert_eq!(error, "payload_too_large");
}

#[test]
fn mcp_inference_tools_enforce_permissions_caps_and_error_codes() {
    let fx = fixture();
    install_fake_clip_model(&fx.data_dir, "fake-clip");
    seed_embeddings(&fx, "fake-clip");

    // Default read-only session lists the read inference tools and denies the
    // models tools.
    let responses = run_mcp(
        &fx.data_dir,
        &[],
        &[
            request_line(1, "tools/list", json!({})),
            tool_line(
                2,
                "semantic_search",
                json!({ "query": "a cat", "model": "missing-model" }),
            ),
            tool_line(
                3,
                "similar_files",
                json!({ "file_id": fx.ids[0], "threshold": 0.5 }),
            ),
            tool_line(4, "embeddings_status", json!({})),
            tool_line(5, "index_embeddings", json!({ "model": "fake-clip" })),
            tool_line(6, "autotag_files", json!({ "file_ids": [fx.ids[0]] })),
            tool_line(7, "download_model", json!({ "model_id": "nope" })),
        ],
    );
    let tools = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap();
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"semantic_search"));
    assert!(names.contains(&"similar_files"));
    assert!(names.contains(&"embeddings_status"));
    for hidden in ["index_embeddings", "autotag_files", "download_model"] {
        assert!(!names.contains(&hidden), "{hidden}");
    }
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "model_not_installed"
    );
    let similar = tool_data(response_by_id(&responses, 3));
    assert_eq!(similar["model_id"], "fake-clip");
    assert_eq!(similar["items"].as_array().unwrap().len(), 1);
    assert_eq!(similar["items"][0]["id"], fx.ids[1]);
    let status = tool_data(response_by_id(&responses, 4));
    assert_eq!(status["configured_model"], "fake-clip");
    assert_eq!(status["indexed_count"], 3);
    for id in [5, 6, 7] {
        assert_eq!(
            tool_error_code(response_by_id(&responses, id)),
            "permission_denied"
        );
    }

    // Models session: tools appear, caps and conditional organize permission
    // are enforced, and missing models map to model_not_installed.
    let responses = run_mcp(
        &fx.data_dir,
        &["--allow", "models"],
        &[
            request_line(1, "tools/list", json!({})),
            tool_line(
                2,
                "autotag_files",
                json!({ "file_ids": [fx.ids[0]], "write": true }),
            ),
            tool_line(
                3,
                "autotag_files",
                json!({
                    "file_ids": (0..=10_000).collect::<Vec<i64>>(),
                    "write": false
                }),
            ),
            tool_line(4, "autotag_files", json!({ "file_ids": [] })),
            tool_line(5, "autotag_files", json!({ "file_ids": [fx.ids[0]] })),
            tool_line(
                6,
                "index_embeddings",
                json!({ "folder_id": 99999, "model": "fake-clip" }),
            ),
            tool_line(7, "download_model", json!({ "model_id": "nope" })),
            tool_line(
                8,
                "download_model",
                json!({ "model_id": "wd-v1-4-convnext-tagger-v2", "mirror": "bad" }),
            ),
            tool_line(9, "list_models", json!({})),
        ],
    );
    let tools = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap();
    for (name, read_only) in [
        ("index_embeddings", false),
        ("autotag_files", false),
        ("download_model", false),
        ("semantic_search", true),
        ("similar_files", true),
        ("embeddings_status", true),
    ] {
        let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
        assert_eq!(tool["annotations"]["readOnlyHint"], read_only, "{name}");
        assert_eq!(tool["annotations"]["destructiveHint"], false, "{name}");
    }
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "permission_denied"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 3)),
        "payload_too_large"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 4)),
        "protocol:-32602"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 5)),
        "model_not_installed"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 6)),
        "folder_not_found"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 7)),
        "model_not_found"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 8)),
        "protocol:-32602"
    );
    let models = tool_data(response_by_id(&responses, 9));
    assert_eq!(models["clip_models"][0]["model_id"], "fake-clip");
    assert_eq!(
        models["downloadable_clip_models"][0]["id"],
        "siglip2-base-patch16-224-int8"
    );

    // With organize too, auto-tag write reaches model selection.
    let responses = run_mcp(
        &fx.data_dir,
        &["--allow", "models,organize"],
        &[tool_line(
            1,
            "autotag_files",
            json!({ "file_ids": [fx.ids[0]], "write": true }),
        )],
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 1)),
        "model_not_installed"
    );

    // Read-only sessions never expose model download even with --allow models.
    let responses = run_mcp(
        &fx.data_dir,
        &["--read-only", "--allow", "models,organize"],
        &[
            request_line(1, "tools/list", json!({})),
            tool_line(
                2,
                "download_model",
                json!({ "model_id": "siglip2-base-patch16-224-int8" }),
            ),
        ],
    );
    let tools = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap();
    assert!(!tools.iter().any(|tool| tool["name"] == "download_model"));
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "permission_denied"
    );
}

#[test]
fn inference_jobs_dispatch_with_recorded_permissions_and_model_load_errors() {
    let fx = fixture();
    install_fake_clip_model(&fx.data_dir, "fake-clip");
    install_fake_tagger_model(&fx.data_dir, "wd-test");

    let indexed = cli_ok(
        &fx.data_dir,
        &args(&["embeddings", "index", "--model", "fake-clip"]),
    );
    assert_eq!(indexed["detached"], false);
    assert_eq!(indexed["job"]["job_type"], "embeddings_index");
    assert_eq!(indexed["job"]["state"], "failed");
    assert_eq!(indexed["job"]["required_permissions"], json!(["models"]));
    assert!(indexed["job"]["error"]
        .as_str()
        .unwrap()
        .contains("failed to load embedding model"));

    let tagged = cli_ok(&fx.data_dir, &args(&["autotag", &id_str(fx.ids[0])]));
    assert_eq!(tagged["detached"], false);
    assert_eq!(tagged["job"]["job_type"], "autotag");
    assert_eq!(tagged["job"]["state"], "failed");
    assert_eq!(tagged["job"]["required_permissions"], json!(["models"]));
    assert!(tagged["job"]["error"]
        .as_str()
        .unwrap()
        .contains("failed to load tagger model"));

    let tagged_write = cli_ok(
        &fx.data_dir,
        &args(&["autotag", &id_str(fx.ids[0]), "--write"]),
    );
    assert_eq!(tagged_write["job"]["state"], "failed");
    assert_eq!(
        tagged_write["job"]["required_permissions"],
        json!(["models", "organize"])
    );
    assert_eq!(tagged_write["job"]["params"]["write"], true);
}
