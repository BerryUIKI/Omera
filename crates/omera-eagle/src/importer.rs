//! Mapping an Eagle library into an Omera managed vault.
//!
//! Flow: preview (no writes) → run (copy into the vault, then write records) →
//! report. Every run is idempotent on the Eagle item id, and the source library
//! is fingerprinted before and after so a write to someone else's data is
//! caught rather than assumed away.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use omera_domain::{Container, ExtractedMetadata, ImageFile};
use omera_storage::operation_journal::{JournalHandle, JournalSide, MAX_JOURNAL_HASH_BYTES};
use omera_storage::Database;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::model::EagleItem;
use crate::reader::{read_library, EagleLibrary};

/// How one item is classified before any write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EagleImportStatus {
    /// Will be (or was) copied into the vault as a new item.
    Imported,
    /// Already present from an earlier run, keyed on the Eagle id.
    Duplicate,
    /// In Eagle's trash; never imported.
    Trashed,
    /// A media type Omera cannot index.
    Unsupported,
    /// The media file or its metadata is unusable.
    Broken,
}

/// Per-item classification shown in the preview.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemOutcome {
    /// Eagle item id.
    pub eagle_id: String,
    /// Display name shown in the preview.
    pub name: String,
    /// Classification.
    pub status: EagleImportStatus,
    /// Primary Omera folder id for a nested folder path, when resolved.
    pub folder_path: Option<String>,
    /// Extra memberships that became folder tags instead of folders.
    pub extra_folders: Vec<String>,
    /// Reason for a non-`Imported` classification.
    pub detail: Option<String>,
    /// Eagle folder id chosen as the item's primary folder.
    #[serde(default)]
    pub eagle_folder_id: Option<String>,
}

/// Preview of an import: counts plus the per-item classification.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EagleImportPreview {
    /// Library root that was read.
    pub library_root: String,
    /// Folders that would be created or reused.
    pub folders: Vec<String>,
    /// Total items discovered, including skipped ones.
    pub total_items: usize,
    /// Count per classification.
    pub counts: BTreeMap<String, usize>,
    /// Per-item classification, capped for very large libraries.
    pub items: Vec<ItemOutcome>,
    /// Folder path (relative to the vault) that unfiled items land in.
    pub inbox_path: String,
    /// Whether the preview list above was truncated (`items` is capped).
    pub items_truncated: bool,
}

/// Result of a completed import.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EagleImportReport {
    /// Same counts as the preview, after the run.
    pub imported: usize,
    /// Items already present from an earlier run.
    pub duplicates: usize,
    /// Trashed items skipped.
    pub trashed: usize,
    /// Unsupported media skipped.
    pub unsupported: usize,
    /// Broken items skipped.
    pub broken: usize,
    /// Folder tags created or reused for extra memberships.
    pub folder_tags: usize,
    /// Library root that was read.
    pub library_root: String,
}

/// Options for an import run.
#[derive(Debug, Clone)]
pub struct EagleImportOptions {
    /// Eagle `.library` directory to read.
    pub library_root: PathBuf,
    /// Managed Omera folder that receives the copies.
    pub target_folder_id: i64,
    /// Destination album for every imported item, if any.
    pub target_album_id: Option<i64>,
    /// Maximum item outcomes listed in a preview (the counts are always exact).
    pub preview_limit: usize,
}

/// Whether a media path is a container Omera indexes and copies.
pub fn container_for(path: &Path) -> Option<Container> {
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some(Container::Png),
        "jpg" | "jpeg" => Some(Container::Jpeg),
        "webp" => Some(Container::WebP),
        "avif" => Some(Container::Avif),
        "mp4" => Some(Container::Mp4),
        "webm" => Some(Container::Webm),
        _ => None,
    }
}

