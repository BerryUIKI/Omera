//! Recoverable file operations. Destinations are never overwritten.
//!
//! A read-only preview (`plan`) and `execute` share one planning routine so
//! linked-folder protection and sidecar ownership decisions cannot drift.
use omera_domain::Folder;
use omera_metadata::sidecar::looks_like_metadata_sidecar;
use omera_storage::operation_journal::{self, JournalOperation, JournalSide};
use omera_storage::Database;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

/// Reasons an item cannot be operated on; mirrored in the UI.
pub const BLOCK_SOURCE_NOT_INDEXED: &str = "source_not_indexed";
pub const BLOCK_LINKED_SOURCE: &str = "linked_source_read_only";
pub const BLOCK_DESTINATION_EXISTS: &str = "destination_exists";

/// Reasons a same-stem `.txt`/`.json` sidecar is left in place.
pub const SIDECAR_AMBIGUOUS_OWNERSHIP: &str = "ambiguous_sibling_media";
pub const SIDECAR_NOT_METADATA: &str = "not_metadata_sidecar";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Copy,
    Move,
    Trash,
}

impl Operation {
    fn is_destructive(self) -> bool {
        matches!(self, Self::Move | Self::Trash)
    }
}

/// A same-stem sidecar that is intentionally kept with its original location.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludedSidecar {
    pub path: String,
    pub reason: String,
}

/// Preview of what happens to one selected file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOperationItemPlan {
    pub path: String,
    pub allowed: bool,
    pub reason: Option<String>,
    /// Primary file first, followed by owned sidecars that travel with it.
    pub affected_files: Vec<String>,
    pub included_sidecars: Vec<String>,
    pub excluded_sidecars: Vec<ExcludedSidecar>,
}

/// Read-only preview of a copy, move or trash request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOperationPlan {
    pub operation: Operation,
    pub target_folder_id: Option<i64>,
    pub items: Vec<FileOperationItemPlan>,
    pub allowed_count: usize,
    pub blocked_count: usize,
}

/// Status of one file in an executed copy, move or trash request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileOperationItemStatus {
    Succeeded,
    Failed,
}

/// Per-file result of an executed operation; failed items can be retried alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOperationItemOutcome {
    pub path: String,
    pub status: FileOperationItemStatus,
    pub reason: Option<String>,
    pub error: Option<String>,
}

/// Aggregate result of an executed copy, move or trash request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOperationReport {
    pub operation: Operation,
    pub target_folder_id: Option<i64>,
    pub items: Vec<FileOperationItemOutcome>,
    pub succeeded_count: usize,
    pub failed_count: usize,
    pub recovery_journal: Option<String>,
}

impl FileOperationReport {
    /// Per-item result list plus aggregate counts for the IPC boundary.
    fn from_items(
        operation: Operation,
        target_folder_id: Option<i64>,
        items: Vec<FileOperationItemOutcome>,
        recovery_journal: Option<String>,
    ) -> Self {
        let succeeded_count = items
            .iter()
            .filter(|item| item.status == FileOperationItemStatus::Succeeded)
            .count();
        Self {
            operation,
            target_folder_id,
            failed_count: items.len() - succeeded_count,
            succeeded_count,
            items,
            recovery_journal,
        }
    }
}

/// Build a read-only operation preview without touching files or the journal.
pub fn plan(
    db_path: &Path,
    paths: &[String],
    destination: Option<i64>,
    operation: Operation,
) -> Result<FileOperationPlan, String> {
    let db = Database::connect(db_path).map_err(|e| e.to_string())?;
    plan_with_database(&db, paths, destination, operation)
}

/// Build a preview against an already-open database.
pub fn plan_with_database(
    db: &Database,
    paths: &[String],
    destination: Option<i64>,
    operation: Operation,
) -> Result<FileOperationPlan, String> {
    let folders = db.list_folders().map_err(|e| e.to_string())?;
    let target = validate_destination(&folders, destination)?;
    plan_with_folders(db, &folders, target.as_ref(), paths, operation)
}

fn validate_destination(
    folders: &[Folder],
    destination: Option<i64>,
) -> Result<Option<Folder>, String> {
    let target = destination
        .map(|id| {
            folders
                .iter()
                .find(|folder| folder.id == id)
                .cloned()
                .ok_or_else(|| "Destination folder not found".to_string())
        })
        .transpose()?;
    if let Some(ref target_folder) = target {
        if target_folder.folder_type == "link" {
            return Err("Destination folder cannot be an external linked folder; linked folders are read-only".into());
        }
    }
    Ok(target)
}

