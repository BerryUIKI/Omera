//! Git LFS awareness: live asset availability and explicit on-demand fetch.
//!
//! Undownloaded Git LFS pointer files are indexed as `remote_only` assets.
//! Checking availability never mutates the database or the media. Fetching is
//! explicit (`assets fetch` / MCP `fetch_assets`): it materializes the object
//! from the repository's local `.git/lfs/objects` store, or falls back to
//! `git lfs pull`, verifies the pointer's SHA-256 object id and size, and then
//! updates the indexed row to a local media file.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use omera_domain::Container;
use omera_metadata::LfsPointer;
use omera_storage::mutation::begin_file_mutation_with_data_dir;
use omera_storage::Database;
use serde::Serialize;
use serde_json::{json, Value};

use crate::args::AssetsIdArgs;
use crate::commands;
use crate::error::CliError;
use crate::library::resolve;

static FETCH_TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Serialize)]
struct AssetAvailability {
    file_id: i64,
    asset_id: Option<String>,
    library_id: String,
    root_id: Option<String>,
    relative_path: Option<String>,
    path: String,
    content_sha256: Option<String>,
    availability: &'static str,
    storage_backend: &'static str,
    exists_on_disk: bool,
    is_lfs_pointer: bool,
    pointer_oid: Option<String>,
    pointer_size_bytes: Option<u64>,
    remote_size_bytes: Option<i64>,
}

/// Live availability for one file, checking the local filesystem and pointer
/// state rather than trusting stale scan markers alone.
fn availability_for_file(
    db: &Database,
    file: &omera_domain::ImageFile,
) -> Result<AssetAvailability, CliError> {
    let file_id = file.id.ok_or_else(|| {
        CliError::domain(
            "invalid_state",
            "file without a database id cannot be inspected",
        )
    })?;
    let dto = commands::build_dtos(db, vec![file.clone()], false)?
        .into_iter()
        .next()
        .ok_or_else(|| CliError::domain("invalid_state", "availability DTO missing"))?;
    let path = Path::new(&file.path);
    let exists_on_disk = path.is_file();
    let live_pointer = if exists_on_disk {
        omera_metadata::read_lfs_pointer(path).ok().flatten()
    } else {
        None
    };
    let recorded_missing = file.missing_at.is_some();
    let recorded_backend = dto.storage_backend;

    let (
        availability,
        storage_backend,
        content_sha256,
        pointer_oid,
        pointer_size_bytes,
        remote_size_bytes,
    ) = if let Some(pointer) = &live_pointer {
        (
            "remote_only",
            "git_lfs",
            Some(pointer.oid.clone()),
            Some(pointer.oid.clone()),
            Some(pointer.size),
            Some(pointer.size as i64),
        )
    } else if recorded_missing {
        (
            "missing",
            recorded_backend,
            dto.content_sha256.clone(),
            None,
            None,
            dto.remote_size_bytes,
        )
    } else if recorded_backend == "git_lfs" {
        // Pointer state recorded by a scan; the pointer file itself may be
        // temporarily unavailable on this device, but the content is remote.
        (
            "remote_only",
            "git_lfs",
            dto.content_sha256.clone(),
            None,
            None,
            dto.remote_size_bytes,
        )
    } else if exists_on_disk {
        (
            "local",
            "local",
            dto.content_sha256.clone(),
            None,
            None,
            None,
        )
    } else {
        (
            "missing",
            "local",
            dto.content_sha256.clone(),
            None,
            None,
            None,
        )
    };

    Ok(AssetAvailability {
        file_id,
        asset_id: dto.asset_id,
        library_id: dto.library_id,
        root_id: dto.root_id,
        relative_path: dto.relative_path,
        path: file.path.clone(),
        content_sha256,
        availability,
        storage_backend,
        exists_on_disk,
        is_lfs_pointer: live_pointer.is_some(),
        pointer_oid,
        pointer_size_bytes,
        remote_size_bytes,
    })
}

pub fn availability_for_ids(
    global: &crate::args::GlobalOptions,
    args: &AssetsIdArgs,
) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let mut assets = Vec::with_capacity(args.ids.len());
    for id in &args.ids {
        let file = db.get_file_by_id(*id)?.ok_or_else(|| {
            CliError::not_found("file_not_found", format!("no file with id {id}"))
        })?;
        assets.push(availability_for_file(&db, &file)?);
    }
    Ok(json!({ "assets": assets }))
}

#[derive(Debug)]
struct RepoLocation {
    working_root: PathBuf,
    git_dir: PathBuf,
}

/// Walk upward from a file to find the enclosing Git repository (including a
/// `.git` file pointing at a linked worktree's gitdir).
fn find_repo(path: &Path) -> Option<RepoLocation> {
    let start = path.parent()?.to_path_buf();
    for ancestor in start.ancestors() {
        let git_entry = ancestor.join(".git");
        if git_entry.is_dir() {
            return Some(RepoLocation {
                working_root: ancestor.to_path_buf(),
                git_dir: git_entry,
            });
        }
        if git_entry.is_file() {
            let text = fs::read_to_string(&git_entry).ok()?;
            let pointer = text.trim().strip_prefix("gitdir:")?.trim();
            let git_dir_path = Path::new(pointer);
            let git_dir = if git_dir_path.is_absolute() {
                git_dir_path.to_path_buf()
            } else {
                ancestor.join(git_dir_path)
            };
            return Some(RepoLocation {
                working_root: ancestor.to_path_buf(),
                git_dir,
            });
        }
    }
    None
}

