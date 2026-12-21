//! End-to-end tests for M2 preview tools (#506): CLI thumbnail/contact-sheet
//! and MCP get_thumbnail/get_contact_sheet.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use image::{DynamicImage, Rgb, RgbImage};
use omera_domain::{Container, ExtractedMetadata, ImageFile};
use omera_storage::Database;
use serde_json::{json, Value};
use tempfile::TempDir;

struct PreviewFixture {
    dir: TempDir,
    data_dir: PathBuf,
    db_path: PathBuf,
    media_dir: PathBuf,
    id_one: i64,
    id_two: i64,
    id_three: i64,
    id_nsfw: i64,
    many_ids: Vec<i64>,
    media_paths: Vec<PathBuf>,
    original_db: Vec<u8>,
    original_media: Vec<Vec<u8>>,
}

fn write_test_png(path: &Path, width: u32, height: u32, tint: [u8; 3]) {
    let image = RgbImage::from_fn(width, height, |x, y| {
        let red = tint[0].saturating_add((x * 40 / width.max(1)) as u8);
        let green = tint[1].saturating_add((y * 40 / height.max(1)) as u8);
        Rgb([red, green, tint[2]])
    });
    DynamicImage::ImageRgb8(image).save(path).unwrap();
}

fn insert_file(
    db: &Database,
    folder_id: i64,
    path: &Path,
    modified_at: i64,
    nsfw: bool,
    prompt: &str,
    content_hash: Option<&str>,
) -> i64 {
    let file = ImageFile {
        id: None,
        folder_id: Some(folder_id),
        path: path.to_string_lossy().to_string(),
        size_bytes: fs::metadata(path)
            .map(|metadata| metadata.len())
            .unwrap_or(0),
        modified_at,
        container: Container::Png,
        metadata: Some(ExtractedMetadata {
            prompt: Some(prompt.to_string()),
            parameters: Some("RAW PARAMS".to_string()),
            raw: Some("RAW WORKFLOW".to_string()),
            model_name: Some("sdxl".to_string()),
            sampler: Some("Euler a".to_string()),
            steps: Some(30),
            ..Default::default()
        }),
        rating: Some(8),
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
    };
    db.upsert_file(&file).unwrap()
}

fn fixture() -> PreviewFixture {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("appdata");
    let media_dir = dir.path().join("media");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&media_dir).unwrap();
    let db_path = data_dir.join("omera.db");
    let db = Database::connect(&db_path).unwrap();
    let folder = db.add_folder(&media_dir.to_string_lossy()).unwrap();

    let mut media_paths = Vec::new();
    let path_one = media_dir.join("one.png");
    write_test_png(&path_one, 800, 600, [90, 40, 30]);
    media_paths.push(path_one.clone());
    let path_two = media_dir.join("two.png");
    write_test_png(&path_two, 640, 960, [30, 100, 50]);
    media_paths.push(path_two.clone());
    let path_three = media_dir.join("three.png");
    write_test_png(&path_three, 300, 300, [60, 40, 120]);
    media_paths.push(path_three.clone());
    let path_nsfw = media_dir.join("secret.png");
    write_test_png(&path_nsfw, 200, 200, [20, 20, 20]);
    media_paths.push(path_nsfw.clone());

    let id_one = insert_file(
        &db,
        folder.id,
        &path_one,
        10,
        false,
        "programmer avatar smile",
        Some("hash-one"),
    );
    let id_two = insert_file(
        &db,
        folder.id,
        &path_two,
        20,
        false,
        "programmer avatar pixel",
        Some("hash-two"),
    );
    let id_three = insert_file(
        &db,
        folder.id,
        &path_three,
        30,
        false,
        "landscape concept",
        Some("hash-three"),
    );
    let id_nsfw = insert_file(
        &db,
        folder.id,
        &path_nsfw,
        40,
        true,
        "nsfw secret",
        Some("hash-nsfw"),
    );

    let mut many_ids = Vec::new();
    for index in 1..=25 {
        let path = media_dir.join(format!("draft-{index:02}.png"));
        write_test_png(&path, 64, 48, [index as u8 * 5, 80, 120]);
        media_paths.push(path.clone());
        let id = insert_file(
            &db,
            folder.id,
            &path,
            100 + index as i64,
            false,
            &format!("pixel smile draft {index}"),
            Some(&format!("hash-{index:02}")),
        );
        many_ids.push(id);
    }
    drop(db);

    let original_media = media_paths
        .iter()
        .map(|path| fs::read(path).unwrap())
        .collect();
    PreviewFixture {
        original_db: fs::read(&db_path).unwrap(),
        dir,
        data_dir,
        db_path,
        media_dir,
        id_one,
        id_two,
        id_three,
        id_nsfw,
        many_ids,
        media_paths,
        original_media,
    }
}