fn plan_with_folders(
    db: &Database,
    folders: &[Folder],
    target: Option<&Folder>,
    paths: &[String],
    operation: Operation,
) -> Result<FileOperationPlan, String> {
    let mut blocked: Vec<Option<String>> = Vec::with_capacity(paths.len());
    for path in paths {
        let original = db.get_file_by_path(path).map_err(|e| e.to_string())?;
        let reason = match original {
            None => Some(BLOCK_SOURCE_NOT_INDEXED.to_string()),
            Some(file) => {
                if operation.is_destructive()
                    && is_linked_source(folders, file.folder_id, Path::new(path))
                {
                    Some(BLOCK_LINKED_SOURCE.to_string())
                } else {
                    None
                }
            }
        };
        blocked.push(reason);
    }

    let operated: HashSet<PathBuf> = paths
        .iter()
        .enumerate()
        .filter(|(index, _)| blocked[*index].is_none())
        .map(|(_, path)| path_key(Path::new(path)))
        .collect();

    let mut media_cache: HashMap<PathBuf, HashMap<String, Vec<PathBuf>>> = HashMap::new();
    let mut claimed_sidecars: HashSet<PathBuf> = HashSet::new();
    let mut items = Vec::with_capacity(paths.len());

    for (index, path) in paths.iter().enumerate() {
        if let Some(reason) = blocked[index].clone() {
            items.push(FileOperationItemPlan {
                path: path.clone(),
                allowed: false,
                reason: Some(reason),
                affected_files: vec![path.clone()],
                included_sidecars: Vec::new(),
                excluded_sidecars: Vec::new(),
            });
            continue;
        }

        let source = Path::new(path);
        let siblings = sibling_media(source, &mut media_cache);
        let mut included = Vec::new();
        let mut excluded = Vec::new();
        for candidate in candidate_sidecars(source) {
            let key = path_key(&candidate);
            if claimed_sidecars.contains(&key) {
                // Already travels with an earlier sibling in this batch.
                continue;
            }
            let owned_by_batch = !siblings.is_empty()
                && siblings
                    .iter()
                    .all(|sibling| operated.contains(&path_key(sibling)));
            if !owned_by_batch {
                excluded.push(ExcludedSidecar {
                    path: candidate.to_string_lossy().into_owned(),
                    reason: SIDECAR_AMBIGUOUS_OWNERSHIP.to_string(),
                });
                continue;
            }
            if !looks_like_metadata_sidecar(&candidate) {
                excluded.push(ExcludedSidecar {
                    path: candidate.to_string_lossy().into_owned(),
                    reason: SIDECAR_NOT_METADATA.to_string(),
                });
                continue;
            }
            claimed_sidecars.insert(key);
            included.push(candidate);
        }

        let mut affected_files = vec![path.clone()];
        affected_files.extend(
            included
                .iter()
                .map(|sidecar| sidecar.to_string_lossy().into_owned()),
        );
        let included_sidecars: Vec<String> = included
            .iter()
            .map(|sidecar| sidecar.to_string_lossy().into_owned())
            .collect();

        let destination_exists = target.is_some_and(|folder| {
            affected_files.iter().any(|file| {
                let file_name = Path::new(file).file_name().unwrap_or_default();
                Path::new(&folder.path).join(file_name).exists()
            })
        });
        if destination_exists {
            items.push(FileOperationItemPlan {
                path: path.clone(),
                allowed: false,
                reason: Some(BLOCK_DESTINATION_EXISTS.to_string()),
                affected_files,
                included_sidecars,
                excluded_sidecars: excluded,
            });
        } else {
            items.push(FileOperationItemPlan {
                path: path.clone(),
                allowed: true,
                reason: None,
                affected_files,
                included_sidecars,
                excluded_sidecars: excluded,
            });
        }
    }
    let allowed_count = items.iter().filter(|item| item.allowed).count();
    let blocked_count = items.len() - allowed_count;
    Ok(FileOperationPlan {
        operation,
        target_folder_id: target.map(|folder| folder.id),
        items,
        allowed_count,
        blocked_count,
    })
}

fn candidate_sidecars(source: &Path) -> Vec<PathBuf> {
    ["txt", "json"]
        .into_iter()
        .map(|extension| source.with_extension(extension))
        .filter(|sidecar| sidecar != source && sidecar.is_file())
        .collect()
}

fn sibling_media(
    source: &Path,
    cache: &mut HashMap<PathBuf, HashMap<String, Vec<PathBuf>>>,
) -> Vec<PathBuf> {
    let Some(parent) = source.parent() else {
        return vec![source.to_path_buf()];
    };
    let Some(stem) = source.file_stem().and_then(|value| value.to_str()) else {
        return vec![source.to_path_buf()];
    };
    let entry = cache.entry(parent.to_path_buf()).or_insert_with(|| {
        let mut by_stem: HashMap<String, Vec<PathBuf>> = HashMap::new();
        let Ok(read_dir) = fs::read_dir(parent) else {
            return by_stem;
        };
        for entry in read_dir.flatten() {
            let path = entry.path();
            if !path.is_file() || !crate::scanner::is_media(&path) {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
                continue;
            };
            by_stem.entry(stem.to_string()).or_default().push(path);
        }
        by_stem
    });
    let mut siblings = entry.get(stem).cloned().unwrap_or_default();
    let source_key = path_key(source);
    if !siblings.iter().any(|path| path_key(path) == source_key) {
        siblings.push(source.to_path_buf());
    }
    siblings
}