fn local_lfs_object(repo: &RepoLocation, oid: &str) -> Option<PathBuf> {
    if oid.len() < 4 {
        return None;
    }
    let candidate = repo
        .git_dir
        .join("lfs")
        .join("objects")
        .join(&oid[..2])
        .join(&oid[2..4])
        .join(oid);
    candidate.is_file().then_some(candidate)
}

fn verify_object(path: &Path, pointer: &LfsPointer) -> Result<(), String> {
    let metadata = fs::metadata(path)
        .map_err(|error| format!("cannot inspect {}: {error}", path.display()))?;
    if metadata.len() != pointer.size {
        return Err(format!(
            "object size mismatch: expected {} bytes, found {} bytes",
            pointer.size,
            metadata.len()
        ));
    }
    let hash = omera_scan::ingest::hash_file(path)?;
    if hash != pointer.oid {
        return Err(format!(
            "object checksum mismatch: expected sha256:{}, found sha256:{hash}",
            pointer.oid
        ));
    }
    Ok(())
}

fn temp_sibling(target: &Path) -> Result<PathBuf, String> {
    let parent = target
        .parent()
        .ok_or_else(|| "target path has no parent directory".to_string())?;
    let name = target
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "asset".to_string());
    let counter = FETCH_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    Ok(parent.join(format!(
        ".{name}.omera-lfs-{}-{counter}.tmp",
        std::process::id()
    )))
}

/// Copy a verified object into place atomically. The target is only replaced
/// after the copy is complete and verified.
fn publish_object(object: &Path, target: &Path, pointer: &LfsPointer) -> Result<(), String> {
    let temp = temp_sibling(target)?;
    let publish = (|| -> Result<(), String> {
        let mut source = fs::File::open(object)
            .map_err(|error| format!("cannot open LFS object {}: {error}", object.display()))?;
        let mut destination = fs::File::create(&temp)
            .map_err(|error| format!("cannot create {}: {error}", temp.display()))?;
        std::io::copy(&mut source, &mut destination)
            .map_err(|error| format!("cannot copy LFS object: {error}"))?;
        destination
            .sync_all()
            .map_err(|error| format!("cannot flush {}: {error}", temp.display()))?;
        verify_object(&temp, pointer)?;
        match fs::rename(&temp, target) {
            Ok(()) => Ok(()),
            Err(_) => {
                // Windows can refuse to rename over an existing file; the
                // verified temp copy is ready, so replace the pointer directly.
                fs::remove_file(target)
                    .map_err(|error| format!("cannot replace {}: {error}", target.display()))?;
                fs::rename(&temp, target)
                    .map_err(|error| format!("cannot publish {}: {error}", target.display()))
            }
        }
    })();
    if publish.is_err() {
        let _ = fs::remove_file(&temp);
    }
    publish
}

/// Try to materialize an LFS pointer from the repository's local object store,
/// then fall back to `git lfs pull`.
fn materialize_pointer(path: &Path, pointer: &LfsPointer) -> Result<PathBuf, String> {
    let repo = find_repo(path);
    if let Some(repo) = &repo {
        if let Some(object) = local_lfs_object(repo, &pointer.oid) {
            verify_object(&object, pointer)?;
            publish_object(&object, path, pointer)?;
            return Ok(path.to_path_buf());
        }
    }

    let Some(repo) = repo else {
        return Err(format!(
            "no Git repository found above {}; expected a Git LFS working tree",
            path.display()
        ));
    };
    let relative = path
        .strip_prefix(&repo.working_root)
        .map_err(|_| "asset is outside its Git working tree".to_string())?;
    let relative_text = relative.to_string_lossy().replace('\\', "/");
    let gitdir_arg = format!("--git-dir={}", repo.git_dir.display());
    let worktree_arg = format!("--work-tree={}", repo.working_root.display());
    let output = Command::new("git")
        .arg(&gitdir_arg)
        .arg(&worktree_arg)
        .args(["lfs", "pull", "--include"])
        .arg(&relative_text)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|error| {
            format!(
                "LFS object {} is not in the local object store and git could not be started: {error}",
                pointer.oid
            )
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(format!(
            "LFS object {} is not in the local object store and `git lfs pull` failed: {}",
            pointer.oid,
            if detail.is_empty() {
                "no diagnostic output"
            } else {
                detail
            }
        ));
    }
    let still_pointer = omera_metadata::read_lfs_pointer(path)
        .ok()
        .flatten()
        .is_some();
    if still_pointer {
        return Err(format!(
            "`git lfs pull` completed but {} is still a Git LFS pointer",
            path.display()
        ));
    }
    verify_object(path, pointer)?;
    Ok(path.to_path_buf())
}

