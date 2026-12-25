//! End-to-end tests for the stdio MCP server and permission model (M2 / #505).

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
    id_one: i64,
    id_two: i64,
    id_dup: i64,
    id_no_hash: i64,
    id_nsfw: i64,
    #[allow(dead_code)]
    id_nsfw_dup: i64,
}

fn image_file(
    folder_id: i64,
    path: &str,
    modified_at: i64,
    nsfw: bool,
    content_hash: Option<&str>,
    prompt: &str,
    raw: &str,
) -> ImageFile {
    ImageFile {
        id: None,
        folder_id: Some(folder_id),
        path: path.to_string(),
        size_bytes: 120 + modified_at as u64,
        modified_at,
        container: Container::Png,
        metadata: Some(ExtractedMetadata {
            prompt: Some(prompt.to_string()),
            negative_prompt: Some("blurry".to_string()),
            parameters: Some("RAW PARAMS".to_string()),
            raw: Some(raw.to_string()),
            model_name: Some("sdxl".to_string()),
            sampler: Some("Euler a".to_string()),
            steps: Some(30),
            cfg_scale: Some(7.0),
            seed: Some("42".to_string()),
            ..Default::default()
        }),
        rating: Some(5),
        aesthetic_score: None,
        motion_score: None,
        is_favorite: false,
        is_nsfw: nsfw,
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
    let data_dir = dir.path().join("appdata");
    fs::create_dir_all(&data_dir).unwrap();
    let db_path = data_dir.join("omera.db");
    let db = Database::connect(&db_path).unwrap();
    let folder_a = db.add_folder("/lib/a").unwrap();
    let folder_b = db.add_folder("/lib/b").unwrap();

    let mut one = image_file(
        folder_a.id,
        "/lib/a/first.png",
        10,
        false,
        Some("dup-hash"),
        "programmer avatar smile",
        "RAW WORKFLOW",
    );
    one.rating = Some(8);
    let id_one = db.upsert_file(&one).unwrap();

    let id_dup = db
        .upsert_file(&image_file(
            folder_a.id,
            "/lib/a/copy.png",
            20,
            false,
            Some("dup-hash"),
            "copy",
            "RAW WORKFLOW",
        ))
        .unwrap();

    let id_nsfw = db
        .upsert_file(&image_file(
            folder_a.id,
            "/lib/a/secret1.png",
            30,
            true,
            Some("dup-nsfw"),
            "nsfw secret",
            "RAW WORKFLOW",
        ))
        .unwrap();

    let id_nsfw_dup = db
        .upsert_file(&image_file(
            folder_a.id,
            "/lib/a/secret2.png",
            40,
            true,
            Some("dup-nsfw"),
            "nsfw secret",
            "RAW WORKFLOW",
        ))
        .unwrap();

    let mut no_hash = image_file(
        folder_b.id,
        "/lib/b/no-hash.png",
        50,
        false,
        None,
        "landscape study",
        "RAW WORKFLOW",
    );
    no_hash.metadata.as_mut().unwrap().model_name = Some("sd15".to_string());
    let id_no_hash = db.upsert_file(&no_hash).unwrap();

    let id_two = db
        .upsert_file(&image_file(
            folder_b.id,
            "/lib/b/second.png",
            60,
            false,
            Some("hash-two"),
            "programmer avatar pixel",
            "OTHER WORKFLOW",
        ))
        .unwrap();

    let tag = db.create_tag("portrait", Some("#fff")).unwrap();
    db.tag_file(id_one, tag.id).unwrap();
    let album = db.create_album("Refs", None).unwrap();
    db.add_file_to_album(album.id, id_one).unwrap();
    db.stack_images(&[id_one, id_nsfw], Some("stack-1"))
        .unwrap();

    Fixture {
        _dir: dir,
        data_dir,
        id_one,
        id_two,
        id_dup,
        id_no_hash,
        id_nsfw,
        id_nsfw_dup,
    }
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

fn run_mcp(
    data_dir: &Path,
    extra_args: &[&str],
    lines: &[String],
) -> (i32, Vec<Value>, String, String) {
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
                .unwrap_or_else(|error| panic!("non-JSON MCP stdout line ({error}): {line:?}"))
        })
        .collect();
    (
        output.status.code().unwrap_or(-1),
        responses,
        stdout,
        stderr,
    )
}