/// Stable identity for paths, tolerating canonicalization differences
/// (e.g. macOS `/var` vs `/private/var`) while still working for absent paths.
fn path_key(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn is_linked_source(folders: &[Folder], folder_id: Option<i64>, path: &Path) -> bool {
    let folder_linked = folder_id
        .and_then(|id| folders.iter().find(|folder| folder.id == id))
        .is_some_and(|folder| folder.folder_type == "link");
    if folder_linked {
        return true;
    }
    let key = path_key(path);
    folders
        .iter()
        .filter(|folder| folder.folder_type == "link")
        .any(|folder| !folder.path.is_empty() && key.starts_with(path_key(Path::new(&folder.path))))
}

fn block_error_message(operation: Operation, path: &str, reason: &str) -> String {
    match reason {
        BLOCK_SOURCE_NOT_INDEXED => "Source is not indexed".into(),
        BLOCK_LINKED_SOURCE => match operation {
            Operation::Move => format!(
                "Cannot move '{}': source is in an external linked folder (linked folders are read-only)",
                path
            ),
            Operation::Trash => format!(
                "Cannot trash '{}': source is in an external linked folder (linked folders are read-only)",
                path
            ),
            Operation::Copy => unreachable!("linked sources are not blocked for Copy"),
        },
        BLOCK_DESTINATION_EXISTS => "Destination already exists; original preserved".into(),
        other => other.to_string(),
    }
}

pub fn execute(
    db_path: &Path,
    paths: &[String],
    destination: Option<i64>,
    operation: Operation,
) -> Result<FileOperationReport, String> {
    let db = Database::connect(db_path).map_err(|e| e.to_string())?;
    let _lock = omera_storage::mutation::begin_file_mutation_with_data_dir(
        &db,
        operation_name(operation),
        db_path.parent(),
    )
    .map_err(|error| error.to_string())?;
    execute_inner(&db, db_path, paths, destination, operation)
}

/// Execute a file operation against an already-open database while the caller
/// holds the exclusive file-operation lock and has reconciled the journal.
pub fn execute_with_database(
    db: &Database,
    paths: &[String],
    destination: Option<i64>,
    operation: Operation,
) -> Result<FileOperationReport, String> {
    let db_path = db
        .path()
        .ok_or_else(|| "file operations require a file-backed database".to_string())?;
    execute_inner(db, db_path, paths, destination, operation)
}

fn execute_inner(
    db: &Database,
    db_path: &Path,
    paths: &[String],
    destination: Option<i64>,
    operation: Operation,
) -> Result<FileOperationReport, String> {
    let all_folders = db.list_folders().map_err(|e| e.to_string())?;
    let target = validate_destination(&all_folders, destination)?;
    let operation_plan = plan_with_folders(db, &all_folders, target.as_ref(), paths, operation)?;

    let journal_path = db_path.with_extension("file-operations.jsonl");
    let mut journal = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&journal_path)
        .map_err(|e| e.to_string())?;
    let mut outcomes = Vec::with_capacity(operation_plan.items.len());
    for item in &operation_plan.items {
        let mut journal_row: Option<i64> = None;
        if !item.allowed {
            let reason = item.reason.as_deref().unwrap_or("unavailable");
            outcomes.push(FileOperationItemOutcome {
                path: item.path.clone(),
                status: FileOperationItemStatus::Failed,
                reason: item.reason.clone(),
                error: Some(block_error_message(operation, &item.path, reason)),
            });
            continue;
        }
        let result = (|| -> Result<(), String> {
            let original = db
                .get_file_by_path(&item.path)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "Source is not indexed".to_string())?;
            let sources: Vec<PathBuf> = item.affected_files.iter().map(PathBuf::from).collect();
            let destinations = if let Some(folder) = &target {
                sources
                    .iter()
                    .map(|source| {
                        Path::new(&folder.path).join(source.file_name().unwrap_or_default())
                    })
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            if !destinations.is_empty() && destinations.iter().any(|path| path.exists()) {
                return Err("Destination already exists; original preserved".into());
            }
            // Persist the operation plan before any filesystem mutation for recovery.
            writeln!(
                journal,
                "{}",
                serde_json::json!({
                    "state": "started",
                    "operation": format!("{operation:?}"),
                    "sources": sources,
                    "destinations": destinations
                })
            )
            .and_then(|_| journal.sync_all())
            .map_err(|e| e.to_string())?;
            let source_side = JournalSide::observe(&sources[0]);
            let destination_side = destinations.first().map(|path| JournalSide {
                path: path.to_string_lossy().into_owned(),
                size_bytes: source_side.as_ref().and_then(|source| source.size_bytes),
                modified_at: None,
                sha256: None,
            });
            let journal_operation = match operation {
                Operation::Copy => JournalOperation::Copy,
                Operation::Move => JournalOperation::Move,
                Operation::Trash => JournalOperation::Trash,
            };
            if let Some(source_side) = source_side {
                let expected = destination_side.as_ref().unwrap_or(&source_side);
                journal_row = Some(
                    operation_journal::record_planned(
                        db,
                        journal_operation,
                        None,
                        &source_side,
                        expected,
                    )
                    .map_err(|error| error.to_string())?,
                )
            } else {
                // Source vanished between planning and execution (or was never
                // observable): still record a per-item row keyed by the planned
                // path so an interrupted move/trash is visible to recovery.
                let fallback_side = JournalSide {
                    path: item.path.clone(),
                    size_bytes: None,
                    modified_at: None,
                    sha256: None,
                };
                let expected = destination_side.as_ref().unwrap_or(&fallback_side);
                journal_row = Some(
                    operation_journal::record_planned(
                        db,
                        journal_operation,
                        None,
                        &fallback_side,
                        expected,
                    )
                    .map_err(|error| error.to_string())?,
                );
            }
            if matches!(operation, Operation::Trash) {
                // No permanent-delete fallback, including sidecars.
                trash::delete_all(&sources).map_err(|e| e.to_string())?;
                db.mark_file_missing_by_path(&item.path, &crate::ingest::now_iso8601())
                    .map_err(|e| e.to_string())?;
            } else {
                let mut published = Vec::new();
                for (source, destination) in sources.iter().zip(&destinations) {
                    if let Err(error) = copy_new(source, destination) {
                        for path in published {
                            let _ = fs::remove_file(path);
                        }
                        return Err(error.to_string());
                    }
                    published.push(destination.clone());
                }
                let mut copied = original.clone();
                copied.id = None;
                copied.path = destinations[0].to_string_lossy().into_owned();
                let destination_folder = target.as_ref().ok_or("Missing destination")?;
                copied.folder_id = Some(destination_folder.id);
                copied.stack_id = None;
                copied.stack_order = 0;
                // Persist destination before removing any source. Failed writes leave originals safe.
                let persisted = if matches!(operation, Operation::Copy) {
                    db.upsert_file(&copied).map(|_| ())
                } else {
                    db.move_file_record(&item.path, &copied.path, destination_folder.id)
                        .map(|_| ())
                };
                if let Err(error) = persisted {
                    for path in published {
                        let _ = fs::remove_file(path);
                    }
                    return Err(error.to_string());
                }
                if matches!(operation, Operation::Move) {
                    for source in &sources {
                        fs::remove_file(source).map_err(|e| {
                            format!(
                                "Destination saved at {}; source cleanup failed: {e}",
                                copied.path
                            )
                        })?;
                    }
                }
            }
            if let Some(journal_id) = journal_row {
                operation_journal::mark_applied(db, journal_id)
                    .and_then(|_| operation_journal::mark_verified(db, journal_id))
                    .map_err(|error| error.to_string())?;
            }
            writeln!(
                journal,
                "{}",
                serde_json::json!({"state":"completed", "source":item.path})
            )
            .and_then(|_| journal.sync_all())
            .map_err(|e| e.to_string())?;
            Ok(())
        })();
        match result {
            Ok(()) => outcomes.push(FileOperationItemOutcome {
                path: item.path.clone(),
                status: FileOperationItemStatus::Succeeded,
                reason: None,
                error: None,
            }),
            Err(error) => {
                if let Some(journal_id) = journal_row {
                    let _ = operation_journal::mark_failed(db, journal_id);
                }
                outcomes.push(FileOperationItemOutcome {
                    path: item.path.clone(),
                    status: FileOperationItemStatus::Failed,
                    reason: item.reason.clone(),
                    error: Some(error),
                })
            }
        }
    }
    let failed = outcomes
        .iter()
        .any(|item| item.status == FileOperationItemStatus::Failed);
    Ok(FileOperationReport::from_items(
        operation,
        target.map(|folder| folder.id),
        outcomes,
        failed.then(|| journal_path.display().to_string()),
    ))
}

