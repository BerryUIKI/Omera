//! Tauri IPC commands exposed to the frontend.
//!
//! Each command is a thin wrapper: parse the request, call into the core
//! crates, and serialize the result. Business logic lives in the `omera-*`
//! crates, not here.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

static MODEL_CACHE_FACETS: RwLock<Option<Vec<String>>> = RwLock::new(None);
static SAMPLER_CACHE_FACETS: RwLock<Option<Vec<String>>> = RwLock::new(None);

pub fn invalidate_facet_cache() {
    if let Ok(mut lock) = MODEL_CACHE_FACETS.write() {
        *lock = None;
    }
    if let Ok(mut lock) = SAMPLER_CACHE_FACETS.write() {
        *lock = None;
    }
}

use omera_clip::{ClipEngine, ClipModelInfo};
use omera_domain::{
    plan_prompt_stacks, Album, ChangeLogEntry, ChangeLogSyncQuery, CheckpointModelStat,
    CivitaiModelInfo, CleanupQueueItem, CursorFilePage, DatabasePingResult, DatabaseStats,
    DetectedLora, ExportEstimateResult, ExportOptions, ExportSummary, FilePage, FileSortField,
    Folder, ImageFile, LibraryTransformRequest, LoraModel, MigrationOptions, MigrationSummary,
    ModelCacheEntry, MutationResult, NormalizedPath, PathResolver, PipelineDetectedPath,
    PromptInsights, PromptStackCandidate, PromptStat, SearchCriteria, SimilarityMatch,
    SortDirection, StackSummary, StorageRoot, Tag, TransformJobReceipt, TransformSpec,
};
use omera_scan::{
    execute_shared_batch_export, execute_shared_library_batch_transform, ScanStats, Scanner,
};
use omera_storage::Database;
use omera_tagger::{ModelInfo, TagPrediction, TaggerConfig, Wd14Tagger};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::AppState;

/// Diagnostics for the external-commit coherence monitor.
#[derive(Debug, Clone, Serialize)]
pub struct CoherenceStatus {
    pub database_path: String,
    pub baseline: Option<i64>,
    pub last_error: Option<String>,
}

#[tauri::command]
pub fn get_coherence_status(state: State<'_, AppState>) -> Result<CoherenceStatus, String> {
    let database_path = db(&state)?
        .path()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    Ok(CoherenceStatus {
        database_path,
        baseline: state.coherence.baseline(),
        last_error: state.coherence.last_error(),
    })
}

/// Run one monitor check immediately (window focus / diagnostics).
#[tauri::command]
pub fn check_library_coherence(state: State<'_, AppState>) -> Result<bool, String> {
    state.coherence.check().map(|check| check.changed)
}

/// Reconnect the monitor and reset its baseline (library switch / restore).
#[tauri::command]
pub fn reconnect_library_coherence(state: State<'_, AppState>) -> Result<(), String> {
    state.coherence.reset();
    Ok(())
}

/// Lock and return the shared database connection.
pub(crate) fn db<'a>(state: &'a State<'a, AppState>) -> Result<MutexGuard<'a, Database>, String> {
    state
        .db
        .lock()
        .map_err(|_| "database lock poisoned".to_string())
}

/// Lock and return the optional tagger instance.
fn tagger_guard<'a>(
    state: &'a State<'a, AppState>,
) -> Result<MutexGuard<'a, Option<Wd14Tagger>>, String> {
    state
        .tagger
        .lock()
        .map_err(|_| "tagger lock poisoned".to_string())
}

/// Lock and return the optional clip engine instance.
fn clip_guard<'a>(
    state: &'a State<'a, AppState>,
) -> Result<MutexGuard<'a, Option<ClipEngine>>, String> {
    state
        .clip
        .lock()
        .map_err(|_| "clip lock poisoned".to_string())
}

/// Resolve a user-supplied folder path to a canonical absolute path.
///
/// The Windows `\\?\` verbatim prefix produced by `canonicalize` is stripped so
/// stored paths (and the walk keys derived from them) stay readable.
fn canonicalize_folder(path: &str) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("cannot access path: {e}"))?;
    if !meta.is_dir() {
        return Err("path is not a directory".to_string());
    }
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
    let text = canonical.to_string_lossy();
    let stripped = text.strip_prefix(r"\\?\").unwrap_or(&text);
    Ok(stripped.to_string())
}

/// Diagnostics shown on the M1 shell to prove the full chain works
/// (frontend → IPC → Rust → SQLite).
#[derive(Serialize)]
pub struct AppInfo {
    /// Crate version from `Cargo.toml`.
    pub app_version: String,
    /// The SQLite `PRAGMA user_version` after migration.
    pub schema_version: i64,
    /// Absolute path of the opened database (empty for in-memory).
    pub database_path: String,
}

#[tauri::command]
pub fn get_app_info(state: State<'_, AppState>) -> Result<AppInfo, String> {
    let db = db(&state)?;
    let schema_version = db.user_version().map_err(|e| e.to_string())?;
    let database_path = db
        .path()
        .map(|p| p.display().to_string())
        .unwrap_or_default();

    Ok(AppInfo {
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        schema_version,
        database_path,
    })
}

/// Register a folder for scanning. Rejects paths that do not exist, are not
/// directories, or are already registered.
#[tauri::command]
pub fn add_folder(
    path: String,
    app_handle: AppHandle,
    state: State<'_, AppState>,
) -> Result<Folder, String> {
    add_folder_with_options(path, None, None, None, None, None, app_handle, state)
}

/// Register a folder with explicit mode ('link', 'managed', 'pipeline') and pipeline options.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn add_folder_with_options(
    path: String,
    folder_type: Option<String>,
    source_path: Option<String>,
    ingest_action: Option<String>,
    grace_period_hours: Option<i32>,
    auto_harvest: Option<bool>,
    app_handle: AppHandle,
    state: State<'_, AppState>,
) -> Result<Folder, String> {
    let ftype = folder_type.unwrap_or_else(|| "link".to_string());

    let db = db(&state)?;
    let _mutation_lock = omera_storage::mutation::begin_file_mutation(&db, "add-folder")
        .map_err(|error| error.to_string())?;
    if ftype == "managed" {
        std::fs::create_dir_all(&path)
            .map_err(|e| format!("Failed to create managed folder directory: {e}"))?;
    }
    let canonical = canonicalize_folder(&path)?;
    app_handle
        .asset_protocol_scope()
        .allow_directory(&canonical, true)
        .map_err(|e| e.to_string())?;
    if db
        .find_folder_by_path(&canonical)
        .map_err(|e| e.to_string())?
        .is_some()
    {
        return Err("folder is already added".to_string());
    }

    let src = match source_path {
        Some(s) if !s.trim().is_empty() => Some(canonicalize_folder(&s)?),
        _ => None,
    };

    let folder = db
        .add_folder_with_mode(
            &canonical,
            &ftype,
            src.as_deref(),
            ingest_action.as_deref(),
            grace_period_hours,
            auto_harvest.unwrap_or(true),
        )
        .map_err(|e| e.to_string())?;
    drop(db);
    if let Ok(mut watcher) = state.watcher.lock() {
        if let Some(watcher) = watcher.as_mut() {
            if let Err(error) = watcher.watch_folder(&folder) {
                eprintln!(
                    "could not watch newly added folder {}: {error}",
                    folder.path
                );
            }
        }
    }
    Ok(folder)
}

/// All registered folders, ordered by id.
#[tauri::command]
pub fn list_folders(state: State<'_, AppState>) -> Result<Vec<Folder>, String> {
    db(&state)?.list_folders().map_err(|e| e.to_string())
}

/// A subdirectory entry within a root folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubdirectoryEntry {
    pub name: String,
    pub path: String,
    pub has_children: bool,
    pub file_count: i64,
}

pub fn list_subdirectories_from_db(
    db: Option<&Database>,
    folder_id: i64,
    base_dir: &Path,
) -> Result<Vec<SubdirectoryEntry>, String> {
    if !base_dir.is_dir() {
        return Ok(Vec::new());
    }

    let entries = match std::fs::read_dir(base_dir) {
        Ok(e) => e,
        Err(e) => {
            return Err(format!(
                "Failed to read directory {}: {e}",
                base_dir.display()
            ))
        }
    };

    let mut result = Vec::new();

    for entry in entries.flatten() {
        let child_path = entry.path();
        if !child_path.is_dir() {
            continue;
        }

        let name = match child_path.file_name() {
            Some(n) => n.to_string_lossy().to_string(),
            None => continue,
        };

        if name.starts_with('.')
            || name.eq_ignore_ascii_case("$RECYCLE.BIN")
            || name.eq_ignore_ascii_case("System Volume Information")
        {
            continue;
        }

        let mut has_children = false;
        if let Ok(sub_entries) = std::fs::read_dir(&child_path) {
            for sub in sub_entries.flatten() {
                if let Ok(file_type) = sub.file_type() {
                    if file_type.is_dir() {
                        let sub_name = sub.file_name().to_string_lossy().to_string();
                        if !sub_name.starts_with('.') {
                            has_children = true;
                            break;
                        }
                    }
                }
            }
        }

        let clean_path = {
            let text = child_path.to_string_lossy();
            text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
        };

        let file_count = if let Some(database) = db {
            database
                .count_files_under_path(folder_id, &clean_path)
                .unwrap_or(0)
        } else {
            0
        };

        result.push(SubdirectoryEntry {
            name,
            path: clean_path,
            has_children,
            file_count,
        });
    }

    result.sort_by_key(|a| a.name.to_lowercase());
    Ok(result)
}