impl PreviewFixture {
    fn out_dir(&self) -> PathBuf {
        let path = self.dir.path().join("out");
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn assert_untouched(&self) {
        assert_eq!(
            fs::read(&self.db_path).unwrap(),
            self.original_db,
            "preview must not mutate the library database"
        );
        for (path, expected) in self.media_paths.iter().zip(&self.original_media) {
            assert_eq!(
                &fs::read(path).unwrap(),
                expected,
                "preview must not mutate source media {}",
                path.display()
            );
        }
        assert!(
            !self.data_dir.join("thumbnails").exists(),
            "preview must not create cache output implicitly"
        );
    }
}

fn run_cli_raw(data_dir: &Path, args: &[&str]) -> (i32, Value, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_omera-cli"))
        .arg("--json")
        .arg("--data-dir")
        .arg(data_dir)
        .args(args)
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let value = serde_json::from_str(&stdout).unwrap_or_else(|error| {
        panic!("non-JSON stdout ({error}): {stdout:?}; stderr: {stderr:?}")
    });
    (code, value, stderr)
}

fn run_ok(fx: &PreviewFixture, args: &[&str]) -> Value {
    let (code, value, stderr) = run_cli_raw(&fx.data_dir, args);
    assert_eq!(code, 0, "unexpected failure: {value}; stderr: {stderr}");
    assert_eq!(value["ok"], true);
    value["data"].clone()
}

fn run_error_code(fx: &PreviewFixture, args: &[&str]) -> (i32, String) {
    let (code, value, _) = run_cli_raw(&fx.data_dir, args);
    assert_eq!(value["ok"], false, "expected error envelope: {value}");
    (
        code,
        value["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    )
}

#[test]
fn cli_thumbnail_renders_bounded_png_and_jpeg_without_mutating_library() {
    let fx = fixture();
    let out_dir = fx.out_dir();
    let png_path = out_dir.join("thumb.png");
    let png_arg = png_path.to_string_lossy().to_string();
    let id_one = fx.id_one.to_string();

    let data = run_ok(
        &fx,
        &["thumbnail", &id_one, "--out", &png_arg, "--max-edge", "128"],
    );
    assert_eq!(data["format"], "png");
    assert_eq!(data["mime_type"], "image/png");
    assert_eq!(data["max_edge"], 128);
    assert_eq!(data["width"], 128);
    assert_eq!(data["height"], 96);
    assert_eq!(data["file_id"], fx.id_one);
    assert_eq!(data["asset_id"].as_str().unwrap().len(), 36);
    assert_eq!(data["file"]["relative_path"], "one.png");
    assert_eq!(data["file"]["content_sha256"], "hash-one");
    let png_bytes = fs::read(&png_path).unwrap();
    assert_eq!(data["bytes"].as_u64().unwrap() as usize, png_bytes.len());
    assert_eq!(
        image::guess_format(&png_bytes).unwrap(),
        image::ImageFormat::Png
    );
    let decoded = image::load_from_memory(&png_bytes).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (128, 96));

    let jpg_path = out_dir.join("thumb.jpg");
    let jpg_arg = jpg_path.to_string_lossy().to_string();
    let jpeg = run_ok(
        &fx,
        &["thumbnail", &id_one, "--out", &jpg_arg, "--max-edge", "64"],
    );
    assert_eq!(jpeg["format"], "jpeg");
    assert_eq!(jpeg["mime_type"], "image/jpeg");
    assert_eq!(
        (jpeg["width"].as_u64(), jpeg["height"].as_u64()),
        (Some(64), Some(48))
    );
    let jpg_bytes = fs::read(&jpg_path).unwrap();
    assert_eq!(
        image::guess_format(&jpg_bytes).unwrap(),
        image::ImageFormat::Jpeg
    );
    let decoded = image::load_from_memory(&jpg_bytes).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (64, 48));

    fx.assert_untouched();
}

#[test]
fn cli_thumbnail_enforces_nsfw_missing_source_caps_and_output_safety() {
    let fx = fixture();
    let out_dir = fx.out_dir();
    let nsfw_id = fx.id_nsfw.to_string();

    let nsfw_out = out_dir.join("nsfw.png");
    let nsfw_out_arg = nsfw_out.to_string_lossy().to_string();
    let (code, error) = run_error_code(&fx, &["thumbnail", &nsfw_id, "--out", &nsfw_out_arg]);
    assert_eq!((code, error.as_str()), (5, "nsfw_opt_in_required"));
    assert!(!nsfw_out.exists());
    let allowed = run_ok(
        &fx,
        &[
            "thumbnail",
            &nsfw_id,
            "--out",
            &nsfw_out_arg,
            "--include-nsfw",
        ],
    );
    assert_eq!(allowed["file"]["is_nsfw"], true);
    assert!(nsfw_out.exists());

    let missing = out_dir.join("missing.png");
    let missing_arg = missing.to_string_lossy().to_string();
    let (code, error) = run_error_code(&fx, &["thumbnail", "999999", "--out", &missing_arg]);
    assert_eq!((code, error.as_str()), (3, "file_not_found"));

    let one_arg = fx.media_paths[0].to_string_lossy().to_string();
    let (code, error) = run_error_code(
        &fx,
        &["thumbnail", &fx.id_one.to_string(), "--out", &one_arg],
    );
    assert_eq!((code, error.as_str()), (5, "preview_output_conflict"));

    let id_one = fx.id_one.to_string();
    let (code, error) = run_error_code(
        &fx,
        &[
            "thumbnail",
            &id_one,
            "--out",
            &out_dir.join("too-big.png").to_string_lossy(),
            "--max-edge",
            "513",
        ],
    );
    assert_eq!((code, error.as_str()), (2, "payload_too_large"));
    let (code, error) = run_error_code(
        &fx,
        &[
            "thumbnail",
            &id_one,
            "--out",
            &out_dir.join("too-small.png").to_string_lossy(),
            "--max-edge",
            "8",
        ],
    );
    assert_eq!((code, error.as_str()), (2, "usage_error"));

    // Point a row at a vanished source path.
    let db = Database::connect(&fx.db_path).unwrap();
    let missing_path = fx.media_dir.join("vanished.png");
    let vanished_id = insert_file(
        &db,
        db.list_folders().unwrap()[0].id,
        &missing_path,
        999,
        false,
        "vanished",
        None,
    );
    drop(db);
    let vanished_out = out_dir.join("vanished.png");
    let vanished_arg = vanished_out.to_string_lossy().to_string();
    let (code, error) = run_error_code(
        &fx,
        &[
            "thumbnail",
            &vanished_id.to_string(),
            "--out",
            &vanished_arg,
        ],
    );
    assert_eq!((code, error.as_str()), (3, "source_missing"));
    assert!(!vanished_out.exists());
}

#[test]
fn cli_contact_sheet_renders_numbered_grid_mapping_and_nsfw_gating() {
    let fx = fixture();
    let out_dir = fx.out_dir();
    let sheet_path = out_dir.join("sheet.png");
    let sheet_arg = sheet_path.to_string_lossy().to_string();

    let data = run_ok(
        &fx,
        &[
            "contact-sheet",
            &fx.id_one.to_string(),
            &fx.id_two.to_string(),
            &fx.id_three.to_string(),
            "--out",
            &sheet_arg,
            "--max-edge",
            "600",
            "--columns",
            "2",
        ],
    );
    assert_eq!(data["format"], "png");
    assert_eq!(data["mime_type"], "image/png");
    assert_eq!(data["columns"], 2);
    assert_eq!(data["rows"], 2);
    let width = data["width"].as_u64().unwrap();
    let height = data["height"].as_u64().unwrap();
    assert!(width <= 600 && height <= 600);
    let items = data["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    let ids: Vec<i64> = items
        .iter()
        .map(|item| item["file_id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![fx.id_one, fx.id_two, fx.id_three]);
    for (position, item) in items.iter().enumerate() {
        assert_eq!(item["index"], position as u64 + 1);
        assert_eq!(item["asset_id"].as_str().unwrap().len(), 36);
        assert!(item["label"].as_str().unwrap().contains("sdxl"));
        assert!(item["x"].as_u64().unwrap() + item["width"].as_u64().unwrap() <= width);
        assert!(item["y"].as_u64().unwrap() + item["height"].as_u64().unwrap() <= height);
    }
    assert!(items[0]["label"]
        .as_str()
        .unwrap()
        .contains("programmer avatar smile"));
    let bytes = fs::read(&sheet_path).unwrap();
    assert_eq!(data["bytes"].as_u64().unwrap() as usize, bytes.len());
    let decoded = image::load_from_memory(&bytes).unwrap();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (width as u32, height as u32)
    );

    // Every NSFW item needs explicit opt-in.
    let nsfw_sheet = out_dir.join("nsfw-sheet.png");
    let nsfw_sheet_arg = nsfw_sheet.to_string_lossy().to_string();
    let (code, error) = run_error_code(
        &fx,
        &[
            "contact-sheet",
            &fx.id_one.to_string(),
            &fx.id_nsfw.to_string(),
            "--out",
            &nsfw_sheet_arg,
        ],
    );
    assert_eq!((code, error.as_str()), (5, "nsfw_opt_in_required"));
    assert!(!nsfw_sheet.exists());
    let allowed = run_ok(
        &fx,
        &[
            "contact-sheet",
            &fx.id_one.to_string(),
            &fx.id_nsfw.to_string(),
            "--out",
            &nsfw_sheet_arg,
            "--include-nsfw",
        ],
    );
    assert_eq!(allowed["items"].as_array().unwrap().len(), 2);
    assert_eq!(allowed["items"][1]["is_nsfw"], true);
    assert!(nsfw_sheet.exists());

    // 25 images fit one bounded sheet; more than 25 is rejected before work.
    let mut ids = fx.many_ids.iter().map(i64::to_string).collect::<Vec<_>>();
    let sheet_25 = out_dir.join("sheet-25.jpg");
    let sheet_25_arg = sheet_25.to_string_lossy().to_string();
    let mut args = vec!["contact-sheet"];
    args.extend(ids.iter().map(String::as_str));
    args.extend(["--out", &sheet_25_arg]);
    let many = run_ok(&fx, &args);
    assert_eq!(many["items"].as_array().unwrap().len(), 25);
    assert_eq!(many["columns"], 4);
    assert_eq!(many["rows"], 7);
    assert_eq!(many["mime_type"], "image/jpeg");
    assert!(many["width"].as_u64().unwrap() <= 2048);
    assert!(many["height"].as_u64().unwrap() <= 2048);
    let many_items = many["items"].as_array().unwrap();
    assert_eq!(many_items.last().unwrap()["index"], 25);
    assert_eq!(many_items.last().unwrap()["file_id"], fx.many_ids[24]);
    let bytes = fs::read(&sheet_25).unwrap();
    assert_eq!(
        image::guess_format(&bytes).unwrap(),
        image::ImageFormat::Jpeg
    );
    let decoded = image::load_from_memory(&bytes).unwrap();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (
            many["width"].as_u64().unwrap() as u32,
            many["height"].as_u64().unwrap() as u32
        )
    );
    // The numbered badge paints a dark rectangle with bright digits over the
    // first tile; verify both tones exist in its corner region.
    let first = &many_items[0];
    let tile_x = first["x"].as_u64().unwrap() as u32;
    let tile_y = first["y"].as_u64().unwrap() as u32;
    let mut saw_dark = false;
    let mut saw_bright = false;
    for y in tile_y..tile_y + 40 {
        for x in tile_x..tile_x + 60 {
            let pixel = decoded.to_rgb8().get_pixel(x, y).0;
            if pixel.iter().all(|channel| *channel < 60) {
                saw_dark = true;
            }
            if pixel.iter().all(|channel| *channel > 180) {
                saw_bright = true;
            }
        }
    }
    assert!(saw_dark, "number badge background missing");
    assert!(saw_bright, "number badge digit missing");

    ids.push("999999".to_string());
    let oversized = out_dir.join("too-many.png");
    let mut oversized_args = vec!["contact-sheet"];
    oversized_args.extend(ids.iter().take(26).map(String::as_str));
    let oversized_arg = oversized.to_string_lossy().to_string();
    oversized_args.extend(["--out", &oversized_arg]);
    let (code, error) = run_error_code(&fx, &oversized_args);
    assert_eq!((code, error.as_str()), (2, "payload_too_large"));
    assert!(!oversized.exists());

    let bad_edge = out_dir.join("edge.png");
    let bad_edge_arg = bad_edge.to_string_lossy().to_string();
    let (code, error) = run_error_code(
        &fx,
        &[
            "contact-sheet",
            &fx.id_one.to_string(),
            "--out",
            &bad_edge_arg,
            "--max-edge",
            "2049",
        ],
    );
    assert_eq!((code, error.as_str()), (2, "payload_too_large"));

    fx.assert_untouched();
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
    let responses = stdout
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            serde_json::from_str::<Value>(line)
                .unwrap_or_else(|error| panic!("non-JSON stdout ({error}): {line:?}"))
        })
        .collect();
    (
        output.status.code().unwrap_or(-1),
        responses,
        stdout,
        stderr,
    )
}