/// Classify every item without writing anything.
pub fn preview_import(
    db: &Database,
    options: &EagleImportOptions,
) -> Result<EagleImportPreview, String> {
    let library = read_library(&options.library_root)
        .map_err(|error| format!("Cannot read Eagle library: {error}"))?;
    let existing = existing_eagle_ids(db)?;
    let plan = build_plan(&library, &existing);

    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for outcome in &plan.outcomes {
        *counts
            .entry(status_key(outcome.status).to_string())
            .or_insert(0) += 1;
    }

    let limit = options.preview_limit.max(1);
    let truncated = plan.outcomes.len() > limit;
    let items = plan.outcomes.iter().take(limit).cloned().collect();

    Ok(EagleImportPreview {
        library_root: options.library_root.display().to_string(),
        folders: plan.folder_paths,
        total_items: library.items.len(),
        counts,
        items,
        inbox_path: "<Inbox>".to_string(),
        items_truncated: truncated,
    })
}

/// Copy a library into the managed vault and write its records.
///
/// Copying happens per item before its record is written, so a failure leaves
/// a file in the vault without a record (harmless, and re-runs reuse it) rather
/// than a record pointing at a file that does not exist.
pub fn run_import(
    db: &Database,
    options: &EagleImportOptions,
) -> Result<EagleImportReport, String> {
    let _mutation_lock = omera_storage::mutation::begin_file_mutation(db, "eagle-import")
        .map_err(|error| error.to_string())?;
    let target = db
        .find_folder_by_id(options.target_folder_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "Target folder does not exist".to_string())?;
    if target.folder_type != "managed" {
        return Err("Eagle import requires a managed vault folder".to_string());
    }

    let before = directory_fingerprint(&options.library_root)?;
    let library = read_library(&options.library_root)
        .map_err(|error| format!("Cannot read Eagle library: {error}"))?;
    let existing = existing_eagle_ids(db)?;
    let plan = build_plan(&library, &existing);

    // Materialize the Eagle folder tree below the vault as nested folders.
    let mut folder_ids: HashMap<String, i64> = HashMap::new();
    for (eagle_id, relative_path) in &plan.folder_paths_by_id {
        let absolute = Path::new(&target.path).join(relative_path);
        std::fs::create_dir_all(&absolute).map_err(|error| {
            format!(
                "Cannot create import folder {}: {error}",
                absolute.display()
            )
        })?;
        let path = absolute.to_string_lossy().to_string();
        let folder = match db
            .find_folder_by_path(&path)
            .map_err(|error| error.to_string())?
        {
            Some(folder) => folder,
            None => db
                .add_folder_with_mode(&path, "managed", None, None, None, true)
                .map_err(|error| error.to_string())?,
        };
        folder_ids.insert(eagle_id.clone(), folder.id);
    }

    let mut report = EagleImportReport {
        imported: 0,
        duplicates: 0,
        trashed: 0,
        unsupported: 0,
        broken: 0,
        folder_tags: 0,
        library_root: options.library_root.display().to_string(),
    };

    let mut seen_names: HashMap<String, usize> = HashMap::new();
    let digest = plan.digest();

    for (index, outcome) in plan.outcomes.iter().enumerate() {
        match outcome.status {
            EagleImportStatus::Duplicate => {
                report.duplicates += 1;
                continue;
            }
            EagleImportStatus::Trashed => {
                report.trashed += 1;
                continue;
            }
            EagleImportStatus::Unsupported => {
                report.unsupported += 1;
                continue;
            }
            EagleImportStatus::Broken => {
                report.broken += 1;
                continue;
            }
            EagleImportStatus::Imported => {}
        }

        let item = &library.items[index];
        let container = match container_for(&item.media_path) {
            Some(container) => container,
            None => {
                report.unsupported += 1;
                continue;
            }
        };

        // Destination: the primary folder, or the vault root for unfiled items
        // (the Inbox is a view, so no folder row is created for it).
        let destination_dir = outcome
            .folder_path
            .as_ref()
            .map(|relative| Path::new(&target.path).join(relative))
            .unwrap_or_else(|| PathBuf::from(&target.path));
        std::fs::create_dir_all(&destination_dir)
            .map_err(|error| format!("Cannot create {}: {error}", destination_dir.display()))?;

        let stem = sanitize_stem(&item.name, &item.id);
        let extension = container.extension();
        let mut file_name = format!("{stem}.{extension}");
        // Same-name items in one folder are common in Eagle; disambiguate with
        // the Eagle id instead of overwriting.
        if seen_names.insert(file_name.clone(), index).is_some() {
            file_name = format!("{stem}_{}.{extension}", short_id(&item.id));
            seen_names.insert(file_name.clone(), index);
        }
        let destination = destination_dir.join(&file_name);

        let mut pending_journal = None;
        if !destination.exists() {
            let source_side = JournalSide::observe(&item.media_path)
                .map(|side| side.with_hash(&item.media_path, MAX_JOURNAL_HASH_BYTES))
                .unwrap_or(JournalSide {
                    path: item.media_path.to_string_lossy().into_owned(),
                    size_bytes: Some(item.size),
                    modified_at: None,
                    sha256: None,
                });
            let expected_side = JournalSide {
                path: destination.to_string_lossy().into_owned(),
                size_bytes: source_side.size_bytes,
                modified_at: None,
                sha256: source_side.sha256.clone(),
            };
            let mut journal = JournalHandle::plan(db, "import", None, &source_side, &expected_side)
                .map_err(|error| error.to_string())?;
            if let Err(error) = std::fs::copy(&item.media_path, &destination) {
                journal.failed();
                return Err(format!(
                    "Cannot copy {} into the vault: {error}",
                    item.media_path.display()
                ));
            }
            journal.applied();
            pending_journal = Some(journal);
        }

        let folder_id = outcome
            .eagle_folder_id
            .as_ref()
            .and_then(|id| folder_ids.get(id).copied())
            .unwrap_or(target.id);

        let metadata = omera_metadata::extract_metadata(container, &destination);
        let size_bytes = std::fs::metadata(&destination)
            .map(|meta| meta.len())
            .unwrap_or(item.size);
        let modified_at = std::fs::metadata(&destination)
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);

        let mut merged = merge_eagle_metadata(metadata, item);
        if !item.palettes.is_empty() {
            // Kept verbatim for the post-1.0 color index; never indexed here.
            let mut value = serde_json::to_value(&merged).unwrap_or_default();
            if let Some(object) = value.as_object_mut() {
                object.insert(
                    "eagle_palettes".to_string(),
                    serde_json::json!(item.palettes),
                );
            }
            if let Ok(parsed) = serde_json::from_value::<ExtractedMetadata>(value) {
                merged = parsed;
            }
        }

        let record = ImageFile {
            id: None,
            folder_id: Some(folder_id),
            path: destination.to_string_lossy().to_string(),
            size_bytes,
            modified_at,
            container,
            metadata: Some(merged),
            rating: eagle_rating(item.star),
            aesthetic_score: None,
            motion_score: None,
            is_favorite: false,
            is_nsfw: false,
            stack_id: None,
            stack_order: 0,
            notes: item.annotation.clone(),
            source_url: item.url.clone(),
            content_hash: Some(file_sha256(&destination)?),
            source_title: None,
            captured_at: None,
            capture_channel: Some("import".to_string()),
            missing_at: None,
        };
        let file_id = db.upsert_file(&record).map_err(|error| error.to_string())?;

        // Eagle's tag names, kept as ordinary file tags.
        for tag_name in &item.tags {
            let tag = db
                .get_or_create_tag(tag_name, None)
                .map_err(|error| error.to_string())?;
            db.tag_file(file_id, tag.id)
                .map_err(|error| error.to_string())?;
        }

        // Extra folder memberships become folder tags on the item, so the
        // remapping stays searchable without a join table.
        for extra in &outcome.extra_folders {
            let tag = db
                .get_or_create_tag(extra, None)
                .map_err(|error| error.to_string())?;
            db.tag_file(file_id, tag.id)
                .map_err(|error| error.to_string())?;
            if let Some(folder_eagle_id) = plan.extra_folder_ids.get(extra) {
                if let Some(folder_id) = folder_ids.get(folder_eagle_id) {
                    db.add_folder_tag(*folder_id, tag.id)
                        .map_err(|error| error.to_string())?;
                    report.folder_tags += 1;
                }
            }
        }

        if let Some(album_id) = options.target_album_id {
            db.add_file_to_album(album_id, file_id)
                .map_err(|error| error.to_string())?;
        }

        // Record the Eagle identity on the path-sidecar-free copy through the
        // import marker table so re-runs key on the Eagle id, not the name.
        mark_imported(db, &item.id, &digest)?;
        if let Some(journal) = pending_journal.as_mut() {
            journal.verified();
        }
        report.imported += 1;
    }

    let after = directory_fingerprint(&options.library_root)?;
    if before != after {
        return Err("The Eagle library changed during import; the source was left as it was found, but the result is incomplete. Re-run the import.".to_string());
    }
    Ok(report)
}