/// Discover and list immediate subdirectories within a folder or subfolder.
#[tauri::command]
pub async fn list_subdirectories(
    folder_id: i64,
    directory_path: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<SubdirectoryEntry>, String> {
    let (target_path_str, folder_id, db_path) = {
        let db = db(&state)?;
        let folder = db
            .find_folder_by_id(folder_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "folder not found".to_string())?;
        let path = match directory_path {
            Some(p) if !p.trim().is_empty() => p,
            _ => folder.path,
        };
        let db_path = db.path().map(|p| p.to_path_buf());
        (path, folder.id, db_path)
    };

    tauri::async_runtime::spawn_blocking(move || {
        let target_path = PathBuf::from(target_path_str);
        if let Some(db_p) = db_path {
            if let Ok(db) = Database::connect(&db_p) {
                return list_subdirectories_from_db(Some(&db), folder_id, &target_path);
            }
        }
        list_subdirectories_from_db(None, folder_id, &target_path)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Remove a folder and its indexed files.
#[tauri::command]
pub fn remove_folder(folder_id: i64, state: State<'_, AppState>) -> Result<(), String> {
    let database = db(&state)?;
    let _mutation_lock = omera_storage::mutation::begin_file_mutation(&database, "remove-folder")
        .map_err(|error| error.to_string())?;
    let folder = database
        .list_folders()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|folder| folder.id == folder_id)
        .ok_or_else(|| format!("no folder with id {folder_id}"))?;
    database
        .remove_folder(folder_id)
        .map_err(|e| e.to_string())?;
    drop(database);
    if let Ok(mut watcher) = state.watcher.lock() {
        if let Some(watcher) = watcher.as_mut() {
            if let Err(error) = watcher.unwatch_folder(&folder) {
                eprintln!(
                    "could not stop watching removed folder {}: {error}",
                    folder.path
                );
            }
        }
    }
    Ok(())
}

/// Files of a folder, ordered by path.
#[tauri::command]
pub async fn list_files(
    folder_id: i64,
    state: State<'_, AppState>,
) -> Result<Vec<ImageFile>, String> {
    db(&state)?.list_files(folder_id).map_err(|e| e.to_string())
}

/// Query indexed files with optional folder filtering and multi-criteria sorting.
#[tauri::command]
pub async fn query_files(
    folder_id: Option<i64>,
    sort: Option<FileSortField>,
    direction: Option<SortDirection>,
    state: State<'_, AppState>,
) -> Result<Vec<ImageFile>, String> {
    let sort = sort.unwrap_or(FileSortField::ModifiedAt);
    let direction = direction.unwrap_or(SortDirection::Desc);
    db(&state)?
        .query_files(folder_id, sort, direction)
        .map_err(|e| e.to_string())
}

/// Search indexed files using structured criteria.
#[tauri::command]
pub async fn search_files(
    criteria: SearchCriteria,
    state: State<'_, AppState>,
) -> Result<Vec<ImageFile>, String> {
    db(&state)?
        .search_files(&criteria)
        .map_err(|e| e.to_string())
}

/// Search a bounded result page and return its exact filtered total.
#[tauri::command]
pub async fn search_files_page(
    criteria: SearchCriteria,
    state: State<'_, AppState>,
) -> Result<FilePage, String> {
    db(&state)?
        .search_gallery_files_page(&criteria)
        .map_err(|e| e.to_string())
}

/// Search a keyset cursor paginated result page for ultra-low latency scrolling.
#[tauri::command]
pub async fn search_files_cursor_page(
    criteria: SearchCriteria,
    state: State<'_, AppState>,
) -> Result<CursorFilePage, String> {
    db(&state)?
        .search_gallery_files_cursor_page(&criteria)
        .map_err(|e| e.to_string())
}

/// Fetch one complete file record after a gallery summary is selected.
#[tauri::command]
pub fn get_file_details(file_id: i64, state: State<'_, AppState>) -> Result<ImageFile, String> {
    db(&state)?
        .get_file_by_id(file_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("no file with id {file_id}"))
}

/// Search indexed files using a parsed query string.
#[tauri::command]
pub async fn search_files_by_query(
    query: String,
    folder_id: Option<i64>,
    sort: Option<FileSortField>,
    direction: Option<SortDirection>,
    state: State<'_, AppState>,
) -> Result<Vec<ImageFile>, String> {
    let mut criteria = SearchCriteria::from_query(&query);
    if folder_id.is_some() {
        criteria.folder_id = folder_id;
    }
    if sort.is_some() {
        criteria.sort = sort;
    }
    if direction.is_some() {
        criteria.direction = direction;
    }
    db(&state)?
        .search_files(&criteria)
        .map_err(|e| e.to_string())
}

fn criteria_with_query_context(query: &str, context: SearchCriteria) -> SearchCriteria {
    let mut criteria = SearchCriteria::from_query(query);
    if context.folder_id.is_some() {
        criteria.folder_id = context.folder_id;
    }
    if context.album_id.is_some() {
        criteria.album_id = context.album_id;
    }
    if context.tag_id.is_some() {
        criteria.tag_id = context.tag_id;
    }
    if context.tag_name.is_some() {
        criteria.tag_name = context.tag_name;
    }
    if context.unfiled.is_some() {
        criteria.unfiled = context.unfiled;
    }
    if context.folder_paths.is_some() {
        criteria.folder_paths = context.folder_paths;
    }
    if context.stack_id.is_some() {
        criteria.stack_id = context.stack_id;
    }
    if context.is_favorite.is_some() {
        criteria.is_favorite = context.is_favorite;
    }
    if context.is_nsfw.is_some() {
        criteria.is_nsfw = context.is_nsfw;
    }
    if context.missing_only.is_some() {
        criteria.missing_only = context.missing_only;
    }
    criteria.sort = context.sort;
    criteria.direction = context.direction;
    criteria.limit = context.limit;
    criteria.offset = context.offset;
    criteria.cursor = context.cursor;
    criteria
}

#[cfg(test)]
mod search_context_tests {
    use super::*;
    use omera_domain::PageCursor;

    #[test]
    fn query_context_preserves_navigation_scope_and_paging() {
        let context = SearchCriteria {
            album_id: Some(7),
            is_favorite: Some(true),
            sort: Some(FileSortField::Rating),
            direction: Some(SortDirection::Desc),
            limit: Some(400),
            offset: Some(800),
            cursor: Some(PageCursor {
                sort_value: "1700000000".to_string(),
                id: 42,
            }),
            ..Default::default()
        };
        let criteria = criteria_with_query_context("model:dreamshaper fav:false", context);

        assert_eq!(criteria.model_name.as_deref(), Some("dreamshaper"));
        assert_eq!(criteria.album_id, Some(7));
        assert_eq!(criteria.is_favorite, Some(true));
        assert_eq!(criteria.sort, Some(FileSortField::Rating));
        assert_eq!(criteria.direction, Some(SortDirection::Desc));
        assert_eq!(criteria.limit, Some(400));
        assert_eq!(criteria.offset, Some(800));
        assert_eq!(
            criteria.cursor,
            Some(PageCursor {
                sort_value: "1700000000".to_string(),
                id: 42,
            })
        );
    }
}

/// Parse a free-form query and return one bounded page of matching files.
#[tauri::command]
pub async fn search_files_by_query_page(
    query: String,
    context: SearchCriteria,
    state: State<'_, AppState>,
) -> Result<FilePage, String> {
    let criteria = criteria_with_query_context(&query, context);
    db(&state)?
        .search_gallery_files_page(&criteria)
        .map_err(|e| e.to_string())
}

/// Parse a free-form query and return one bounded page of matching files using keyset cursor pagination.
#[tauri::command]
pub async fn search_files_by_query_cursor_page(
    query: String,
    context: SearchCriteria,
    state: State<'_, AppState>,
) -> Result<CursorFilePage, String> {
    let criteria = criteria_with_query_context(&query, context);
    db(&state)?
        .search_gallery_files_cursor_page(&criteria)
        .map_err(|e| e.to_string())
}

/// List stack summaries for the same filtered context as the gallery.
#[tauri::command]
pub fn list_filtered_stacks(
    query: String,
    context: SearchCriteria,
    state: State<'_, AppState>,
) -> Result<Vec<StackSummary>, String> {
    let criteria = criteria_with_query_context(&query, context);
    db(&state)?
        .list_filtered_stacks(&criteria)
        .map_err(|error| error.to_string())
}

/// Fetch only stack members that remain inside the current filtered context.
#[tauri::command]
pub fn get_filtered_stack_members(
    stack_id: String,
    query: String,
    mut context: SearchCriteria,
    state: State<'_, AppState>,
) -> Result<Vec<ImageFile>, String> {
    context.stack_id = Some(stack_id);
    context.limit = None;
    context.offset = None;
    let criteria = criteria_with_query_context(&query, context);
    db(&state)?
        .search_gallery_files_page(&criteria)
        .map(|page| page.items)
        .map_err(|error| error.to_string())
}

/// List distinct model names present in indexed metadata.
#[tauri::command]
pub fn list_distinct_models(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    if let Ok(guard) = MODEL_CACHE_FACETS.read() {
        if let Some(cached) = guard.as_ref() {
            return Ok(cached.clone());
        }
    }
    let models = db(&state)?
        .list_distinct_models()
        .map_err(|e| e.to_string())?;
    if let Ok(mut guard) = MODEL_CACHE_FACETS.write() {
        *guard = Some(models.clone());
    }
    Ok(models)
}

/// List distinct sampler names present in indexed metadata.
#[tauri::command]
pub fn list_distinct_samplers(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    if let Ok(guard) = SAMPLER_CACHE_FACETS.read() {
        if let Some(cached) = guard.as_ref() {
            return Ok(cached.clone());
        }
    }
    let samplers = db(&state)?
        .list_distinct_samplers()
        .map_err(|e| e.to_string())?;
    if let Ok(mut guard) = SAMPLER_CACHE_FACETS.write() {
        *guard = Some(samplers.clone());
    }
    Ok(samplers)
}

/// Update user rating (1–10, or null to clear) for an image file.
#[tauri::command]
pub fn set_file_rating(
    file_id: i64,
    rating: Option<u8>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    db(&state)?
        .set_file_rating(file_id, rating)
        .map_err(|e| e.to_string())
}

/// Update user rating (1–10, or null to clear) for multiple image files.
#[tauri::command]
pub fn set_files_rating(
    file_ids: Vec<i64>,
    rating: Option<u8>,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    db(&state)?
        .set_files_rating(&file_ids, rating)
        .map_err(|e| e.to_string())
}

// --- Albums ---

/// Create a new album.
#[tauri::command]
pub fn create_album(
    name: String,
    description: Option<String>,
    state: State<'_, AppState>,
) -> Result<Album, String> {
    db(&state)?
        .create_album(&name, description.as_deref())
        .map_err(|e| e.to_string())
}

/// Retrieve an album by ID.
#[tauri::command]
pub fn get_album(id: i64, state: State<'_, AppState>) -> Result<Option<Album>, String> {
    db(&state)?.get_album(id).map_err(|e| e.to_string())
}

/// List all albums.
#[tauri::command]
pub fn list_albums(state: State<'_, AppState>) -> Result<Vec<Album>, String> {
    db(&state)?.list_albums().map_err(|e| e.to_string())
}

/// Rename an album.
#[tauri::command]
pub fn rename_album(id: i64, new_name: String, state: State<'_, AppState>) -> Result<(), String> {
    db(&state)?
        .rename_album(id, &new_name)
        .map_err(|e| e.to_string())
}

/// Delete an album.
#[tauri::command]
pub fn delete_album(id: i64, state: State<'_, AppState>) -> Result<(), String> {
    db(&state)?.delete_album(id).map_err(|e| e.to_string())
}

/// Add a file to an album.
#[tauri::command]
pub fn add_file_to_album(
    album_id: i64,
    file_id: i64,
    state: State<'_, AppState>,
) -> Result<(), String> {
    db(&state)?
        .add_file_to_album(album_id, file_id)
        .map_err(|e| e.to_string())
}

/// Add multiple files to an album.
#[tauri::command]
pub fn add_files_to_album(
    album_id: i64,
    file_ids: Vec<i64>,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    db(&state)?
        .add_files_to_album(album_id, &file_ids)
        .map_err(|e| e.to_string())
}

/// Remove a file from an album.
#[tauri::command]
pub fn remove_file_from_album(
    album_id: i64,
    file_id: i64,
    state: State<'_, AppState>,
) -> Result<(), String> {
    db(&state)?
        .remove_file_from_album(album_id, file_id)
        .map_err(|e| e.to_string())
}

/// Remove multiple files from an album.
#[tauri::command]
pub fn remove_files_from_album(
    album_id: i64,
    file_ids: Vec<i64>,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    db(&state)?
        .remove_files_from_album(album_id, &file_ids)
        .map_err(|e| e.to_string())
}

/// Count files in an album.
#[tauri::command]
pub fn count_album_files(album_id: i64, state: State<'_, AppState>) -> Result<i64, String> {
    db(&state)?
        .count_album_files(album_id)
        .map_err(|e| e.to_string())
}

/// Return file counts grouped by album ID.
#[tauri::command]
pub fn get_album_counts(state: State<'_, AppState>) -> Result<HashMap<i64, i64>, String> {
    db(&state)?
        .album_counts()
        .map_err(|error| error.to_string())
}

/// List files in an album.
#[tauri::command]
pub fn list_album_files(
    album_id: i64,
    state: State<'_, AppState>,
) -> Result<Vec<ImageFile>, String> {
    db(&state)?
        .list_album_files(album_id)
        .map_err(|e| e.to_string())
}

/// Ingest external files into a managed vault folder and optionally associate with an album and transcode.
#[tauri::command]
pub async fn import_files_to_managed_vault(
    file_paths: Vec<String>,
    target_folder_id: Option<i64>,
    target_album_id: Option<i64>,
    transform_spec: Option<TransformSpec>,
    app_handle: AppHandle,
) -> Result<Vec<i64>, String> {
    // Open a worker-owned connection so image IO/transform never holds the
    // shared application database mutex (and never blocks reads or metadata).
    let db_path = {
        let state = app_handle.state::<AppState>();
        let guard = db(&state)?;
        let path = guard.path().ok_or("Database has no path")?.to_path_buf();
        path
    };
    tauri::async_runtime::spawn_blocking(move || {
        let db = Database::connect(&db_path).map_err(|e| e.to_string())?;
        import_files_to_managed_vault_inner(
            &db,
            &file_paths,
            target_folder_id,
            target_album_id,
            transform_spec.as_ref(),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

pub fn import_files_to_managed_vault_inner(
    db: &Database,
    file_paths: &[String],
    target_folder_id: Option<i64>,
    target_album_id: Option<i64>,
    transform_spec: Option<&TransformSpec>,
) -> Result<Vec<i64>, String> {
    if file_paths.is_empty() {
        return Ok(Vec::new());
    }

    let _mutation_lock = omera_storage::mutation::begin_file_mutation(db, "import")
        .map_err(|error| error.to_string())?;

    let target_id = if let Some(id) = target_folder_id {
        // Enforce target folder is managed and exists
        let folder = omera_scan::validate_managed_destination_folder(db, id)?;
        folder.id
    } else {
        let folders = db.list_folders().map_err(|e| e.to_string())?;
        folders
            .into_iter()
            .find(|f| f.folder_type == "managed")
            .map(|f| f.id)
            .ok_or_else(|| {
                "No managed vault folder found. Please create a managed vault folder first."
                    .to_string()
            })?
    };

    let imported_ids = omera_scan::import_files_to_managed_folder_locked(
        db,
        file_paths,
        target_id,
        transform_spec,
    )?;

    if let Some(album_id) = target_album_id {
        for &file_id in &imported_ids {
            db.add_file_to_album(album_id, file_id)
                .map_err(|e| e.to_string())?;
        }
    }

    Ok(imported_ids)
}

// --- Tags ---

/// Create a tag.
#[tauri::command]
pub fn create_tag(
    name: String,
    color: Option<String>,
    state: State<'_, AppState>,
) -> Result<Tag, String> {
    db(&state)?
        .create_tag(&name, color.as_deref())
        .map_err(|e| e.to_string())
}

/// List all tags.
#[tauri::command]
pub fn list_tags(state: State<'_, AppState>) -> Result<Vec<Tag>, String> {
    db(&state)?.list_tags().map_err(|e| e.to_string())
}

/// Delete a tag.
#[tauri::command]
pub fn delete_tag(id: i64, state: State<'_, AppState>) -> Result<(), String> {
    db(&state)?.delete_tag(id).map_err(|e| e.to_string())
}

/// Tag a single file.
#[tauri::command]
pub fn tag_file(file_id: i64, tag_id: i64, state: State<'_, AppState>) -> Result<(), String> {
    db(&state)?
        .tag_file(file_id, tag_id)
        .map_err(|e| e.to_string())
}

/// Tag multiple files.
#[tauri::command]
pub fn tag_files(
    file_ids: Vec<i64>,
    tag_id: i64,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    db(&state)?
        .tag_files(&file_ids, tag_id)
        .map_err(|e| e.to_string())
}

/// Untag a file.
#[tauri::command]
pub fn untag_file(file_id: i64, tag_id: i64, state: State<'_, AppState>) -> Result<(), String> {
    db(&state)?
        .untag_file(file_id, tag_id)
        .map_err(|e| e.to_string())
}

/// Untag multiple files.
#[tauri::command]
pub fn untag_files(
    file_ids: Vec<i64>,
    tag_id: i64,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    db(&state)?
        .untag_files(&file_ids, tag_id)
        .map_err(|e| e.to_string())
}

/// Get file counts grouped by tag ID.
#[tauri::command]
pub fn get_tag_counts(state: State<'_, AppState>) -> Result<HashMap<i64, i64>, String> {
    db(&state)?.tag_counts().map_err(|e| e.to_string())
}

/// Get tags attached to a file.
#[tauri::command]
pub fn get_file_tags(file_id: i64, state: State<'_, AppState>) -> Result<Vec<Tag>, String> {
    db(&state)?
        .get_file_tags(file_id)
        .map_err(|e| e.to_string())
}

/// List files with a specific tag.
#[tauri::command]
pub fn list_files_by_tag(
    tag_id: i64,
    state: State<'_, AppState>,
) -> Result<Vec<ImageFile>, String> {
    db(&state)?
        .list_files_by_tag(tag_id)
        .map_err(|e| e.to_string())
}

// --- Favorites & NSFW ---

/// Set favorite status for a single file.
#[tauri::command]
pub fn set_file_favorite(
    file_id: i64,
    is_favorite: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    db(&state)?
        .set_file_favorite(file_id, is_favorite)
        .map_err(|e| e.to_string())
}

/// Set favorite status for multiple files.
#[tauri::command]
pub fn set_files_favorite(
    file_ids: Vec<i64>,
    is_favorite: bool,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    db(&state)?
        .set_files_favorite(&file_ids, is_favorite)
        .map_err(|e| e.to_string())
}

/// Set NSFW status for a single file.
#[tauri::command]
pub fn set_file_nsfw(
    file_id: i64,
    is_nsfw: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    db(&state)?
        .set_file_nsfw(file_id, is_nsfw)
        .map_err(|e| e.to_string())
}

/// Set NSFW status for multiple files.
#[tauri::command]
pub fn set_files_nsfw(
    file_ids: Vec<i64>,
    is_nsfw: bool,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    db(&state)?
        .set_files_nsfw(&file_ids, is_nsfw)
        .map_err(|e| e.to_string())
}

// --- Prompt Stats ---

#[tauri::command]
pub async fn get_prompt_insights(
    limit: usize,
    app_handle: AppHandle,
) -> Result<PromptInsights, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_handle.state::<AppState>();
        let database = state
            .db
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        database
            .get_prompt_insights(limit)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Get frequency statistics for prompt tags.
#[tauri::command]
pub fn get_prompt_stats(
    is_negative: bool,
    limit: usize,
    state: State<'_, AppState>,
) -> Result<Vec<PromptStat>, String> {
    db(&state)?
        .get_prompt_stats(is_negative, limit)
        .map_err(|e| e.to_string())
}

/// Aggregated file counts across the library and per folder.
#[derive(Serialize)]
pub struct LibraryCounts {
    pub total: i64,
    pub folders: HashMap<i64, i64>,
    pub favorites: i64,
    pub nsfw: i64,
}

/// Get file counts per folder plus total indexed files across all folders.
#[tauri::command]
pub fn get_library_counts(state: State<'_, AppState>) -> Result<LibraryCounts, String> {
    let db = db(&state)?;
    let (total, favorites, nsfw) = db.get_library_summary_counts().map_err(|e| e.to_string())?;
    let folders = db.get_folder_file_counts().map_err(|e| e.to_string())?;
    Ok(LibraryCounts {
        total,
        folders,
        favorites,
        nsfw,
    })
}

/// Scan a folder on a blocking thread, emitting `scan-progress` events as it
/// goes. Returns the final [`ScanStats`].
///
/// The scanner opens its own database connection, so the shell's connection
/// (used by read commands) is never blocked by a long scan.
#[tauri::command]
pub async fn scan_folder(
    app: AppHandle,
    folder_id: i64,
    state: State<'_, AppState>,
) -> Result<ScanStats, String> {
    run_scan(app, folder_id, state, false).await
}

/// Re-extract metadata from every file in a folder, ignoring the incremental
/// cache. Use after a metadata-parser update so already-indexed files get the
/// current extractor's output.
#[tauri::command]
pub async fn rebuild_metadata(
    app: AppHandle,
    folder_id: i64,
    state: State<'_, AppState>,
) -> Result<ScanStats, String> {
    run_scan(app, folder_id, state, true).await
}

/// Shared scan runner: snapshots the folder path and database path while the
/// lock is held, then spawns a [`Scanner`] on a blocking thread. `forced` makes
/// the scanner bypass the incremental cache (used by `rebuild_metadata`).
async fn run_scan(
    app: AppHandle,
    folder_id: i64,
    state: State<'_, AppState>,
    forced: bool,
) -> Result<ScanStats, String> {
    // Snapshot the folder path and database path while the lock is held, then
    // release it before spawning the scan thread.
    let (root, db_path) = {
        let db = db(&state)?;
        let folder = db
            .list_folders()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|f| f.id == folder_id)
            .ok_or_else(|| format!("no folder with id {folder_id}"))?;
        let db_path = db
            .path()
            .ok_or_else(|| "in-memory database cannot be scanned".to_string())?
            .to_path_buf();
        (folder.path, db_path)
    };

    let scanner = if forced {
        Scanner::with_forced_extractor(db_path)
    } else {
        Scanner::with_default_extractor(db_path)
    };
    let stats = tauri::async_runtime::spawn_blocking(move || {
        scanner
            .scan_folder(folder_id, Path::new(&root), |progress| {
                let _ = app.emit("scan-progress", progress);
            })
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;

    invalidate_facet_cache();
    Ok(stats)
}

// --- Checkpoints and Model Cache ---

/// Get list of indexed checkpoint models and their occurrence counts.
#[tauri::command]
pub fn get_checkpoint_models(
    state: State<'_, AppState>,
) -> Result<Vec<CheckpointModelStat>, String> {
    db(&state)?
        .get_checkpoint_models()
        .map_err(|e| e.to_string())
}

/// Import A1111 cache.json or custom model hash mapping JSON file.
#[tauri::command]
pub fn import_model_cache_file(path: String, state: State<'_, AppState>) -> Result<usize, String> {
    let content = std::fs::read_to_string(&path)
        .map_err(|e| format!("failed to read cache file at {path}: {e}"))?;

    let root: serde_json::Value = serde_json::from_str(&content)
        .map_err(|e| format!("failed to parse JSON in cache file: {e}"))?;

    let mut entries = Vec::new();

    if let Some(obj) = root.as_object() {
        for (key, val) in obj {
            if let Some(item_obj) = val.as_object() {
                // A1111 format: key = "checkpoint/name [hash]", val = { "model_name": ..., "hash": ..., "sha256": ... }
                let hash = item_obj
                    .get("hash")
                    .and_then(|v| v.as_str())
                    .or_else(|| {
                        item_obj
                            .get("hashes")
                            .and_then(|h| h.get("SHA256"))
                            .and_then(|v| v.as_str())
                    })
                    .unwrap_or(key.as_str());

                let name = item_obj
                    .get("model_name")
                    .or_else(|| item_obj.get("filename"))
                    .or_else(|| item_obj.get("title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(key.as_str());

                let title = item_obj
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let sha256 = item_obj
                    .get("sha256")
                    .and_then(|v| v.as_str())
                    .or_else(|| {
                        item_obj
                            .get("hashes")
                            .and_then(|h| h.get("SHA256"))
                            .and_then(|v| v.as_str())
                    })
                    .map(|s| s.to_string());

                entries.push(ModelCacheEntry {
                    hash: hash.to_string(),
                    name: name.to_string(),
                    title,
                    sha256,
                });
            } else if let Some(str_val) = val.as_str() {
                // Simple { "hash": "model_name" } map
                entries.push(ModelCacheEntry {
                    hash: key.clone(),
                    name: str_val.to_string(),
                    title: None,
                    sha256: if key.len() == 64 {
                        Some(key.clone())
                    } else {
                        None
                    },
                });
            }
        }
    } else if let Some(arr) = root.as_array() {
        for item in arr {
            if let Ok(entry) = serde_json::from_value::<ModelCacheEntry>(item.clone()) {
                entries.push(entry);
            }
        }
    }

    db(&state)?
        .import_model_cache(&entries)
        .map_err(|e| e.to_string())
}

/// Resolve a model name from its short hash or SHA256.
#[tauri::command]
pub fn resolve_model_hash(
    hash: String,
    state: State<'_, AppState>,
) -> Result<Option<ModelCacheEntry>, String> {
    db(&state)?
        .resolve_model_hash(&hash)
        .map_err(|e| e.to_string())
}

/// List all entries in model cache.
#[tauri::command]
pub fn list_model_cache(state: State<'_, AppState>) -> Result<Vec<ModelCacheEntry>, String> {
    db(&state)?.list_model_cache().map_err(|e| e.to_string())
}

/// Look up a model hash on Civitai, using the local cache unless `refresh` is set.
///
/// Returns `None` when Civitai has no model version for the supplied hash (or
/// its local SHA256 alias). Network and rate-limit failures are errors so the
/// UI can distinguish them from a genuine miss.
#[tauri::command]
pub async fn lookup_civitai_model(
    app: AppHandle,
    hash: String,
    refresh: bool,
) -> Result<Option<CivitaiModelInfo>, String> {
    let normalized = hash.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Err("Model hash is required for a Civitai lookup".into());
    }
    if !normalized
        .chars()
        .all(|character| character.is_ascii_alphanumeric())
    {
        return Err("Model hash contains unsupported characters".into());
    }

    if !refresh {
        let cached = {
            let state = app.state::<AppState>();
            let database = db(&state)?;
            database
                .get_civitai_cache(&normalized)
                .map_err(|e| e.to_string())?
        };
        if cached.is_some() {
            return Ok(cached);
        }
    }

    let cached_entry = {
        let state = app.state::<AppState>();
        let database = db(&state)?;
        database
            .resolve_model_hash(&normalized)
            .map_err(|e| e.to_string())?
    };

    let mut candidates = vec![normalized.clone()];
    if let Some(entry) = cached_entry {
        for candidate in [Some(entry.hash), entry.sha256].into_iter().flatten() {
            let candidate = candidate.trim().to_ascii_lowercase();
            if !candidate.is_empty() && !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
    }

    let info = tauri::async_runtime::spawn_blocking(move || crate::civitai::lookup(&candidates))
        .await
        .map_err(|e| format!("Civitai lookup task failed: {e}"))??;

    match info {
        Some(mut info) => {
            // Keep the caller's hash as the cache key even when Civitai was
            // reached through a SHA256 alias from the local model cache.
            info.hash = normalized.clone();
            let state = app.state::<AppState>();
            let database = db(&state)?;
            database
                .upsert_civitai_cache(&info)
                .map_err(|e| e.to_string())?;
            Ok(Some(info))
        }
        None => {
            let state = app.state::<AppState>();
            let database = db(&state)?;
            database
                .delete_civitai_cache(&normalized)
                .map_err(|e| e.to_string())?;
            Ok(None)
        }
    }
}

/// Read a cached Civitai lookup by hash without touching the network.
#[tauri::command]
pub fn get_civitai_cache(
    hash: String,
    state: State<'_, AppState>,
) -> Result<Option<CivitaiModelInfo>, String> {
    db(&state)?
        .get_civitai_cache(&hash)
        .map_err(|e| e.to_string())
}

/// List every cached Civitai lookup.
#[tauri::command]
pub fn list_civitai_cache(state: State<'_, AppState>) -> Result<Vec<CivitaiModelInfo>, String> {
    db(&state)?.list_civitai_cache().map_err(|e| e.to_string())
}

/// Download and cache the preview image for a previously cached lookup.
#[tauri::command]
pub async fn fetch_civitai_preview(app: AppHandle, hash: String) -> Result<Option<String>, String> {
    let normalized = hash.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Err("Model hash is required to fetch a Civitai preview".into());
    }
    let preview_url = {
        let state = app.state::<AppState>();
        let database = db(&state)?;
        database
            .get_civitai_cache(&normalized)
            .map_err(|e| e.to_string())?
            .and_then(|info| info.preview_url)
    };
    let Some(preview_url) = preview_url else {
        return Ok(None);
    };
    let cache_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("civitai");
    let preview_hash = normalized.clone();
    let path = tauri::async_runtime::spawn_blocking(move || {
        crate::civitai::download_preview(&preview_url, &preview_hash, &cache_dir)
    })
    .await
    .map_err(|e| format!("Civitai preview task failed: {e}"))??;
    Ok(Some(path.to_string_lossy().to_string()))
}

/// Apply cached Civitai trigger words, description and preview to a LoRA entry.
#[tauri::command]
pub fn apply_civitai_to_lora(
    lora_id: i64,
    hash: String,
    state: State<'_, AppState>,
) -> Result<LoraModel, String> {
    let database = db(&state)?;
    let info = database
        .get_civitai_cache(&hash)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Look up this model on Civitai before applying its metadata".to_string())?;
    let mut lora = database
        .get_lora(lora_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("No LoRA with id {lora_id}"))?;

    for word in info.trained_words {
        if !lora
            .trigger_words
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&word))
        {
            lora.trigger_words.push(word);
        }
    }
    if let Some(description) = info.description.filter(|value| !value.trim().is_empty()) {
        lora.description = Some(description);
    }
    if info.preview_url.is_some() {
        lora.preview_url = info.preview_url;
    }
    if lora
        .hash
        .as_deref()
        .is_none_or(|value| value.trim().is_empty())
    {
        lora.hash = Some(info.hash);
    }
    database.save_lora(&lora).map_err(|e| e.to_string())
}

// --- File Operations & Drag-and-Drop ---

/// Preview a copy/move/trash request: which items are blocked (linked read-only
/// sources, collisions) and which sidecars travel or stay, without touching disk.
#[tauri::command]
pub async fn plan_file_operation(
    file_paths: Vec<String>,
    target_folder_id: Option<i64>,
    operation: omera_scan::file_operations::Operation,
    state: State<'_, AppState>,
) -> Result<omera_scan::file_operations::FileOperationPlan, String> {
    let database_path = db(&state)?
        .path()
        .ok_or("Database has no path")?
        .to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        omera_scan::file_operations::plan(&database_path, &file_paths, target_folder_id, operation)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())
}

/// Move files and their sidecars to a target indexed folder, updating database paths.
#[tauri::command]
pub async fn move_files(
    file_paths: Vec<String>,
    target_folder_id: i64,
    state: State<'_, AppState>,
) -> Result<omera_scan::file_operations::FileOperationReport, String> {
    let database_path = db(&state)?
        .path()
        .ok_or("Database has no path")?
        .to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        omera_scan::file_operations::execute(
            &database_path,
            &file_paths,
            Some(target_folder_id),
            omera_scan::file_operations::Operation::Move,
        )
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())
}

/// Copy files and their sidecars to a target indexed folder, inserting new database rows.
#[tauri::command]
pub async fn copy_files(
    file_paths: Vec<String>,
    target_folder_id: i64,
    state: State<'_, AppState>,
) -> Result<omera_scan::file_operations::FileOperationReport, String> {
    let database_path = db(&state)?
        .path()
        .ok_or("Database has no path")?
        .to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        omera_scan::file_operations::execute(
            &database_path,
            &file_paths,
            Some(target_folder_id),
            omera_scan::file_operations::Operation::Copy,
        )
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())
}

/// Safely move files and sidecars to the system Trash / Recycle Bin and remove from DB.
#[tauri::command]
pub async fn trash_files(
    file_paths: Vec<String>,
    state: State<'_, AppState>,
) -> Result<omera_scan::file_operations::FileOperationReport, String> {
    let database_path = db(&state)?
        .path()
        .ok_or("Database has no path")?
        .to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        omera_scan::file_operations::execute(
            &database_path,
            &file_paths,
            None,
            omera_scan::file_operations::Operation::Trash,
        )
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())
}

/// Reveal the selected file in the system file manager (Finder / Explorer / Files).
#[tauri::command]
pub fn reveal_in_file_manager(path: String) -> Result<(), String> {
    let p = Path::new(&path);
    if !p.exists() {
        return Err(format!("File does not exist: {path}"));
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("Failed to open Finder: {e}"))?;
    }

    #[cfg(target_os = "windows")]
    {
        if path.contains('"') {
            return Err("Path contains invalid characters for Explorer".to_string());
        }
        std::process::Command::new("explorer")
            .arg(format!("/select,\"{path}\""))
            .spawn()
            .map_err(|e| format!("Failed to open Explorer: {e}"))?;
    }

    #[cfg(target_os = "linux")]
    {
        let parent = p.parent().unwrap_or(p);
        std::process::Command::new("xdg-open")
            .arg(parent)
            .spawn()
            .map_err(|e| format!("Failed to open file manager: {e}"))?;
    }

    Ok(())
}

// --- Database Maintenance ---

/// Run SQLite VACUUM and optimize to compact database and reclaim unused disk pages.
#[tauri::command]
pub async fn vacuum_database(app_handle: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_handle.state::<AppState>();
        let db_guard = db(&state)?;
        let _mutation_lock = omera_storage::mutation::begin_file_mutation(&db_guard, "vacuum")
            .map_err(|e| e.to_string())?;
        db_guard.vacuum_database().map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Backup the current database to a designated file destination via VACUUM INTO.
#[tauri::command]
pub async fn backup_database(
    destination_path: String,
    app_handle: AppHandle,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_handle.state::<AppState>();
        let db_guard = db(&state)?;
        let _mutation_lock = omera_storage::mutation::begin_file_mutation(&db_guard, "backup")
            .map_err(|e| e.to_string())?;
        db_guard
            .backup_database(&destination_path)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Retrieve database storage and table statistics.
#[tauri::command]
pub fn get_database_stats(state: State<'_, AppState>) -> Result<DatabaseStats, String> {
    db(&state)?.get_database_stats().map_err(|e| e.to_string())
}

/// Resolve the canonical active SQLite library database path for Omera.
pub fn active_database_path(data_dir: &Path) -> Result<PathBuf, String> {
    omera_storage::library_location::database_path(data_dir)
}

/// Select a verified copy of the current library and reopen it on restart.
#[tauri::command]
pub async fn set_library_directory(
    directory: String,
    complete_setup: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let active = db(&state)?
        .path()
        .ok_or("Active library path is unavailable")?
        .to_path_buf();
    let coordinator = state.migration_coordinator.clone();
    let changed = tauri::async_runtime::spawn_blocking(move || {
        let _operation = coordinator.lock().map_err(|e| e.to_string())?;
        let config_path = data_dir.join("config.json");
        let completion = if complete_setup == Some(true) {
            let mut config = crate::config_store::load(&config_path)?;
            config.has_completed_omera_setup = true;
            config.has_completed_onboarding = true;
            Some(config)
        } else {
            None
        };
        let library =
            omera_storage::locks::library_identity_hash(&active).map_err(|e| e.to_string())?;
        let _lock = omera_storage::locks::try_acquire(
            &active,
            omera_storage::locks::LockClass::SchemaRecovery,
            "library-switch",
            &library,
        )
        .map_err(|e| e.to_string())?;
        let selected = omera_storage::library_location::copy_and_select(
            &data_dir,
            Path::new(&directory),
            &active,
        )?;
        if let Some(config) = completion {
            if let Err(error) = crate::config_store::save(&config_path, config) {
                omera_storage::library_location::select_database(&data_dir, &active)?;
                return Err(error);
            }
        }
        Ok::<_, String>(selected != active)
    })
    .await
    .map_err(|e| e.to_string())??;
    if changed {
        app.restart();
    }
    Ok(())
}

/// Restore database from a backup file, verifying integrity and reloading connection.
#[tauri::command]
pub async fn restore_database(source_path: String, app_handle: AppHandle) -> Result<(), String> {
    let data_dir = app_handle
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?;
    let active = active_database_path(&data_dir)?;
    tauri::async_runtime::spawn_blocking(move || {
        omera_storage::recovery::stage_restore(Path::new(&source_path), &active)
    })
    .await
    .map_err(|e| e.to_string())??;
    app_handle.restart();
}

// --- Storage Roots & Path Resolution Commands ---

#[tauri::command]
pub fn list_storage_roots(state: State<'_, AppState>) -> Result<Vec<StorageRoot>, String> {
    db(&state)?.list_storage_roots().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_storage_root(
    root_uuid: String,
    state: State<'_, AppState>,
) -> Result<Option<StorageRoot>, String> {
    db(&state)?
        .get_storage_root(&root_uuid)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn create_storage_root(root: StorageRoot, state: State<'_, AppState>) -> Result<(), String> {
    db(&state)?
        .create_storage_root(&root)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_storage_root(root: StorageRoot, state: State<'_, AppState>) -> Result<(), String> {
    db(&state)?
        .update_storage_root(&root)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_storage_root(root_uuid: String, state: State<'_, AppState>) -> Result<(), String> {
    db(&state)?
        .delete_storage_root(&root_uuid)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn resolve_normalized_path(
    root_uuid: String,
    relative_path: String,
    app: AppHandle,
) -> Result<Option<String>, String> {
    let cfg = get_app_config(app)?;
    let resolver = PathResolver::from_mappings(cfg.root_mappings);
    Ok(resolver
        .resolve_absolute(&root_uuid, &relative_path)
        .map(|p| p.to_string_lossy().to_string()))
}

#[tauri::command]
pub fn relativize_local_path(
    absolute_path: String,
    app: AppHandle,
) -> Result<Option<NormalizedPath>, String> {
    let cfg = get_app_config(app)?;
    let resolver = PathResolver::from_mappings(cfg.root_mappings);
    Ok(resolver.relativize(Path::new(&absolute_path)))
}

// --- Real-time Change Log & OCC Commands ---

#[tauri::command]
pub fn fetch_change_log(
    query: ChangeLogSyncQuery,
    state: State<'_, AppState>,
) -> Result<Vec<ChangeLogEntry>, String> {
    db(&state)?.fetch_changes(&query).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn record_change_event(
    event_type: String,
    entity_id: i64,
    secondary_id: Option<String>,
    client_id: String,
    payload: Option<String>,
    state: State<'_, AppState>,
) -> Result<i64, String> {
    db(&state)?
        .record_change(
            &event_type,
            entity_id,
            secondary_id.as_deref(),
            &client_id,
            payload.as_deref(),
        )
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_file_rating_occ(
    file_id: i64,
    rating: Option<u8>,
    expected_version: Option<i64>,
    client_id: String,
    state: State<'_, AppState>,
) -> Result<MutationResult, String> {
    db(&state)?
        .set_file_rating_occ(file_id, rating, expected_version, &client_id)
        .map_err(|e| e.to_string())
}

/// Test connection and measure ping latency for local SQLite or remote MySQL / PostgreSQL databases.
#[tauri::command]
pub fn test_database_connection(
    backend: String,
    connection_url: String,
    state: State<'_, AppState>,
) -> Result<DatabasePingResult, String> {
    let backend_lower = backend.trim().to_lowercase();
    let start = std::time::Instant::now();

    match backend_lower.as_str() {
        "sqlite" => {
            let db = db(&state)?;
            let stats = db.get_database_stats().map_err(|e| e.to_string())?;
            let latency_ms = start.elapsed().as_millis() as u64;
            Ok(DatabasePingResult {
                success: true,
                latency_ms,
                backend: "sqlite".to_string(),
                message: format!(
                    "Local SQLite connected ({file_count} assets indexed).",
                    file_count = stats.file_count
                ),
            })
        }
        "mysql" | "postgres" | "postgresql" => {
            let default_port = if backend_lower == "mysql" { 3306 } else { 5432 };
            let trimmed = connection_url.trim();
            if trimmed.is_empty() {
                return Ok(DatabasePingResult {
                    success: false,
                    latency_ms: 0,
                    backend: backend_lower,
                    message: "Connection URL is empty.".to_string(),
                });
            }

            let without_scheme = trimmed
                .strip_prefix("mysql://")
                .or_else(|| trimmed.strip_prefix("postgres://"))
                .or_else(|| trimmed.strip_prefix("postgresql://"))
                .unwrap_or(trimmed);

            let without_auth = without_scheme
                .rsplit_once('@')
                .map(|(_, host_part)| host_part)
                .unwrap_or(without_scheme);

            let host_port_part = without_auth
                .split_once('/')
                .map(|(host_part, _)| host_part)
                .unwrap_or(without_auth);

            let (host, port) = if let Some((h, p)) = host_port_part.split_once(':') {
                (h, p.parse::<u16>().unwrap_or(default_port))
            } else {
                (host_port_part, default_port)
            };

            let socket_addr_str = format!("{host}:{port}");
            use std::net::ToSocketAddrs;
            let addrs = socket_addr_str
                .to_socket_addrs()
                .map_err(|e| format!("Failed to resolve hostname {host}: {e}"))?;

            let mut connected = false;
            let mut last_err = String::new();

            for addr in addrs {
                match std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(3))
                {
                    Ok(_) => {
                        connected = true;
                        break;
                    }
                    Err(e) => {
                        last_err = e.to_string();
                    }
                }
            }

            let latency_ms = start.elapsed().as_millis() as u64;
            if connected {
                Ok(DatabasePingResult {
                    success: true,
                    latency_ms,
                    backend: backend_lower,
                    message: format!("Host reachable at {host}:{port} ({latency_ms} ms ping)."),
                })
            } else {
                Ok(DatabasePingResult {
                    success: false,
                    latency_ms,
                    backend: backend_lower,
                    message: format!("Connection failed to {host}:{port}: {last_err}"),
                })
            }
        }
        other => Err(format!("Unsupported database backend: {other}")),
    }
}

/// Export current local SQLite database into a standalone SQL migration file for MySQL or PostgreSQL.
#[tauri::command]
pub fn export_sqlite_to_central_migration(
    options: MigrationOptions,
    state: State<'_, AppState>,
) -> Result<MigrationSummary, String> {
    db(&state)?
        .export_central_migration_sql(&options)
        .map_err(|e| e.to_string())
}

/// Batch export, transcode, sanitize, and package selected media files.
#[tauri::command]
pub async fn export_files_batch(
    options: ExportOptions,
    app_handle: AppHandle,
) -> Result<ExportSummary, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_handle.state::<AppState>();
        let _mutation_lock = {
            let guard = state
                .db
                .lock()
                .map_err(|_| "database lock poisoned".to_string())?;
            omera_storage::mutation::begin_file_mutation(&guard, "export")
                .map_err(|e| e.to_string())?
        };
        let app_emit = app_handle.clone();
        execute_shared_batch_export(&state.db, &options, move |progress| {
            let _ = app_emit.emit("omera://export-progress", &progress);
            let _ = app_emit.emit("berry://export-progress", progress);
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Instant preview and size estimation for a selected file without writing to destination.
#[tauri::command]
pub async fn estimate_export_file(
    file_id: i64,
    options: ExportOptions,
    app_handle: AppHandle,
) -> Result<ExportEstimateResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_handle.state::<AppState>();
        with_export_file_snapshot(&state.db, file_id, |file| {
            omera_scan::estimate_export_single_image(&file, &options)
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn with_export_file_snapshot<T>(
    database: &Mutex<Database>,
    file_id: i64,
    process: impl FnOnce(ImageFile) -> Result<T, String>,
) -> Result<T, String> {
    let file = {
        let guard = database.lock().map_err(|_| "database lock poisoned")?;
        guard
            .get_file_by_id(file_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("File id {file_id} not found"))?
    };
    process(file)
}

/// Batch transcode and optimize existing library images in managed vaults (IMAGE_TRANSFORM_PLAN T3).
#[tauri::command]
pub async fn transform_library_files_batch(
    request: LibraryTransformRequest,
    app_handle: AppHandle,
) -> Result<TransformJobReceipt, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_handle.state::<AppState>();
        let app_emit = app_handle.clone();
        execute_shared_library_batch_transform(
            &state.db,
            &request,
            Some(move |current, total, current_path: &str| {
                #[derive(Serialize, Clone)]
                struct TransformProgressEvent<'a> {
                    current: usize,
                    total: usize,
                    current_path: &'a str,
                }
                let evt = TransformProgressEvent {
                    current,
                    total,
                    current_path,
                };
                let _ = app_emit.emit("omera://transform-progress", &evt);
                let _ = app_emit.emit("berry://transform-progress", &evt);
            }),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Open an external URL in the system's default browser.
#[tauri::command]
pub fn open_external_url(url: String, app_handle: AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(format!("Refusing to open non-HTTP(S) URL: {url}"));
    }
    app_handle
        .opener()
        .open_url(&url, None::<&str>)
        .map_err(|e| format!("Failed to open URL: {e}"))?;
    Ok(())
}

/// Request a single thumbnail (lazy on-demand generation).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbnailRequestArgs {
    pub file_id: i64,
    pub file_path: String,
    pub modified_at: i64,
    pub max_edge: Option<u32>,
    pub cache_budget_mb: Option<u64>,
    pub generation: Option<u64>,
}

#[tauri::command]
pub async fn get_or_create_thumbnail(
    app_handle: AppHandle,
    request: ThumbnailRequestArgs,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let data_dir = app_handle
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to get app data dir: {e}"))?;
    let max_edge = request.max_edge.unwrap_or(384);
    let db_path = active_database_path(&data_dir)?;
    let budget_bytes = thumbnail_budget_bytes(request.cache_budget_mb);
    let generation = request.generation;
    let file_id = request.file_id;
    let file_path = request.file_path;
    let modified_at = request.modified_at;
    let generation_tracker = state.thumbnail_generation.clone();
    if let Some(generation) = generation {
        generation_tracker.fetch_max(generation, Ordering::AcqRel);
    }
    tauri::async_runtime::spawn_blocking(move || {
        let worker_generation_tracker = generation_tracker.clone();
        omera_scan::ensure_thumbnail(
            &data_dir,
            &db_path,
            omera_scan::ThumbnailRequest {
                file_id,
                file_path: &file_path,
                modified_at,
                max_edge,
            },
            budget_bytes,
            move || {
                generation.is_none_or(|generation| {
                    worker_generation_tracker.load(Ordering::Acquire) == generation
                })
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Save a video thumbnail captured client-side into the thumbnail disk cache.
#[tauri::command]
pub async fn save_video_thumbnail(
    file_id: i64,
    modified_at: i64,
    max_edge: u32,
    base64_data: String,
    app_handle: AppHandle,
) -> Result<String, String> {
    use tauri::Manager;
    let data_dir = app_handle
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to get app data dir: {e}"))?;
    let db_path = active_database_path(&data_dir)?;
    tauri::async_runtime::spawn_blocking(move || {
        let thumb_dir = data_dir.join("thumbnails");
        let _ = std::fs::create_dir_all(&thumb_dir);
        let dst_path = thumb_dir.join(format!("{file_id}_{modified_at}_{max_edge}.webp"));

        let raw_base64 = if let Some(idx) = base64_data.find(',') {
            &base64_data[idx + 1..]
        } else {
            &base64_data
        };

        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(raw_base64.trim())
            .map_err(|e| format!("Invalid base64 payload: {e}"))?;

        std::fs::write(&dst_path, &bytes)
            .map_err(|e| format!("Failed to write video thumbnail: {e}"))?;

        let now_sec = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        if let Ok(db) = omera_storage::Database::connect(&db_path) {
            let entry = omera_storage::ThumbnailCacheEntry {
                file_id,
                modified_at,
                max_edge,
                codec: "webp".to_string(),
                path: dst_path.to_string_lossy().to_string(),
                size_bytes: bytes.len() as u64,
                last_accessed_at: now_sec,
            };
            let _ = db.upsert_thumbnail_cache_entries(&[entry]);
        }

        Ok(dst_path.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Deserialize)]
pub struct BatchThumbnailItem {
    pub file_id: i64,
    pub file_path: String,
    pub modified_at: i64,
}

/// Persist a motion score computed from decoded frames in the WebView.
///
/// The WebView is the only place this application can decode video (paths are
/// served over the `asset:` protocol, so a `<video>` element is same-origin and
/// its frames can be read back from a canvas). It proposes the number; the
/// backend enforces the range and rejects a write that raced a file change.
/// Returns `false` when the row no longer matches `modified_at`, which a
/// background sweep treats as normal rather than as an error.
#[tauri::command]
pub async fn save_video_motion_score(
    file_id: i64,
    modified_at: i64,
    motion_score: f64,
    app_handle: AppHandle,
) -> Result<bool, String> {
    use tauri::Manager;
    let data_dir = app_handle
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to get app data dir: {e}"))?;
    let db_path = active_database_path(&data_dir)?;
    tauri::async_runtime::spawn_blocking(move || {
        let db = omera_storage::Database::connect(&db_path).map_err(|e| e.to_string())?;
        db.set_file_motion_score(file_id, Some(modified_at), motion_score)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// One page of videos that still need a motion score, ordered by id.
///
/// `after_id` is the cursor: pass the last id from the previous page. It is
/// required for progress, because a clip the platform cannot decode stays
/// unscored forever and would otherwise be retried on every sweep.
#[tauri::command]
pub async fn list_unscored_videos(
    after_id: Option<i64>,
    limit: u32,
    app_handle: AppHandle,
) -> Result<Vec<omera_domain::ImageFile>, String> {
    use tauri::Manager;
    let data_dir = app_handle
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to get app data dir: {e}"))?;
    let db_path = active_database_path(&data_dir)?;
    tauri::async_runtime::spawn_blocking(move || {
        let db = omera_storage::Database::connect(&db_path).map_err(|e| e.to_string())?;
        db.list_unscored_videos(after_id, limit as usize)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Request background batch thumbnail generation with progress event emission.
#[tauri::command]
pub async fn batch_generate_thumbnails(
    app_handle: AppHandle,
    items: Vec<BatchThumbnailItem>,
    max_edge: Option<u32>,
    cache_budget_mb: Option<u64>,
    generation: Option<u64>,
    state: State<'_, AppState>,
) -> Result<omera_scan::ThumbnailBatchResult, String> {
    let data_dir = app_handle
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to get app data dir: {e}"))?;
    let max_edge = max_edge.unwrap_or(384);
    let db_path = active_database_path(&data_dir)?;
    let budget_bytes = thumbnail_budget_bytes(cache_budget_mb);
    let generation_tracker = state.thumbnail_generation.clone();
    let generation = generation.unwrap_or_else(|| generation_tracker.load(Ordering::Acquire));
    generation_tracker.fetch_max(generation, Ordering::AcqRel);
    let total = items.len();
    let tuples: Vec<(i64, String, i64)> = items
        .into_iter()
        .map(|i| (i.file_id, i.file_path, i.modified_at))
        .collect();

    let app_clone = app_handle.clone();
    let worker_generation_tracker = generation_tracker.clone();
    let count = tauri::async_runtime::spawn_blocking(move || {
        omera_scan::batch_generate_thumbnails(
            &data_dir,
            &db_path,
            tuples,
            max_edge,
            budget_bytes,
            Some(move |current: usize, total: usize| {
                let _ = app_clone.emit(
                    "thumbnail-progress",
                    omera_scan::ThumbnailProgress {
                        current,
                        total,
                        done: current >= total,
                    },
                );
            }),
            move || worker_generation_tracker.load(Ordering::Acquire) == generation,
        )
    })
    .await
    .map_err(|e| format!("Thumbnail generation task failed: {e}"))??;

    let _ = app_handle.emit(
        "thumbnail-progress",
        omera_scan::ThumbnailProgress {
            current: total,
            total,
            done: true,
        },
    );

    Ok(count)
}

/// Cancel queued thumbnail work from older viewport generations.
#[tauri::command]
pub fn cancel_thumbnail_requests(generation: u64, state: State<'_, AppState>) {
    state
        .thumbnail_generation
        .fetch_max(generation, Ordering::AcqRel);
}

/// Get runtime per-job thumbnail queue diagnostics.
#[tauri::command]
pub fn get_thumbnail_queue_diagnostics(
    state: State<'_, AppState>,
) -> omera_scan::ThumbnailQueueDiagnostics {
    let mut diag = omera_scan::get_thumbnail_queue_diagnostics();
    diag.active_generation = state.thumbnail_generation.load(Ordering::Acquire);
    diag
}

/// Reset runtime thumbnail queue diagnostics counters.
#[tauri::command]
pub fn reset_thumbnail_queue_diagnostics() {
    omera_scan::reset_thumbnail_queue_diagnostics();
}

/// Get filesystem watcher status and health metrics.
#[tauri::command]
pub fn get_watcher_status(state: State<'_, AppState>) -> crate::watcher::WatcherStatus {
    if let Ok(watcher) = state.watcher.lock() {
        if let Some(watcher) = watcher.as_ref() {
            return watcher.get_status();
        }
    }
    crate::watcher::WatcherStatus {
        is_active: false,
        watched_roots_count: 0,
        pending_journal_count: 0,
        last_reconcile_time: None,
        last_error: Some("Filesystem watcher is not active".into()),
    }
}

/// Get stats for thumbnail cache on disk.
#[tauri::command]
pub async fn get_thumbnail_cache_stats(
    app_handle: AppHandle,
    cache_budget_mb: Option<u64>,
) -> Result<omera_scan::ThumbnailCacheStats, String> {
    let data_dir = app_handle
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to get app data dir: {e}"))?;
    let db_path = active_database_path(&data_dir)?;
    let budget_bytes = thumbnail_budget_bytes(cache_budget_mb);
    tauri::async_runtime::spawn_blocking(move || {
        omera_scan::get_thumbnail_cache_stats(&data_dir, &db_path, budget_bytes)
    })
    .await
    .map_err(|error| format!("Thumbnail cache statistics task failed: {error}"))?
}

/// Clear thumbnail cache files from disk.
#[tauri::command]
pub async fn clear_thumbnail_cache(app_handle: AppHandle) -> Result<usize, String> {
    let data_dir = app_handle
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to get app data dir: {e}"))?;
    let db_path = active_database_path(&data_dir)?;
    tauri::async_runtime::spawn_blocking(move || {
        omera_scan::clear_thumbnail_cache(&data_dir, &db_path)
    })
    .await
    .map_err(|error| format!("Thumbnail cache clearing task failed: {error}"))?
}

pub(crate) fn thumbnail_budget_bytes(cache_budget_mb: Option<u64>) -> u64 {
    cache_budget_mb
        .unwrap_or_else(default_thumbnail_cache_budget_mb)
        .clamp(256, 65_536)
        .saturating_mul(1024 * 1024)
}

// --- Visual Similarity and Embeddings ---

/// Result item for visual similarity search combining the image file metadata with its match score.
#[derive(Serialize, Deserialize)]
pub struct SimilarFileItem {
    pub file: ImageFile,
    pub score: f32,
}

/// One bounded page of hydrated semantic matches.
#[derive(Serialize, Deserialize)]
pub struct SimilarFilePage {
    pub items: Vec<SimilarFileItem>,
    pub total: usize,
    pub offset: usize,
    pub has_more: bool,
}

/// Largest offset a semantic query may page to.
///
/// Ranking scans every in-scope embedding, so an unbounded offset would let a
/// caller force a full library scan per page. Once measured (see
/// `docs/NL_SEARCH_PLAN.md` §P3) this cap is the point where a vector index
/// becomes worth its packaging cost.
pub const SEMANTIC_MAX_RESULTS: usize = 2_000;

/// Upsert an embedding vector for an image file.
#[tauri::command]
pub fn upsert_file_embedding(
    file_id: i64,
    model_id: String,
    embedding: Vec<f32>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    db(&state)?
        .upsert_file_embedding(file_id, &model_id, &embedding)
        .map_err(|e| e.to_string())
}

/// Remove an embedding record for an image file and model.
#[tauri::command]
pub fn remove_file_embedding(
    file_id: i64,
    model_id: String,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    db(&state)?
        .remove_file_embedding(file_id, &model_id)
        .map_err(|e| e.to_string())
}

/// Retrieve the stored embedding vector for an image file and model.
#[tauri::command]
pub fn get_file_embedding(
    file_id: i64,
    model_id: String,
    state: State<'_, AppState>,
) -> Result<Option<Vec<f32>>, String> {
    db(&state)?
        .get_file_embedding(file_id, &model_id)
        .map_err(|e| e.to_string())
}

/// List all model IDs for which embeddings exist for an image file.
#[tauri::command]
pub fn get_file_embedding_models(
    file_id: i64,
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    db(&state)?
        .get_file_embedding_models(file_id)
        .map_err(|e| e.to_string())
}

/// Search for files similar to `query` vector using cosine similarity.
#[tauri::command]
pub fn search_similar_files(
    model_id: String,
    query: Vec<f32>,
    limit: usize,
    state: State<'_, AppState>,
) -> Result<Vec<SimilarityMatch>, String> {
    db(&state)?
        .search_similar_files(&model_id, &query, limit)
        .map_err(|e| e.to_string())
}

/// Find files visually similar to an existing image file.
///
/// Returns matching files enriched with metadata and similarity score,
/// ordered by descending similarity score.
#[tauri::command]
pub fn find_similar_to_file(
    file_id: i64,
    model_id: Option<String>,
    limit: Option<usize>,
    state: State<'_, AppState>,
) -> Result<Vec<SimilarFileItem>, String> {
    let database = db(&state)?;
    let lim = limit.unwrap_or(100);
    let matches = database
        .find_similar_to_file(file_id, model_id.as_deref(), lim)
        .map_err(|e| e.to_string())?;

    hydrate_similarity_results(&database, matches)
}

// --- WD14 Tagger & AI Tagging ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaggerModelSummary {
    pub name: String,
    pub dir_path: String,
    pub model_path: String,
    pub tags_path: String,
    pub is_loaded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchTagResult {
    pub processed_files: usize,
    pub tags_added: usize,
}

/// Scan for available WD14 Tagger models.
/// Checks `<AppData>/models/wd14/` and any model currently loaded in state.
#[tauri::command]
pub fn list_tagger_models(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<TaggerModelSummary>, String> {
    let mut models = Vec::new();

    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let wd14_dir = data_dir.join("models").join("wd14");
    let _ = std::fs::create_dir_all(&wd14_dir);

    let loaded_model_path = {
        let guard = tagger_guard(&state)?;
        guard.as_ref().map(|t| t.model_info.model_path.clone())
    };

    if let Ok(entries) = std::fs::read_dir(&wd14_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let model_path = path.join("model.onnx");
                let tags_path = path.join("selected_tags.csv");

                if model_path.exists() && tags_path.exists() {
                    let dir_name = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("wd14")
                        .to_string();
                    let is_loaded = loaded_model_path
                        .as_ref()
                        .map(|p| p == &model_path)
                        .unwrap_or(false);

                    models.push(TaggerModelSummary {
                        name: dir_name,
                        dir_path: path.to_string_lossy().to_string(),
                        model_path: model_path.to_string_lossy().to_string(),
                        tags_path: tags_path.to_string_lossy().to_string(),
                        is_loaded,
                    });
                }
            }
        }
    }

    // Also check root wd14 directory directly
    let root_model = wd14_dir.join("model.onnx");
    let root_tags = wd14_dir.join("selected_tags.csv");
    if root_model.exists() && root_tags.exists() {
        let is_loaded = loaded_model_path
            .as_ref()
            .map(|p| p == &root_model)
            .unwrap_or(false);
        if !models
            .iter()
            .any(|m| m.model_path == root_model.to_string_lossy())
        {
            models.push(TaggerModelSummary {
                name: "WD14 (Default)".to_string(),
                dir_path: wd14_dir.to_string_lossy().to_string(),
                model_path: root_model.to_string_lossy().to_string(),
                tags_path: root_tags.to_string_lossy().to_string(),
                is_loaded,
            });
        }
    }

    // If currently loaded model is outside app data models dir, make sure it is also included
    if let Some(guard) = tagger_guard(&state)?.as_ref() {
        let loaded_path_str = guard.model_info.model_path.to_string_lossy().to_string();
        if !models.iter().any(|m| m.model_path == loaded_path_str) {
            models.push(TaggerModelSummary {
                name: guard.model_info.name.clone(),
                dir_path: guard
                    .model_info
                    .model_path
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default(),
                model_path: loaded_path_str,
                tags_path: guard.model_info.tags_path.to_string_lossy().to_string(),
                is_loaded: true,
            });
        }
    }

    Ok(models)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaggerDownloadProgress {
    pub phase: String,
    pub current_file: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub speed_bytes_per_sec: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadTaggerOptions {
    pub model_id: Option<String>,
    #[serde(alias = "source")]
    pub mirror: Option<String>,
}

struct StreamDownloadSpec<'a> {
    app: &'a AppHandle,
    cancel_flag: &'a Arc<AtomicBool>,
    urls: &'a [String],
    dest_path: &'a Path,
    filename: &'a str,
    phase_label: &'a str,
    base_downloaded: u64,
    estimated_total: u64,
    is_final_file: bool,
}

fn stream_download_tagger_file(spec: StreamDownloadSpec<'_>) -> Result<u64, String> {
    use std::io::{Read, Write};
    let agent = ureq::builder()
        .redirects(10)
        .timeout(std::time::Duration::from_secs(600))
        .build();

    let mut last_err = String::new();
    for url in spec.urls {
        if spec.cancel_flag.load(Ordering::Relaxed) {
            return Err("Download canceled by user".into());
        }

        let resp = match agent
            .get(url)
            .set("User-Agent", "Omera-Tagger/0.4.2")
            .call()
        {
            Ok(r) => r,
            Err(e) => {
                last_err = format!("Failed requesting {url}: {e}");
                continue;
            }
        };

        let file_total = resp
            .header("content-length")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);

        let tmp_path = spec.dest_path.with_extension("download_tmp");
        let mut file = match std::fs::File::create(&tmp_path) {
            Ok(f) => f,
            Err(e) => return Err(format!("Failed creating temporary file: {e}")),
        };

        let mut reader = resp.into_reader();
        let mut buffer = [0u8; 64 * 1024];
        let mut downloaded_bytes = 0u64;
        let mut last_progress_time = std::time::Instant::now();
        let mut bytes_since_last = 0u64;
        let mut speed = 0u64;
        let mut failed = false;

        loop {
            if spec.cancel_flag.load(Ordering::Relaxed) {
                drop(file);
                let _ = std::fs::remove_file(&tmp_path);
                let _ = spec.app.emit(
                    "tagger-download-progress",
                    TaggerDownloadProgress {
                        phase: "canceled".into(),
                        current_file: spec.filename.into(),
                        downloaded_bytes: spec.base_downloaded + downloaded_bytes,
                        total_bytes: spec.estimated_total,
                        percent: 0.0,
                        speed_bytes_per_sec: 0,
                        error: None,
                    },
                );
                return Err("Download canceled by user".into());
            }

            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    if let Err(e) = file.write_all(&buffer[..n]) {
                        last_err = format!("Failed writing file: {e}");
                        failed = true;
                        break;
                    }
                    downloaded_bytes += n as u64;
                    bytes_since_last += n as u64;

                    let elapsed = last_progress_time.elapsed();
                    if elapsed >= std::time::Duration::from_millis(200) {
                        let secs = elapsed.as_secs_f64();
                        if secs > 0.0 {
                            speed = (bytes_since_last as f64 / secs) as u64;
                        }
                        last_progress_time = std::time::Instant::now();
                        bytes_since_last = 0;

                        let total_for_calc = if spec.is_final_file && file_total > 0 {
                            spec.base_downloaded + file_total
                        } else if spec.estimated_total > 0 {
                            spec.estimated_total
                        } else if file_total > 0 {
                            spec.base_downloaded + file_total
                        } else {
                            spec.base_downloaded + downloaded_bytes
                        }
                        .max(spec.base_downloaded + downloaded_bytes);

                        let current_total_bytes = spec.base_downloaded + downloaded_bytes;
                        let percent = if total_for_calc > 0 {
                            (current_total_bytes as f64 / total_for_calc as f64 * 100.0)
                                .clamp(0.0, 99.9)
                        } else {
                            0.0
                        };

                        let _ = spec.app.emit(
                            "tagger-download-progress",
                            TaggerDownloadProgress {
                                phase: spec.phase_label.into(),
                                current_file: spec.filename.into(),
                                downloaded_bytes: current_total_bytes,
                                total_bytes: total_for_calc,
                                percent,
                                speed_bytes_per_sec: speed,
                                error: None,
                            },
                        );
                    }
                }
                Err(e) => {
                    last_err = format!("Failed reading stream from {url}: {e}");
                    failed = true;
                    break;
                }
            }
        }

        if failed {
            drop(file);
            let _ = std::fs::remove_file(&tmp_path);
            continue;
        }

        if let Err(e) = file.flush() {
            drop(file);
            let _ = std::fs::remove_file(&tmp_path);
            last_err = format!("Failed flushing file: {e}");
            continue;
        }
        drop(file);

        if spec.dest_path.exists() {
            let _ = std::fs::remove_file(spec.dest_path);
        }
        if let Err(e) = std::fs::rename(&tmp_path, spec.dest_path) {
            let _ = std::fs::remove_file(&tmp_path);
            last_err = format!("Failed renaming file: {e}");
            continue;
        }

        return Ok(downloaded_bytes);
    }

    Err(if last_err.is_empty() {
        "Failed downloading file from all available endpoints".into()
    } else {
        last_err
    })
}

/// Download a WD14 Tagger model (model.onnx and selected_tags.csv) with real-time progress events.
#[tauri::command]
pub async fn download_tagger_model(
    app: AppHandle,
    state: State<'_, AppState>,
    options: Option<DownloadTaggerOptions>,
    source: Option<String>,
) -> Result<TaggerModelSummary, String> {
    let cancel_flag = state.tagger_cancel.clone();
    cancel_flag.store(false, Ordering::Relaxed);

    let model_id = options
        .as_ref()
        .and_then(|o| o.model_id.clone())
        .unwrap_or_else(|| "wd-v1-4-convnext-tagger-v2".to_string());
    let mirror_mode = options
        .as_ref()
        .and_then(|o| o.mirror.clone())
        .or(source)
        .unwrap_or_else(|| "auto".to_string());

    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let model_dir = data_dir.join("models").join("wd14").join(&model_id);
    std::fs::create_dir_all(&model_dir).map_err(|e| e.to_string())?;

    let tags_dest = model_dir.join("selected_tags.csv");
    let model_dest = model_dir.join("model.onnx");

    // ModelScope repository: https://modelscope.cn/models/BerryUIKI/wd-v1-4-convnext-tagger-v2
    let ms_tags = format!(
        "https://modelscope.cn/models/BerryUIKI/{model_id}/resolve/master/selected_tags.csv"
    );
    let ms_model =
        format!("https://modelscope.cn/models/BerryUIKI/{model_id}/resolve/master/model.onnx");

    let mirror_tags =
        format!("https://hf-mirror.com/SmilingWolf/{model_id}/resolve/main/selected_tags.csv");
    let mirror_model =
        format!("https://hf-mirror.com/SmilingWolf/{model_id}/resolve/main/model.onnx");

    let hf_tags =
        format!("https://huggingface.co/SmilingWolf/{model_id}/resolve/main/selected_tags.csv");
    let hf_model = format!("https://huggingface.co/SmilingWolf/{model_id}/resolve/main/model.onnx");

    let (tags_urls, model_urls) = match mirror_mode.as_str() {
        "modelscope" => (
            vec![ms_tags, mirror_tags, hf_tags],
            vec![ms_model, mirror_model, hf_model],
        ),
        "hf-mirror" => (
            vec![mirror_tags, ms_tags, hf_tags],
            vec![mirror_model, ms_model, hf_model],
        ),
        "huggingface" => (
            vec![hf_tags, ms_tags, mirror_tags],
            vec![hf_model, ms_model, mirror_model],
        ),
        _ => {
            // "auto" mode: prioritize ModelScope for high-speed CDN delivery and zero blockage
            (
                vec![ms_tags, mirror_tags, hf_tags],
                vec![ms_model, mirror_model, hf_model],
            )
        }
    };

    let app_clone = app.clone();
    let tags_dest_clone = tags_dest.clone();
    let model_dest_clone = model_dest.clone();

    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        // WD14 ConvNeXt V2 actual size: selected_tags.csv is ~254 KB, model.onnx is ~387.8 MB (total ~388.1 MB)
        let approx_total = 253_906 + 387_820_405;

        // 1. Download selected_tags.csv
        let tags_len = stream_download_tagger_file(StreamDownloadSpec {
            app: &app_clone,
            cancel_flag: &cancel_flag,
            urls: &tags_urls,
            dest_path: &tags_dest_clone,
            filename: "selected_tags.csv",
            phase_label: "downloading_tags",
            base_downloaded: 0,
            estimated_total: approx_total,
            is_final_file: false,
        })?;

        // 2. Download model.onnx
        let model_len = stream_download_tagger_file(StreamDownloadSpec {
            app: &app_clone,
            cancel_flag: &cancel_flag,
            urls: &model_urls,
            dest_path: &model_dest_clone,
            filename: "model.onnx",
            phase_label: "downloading_model",
            base_downloaded: tags_len,
            estimated_total: tags_len + 387_820_405,
            is_final_file: true,
        })?;

        let final_total = tags_len + model_len;
        let _ = app_clone.emit(
            "tagger-download-progress",
            TaggerDownloadProgress {
                phase: "complete".into(),
                current_file: "model.onnx".into(),
                downloaded_bytes: final_total,
                total_bytes: final_total,
                percent: 100.0,
                speed_bytes_per_sec: 0,
                error: None,
            },
        );

        Ok(())
    })
    .await
    .map_err(|e| format!("Download task panicked: {e}"))??;

    if !tags_dest.exists() || !model_dest.exists() {
        return Err("Downloaded files missing after download completed".into());
    }

    // Attempt to automatically load model
    if let Ok(tagger) = omera_tagger::Wd14Tagger::load(&model_dest, &tags_dest) {
        if let Ok(mut guard) = tagger_guard(&state) {
            *guard = Some(tagger);
        }
    }

    Ok(TaggerModelSummary {
        name: model_id,
        dir_path: model_dir.to_string_lossy().to_string(),
        model_path: model_dest.to_string_lossy().to_string(),
        tags_path: tags_dest.to_string_lossy().to_string(),
        is_loaded: true,
    })
}

/// Cancel an ongoing WD14 Tagger model download.
#[tauri::command]
pub fn cancel_tagger_download(state: State<'_, AppState>) -> Result<(), String> {
    state.tagger_cancel.store(true, Ordering::Relaxed);
    Ok(())
}

/// Load a WD14 Tagger ONNX model and its selected_tags.csv.
#[tauri::command]
pub fn load_tagger_model(
    model_path: String,
    tags_path: String,
    state: State<'_, AppState>,
) -> Result<ModelInfo, String> {
    let tagger = Wd14Tagger::load(Path::new(&model_path), Path::new(&tags_path))
        .map_err(|e| e.to_string())?;
    let info = tagger.model_info.clone();

    let mut guard = tagger_guard(&state)?;
    *guard = Some(tagger);

    Ok(info)
}

/// Retrieve the currently active tagger model info, if loaded.
#[tauri::command]
pub fn get_loaded_tagger_model(state: State<'_, AppState>) -> Result<Option<ModelInfo>, String> {
    let guard = tagger_guard(&state)?;
    Ok(guard.as_ref().map(|t| t.model_info.clone()))
}

/// Unload the currently active WD14 Tagger model, releasing ONNX runtime sessions and memory buffers.
#[tauri::command]
pub fn unload_tagger_model(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = tagger_guard(&state)?;
    *guard = None;
    Ok(())
}

/// Run tag prediction on a single image file.
/// If `apply_tags` is true, newly recognized tags will be created in the database and linked to the image.
#[tauri::command]
pub async fn auto_tag_file(
    file_id: i64,
    config: TaggerConfig,
    apply_tags: bool,
    app_handle: AppHandle,
) -> Result<Vec<TagPrediction>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_handle.state::<AppState>();
        let file = {
            let database = db(&state)?;
            database
                .get_file_by_id(file_id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("File with id {file_id} not found"))?
        };

        let predictions = {
            let guard = tagger_guard(&state)?;
            let tagger = guard.as_ref().ok_or_else(|| {
                "No WD14 tagger model loaded. Please load a model first.".to_string()
            })?;
            tagger
                .predict_file(Path::new(&file.path), &config)
                .map_err(|e| e.to_string())?
        };

        if apply_tags {
            let database = db(&state)?;
            for pred in &predictions {
                let tag = database
                    .get_or_create_tag(&pred.name, None)
                    .map_err(|e| e.to_string())?;
                let _ = database.tag_file(file_id, tag.id);
            }
        }

        if config.write_to_prompt && !predictions.is_empty() {
            let prompt_text = predictions
                .iter()
                .filter(|p| !matches!(p.category, omera_tagger::TagCategory::Rating))
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");

            if !prompt_text.is_empty() {
                let database = db(&state)?;
                let _ = database.update_file_prompt(
                    file_id,
                    &prompt_text,
                    config.append_prompt,
                    config.allow_override_existing_prompt,
                );
            }
        }

        Ok(predictions)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchTagProgress {
    pub current: usize,
    pub total: usize,
    pub percent: f64,
    pub current_file: String,
    pub processed_files: usize,
    pub failed_files: usize,
    pub tags_added: usize,
    pub is_complete: bool,
    pub is_canceled: bool,
}

/// Cooperatively cancel ongoing WD14 batch auto-tagging between images.
#[tauri::command]
pub fn cancel_batch_auto_tag(state: State<'_, AppState>) -> Result<(), String> {
    state.batch_tagger_cancel.store(true, Ordering::SeqCst);
    Ok(())
}

/// Batch run tag prediction across multiple image files and attach recognized tags.
#[tauri::command]
pub async fn batch_auto_tag_files(
    file_ids: Vec<i64>,
    config: TaggerConfig,
    state: State<'_, AppState>,
    app: AppHandle,
) -> Result<BatchTagResult, String> {
    state.batch_tagger_cancel.store(false, Ordering::SeqCst);
    let cancel_flag = state.batch_tagger_cancel.clone();

    let app_handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_handle.state::<AppState>();
        let mut processed_files = 0;
        let mut failed_files = 0;
        let mut tags_added = 0;
        let total = file_ids.len();

        for (index, fid) in file_ids.into_iter().enumerate() {
            if cancel_flag.load(Ordering::Relaxed) {
                let _ = app_handle.emit(
                    "tagger-batch-progress",
                    BatchTagProgress {
                        current: index,
                        total,
                        percent: if total > 0 {
                            (index as f64 / total as f64) * 100.0
                        } else {
                            100.0
                        },
                        current_file: String::new(),
                        processed_files,
                        failed_files,
                        tags_added,
                        is_complete: false,
                        is_canceled: true,
                    },
                );
                break;
            }

            let file = {
                let database = db(&state)?;
                database.get_file_by_id(fid).map_err(|e| e.to_string())?
            };

            let file_path_str = file.as_ref().map(|f| f.path.clone()).unwrap_or_default();
            let file_name_display = Path::new(&file_path_str)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| format!("file-{fid}"));

            let _ = app_handle.emit(
                "tagger-batch-progress",
                BatchTagProgress {
                    current: index + 1,
                    total,
                    percent: if total > 0 {
                        ((index as f64) / total as f64) * 100.0
                    } else {
                        100.0
                    },
                    current_file: file_name_display,
                    processed_files,
                    failed_files,
                    tags_added,
                    is_complete: false,
                    is_canceled: false,
                },
            );

            if let Some(file) = file {
                let predictions_res = {
                    let guard = tagger_guard(&state)?;
                    if let Some(tagger) = guard.as_ref() {
                        tagger.predict_file(Path::new(&file.path), &config)
                    } else {
                        return Err(
                            "No WD14 tagger model loaded. Please load a model first.".to_string()
                        );
                    }
                };

                match predictions_res {
                    Ok(predictions) => {
                        let database = db(&state)?;
                        for pred in &predictions {
                            if let Ok(tag) = database.get_or_create_tag(&pred.name, None) {
                                if database.tag_file(fid, tag.id).is_ok() {
                                    tags_added += 1;
                                }
                            }
                        }

                        if config.write_to_prompt && !predictions.is_empty() {
                            let prompt_text = predictions
                                .iter()
                                .filter(|p| {
                                    !matches!(p.category, omera_tagger::TagCategory::Rating)
                                })
                                .map(|p| p.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ");

                            if !prompt_text.is_empty() {
                                let _ = database.update_file_prompt(
                                    fid,
                                    &prompt_text,
                                    config.append_prompt,
                                    config.allow_override_existing_prompt,
                                );
                            }
                        }

                        processed_files += 1;
                    }
                    Err(_) => {
                        failed_files += 1;
                    }
                }
            } else {
                failed_files += 1;
            }
        }

        let is_canceled = cancel_flag.load(Ordering::Relaxed);
        let _ = app_handle.emit(
            "tagger-batch-progress",
            BatchTagProgress {
                current: total,
                total,
                percent: 100.0,
                current_file: String::new(),
                processed_files,
                failed_files,
                tags_added,
                is_complete: !is_canceled,
                is_canceled,
            },
        );

        Ok(BatchTagResult {
            processed_files,
            tags_added,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

// --- CLIP / SigLIP Multi-Modal Semantic Search ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipModelSummary {
    pub name: String,
    pub dir_path: String,
    pub visual_path: String,
    pub textual_path: String,
    pub tokenizer_path: String,
    pub is_loaded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipIndexStatus {
    pub model_id: String,
    pub indexed_images: usize,
    pub total_images: usize,
    pub is_loaded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipBatchIndexResult {
    pub indexed_count: usize,
    pub remaining_count: usize,
    pub total_count: usize,
    #[serde(default)]
    pub failed_count: usize,
}

/// List the vetted, downloadable embedding models and whether each is installed.
#[tauri::command]
pub fn list_downloadable_clip_models(
    app: AppHandle,
) -> Result<Vec<crate::clip_download::DownloadableModel>, String> {
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let mut models = crate::clip_download::manifest();
    for model in &mut models {
        model.installed = crate::clip_download::is_installed(&data_dir, model);
    }
    Ok(models)
}

/// Download a manifest model, verify it and load it into the active engine.
#[tauri::command]
pub async fn download_clip_model(
    app: AppHandle,
    state: State<'_, AppState>,
    model_id: String,
) -> Result<ClipModelInfo, String> {
    let model = crate::clip_download::manifest()
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| format!("Unknown embedding model: {model_id}"))?;
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let cancel_flag = state.clip_download_cancel.clone();
    cancel_flag.store(false, Ordering::Relaxed);

    let app_clone = app.clone();
    let data_dir_clone = data_dir.clone();
    let model_clone = model.clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::clip_download::download_model(
            &app_clone,
            &cancel_flag,
            &data_dir_clone,
            &model_clone,
        )
    })
    .await
    .map_err(|e| format!("Download task panicked: {e}"))??;

    let dir = crate::clip_download::model_dir(&data_dir, &model.id);
    let engine = ClipEngine::load_from_dir(&dir).map_err(|e| e.to_string())?;
    let info = engine.info.clone();
    let mut guard = clip_guard(&state)?;
    *guard = Some(engine);
    Ok(info)
}

/// Cancel an in-flight embedding model download.
#[tauri::command]
pub fn cancel_clip_model_download(state: State<'_, AppState>) -> Result<(), String> {
    state.clip_download_cancel.store(true, Ordering::Relaxed);
    Ok(())
}

/// Scan for available CLIP / SigLIP models.
/// Checks `<AppData>/models/clip/` directory and any model currently loaded in state.
#[tauri::command]
pub fn list_clip_models(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<ClipModelSummary>, String> {
    let mut models = Vec::new();

    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let clip_dir = data_dir.join("models").join("clip");
    let _ = std::fs::create_dir_all(&clip_dir);

    let loaded_folder_path = {
        let guard = clip_guard(&state)?;
        guard.as_ref().map(|c| c.info.folder_path.clone())
    };

    if let Ok(entries) = std::fs::read_dir(&clip_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                // A combined graph carries both towers; split directories keep
                // separate vision/text files. Both layouts are valid.
                let combined =
                    path.join("model.onnx").is_file() || path.join("model_int8.onnx").is_file();
                let visual =
                    path.join("visual.onnx").is_file() || path.join("vision_model.onnx").is_file();
                let textual =
                    path.join("textual.onnx").is_file() || path.join("text_model.onnx").is_file();
                let has_tokenizer = path.join("tokenizer.json").is_file();

                if (combined || (visual && textual)) && has_tokenizer {
                    let dir_name = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("clip-model")
                        .to_string();

                    let is_loaded = loaded_folder_path
                        .as_ref()
                        .map(|p| p == &path)
                        .unwrap_or(false);

                    let graph_path = if path.join("model.onnx").is_file() {
                        path.join("model.onnx")
                    } else if path.join("model_int8.onnx").is_file() {
                        path.join("model_int8.onnx")
                    } else if path.join("visual.onnx").is_file() {
                        path.join("visual.onnx")
                    } else {
                        path.join("vision_model.onnx")
                    };

                    let visual_path = graph_path.clone();

                    let textual_path = if path.join("textual.onnx").is_file() {
                        path.join("textual.onnx")
                    } else if path.join("text_model.onnx").is_file() {
                        path.join("text_model.onnx")
                    } else {
                        graph_path
                    };

                    models.push(ClipModelSummary {
                        name: dir_name,
                        dir_path: path.to_string_lossy().to_string(),
                        visual_path: visual_path.to_string_lossy().to_string(),
                        textual_path: textual_path.to_string_lossy().to_string(),
                        tokenizer_path: path.join("tokenizer.json").to_string_lossy().to_string(),
                        is_loaded,
                    });
                }
            }
        }
    }

    // If currently loaded model is outside app data models dir, make sure it is also included
    if let Some(guard) = clip_guard(&state)?.as_ref() {
        let loaded_path_str = guard.info.folder_path.to_string_lossy().to_string();
        if !models.iter().any(|m| m.dir_path == loaded_path_str) {
            models.push(ClipModelSummary {
                name: guard.info.name.clone(),
                dir_path: loaded_path_str,
                visual_path: guard.info.visual_model_path.to_string_lossy().to_string(),
                textual_path: guard.info.textual_model_path.to_string_lossy().to_string(),
                tokenizer_path: guard.info.tokenizer_path.to_string_lossy().to_string(),
                is_loaded: true,
            });
        }
    }

    Ok(models)
}

/// Load a CLIP / SigLIP model from its folder directory.
#[tauri::command]
pub fn load_clip_model(
    dir_path: String,
    state: State<'_, AppState>,
) -> Result<ClipModelInfo, String> {
    let engine = ClipEngine::load_from_dir(Path::new(&dir_path)).map_err(|e| e.to_string())?;
    let info = engine.info.clone();

    let mut guard = clip_guard(&state)?;
    *guard = Some(engine);

    Ok(info)
}

/// Retrieve the currently active CLIP model info, if loaded.
#[tauri::command]
pub fn get_loaded_clip_model(state: State<'_, AppState>) -> Result<Option<ClipModelInfo>, String> {
    let guard = clip_guard(&state)?;
    Ok(guard.as_ref().map(|c| c.info.clone()))
}

/// Unload the currently active CLIP / SigLIP model, releasing ONNX runtime sessions and memory buffers.
#[tauri::command]
pub fn unload_clip_model(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = clip_guard(&state)?;
    *guard = None;
    Ok(())
}

/// Get embedding index progress statistics for the currently loaded model or a specified model_id.
#[tauri::command]
pub fn get_clip_index_status(
    model_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<ClipIndexStatus, String> {
    let active_model_id = {
        let guard = clip_guard(&state)?;
        guard.as_ref().map(|c| c.info.model_id.clone())
    };

    let target_model_id = match model_id {
        Some(m) if !m.trim().is_empty() => m,
        _ => active_model_id
            .clone()
            .unwrap_or_else(|| "clip-vit-base-patch32".to_string()),
    };

    let database = db(&state)?;
    let (indexed_images, total_images) = database
        .get_embedding_index_stats(&target_model_id)
        .map_err(|e| e.to_string())?;

    let is_loaded = active_model_id
        .map(|m| m == target_model_id)
        .unwrap_or(false);

    Ok(ClipIndexStatus {
        model_id: target_model_id,
        indexed_images,
        total_images,
        is_loaded,
    })
}

/// Cooperatively cancel ongoing CLIP batch indexing between images.
#[tauri::command]
pub fn cancel_clip_indexing(state: State<'_, AppState>) -> Result<(), String> {
    state.clip_cancel.store(true, Ordering::SeqCst);
    Ok(())
}

/// Process a batch of unindexed images using the active CLIP vision model and save embeddings to database.
#[tauri::command]
pub async fn index_clip_images_batch(
    batch_size: Option<usize>,
    retry_failed: Option<bool>,
    app_handle: AppHandle,
) -> Result<ClipBatchIndexResult, String> {
    if retry_failed.unwrap_or(false) {
        app_handle
            .state::<AppState>()
            .clip_cancel
            .store(false, Ordering::Release);
    }
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_handle.state::<AppState>();
        let path = db(&state)?
            .path()
            .ok_or("Database has no path")?
            .to_path_buf();
        let database = Database::connect(&path).map_err(|e| e.to_string())?;
        let guard = clip_guard(&state)?;
        let engine = guard.as_ref().ok_or("No CLIP model loaded")?;
        let model = &engine.info.model_id;
        if retry_failed.unwrap_or(false) {
            database
                .clear_embedding_failures(model)
                .map_err(|e| e.to_string())?;
        }
        let limit = batch_size.unwrap_or(20).clamp(1, 20);
        let files = database
            .get_unindexed_files(model, limit)
            .map_err(|e| e.to_string())?;
        let mut indexed_count = 0;
        for file in files {
            if state.clip_cancel.load(Ordering::Acquire) {
                break;
            }
            let Some(id) = file.id else {
                continue;
            };
            let result = image::open(&file.path)
                .map_err(|e| e.to_string())
                .and_then(|image| engine.encode_image(&image).map_err(|e| e.to_string()))
                .and_then(|embedding| {
                    database
                        .upsert_file_embedding(id, model, &embedding)
                        .map_err(|e| e.to_string())
                });
            match result {
                Ok(()) => indexed_count += 1,
                Err(error) => database
                    .record_embedding_failure(id, model, file.modified_at, &error)
                    .map_err(|e| e.to_string())?,
            }
        }
        let (indexed, total) = database
            .get_embedding_index_stats(model)
            .map_err(|e| e.to_string())?;
        let failed_count = database
            .embedding_failure_count(model)
            .map_err(|e| e.to_string())?;
        let has_more = !database
            .get_unindexed_files(model, 1)
            .map_err(|e| e.to_string())?
            .is_empty();
        Ok(ClipBatchIndexResult {
            indexed_count,
            failed_count,
            remaining_count: if has_more {
                total.saturating_sub(indexed + failed_count).max(1)
            } else {
                0
            },
            total_count: total,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Text-to-image semantic search: encode text prompt via active CLIP textual model and search database.
///
/// `context` is the active navigation/filter scope (folder, album, tag, Inbox,
/// favorite, NSFW). It is applied as the same SQL predicate the gallery uses, so
/// semantic ranking never widens beyond what the user is looking at.
#[tauri::command]
pub fn search_by_text_prompt(
    prompt: String,
    context: Option<SearchCriteria>,
    limit: Option<usize>,
    offset: Option<usize>,
    state: State<'_, AppState>,
) -> Result<SimilarFilePage, String> {
    let offset = offset.unwrap_or(0);
    let limit = limit.unwrap_or(50).clamp(1, 200);
    if offset > SEMANTIC_MAX_RESULTS {
        return Err(format!(
            "Semantic search offset {offset} exceeds the {SEMANTIC_MAX_RESULTS}-result cap; narrow the scope with filters instead."
        ));
    }
    let limit = limit.min(SEMANTIC_MAX_RESULTS - offset);
    if prompt.trim().is_empty() {
        return Ok(SimilarFilePage {
            items: vec![],
            total: 0,
            offset,
            has_more: false,
        });
    }

    let guard = clip_guard(&state)?;
    let engine = guard
        .as_ref()
        .ok_or_else(|| "No CLIP model loaded. Please load a CLIP model first.".to_string())?;

    let model_id = engine.info.model_id.clone();
    let query_vector = engine.encode_text(&prompt).map_err(|e| e.to_string())?;

    let database = db(&state)?;
    let total = database
        .count_similar_candidates_in_scope(&model_id, context.as_ref())
        .map_err(|e| e.to_string())?;
    let ranked_limit = offset.saturating_add(limit);
    let matches = database
        .search_similar_files_in_scope(&model_id, &query_vector, context.as_ref(), ranked_limit)
        .map_err(|e| e.to_string())?;
    let page_matches: Vec<SimilarityMatch> = matches.into_iter().skip(offset).take(limit).collect();
    let items = hydrate_similarity_results(&database, page_matches)?;
    let consumed = offset.saturating_add(items.len());
    Ok(SimilarFilePage {
        items,
        total,
        offset,
        has_more: consumed < total,
    })
}

fn hydrate_similarity_results(
    database: &Database,
    matches: Vec<SimilarityMatch>,
) -> Result<Vec<SimilarFileItem>, String> {
    let ids: Vec<i64> = matches.iter().map(|item| item.file_id).collect();
    let mut files: HashMap<i64, ImageFile> = database
        .get_files_by_ids(&ids)
        .map_err(|error| error.to_string())?
        .into_iter()
        .filter_map(|file| file.id.map(|id| (id, file)))
        .collect();
    Ok(matches
        .into_iter()
        .filter_map(|item| {
            files.remove(&item.file_id).map(|file| SimilarFileItem {
                file,
                score: item.score,
            })
        })
        .collect())
}

/// Helper to strip basic HTML tags from descriptions (e.g. Civitai info).
pub(crate) fn strip_html_tags(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut inside = false;
    for c in input.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => result.push(c),
            _ => {}
        }
    }
    result
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .trim()
        .to_string()
}

/// List all saved LoRAs from the database catalog.
#[tauri::command]
pub fn list_loras(state: State<'_, AppState>) -> Result<Vec<LoraModel>, String> {
    let database = db(&state)?;
    database.list_loras().map_err(|e| e.to_string())
}

/// Retrieve a single LoRA by its ID.
#[tauri::command]
pub fn get_lora(id: i64, state: State<'_, AppState>) -> Result<Option<LoraModel>, String> {
    let database = db(&state)?;
    database.get_lora(id).map_err(|e| e.to_string())
}

/// Save (create or update) a LoRA entry in the catalog.
#[tauri::command]
pub fn save_lora(lora: LoraModel, state: State<'_, AppState>) -> Result<LoraModel, String> {
    let database = db(&state)?;
    database.save_lora(&lora).map_err(|e| e.to_string())
}

/// Delete a LoRA entry by ID.
#[tauri::command]
pub fn delete_lora(id: i64, state: State<'_, AppState>) -> Result<bool, String> {
    let database = db(&state)?;
    database.delete_lora(id).map_err(|e| e.to_string())
}

/// Extract all LoRAs detected in an image's prompt or ComfyUI workflow graph,
/// resolving any known trigger words and details from the local LoRA database.
#[tauri::command]
pub fn get_image_detected_loras(
    file_id: i64,
    state: State<'_, AppState>,
) -> Result<Vec<DetectedLora>, String> {
    let database = db(&state)?;
    let file = database
        .get_file_by_id(file_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("File not found with id {file_id}"))?;

    let mut detected = Vec::new();
    if let Some(ref meta) = file.metadata {
        detected = omera_metadata::lora::extract_loras_full(
            meta.prompt.as_deref(),
            meta.raw.as_deref(),
            meta.parameters.as_deref(),
        );
        for l in &mut detected {
            if let Ok(Some(m)) = database.find_lora_by_name_or_hash(&l.name) {
                l.model = Some(m);
            } else if let Some(ref h) = l.hash {
                if let Ok(Some(m)) = database.find_lora_by_name_or_hash(h) {
                    l.model = Some(m);
                }
            }
        }
    }
    Ok(detected)
}

/// Parse a `.civitai.info` or JSON metadata sidecar file and save it to the LoRA database.
#[tauri::command]
pub fn import_lora_civitai_info(
    file_path: String,
    state: State<'_, AppState>,
) -> Result<LoraModel, String> {
    let path = Path::new(&file_path);
    if !path.is_file() {
        return Err(format!("File does not exist: {file_path}"));
    }

    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("Failed to read LoRA metadata file: {e}"))?;

    let root: serde_json::Value = serde_json::from_str(&content)
        .map_err(|e| format!("Invalid JSON in LoRA metadata file: {e}"))?;

    // Model name resolution
    let name = root
        .get("model")
        .and_then(|m| m.get("name"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            root.get("files")
                .and_then(|f| f.as_array())
                .and_then(|arr| arr.first())
                .and_then(|f0| f0.get("name"))
                .and_then(|v| v.as_str())
        })
        .or_else(|| root.get("name").and_then(|v| v.as_str()))
        .map(omera_metadata::lora::clean_lora_name)
        .unwrap_or_else(|| {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown_lora");
            omera_metadata::lora::clean_lora_name(stem)
        });

    if name.is_empty() {
        return Err("Could not resolve a valid LoRA name from metadata".to_string());
    }

    // Trigger words / activation tags
    let mut trigger_words: Vec<String> = Vec::new();
    if let Some(words) = root.get("trainedWords").and_then(|v| v.as_array()) {
        for w in words {
            if let Some(s) = w.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty()
                    && !trigger_words
                        .iter()
                        .any(|t| t.eq_ignore_ascii_case(trimmed))
                {
                    trigger_words.push(trimmed.to_string());
                }
            }
        }
    } else if let Some(act_text) = root
        .get("activation text")
        .or_else(|| root.get("trigger_words"))
        .and_then(|v| v.as_str())
    {
        for part in act_text.split(',') {
            let trimmed = part.trim();
            if !trimmed.is_empty()
                && !trigger_words
                    .iter()
                    .any(|t| t.eq_ignore_ascii_case(trimmed))
            {
                trigger_words.push(trimmed.to_string());
            }
        }
    }

    // Hash resolution
    let hash = root
        .get("files")
        .and_then(|f| f.as_array())
        .and_then(|arr| arr.first())
        .and_then(|f0| f0.get("hashes"))
        .and_then(|h| {
            h.get("AutoV2")
                .or_else(|| h.get("SHA256"))
                .and_then(|v| v.as_str())
        })
        .or_else(|| {
            root.get("hashes")
                .and_then(|h| h.get("AutoV2").and_then(|v| v.as_str()))
        })
        .or_else(|| root.get("sha256").and_then(|v| v.as_str()))
        .map(|s| s.trim().to_string());

    // Description
    let description = root
        .get("description")
        .and_then(|v| v.as_str())
        .map(strip_html_tags);

    // Recommended / preferred weight
    let weight_default = root
        .get("preferred weight")
        .or_else(|| root.get("weight"))
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0);

    // Preview URL
    let preview_url = root
        .get("images")
        .and_then(|arr| arr.as_array())
        .and_then(|a| a.first())
        .and_then(|img| img.get("url"))
        .and_then(|u| u.as_str())
        .map(|s| s.to_string());

    let lora = LoraModel {
        id: 0,
        name,
        hash,
        trigger_words,
        preview_url,
        description,
        weight_default,
        created_at: String::new(),
        updated_at: String::new(),
    };

    let database = db(&state)?;
    database.save_lora(&lora).map_err(|e| e.to_string())
}

/// Recursively scan a directory for LoRA `.civitai.info` or metadata `.json` files
/// and import all found entries into the local LoRA database.
#[tauri::command]
pub fn scan_loras_directory(dir_path: String, state: State<'_, AppState>) -> Result<usize, String> {
    let root = Path::new(&dir_path);
    if !root.is_dir() {
        return Err(format!("Not a directory: {dir_path}"));
    }

    let mut count = 0;
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.is_file() {
                let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if (fname.ends_with(".civitai.info") || fname.ends_with(".info"))
                    && import_lora_civitai_info(path.to_string_lossy().to_string(), state.clone())
                        .is_ok()
                {
                    count += 1;
                }
            }
        }
    }

    Ok(count)
}

// --- Application Configuration & Storage Directory Management ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableColumnPreference {
    pub id: String,
    pub visible: bool,
    pub width: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub config_revision: u64,
    #[serde(default = "default_migrated")]
    pub legacy_migration_complete: bool,
    pub locale: String,
    pub auto_scan: bool,
    #[serde(default = "default_startup_scan_interval")]
    pub startup_scan_interval_minutes: u32,
    #[serde(default = "default_theme")]
    pub theme: String,
    pub blur_nsfw: bool,
    pub show_card_badges: bool,
    pub default_view: String,
    #[serde(default)]
    pub table_columns: Vec<TableColumnPreference>,
    pub thumbnail_max_edge: u32,
    #[serde(default = "default_thumbnail_cache_budget_mb")]
    pub thumbnail_cache_budget_mb: u64,
    pub similarity_limit: u32,
    pub auto_check_update: bool,
    pub silent_install: bool,
    #[serde(default)]
    pub has_completed_onboarding: bool,
    #[serde(default)]
    pub has_completed_omera_setup: bool,
    #[serde(default = "default_auto_stack")]
    pub auto_stack: bool,
    #[serde(default = "default_stack_similarity")]
    pub stack_similarity_threshold: f64,
    #[serde(default = "default_stack_time_window")]
    pub stack_time_window_minutes: i64,
    #[serde(default)]
    pub allow_multiple_open_stacks: bool,
    #[serde(default)]
    pub suppressed_warnings: Vec<String>,
    #[serde(default = "default_comfyui_url")]
    pub comfyui_url: String,
    #[serde(default = "default_webui_url")]
    pub webui_url: String,
    #[serde(default = "default_storage_backend")]
    pub storage_backend: String,
    #[serde(default)]
    pub remote_connection_url: String,
    #[serde(default = "default_client_identifier")]
    pub client_identifier: String,
    #[serde(default)]
    pub root_mappings: HashMap<String, String>,
    #[serde(default)]
    pub cloud_backup: omera_domain::CloudBackupConfig,
    #[serde(default)]
    pub allow_override_existing_prompt: bool,
    /// Whether the loopback capture endpoint listens. Off by default; no
    /// socket exists until the user turns this on.
    #[serde(default)]
    pub capture_enabled: bool,
    /// Port the capture endpoint binds on `127.0.0.1`.
    #[serde(default = "default_capture_port")]
    pub capture_port: u16,
}

fn default_comfyui_url() -> String {
    "http://127.0.0.1:8188".to_string()
}

fn default_webui_url() -> String {
    "http://127.0.0.1:7860".to_string()
}

fn default_storage_backend() -> String {
    "sqlite".to_string()
}

fn default_client_identifier() -> String {
    "local_client".to_string()
}

fn default_capture_port() -> u16 {
    8724
}

fn default_auto_stack() -> bool {
    false
}

fn default_startup_scan_interval() -> u32 {
    360
}

fn default_theme() -> String {
    "system".to_string()
}

fn default_thumbnail_cache_budget_mb() -> u64 {
    2048
}

fn default_stack_similarity() -> f64 {
    0.85
}

fn default_stack_time_window() -> i64 {
    180
}

fn default_migrated() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            config_revision: 0,
            legacy_migration_complete: false,
            locale: "auto".to_string(),
            auto_scan: false,
            startup_scan_interval_minutes: default_startup_scan_interval(),
            theme: default_theme(),
            blur_nsfw: true,
            show_card_badges: true,
            default_view: "grid".to_string(),
            table_columns: Vec::new(),
            thumbnail_max_edge: 384,
            thumbnail_cache_budget_mb: default_thumbnail_cache_budget_mb(),
            similarity_limit: 50,
            auto_check_update: true,
            silent_install: false,
            has_completed_onboarding: false,
            has_completed_omera_setup: false,
            auto_stack: false,
            stack_similarity_threshold: 0.85,
            stack_time_window_minutes: 180,
            allow_multiple_open_stacks: false,
            suppressed_warnings: Vec::new(),
            comfyui_url: default_comfyui_url(),
            webui_url: default_webui_url(),
            storage_backend: default_storage_backend(),
            remote_connection_url: String::new(),
            client_identifier: default_client_identifier(),
            root_mappings: HashMap::new(),
            cloud_backup: omera_domain::CloudBackupConfig::default(),
            allow_override_existing_prompt: false,
            capture_enabled: false,
            capture_port: default_capture_port(),
        }
    }
}

#[cfg(test)]
mod app_config_tests {
    use super::AppConfig;

    #[test]
    fn table_preferences_round_trip_with_frontend_field_names() {
        let mut value = serde_json::to_value(AppConfig::default()).unwrap();
        value["table_columns"] = serde_json::json!([
            {"id": "prompt", "visible": true, "width": 240},
            {"id": "model", "visible": false, "width": 100}
        ]);
        let config: AppConfig = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(config.table_columns[0].id, "prompt");
        assert_eq!(config.table_columns[0].width, 240);
        assert!(!config.table_columns[1].visible);
        assert_eq!(
            serde_json::to_value(config).unwrap()["table_columns"],
            value["table_columns"]
        );
    }

    #[test]
    fn legacy_config_receives_defaults_for_new_preferences() {
        let mut value = serde_json::to_value(AppConfig::default()).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .remove("has_completed_omera_setup");
        value.as_object_mut().unwrap().remove("suppressed_warnings");
        value
            .as_object_mut()
            .unwrap()
            .remove("startup_scan_interval_minutes");
        value.as_object_mut().unwrap().remove("theme");
        value.as_object_mut().unwrap().remove("table_columns");
        value
            .as_object_mut()
            .unwrap()
            .remove("thumbnail_cache_budget_mb");
        value.as_object_mut().unwrap().remove("comfyui_url");
        value.as_object_mut().unwrap().remove("webui_url");
        value.as_object_mut().unwrap().remove("storage_backend");
        value
            .as_object_mut()
            .unwrap()
            .remove("remote_connection_url");
        value.as_object_mut().unwrap().remove("client_identifier");
        value.as_object_mut().unwrap().remove("root_mappings");

        let config: AppConfig = serde_json::from_value(value).unwrap();
        assert!(!config.has_completed_omera_setup);
        assert!(config.suppressed_warnings.is_empty());
        assert_eq!(config.startup_scan_interval_minutes, 360);
        assert_eq!(config.theme, "system");
        assert!(config.table_columns.is_empty());
        assert_eq!(config.thumbnail_cache_budget_mb, 2048);
        assert_eq!(config.comfyui_url, "http://127.0.0.1:8188");
        assert_eq!(config.webui_url, "http://127.0.0.1:7860");
        assert_eq!(config.storage_backend, "sqlite");
        assert_eq!(config.remote_connection_url, "");
        assert_eq!(config.client_identifier, "local_client");
        assert!(config.root_mappings.is_empty());
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoragePaths {
    pub data_dir: String,
    pub config_file: String,
    pub database_file: String,
    pub thumbnails_dir: String,
    pub models_dir: String,
    pub updates_dir: String,
}

/// Retrieve the persisted application configuration from config.json.
#[tauri::command]
pub fn get_app_config(app: AppHandle) -> Result<AppConfig, String> {
    crate::config_store::load(
        &app.path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join("config.json"),
    )
}

/// Save the application configuration to config.json in the app data directory.
#[tauri::command]
pub fn save_app_config(app: AppHandle, config: AppConfig) -> Result<AppConfig, String> {
    crate::config_store::save(
        &app.path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join("config.json"),
        config,
    )
}

/// Retrieve all standard storage and cache paths.
#[tauri::command]
pub fn get_storage_paths(app: AppHandle) -> Result<StoragePaths, String> {
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let _ = std::fs::create_dir_all(&data_dir);
    let _ = std::fs::create_dir_all(data_dir.join("thumbnails"));
    let _ = std::fs::create_dir_all(data_dir.join("models"));
    let _ = std::fs::create_dir_all(data_dir.join("updates"));

    Ok(StoragePaths {
        data_dir: data_dir.to_string_lossy().to_string(),
        config_file: data_dir.join("config.json").to_string_lossy().to_string(),
        database_file: active_database_path(&data_dir)?
            .to_string_lossy()
            .to_string(),
        thumbnails_dir: data_dir.join("thumbnails").to_string_lossy().to_string(),
        models_dir: data_dir.join("models").to_string_lossy().to_string(),
        updates_dir: data_dir.join("updates").to_string_lossy().to_string(),
    })
}

/// Open a designated storage directory or highlight a file in the system file manager.
#[tauri::command]
pub fn open_storage_dir(app: AppHandle, target: String) -> Result<(), String> {
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;

    let path_to_open = match target.as_str() {
        "config" => data_dir.join("config.json"),
        "database" => active_database_path(&data_dir)?,
        "thumbnails" => data_dir.join("thumbnails"),
        "models" => data_dir.join("models"),
        "updates" => data_dir.join("updates"),
        _ => data_dir.clone(),
    };

    if !path_to_open.exists() {
        if path_to_open.is_file() || target == "config" || target == "database" {
            // Parent dir must exist
            let _ = std::fs::create_dir_all(&data_dir);
        } else {
            let _ = std::fs::create_dir_all(&path_to_open);
        }
    }

    let p_str = path_to_open.to_string_lossy().to_string();
    if path_to_open.is_file() {
        reveal_in_file_manager(p_str)
    } else {
        #[cfg(target_os = "windows")]
        {
            std::process::Command::new("explorer")
                .arg(&p_str)
                .spawn()
                .map_err(|e| format!("Failed to open explorer: {e}"))?;
            Ok(())
        }
        #[cfg(target_os = "macos")]
        {
            std::process::Command::new("open")
                .arg(&p_str)
                .spawn()
                .map_err(|e| format!("Failed to open Finder: {e}"))?;
            Ok(())
        }
        #[cfg(target_os = "linux")]
        {
            std::process::Command::new("xdg-open")
                .arg(&p_str)
                .spawn()
                .map_err(|e| format!("Failed to open file manager: {e}"))?;
            Ok(())
        }
    }
}

// --- In-App Auto Update Download & In-Place Installation ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateDownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub speed_bytes_per_sec: u64,
    pub done: bool,
    pub target_file: Option<String>,
}

/// Fetch only the official update metadata, outside WebView CSP/CORS restrictions.
#[tauri::command]
pub async fn fetch_update_metadata(
    fallback: bool,
) -> Result<crate::update_metadata::UpdateMetadataResponse, String> {
    tauri::async_runtime::spawn_blocking(move || crate::update_metadata::fetch(fallback))
        .await
        .map_err(|error| error.to_string())?
}

/// Download an update asset directly into updates/ directory, reporting progress via events.
#[tauri::command]
pub async fn download_update(
    app: AppHandle,
    url: String,
    filename: String,
) -> Result<String, String> {
    use std::io::{Read, Write};
    crate::update_verification::trusted_key()?;
    crate::update_verification::validate_url(&url)?;

    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let updates_dir = data_dir.join("updates");
    std::fs::create_dir_all(&updates_dir).map_err(|e| e.to_string())?;

    let clean_filename = Path::new(&filename)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("omera_update_installer.exe")
        .to_string();
    let dest_path = updates_dir.join(&clean_filename);
    let temporary = tempfile::NamedTempFile::new_in(&updates_dir).map_err(|e| e.to_string())?;
    let tmp_path = temporary.path().to_path_buf();

    let app_clone = app.clone();
    let url_clone = url.clone();
    let dest_path_clone = dest_path.clone();

    tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        let agent = crate::update_network::agent(std::time::Duration::from_secs(600))?;

        let resp = agent
            .get(&url_clone)
            .set("User-Agent", "Omera-Updater")
            .call()
            .map_err(|e| format!("Download request failed: {e}"))?;

        if !resp.get_url().starts_with("https://") {
            return Err("Insecure update redirect".into());
        }
        let total_bytes = resp
            .header("content-length")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);

        let mut reader = resp.into_reader();
        let mut file = std::fs::File::create(&tmp_path)
            .map_err(|e| format!("Failed to create temporary update file: {e}"))?;

        let mut buffer = [0u8; 64 * 1024];
        let mut downloaded_bytes = 0u64;
        let mut last_progress_time = std::time::Instant::now();
        let mut bytes_since_last_progress = 0u64;
        let mut speed_bytes_per_sec = 0u64;

        loop {
            let read_len = reader
                .read(&mut buffer)
                .map_err(|e| format!("Failed reading download stream: {e}"))?;

            if read_len == 0 {
                break;
            }

            file.write_all(&buffer[..read_len])
                .map_err(|e| format!("Failed writing to update file: {e}"))?;

            downloaded_bytes += read_len as u64;
            bytes_since_last_progress += read_len as u64;

            let elapsed = last_progress_time.elapsed();
            if elapsed >= std::time::Duration::from_millis(200) {
                let secs = elapsed.as_secs_f64();
                if secs > 0.0 {
                    speed_bytes_per_sec = (bytes_since_last_progress as f64 / secs) as u64;
                }
                last_progress_time = std::time::Instant::now();
                bytes_since_last_progress = 0;

                let percent = if total_bytes > 0 {
                    (downloaded_bytes as f64 / total_bytes as f64 * 100.0).min(100.0)
                } else {
                    0.0
                };

                let _ = app_clone.emit(
                    "update-download-progress",
                    UpdateDownloadProgress {
                        downloaded_bytes,
                        total_bytes,
                        percent,
                        speed_bytes_per_sec,
                        done: false,
                        target_file: None,
                    },
                );
            }
        }

        file.flush()
            .map_err(|e| format!("Failed to flush update file: {e}"))?;
        drop(file);

        // Byte transfer is complete; execution still requires the verified
        // command result. Publish this boundary even for fast/small downloads.
        let _ = app_clone.emit(
            "update-download-progress",
            UpdateDownloadProgress {
                downloaded_bytes,
                total_bytes: downloaded_bytes,
                percent: 100.0,
                speed_bytes_per_sec: 0,
                done: false,
                target_file: None,
            },
        );

        let signature_response = agent
            .get(&format!("{url_clone}.minisig"))
            .call()
            .map_err(|e| format!("Missing update signature: {e}"))?;
        if !signature_response.get_url().starts_with("https://") {
            return Err("Insecure signature redirect".into());
        }
        let mut signature = String::new();
        signature_response
            .into_reader()
            .take(8192)
            .read_to_string(&mut signature)
            .map_err(|e| e.to_string())?;
        crate::update_verification::verify(&tmp_path, &signature)?;
        std::fs::write(dest_path_clone.with_extension("minisig"), signature)
            .map_err(|e| e.to_string())?;
        if dest_path_clone.exists() {
            let _ = std::fs::remove_file(&dest_path_clone);
        }
        temporary
            .persist(&dest_path_clone)
            .map_err(|e| e.to_string())?;

        let final_path_str = dest_path_clone.to_string_lossy().to_string();

        let _ = app_clone.emit(
            "update-download-progress",
            UpdateDownloadProgress {
                downloaded_bytes,
                total_bytes: if total_bytes == 0 {
                    downloaded_bytes
                } else {
                    total_bytes
                },
                percent: 100.0,
                speed_bytes_per_sec: 0,
                done: true,
                target_file: Some(final_path_str.clone()),
            },
        );

        Ok(final_path_str)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Launch the downloaded installer to execute in-place upgrade and cleanly exit current process.
#[tauri::command]
pub fn install_update(
    app: AppHandle,
    installer_path: String,
    silent: Option<bool>,
) -> Result<(), String> {
    let p = Path::new(&installer_path);
    if !p.exists() {
        return Err(format!("Installer file not found: {installer_path}"));
    }

    let canonical = p.canonicalize().map_err(|e| e.to_string())?;
    let updates = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("updates")
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if canonical.parent() != Some(updates.as_path()) {
        return Err("Installer is outside the managed updates directory".into());
    }
    let signature = std::fs::read_to_string(canonical.with_extension("minisig"))
        .map_err(|e| format!("Missing update signature: {e}"))?;
    crate::update_verification::verify(&canonical, &signature)?;

    let _is_silent = silent.unwrap_or(false);

    #[cfg(target_os = "windows")]
    {
        let system_root = std::env::var_os("SystemRoot");
        let mut cmd = crate::update_installation::windows_installer_command(
            &canonical,
            _is_silent,
            system_root.as_deref(),
        )?;
        cmd.spawn()
            .map_err(|e| format!("Failed to launch installer: {e}"))?;
        app.exit(0);
    }

    #[cfg(target_os = "macos")]
    {
        use std::process::Command;
        if installer_path.ends_with(".dmg") {
            Command::new("open")
                .arg(&installer_path)
                .spawn()
                .map_err(|e| format!("Failed to open DMG: {e}"))?;
        } else {
            Command::new("open")
                .arg("-R")
                .arg(&installer_path)
                .spawn()
                .map_err(|e| format!("Failed to reveal update: {e}"))?;
        }
        app.exit(0);
    }

    #[cfg(target_os = "linux")]
    {
        use std::process::Command;
        if installer_path.ends_with(".AppImage") {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(metadata) = std::fs::metadata(&installer_path) {
                    let mut perms = metadata.permissions();
                    perms.set_mode(0o755);
                    let _ = std::fs::set_permissions(&installer_path, perms);
                }
            }
            Command::new(&installer_path)
                .spawn()
                .map_err(|e| format!("Failed to launch AppImage: {e}"))?;
            app.exit(0);
        } else {
            let parent = p.parent().unwrap_or(p);
            Command::new("xdg-open")
                .arg(parent)
                .spawn()
                .map_err(|e| format!("Failed to open file manager: {e}"))?;
        }
    }

    Ok(())
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DesktopShortcutResult {
    pub success: bool,
    pub path: String,
    pub message: String,
}

/// Checks whether an Omera desktop shortcut currently exists on the user's desktop.
#[tauri::command]
pub fn check_desktop_shortcut_exists() -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        let script = r#"
            $desktop = [Environment]::GetFolderPath([Environment+SpecialFolder]::Desktop);
            if (-not (Test-Path $desktop)) {
                $desktop = [System.IO.Path]::Combine($env:USERPROFILE, "Desktop");
            }
            $shortcutPath = [System.IO.Path]::Combine($desktop, "Omera.lnk");
            if (Test-Path $shortcutPath) { Write-Output "1" } else { Write-Output "0" }
        "#;
        let output = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .output()
            .map_err(|e| format!("Failed to check desktop shortcut: {e}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok(stdout == "1")
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(false)
    }
}

/// Creates or updates an Omera desktop shortcut on the user's desktop (Windows only).
#[tauri::command]
pub fn create_desktop_shortcut(_app: AppHandle) -> Result<DesktopShortcutResult, String> {
    #[cfg(target_os = "windows")]
    {
        let current_exe = std::env::current_exe()
            .map_err(|e| format!("Cannot locate current executable: {e}"))?;
        let exe_str = current_exe.to_string_lossy().to_string();
        let script = format!(
            r#"
            $desktop = [Environment]::GetFolderPath([Environment+SpecialFolder]::Desktop);
            if (-not (Test-Path $desktop)) {{
                $desktop = [System.IO.Path]::Combine($env:USERPROFILE, "Desktop");
            }}
            $shortcutPath = [System.IO.Path]::Combine($desktop, "Omera.lnk");
            $ws = New-Object -ComObject WScript.Shell;
            $s = $ws.CreateShortcut($shortcutPath);
            $s.TargetPath = '{}';
            $s.WorkingDirectory = [System.IO.Path]::GetDirectoryName('{}');
            $s.IconLocation = '{}';
            $s.Description = 'Omera - Local Asset Manager & Studio';
            $s.Save();
            Write-Output $shortcutPath;
            "#,
            exe_str.replace('\'', "''"),
            exe_str.replace('\'', "''"),
            exe_str.replace('\'', "''")
        );

        let output = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .map_err(|e| format!("Failed to execute shortcut creation: {e}"))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).to_string();
            return Err(format!("Shortcut creation failed: {stderr}"));
        }

        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok(DesktopShortcutResult {
            success: true,
            path: stdout,
            message: "Desktop shortcut created successfully".into(),
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(DesktopShortcutResult {
            success: false,
            path: String::new(),
            message: "Desktop shortcut creation is only supported on Windows".into(),
        })
    }
}

// ---------------------------------------------------------------------------
// AIGC Ingestion Pipeline & Local AI Tool Autodetection
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn autodetect_local_ai_paths() -> Result<Vec<PipelineDetectedPath>, String> {
    let mut detected = Vec::new();

    #[cfg(target_os = "windows")]
    let drive_roots: Vec<String> = (b'C'..=b'Z')
        .map(|d| format!("{}:\\", d as char))
        .filter(|root| Path::new(root).exists())
        .collect();

    #[cfg(not(target_os = "windows"))]
    let drive_roots: Vec<String> = vec![
        std::env::var("HOME").unwrap_or_else(|_| "/root".to_string()),
        "/opt".to_string(),
        "/media".to_string(),
    ];

    let patterns = [
        (
            "Stable Diffusion WebUI",
            "stable-diffusion-webui/outputs/txt2img-images",
            "txt2img",
        ),
        (
            "Stable Diffusion WebUI",
            "stable-diffusion-webui/outputs/img2img-images",
            "img2img",
        ),
        (
            "Stable Diffusion WebUI",
            "sd.webui/outputs/txt2img-images",
            "txt2img",
        ),
        (
            "Stable Diffusion WebUI (Aki)",
            "sd-webui-aki/outputs/txt2img-images",
            "txt2img",
        ),
        (
            "Stable Diffusion WebUI (Aki)",
            "sd-webui-aki/outputs/img2img-images",
            "img2img",
        ),
        ("ComfyUI", "ComfyUI/output", "output"),
        (
            "ComfyUI (Portable)",
            "ComfyUI_windows_portable/ComfyUI/output",
            "output",
        ),
        ("ComfyUI (Aki)", "ComfyUI-aki/ComfyUI/output", "output"),
        ("Fooocus", "Fooocus/outputs", "outputs"),
        ("Fooocus (MRE)", "Fooocus-MRE/outputs", "outputs"),
        ("InvokeAI", "invokeai/outputs", "outputs"),
    ];

    for root in drive_roots {
        let root_path = Path::new(&root);
        for (tool, rel_path, cat) in &patterns {
            let candidate = root_path.join(rel_path);
            if candidate.is_dir() {
                let p = candidate.display().to_string();
                if !detected.iter().any(|d: &PipelineDetectedPath| d.path == p) {
                    detected.push(PipelineDetectedPath {
                        tool_name: tool.to_string(),
                        path: p,
                        category: cat.to_string(),
                    });
                }
            }
        }
    }

    Ok(detected)
}

#[tauri::command]
pub fn harvest_pipeline_folder(
    folder_id: i64,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    let db = db(&state)?;
    let report = omera_scan::pipeline::harvest_pipeline_folder(&db, folder_id, None)
        .map_err(|e| e.to_string())?;
    Ok(report.harvested_count)
}

#[tauri::command]
pub fn process_pipeline_cleanups(state: State<'_, AppState>) -> Result<u64, String> {
    let db = db(&state)?;
    let report =
        omera_scan::pipeline::process_pipeline_cleanups(&db, None).map_err(|e| e.to_string())?;
    Ok(report.deleted_count)
}

#[tauri::command]
pub fn get_pipeline_cleanup_queue(
    limit: Option<usize>,
    state: State<'_, AppState>,
) -> Result<Vec<CleanupQueueItem>, String> {
    let db = db(&state)?;
    omera_scan::pipeline::get_pipeline_cleanup_queue(&db, limit).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Image Stacking & Burst Grouping
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn stack_images(
    file_ids: Vec<i64>,
    custom_stack_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let db = db(&state)?;
    db.stack_images(&file_ids, custom_stack_id.as_deref())
        .map_err(|e| e.to_string())
}

#[derive(Debug, Serialize)]
pub struct StackMergeResult {
    pub stack_id: String,
    pub members: Vec<ImageFile>,
}

#[tauri::command]
pub fn merge_stacks(
    target_stack_id: String,
    source_stack_ids: Vec<String>,
    standalone_file_ids: Vec<i64>,
    state: State<'_, AppState>,
) -> Result<StackMergeResult, String> {
    let db = db(&state)?;
    db.merge_stacks(&target_stack_id, &source_stack_ids, &standalone_file_ids)
        .map_err(|e| e.to_string())?;
    let members = db
        .get_stack_members(&target_stack_id)
        .map_err(|e| e.to_string())?;
    Ok(StackMergeResult {
        stack_id: target_stack_id,
        members,
    })
}

#[tauri::command]
pub fn unstack_images(stack_id: String, state: State<'_, AppState>) -> Result<u64, String> {
    let db = db(&state)?;
    db.unstack_images(&stack_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_stack_hero(
    stack_id: String,
    hero_file_id: i64,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let db = db(&state)?;
    db.set_stack_hero(&stack_id, hero_file_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_stack_members(
    stack_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<ImageFile>, String> {
    let db = db(&state)?;
    db.get_stack_members(&stack_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_stacks(
    folder_id: Option<i64>,
    state: State<'_, AppState>,
) -> Result<Vec<StackSummary>, String> {
    let db = db(&state)?;
    db.list_stacks(folder_id).map_err(|e| e.to_string())
}

pub(crate) fn cull_stack_drafts_core(
    db: &Database,
    stack_id: &str,
    min_rating: u8,
) -> Result<u64, String> {
    let _mutation_lock = omera_storage::mutation::begin_file_mutation(db, "cull")
        .map_err(|error| error.to_string())?;
    let files_to_cull: Vec<(i64, String)> = {
        let cull_ids = db
            .get_stack_cull_candidate_ids(stack_id, min_rating)
            .map_err(|e| e.to_string())?;

        let mut list = Vec::new();
        for id in cull_ids {
            if let Ok(Some(file)) = db.get_file_by_id(id) {
                list.push((id, file.path));
            }
        }
        list
    };
    if files_to_cull.is_empty() {
        return Ok(0);
    }
    let paths: Vec<String> = files_to_cull.iter().map(|(_, path)| path.clone()).collect();
    let plan = omera_scan::file_operations::plan_with_database(
        db,
        &paths,
        None,
        omera_scan::file_operations::Operation::Trash,
    )?;
    let plan_for_path = |path: &str| plan.items.iter().find(|item| item.path == path);

    let mut trashed = 0;

    for (id, path) in files_to_cull {
        let Some(item) = plan_for_path(&path) else {
            continue;
        };
        if !item.allowed {
            continue;
        }
        // Collect only the planned files: owned sidecars are verified against
        // sibling media and content, and read-only linked sources stay blocked.
        let to_delete: Vec<PathBuf> = item
            .affected_files
            .iter()
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .collect();

        let journal_side = omera_storage::operation_journal::JournalSide::observe(Path::new(&path))
            .unwrap_or(omera_storage::operation_journal::JournalSide {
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
        // If files exist on disk, trash::delete_all must succeed before removing DB record
        if !to_delete.is_empty() {
            if let Err(e) = trash::delete_all(&to_delete) {
                journal.failed();
                eprintln!("Failed to trash file(s) for file_id {id}: {e}");
                continue;
            }
        }
        journal.applied();

        // Only remove database row after confirmed filesystem success (or if file was already missing)
        if let Err(e) = db.delete_file_by_id(id) {
            journal.failed();
            eprintln!("Failed to delete database record for file_id {id}: {e}");
            continue;
        }
        journal.verified();

        trashed += 1;
    }

    Ok(trashed)
}

#[tauri::command]
pub fn cull_stack_drafts(
    stack_id: String,
    min_rating: u8,
    state: State<'_, AppState>,
) -> Result<u64, String> {
    let db = db(&state)?;
    cull_stack_drafts_core(&db, &stack_id, min_rating)
}

#[derive(Debug, Clone, Serialize)]
pub struct AutoStackResult {
    pub created_stacks: usize,
    pub stacked_images: usize,
    pub eligible_images: usize,
    pub skipped_without_prompt: usize,
}

#[tauri::command]
pub fn auto_stack_images(
    folder_id: Option<i64>,
    similarity_threshold: Option<f32>,
    time_window_minutes: Option<i64>,
    state: State<'_, AppState>,
) -> Result<AutoStackResult, String> {
    let db = db(&state)?;
    let threshold = similarity_threshold.unwrap_or(0.85);
    let time_window_secs = time_window_minutes.unwrap_or(180).max(0).saturating_mul(60);

    let criteria = SearchCriteria {
        folder_id,
        sort: Some(FileSortField::ModifiedAt),
        direction: Some(SortDirection::Asc),
        ..Default::default()
    };
    let files = db.search_files(&criteria).map_err(|e| e.to_string())?;

    let candidates = files
        .into_iter()
        .filter_map(|file| {
            Some(PromptStackCandidate {
                file_id: file.id?,
                folder_id: file.folder_id,
                modified_at: file.modified_at,
                prompt: file
                    .metadata
                    .as_ref()
                    .and_then(|metadata| metadata.prompt.clone())
                    .unwrap_or_default(),
                model_name: file
                    .metadata
                    .as_ref()
                    .and_then(|metadata| metadata.model_name.clone()),
                is_stacked: file.stack_id.is_some(),
            })
        })
        .collect::<Vec<_>>();
    let plan = plan_prompt_stacks(&candidates, threshold, time_window_secs);
    let stacked_images = plan.groups.iter().map(Vec::len).sum();
    for group in &plan.groups {
        db.stack_images(group, None)
            .map_err(|error| error.to_string())?;
    }

    Ok(AutoStackResult {
        created_stacks: plan.groups.len(),
        stacked_images,
        eligible_images: plan.eligible_images,
        skipped_without_prompt: plan.skipped_without_prompt,
    })
}

// --- Generation Interoperability (ComfyUI & SD WebUI) ---

#[tauri::command]
pub async fn check_generation_service(
    endpoint: String,
    service_type: String,
) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let base = endpoint.trim_end_matches('/');
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(std::time::Duration::from_secs(3))
            .timeout_read(std::time::Duration::from_secs(3))
            .build();

        let primary_url = match service_type.as_str() {
            "comfyui" => format!("{base}/system_stats"),
            "webui" => format!("{base}/sdapi/v1/options"),
            _ => format!("{base}/"),
        };

        if let Ok(res) = agent.get(&primary_url).call() {
            if res.status() == 200 {
                return Ok(true);
            }
        }

        // Fallback URLs
        let fallback_url = match service_type.as_str() {
            "comfyui" => format!("{base}/prompt"),
            "webui" => format!("{base}/docs"),
            _ => return Ok(false),
        };

        if let Ok(res) = agent.get(&fallback_url).call() {
            if res.status() == 200 {
                return Ok(true);
            }
        }

        Ok(false)
    })
    .await
    .map_err(|e| e.to_string())?
}

pub fn prepare_comfyui_prompt_payload(
    parsed: &serde_json::Value,
    client_id: Option<&str>,
) -> serde_json::Value {
    omera_comfy::protocol::submission_payload(parsed, client_id)
}

#[tauri::command]
pub async fn start_comfyui_monitor(
    endpoint: String,
    output_folder_id: Option<i64>,
    on_event: tauri::ipc::Channel<omera_comfy::protocol::MonitorEvent>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<omera_comfy::protocol::SessionInfo, String> {
    let monitor = state.comfy_monitor.clone();
    let mapping = if let Some(id) = output_folder_id {
        let url = omera_comfy::protocol::endpoint(&endpoint)?;
        if !matches!(
            url.host_str(),
            Some("127.0.0.1" | "localhost" | "[::1]" | "::1")
        ) {
            return Err("Completion indexing requires a local ComfyUI endpoint".into());
        }
        let db = state.db.lock().map_err(|e| e.to_string())?;
        db.find_folder_by_id(id)
            .map_err(|e| e.to_string())?
            .filter(|f| {
                f.folder_type == "link"
                    || (f.folder_type == "pipeline"
                        && f.auto_harvest
                        && f.ingest_action.as_deref() == Some("copy"))
            })
            .ok_or("Select a linked folder or an enabled copy-only pipeline")?;
        Some((
            id,
            db.path().ok_or("Database path unavailable")?.to_path_buf(),
        ))
    } else {
        None
    };
    tauri::async_runtime::spawn_blocking(move || {
        let errors = on_event.clone();
        let images: Option<omera_comfy::monitor::CompletedImages> = mapping.map(|(id, path)| {
            std::sync::Arc::new(
                move |paths: Vec<std::path::PathBuf>, stop: &std::sync::atomic::AtomicBool| {
                    if let Err(error) = omera_scan::comfy_ingest::index_completed_images(
                        &path,
                        id,
                        &paths,
                        stop,
                        |stats| {
                            let _ = app.emit(
                                "library-files-changed",
                                crate::watcher::LibraryFilesChanged {
                                    folder_id: id,
                                    stats,
                                },
                            );
                        },
                    ) {
                        let _ = errors.send(omera_comfy::protocol::MonitorEvent::Connection {
                            status: "degraded".into(),
                            error: Some(error),
                        });
                    }
                },
            ) as omera_comfy::monitor::CompletedImages
        });
        monitor.start_with_images(
            &endpoint,
            std::sync::Arc::new(move |event| on_event.send(event).is_ok()),
            images,
        )
    })
    .await
    .map_err(|_| "ComfyUI monitor worker failed".to_string())?
}

#[tauri::command]
pub async fn stop_comfyui_monitor(
    session_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if session_id.is_empty() || session_id.len() > 128 {
        return Err("Invalid monitor session ID".into());
    }
    let monitor = state.comfy_monitor.clone();
    tauri::async_runtime::spawn_blocking(move || monitor.stop(&session_id))
        .await
        .map_err(|_| "ComfyUI monitor worker failed".to_string())?
}

#[tauri::command]
pub async fn send_to_comfyui(
    endpoint: String,
    workflow_json: String,
    state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let client_id = state.comfy_monitor.client_for_endpoint(&endpoint);
    tauri::async_runtime::spawn_blocking(move || {
        let base = endpoint.trim_end_matches('/');
        let target_url = format!("{base}/prompt");

        let parsed: serde_json::Value = serde_json::from_str(&workflow_json)
            .map_err(|e| format!("Invalid workflow JSON: {e}"))?;

        let payload = prepare_comfyui_prompt_payload(&parsed, client_id.as_deref());
        let body = serde_json::to_string(&payload)
            .map_err(|e| format!("Failed to serialize ComfyUI payload: {e}"))?;

        let agent = ureq::AgentBuilder::new()
            .timeout_connect(std::time::Duration::from_secs(5))
            .timeout_read(std::time::Duration::from_secs(10))
            .build();

        let res = agent
            .post(&target_url)
            .set("Content-Type", "application/json")
            .send_string(&body)
            .map_err(|e| format!("Failed to send to ComfyUI ({target_url}): {e}"))?;

        let json: serde_json::Value = serde_json::from_reader(res.into_reader())
            .map_err(|e| format!("Failed to parse ComfyUI response: {e}"))?;

        Ok(json)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn comfyui_image_nodes(
    workflow_json: String,
) -> Result<Vec<omera_comfy::input::ImageNode>, String> {
    let parsed: serde_json::Value = serde_json::from_str(&workflow_json)
        .map_err(|_| "This image has no readable ComfyUI workflow".to_string())?;
    omera_comfy::input::image_nodes(&parsed).map_err(|error| error.message())
}

/// Send a library image to ComfyUI as a workflow input.
///
/// The image is uploaded once, its stored name is written into the node the
/// user picked, and the resulting graph is submitted. The library row and the
/// file on disk are read, never written: the reference stays exactly as it is.
#[tauri::command]
pub async fn send_image_to_comfyui_input(
    endpoint: String,
    file_id: i64,
    workflow_json: String,
    node_id: String,
    state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let client_id = state.comfy_monitor.client_for_endpoint(&endpoint);
    let target = omera_comfy::protocol::endpoint(&endpoint)?;
    let path = {
        let db = state.db.lock().map_err(|error| error.to_string())?;
        let file = db
            .get_file_by_id(file_id)
            .map_err(|error| error.to_string())?
            .ok_or("That image is no longer in the library")?;
        std::path::PathBuf::from(&file.path)
    };
    tauri::async_runtime::spawn_blocking(move || {
        let graph: serde_json::Value = serde_json::from_str(&workflow_json)
            .map_err(|_| "This image has no readable ComfyUI workflow".to_string())?;
        // Validity of the chosen node is checked before the upload, so a graph
        // that cannot take an image never leaves a stray file in ComfyUI.
        omera_comfy::input::image_nodes(&graph).map_err(|error| error.message())?;

        let bytes = std::fs::read(&path)
            .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("png")
            .to_ascii_lowercase();
        let content_type = match extension.as_str() {
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "avif" => "image/avif",
            "gif" => "image/gif",
            "bmp" => "image/bmp",
            "mp4" => "video/mp4",
            "webm" => "video/webm",
            _ => "image/png",
        };
        // A send must never collide with another send or another user's file:
        // ComfyUI writes into input/ by name, so the name carries the file id.
        let upload_name = format!(
            "omera-{}-{}.{}",
            file_id,
            uuid::Uuid::new_v4().simple(),
            extension
        );
        let uploaded =
            omera_comfy::upload::upload_image(&target, &upload_name, content_type, &bytes)
                .map_err(|error| {
                    format!("Could not upload {} to ComfyUI: {error}", path.display())
                })?;
        let injected = omera_comfy::input::inject(
            &graph,
            &node_id,
            &omera_comfy::input::widget_value(&uploaded),
        )
        .map_err(|error| error.message())?;
        let payload = prepare_comfyui_prompt_payload(&injected, client_id.as_deref());
        let mut answer = omera_comfy::upload::submit(&target, &payload).map_err(|error| {
            format!("The image was uploaded but ComfyUI rejected the workflow: {error}")
        })?;
        // Report what the workflow now refers to, so the UI can say it.
        if let Some(object) = answer.as_object_mut() {
            object.insert("omera_input".into(), serde_json::json!(uploaded.name));
            object.insert("omera_node".into(), serde_json::json!(node_id));
        }
        Ok(answer)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn send_to_webui(
    endpoint: String,
    payload: serde_json::Value,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let base = endpoint.trim_end_matches('/');
        let target_url = format!("{base}/sdapi/v1/txt2img");

        let body = serde_json::to_string(&payload)
            .map_err(|e| format!("Failed to serialize WebUI payload: {e}"))?;

        let agent = ureq::AgentBuilder::new()
            .timeout_connect(std::time::Duration::from_secs(5))
            .timeout_read(std::time::Duration::from_secs(30))
            .build();

        let res = agent
            .post(&target_url)
            .set("Content-Type", "application/json")
            .send_string(&body)
            .map_err(|e| format!("Failed to send to SD WebUI ({target_url}): {e}"))?;

        let json: serde_json::Value = serde_json::from_reader(res.into_reader())
            .map_err(|e| format!("Failed to parse SD WebUI response: {e}"))?;

        Ok(json)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Read the automatic worker's in-memory status without waiting for provider I/O.
#[tauri::command]
pub fn cloud_backup_get_schedule_status(
    state: State<'_, AppState>,
) -> Result<omera_domain::AutomaticBackupStatus, String> {
    state.backup_worker.status()
}

/// Test connectivity and latency to the configured cloud backup provider.
#[tauri::command]
pub async fn cloud_backup_test_connection(
    config: omera_domain::CloudBackupConfig,
) -> Result<omera_domain::CloudPingResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Ok(crate::cloud_backup::test_cloud_connection(&config))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Create a full point-in-time library snapshot archive and upload to cloud storage.
#[tauri::command]
pub async fn cloud_backup_create_snapshot(
    config: omera_domain::CloudBackupConfig,
    description: Option<String>,
    app_handle: AppHandle,
    state: State<'_, AppState>,
) -> Result<omera_domain::CloudBackupResult, String> {
    let data_dir = app_handle
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to get app data dir: {e}"))?;
    let database_path = db(&state)?
        .path()
        .ok_or("Database has no path")?
        .to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let database = Database::connect(&database_path).map_err(|e| e.to_string())?;
        let _mutation_lock =
            omera_storage::mutation::begin_file_mutation(&database, "cloud-backup-snapshot")
                .map_err(|e| e.to_string())?;
        crate::cloud_backup::create_cloud_snapshot(&database, &config, &data_dir, description)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// List all available snapshot archives from the cloud storage backend.
#[tauri::command]
pub async fn cloud_backup_list_snapshots(
    config: omera_domain::CloudBackupConfig,
) -> Result<Vec<omera_domain::CloudSnapshotMeta>, String> {
    tauri::async_runtime::spawn_blocking(move || crate::cloud_backup::list_cloud_snapshots(&config))
        .await
        .map_err(|e| e.to_string())?
}

/// Restore a cloud snapshot into the active SQLite database.
#[tauri::command]
pub async fn cloud_backup_restore_snapshot(
    config: omera_domain::CloudBackupConfig,
    snapshot_filename: String,
    app_handle: AppHandle,
) -> Result<omera_domain::CloudRestoreResult, String> {
    let data_dir = app_handle
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?;
    let active = active_database_path(&data_dir)?;
    tauri::async_runtime::spawn_blocking(move || {
        let library =
            omera_storage::locks::library_identity_hash(&active).map_err(|e| e.to_string())?;
        let _lock = omera_storage::locks::try_acquire(
            &active,
            omera_storage::locks::LockClass::SchemaRecovery,
            "cloud-restore",
            &library,
        )
        .map_err(|e| e.to_string())?;
        crate::cloud_backup::restore_cloud_snapshot(&active, &config, &snapshot_filename)
    })
    .await
    .map_err(|e| e.to_string())??;
    app_handle.restart();
}

/// Save the source-preserving legacy/new layout mapping before user confirmation.
#[tauri::command]
pub async fn cloud_sync_preview_namespace(
    app_handle: AppHandle,
    options: omera_domain::CloudSyncOptions,
) -> Result<omera_domain::CloudSyncNamespacePreview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let data_dir = app_handle
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?;
        let manifest = {
            let state = app_handle.state::<AppState>();
            let guard = db(&state)?;
            omera_scan::cloud_sync::build_namespace_manifest(&guard, &options)?
        };
        omera_scan::cloud_sync::save_namespace_manifest(&data_dir, manifest)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cloud_sync_start(
    app_handle: AppHandle,
    config: omera_domain::CloudBackupConfig,
    options: omera_domain::CloudSyncOptions,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_handle.state::<AppState>();
        let sync_state = Arc::clone(&state.cloud_sync);
        let plan = {
            let guard = db(&state)?;
            omera_scan::cloud_sync::collect_sync_plan(&guard, &options)?
        };
        let data_dir = app_handle
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?;
        omera_scan::cloud_sync::save_namespace_manifest(&data_dir, plan.manifest)?;
        // The runner checks/sets busy atomically after preflight, before transfer.
        crate::cloud_sync::start_cloud_sync(
            app_handle,
            config,
            options,
            sync_state,
            plan.items,
            plan.total_bytes,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn cloud_sync_cancel(state: State<'_, AppState>) -> Result<(), String> {
    crate::cloud_sync::cancel_cloud_sync(&state.cloud_sync);
    Ok(())
}

#[tauri::command]
pub fn cloud_sync_get_progress(
    state: State<'_, AppState>,
) -> Result<omera_domain::CloudSyncProgress, String> {
    let st = state
        .cloud_sync
        .lock()
        .map_err(|e| format!("Lock error: {e}"))?;
    Ok(st.progress.clone())
}

#[tauri::command]
pub fn cloud_sync_get_summary(
    state: State<'_, AppState>,
) -> Result<Option<omera_domain::CloudSyncResult>, String> {
    let st = state
        .cloud_sync
        .lock()
        .map_err(|e| format!("Lock error: {e}"))?;
    Ok(st.summary.clone())
}

#[tauri::command]
pub async fn get_legacy_migration_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<omera_domain::LegacyMigrationStatus, String> {
    let coordinator = state.migration_coordinator.clone();
    tauri::async_runtime::spawn_blocking(move || {
        coordinator
            .lock()
            .map_err(|e| e.to_string())?
            .get_status(&app)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn preview_legacy_migration(
    app: AppHandle,
    state: State<'_, AppState>,
    source_id: String,
    destination_directory: Option<String>,
) -> Result<omera_domain::LegacyMigrationPreview, String> {
    let coordinator = state.migration_coordinator.clone();
    tauri::async_runtime::spawn_blocking(move || {
        coordinator
            .lock()
            .map_err(|e| e.to_string())?
            .preview_migration(
                &app,
                &source_id,
                destination_directory.as_deref().map(Path::new),
            )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn start_legacy_migration(
    app: AppHandle,
    state: State<'_, AppState>,
    plan_id: String,
) -> Result<omera_domain::LegacyMigrationJob, String> {
    let coordinator = state.migration_coordinator.clone();
    let worker_app = app.clone();
    let job = tauri::async_runtime::spawn_blocking(move || {
        coordinator
            .lock()
            .map_err(|e| e.to_string())?
            .start_migration(&worker_app, &plan_id)
    })
    .await
    .map_err(|e| e.to_string())??;
    if job.status == "awaiting_restart" {
        app.restart();
    }
    Ok(job)
}

#[tauri::command]
pub async fn get_legacy_migration_job(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<omera_domain::LegacyMigrationJob, String> {
    let coordinator = state.migration_coordinator.clone();
    tauri::async_runtime::spawn_blocking(move || {
        coordinator
            .lock()
            .map_err(|e| e.to_string())?
            .get_job(&job_id)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn preview_legacy_cleanup(
    app: AppHandle,
    state: State<'_, AppState>,
    receipt_id: String,
) -> Result<omera_domain::LegacyCleanupPreview, String> {
    let coordinator = state.migration_coordinator.clone();
    tauri::async_runtime::spawn_blocking(move || {
        coordinator
            .lock()
            .map_err(|e| e.to_string())?
            .preview_cleanup(&app, &receipt_id)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn confirm_legacy_cleanup(
    app: AppHandle,
    state: State<'_, AppState>,
    preview_id: String,
    confirmed: bool,
) -> Result<omera_domain::LegacyCleanupResult, String> {
    let coordinator = state.migration_coordinator.clone();
    tauri::async_runtime::spawn_blocking(move || {
        coordinator
            .lock()
            .map_err(|e| e.to_string())?
            .confirm_cleanup(&app, &preview_id, confirmed)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn defer_legacy_cleanup(
    app: AppHandle,
    state: State<'_, AppState>,
    receipt_id: String,
) -> Result<(), String> {
    let coordinator = state.migration_coordinator.clone();
    tauri::async_runtime::spawn_blocking(move || {
        coordinator
            .lock()
            .map_err(|e| e.to_string())?
            .defer_cleanup(&app, &receipt_id)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use omera_scan::execute_library_batch_transform;

    #[test]
    fn export_estimate_snapshot_releases_shared_lock_during_processing() {
        let database = Database::connect_in_memory().unwrap();
        let folder = database.add_folder("/synthetic").unwrap();
        let file = ImageFile {
            id: None,
            folder_id: Some(folder.id),
            path: "/synthetic/image.png".into(),
            size_bytes: 10,
            modified_at: 100,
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
        database.upsert_file(&file).unwrap();
        let id = database.list_files(folder.id).unwrap()[0].id.unwrap();
        let shared = Arc::new(Mutex::new(database));
        let worker_db = shared.clone();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            with_export_file_snapshot(&worker_db, id, |snapshot| {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                assert_eq!(snapshot.path, "/synthetic/image.png");
                Err::<(), _>("synthetic codec failure".into())
            })
        });
        started_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        let start = std::time::Instant::now();
        let query = shared.try_lock().map(|db| db.get_file_by_id(id).unwrap());
        eprintln!("Concurrent estimate snapshot query: {:?}", start.elapsed());
        release_tx.send(()).unwrap();
        assert_eq!(
            worker.join().unwrap().unwrap_err(),
            "synthetic codec failure"
        );
        assert!(
            query.unwrap().is_some(),
            "processing must not retain the database mutex"
        );
        assert!(shared.try_lock().is_ok());
        assert!(with_export_file_snapshot::<()>(&shared, -1, |_| {
            panic!("missing records must reject before processing")
        })
        .is_err());
    }
    use omera_domain::TransformFormat;

    #[test]
    fn test_prepare_comfyui_prompt_payload() {
        let direct_nodes = serde_json::json!({
            "3": {
                "class_type": "KSampler",
                "inputs": { "seed": 12345 }
            }
        });
        let payload = prepare_comfyui_prompt_payload(&direct_nodes, None);
        assert!(payload.get("prompt").is_some());
        assert_eq!(payload["prompt"]["3"]["class_type"], "KSampler");

        let wrapped = serde_json::json!({
            "prompt": {
                "4": { "class_type": "VAEDecode" }
            }
        });
        let payload2 = prepare_comfyui_prompt_payload(&wrapped, None);
        assert_eq!(payload2["prompt"]["4"]["class_type"], "VAEDecode");
    }

    #[test]
    fn test_clip_batch_index_result_serde_and_default() {
        let json_without_failed = r#"{"indexed_count":5,"remaining_count":10,"total_count":15}"#;
        let res: ClipBatchIndexResult = serde_json::from_str(json_without_failed).unwrap();
        assert_eq!(res.indexed_count, 5);
        assert_eq!(res.remaining_count, 10);
        assert_eq!(res.total_count, 15);
        assert_eq!(res.failed_count, 0);

        let json_with_failed =
            r#"{"indexed_count":3,"remaining_count":7,"total_count":15,"failed_count":5}"#;
        let res2: ClipBatchIndexResult = serde_json::from_str(json_with_failed).unwrap();
        assert_eq!(res2.indexed_count, 3);
        assert_eq!(res2.remaining_count, 7);
        assert_eq!(res2.total_count, 15);
        assert_eq!(res2.failed_count, 5);
    }

    #[test]
    fn test_clip_remaining_count_arithmetic() {
        let total_images = 100usize;
        let indexed_total = 80usize;
        let failed_count = 20usize;
        let remaining = total_images
            .saturating_sub(indexed_total)
            .saturating_sub(failed_count);
        assert_eq!(
            remaining, 0,
            "No remaining images when all are accounted for"
        );

        let total_images = 10usize;
        let indexed_total = 3usize;
        let failed_count = 2usize;
        let remaining = total_images
            .saturating_sub(indexed_total)
            .saturating_sub(failed_count);
        assert_eq!(remaining, 5);
    }

    #[test]
    fn test_import_files_to_managed_vault() {
        let temp_dir =
            std::env::temp_dir().join(format!("omera_test_managed_{}", std::process::id()));
        let vault_dir = temp_dir.join("vault");
        let external_dir = temp_dir.join("external");
        std::fs::create_dir_all(&vault_dir).unwrap();
        std::fs::create_dir_all(&external_dir).unwrap();

        let db = Database::connect_in_memory().unwrap();
        let folder = db
            .add_folder_with_mode(
                &vault_dir.to_string_lossy(),
                "managed",
                None,
                None,
                None,
                true,
            )
            .unwrap();

        let album = db.create_album("My Managed Album", None).unwrap();

        let ext_img = external_dir.join("sample.png");
        let png_bytes = [
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        std::fs::write(&ext_img, png_bytes).unwrap();
        let ext_sidecar = external_dir.join("sample.txt");
        std::fs::write(&ext_sidecar, "masterpiece, best quality, 1girl").unwrap();

        let paths = vec![ext_img.to_string_lossy().to_string()];
        let imported =
            import_files_to_managed_vault_inner(&db, &paths, Some(folder.id), Some(album.id), None)
                .unwrap();

        assert_eq!(imported.len(), 1);
        let file_id = imported[0];
        let file = db
            .get_file_by_id(file_id)
            .unwrap()
            .expect("file exists in db");
        assert_eq!(file.folder_id, Some(folder.id));

        let dest_img = std::path::Path::new(&file.path);
        assert!(dest_img.exists());
        let dest_sidecar = dest_img.with_extension("txt");
        assert!(dest_sidecar.exists());
        let sidecar_content = std::fs::read_to_string(dest_sidecar).unwrap();
        assert_eq!(sidecar_content, "masterpiece, best quality, 1girl");

        let album_files = db.list_album_files(album.id).unwrap();
        assert_eq!(album_files.len(), 1);
        assert_eq!(album_files[0].id, Some(file_id));

        let _ = std::fs::remove_dir_all(temp_dir);
    }

    #[test]
    fn test_import_files_to_managed_vault_with_transform() {
        let temp_dir =
            std::env::temp_dir().join(format!("omera_test_managed_tx_{}", std::process::id()));
        let vault_dir = temp_dir.join("vault");
        let external_dir = temp_dir.join("external");
        std::fs::create_dir_all(&vault_dir).unwrap();
        std::fs::create_dir_all(&external_dir).unwrap();

        let db = Database::connect_in_memory().unwrap();
        let folder = db
            .add_folder_with_mode(
                &vault_dir.to_string_lossy(),
                "managed",
                None,
                None,
                None,
                true,
            )
            .unwrap();

        let ext_img = external_dir.join("photo.png");
        let mut img = image::RgbImage::new(100, 100);
        for pixel in img.pixels_mut() {
            *pixel = image::Rgb([10, 20, 30]);
        }
        img.save(&ext_img).unwrap();

        let spec = TransformSpec {
            format: TransformFormat::Webp,
            max_edge: Some(50),
            ..Default::default()
        };

        let paths = vec![ext_img.to_string_lossy().to_string()];
        let imported =
            import_files_to_managed_vault_inner(&db, &paths, Some(folder.id), None, Some(&spec))
                .unwrap();

        assert_eq!(imported.len(), 1);
        let file_id = imported[0];
        let file = db.get_file_by_id(file_id).unwrap().unwrap();
        assert_eq!(file.container, omera_domain::Container::WebP);
        assert!(file.path.ends_with(".webp"));
        let dest_img = std::path::Path::new(&file.path);
        assert!(dest_img.exists());
        // Verify source file still exists intact
        assert!(ext_img.exists());

        let _ = std::fs::remove_dir_all(temp_dir);
    }

    #[test]
    fn test_list_subdirectories() {
        let temp_dir =
            std::env::temp_dir().join(format!("omera_test_subdirs_{}", std::process::id()));
        let root_dir = temp_dir.join("root");
        let sub1 = root_dir.join("sub1");
        let sub2 = root_dir.join("sub2");
        let subsub = sub1.join("nested");
        std::fs::create_dir_all(&subsub).unwrap();
        std::fs::create_dir_all(&sub2).unwrap();

        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder(&root_dir.to_string_lossy()).unwrap();

        let dummy = ImageFile {
            id: None,
            folder_id: Some(folder.id),
            path: subsub.join("img.png").to_string_lossy().to_string(),
            size_bytes: 10,
            modified_at: 100,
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
        db.upsert_file(&dummy).unwrap();

        let entries = list_subdirectories_from_db(Some(&db), folder.id, &root_dir).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "sub1");
        assert!(entries[0].has_children);
        assert_eq!(entries[0].file_count, 1);

        assert_eq!(entries[1].name, "sub2");
        assert!(!entries[1].has_children);
        assert_eq!(entries[1].file_count, 0);

        let nested_entries = list_subdirectories_from_db(Some(&db), folder.id, &sub1).unwrap();
        assert_eq!(nested_entries.len(), 1);
        assert_eq!(nested_entries[0].name, "nested");
        assert_eq!(nested_entries[0].file_count, 1);

        let _ = std::fs::remove_dir_all(temp_dir);
    }

    #[test]
    fn test_library_batch_transform_in_managed_vault() {
        let temp_dir =
            std::env::temp_dir().join(format!("omera_test_lib_batch_tx_{}", std::process::id()));
        let vault_dir = temp_dir.join("vault");
        std::fs::create_dir_all(&vault_dir).unwrap();

        let db = Database::connect_in_memory().unwrap();
        let folder = db
            .add_folder_with_mode(
                &vault_dir.to_string_lossy(),
                "managed",
                None,
                None,
                None,
                true,
            )
            .unwrap();

        let img_path = vault_dir.join("photo.png");
        let mut img = image::RgbImage::new(80, 80);
        for pixel in img.pixels_mut() {
            *pixel = image::Rgb([40, 50, 60]);
        }
        img.save(&img_path).unwrap();

        let file = ImageFile {
            id: None,
            folder_id: Some(folder.id),
            path: img_path.to_string_lossy().to_string(),
            size_bytes: 400,
            modified_at: 1000,
            container: omera_domain::Container::Png,
            metadata: None,
            rating: Some(5),
            aesthetic_score: None,
            motion_score: None,
            is_favorite: true,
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
        let file_id = db.upsert_file(&file).unwrap();

        let req = LibraryTransformRequest {
            file_ids: vec![file_id],
            spec: TransformSpec {
                format: TransformFormat::Webp,
                max_edge: Some(40),
                ..Default::default()
            },
            original_disposition: omera_domain::OriginalDisposition::Keep,
        };

        let receipt =
            execute_library_batch_transform(&db, &req, None::<fn(usize, usize, &str)>).unwrap();
        assert_eq!(receipt.total, 1);
        assert_eq!(receipt.succeeded, 1);

        let updated = db.get_file_by_id(file_id).unwrap().unwrap();
        assert_eq!(updated.container, omera_domain::Container::WebP);
        assert_eq!(updated.rating, Some(5));
        assert!(updated.is_favorite);
        assert!(std::path::Path::new(&updated.path).exists());

        let _ = std::fs::remove_dir_all(temp_dir);
    }

    #[test]
    fn test_cull_stack_drafts_core_preserves_on_db_delete_failure() {
        let temp_dir =
            std::env::temp_dir().join(format!("omera_test_cull_db_fail_{}", std::process::id()));
        std::fs::create_dir_all(&temp_dir).unwrap();

        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder(&temp_dir.to_string_lossy()).unwrap();

        let stack_id = "test_stack_cull_1";

        // Hero file (stack_order 0, rating 5)
        let hero_path = temp_dir.join("hero.png");
        std::fs::write(&hero_path, b"hero").unwrap();
        let hero = ImageFile {
            id: None,
            folder_id: Some(folder.id),
            path: hero_path.to_string_lossy().to_string(),
            size_bytes: 4,
            modified_at: 100,
            container: omera_domain::Container::Png,
            metadata: None,
            rating: Some(5),
            aesthetic_score: None,
            motion_score: None,
            is_favorite: true,
            is_nsfw: false,
            stack_id: Some(stack_id.to_string()),
            stack_order: 0,
            notes: None,
            source_url: None,
            content_hash: None,
            source_title: None,
            captured_at: None,
            capture_channel: None,
            missing_at: None,
        };
        db.upsert_file(&hero).unwrap();

        // Draft file (stack_order 1, rating 1 -> lower than min_rating 3)
        let draft_path = temp_dir.join("draft.png");
        std::fs::write(&draft_path, b"draft").unwrap();
        let draft = ImageFile {
            id: None,
            folder_id: Some(folder.id),
            path: draft_path.to_string_lossy().to_string(),
            size_bytes: 5,
            modified_at: 101,
            container: omera_domain::Container::Png,
            metadata: None,
            rating: Some(1),
            aesthetic_score: None,
            motion_score: None,
            is_favorite: false,
            is_nsfw: false,
            stack_id: Some(stack_id.to_string()),
            stack_order: 1,
            notes: None,
            source_url: None,
            content_hash: None,
            source_title: None,
            captured_at: None,
            capture_channel: None,
            missing_at: None,
        };
        let draft_id = db.upsert_file(&draft).unwrap();

        // High-rated member (stack_order 2, rating 4 -> not culled)
        let keeper_path = temp_dir.join("keeper.png");
        std::fs::write(&keeper_path, b"keeper").unwrap();
        let keeper = ImageFile {
            id: None,
            folder_id: Some(folder.id),
            path: keeper_path.to_string_lossy().to_string(),
            size_bytes: 6,
            modified_at: 102,
            container: omera_domain::Container::Png,
            metadata: None,
            rating: Some(4),
            aesthetic_score: None,
            motion_score: None,
            is_favorite: false,
            is_nsfw: false,
            stack_id: Some(stack_id.to_string()),
            stack_order: 2,
            notes: None,
            source_url: None,
            content_hash: None,
            source_title: None,
            captured_at: None,
            capture_channel: None,
            missing_at: None,
        };
        let keeper_id = db.upsert_file(&keeper).unwrap();

        // Inject trigger rejecting DELETE on files table to verify DB failure is not counted as success
        db.connection()
            .execute_batch(
                "CREATE TRIGGER test_fail_delete BEFORE UPDATE ON files BEGIN SELECT RAISE(FAIL, 'simulated db delete failure'); END;",
            )
            .unwrap();

        let culled_count = cull_stack_drafts_core(&db, stack_id, 3).unwrap();
        assert_eq!(
            culled_count, 0,
            "Failed DB deletion must not increment trashed count"
        );

        // Files still exist in DB
        assert!(db.get_file_by_id(draft_id).unwrap().is_some());
        assert!(db.get_file_by_id(keeper_id).unwrap().is_some());

        let _ = std::fs::remove_dir_all(temp_dir);
    }

    #[test]
    fn cull_stack_drafts_skips_linked_drafts_and_shared_sidecars() {
        let temp_dir =
            std::env::temp_dir().join(format!("omera_test_cull_linked_{}", std::process::id()));
        let linked_dir = temp_dir.join("linked");
        let managed_dir = temp_dir.join("managed");
        std::fs::create_dir_all(&linked_dir).unwrap();
        std::fs::create_dir_all(&managed_dir).unwrap();

        let db = Database::connect_in_memory().unwrap();
        let linked_folder = db.add_folder(&linked_dir.to_string_lossy()).unwrap();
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
        let stack_id = "test_stack_cull_sidecars";

        let make = |folder_id: i64, path: &std::path::Path, order: i32, rating: u8| ImageFile {
            id: None,
            folder_id: Some(folder_id),
            path: path.to_string_lossy().to_string(),
            size_bytes: 4,
            modified_at: 100,
            container: omera_domain::Container::Png,
            metadata: None,
            rating: Some(rating),
            aesthetic_score: None,
            motion_score: None,
            is_favorite: false,
            is_nsfw: false,
            stack_id: Some(stack_id.to_string()),
            stack_order: order,
            notes: None,
            source_url: None,
            content_hash: None,
            source_title: None,
            captured_at: None,
            capture_channel: None,
            missing_at: None,
        };

        let hero_path = managed_dir.join("hero.png");
        std::fs::write(&hero_path, b"hero").unwrap();
        let hero_id = db
            .upsert_file(&make(managed_folder.id, &hero_path, 0, 5))
            .unwrap();

        let linked_draft_path = linked_dir.join("linked_draft.png");
        let linked_sidecar = linked_dir.join("linked_draft.txt");
        std::fs::write(&linked_draft_path, b"draft").unwrap();
        std::fs::write(&linked_sidecar, "prompt\nSteps: 20, Seed: 1").unwrap();
        let linked_draft_id = db
            .upsert_file(&make(linked_folder.id, &linked_draft_path, 1, 1))
            .unwrap();

        // Managed draft sharing `hero`'s stem: the sidecar stays with the hero.
        let shared_draft_path = managed_dir.join("hero.jpg");
        let shared_sidecar = managed_dir.join("hero.json");
        std::fs::write(&shared_draft_path, b"draft").unwrap();
        std::fs::write(&shared_sidecar, r#"{"prompt":"shared"}"#).unwrap();
        let _shared_draft_id = db
            .upsert_file(&make(managed_folder.id, &shared_draft_path, 2, 1))
            .unwrap();

        let culled = cull_stack_drafts_core(&db, stack_id, 3).unwrap();
        // The managed draft `hero.jpg` can still be trashed, but its shared
        // `hero.json` must stay with the still-present hero and the linked draft
        // must be skipped entirely.
        assert_eq!(culled, 1, "Only the managed draft can be culled");
        assert!(linked_draft_path.exists());
        assert!(linked_sidecar.exists());
        assert!(db.get_file_by_id(linked_draft_id).unwrap().is_some());
        assert!(db.get_file_by_id(hero_id).unwrap().is_some());
        assert!(!shared_draft_path.exists());
        assert!(db
            .get_file_by_path(&shared_draft_path.to_string_lossy())
            .unwrap()
            .is_none());
        assert!(shared_sidecar.exists());

        let _ = std::fs::remove_dir_all(temp_dir);
    }

    #[test]
    fn cull_stack_drafts_trashes_managed_draft_with_owned_sidecar() {
        let temp_dir =
            std::env::temp_dir().join(format!("omera_test_cull_owned_{}", std::process::id()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let db = Database::connect_in_memory().unwrap();
        let folder = db
            .add_folder_with_mode(
                &temp_dir.to_string_lossy(),
                "managed",
                None,
                None,
                None,
                false,
            )
            .unwrap();
        let stack_id = "test_stack_cull_owned";
        let draft_path = temp_dir.join("draft.png");
        let draft_sidecar = temp_dir.join("draft.txt");
        std::fs::write(&draft_path, b"draft").unwrap();
        std::fs::write(&draft_sidecar, "prompt\nSteps: 20, Seed: 1").unwrap();
        let draft_id = db
            .upsert_file(&ImageFile {
                id: None,
                folder_id: Some(folder.id),
                path: draft_path.to_string_lossy().to_string(),
                size_bytes: 4,
                modified_at: 100,
                container: omera_domain::Container::Png,
                metadata: None,
                rating: Some(1),
                aesthetic_score: None,
                motion_score: None,
                is_favorite: false,
                is_nsfw: false,
                stack_id: Some(stack_id.to_string()),
                stack_order: 1,
                notes: None,
                source_url: None,
                content_hash: None,
                source_title: None,
                captured_at: None,
                capture_channel: None,
                missing_at: None,
            })
            .unwrap();

        let culled = cull_stack_drafts_core(&db, stack_id, 3).unwrap();
        assert_eq!(culled, 1);
        assert!(!draft_path.exists());
        assert!(!draft_sidecar.exists());
        assert!(db.get_file_by_id(draft_id).unwrap().is_some());
        assert!(db
            .get_file_by_path(&draft_path.to_string_lossy())
            .unwrap()
            .is_none());

        let _ = std::fs::remove_dir_all(temp_dir);
    }
}