fn mcp_ok(fx: &Fixture, extra_args: &[&str], lines: &[String]) -> Vec<Value> {
    let (code, responses, stdout, stderr) = run_mcp(&fx.data_dir, extra_args, lines);
    assert_eq!(
        code, 0,
        "MCP server failed; stdout: {stdout:?}; stderr: {stderr:?}"
    );
    responses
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
    assert_eq!(result["content"][0]["type"], "text");
    let text = result["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(text).unwrap();
    assert_eq!(parsed, result["structuredContent"]);
    result["structuredContent"].clone()
}

fn tool_error_code(response: &Value) -> String {
    assert!(
        response.get("error").is_none(),
        "expected tool error, got protocol error: {response}"
    );
    let result = &response["result"];
    assert_eq!(result["isError"], true, "expected isError: {response}");
    let text = result["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(text).unwrap();
    assert_eq!(parsed["ok"], false);
    parsed["error"]["code"].as_str().unwrap().to_string()
}

fn protocol_error_code(response: &Value) -> i64 {
    response["error"]["code"]
        .as_i64()
        .unwrap_or_else(|| panic!("expected protocol error: {response}"))
}

#[test]
fn mcp_initializes_lists_only_read_tools_and_reports_granted_capabilities() {
    let fx = fixture();
    let lines = vec![
        request_line(
            1,
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "omera-test", "version": "1" }
            }),
        ),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
        request_line(2, "tools/list", json!({})),
        tool_line(3, "library_info", json!({})),
    ];
    let responses = mcp_ok(&fx, &[], &lines);
    assert_eq!(
        responses.len(),
        3,
        "notification must not produce a response"
    );

    let init = response_by_id(&responses, 1);
    assert_eq!(init["jsonrpc"], "2.0");
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(
        init["result"]["capabilities"]["tools"]["listChanged"],
        false
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "omera-cli");

    let listed = response_by_id(&responses, 2);
    let tools = listed["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        vec![
            "library_info",
            "library_stats",
            "list_folders",
            "list_tags",
            "list_albums",
            "list_models",
            "search_files",
            "get_file",
            "get_files",
            "resolve_path",
            "find_duplicates",
            "compare_files",
            "get_related_files",
            "list_relations",
            "get_taxonomy",
            "list_taxonomy_values",
            "list_projects",
            "get_project",
            "list_versions",
            "compare_versions",
            "list_jobs",
            "get_job",
            "cancel_job",
            "resume_job",
            "get_asset_availability",
            "semantic_search",
            "similar_files",
            "embeddings_status",
        ]
    );
    for tool in tools {
        let read_only = !matches!(
            tool["name"].as_str().unwrap(),
            "cancel_job" | "resume_job" | "index_embeddings" | "autotag_files" | "download_model"
        );
        assert_eq!(tool["annotations"]["readOnlyHint"], read_only, "{tool}");
        assert_eq!(tool["annotations"]["destructiveHint"], false, "{tool}");
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert!(tool["inputSchema"]["properties"]["library"].is_object());
    }

    let info = tool_data(response_by_id(&responses, 3));
    assert_eq!(info["read_only"], true);
    assert_eq!(info["library_id"].as_str().unwrap().len(), 36);
    assert_eq!(info["counts"]["total"], 6);
    assert_eq!(info["counts"]["nsfw_total"], 2);
    assert_eq!(info["granted_permissions"], json!(["read"]));
    assert_eq!(info["allowed_tools"], json!(names));
    assert_eq!(info["library_pinned"], true);
}