fn response_by_id(responses: &[Value], id: u64) -> &Value {
    responses
        .iter()
        .find(|response| response["id"] == id)
        .unwrap_or_else(|| panic!("no response for id {id}: {responses:?}"))
}

fn tool_error_code(response: &Value) -> String {
    assert!(
        response.get("error").is_none(),
        "protocol error: {response}"
    );
    let result = &response["result"];
    assert_eq!(result["isError"], true, "expected tool error: {response}");
    let text = result["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(text).unwrap();
    parsed["error"]["code"].as_str().unwrap().to_string()
}

fn tool_image(response: &Value) -> (Value, Vec<u8>, String) {
    assert!(
        response.get("error").is_none(),
        "protocol error: {response}"
    );
    let result = &response["result"];
    assert_ne!(result["isError"], json!(true), "tool error: {response}");
    let content = result["content"].as_array().unwrap();
    assert_eq!(content[0]["type"], "text");
    let text = content[0]["text"].as_str().unwrap();
    let metadata: Value = serde_json::from_str(text).unwrap();
    assert_eq!(metadata, result["structuredContent"]);
    let image = content
        .iter()
        .find(|block| block["type"] == "image")
        .expect("image content block missing");
    let mime_type = image["mimeType"].as_str().unwrap().to_string();
    let bytes = BASE64_STANDARD
        .decode(image["data"].as_str().unwrap())
        .unwrap();
    (metadata, bytes, mime_type)
}

fn mcp_ok(fx: &PreviewFixture, extra_args: &[&str], lines: &[String]) -> Vec<Value> {
    let (code, responses, stdout, stderr) = run_mcp(&fx.data_dir, extra_args, lines);
    assert_eq!(
        code, 0,
        "MCP failed; stdout: {stdout:?}; stderr: {stderr:?}"
    );
    responses
}

#[test]
fn mcp_preview_tools_require_preview_permission_and_render_image_content() {
    let fx = fixture();

    // Default read-only server: preview tools are neither listed nor callable.
    let (code, responses, _stdout, stderr) = run_mcp(
        &fx.data_dir,
        &[],
        &[
            request_line(1, "tools/list", json!({})),
            tool_line(2, "get_thumbnail", json!({ "file_id": fx.id_one })),
            tool_line(3, "get_contact_sheet", json!({ "file_ids": [fx.id_one] })),
        ],
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    let listed = response_by_id(&responses, 1);
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert!(!names.contains(&"get_thumbnail"));
    assert!(!names.contains(&"get_contact_sheet"));
    assert_eq!(
        tool_error_code(response_by_id(&responses, 2)),
        "permission_denied"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 3)),
        "permission_denied"
    );

    // --allow preview exposes exactly the two preview tools.
    let (code, responses, _stdout, stderr) = run_mcp(
        &fx.data_dir,
        &["--allow", "preview"],
        &[request_line(1, "tools/list", json!({}))],
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    let listed = response_by_id(&responses, 1);
    let tools = listed["result"]["tools"].as_array().unwrap();
    let preview_tools: Vec<&Value> = tools
        .iter()
        .filter(|tool| {
            matches!(
                tool["name"].as_str(),
                Some("get_thumbnail") | Some("get_contact_sheet")
            )
        })
        .collect();
    assert_eq!(preview_tools.len(), 2);
    for tool in preview_tools {
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert_eq!(tool["annotations"]["destructiveHint"], false);
        assert!(tool["inputSchema"]["properties"]["library"].is_object());
    }

    let lines = vec![
        tool_line(10, "get_thumbnail", json!({ "file_id": fx.id_one })),
        tool_line(
            11,
            "get_thumbnail",
            json!({ "file_id": fx.id_one, "max_edge": 128 }),
        ),
        tool_line(12, "get_thumbnail", json!({ "file_id": fx.id_nsfw })),
        tool_line(
            13,
            "get_thumbnail",
            json!({ "file_id": fx.id_nsfw, "include_nsfw": true, "max_edge": 64 }),
        ),
        tool_line(
            14,
            "get_thumbnail",
            json!({ "file_id": fx.id_one, "max_edge": 513 }),
        ),
        tool_line(
            15,
            "get_thumbnail",
            json!({ "file_id": fx.id_one, "library": "other" }),
        ),
        tool_line(
            16,
            "get_contact_sheet",
            json!({ "file_ids": [fx.id_one, fx.id_two, fx.id_three], "columns": 2, "max_edge": 512 }),
        ),
        tool_line(
            17,
            "get_contact_sheet",
            json!({ "file_ids": [fx.id_one, fx.id_nsfw] }),
        ),
        tool_line(
            18,
            "get_contact_sheet",
            json!({ "file_ids": [fx.id_one, fx.id_nsfw], "include_nsfw": true }),
        ),
        tool_line(
            19,
            "get_contact_sheet",
            json!({ "file_ids": (1..=26).collect::<Vec<i64>>() }),
        ),
        tool_line(
            20,
            "get_contact_sheet",
            json!({ "file_ids": [fx.id_one], "columns": 0 }),
        ),
        tool_line(
            21,
            "get_contact_sheet",
            json!({ "file_ids": [fx.id_one], "max_edge": 2049 }),
        ),
        tool_line(22, "get_contact_sheet", json!({ "file_ids": fx.many_ids })),
    ];
    let responses = mcp_ok(&fx, &["--allow", "preview"], &lines);

    let (thumb_meta, thumb_bytes, thumb_mime) = tool_image(response_by_id(&responses, 10));
    assert_eq!(thumb_mime, "image/png");
    assert_eq!(thumb_meta["file_id"], fx.id_one);
    assert_eq!(thumb_meta["asset_id"].as_str().unwrap().len(), 36);
    assert_eq!(thumb_meta["file"]["relative_path"], "one.png");
    assert_eq!(thumb_meta["image"]["mime_type"], "image/png");
    assert!(thumb_meta["image"]["width"].as_u64().unwrap() <= 512);
    assert!(thumb_meta["image"]["height"].as_u64().unwrap() <= 512);
    assert_eq!(
        image::guess_format(&thumb_bytes).unwrap(),
        image::ImageFormat::Png
    );
    let decoded = image::load_from_memory(&thumb_bytes).unwrap();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (
            thumb_meta["image"]["width"].as_u64().unwrap() as u32,
            thumb_meta["image"]["height"].as_u64().unwrap() as u32
        )
    );

    let (small_meta, small_bytes, _) = tool_image(response_by_id(&responses, 11));
    assert_eq!(small_meta["image"]["max_edge"], 128);
    assert_eq!(small_meta["image"]["width"], 128);
    assert_eq!(small_meta["image"]["height"], 96);
    assert_eq!(image::load_from_memory(&small_bytes).unwrap().width(), 128);

    assert_eq!(
        tool_error_code(response_by_id(&responses, 12)),
        "nsfw_opt_in_required"
    );
    let (nsfw_meta, _, _) = tool_image(response_by_id(&responses, 13));
    assert_eq!(nsfw_meta["is_nsfw"], true);
    assert_eq!(
        tool_error_code(response_by_id(&responses, 14)),
        "payload_too_large"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 15)),
        "library_not_allowed"
    );

    let (sheet_meta, sheet_bytes, sheet_mime) = tool_image(response_by_id(&responses, 16));
    assert_eq!(sheet_mime, "image/jpeg");
    assert_eq!(sheet_meta["columns"], 2);
    assert_eq!(sheet_meta["rows"], 2);
    assert!(sheet_meta["image"]["width"].as_u64().unwrap() <= 512);
    assert!(sheet_meta["image"]["height"].as_u64().unwrap() <= 512);
    let decoded = image::load_from_memory(&sheet_bytes).unwrap();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (
            sheet_meta["image"]["width"].as_u64().unwrap() as u32,
            sheet_meta["image"]["height"].as_u64().unwrap() as u32
        )
    );
    let items = sheet_meta["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    let item_ids: Vec<i64> = items
        .iter()
        .map(|item| item["file_id"].as_i64().unwrap())
        .collect();
    assert_eq!(item_ids, vec![fx.id_one, fx.id_two, fx.id_three]);
    for (position, item) in items.iter().enumerate() {
        assert_eq!(item["index"], position as u64 + 1);
        assert_eq!(item["asset_id"].as_str().unwrap().len(), 36);
        assert!(item["label"].as_str().unwrap().contains("sdxl"));
    }

    assert_eq!(
        tool_error_code(response_by_id(&responses, 17)),
        "nsfw_opt_in_required"
    );
    let (nsfw_sheet, _, _) = tool_image(response_by_id(&responses, 18));
    assert_eq!(nsfw_sheet["items"].as_array().unwrap().len(), 2);
    assert_eq!(
        tool_error_code(response_by_id(&responses, 19)),
        "payload_too_large"
    );
    assert_eq!(response_by_id(&responses, 20)["error"]["code"], -32602);
    assert_eq!(
        tool_error_code(response_by_id(&responses, 21)),
        "payload_too_large"
    );

    let (many_meta, many_bytes, many_mime) = tool_image(response_by_id(&responses, 22));
    assert_eq!(many_mime, "image/jpeg");
    assert_eq!(many_meta["items"].as_array().unwrap().len(), 25);
    assert_eq!(many_meta["items"][24]["index"], 25);
    assert_eq!(many_meta["items"][24]["file_id"], fx.many_ids[24]);
    assert!(many_meta["image"]["width"].as_u64().unwrap() <= 2048);
    assert!(many_meta["image"]["height"].as_u64().unwrap() <= 2048);
    let decoded = image::load_from_memory(&many_bytes).unwrap();
    assert!(decoded.width() <= 2048 && decoded.height() <= 2048);

    fx.assert_untouched();
}