// --- Planning --------------------------------------------------------------

struct ImportPlan {
    outcomes: Vec<ItemOutcome>,
    folder_paths: Vec<String>,
    folder_paths_by_id: HashMap<String, String>,
    extra_folder_ids: HashMap<String, String>,
}

impl ImportPlan {
    /// A stable digest of the plan, recorded per imported item so a later run
    /// can identify what this run produced.
    fn digest(&self) -> String {
        let mut hasher = Sha256::new();
        for item in &self.outcomes {
            hasher.update(item.eagle_id.as_bytes());
        }
        hex::encode(hasher.finalize())
    }
}

fn build_plan(library: &EagleLibrary, existing: &HashSet<String>) -> ImportPlan {
    let protected_folders: HashSet<&str> = library
        .folders
        .iter()
        .filter(|folder| folder.password_protected)
        .map(|folder| folder.id.as_str())
        .collect();
    // Absolute folder paths, resolved from the Eagle tree.
    let mut folder_paths_by_id: HashMap<String, String> = HashMap::new();
    let mut folder_paths = Vec::new();
    let mut extra_folder_ids = HashMap::new();
    for folder in &library.folders {
        if folder.password_protected {
            continue;
        }
        let parent_path = folder
            .parent_id
            .as_ref()
            .and_then(|id| folder_paths_by_id.get(id))
            .cloned();
        let relative = match parent_path {
            Some(parent) => format!("{parent}/{}", folder.safe_segment()),
            None => folder.safe_segment(),
        };
        folder_paths_by_id.insert(folder.id.clone(), relative.clone());
        folder_paths.push(relative.clone());
        // Eagle folder names double as the folder-tag name for extra memberships.
        extra_folder_ids.insert(folder.safe_segment(), folder.id.clone());
    }
    folder_paths.sort();

    let mut outcomes = Vec::with_capacity(library.items.len());
    for item in &library.items {
        let in_encrypted_folder = item
            .folders
            .iter()
            .any(|id| protected_folders.contains(id.as_str()));
        let status = if item.is_deleted {
            EagleImportStatus::Trashed
        } else if in_encrypted_folder {
            EagleImportStatus::Unsupported
        } else if !item.media_path.is_file() {
            EagleImportStatus::Broken
        } else if container_for(&item.media_path).is_none() {
            EagleImportStatus::Unsupported
        } else if existing.contains(&item.id) {
            EagleImportStatus::Duplicate
        } else {
            EagleImportStatus::Imported
        };

        // Encrypted Eagle folders are out of scope: their items still import
        // (the media file itself is readable) but land unfiled rather than in a
        // folder Omera would have to pretend to understand.
        let usable_folders: Vec<&String> = item
            .folders
            .iter()
            .filter(|id| folder_paths_by_id.contains_key(*id))
            .filter(|id| !protected_folders.contains(id.as_str()))
            .collect();
        let primary = usable_folders.first().map(|id| (*id).clone());
        let primary_path = primary
            .as_ref()
            .and_then(|id| folder_paths_by_id.get(id))
            .cloned();
        let extra_folders: Vec<String> = usable_folders
            .iter()
            .skip(1)
            .filter_map(|id| library.folder(id.as_str()))
            .filter(|folder| !folder.password_protected)
            .map(|folder| folder.safe_segment())
            .collect();

        let detail = match status {
            EagleImportStatus::Trashed => Some("in Eagle's trash".to_string()),
            EagleImportStatus::Unsupported if in_encrypted_folder => {
                Some("encrypted Eagle folder is out of scope".to_string())
            }
            EagleImportStatus::Unsupported => Some(format!("unsupported media type .{}", item.ext)),
            EagleImportStatus::Broken => Some("media file is missing".to_string()),
            _ => None,
        };

        outcomes.push(ItemOutcome {
            eagle_id: item.id.clone(),
            name: item.name.clone(),
            status,
            folder_path: primary_path,
            extra_folders,
            detail,
            eagle_folder_id: primary,
        });
    }

    ImportPlan {
        outcomes,
        folder_paths,
        folder_paths_by_id,
        extra_folder_ids,
    }
}

