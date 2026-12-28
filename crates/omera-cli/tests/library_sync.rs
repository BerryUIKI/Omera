//! End-to-end tests for M6 (#512): multi-library registry, Git LFS awareness,
//! cross-device manifests and root path remapping.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use omera_domain::{Container, ImageFile};
use omera_storage::Database;
use serde_json::{json, Value};

const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89, 0, 0, 0, 10, b'I', b'D', b'A', b'T',
    0x78, 0x9C, b'c', 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0, 0, 0, 0,
    b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
];
const TINY_PNG_SIZE: u64 = 67;
const TINY_PNG_OID: &str = "ebf4f635a17d10d6eb46ba680b70142419aa3220f228001a036d311a22ee9d2a";

fn png_file(path: &Path) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, TINY_PNG).unwrap();
}

fn pointer_text(oid: &str, size: u64) -> String {
    format!("version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize {size}\n")
}

fn write_pointer(path: &Path, oid: &str, size: u64) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, pointer_text(oid, size)).unwrap();
}

fn install_lfs_object(repo_root: &Path, oid: &str, bytes: &[u8]) {
    let object = repo_root
        .join(".git")
        .join("lfs")
        .join("objects")
        .join(&oid[..2])
        .join(&oid[2..4])
        .join(oid);
    fs::create_dir_all(object.parent().unwrap()).unwrap();
    fs::write(object, bytes).unwrap();
}