/// Per-candidate outcome of a stack draft cull.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackCullItemOutcome {
    pub file_id: i64,
    pub path: String,
    pub ok: bool,
    pub reason: Option<String>,
    pub error: Option<String>,
}

/// Aggregate report of a stack draft cull.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackCullReport {
    pub stack_id: String,
    pub min_rating: u8,
    pub matched: usize,
    pub succeeded_count: usize,
    pub failed_count: usize,
    pub items: Vec<StackCullItemOutcome>,
}

/// Remove the drafts of a stack below `min_rating`, never selecting the hero
/// or files at/above the threshold. The caller must hold the exclusive
/// file-operation lock and have reconciled the journal; the desktop command
/// and the CLI share this core so the safety rules and journaling cannot drift.
pub fn execute_stack_cull_locked(
    db: &Database,
    stack_id: &str,
    min_rating: u8,
) -> Result<StackCullReport, String> {
    let candidate_ids = db
        .get_stack_cull_candidate_ids(stack_id, min_rating)
        .map_err(|e| e.to_string())?;
    let mut candidates = Vec::new();
    for id in candidate_ids {
        if let Some(file) = db.get_file_by_id(id).map_err(|e| e.to_string())? {
            candidates.push((id, file.path));
        }
    }
    let paths: Vec<String> = candidates.iter().map(|(_, path)| path.clone()).collect();
    let plan = plan_with_database(db, &paths, None, Operation::Trash)?;
    let plan_for_path = |path: &str| plan.items.iter().find(|item| item.path == path);

    let mut items = Vec::with_capacity(candidates.len());
    let mut succeeded = 0usize;
    for (id, path) in candidates {
        let Some(item) = plan_for_path(&path) else {
            items.push(StackCullItemOutcome {
                file_id: id,
                path,
                ok: false,
                reason: Some("plan_missing".into()),
                error: Some("cull candidate missing from trash plan".into()),
            });
            continue;
        };
        if !item.allowed {
            let reason = item.reason.clone();
            let error = block_error_message(
                Operation::Trash,
                &path,
                reason.as_deref().unwrap_or("unavailable"),
            );
            items.push(StackCullItemOutcome {
                file_id: id,
                path,
                ok: false,
                reason,
                error: Some(error),
            });
            continue;
        }
        // Collect only the planned files: owned sidecars are verified against
        // sibling media and content, and read-only linked sources stay blocked.
        let to_delete: Vec<PathBuf> = item
            .affected_files
            .iter()
            .map(PathBuf::from)
            .filter(|path| path.exists())
            .collect();
        let journal_side = JournalSide::observe(Path::new(&path)).unwrap_or(JournalSide {
            path: path.clone(),
            size_bytes: None,
            modified_at: None,
            sha256: None,
        });
        let mut journal = omera_storage::operation_journal::JournalHandle::plan_removal(
            db,
            "cull",
            None,
            &journal_side,
        )
        .map_err(|error| error.to_string())?;
        // If files exist on disk, OS trash must succeed before removing the DB row.
        if !to_delete.is_empty() {
            if let Err(error) = trash::delete_all(&to_delete) {
                journal.failed();
                items.push(StackCullItemOutcome {
                    file_id: id,
                    path,
                    ok: false,
                    reason: Some("trash_failed".into()),
                    error: Some(error.to_string()),
                });
                continue;
            }
        }
        journal.applied();

        // Only remove the database row after confirmed filesystem success (or
        // if the file was already missing).
        if let Err(error) = db.delete_file_by_id(id) {
            journal.failed();
            items.push(StackCullItemOutcome {
                file_id: id,
                path,
                ok: false,
                reason: Some("database_delete_failed".into()),
                error: Some(error.to_string()),
            });
            continue;
        }
        journal.verified();
        succeeded += 1;
        items.push(StackCullItemOutcome {
            file_id: id,
            path,
            ok: true,
            reason: None,
            error: None,
        });
    }
    let matched = items.len();
    Ok(StackCullReport {
        stack_id: stack_id.to_string(),
        min_rating,
        matched,
        succeeded_count: succeeded,
        failed_count: matched - succeeded,
        items,
    })
}

