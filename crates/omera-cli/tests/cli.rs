//! End-to-end tests for the M1 read-only CLI commands.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use omera_domain::{Container, ExtractedMetadata, ImageFile};
use omera_storage::{rusqlite::Connection, Database, SCHEMA_VERSION};
use serde_json::Value;
use tempfile::TempDir;

struct Fixture {
    dir: TempDir,
    data_dir: PathBuf,
    db_path: PathBuf,
    id_one: i64,
    id_nsfw: i64,
    id_three: i64,
}

fn image_file(folder_id: i64, path: &str, modified_at: i64, nsfw: bool) -> ImageFile {
    ImageFile {
        id: None,
        folder_id: Some(folder_id),
        path: path.to_string(),
        size_bytes: 120,
        modified_at,
        container: Container::Png,
        metadata: Some(ExtractedMetadata {
            prompt: Some(if nsfw {
                "nsfw secret".to_string()
            } else if path.contains("/two/") {
                "landscape study".to_string()
            } else {
                "programmer portrait".to_string()
            }),
            negative_prompt: Some("blurry".to_string()),
            parameters: Some("RAW PARAMS".to_string()),
            raw: Some("RAW WORKFLOW".to_string()),
            model_name: Some("sdxl".to_string()),
            sampler: Some("Euler a".to_string()),
            steps: Some(30),
            cfg_scale: Some(7.0),
            seed: Some("42".to_string()),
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
    let folder_one = db.add_folder("/lib/one").unwrap();
    let folder_two = db.add_folder("/lib/two").unwrap();
    let id_one = db
        .upsert_file(&image_file(folder_one.id, "/lib/one/avatar.png", 10, false))
        .unwrap();
    let id_nsfw = db
        .upsert_file(&image_file(folder_one.id, "/lib/one/secret.png", 20, true))
        .unwrap();
    let id_three = db
        .upsert_file(&image_file(folder_two.id, "/lib/two/avatar.png", 30, false))
        .unwrap();
    let tag = db.create_tag("portrait", Some("#fff")).unwrap();
    db.tag_file(id_one, tag.id).unwrap();
    let album = db.create_album("Refs", None).unwrap();
    db.add_file_to_album(album.id, id_one).unwrap();
    Fixture {
        dir,
        data_dir,
        db_path,
        id_one,
        id_nsfw,
        id_three,
    }
}

fn run_raw(data_dir: &Path, args: &[&str]) -> (i32, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_omera-cli"))
        .arg("--json")
        .arg("--data-dir")
        .arg(data_dir)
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
    let (code, value) = run_raw(&fx.data_dir, args);
    assert_eq!(code, 0, "unexpected failure: {value}");
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema_version"], 1);
    value["data"].clone()
}

fn run_error(fx: &Fixture, args: &[&str]) -> (i32, String) {
    let (code, value) = run_raw(&fx.data_dir, args);
    assert_eq!(value["ok"], false, "expected error envelope: {value}");
    assert_eq!(value["schema_version"], 1);
    (
        code,
        value["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    )
}

#[test]
fn info_lists_and_stats_report_identity_and_counts() {
    let fx = fixture();
    let info = run_ok(&fx, &["info"]);
    assert_eq!(info["schema_version"], SCHEMA_VERSION);
    assert_eq!(info["read_only"], true);
    assert_eq!(info["library_id"].as_str().unwrap().len(), 36);
    assert_eq!(info["counts"]["total"], 3);
    assert_eq!(info["counts"]["nsfw_total"], 1);
    assert_eq!(info["database_path"], fx.db_path.to_string_lossy().as_ref());
    assert_eq!(
        info["model_dirs"]["wd14"]["path"],
        fx.data_dir
            .join("models")
            .join("wd14")
            .to_string_lossy()
            .as_ref()
    );

    let folders = run_ok(&fx, &["folders"]);
    assert_eq!(folders["folders"].as_array().unwrap().len(), 2);
    for folder in folders["folders"].as_array().unwrap() {
        assert_eq!(folder["root_id"].as_str().unwrap().len(), 36);
    }
    assert_eq!(folders["folders"][0]["count"], 2);
    assert_eq!(folders["folders"][1]["count"], 1);

    let tags = run_ok(&fx, &["tags"]);
    assert_eq!(tags["tags"][0]["name"], "portrait");
    assert_eq!(tags["tags"][0]["count"], 1);

    let albums = run_ok(&fx, &["albums"]);
    assert_eq!(albums["albums"][0]["name"], "Refs");
    assert_eq!(albums["albums"][0]["count"], 1);

    let models = run_ok(&fx, &["models"]);
    assert_eq!(models["checkpoint_models"][0]["model_name"], "sdxl");
    assert_eq!(models["checkpoint_models"][0]["count"], 3);
    assert!(models["inference_models"].as_array().unwrap().is_empty());

    let stats = run_ok(&fx, &["stats", "--limit", "5"]);
    assert_eq!(stats["counts"]["total"], 3);
    assert_eq!(stats["missing_total"], 0);
    assert_eq!(stats["prompt_insights"]["total_analyzed"], 3);

    let libraries = run_ok(&fx, &["libraries", "list"]);
    assert_eq!(libraries["libraries"][0]["active"], true);
    assert_eq!(
        libraries["libraries"][0]["library_id"],
        info["library_id"].clone()
    );
    let _ = &fx.dir;
}

#[test]
fn search_defaults_exclude_nsfw_and_report_excluded_counts() {
    let fx = fixture();

    let default = run_ok(&fx, &["search"]);
    assert_eq!(default["total"], 2);
    assert_eq!(default["nsfw_excluded"], 1);
    assert_eq!(default["items"].as_array().unwrap().len(), 2);
    for item in default["items"].as_array().unwrap() {
        assert_eq!(item["is_nsfw"], false);
    }
    assert_eq!(default["items"][0]["id"], fx.id_three);

    let included = run_ok(&fx, &["search", "--include-nsfw"]);
    assert_eq!(included["total"], 3);
    assert_eq!(included["nsfw_excluded"], 0);

    let only_nsfw = run_ok(&fx, &["search", "--include-nsfw", "--nsfw"]);
    assert_eq!(only_nsfw["total"], 1);
    assert_eq!(only_nsfw["items"][0]["id"], fx.id_nsfw);

    let (code, error) = run_error(&fx, &["search", "--nsfw"]);
    assert_eq!((code, error.as_str()), (5, "nsfw_opt_in_required"));

    let rated = run_ok(&fx, &["search", "rating:>=8 model:sdxl programmer"]);
    assert_eq!(rated["total"], 1);
    assert_eq!(rated["items"][0]["id"], fx.id_one);

    let scoped = run_ok(&fx, &["search", "--folder", "2"]);
    assert_eq!(scoped["total"], 1);
    assert_eq!(scoped["items"][0]["id"], fx.id_three);

    let limited = run_ok(&fx, &["search", "--limit", "1"]);
    assert_eq!(limited["items"].as_array().unwrap().len(), 1);
    assert_eq!(limited["total"], 2);
    assert_eq!(limited["has_more"], true);
    let cursor = limited["next_cursor"].clone();
    assert!(cursor.is_object());
    let cursor_arg = serde_json::to_string(&cursor).unwrap();
    let page_two = run_ok(&fx, &["search", "--limit", "1", "--cursor", &cursor_arg]);
    assert_eq!(page_two["items"][0]["id"], fx.id_one);

    let (code, error) = run_error(&fx, &["search", "--limit", "201"]);
    assert_eq!((code, error.as_str()), (2, "payload_too_large"));
}

#[test]
fn show_and_resolve_expose_asset_identity_and_respect_raw() {
    let fx = fixture();
    let id_one = fx.id_one.to_string();
    let id_three = fx.id_three.to_string();

    let shown = run_ok(&fx, &["show", &id_one]);
    let file = &shown["files"][0];
    assert_eq!(file["id"], fx.id_one);
    assert_eq!(file["metadata"]["prompt"], "programmer portrait");
    assert!(file["metadata"]["parameters"].is_null());
    assert!(file["metadata"]["raw"].is_null());
    assert_eq!(file["asset_id"].as_str().unwrap().len(), 36);
    assert_eq!(file["library_id"].as_str().unwrap().len(), 36);
    assert_eq!(file["root_id"].as_str().unwrap().len(), 36);
    assert_eq!(file["relative_path"], "avatar.png");
    assert_eq!(file["content_sha256"], "hash-10");
    assert_eq!(file["availability"], "local");
    assert_eq!(file["storage_backend"], "local");

    let raw = run_ok(&fx, &["show", &id_one, "--raw"]);
    assert_eq!(raw["files"][0]["metadata"]["parameters"], "RAW PARAMS");
    assert_eq!(raw["files"][0]["metadata"]["raw"], "RAW WORKFLOW");

    let other = run_ok(&fx, &["show", &id_three]);
    assert_eq!(other["files"][0]["relative_path"], "avatar.png");
    assert_ne!(other["files"][0]["asset_id"], file["asset_id"]);
    assert_ne!(other["files"][0]["root_id"], file["root_id"]);

    let (code, error) = run_error(&fx, &["show", "999999"]);
    assert_eq!((code, error.as_str()), (3, "file_not_found"));

    let resolved = run_ok(&fx, &["resolve", &id_one]);
    assert_eq!(resolved["matches"][0]["id"], fx.id_one);
    assert_eq!(resolved["matches"][0]["relative_path"], "avatar.png");

    let by_path = run_ok(&fx, &["resolve", "/lib/one/avatar.png"]);
    assert_eq!(by_path["matches"].as_array().unwrap().len(), 1);
    assert_eq!(by_path["matches"][0]["id"], fx.id_one);

    let by_name = run_ok(&fx, &["resolve", "avatar.png"]);
    assert_eq!(by_name["matches"].as_array().unwrap().len(), 2);
}

#[test]
fn missing_old_new_schema_and_named_library_errors() {
    // Missing library: refused, and the CLI must not create the database.
    let empty = tempfile::tempdir().unwrap();
    let data_dir = empty.path().join("appdata");
    fs::create_dir_all(&data_dir).unwrap();
    let (code, value) = run_raw(&data_dir, &["info"]);
    assert_eq!(code, 5);
    assert_eq!(value["error"]["code"], "library_not_found");
    assert!(!data_dir.join("omera.db").exists());

    let fx = fixture();
    let (code, error) = run_error(&fx, &["--library", "huayuqi", "info"]);
    assert_eq!((code, error.as_str()), (5, "library_not_found"));

    // The active/default name resolves.
    let active = run_raw(&fx.data_dir, &["--library", "active", "info"]);
    assert_eq!(active.0, 0);

    // Older schema: refused without modifying user_version.
    let conn = Connection::open(&fx.db_path).unwrap();
    conn.pragma_update(None, "user_version", SCHEMA_VERSION - 1)
        .unwrap();
    drop(conn);
    let (code, error) = run_error(&fx, &["info"]);
    assert_eq!((code, error.as_str()), (5, "schema_upgrade_required"));
    let conn = Connection::open(&fx.db_path).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION - 1);
    conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    drop(conn);
    let (code, error) = run_error(&fx, &["info"]);
    assert_eq!((code, error.as_str()), (5, "schema_too_new"));
}

#[test]
fn usage_errors_use_exit_code_two_and_json_envelope() {
    let fx = fixture();
    let (code, error) = run_error(&fx, &["not-a-command"]);
    assert_eq!((code, error.as_str()), (2, "usage_error"));
    let (code, error) = run_error(&fx, &["search", "--unknown-flag"]);
    assert_eq!((code, error.as_str()), (2, "usage_error"));
    let (code, error) = run_error(&fx, &["show"]);
    assert_eq!((code, error.as_str()), (2, "usage_error"));
    let (code, error) = run_error(&fx, &["show", "abc"]);
    assert_eq!((code, error.as_str()), (2, "usage_error"));
}

#[test]
fn version_reports_the_workspace_version_in_text_and_json() {
    let output = Command::new(env!("CARGO_BIN_EXE_omera-cli"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        text.trim(),
        format!("omera-cli {}", env!("CARGO_PKG_VERSION"))
    );

    let output = Command::new(env!("CARGO_BIN_EXE_omera-cli"))
        .args(["--json", "--version"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["cli_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(value["data"]["app_version"], env!("CARGO_PKG_VERSION"));
}

#[cfg(target_os = "macos")]
fn run_without_data_dir(home: &Path, args: &[&str]) -> (i32, Value, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_omera-cli"))
        .env("HOME", home)
        .arg("--json")
        .args(args)
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let value = serde_json::from_str(&stdout)
        .unwrap_or_else(|error| panic!("non-JSON stdout ({error}): {stdout:?}; stderr: {stderr}"));
    (code, value, stderr)
}

#[cfg(target_os = "macos")]
fn make_library(data_dir: &Path, prompt: &str) -> String {
    fs::create_dir_all(data_dir).unwrap();
    let db = Database::connect(&data_dir.join("omera.db")).unwrap();
    let folder = db.add_folder("/lib/one").unwrap();
    let mut file = image_file(folder.id, "/lib/one/avatar.png", 10, false);
    file.metadata.as_mut().unwrap().prompt = Some(prompt.to_string());
    db.upsert_file(&file).unwrap();
    db.meta_get("library_id").unwrap().unwrap()
}

#[cfg(target_os = "macos")]
#[test]
fn macos_default_resolution_reaches_desktop_container_and_warns_on_ambiguous_libraries() {
    let home = tempfile::tempdir().unwrap();
    let standard = home
        .path()
        .join("Library/Application Support/com.berryuiki.omera");
    let container = home.path().join(
        "Library/Containers/com.berryuiki.omera/Data/Library/Application Support/com.berryuiki.omera",
    );

    // Container only: default resolves to the sandboxed desktop library.
    let container_id = make_library(&container, "desktop prompt");
    let (code, value, stderr) = run_without_data_dir(home.path(), &["info"]);
    assert_eq!(code, 0, "{value} stderr: {stderr}");
    assert_eq!(value["data"]["library_id"], container_id);
    assert_eq!(
        value["data"]["database_path"],
        container.join("omera.db").to_string_lossy().as_ref()
    );
    assert_eq!(value["data"]["data_dir_source"], "macos_container");
    assert_eq!(value["data"]["warnings"].as_array().unwrap().len(), 0);
    assert!(!stderr.contains("warning[library_resolution]"));

    // Both present: desktop library wins and an actionable warning is emitted.
    let standard_id = make_library(&standard, "standard prompt");
    assert_ne!(standard_id, container_id);
    let (code, value, stderr) = run_without_data_dir(home.path(), &["info"]);
    assert_eq!(code, 0, "{value} stderr: {stderr}");
    assert_eq!(value["data"]["library_id"], container_id);
    assert_eq!(value["data"]["data_dir_source"], "macos_container");
    let warnings = value["data"]["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    let warning = warnings[0].as_str().unwrap();
    assert!(warning.contains("multiple Omera libraries"), "{warning}");
    assert!(
        warning.contains(&standard.display().to_string()),
        "{warning}"
    );
    assert!(
        warning.contains(&container.display().to_string()),
        "{warning}"
    );
    assert!(stderr.contains("warning[library_resolution]"), "{stderr}");
    assert!(stderr.contains("multiple Omera libraries"), "{stderr}");
    assert!(!std::fs::read(standard.join("omera.db")).unwrap().is_empty());

    // libraries list reports the same resolution and warning.
    let (code, value, stderr) = run_without_data_dir(home.path(), &["libraries", "list"]);
    assert_eq!(code, 0, "{value} stderr: {stderr}");
    assert_eq!(value["data"]["data_dir_source"], "macos_container");
    assert_eq!(value["data"]["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(value["data"]["libraries"][0]["library_id"], container_id);

    // Explicit --data-dir preserves the standard selection without warnings.
    let (code, value, stderr) = run_without_data_dir(
        home.path(),
        &["--data-dir", standard.to_str().unwrap(), "info"],
    );
    assert_eq!(code, 0, "{value} stderr: {stderr}");
    assert_eq!(value["data"]["library_id"], standard_id);
    assert_eq!(value["data"]["data_dir_source"], "explicit");
    assert_eq!(value["data"]["warnings"].as_array().unwrap().len(), 0);
    assert!(!stderr.contains("warning[library_resolution]"));

    // Explicit --db preserves the selected database without auto-switching.
    let standard_db = standard.join("omera.db");
    let (code, value, stderr) = run_without_data_dir(
        home.path(),
        &["--db", standard_db.to_str().unwrap(), "info"],
    );
    assert_eq!(code, 0, "{value} stderr: {stderr}");
    assert_eq!(value["data"]["library_id"], standard_id);
    assert_eq!(value["data"]["warnings"].as_array().unwrap().len(), 0);
    assert!(!stderr.contains("warning[library_resolution]"));
}

#[cfg(target_os = "macos")]
#[test]
fn macos_default_resolution_keeps_standard_only_library_and_never_creates_databases() {
    let home = tempfile::tempdir().unwrap();
    let standard = home
        .path()
        .join("Library/Application Support/com.berryuiki.omera");
    let container = home.path().join(
        "Library/Containers/com.berryuiki.omera/Data/Library/Application Support/com.berryuiki.omera",
    );

    // Empty home: refused, no implicit database creation in either location.
    let (code, value, stderr) = run_without_data_dir(home.path(), &["info"]);
    assert_eq!(code, 5, "{value} stderr: {stderr}");
    assert_eq!(value["error"]["code"], "library_not_found");
    assert!(!standard.join("omera.db").exists());
    assert!(!container.join("omera.db").exists());

    // Standard-only library: used without warnings.
    let standard_id = make_library(&standard, "standard prompt");
    let (code, value, stderr) = run_without_data_dir(home.path(), &["info"]);
    assert_eq!(code, 0, "{value} stderr: {stderr}");
    assert_eq!(value["data"]["library_id"], standard_id);
    assert_eq!(value["data"]["data_dir_source"], "macos_standard");
    assert_eq!(value["data"]["warnings"].as_array().unwrap().len(), 0);
    assert!(!stderr.contains("warning[library_resolution]"));
    assert!(!container.exists());
}