fn detect_media_container(path: &Path) -> Result<Container, String> {
    let head = omera_scan::ingest::read_head(path, 32)?;
    match omera_metadata::detect_container(&head) {
        Some(container) if container != Container::Txt && container != Container::GitLfs => {
            Ok(container)
        }
        _ => Err(format!(
            "downloaded LFS object is not a supported image or video container: {}",
            path.display()
        )),
    }
}

fn file_modified_at(path: &Path) -> i64 {
    fs::metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn fetch_one(db: &Database, file: &omera_domain::ImageFile) -> Value {
    let file_id = file.id.unwrap_or_default();
    let path = PathBuf::from(&file.path);
    let base = |status: &str| -> serde_json::Map<String, Value> {
        let mut object = serde_json::Map::new();
        object.insert("file_id".into(), json!(file_id));
        object.insert("path".into(), json!(file.path));
        object.insert("status".into(), json!(status));
        object
    };
    let failed = |code: &str, message: String| -> Value {
        let mut object = base("failed");
        object.insert("error".into(), json!({ "code": code, "message": message }));
        Value::Object(object)
    };

    if !path.is_file() {
        return failed(
            "pointer_missing",
            format!(
                "indexed asset path is not a file: {}; restore the pointer or rescan the root",
                path.display()
            ),
        );
    }
    let pointer = match omera_metadata::read_lfs_pointer(&path) {
        Ok(Some(pointer)) => pointer,
        Ok(None) => {
            // The bytes are already present locally. Refresh the recorded
            // storage state so later availability reports stay accurate.
            let _ = db.mark_file_local_storage(file_id);
            let mut object = base("already_local");
            object.insert("availability".into(), json!("local"));
            object.insert("storage_backend".into(), json!("local"));
            return Value::Object(object);
        }
        Err(error) => {
            return failed(
                "io_error",
                format!("cannot read {}: {error}", path.display()),
            )
        }
    };

    if let Err(error) = materialize_pointer(&path, &pointer) {
        let code = if error.contains("checksum") || error.contains("size mismatch") {
            "lfs_object_mismatch"
        } else if error.contains("no Git repository") {
            "lfs_repo_not_found"
        } else {
            "lfs_fetch_failed"
        };
        return failed(code, error);
    }

    let container = match detect_media_container(&path) {
        Ok(container) => container,
        Err(error) => return failed("unsupported_lfs_content", error),
    };
    let metadata = omera_metadata::extract_metadata(container, &path);
    let is_nsfw = metadata
        .as_ref()
        .map(omera_metadata::detect_nsfw_from_metadata)
        .unwrap_or(false);
    let size_bytes = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
    let modified_at = file_modified_at(&path);
    if let Err(error) = db.update_file_after_fetch(
        file_id,
        container,
        size_bytes,
        modified_at,
        metadata.as_ref(),
        is_nsfw,
        Some(&pointer.oid),
    ) {
        return failed(
            "database_error",
            format!("downloaded object but could not update the library row: {error}"),
        );
    }
    let mut object = base("fetched");
    object.insert("asset_id".into(), json!(file_asset_id(db, file_id)));
    object.insert("oid".into(), json!(pointer.oid));
    object.insert("size_bytes".into(), json!(size_bytes));
    object.insert("container".into(), json!(container.id()));
    object.insert("availability".into(), json!("local"));
    object.insert("storage_backend".into(), json!("local"));
    Value::Object(object)
}

fn file_asset_id(db: &Database, file_id: i64) -> Option<String> {
    db.file_asset_identities(&[file_id])
        .ok()
        .and_then(|mut identities| identities.remove(&file_id))
        .and_then(|identity| identity.asset_id)
}

pub fn fetch_ids(
    global: &crate::args::GlobalOptions,
    args: &AssetsIdArgs,
) -> Result<Value, CliError> {
    if global.read_only {
        return Err(CliError::refused(
            "read_only",
            "assets fetch is refused with --read-only",
        ));
    }
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    let _lock =
        begin_file_mutation_with_data_dir(&db, "lfs-fetch", Some(resolved.data_dir.as_path()))?;
    let mut files = Vec::with_capacity(args.ids.len());
    for id in &args.ids {
        files.push(db.get_file_by_id(*id)?.ok_or_else(|| {
            CliError::not_found("file_not_found", format!("no file with id {id}"))
        })?);
    }
    let mut items = Vec::with_capacity(files.len());
    let mut fetched = 0usize;
    let mut already_local = 0usize;
    let mut failed = 0usize;
    for file in &files {
        let outcome = fetch_one(&db, file);
        match outcome.get("status").and_then(Value::as_str) {
            Some("fetched") => fetched += 1,
            Some("already_local") => already_local += 1,
            _ => failed += 1,
        }
        items.push(outcome);
    }
    Ok(json!({
        "dry_run": false,
        "operation": "lfs_fetch",
        "matched": files.len(),
        "fetched": fetched,
        "already_local": already_local,
        "failed": failed,
        "items": items,
    }))
}