fn operation_name(operation: Operation) -> &'static str {
    match operation {
        Operation::Copy => "copy",
        Operation::Move => "move",
        Operation::Trash => "trash",
    }
}

fn copy_new(source: &Path, destination: &Path) -> std::io::Result<()> {
    let mut temporary = tempfile::NamedTempFile::new_in(
        destination
            .parent()
            .ok_or_else(|| std::io::Error::other("Missing destination directory"))?,
    )?;
    std::io::copy(&mut fs::File::open(source)?, temporary.as_file_mut())?;
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(destination)
        .map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copy_never_overwrites_an_existing_destination() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let destination = dir.path().join("destination");
        fs::write(&source, b"new").unwrap();
        fs::write(&destination, b"original").unwrap();
        assert!(copy_new(&source, &destination).is_err());
        assert_eq!(fs::read(destination).unwrap(), b"original");
        assert_eq!(fs::read(source).unwrap(), b"new");
    }

    #[test]
    fn cannot_move_from_linked_folder() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("omera.db");
        let db = Database::connect(&db_path).unwrap();

        let link_dir = dir.path().join("linked");
        let managed_dir = dir.path().join("managed");
        fs::create_dir_all(&link_dir).unwrap();
        fs::create_dir_all(&managed_dir).unwrap();

        let link_folder = db.add_folder(&link_dir.to_string_lossy()).unwrap();
        let managed_folder = db
            .add_folder_with_mode(
                &managed_dir.to_string_lossy(),
                "managed",
                None,
                None,
                None,
                false,
            )
            .unwrap();

        let file_path = link_dir.join("photo.png");
        fs::write(&file_path, b"dummy png content").unwrap();

        let image_file = omera_domain::ImageFile {
            id: None,
            folder_id: Some(link_folder.id),
            path: file_path.to_string_lossy().to_string(),
            size_bytes: 17,
            modified_at: 1000,
            container: omera_domain::Container::Png,
            metadata: None,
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
        };
        db.upsert_file(&image_file).unwrap();

        // Attempting to move from linked folder reports a failed per-file outcome.
        let res = execute(
            &db_path,
            &[file_path.to_string_lossy().to_string()],
            Some(managed_folder.id),
            Operation::Move,
        )
        .unwrap();
        assert_eq!(res.succeeded_count, 0);
        assert_eq!(res.failed_count, 1);
        assert!(res.items[0]
            .error
            .as_deref()
            .unwrap()
            .contains("linked folders are read-only"));

        // File must still exist on disk untouched
        assert!(file_path.exists());
        assert_eq!(fs::read(&file_path).unwrap(), b"dummy png content");
    }

    #[test]
    fn cannot_copy_or_move_into_linked_folder() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("omera.db");
        let db = Database::connect(&db_path).unwrap();

        let link_dir = dir.path().join("linked");
        let managed_dir = dir.path().join("managed");
        fs::create_dir_all(&link_dir).unwrap();
        fs::create_dir_all(&managed_dir).unwrap();

        let link_folder = db.add_folder(&link_dir.to_string_lossy()).unwrap();
        let managed_folder = db
            .add_folder_with_mode(
                &managed_dir.to_string_lossy(),
                "managed",
                None,
                None,
                None,
                false,
            )
            .unwrap();

        let file_path = managed_dir.join("photo.png");
        fs::write(&file_path, b"vault content").unwrap();

        let image_file = omera_domain::ImageFile {
            id: None,
            folder_id: Some(managed_folder.id),
            path: file_path.to_string_lossy().to_string(),
            size_bytes: 13,
            modified_at: 1000,
            container: omera_domain::Container::Png,
            metadata: None,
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
        };
        db.upsert_file(&image_file).unwrap();

        // Attempting to copy into linked folder must fail at validation.
        let res = execute(
            &db_path,
            &[file_path.to_string_lossy().to_string()],
            Some(link_folder.id),
            Operation::Copy,
        );
        assert!(res.is_err());
        assert!(res
            .unwrap_err()
            .contains("Destination folder cannot be an external linked folder"));

        // Attempting to move into linked folder must fail at validation.
        let res_move = execute(
            &db_path,
            &[file_path.to_string_lossy().to_string()],
            Some(link_folder.id),
            Operation::Move,
        );
        assert!(res_move.is_err());
        assert!(res_move
            .unwrap_err()
            .contains("Destination folder cannot be an external linked folder"));
    }

    #[test]
    fn copy_from_linked_to_managed_folder_preserves_original() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("omera.db");
        let db = Database::connect(&db_path).unwrap();

        let link_dir = dir.path().join("linked");
        let managed_dir = dir.path().join("managed");
        fs::create_dir_all(&link_dir).unwrap();
        fs::create_dir_all(&managed_dir).unwrap();

        let link_folder = db.add_folder(&link_dir.to_string_lossy()).unwrap();
        let managed_folder = db
            .add_folder_with_mode(
                &managed_dir.to_string_lossy(),
                "managed",
                None,
                None,
                None,
                false,
            )
            .unwrap();

        let file_path = link_dir.join("photo.png");
        fs::write(&file_path, b"original content").unwrap();

        let image_file = omera_domain::ImageFile {
            id: None,
            folder_id: Some(link_folder.id),
            path: file_path.to_string_lossy().to_string(),
            size_bytes: 16,
            modified_at: 1000,
            container: omera_domain::Container::Png,
            metadata: None,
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
        };
        db.upsert_file(&image_file).unwrap();

        // Copying from linked folder to managed folder must succeed
        let res = execute(
            &db_path,
            &[file_path.to_string_lossy().to_string()],
            Some(managed_folder.id),
            Operation::Copy,
        );
        assert_eq!(res.unwrap().succeeded_count, 1);

        // Original file must remain safe and intact
        assert!(file_path.exists());
        assert_eq!(fs::read(&file_path).unwrap(), b"original content");

        // Destination file was created
        let dest_file = managed_dir.join("photo.png");
        assert!(dest_file.exists());
        assert_eq!(fs::read(&dest_file).unwrap(), b"original content");
    }

    fn insert_file(db: &Database, folder_id: i64, path: &Path) {
        let bytes = fs::read(path).unwrap_or_default();
        db.upsert_file(&omera_domain::ImageFile {
            id: None,
            folder_id: Some(folder_id),
            path: path.to_string_lossy().to_string(),
            size_bytes: bytes.len() as u64,
            modified_at: 1000,
            container: omera_domain::Container::Png,
            metadata: None,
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
        .unwrap();
    }

    #[test]
    fn trash_blocks_linked_sources_and_preserves_originals_sidecars_and_rows() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("omera.db");
        let db = Database::connect(&db_path).unwrap();

        let link_dir = dir.path().join("linked");
        let managed_dir = dir.path().join("managed");
        fs::create_dir_all(&link_dir).unwrap();
        fs::create_dir_all(&managed_dir).unwrap();
        let link_folder = db.add_folder(&link_dir.to_string_lossy()).unwrap();
        let managed_folder = db
            .add_folder_with_mode(
                &managed_dir.to_string_lossy(),
                "managed",
                None,
                None,
                None,
                false,
            )
            .unwrap();

        let linked_file = link_dir.join("photo.png");
        let linked_sidecar = link_dir.join("photo.txt");
        fs::write(&linked_file, b"linked original").unwrap();
        fs::write(&linked_sidecar, "a cat\nSteps: 20, Seed: 1").unwrap();
        insert_file(&db, link_folder.id, &linked_file);

        let managed_file = managed_dir.join("vault.png");
        fs::write(&managed_file, b"vault content").unwrap();
        insert_file(&db, managed_folder.id, &managed_file);

        for operation in [Operation::Trash, Operation::Move] {
            let preview = plan(
                &db_path,
                &[linked_file.to_string_lossy().to_string()],
                (operation == Operation::Move).then_some(managed_folder.id),
                operation,
            )
            .unwrap();
            assert_eq!(preview.allowed_count, 0);
            assert_eq!(
                preview.items[0].reason.as_deref(),
                Some(BLOCK_LINKED_SOURCE)
            );

            let result = execute(
                &db_path,
                &[linked_file.to_string_lossy().to_string()],
                (operation == Operation::Move).then_some(managed_folder.id),
                operation,
            )
            .unwrap();
            assert_eq!(result.succeeded_count, 0);
            assert_eq!(result.failed_count, 1);
            assert_eq!(result.items[0].status, FileOperationItemStatus::Failed);
            assert!(linked_file.exists());
            assert_eq!(fs::read(&linked_file).unwrap(), b"linked original");
            assert!(linked_sidecar.exists());
            assert!(db
                .get_file_by_path(&linked_file.to_string_lossy())
                .unwrap()
                .is_some());
        }

        // A mixed selection blocks only the linked item and reports it first.
        let mixed = plan(
            &db_path,
            &[
                managed_file.to_string_lossy().to_string(),
                linked_file.to_string_lossy().to_string(),
            ],
            None,
            Operation::Trash,
        )
        .unwrap();
        assert_eq!(mixed.allowed_count, 1);
        assert_eq!(mixed.blocked_count, 1);
        assert!(mixed.items[0].allowed);
        assert!(!mixed.items[1].allowed);
        assert_eq!(mixed.items[1].reason.as_deref(), Some(BLOCK_LINKED_SOURCE));
        assert!(linked_file.exists());
        assert!(linked_sidecar.exists());

        // Copy still works from a linked source and carries its owned sidecar.
        let copy = execute(
            &db_path,
            &[linked_file.to_string_lossy().to_string()],
            Some(managed_folder.id),
            Operation::Copy,
        )
        .unwrap();
        assert_eq!(copy.succeeded_count, 1);
        assert!(managed_dir.join("photo.png").exists());
        assert!(managed_dir.join("photo.txt").exists());
        assert!(linked_file.exists());
        assert!(linked_sidecar.exists());
    }

    #[test]
    fn moving_one_sibling_leaves_shared_sidecar_with_the_remaining_media() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("omera.db");
        let db = Database::connect(&db_path).unwrap();
        let source_dir = dir.path().join("source");
        let dest_dir = dir.path().join("dest");
        fs::create_dir_all(&source_dir).unwrap();
        fs::create_dir_all(&dest_dir).unwrap();
        let source_folder = db
            .add_folder_with_mode(
                &source_dir.to_string_lossy(),
                "managed",
                None,
                None,
                None,
                false,
            )
            .unwrap();
        let dest_folder = db
            .add_folder_with_mode(
                &dest_dir.to_string_lossy(),
                "managed",
                None,
                None,
                None,
                false,
            )
            .unwrap();

        let png = source_dir.join("frame.png");
        let jpg = source_dir.join("frame.jpg");
        let json = source_dir.join("frame.json");
        fs::write(&png, b"png bytes").unwrap();
        fs::write(&jpg, b"jpg bytes").unwrap();
        fs::write(&json, r#"{"prompt":"a cat","steps":20}"#).unwrap();
        insert_file(&db, source_folder.id, &png);
        insert_file(&db, source_folder.id, &jpg);

        // Moving both siblings together carries the shared sidecar once.
        let both = plan(
            &db_path,
            &[
                jpg.to_string_lossy().to_string(),
                png.to_string_lossy().to_string(),
            ],
            Some(dest_folder.id),
            Operation::Move,
        )
        .unwrap();
        assert_eq!(both.allowed_count, 2);
        let included: Vec<_> = both
            .items
            .iter()
            .flat_map(|item| item.included_sidecars.iter())
            .collect();
        assert_eq!(included.len(), 1);
        assert!(included[0].ends_with("frame.json"));

        let preview = plan(
            &db_path,
            &[png.to_string_lossy().to_string()],
            Some(dest_folder.id),
            Operation::Move,
        )
        .unwrap();
        assert!(preview.items[0].allowed);
        assert!(preview.items[0].included_sidecars.is_empty());
        assert_eq!(preview.items[0].excluded_sidecars.len(), 1);
        assert_eq!(
            preview.items[0].excluded_sidecars[0].reason,
            SIDECAR_AMBIGUOUS_OWNERSHIP
        );

        let moved = execute(
            &db_path,
            &[png.to_string_lossy().to_string()],
            Some(dest_folder.id),
            Operation::Move,
        )
        .unwrap();
        assert_eq!(moved.succeeded_count, 1);
        assert!(dest_dir.join("frame.png").exists());
        assert!(!png.exists());
        assert!(!dest_dir.join("frame.json").exists());
        assert!(json.exists());
        assert!(jpg.exists());
    }

    #[test]
    fn unrelated_same_stem_text_is_left_in_place_by_move_and_trash_plan() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("omera.db");
        let db = Database::connect(&db_path).unwrap();
        let source_dir = dir.path().join("source");
        let dest_dir = dir.path().join("dest");
        fs::create_dir_all(&source_dir).unwrap();
        fs::create_dir_all(&dest_dir).unwrap();
        let source_folder = db
            .add_folder_with_mode(
                &source_dir.to_string_lossy(),
                "managed",
                None,
                None,
                None,
                false,
            )
            .unwrap();
        let dest_folder = db
            .add_folder_with_mode(
                &dest_dir.to_string_lossy(),
                "managed",
                None,
                None,
                None,
                false,
            )
            .unwrap();

        let png = source_dir.join("frame.png");
        let notes = source_dir.join("frame.txt");
        fs::write(&png, b"png bytes").unwrap();
        fs::write(&notes, "remember to clean the lens").unwrap();
        insert_file(&db, source_folder.id, &png);

        for operation in [Operation::Move, Operation::Trash] {
            let preview = plan(
                &db_path,
                &[png.to_string_lossy().to_string()],
                (operation == Operation::Move).then_some(dest_folder.id),
                operation,
            )
            .unwrap();
            assert!(preview.items[0].allowed);
            assert!(preview.items[0].included_sidecars.is_empty());
            assert_eq!(
                preview.items[0].excluded_sidecars[0].reason,
                SIDECAR_NOT_METADATA
            );
        }

        execute(
            &db_path,
            &[png.to_string_lossy().to_string()],
            Some(dest_folder.id),
            Operation::Move,
        )
        .unwrap();
        assert!(dest_dir.join("frame.png").exists());
        assert!(!dest_dir.join("frame.txt").exists());
        assert!(notes.exists());
        assert_eq!(
            fs::read_to_string(&notes).unwrap(),
            "remember to clean the lens"
        );
    }

    #[test]
    fn report_serializes_per_file_statuses() {
        let report = FileOperationReport::from_items(
            Operation::Copy,
            Some(7),
            vec![
                FileOperationItemOutcome {
                    path: "/a.png".into(),
                    status: FileOperationItemStatus::Succeeded,
                    reason: None,
                    error: None,
                },
                FileOperationItemOutcome {
                    path: "/b.png".into(),
                    status: FileOperationItemStatus::Failed,
                    reason: Some(BLOCK_DESTINATION_EXISTS.into()),
                    error: Some("Destination already exists; original preserved".into()),
                },
            ],
            Some("/tmp/journal".into()),
        );
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["succeeded_count"], 1);
        assert_eq!(json["failed_count"], 1);
        assert_eq!(json["items"][0]["status"], "succeeded");
        assert_eq!(json["items"][1]["status"], "failed");
        assert_eq!(json["recovery_journal"], "/tmp/journal");
    }

    #[test]
    fn partial_move_reports_each_item_and_preserves_failed_source() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("omera.db");
        let db = Database::connect(&db_path).unwrap();
        let source_dir = dir.path().join("source");
        let dest_dir = dir.path().join("dest");
        fs::create_dir_all(&source_dir).unwrap();
        fs::create_dir_all(&dest_dir).unwrap();
        let source_folder = db
            .add_folder_with_mode(
                &source_dir.to_string_lossy(),
                "managed",
                None,
                None,
                None,
                false,
            )
            .unwrap();
        let dest_folder = db
            .add_folder_with_mode(
                &dest_dir.to_string_lossy(),
                "managed",
                None,
                None,
                None,
                false,
            )
            .unwrap();

        let movable = source_dir.join("movable.png");
        let collision = source_dir.join("collision.png");
        fs::write(&movable, b"move me").unwrap();
        fs::write(&collision, b"original").unwrap();
        fs::write(dest_dir.join("collision.png"), b"existing").unwrap();
        insert_file(&db, source_folder.id, &movable);
        insert_file(&db, source_folder.id, &collision);

        let report = execute(
            &db_path,
            &[
                movable.to_string_lossy().to_string(),
                collision.to_string_lossy().to_string(),
            ],
            Some(dest_folder.id),
            Operation::Move,
        )
        .unwrap();
        assert_eq!(report.succeeded_count, 1);
        assert_eq!(report.failed_count, 1);
        let moved = report
            .items
            .iter()
            .find(|item| item.path.ends_with("movable.png"))
            .unwrap();
        assert_eq!(moved.status, FileOperationItemStatus::Succeeded);
        let failed = report
            .items
            .iter()
            .find(|item| item.path.ends_with("collision.png"))
            .unwrap();
        assert_eq!(failed.status, FileOperationItemStatus::Failed);
        assert_eq!(failed.reason.as_deref(), Some(BLOCK_DESTINATION_EXISTS));
        assert!(report.recovery_journal.is_some());
        assert!(dest_dir.join("movable.png").exists());
        assert!(!movable.exists());
        assert!(
            !dest_dir.join("collision.png").exists()
                || fs::read(dest_dir.join("collision.png")).unwrap() == b"existing"
        );
        assert!(collision.exists());
    }
}