fn insert_file(db: &Database, folder_id: i64, path: &str, prompt: &str) -> i64 {
    db.upsert_file(&ImageFile {
        id: None,
        folder_id: Some(folder_id),
        path: path.to_string(),
        size_bytes: 120,
        modified_at: 10,
        container: Container::Png,
        metadata: Some(omera_domain::ExtractedMetadata {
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
    })
    .unwrap()
}

fn run_cli_raw(data_dir: &Path, extra: &[&str], args: &[&str]) -> (i32, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_omera-cli"))
        .arg("--json")
        .arg("--data-dir")
        .arg(data_dir)
        .args(extra)
        .args(args)
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let value = serde_json::from_str(&stdout)
        .unwrap_or_else(|error| panic!("non-JSON stdout ({error}): {stdout:?}; stderr: {stderr}"));
    (code, value)
}

fn run_ok(data_dir: &Path, extra: &[&str], args: &[&str]) -> Value {
    let (code, value) = run_cli_raw(data_dir, extra, args);
    assert_eq!(code, 0, "unexpected failure for {args:?}: {value}");
    assert_eq!(value["ok"], true);
    value["data"].clone()
}

fn run_error(data_dir: &Path, extra: &[&str], args: &[&str]) -> (i32, String) {
    let (code, value) = run_cli_raw(data_dir, extra, args);
    assert_eq!(
        value["ok"], false,
        "expected error envelope for {args:?}: {value}"
    );
    (
        code,
        value["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    )
}

/// Canonicalized path comparison that also tolerates Windows 8.3 short names
/// (RUNNER~1) versus long names (runneradmin) returned by different APIs.
fn canonical_for_compare(path: &Path) -> PathBuf {
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical;
    }
    // A missing file (e.g. a path marked missing after remap) cannot be
    // canonicalized directly; canonicalize its parent so symlinked temp roots
    // (macOS /var -> /private/var) still compare equal.
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        if let Ok(canonical_parent) = fs::canonicalize(parent) {
            return canonical_parent.join(name);
        }
    }
    path.to_path_buf()
}

fn same_canonical(left: &Path, right: &Path) -> bool {
    let canon = |path: &Path| {
        canonical_for_compare(path)
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase()
    };
    canon(left) == canon(right)
}

fn create_library(data_dir: &Path) -> PathBuf {
    fs::create_dir_all(data_dir).unwrap();
    let db_path = data_dir.join("omera.db");
    Database::connect(&db_path).unwrap();
    db_path
}

#[test]
fn libraries_registry_add_list_switch_remove_and_resolution() {
    let temp = tempfile::tempdir().unwrap();
    let data_dir = temp.path().join("appdata");
    let active_db = create_library(&data_dir);
    let active_library_id;
    {
        let db = Database::connect(&active_db).unwrap();
        let folder = db.add_folder("/lib/active").unwrap();
        insert_file(&db, folder.id, "/lib/active/active.png", "alpha");
        active_library_id = db.meta_get("library_id").unwrap().unwrap();
    }

    let studio_dir = temp.path().join("vault");
    let studio_db = create_library(&studio_dir);
    let studio_library_id;
    {
        let db = Database::connect(&studio_db).unwrap();
        let folder = db.add_folder("/lib/studio").unwrap();
        insert_file(&db, folder.id, "/lib/studio/studio.png", "beta");
        studio_library_id = db.meta_get("library_id").unwrap().unwrap();
    }
    assert_ne!(active_library_id, studio_library_id);

    let info = run_ok(&data_dir, &[], &["info"]);
    assert_eq!(info["library_id"], active_library_id);

    // Additive registration accepts the directory containing omera.db.
    let studio_arg = studio_dir.to_string_lossy().to_string();
    let added = run_ok(&data_dir, &[], &["libraries", "add", "Studio", &studio_arg]);
    assert_eq!(added["added"], true);
    assert_eq!(added["library"]["name"], "Studio");
    assert_eq!(added["library"]["library_id"], studio_library_id);

    let listed = run_ok(&data_dir, &[], &["libraries", "list"]);
    let entries = listed["libraries"].as_array().unwrap();
    assert_eq!(entries[0]["name"], "active");
    assert_eq!(entries[0]["active"], true);
    let studio_entry = entries
        .iter()
        .find(|entry| entry["name"] == "Studio")
        .unwrap();
    assert_eq!(studio_entry["active"], false);
    assert_eq!(studio_entry["library_id"], studio_library_id);
    assert_eq!(studio_entry["exists"], true);

    let (code, error) = run_error(&data_dir, &[], &["libraries", "add", "studio", &studio_arg]);
    assert_eq!((code, error.as_str()), (4, "library_exists"));
    let (code, error) = run_error(&data_dir, &[], &["libraries", "add", "active", &studio_arg]);
    assert_eq!((code, error.as_str()), (1, "invalid_library"));

    // A registered library is resolvable by name or stored library id.
    let by_name = run_ok(&data_dir, &["--library", "Studio"], &["info"]);
    assert_eq!(by_name["library_id"], studio_library_id);
    assert!(
        same_canonical(
            Path::new(by_name["database_path"].as_str().unwrap()),
            &studio_db
        ),
        "{} vs {}",
        by_name["database_path"],
        studio_db.display()
    );
    let by_id = run_ok(&data_dir, &["--library", &studio_library_id], &["search"]);
    assert_eq!(by_id["total"], 1);
    assert_eq!(by_id["items"][0]["path"], "/lib/studio/studio.png");

    // Switching updates library-location.json for later commands.
    let switched = run_ok(&data_dir, &[], &["libraries", "switch", "Studio"]);
    assert_eq!(switched["switched"], true);
    assert_eq!(switched["active"]["library_id"], studio_library_id);
    let after_switch = run_ok(&data_dir, &[], &["info"]);
    assert_eq!(after_switch["library_id"], studio_library_id);
    let list_after = run_ok(&data_dir, &[], &["libraries", "list"]);
    let entries = list_after["libraries"].as_array().unwrap();
    assert_eq!(entries[0]["library_id"], studio_library_id);
    let studio_entry = entries
        .iter()
        .find(|entry| entry["name"] == "Studio")
        .unwrap();
    assert_eq!(studio_entry["active"], true);

    let (code, error) = run_error(&data_dir, &[], &["libraries", "switch", "missing"]);
    assert_eq!((code, error.as_str()), (3, "library_not_found"));

    // Removal is registry-only; the database stays intact.
    let removed = run_ok(&data_dir, &[], &["libraries", "remove", "Studio"]);
    assert_eq!(removed["removed"], true);
    assert_eq!(removed["data_deleted"], false);
    assert!(studio_db.is_file());
    let (code, error) = run_error(&data_dir, &["--library", "Studio"], &["info"]);
    assert_eq!((code, error.as_str()), (5, "library_not_found"));

    let (code, error) = run_error(
        &data_dir,
        &["--read-only"],
        &["libraries", "add", "Archive", &studio_arg],
    );
    assert_eq!((code, error.as_str()), (5, "read_only"));
}

#[test]
fn libraries_create_add_validate_slug_names_and_refuse_overwrites() {
    let temp = tempfile::tempdir().unwrap();
    let data_dir = temp.path().join("appdata");
    create_library(&data_dir);

    // Create a new library: the file is `<slug>.omera.db` and registered.
    let team_dir = temp.path().join("team-space");
    fs::create_dir_all(&team_dir).unwrap();
    let team_arg = team_dir.to_string_lossy().to_string();
    let created = run_ok(
        &data_dir,
        &[],
        &["libraries", "create", "My Team!", &team_arg],
    );
    assert_eq!(created["created"], true);
    assert_eq!(created["library"]["name"], "My Team!");
    let team_db = team_dir.join("my-team.omera.db");
    assert!(team_db.is_file());
    assert!(same_canonical(
        Path::new(created["library"]["database_path"].as_str().unwrap()),
        &team_db
    ));
    let team_id = created["library"]["library_id"]
        .as_str()
        .unwrap()
        .to_string();

    // The created library is directly usable and switchable.
    let info = run_ok(&data_dir, &["--library", "My Team!"], &["info"]);
    assert_eq!(info["library_id"], team_id);
    let switched = run_ok(&data_dir, &[], &["libraries", "switch", "My Team!"]);
    assert_eq!(switched["active"]["library_id"], team_id);

    // Creating again in the same folder never overwrites the existing file.
    let (code, error) = run_error(&data_dir, &[], &["libraries", "create", "Other", &team_arg]);
    assert_eq!((code, error.as_str()), (4, "library_exists"));
    assert!(!team_dir.join("other.omera.db").exists());
    let (code, error) = run_error(
        &data_dir,
        &[],
        &["libraries", "create", "active", &team_arg],
    );
    assert_eq!((code, error.as_str()), (1, "invalid_library"));

    // A legacy `omera.db` folder refuses a new library too.
    let legacy_dir = temp.path().join("legacy");
    fs::create_dir_all(&legacy_dir).unwrap();
    let legacy_db = legacy_dir.join("omera.db");
    Database::connect(&legacy_db).unwrap();
    let legacy_arg = legacy_dir.to_string_lossy().to_string();
    let (code, error) = run_error(
        &data_dir,
        &[],
        &["libraries", "create", "Legacy", &legacy_arg],
    );
    assert_eq!((code, error.as_str()), (4, "library_exists"));

    // `add` accepts the directory containing `<slug>.omera.db` and legacy omera.db.
    let added = run_ok(&data_dir, &[], &["libraries", "add", "Legacy", &legacy_arg]);
    assert_eq!(added["library"]["name"], "Legacy");
    // The same database (same library id) cannot be registered under a second name.
    let (code, error) = run_error(&data_dir, &[], &["libraries", "add", "Team2", &team_arg]);
    assert_eq!((code, error.as_str()), (4, "library_exists"));
    // A separate slug-named database registers by directory.
    let other_dir = temp.path().join("other-team");
    fs::create_dir_all(&other_dir).unwrap();
    Database::connect(&other_dir.join("other-team.omera.db")).unwrap();
    let other_arg = other_dir.to_string_lossy().to_string();
    let added_by_dir = run_ok(
        &data_dir,
        &[],
        &["libraries", "add", "OtherTeam", &other_arg],
    );
    assert!(added_by_dir["library"]["database_path"]
        .as_str()
        .unwrap()
        .ends_with("other-team.omera.db"));

    // Wrong file names and non-Omera SQLite files are refused.
    let foreign_dir = temp.path().join("foreign");
    fs::create_dir_all(&foreign_dir).unwrap();
    let foreign = foreign_dir.join("omera.db");
    omera_storage::rusqlite::Connection::open(&foreign)
        .unwrap()
        .execute_batch("CREATE TABLE notes (id INTEGER PRIMARY KEY);")
        .unwrap();
    let foreign_arg = foreign.to_string_lossy().to_string();
    let (code, error) = run_error(
        &data_dir,
        &[],
        &["libraries", "add", "Foreign", &foreign_arg],
    );
    assert_eq!((code, error.as_str()), (1, "invalid_library"));
    let wrong_dir = temp.path().join("wrong");
    fs::create_dir_all(&wrong_dir).unwrap();
    let wrong = wrong_dir.join("studio.db");
    Database::connect(&wrong).unwrap();
    let wrong_arg = wrong.to_string_lossy().to_string();
    let (code, error) = run_error(&data_dir, &[], &["libraries", "add", "Wrong", &wrong_arg]);
    assert_eq!((code, error.as_str()), (1, "invalid_path"));

    // An empty directory is reported as missing, not created.
    let empty_dir = temp.path().join("empty");
    fs::create_dir_all(&empty_dir).unwrap();
    let empty_arg = empty_dir.to_string_lossy().to_string();
    let (code, error) = run_error(&data_dir, &[], &["libraries", "add", "Empty", &empty_arg]);
    assert_eq!((code, error.as_str()), (5, "library_not_found"));
    assert!(fs::read_dir(&empty_dir).unwrap().next().is_none());

    // Read-only refuses creation before touching the filesystem.
    let ro_dir = temp.path().join("readonly-create");
    fs::create_dir_all(&ro_dir).unwrap();
    let ro_arg = ro_dir.to_string_lossy().to_string();
    let (code, error) = run_error(
        &data_dir,
        &["--read-only"],
        &["libraries", "create", "Ro", &ro_arg],
    );
    assert_eq!((code, error.as_str()), (5, "read_only"));
    assert!(fs::read_dir(&ro_dir).unwrap().next().is_none());
}

#[test]
fn git_lfs_pointers_scan_as_remote_only_fetch_locally_and_import_rejects_pointers() {
    let temp = tempfile::tempdir().unwrap();
    let data_dir = temp.path().join("appdata");
    create_library(&data_dir);

    let repo = temp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    install_lfs_object(&repo, TINY_PNG_OID, TINY_PNG);
    let art_path = repo.join("art.png");
    write_pointer(&art_path, TINY_PNG_OID, TINY_PNG_SIZE);
    let missing_oid = "a".repeat(64);
    write_pointer(&repo.join("missing.png"), &missing_oid, 5);

    let repo_arg = repo.to_string_lossy().to_string();
    let folder = run_ok(
        &data_dir,
        &[],
        &["folders", "add", &repo_arg, "--mode", "link"],
    );
    let root_id = folder["root_id"].as_str().unwrap().to_string();
    let scanned = run_ok(&data_dir, &[], &["scan"]);
    assert_eq!(scanned["job"]["state"], "succeeded");
    assert_eq!(scanned["job"]["result"]["folders"][0]["found"], 2);

    let search = run_ok(&data_dir, &[], &["search"]);
    assert_eq!(search["total"], 2);
    let items = search["items"].as_array().unwrap();
    let art = items
        .iter()
        .find(|item| item["path"].as_str().unwrap().ends_with("art.png"))
        .unwrap();
    let art_id = art["id"].as_i64().unwrap();
    let missing = items
        .iter()
        .find(|item| item["path"].as_str().unwrap().ends_with("missing.png"))
        .unwrap();
    let missing_id = missing["id"].as_i64().unwrap();

    // The pointer is indexed as remote-only identity, not parsed as an image.
    assert_eq!(art["root_id"], root_id);
    assert_eq!(art["relative_path"], "art.png");
    assert_eq!(art["availability"], "remote_only");
    assert_eq!(art["storage_backend"], "git_lfs");
    assert_eq!(art["content_sha256"], TINY_PNG_OID);
    assert_eq!(art["remote_size_bytes"], TINY_PNG_SIZE as i64);
    assert!(art["metadata"].is_null());

    let availability = run_ok(
        &data_dir,
        &[],
        &["assets", "availability", &art_id.to_string()],
    );
    let entry = &availability["assets"][0];
    assert_eq!(entry["availability"], "remote_only");
    assert_eq!(entry["storage_backend"], "git_lfs");
    assert_eq!(entry["is_lfs_pointer"], true);
    assert_eq!(entry["exists_on_disk"], true);
    assert_eq!(entry["pointer_oid"], TINY_PNG_OID);
    assert_eq!(entry["pointer_size_bytes"], TINY_PNG_SIZE);
    assert_eq!(entry["content_sha256"], TINY_PNG_OID);

    // Explicit fetch materializes the object from .git/lfs/objects and verifies it.
    let fetched = run_ok(&data_dir, &[], &["assets", "fetch", &art_id.to_string()]);
    assert_eq!(fetched["fetched"], 1);
    assert_eq!(fetched["failed"], 0);
    assert_eq!(fetched["items"][0]["status"], "fetched");
    assert_eq!(fetch(&art_path)[..], TINY_PNG[..]);
    let shown = run_ok(&data_dir, &[], &["show", &art_id.to_string(), "--raw"]);
    let file = &shown["files"][0];
    assert_eq!(file["availability"], "local");
    assert_eq!(file["storage_backend"], "local");
    assert_eq!(file["content_sha256"], TINY_PNG_OID);
    assert_eq!(file["size_bytes"], TINY_PNG_SIZE);
    assert!(file["remote_size_bytes"].is_null());
    assert_eq!(file["container"], "Png");

    let local_availability = run_ok(
        &data_dir,
        &[],
        &["assets", "availability", &art_id.to_string()],
    );
    let entry = &local_availability["assets"][0];
    assert_eq!(entry["availability"], "local");
    assert_eq!(entry["storage_backend"], "local");
    assert_eq!(entry["is_lfs_pointer"], false);
    assert!(entry["pointer_oid"].is_null());

    let again = run_ok(&data_dir, &[], &["assets", "fetch", &art_id.to_string()]);
    assert_eq!(again["already_local"], 1);
    assert_eq!(again["fetched"], 0);

    // A pointer without a local object and without a usable git remote fails
    // cleanly and leaves the pointer untouched.
    let failed = run_ok(
        &data_dir,
        &[],
        &["assets", "fetch", &missing_id.to_string()],
    );
    assert_eq!(failed["failed"], 1);
    assert_eq!(failed["items"][0]["status"], "failed");
    assert!(failed["items"][0]["error"]["code"].is_string());
    assert_eq!(
        fs::read_to_string(repo.join("missing.png")).unwrap(),
        pointer_text(&missing_oid, 5)
    );
    let still_remote = run_ok(
        &data_dir,
        &[],
        &["assets", "availability", &missing_id.to_string()],
    );
    assert_eq!(still_remote["assets"][0]["availability"], "remote_only");

    let (code, error) = run_error(
        &data_dir,
        &["--read-only"],
        &["assets", "fetch", &art_id.to_string()],
    );
    assert_eq!((code, error.as_str()), (5, "read_only"));

    // Managed import refuses an undownloaded pointer instead of copying or
    // parsing it as an image.
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    let vault_arg = vault.to_string_lossy().to_string();
    let managed = run_ok(
        &data_dir,
        &[],
        &["folders", "add", &vault_arg, "--mode", "managed"],
    );
    let folder_id = managed["folder"]["id"].as_i64().unwrap();
    let drop_file = temp.path().join("drop.png");
    write_pointer(&drop_file, TINY_PNG_OID, TINY_PNG_SIZE);
    let drop_arg = drop_file.to_string_lossy().to_string();
    let plan = run_ok(
        &data_dir,
        &[],
        &["import", &drop_arg, "--folder", &folder_id.to_string()],
    );
    let plan_id = plan["plan_id"].as_str().unwrap().to_string();
    let imported = run_ok(
        &data_dir,
        &[],
        &[
            "import",
            &drop_arg,
            "--folder",
            &folder_id.to_string(),
            "--plan",
            &plan_id,
        ],
    );
    assert_eq!(imported["succeeded"], 0);
    assert_eq!(imported["failed"], 1);
    assert_eq!(imported["items"][0]["status"], "failed");
    assert!(imported["items"][0]["error"]
        .as_str()
        .unwrap()
        .contains("Git LFS pointer"));
    assert!(!vault.join("drop.png").exists());
}

fn fetch(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap()
}

#[test]
fn folders_remap_rebinds_root_and_updates_file_paths_and_availability() {
    let temp = tempfile::tempdir().unwrap();
    let data_dir = temp.path().join("appdata");
    create_library(&data_dir);

    let root_a = temp.path().join("mount-a");
    png_file(&root_a.join("sub").join("a.png"));
    png_file(&root_a.join("gone.png"));
    let folder = run_ok(
        &data_dir,
        &[],
        &[
            "folders",
            "add",
            &root_a.to_string_lossy(),
            "--mode",
            "link",
        ],
    );
    let root_id = folder["root_id"].as_str().unwrap().to_string();
    run_ok(&data_dir, &[], &["scan"]);
    let search = run_ok(&data_dir, &[], &["search"]);
    let items = search["items"].as_array().unwrap();
    let a_id = items
        .iter()
        .find(|item| item["path"].as_str().unwrap().ends_with("a.png"))
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let gone_id = items
        .iter()
        .find(|item| item["path"].as_str().unwrap().ends_with("gone.png"))
        .unwrap()["id"]
        .as_i64()
        .unwrap();

    // Simulate the same relative root on another device/mount.
    let root_b = temp.path().join("mount-b");
    png_file(&root_b.join("sub").join("a.png"));
    let remapped = run_ok(
        &data_dir,
        &[],
        &["folders", "remap", &root_id, &root_b.to_string_lossy()],
    );
    assert_eq!(remapped["root_id"], root_id);
    assert_eq!(remapped["files_total"], 2);
    assert_eq!(remapped["files_remapped"], 2);
    assert_eq!(remapped["files_present"], 1);
    assert_eq!(remapped["files_missing"], 1);

    let shown = run_ok(&data_dir, &[], &["show", &a_id.to_string()]);
    let file = &shown["files"][0];
    assert_eq!(file["relative_path"], "sub/a.png");
    assert_eq!(file["root_id"], root_id);
    assert_eq!(file["availability"], "local");
    let new_path = PathBuf::from(file["path"].as_str().unwrap());
    assert!(same_canonical(&new_path, &root_b.join("sub").join("a.png")));
    assert!(new_path.is_file());

    let missing = run_ok(&data_dir, &[], &["show", &gone_id.to_string()]);
    let file = &missing["files"][0];
    assert_eq!(file["availability"], "missing");
    assert!(same_canonical(
        Path::new(file["path"].as_str().unwrap()),
        &root_b.join("gone.png")
    ));

    let (code, error) = run_error(
        &data_dir,
        &[],
        &[
            "folders",
            "remap",
            "unknown-root",
            &root_b.to_string_lossy(),
        ],
    );
    assert_eq!((code, error.as_str()), (3, "root_not_found"));
}

#[test]
fn portable_manifest_resolves_assets_across_devices_and_disambiguates_roots() {
    let temp = tempfile::tempdir().unwrap();
    let data_a = temp.path().join("device-a");
    let data_a_app = data_a.join("appdata");
    create_library(&data_a_app);
    let root_a1 = data_a.join("assets-one");
    let root_a2 = data_a.join("assets-two");
    png_file(&root_a1.join("avatar.png"));
    png_file(&root_a2.join("avatar.png"));
    run_ok(
        &data_a_app,
        &[],
        &[
            "folders",
            "add",
            &root_a1.to_string_lossy(),
            "--mode",
            "link",
        ],
    );
    run_ok(
        &data_a_app,
        &[],
        &[
            "folders",
            "add",
            &root_a2.to_string_lossy(),
            "--mode",
            "link",
        ],
    );
    run_ok(&data_a_app, &[], &["scan"]);

    let original = run_ok(&data_a_app, &[], &["search"]);
    let original_items = original["items"].as_array().unwrap();
    assert_eq!(original_items.len(), 2);
    let mut original_assets: Vec<(String, String)> = original_items
        .iter()
        .map(|item| {
            (
                item["asset_id"].as_str().unwrap().to_string(),
                item["root_id"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    original_assets.sort();
    assert_ne!(original_assets[0].1, original_assets[1].1);
    assert!(original_items
        .iter()
        .all(|item| item["relative_path"] == "avatar.png"));

    let manifest_path = data_a.join("library-manifest.json");
    let exported = run_ok(
        &data_a_app,
        &[],
        &[
            "libraries",
            "export-manifest",
            "--out",
            &manifest_path.to_string_lossy(),
        ],
    );
    assert_eq!(exported["manifest_version"], 1);
    assert_eq!(exported["root_count"], 2);
    assert_eq!(exported["asset_count"], 2);
    let (code, error) = run_error(
        &data_a_app,
        &[],
        &[
            "libraries",
            "export-manifest",
            "--out",
            &manifest_path.to_string_lossy(),
        ],
    );
    assert_eq!((code, error.as_str()), (4, "destination_exists"));
    let manifest_json: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    assert_eq!(manifest_json["kind"], "omera.library.manifest");
    let library_id = manifest_json["library_id"].as_str().unwrap().to_string();
    let manifest_assets = manifest_json["assets"].as_array().unwrap();
    assert_eq!(manifest_assets.len(), 2);
    let mut manifest_pairs: Vec<(String, String)> = manifest_assets
        .iter()
        .map(|asset| {
            (
                asset["asset_id"].as_str().unwrap().to_string(),
                asset["root_id"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    manifest_pairs.sort();
    assert_eq!(manifest_pairs, original_assets);
    assert!(manifest_assets
        .iter()
        .all(|asset| asset["relative_path"] == "avatar.png"
            && asset["storage_backend"] == "local"
            && asset["availability"] == "local"));
    let manifest_roots: Vec<String> = manifest_json["roots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|root| root["root_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(manifest_roots.len(), 2);
    assert!(manifest_roots.contains(&original_assets[0].1));
    assert!(manifest_roots.contains(&original_assets[1].1));

    // A fresh device has a different library id until adopted.
    let data_b = temp.path().join("device-b");
    let data_b_app = data_b.join("appdata");
    create_library(&data_b_app);
    let root_b1 = data_b.join("b-one");
    let root_b2 = data_b.join("b-two");
    png_file(&root_b1.join("avatar.png"));
    png_file(&root_b2.join("avatar.png"));
    let map1 = format!("{}={}", original_assets[0].1, root_b1.to_string_lossy());
    let map2 = format!("{}={}", original_assets[1].1, root_b2.to_string_lossy());
    let manifest_arg = manifest_path.to_string_lossy().to_string();

    let (code, error) = run_error(
        &data_b_app,
        &[],
        &[
            "libraries",
            "import-manifest",
            &manifest_arg,
            "--map",
            &map1,
            "--map",
            &map2,
        ],
    );
    assert_eq!((code, error.as_str()), (4, "manifest_library_mismatch"));

    let dry = run_ok(
        &data_b_app,
        &[],
        &[
            "libraries",
            "import-manifest",
            &manifest_arg,
            "--map",
            &map1,
            "--map",
            &map2,
            "--adopt-library-id",
            "--dry-run",
        ],
    );
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["would_index"], 2);
    assert_eq!(dry["indexed"], 0);
    assert_eq!(dry["unmatched"], 0);
    assert_eq!(dry["conflicts"], 0);
    {
        let db = Database::open_read_only(&data_b_app.join("omera.db")).unwrap();
        // Dry-run did not adopt the manifest id or create folders/files.
        assert_ne!(db.meta_get("library_id").unwrap().unwrap(), library_id);
        assert!(db.list_folders().unwrap().is_empty());
    }

    let applied = run_ok(
        &data_b_app,
        &[],
        &[
            "libraries",
            "import-manifest",
            &manifest_arg,
            "--map",
            &map1,
            "--map",
            &map2,
            "--adopt-library-id",
        ],
    );
    assert_eq!(applied["indexed"], 2);
    assert_eq!(applied["unmatched"], 0);
    assert_eq!(applied["conflicts"], 0);
    let device_b_search = run_ok(&data_b_app, &[], &["search"]);
    let device_b_items = device_b_search["items"].as_array().unwrap();
    assert_eq!(device_b_items.len(), 2);
    let mut device_b_pairs: Vec<(String, String)> = device_b_items
        .iter()
        .map(|item| {
            (
                item["asset_id"].as_str().unwrap().to_string(),
                item["root_id"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    device_b_pairs.sort();
    assert_eq!(device_b_pairs, original_assets);
    assert!(device_b_items
        .iter()
        .all(|item| item["relative_path"] == "avatar.png"
            && item["availability"] == "local"
            && item["storage_backend"] == "local"));
    let info_b = run_ok(&data_b_app, &[], &["info"]);
    assert_eq!(info_b["library_id"], library_id);

    let again = run_ok(
        &data_b_app,
        &[],
        &["libraries", "import-manifest", &manifest_arg],
    );
    assert_eq!(again["matched"], 2);
    assert_eq!(again["indexed"], 0);
    assert_eq!(again["linked"], 0);
    assert_eq!(again["unmatched"], 0);

    // Existing local rows with a different asset id are linked to the manifest
    // identity after a root remap; an unmapped root stays an unmatched report.
    let data_c = temp.path().join("device-c");
    let data_c_app = data_c.join("appdata");
    let device_c_db = create_library(&data_c_app);
    let root_c1_old = data_c.join("c-one-old");
    png_file(&root_c1_old.join("avatar.png"));
    let root_c1_new = data_c.join("c-one-new");
    png_file(&root_c1_new.join("avatar.png"));
    let first_root_id = original_assets[0].1.clone();
    {
        let db = Database::connect(&device_c_db).unwrap();
        db.meta_set("library_id", &library_id).unwrap();
        let folder = db
            .add_folder_with_root_id(&root_c1_old.to_string_lossy(), "link", &first_root_id)
            .unwrap();
        insert_file(
            &db,
            folder.id,
            &root_c1_old.join("avatar.png").to_string_lossy(),
            "existing",
        );
    }
    let mapping = format!("{}={}", first_root_id, root_c1_new.to_string_lossy());
    let linked = run_ok(
        &data_c_app,
        &[],
        &[
            "libraries",
            "import-manifest",
            &manifest_arg,
            "--map",
            &mapping,
        ],
    );
    assert_eq!(linked["linked"], 1);
    assert_eq!(linked["unmatched"], 1);
    assert_eq!(linked["conflicts"], 0);
    assert!(linked["roots"]
        .as_array()
        .unwrap()
        .iter()
        .any(|root| root["root_id"] == first_root_id && root["status"] == "remapped"));
    let linked_item = linked["assets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|asset| asset["status"] == "linked")
        .unwrap();
    let desired_asset_id = linked_item["asset_id"].as_str().unwrap().to_string();
    let previous_asset_id = linked_item["previous_asset_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(desired_asset_id, previous_asset_id);
    {
        let db = Database::open_read_only(&device_c_db).unwrap();
        let file = db.get_file_by_asset_id(&desired_asset_id).unwrap().unwrap();
        let expected_path = root_c1_new.join("avatar.png");
        assert!(
            same_canonical(Path::new(&file.path), &expected_path),
            "{} vs {}",
            file.path,
            expected_path.display()
        );
        assert!(linked["assets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|asset| asset["status"] == "unmatched" && asset["reason"] == "root_unmapped"));
    }
}

#[test]
fn portable_manifest_carries_curation_and_restores_it_idempotently() {
    let temp = tempfile::tempdir().unwrap();
    let data_a = temp.path().join("device-a");
    let data_a_app = data_a.join("appdata");
    let db_a_path = create_library(&data_a_app);
    let root_a = data_a.join("library");
    let one_path = root_a.join("one.png");
    let two_path = root_a.join("two.png");
    png_file(&one_path);
    png_file(&two_path);
    let (root_id, one_asset, two_asset);
    {
        let db = Database::connect(&db_a_path).unwrap();
        let folder = db.add_folder(&root_a.to_string_lossy()).unwrap();
        let one_id = insert_file(&db, folder.id, &one_path.to_string_lossy(), "one");
        let two_id = insert_file(&db, folder.id, &two_path.to_string_lossy(), "two");
        let tag = db.create_tag("portrait", Some("#3b82f6")).unwrap();
        let second_tag = db.create_tag("wip", None).unwrap();
        db.tag_file(one_id, tag.id).unwrap();
        db.tag_file(one_id, second_tag.id).unwrap();
        db.tag_file(two_id, second_tag.id).unwrap();
        let album = db.create_album("Refs", Some("reference set")).unwrap();
        db.add_file_to_album(album.id, one_id).unwrap();
        db.set_file_rating(one_id, Some(8)).unwrap();
        db.set_file_favorite(one_id, true).unwrap();
        db.set_file_nsfw(two_id, true).unwrap();
        db.set_file_notes(one_id, Some("line one\nline two"))
            .unwrap();
        db.stack_images(&[one_id, two_id], Some("stack-1")).unwrap();
        db.add_folder_tag(folder.id, tag.id).unwrap();
        db.set_folder_inherit_tags(folder.id, true).unwrap();
        let identities = db.file_asset_identities(&[one_id, two_id]).unwrap();
        root_id = identities[&one_id].root_id.clone().unwrap();
        one_asset = identities[&one_id].asset_id.clone().unwrap();
        two_asset = identities[&two_id].asset_id.clone().unwrap();
    }

    let manifest_path = data_a.join("curation-manifest.json");
    let exported = run_ok(
        &data_a_app,
        &[],
        &[
            "libraries",
            "export-manifest",
            "--out",
            &manifest_path.to_string_lossy(),
        ],
    );
    assert_eq!(exported["tag_count"], 2);
    assert_eq!(exported["album_count"], 1);
    assert_eq!(exported["curation_count"], 2);
    assert_eq!(exported["folder_tag_count"], 1);
    let manifest_json: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    let tags = manifest_json["tags"].as_array().unwrap();
    assert!(tags
        .iter()
        .any(|tag| tag["name"] == "portrait" && tag["color"] == "#3b82f6"));
    assert!(tags
        .iter()
        .any(|tag| tag["name"] == "wip" && tag["color"].is_null()));
    assert_eq!(manifest_json["albums"][0]["name"], "Refs");
    assert_eq!(manifest_json["albums"][0]["description"], "reference set");
    let curation = manifest_json["curation"].as_array().unwrap();
    let one_row = curation
        .iter()
        .find(|row| row["asset_id"] == one_asset)
        .unwrap();
    assert_eq!(one_row["rating"], 8);
    assert_eq!(one_row["favorite"], true);
    assert_eq!(one_row["nsfw"], false);
    assert_eq!(one_row["notes"], "line one\nline two");
    assert_eq!(one_row["stack_id"], "stack-1");
    assert_eq!(one_row["stack_order"], 0);
    let one_tags: Vec<&str> = one_row["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tag| tag.as_str().unwrap())
        .collect();
    assert_eq!(one_tags, vec!["portrait", "wip"]);
    assert_eq!(one_row["albums"][0], "Refs");
    let two_row = curation
        .iter()
        .find(|row| row["asset_id"] == two_asset)
        .unwrap();
    assert_eq!(two_row["nsfw"], true);
    assert_eq!(two_row["favorite"], false);
    assert_eq!(two_row["stack_order"], 1);
    assert_eq!(manifest_json["folder_tags"][0]["root_id"], root_id);
    assert_eq!(manifest_json["folder_tags"][0]["inherit_tags"], true);
    assert_eq!(manifest_json["folder_tags"][0]["tags"][0], "portrait");

    // A fresh device rebuilds the same assets from mapped roots, then restores
    // curation keyed by asset_id.
    let data_b = temp.path().join("device-b");
    let data_b_app = data_b.join("appdata");
    let db_b_path = create_library(&data_b_app);
    let root_b = data_b.join("library");
    png_file(&root_b.join("one.png"));
    png_file(&root_b.join("two.png"));
    let manifest_arg = manifest_path.to_string_lossy().to_string();
    let mapping = format!("{}={}", root_id, root_b.to_string_lossy());

    let dry = run_ok(
        &data_b_app,
        &[],
        &[
            "libraries",
            "import-manifest",
            &manifest_arg,
            "--map",
            &mapping,
            "--adopt-library-id",
            "--dry-run",
        ],
    );
    assert_eq!(dry["would_index"], 2);
    assert_eq!(dry["tags_created"], 2);
    assert_eq!(dry["albums_created"], 1);
    assert_eq!(dry["curation_imported"], 2);
    assert_eq!(dry["folder_tags_imported"], 1);
    assert_eq!(dry["stacks_imported"], 1);
    {
        let db = Database::open_read_only(&db_b_path).unwrap();
        assert!(db.list_tags().unwrap().is_empty());
        assert!(db.list_albums().unwrap().is_empty());
    }

    let applied = run_ok(
        &data_b_app,
        &[],
        &[
            "libraries",
            "import-manifest",
            &manifest_arg,
            "--map",
            &mapping,
            "--adopt-library-id",
        ],
    );
    assert_eq!(applied["indexed"], 2);
    assert_eq!(applied["tags_created"], 2);
    assert_eq!(applied["albums_created"], 1);
    assert_eq!(applied["curation_imported"], 2);
    assert_eq!(applied["curation_skipped"], 0);
    assert_eq!(applied["folder_tags_imported"], 1);
    assert_eq!(applied["stacks_imported"], 1);
    {
        let db = Database::open_read_only(&db_b_path).unwrap();
        let tags = db.list_tags().unwrap();
        assert_eq!(tags.len(), 2);
        assert_eq!(
            tags.iter()
                .find(|tag| tag.name == "portrait")
                .unwrap()
                .color
                .as_deref(),
            Some("#3b82f6")
        );
        let albums = db.list_albums().unwrap();
        assert_eq!(albums.len(), 1);
        assert_eq!(albums[0].description.as_deref(), Some("reference set"));
        let one = db.get_file_by_asset_id(&one_asset).unwrap().unwrap();
        let two = db.get_file_by_asset_id(&two_asset).unwrap().unwrap();
        assert_eq!(one.rating, Some(8));
        assert!(one.is_favorite);
        assert!(!one.is_nsfw);
        assert_eq!(one.notes.as_deref(), Some("line one\nline two"));
        assert_eq!(one.stack_id.as_deref(), Some("stack-1"));
        assert_eq!(one.stack_order, 0);
        assert_eq!(two.stack_id.as_deref(), Some("stack-1"));
        assert_eq!(two.stack_order, 1);
        assert!(two.is_nsfw);
        let one_tag_names: Vec<String> = db
            .get_file_tags(one.id.unwrap())
            .unwrap()
            .into_iter()
            .map(|tag| tag.name)
            .collect();
        assert_eq!(
            one_tag_names,
            vec!["portrait".to_string(), "wip".to_string()]
        );
        let album_files = db.list_album_files(albums[0].id).unwrap();
        assert_eq!(album_files.len(), 1);
        assert_eq!(album_files[0].id, one.id);
        let folder = db.list_folders().unwrap().into_iter().next().unwrap();
        assert!(folder.inherit_tags);
        assert_eq!(db.list_folder_tags(folder.id).unwrap().len(), 1);
    }

    // Re-importing the same manifest never duplicates tags, albums or members.
    let again = run_ok(
        &data_b_app,
        &[],
        &["libraries", "import-manifest", &manifest_arg],
    );
    assert_eq!(again["matched"], 2);
    assert_eq!(again["tags_created"], 0);
    assert_eq!(again["tags_existing"], 2);
    assert_eq!(again["albums_created"], 0);
    assert_eq!(again["albums_existing"], 1);
    {
        let db = Database::open_read_only(&db_b_path).unwrap();
        assert_eq!(db.list_tags().unwrap().len(), 2);
        assert_eq!(db.list_albums().unwrap().len(), 1);
        let one = db.get_file_by_asset_id(&one_asset).unwrap().unwrap();
        assert_eq!(db.get_file_tags(one.id.unwrap()).unwrap().len(), 2);
        let album = db.list_albums().unwrap().into_iter().next().unwrap();
        assert_eq!(db.list_album_files(album.id).unwrap().len(), 1);
    }
}

#[test]
fn a_pre_curation_manifest_still_imports() {
    let temp = tempfile::tempdir().unwrap();
    let data_dir = temp.path().join("appdata");
    let db_path = create_library(&data_dir);
    let root = temp.path().join("library");
    png_file(&root.join("legacy.png"));
    let root_id;
    let asset_id;
    {
        let db = Database::connect(&db_path).unwrap();
        let folder = db.add_folder(&root.to_string_lossy()).unwrap();
        let id = insert_file(
            &db,
            folder.id,
            &root.join("legacy.png").to_string_lossy(),
            "legacy",
        );
        let identity = db
            .file_asset_identities(&[id])
            .unwrap()
            .remove(&id)
            .unwrap();
        root_id = identity.root_id.unwrap();
        asset_id = identity.asset_id.unwrap();
    }
    // A manifest written before curation fields existed: no tags, albums,
    // curation or folder_tags keys.
    let library_id = {
        let db = Database::open_read_only(&db_path).unwrap();
        db.meta_get("library_id").unwrap().unwrap()
    };
    let legacy = json!({
        "manifest_version": 1,
        "kind": "omera.library.manifest",
        "library_id": library_id,
        "roots": [{ "root_id": root_id, "name": "library", "local_path": root.to_string_lossy() }],
        "assets": [{
            "asset_id": asset_id,
            "library_id": library_id,
            "root_id": root_id,
            "relative_path": "legacy.png",
            "container": "png",
            "availability": "local",
            "storage_backend": "local"
        }]
    });
    let manifest_path = temp.path().join("legacy-manifest.json");
    fs::write(&manifest_path, serde_json::to_vec_pretty(&legacy).unwrap()).unwrap();
    let imported = run_ok(
        &data_dir,
        &[],
        &[
            "libraries",
            "import-manifest",
            &manifest_path.to_string_lossy(),
        ],
    );
    assert_eq!(imported["matched"], 1);
    assert_eq!(imported["tags_created"], 0);
    assert_eq!(imported["albums_created"], 0);
    assert_eq!(imported["curation_imported"], 0);
    assert_eq!(imported["folder_tags_imported"], 0);
    assert_eq!(imported["stacks_imported"], 0);
    let db = Database::open_read_only(&db_path).unwrap();
    assert!(db.get_file_by_asset_id(&asset_id).unwrap().is_some());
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
fn mcp_allowed_libraries_scope_tools_jobs_and_availability_and_fetch_assets() {
    let temp = tempfile::tempdir().unwrap();
    let data_dir = temp.path().join("appdata");
    let active_db = create_library(&data_dir);
    {
        let db = Database::connect(&active_db).unwrap();
        let folder = db.add_folder("/lib/active").unwrap();
        insert_file(&db, folder.id, "/lib/active/active.png", "alpha");
    }

    let studio_dir = temp.path().join("studio");
    let studio_db = create_library(&studio_dir);
    let repo = temp.path().join("studio-repo");
    fs::create_dir_all(&repo).unwrap();
    install_lfs_object(&repo, TINY_PNG_OID, TINY_PNG);
    let art_path = repo.join("art.png");
    write_pointer(&art_path, TINY_PNG_OID, TINY_PNG_SIZE);
    {
        let db = Database::connect(&studio_db).unwrap();
        db.add_folder(&repo.to_string_lossy()).unwrap();
    }
    let studio_arg = studio_dir.to_string_lossy().to_string();
    run_ok(&data_dir, &[], &["libraries", "add", "Studio", &studio_arg]);

    // The selected library handle reaches scan jobs too.
    let scanned = run_ok(&data_dir, &["--library", "Studio"], &["scan"]);
    let scan_job_id = scanned["job"]["id"].as_str().unwrap().to_string();
    let studio_search = run_ok(&data_dir, &["--library", "Studio"], &["search"]);
    let art_id = studio_search["items"][0]["id"].as_i64().unwrap();

    let base_lines = |extra: Vec<String>| -> Vec<String> {
        let mut lines = vec![
            request_line(
                1,
                "initialize",
                json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": { "name": "omera-test", "version": "1" }
                }),
            ),
            request_line(2, "tools/list", json!({})),
        ];
        lines.extend(extra);
        lines
    };

    // Read-only server allowed to serve both the active library and Studio.
    let lines = base_lines(vec![
        tool_line(3, "search_files", json!({ "library": "active" })),
        tool_line(4, "search_files", json!({ "library": "Studio" })),
        tool_line(5, "search_files", json!({ "library": "Other" })),
        tool_line(6, "library_info", json!({ "library": "Studio" })),
        tool_line(
            7,
            "get_asset_availability",
            json!({ "library": "Studio", "file_ids": [art_id] }),
        ),
        tool_line(
            8,
            "fetch_assets",
            json!({ "library": "Studio", "file_ids": [art_id] }),
        ),
        tool_line(
            9,
            "get_job",
            json!({ "library": "active", "job_id": scan_job_id }),
        ),
        tool_line(
            10,
            "get_job",
            json!({ "library": "Studio", "job_id": scan_job_id }),
        ),
    ]);
    let (code, responses, stderr) = run_mcp(&data_dir, &["--allow-libraries", "Studio"], &lines);
    assert_eq!(code, 0, "stderr: {stderr}");
    let tools = response_by_id(&responses, 2)["result"]["tools"]
        .as_array()
        .unwrap();
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"get_asset_availability"));
    assert!(!names.contains(&"fetch_assets"));

    let active = tool_data(response_by_id(&responses, 3));
    assert_eq!(active["items"][0]["metadata"]["prompt"], "alpha");
    let studio = tool_data(response_by_id(&responses, 4));
    assert_eq!(studio["items"][0]["relative_path"], "art.png");
    assert_eq!(studio["items"][0]["availability"], "remote_only");
    assert_eq!(
        tool_error_code(response_by_id(&responses, 5)),
        "library_not_allowed"
    );
    let info = tool_data(response_by_id(&responses, 6));
    assert_eq!(info["library_id"], studio_search["items"][0]["library_id"]);
    assert_eq!(info["library_scope"], "allowed_set");
    assert_eq!(info["allowed_libraries"].as_array().unwrap().len(), 2);
    let availability = tool_data(response_by_id(&responses, 7));
    assert_eq!(availability["assets"][0]["availability"], "remote_only");
    assert_eq!(availability["assets"][0]["is_lfs_pointer"], true);
    assert_eq!(
        tool_error_code(response_by_id(&responses, 8)),
        "permission_denied"
    );
    // Jobs live inside their library's database; the active scope cannot see
    // Studio's job, and the Studio scope returns it.
    assert_eq!(
        tool_error_code(response_by_id(&responses, 9)),
        "job_not_found"
    );
    let job = tool_data(response_by_id(&responses, 10));
    assert_eq!(job["job"]["state"], "succeeded");

    // With ingest granted, fetch_assets materializes the pointer in Studio.
    let lines = base_lines(vec![
        tool_line(
            3,
            "fetch_assets",
            json!({ "library": "Studio", "file_ids": [art_id] }),
        ),
        tool_line(4, "search_files", json!({ "library": "Studio" })),
        tool_line(
            5,
            "get_asset_availability",
            json!({ "library": "Studio", "file_ids": [art_id] }),
        ),
    ]);
    let (code, responses, stderr) = run_mcp(
        &data_dir,
        &["--allow-libraries", "Studio", "--allow", "ingest"],
        &lines,
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    let tools = response_by_id(&responses, 2)["result"]["tools"]
        .as_array()
        .unwrap();
    assert!(tools.iter().any(|tool| tool["name"] == "fetch_assets"));
    let fetched = tool_data(response_by_id(&responses, 3));
    assert_eq!(fetched["fetched"], 1);
    assert_eq!(fetched["items"][0]["status"], "fetched");
    assert_eq!(fs::read(&art_path).unwrap(), TINY_PNG);
    let studio = tool_data(response_by_id(&responses, 4));
    assert_eq!(studio["items"][0]["availability"], "local");
    assert_eq!(studio["items"][0]["storage_backend"], "local");
    let availability = tool_data(response_by_id(&responses, 5));
    assert_eq!(availability["assets"][0]["availability"], "local");

    // Without --allow-libraries, the server stays pinned to the active library.
    let lines = base_lines(vec![tool_line(
        3,
        "search_files",
        json!({ "library": "Studio" }),
    )]);
    let (code, responses, stderr) = run_mcp(&data_dir, &[], &lines);
    assert_eq!(code, 0, "stderr: {stderr}");
    assert_eq!(
        tool_error_code(response_by_id(&responses, 3)),
        "library_not_allowed"
    );

    // Unknown allowed-library selectors fail closed at startup.
    let (code, _responses, stderr) = run_mcp(&data_dir, &["--allow-libraries", "Nope"], &[]);
    assert_eq!(code, 5);
    assert!(stderr.contains("library_not_found"), "stderr: {stderr}");
}