#[test]
fn mcp_read_and_search_tools_return_identity_metadata_and_enforce_nsfw_defaults() {
    let fx = fixture();
    let mut lines = vec![
        tool_line(1, "library_stats", json!({ "limit": 5 })),
        tool_line(2, "list_folders", json!({})),
        tool_line(3, "list_tags", json!({})),
        tool_line(4, "list_albums", json!({})),
        tool_line(5, "list_models", json!({})),
        tool_line(6, "search_files", json!({})),
        tool_line(7, "search_files", json!({ "query": "programmer" })),
        tool_line(8, "search_files", json!({ "nsfw": true })),
        tool_line(
            9,
            "search_files",
            json!({ "nsfw": true, "include_nsfw": true }),
        ),
        tool_line(10, "search_files", json!({ "limit": 2 })),
        tool_line(11, "get_file", json!({ "file_id": fx.id_one })),
        tool_line(12, "get_file", json!({ "file_id": fx.id_one, "raw": true })),
        tool_line(
            13,
            "get_files",
            json!({ "file_ids": [fx.id_one, fx.id_two, fx.id_no_hash] }),
        ),
        tool_line(14, "get_files", json!({ "file_ids": [999_999] })),
        tool_line(15, "resolve_path", json!({ "query": "/lib/a/first.png" })),
        tool_line(16, "get_related_files", json!({ "file_id": fx.id_one })),
        tool_line(
            17,
            "get_related_files",
            json!({ "file_id": fx.id_one, "include_nsfw": true }),
        ),
        tool_line(18, "get_related_files", json!({ "file_id": fx.id_two })),
    ];
    let responses = mcp_ok(&fx, &[], &lines);
    lines.clear();

    let stats = tool_data(response_by_id(&responses, 1));
    assert_eq!(stats["counts"]["total"], 6);
    assert_eq!(stats["missing_total"], 0);

    let folders = tool_data(response_by_id(&responses, 2));
    assert_eq!(folders["folders"].as_array().unwrap().len(), 2);
    for folder in folders["folders"].as_array().unwrap() {
        assert_eq!(folder["root_id"].as_str().unwrap().len(), 36);
    }

    let tags = tool_data(response_by_id(&responses, 3));
    assert_eq!(tags["tags"][0]["name"], "portrait");
    assert_eq!(tags["tags"][0]["count"], 1);

    let albums = tool_data(response_by_id(&responses, 4));
    assert_eq!(albums["albums"][0]["name"], "Refs");
    assert_eq!(albums["albums"][0]["count"], 1);

    let models = tool_data(response_by_id(&responses, 5));
    let checkpoint_models = models["checkpoint_models"].as_array().unwrap();
    let sdxl = checkpoint_models
        .iter()
        .find(|model| model["model_name"] == "sdxl")
        .unwrap();
    assert_eq!(sdxl["count"], 5);
    assert!(models["inference_models"].as_array().unwrap().is_empty());

    let default_search = tool_data(response_by_id(&responses, 6));
    assert_eq!(default_search["total"], 4);
    assert_eq!(default_search["nsfw_excluded"], 2);
    assert_eq!(default_search["items"].as_array().unwrap().len(), 4);
    for item in default_search["items"].as_array().unwrap() {
        assert_eq!(item["is_nsfw"], false);
    }

    let programmer = tool_data(response_by_id(&responses, 7));
    assert_eq!(programmer["total"], 2);
    assert_eq!(
        programmer["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![fx.id_two, fx.id_one]
    );

    assert_eq!(
        tool_error_code(response_by_id(&responses, 8)),
        "nsfw_opt_in_required"
    );
    let only_nsfw = tool_data(response_by_id(&responses, 9));
    assert_eq!(only_nsfw["total"], 2);
    assert!(only_nsfw["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item["is_nsfw"] == true));

    let first_page = tool_data(response_by_id(&responses, 10));
    assert_eq!(first_page["items"].as_array().unwrap().len(), 2);
    assert_eq!(first_page["has_more"], true);
    let cursor = first_page["next_cursor"].clone();
    assert!(cursor.is_object());
    lines.push(tool_line(
        19,
        "search_files",
        json!({ "limit": 2, "cursor": cursor }),
    ));
    let page_two_responses = mcp_ok(&fx, &[], &lines);
    let second_page = tool_data(response_by_id(&page_two_responses, 19));
    let first_ids: Vec<i64> = first_page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_i64().unwrap())
        .collect();
    let second_ids: Vec<i64> = second_page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_i64().unwrap())
        .collect();
    assert_eq!(second_ids.len(), 2);
    assert!(second_ids.iter().all(|id| !first_ids.contains(id)));

    let file = tool_data(response_by_id(&responses, 11));
    let file = &file["file"];
    assert_eq!(file["id"], fx.id_one);
    assert_eq!(file["metadata"]["prompt"], "programmer avatar smile");
    assert_eq!(file["metadata"]["model_name"], "sdxl");
    assert!(file["metadata"]["parameters"].is_null());
    assert!(file["metadata"]["raw"].is_null());
    assert_eq!(file["asset_id"].as_str().unwrap().len(), 36);
    assert_eq!(file["library_id"].as_str().unwrap().len(), 36);
    assert_eq!(file["root_id"].as_str().unwrap().len(), 36);
    assert_eq!(file["relative_path"], "first.png");
    assert_eq!(file["content_sha256"], "dup-hash");
    assert_eq!(file["availability"], "local");
    assert_eq!(file["storage_backend"], "local");
    assert_eq!(file["rating"], 8);

    let raw_file = tool_data(response_by_id(&responses, 12));
    assert_eq!(raw_file["file"]["metadata"]["parameters"], "RAW PARAMS");
    assert_eq!(raw_file["file"]["metadata"]["raw"], "RAW WORKFLOW");

    let files = tool_data(response_by_id(&responses, 13));
    let ids: Vec<i64> = files["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![fx.id_one, fx.id_two, fx.id_no_hash]);

    assert_eq!(
        tool_error_code(response_by_id(&responses, 14)),
        "file_not_found"
    );

    let resolved = tool_data(response_by_id(&responses, 15));
    assert_eq!(resolved["query"], "/lib/a/first.png");
    assert_eq!(resolved["matches"][0]["id"], fx.id_one);

    let related = tool_data(response_by_id(&responses, 16));
    assert_eq!(related["stack_id"], "stack-1");
    assert_eq!(related["total"], 1);
    assert_eq!(related["nsfw_excluded"], 1);
    assert_eq!(related["members"].as_array().unwrap().len(), 1);
    assert_eq!(related["members"][0]["id"], fx.id_one);

    let related_nsfw = tool_data(response_by_id(&responses, 17));
    assert_eq!(related_nsfw["total"], 2);
    assert_eq!(related_nsfw["nsfw_excluded"], 0);
    let related_ids: Vec<i64> = related_nsfw["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["id"].as_i64().unwrap())
        .collect();
    assert_eq!(related_ids, vec![fx.id_one, fx.id_nsfw]);

    let unstacked = tool_data(response_by_id(&responses, 18));
    assert!(unstacked["stack_id"].is_null());
    assert!(unstacked["members"].as_array().unwrap().is_empty());
}

#[test]
fn mcp_find_duplicates_and_compare_files_cover_groups_unhashed_and_parameter_diffs() {
    let fx = fixture();
    let lines = vec![
        tool_line(1, "find_duplicates", json!({})),
        tool_line(2, "find_duplicates", json!({ "include_nsfw": true })),
        tool_line(
            3,
            "compare_files",
            json!({ "file_ids": [fx.id_one, fx.id_two] }),
        ),
        tool_line(
            4,
            "compare_files",
            json!({ "file_ids": [fx.id_one, fx.id_two], "include_raw": true }),
        ),
        tool_line(
            5,
            "compare_files",
            json!({ "file_ids": [fx.id_one, fx.id_one] }),
        ),
        tool_line(6, "compare_files", json!({ "file_ids": [fx.id_one] })),
    ];
    let responses = mcp_ok(&fx, &[], &lines);

    let duplicates = tool_data(response_by_id(&responses, 1));
    assert_eq!(duplicates["total_groups"], 1);
    assert_eq!(duplicates["nsfw_excluded"], 2);
    let groups = duplicates["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["content_sha256"], "dup-hash");
    assert_eq!(groups[0]["file_count"], 2);
    let group_ids: Vec<i64> = groups[0]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["id"].as_i64().unwrap())
        .collect();
    assert_eq!(group_ids, vec![fx.id_one, fx.id_dup]);
    assert_eq!(duplicates["unhashed_file_ids"], json!([fx.id_no_hash]));
    assert_eq!(duplicates["unhashed_count"], 1);
    assert_eq!(duplicates["groups_truncated"], false);

    let all_duplicates = tool_data(response_by_id(&responses, 2));
    assert_eq!(all_duplicates["total_groups"], 2);
    assert_eq!(all_duplicates["nsfw_excluded"], 0);
    let all_groups = all_duplicates["groups"].as_array().unwrap();
    assert_eq!(all_groups.len(), 2);
    assert!(all_groups
        .iter()
        .any(|group| group["content_sha256"] == "dup-nsfw" && group["file_count"] == 2));

    let compared = tool_data(response_by_id(&responses, 3));
    assert_eq!(compared["all_equal"], false);
    assert_eq!(
        compared["differences"]["metadata.prompt"],
        json!(["programmer avatar smile", "programmer avatar pixel"])
    );
    let equal_fields = compared["equal_fields"].as_array().unwrap();
    assert!(equal_fields.contains(&json!("metadata.model_name")));
    assert!(equal_fields.contains(&json!("metadata.parameters")));
    assert_eq!(compared["files"][0]["metadata"]["parameters"], "RAW PARAMS");
    assert!(compared["files"][0]["metadata"]["raw"].is_null());
    assert!(compared["differences"].get("metadata.raw").is_none());

    let compared_raw = tool_data(response_by_id(&responses, 4));
    assert_eq!(
        compared_raw["differences"]["metadata.raw"],
        json!(["RAW WORKFLOW", "OTHER WORKFLOW"])
    );

    let identical = tool_data(response_by_id(&responses, 5));
    assert_eq!(identical["all_equal"], true);
    assert!(identical["differences"].as_object().unwrap().is_empty());

    assert_eq!(protocol_error_code(response_by_id(&responses, 6)), -32602);
}

#[test]
fn mcp_permissions_pinning_and_protocol_errors() {
    let fx = fixture();

    let lines = vec![
        request_line(1, "ping", json!({})),
        tool_line(2, "library_info", json!({ "library": "other" })),
        tool_line(3, "library_info", json!({ "library": "active" })),
        tool_line(4, "unknown_tool", json!({})),
        tool_line(5, "get_file", json!({ "file_id": "not-an-int" })),
        tool_line(
            6,
            "get_file",
            json!({ "file_id": fx.id_one, "surprise": true }),
        ),
        tool_line(
            7,
            "get_files",
            json!({ "file_ids": (1..=101).collect::<Vec<i64>>() }),
        ),
        "{not json".to_string(),
        request_line(8, "does/not/exist", json!({})),
        tool_line(9, "library_stats", json!({ "limit": 201 })),
    ];
    let responses = mcp_ok(&fx, &[], &lines);

    let ping = response_by_id(&responses, 1);
    assert_eq!(ping["result"], json!({}));

    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "library_not_allowed"
    );
    let info = tool_data(response_by_id(&responses, 3));
    assert_eq!(info["library_pinned"], true);

    assert_eq!(protocol_error_code(response_by_id(&responses, 4)), -32602);
    assert_eq!(protocol_error_code(response_by_id(&responses, 5)), -32602);
    assert_eq!(protocol_error_code(response_by_id(&responses, 6)), -32602);
    assert_eq!(protocol_error_code(response_by_id(&responses, 7)), -32602);

    let parse_error = responses
        .iter()
        .find(|response| response["error"]["code"] == -32700)
        .expect("malformed JSON should return a parse error");
    assert!(parse_error["id"].is_null());

    assert_eq!(protocol_error_code(response_by_id(&responses, 8)), -32601);
    assert_eq!(protocol_error_code(response_by_id(&responses, 9)), -32602);

    // Every stdout line parsed as JSON above; no diagnostics leaked to stdout.
    let (code, responses, _stdout, _stderr) = run_mcp(
        &fx.data_dir,
        &["--allow", "preview,organize"],
        &[tool_line(1, "library_info", json!({}))],
    );
    assert_eq!(code, 0);
    assert_eq!(responses.len(), 1);
    let allowed = tool_data(response_by_id(&responses, 1));
    assert_eq!(
        allowed["granted_permissions"],
        json!(["read", "preview", "organize"])
    );

    let (code, responses, _stdout, _stderr) = run_mcp(
        &fx.data_dir,
        &["--read-only", "--allow", "organize,export"],
        &[tool_line(1, "library_info", json!({}))],
    );
    assert_eq!(code, 0);
    let read_only = tool_data(response_by_id(&responses, 1));
    assert_eq!(read_only["granted_permissions"], json!(["read"]));
}

#[test]
fn mcp_startup_failures_stay_off_stdout() {
    let empty = tempfile::tempdir().unwrap();
    let data_dir = empty.path().join("appdata");
    fs::create_dir_all(&data_dir).unwrap();
    let (code, responses, stdout, stderr) = run_mcp(&data_dir, &[], &[]);
    assert_eq!(code, 5);
    assert!(responses.is_empty());
    assert!(stdout.is_empty());
    assert!(stderr.contains("library_not_found"));
    assert!(!data_dir.join("omera.db").exists());

    let fx = fixture();
    let (code, responses, stdout, stderr) = run_mcp(&fx.data_dir, &["--library", "huayuqi"], &[]);
    assert_eq!(code, 5);
    assert!(responses.is_empty());
    assert!(stdout.is_empty());
    assert!(stderr.contains("library_not_found"));

    let (code, responses, stdout, stderr) = run_mcp(&fx.data_dir, &["--allow", "bogus"], &[]);
    assert_eq!(code, 2);
    assert!(responses.is_empty());
    assert!(stdout.is_empty());
    assert!(stderr.contains("usage_error"));

    // Even with --json, an MCP invocation must not emit a JSON envelope on
    // the protocol stream before the server starts.
    let output = Command::new(env!("CARGO_BIN_EXE_omera-cli"))
        .arg("--json")
        .arg("--data-dir")
        .arg(&fx.data_dir)
        .args(["mcp", "--allow", "bogus"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("usage_error"));
}