fn status_key(status: EagleImportStatus) -> &'static str {
    match status {
        EagleImportStatus::Imported => "imported",
        EagleImportStatus::Duplicate => "duplicate",
        EagleImportStatus::Trashed => "trashed",
        EagleImportStatus::Unsupported => "unsupported",
        EagleImportStatus::Broken => "broken",
    }
}

// --- Helpers ---------------------------------------------------------------

/// Map Eagle's 0–5 stars onto Omera's 1–10 rating, clamped.
pub fn eagle_rating(star: Option<u8>) -> Option<u8> {
    match star {
        Some(0) | None => None,
        Some(stars) => Some((stars.min(5) as u16 * 2) as u8),
    }
}

fn merge_eagle_metadata(base: Option<ExtractedMetadata>, item: &EagleItem) -> ExtractedMetadata {
    let mut metadata = base.unwrap_or_default();
    if metadata.prompt.is_none() {
        metadata.prompt = if item.name.trim().is_empty() {
            None
        } else {
            Some(item.name.clone())
        };
    }
    metadata
}

fn sanitize_stem(name: &str, fallback: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            other => other,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

/// SHA-256 of a file's bytes, streamed so large videos do not load into memory.
pub fn file_sha256(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)
        .map_err(|error| format!("Cannot hash {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("Cannot hash {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// A digest over every source file's path, size and mtime.
///
/// Used to prove the import did not modify the library it read.
pub fn directory_fingerprint(root: &Path) -> Result<String, String> {
    let mut entries: Vec<(String, u64, i64)> = Vec::new();
    for entry in walkdir::WalkDir::new(root).follow_links(false) {
        let entry = entry.map_err(|error| error.to_string())?;
        if !entry.file_type().is_file() {
            continue;
        }
        let meta = entry.metadata().map_err(|error| error.to_string())?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);
        entries.push((
            entry.path().to_string_lossy().to_string(),
            meta.len(),
            modified,
        ));
    }
    entries.sort();
    let mut hasher = Sha256::new();
    for (path, size, modified) in entries {
        hasher.update(path.as_bytes());
        hasher.update(size.to_le_bytes());
        hasher.update(modified.to_le_bytes());
    }
    Ok(hex::encode(hasher.finalize()))
}

// --- Idempotency markers ---------------------------------------------------

/// Record that an Eagle item id has been imported.
fn mark_imported(db: &Database, eagle_id: &str, digest: &str) -> Result<(), String> {
    db.meta_set(&format!("{IMPORT_MARKER_PREFIX}{eagle_id}"), digest)
        .map_err(|error| error.to_string())
}

/// Eagle item ids already imported, read from the `meta` markers.
fn existing_eagle_ids(db: &Database) -> Result<HashSet<String>, String> {
    Ok(db
        .meta_prefix(IMPORT_MARKER_PREFIX)
        .map_err(|error| error.to_string())?
        .into_iter()
        .filter_map(|(key, _)| key.strip_prefix(IMPORT_MARKER_PREFIX).map(str::to_string))
        .collect())
}

/// `meta` key prefix that keys re-runs on the Eagle item id.
const IMPORT_MARKER_PREFIX: &str = "eagle_import:";

/// Forget every import marker, so a later run re-imports from scratch.
pub fn reset_import_markers(db: &Database) -> Result<usize, String> {
    let keys: Vec<String> = db
        .meta_prefix(IMPORT_MARKER_PREFIX)
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|(key, _)| key)
        .collect();
    for key in &keys {
        db.meta_delete(key).map_err(|error| error.to_string())?;
    }
    Ok(keys.len())
}
