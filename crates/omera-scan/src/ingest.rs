//! Clipboard, drag-and-drop and capture ingest.
//!
//! Every entry point funnels into one publication routine, so the safety
//! properties are identical everywhere:
//!
//! 1. the bytes are staged inside the vault,
//! 2. the staged file is moved into its final name without overwriting,
//! 3. the database record is written, and
//! 4. a failure of step 3 removes the file again.
//!
//! A cancellation is observed before step 2 and leaves neither a record nor a
//! file behind. An item with no destination is stored unfiled — it appears in
//! the Inbox — and its bytes live in the vault's hidden `Inbox` directory,
//! which the folder scanner prunes so a later scan cannot silently file it.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use omera_domain::{Container, ImageFile};
use omera_storage::operation_journal::{JournalHandle, JournalSide};
use omera_storage::Database;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Directory inside a managed vault that receives items with no destination.
///
/// Dot-prefixed on purpose: `omera_scan`'s walker prunes hidden directories, so
/// scanning the vault never re-files an Inbox item behind the user's back.
pub const INBOX_DIR: &str = ".omera_inbox";

/// Where an item came from, recorded on the row as `capture_channel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IngestChannel {
    /// Clipboard image bytes pasted into the gallery.
    Paste,
    /// OS file drop onto the gallery.
    Drop,
    /// Browser extension capture.
    Extension,
    /// URL fetched by the loopback capture endpoint.
    Url,
}

impl IngestChannel {
    /// The stored `capture_channel` value.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Paste => "paste",
            Self::Drop => "drop",
            Self::Extension => "extension",
            Self::Url => "url",
        }
    }

    /// Parse a stored `capture_channel` value.
    pub fn from_id(value: &str) -> Option<Self> {
        match value {
            "paste" => Some(Self::Paste),
            "drop" => Some(Self::Drop),
            "extension" => Some(Self::Extension),
            "url" => Some(Self::Url),
            _ => None,
        }
    }
}

/// What happened to one ingested item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IngestStatus {
    /// A new record and file were created.
    Stored,
    /// The bytes matched an item already in the library and were not copied.
    Duplicate,
    /// The caller's cancellation flag was set before publication.
    Canceled,
    /// The item could not be stored; `IngestOutcome::error` says why.
    Failed,
}

/// Outcome of one ingest, carrying enough detail for a per-file UI row.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestOutcome {
    /// Stored file row id, when one exists (new or existing duplicate).
    pub file_id: Option<i64>,
    /// Display name of the published file.
    pub name: String,
    /// What happened.
    pub status: IngestStatus,
    /// Stored SHA-256 of the bytes.
    pub content_hash: Option<String>,
    /// Destination folder id, or `None` for the Inbox.
    pub folder_id: Option<i64>,
    /// Absolute path of the stored (or reused) file, when it is known.
    pub path: Option<String>,
    /// Error text for a failed item.
    pub error: Option<String>,
}

impl IngestOutcome {
    fn failed(name: impl Into<String>, error: impl Into<String>) -> Self {
        Self {
            file_id: None,
            name: name.into(),
            status: IngestStatus::Failed,
            content_hash: None,
            folder_id: None,
            path: None,
            error: Some(error.into()),
        }
    }

    /// Whether the new file was written into the vault's Inbox directory.
    ///
    /// Items with a destination are written beside it; items without one wait
    /// in a hidden directory that the folder scanner prunes, so a scan cannot
    /// silently file them later.
    pub fn is_in_inbox(&self) -> bool {
        self.path
            .as_deref()
            .map(|path| {
                Path::new(path)
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name == INBOX_DIR)
            })
            .unwrap_or(false)
    }
}

/// What to do when the bytes already exist in the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DuplicatePolicy {
    /// Store the new file and keep both copies.
    KeepCopy,
    /// Add the existing item to the destination and store nothing new.
    ReuseExisting,
}

/// One file's bytes, already read from the clipboard or fetched from a URL.
pub struct IngestBytes<'a> {
    /// File name to use for the stored item, without a path.
    pub name: &'a str,
    /// The bytes themselves, in memory (clipboard images and capped captures).
    pub bytes: &'a [u8],
    /// The source page, if the bytes came from a browser capture.
    pub source_url: Option<&'a str>,
    /// The source page title, if known.
    pub source_title: Option<&'a str>,
}

/// Reduce a caller-supplied name to a single safe path component.
fn sanitize_name(name: &str, fallback: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            ch if ch.is_control() => '_',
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

/// SHA-256 of a byte slice, lowercase hex.
pub fn bytes_sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Stream a file into SHA-256 so large videos never load into memory.
pub fn hash_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path)
        .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// A managed vault, and the directory an unfiled capture is written into.
#[derive(Debug, Clone)]
pub struct CaptureVault {
    /// Registered folder id of the managed vault.
    pub folder_id: i64,
    /// Root of the managed vault on disk.
    pub root: PathBuf,
}

/// Resolve where an item should be written for a requested destination.
///
/// `Ok(None)` folder id means "no destination": the bytes go into the vault's
/// Inbox directory and the row is unfiled. A linked or pipeline folder is
/// always refused — capture must never write outside the managed vault.
pub fn resolve_destination(
    db: &Database,
    destination: Option<i64>,
) -> Result<(Option<PathBuf>, CaptureVault), String> {
    match destination {
        Some(folder_id) => {
            let folder = db
                .find_folder_by_id(folder_id)
                .map_err(|error| error.to_string())?
                .ok_or_else(|| format!("Destination folder {folder_id} was not found"))?;
            if folder.folder_type == "link" {
                return Err(
                    "Capture cannot write into a linked folder; choose a managed vault".to_string(),
                );
            }
            if folder.folder_type != "managed" {
                return Err("Capture destination must be a managed vault folder".to_string());
            }
            let root = PathBuf::from(&folder.path);
            Ok((Some(root.clone()), CaptureVault { folder_id, root }))
        }
        None => {
            let vault = default_vault(db)?;
            Ok((None, vault))
        }
    }
}

/// The managed vault used when no destination is chosen.
pub fn default_vault(db: &Database) -> Result<CaptureVault, String> {
    let folder = db
        .list_folders()
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|folder| folder.folder_type == "managed")
        .ok_or_else(|| {
            "No managed vault exists. Create one before capturing, pasting or dropping items."
                .to_string()
        })?;
    Ok(CaptureVault {
        folder_id: folder.id,
        root: PathBuf::from(folder.path),
    })
}

fn staging_dir(vault: &CaptureVault) -> PathBuf {
    vault.root.join(".omera_staging")
}

fn target_dir_for(vault: &CaptureVault, destination_dir: Option<&Path>) -> PathBuf {
    destination_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| vault.root.join(INBOX_DIR))
}

static STAGING_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn unique_staged_name(extension: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let sequence = STAGING_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("ingest-{nanos}-{sequence}.{extension}")
}

/// Everything a batch of captures shares.
///
/// Passed as one struct so [`ingest_bytes`] and [`ingest_paths`] stay readable
/// at their call sites and cannot drift apart.
#[derive(Clone, Copy)]
pub struct IngestRequest<'a> {
    /// Directory the bytes are written to; `None` means the vault's Inbox.
    pub destination_dir: Option<&'a Path>,
    /// The managed vault the item belongs to.
    pub vault: &'a CaptureVault,
    /// Folder id recorded on the row; `None` for the Inbox.
    pub folder_id: Option<i64>,
    /// Where the item came from.
    pub channel: IngestChannel,
    /// What to do when the bytes already exist.
    pub duplicate_policy: DuplicatePolicy,
    /// Cooperative cancellation, checked before publication.
    pub canceled: &'a dyn Fn() -> bool,
}

/// Publish one item into the vault from bytes already in memory.
///
/// Used for clipboard images and capture-endpoint bodies, which are bounded in
/// memory before they reach here. Drops use [`ingest_path`], which hashes and
/// copies from disk without loading the file.
pub fn ingest_bytes(
    db: &Database,
    request: &IngestRequest<'_>,
    item: &IngestBytes<'_>,
) -> Result<IngestOutcome, String> {
    let _mutation_lock = omera_storage::mutation::begin_file_mutation(db, "ingest")
        .map_err(|error| error.to_string())?;
    ingest_bytes_inner(db, request, item)
}

fn ingest_bytes_inner(
    db: &Database,
    request: &IngestRequest<'_>,
    item: &IngestBytes<'_>,
) -> Result<IngestOutcome, String> {
    let IngestRequest {
        vault,
        folder_id,
        canceled,
        ..
    } = *request;

    if let Some(pointer) = omera_metadata::parse_lfs_pointer(item.bytes) {
        return Err(lfs_pointer_message(&pointer));
    }
    let container = omera_metadata::detect_container(item.bytes).ok_or_else(|| {
        "The content is not an image or video container Omera can index".to_string()
    })?;
    if container == Container::Txt {
        return Err("The content is not an image or video container Omera can index".to_string());
    }

    let hash = bytes_sha256(item.bytes);

    if let Some(outcome) = reuse_existing(db, request, &hash)? {
        return Ok(outcome);
    }
    if canceled() {
        return Ok(IngestOutcome {
            file_id: None,
            name: item.name.to_string(),
            status: IngestStatus::Canceled,
            content_hash: Some(hash),
            folder_id,
            path: None,
            error: None,
        });
    }

    let extension = container.extension();
    let requested = sanitize_name(item.name, &format!("capture.{extension}"));
    let stem = Path::new(&requested)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "capture".to_string());

    let staging = staging_dir(vault);
    std::fs::create_dir_all(&staging)
        .map_err(|error| format!("Cannot create the staging directory: {error}"))?;
    let staged = staging.join(unique_staged_name(extension));

    let written = (|| -> std::io::Result<()> {
        let mut handle = std::fs::File::create(&staged)?;
        std::io::Write::write_all(&mut handle, item.bytes)?;
        handle.sync_all()
    })();
    if let Err(error) = written {
        let _ = std::fs::remove_file(&staged);
        return Ok(IngestOutcome::failed(
            requested,
            format!("Cannot write the staged copy: {error}"),
        ));
    }

    finish_staged(
        db,
        request,
        staged,
        &requested,
        &stem,
        container,
        &hash,
        item.source_url,
        item.source_title,
    )
}

/// Publish one file already on disk, streaming it instead of buffering it.
///
/// Used for OS drops so a 2 GiB render does not have to fit in memory. The
/// file is hashed while being copied into staging, and is never modified.
pub fn ingest_path(db: &Database, request: &IngestRequest<'_>, source: &Path) -> IngestOutcome {
    match omera_storage::mutation::begin_file_mutation(db, "ingest") {
        Ok(_guard) => ingest_path_inner(db, request, source),
        Err(error) => IngestOutcome::failed(
            source
                .file_name()
                .map(|value| value.to_string_lossy().to_string())
                .unwrap_or_else(|| source.to_string_lossy().to_string()),
            error.to_string(),
        ),
    }
}

fn ingest_path_inner(db: &Database, request: &IngestRequest<'_>, source: &Path) -> IngestOutcome {
    let IngestRequest {
        vault,
        folder_id,
        canceled,
        ..
    } = *request;
    let name = source
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| source.to_string_lossy().to_string());
    let canceled_outcome = || IngestOutcome {
        file_id: None,
        name: name.clone(),
        status: IngestStatus::Canceled,
        content_hash: None,
        folder_id,
        path: None,
        error: None,
    };

    if canceled() {
        return canceled_outcome();
    }

    let head = match read_head(source, omera_metadata::lfs::MAX_POINTER_BYTES + 1) {
        Ok(head) => head,
        Err(error) => return IngestOutcome::failed(name, error),
    };
    if let Some(pointer) = omera_metadata::parse_lfs_pointer(&head) {
        return IngestOutcome::failed(name, lfs_pointer_message(&pointer));
    }
    let Some(container) = omera_metadata::detect_container(&head) else {
        return IngestOutcome::failed(
            name,
            "The content is not an image or video container Omera can index",
        );
    };
    if container == Container::Txt {
        return IngestOutcome::failed(
            name,
            "The content is not an image or video container Omera can index",
        );
    }

    let extension = container.extension();
    let stem = source
        .file_stem()
        .map(|value| value.to_string_lossy().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "capture".to_string());
    let staging = staging_dir(vault);
    if let Err(error) = std::fs::create_dir_all(&staging) {
        return IngestOutcome::failed(
            name,
            format!("Cannot create the staging directory: {error}"),
        );
    }
    let staged = staging.join(unique_staged_name(extension));

    let hash = match copy_to_staging(source, &staged) {
        Ok(Some(hash)) => hash,
        Ok(None) => {
            let _ = std::fs::remove_file(&staged);
            return IngestOutcome::failed(name, "The source file is empty");
        }
        Err(error) => {
            let _ = std::fs::remove_file(&staged);
            return IngestOutcome::failed(name, error);
        }
    };

    match reuse_existing(db, request, &hash) {
        Ok(Some(outcome)) => {
            let _ = std::fs::remove_file(&staged);
            return outcome;
        }
        Ok(None) => {}
        Err(error) => {
            let _ = std::fs::remove_file(&staged);
            return IngestOutcome::failed(name, error);
        }
    }

    match finish_staged(
        db, request, staged, &name, &stem, container, &hash, None, None,
    ) {
        Ok(outcome) => outcome,
        Err(error) => IngestOutcome::failed(name, error),
    }
}

/// Answer a duplicate before staging, when the caller asked to reuse it.
fn reuse_existing(
    db: &Database,
    request: &IngestRequest<'_>,
    hash: &str,
) -> Result<Option<IngestOutcome>, String> {
    if request.duplicate_policy != DuplicatePolicy::ReuseExisting {
        return Ok(None);
    }
    let Some(existing) = db
        .find_file_by_content_hash(hash)
        .map_err(|error| error.to_string())?
    else {
        return Ok(None);
    };
    // Filing is a best-effort courtesy: an Inbox item already exists in the
    // library, so a race that removed it must not turn a reused duplicate into
    // an error. The outcome below still reports the item by its stored path.
    if let (Some(existing_id), Some(destination)) = (existing.id, request.folder_id) {
        let _ = db.file_into_folder(existing_id, destination);
    }
    Ok(Some(IngestOutcome {
        file_id: existing.id,
        name: display_name(&existing.path),
        status: IngestStatus::Duplicate,
        content_hash: Some(hash.to_string()),
        folder_id: request.folder_id.or(existing.folder_id),
        path: Some(existing.path),
        error: None,
    }))
}

/// The back half of publication, shared by bytes and path ingest.
///
/// `staged` is an unpublished copy; on any failure it is removed so an aborted
/// capture leaves nothing behind.
#[allow(clippy::too_many_arguments)]
fn finish_staged(
    db: &Database,
    request: &IngestRequest<'_>,
    staged: PathBuf,
    requested: &str,
    stem: &str,
    container: Container,
    hash: &str,
    source_url: Option<&str>,
    source_title: Option<&str>,
) -> Result<IngestOutcome, String> {
    let IngestRequest {
        destination_dir,
        vault,
        folder_id,
        channel,
        canceled,
        ..
    } = *request;

    // The cancellation point: after this the item is published atomically.
    if canceled() {
        let _ = std::fs::remove_file(&staged);
        return Ok(IngestOutcome {
            file_id: None,
            name: requested.to_string(),
            status: IngestStatus::Canceled,
            content_hash: Some(hash.to_string()),
            folder_id,
            path: None,
            error: None,
        });
    }

    let target_dir = target_dir_for(vault, destination_dir);
    if let Err(error) = std::fs::create_dir_all(&target_dir) {
        let _ = std::fs::remove_file(&staged);
        return Ok(IngestOutcome::failed(
            requested,
            format!("Cannot create the destination directory: {error}"),
        ));
    }

    let candidate = match choose_free_path(&target_dir, stem, container.extension()) {
        Ok(path) => path,
        Err(error) => {
            let _ = std::fs::remove_file(&staged);
            return Ok(IngestOutcome::failed(requested, error));
        }
    };
    let staged_size = std::fs::metadata(&staged).ok().map(|meta| meta.len());
    let journal_item = JournalSide {
        path: staged.to_string_lossy().into_owned(),
        size_bytes: staged_size,
        modified_at: None,
        sha256: Some(hash.to_string()),
    };
    let journal_expected = JournalSide {
        path: candidate.to_string_lossy().into_owned(),
        size_bytes: staged_size,
        modified_at: None,
        sha256: Some(hash.to_string()),
    };
    let plan_id = format!("ingest-{}", unique_staged_name("plan"));
    let mut journal = match JournalHandle::plan(
        db,
        "import",
        Some(&plan_id),
        &journal_item,
        &journal_expected,
    ) {
        Ok(journal) => journal,
        Err(error) => {
            let _ = std::fs::remove_file(&staged);
            return Ok(IngestOutcome::failed(requested, error.to_string()));
        }
    };
    let final_path = match std::fs::rename(&staged, &candidate) {
        Ok(()) => candidate,
        Err(error) => {
            let _ = std::fs::remove_file(&staged);
            journal.failed();
            return Ok(IngestOutcome::failed(
                requested,
                format!("Cannot publish into the vault: {error}"),
            ));
        }
    };
    journal.applied();
    // The published file is the destination side now; the staged path is gone.
    let final_side = JournalSide {
        path: final_path.to_string_lossy().into_owned(),
        size_bytes: staged_size,
        modified_at: final_path
            .metadata()
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs() as i64),
        sha256: Some(hash.to_string()),
    };
    if let Some(id) = journal.id() {
        if let Err(error) = omera_storage::operation_journal::update_expected(db, id, &final_side) {
            eprintln!("operation journal could not update expected destination: {error}");
        }
    }

    let record = record_for(
        &final_path,
        folder_id,
        container,
        hash,
        channel,
        source_url,
        source_title,
    );
    match db.upsert_file(&record) {
        Ok(file_id) => {
            journal.verified();
            Ok(IngestOutcome {
                file_id: Some(file_id),
                name: display_name(&final_path.to_string_lossy()),
                status: IngestStatus::Stored,
                content_hash: Some(hash.to_string()),
                folder_id,
                path: Some(final_path.to_string_lossy().to_string()),
                error: None,
            })
        }
        Err(error) => {
            // The record is the commit point. Without it the published file is
            // an orphan, so undo the publication rather than leave media in the
            // vault that nothing will ever list.
            let _ = std::fs::remove_file(&final_path);
            journal.failed();
            Ok(IngestOutcome::failed(requested, error.to_string()))
        }
    }
}

/// Read at most `limit` leading bytes, for magic-byte sniffing.
pub fn read_head(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)
        .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    let mut buffer = vec![0u8; limit];
    let read = file
        .read(&mut buffer)
        .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    buffer.truncate(read);
    Ok(buffer)
}

/// Human-readable refusal for an undownloaded Git LFS pointer during ingest.
fn lfs_pointer_message(pointer: &omera_metadata::LfsPointer) -> String {
    format!(
        "Git LFS pointer for oid sha256:{} ({} bytes) has not been downloaded; fetch the asset before importing",
        pointer.oid, pointer.size
    )
}

/// Copy `source` into `staged` while hashing it, so a drop is hashed once.
///
/// Returns `None` for an empty source: an empty file is not media.
fn copy_to_staging(source: &Path, staged: &Path) -> Result<Option<String>, String> {
    let mut input = std::fs::File::open(source)
        .map_err(|error| format!("Cannot read {}: {error}", source.display()))?;
    let mut output = std::fs::File::create(staged)
        .map_err(|error| format!("Cannot write the staged copy: {error}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = input
            .read(&mut buffer)
            .map_err(|error| format!("Cannot read {}: {error}", source.display()))?;
        if read == 0 {
            break;
        }
        total += read as u64;
        hasher.update(&buffer[..read]);
        std::io::Write::write_all(&mut output, &buffer[..read])
            .map_err(|error| format!("Cannot write the staged copy: {error}"))?;
    }
    output
        .sync_all()
        .map_err(|error| format!("Cannot flush the staged copy: {error}"))?;
    if total == 0 {
        return Ok(None);
    }
    Ok(Some(hex::encode(hasher.finalize())))
}

/// Build the database row for a published capture.
///
/// Exposed so the loopback capture endpoint and the Eagle importer write the
/// same provenance fields.
pub fn record_for(
    published: &Path,
    folder_id: Option<i64>,
    container: Container,
    content_hash: &str,
    channel: IngestChannel,
    source_url: Option<&str>,
    source_title: Option<&str>,
) -> ImageFile {
    let metadata = omera_metadata::extract_metadata(container, published);
    let file_meta = std::fs::metadata(published).ok();
    let size_bytes = file_meta
        .as_ref()
        .map(|meta| meta.len())
        .unwrap_or_default();
    let modified_at = file_meta
        .as_ref()
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_secs() as i64)
                .unwrap_or(0)
        });
    let is_nsfw = metadata
        .as_ref()
        .map(omera_metadata::detect_nsfw_from_metadata)
        .unwrap_or(false);

    ImageFile {
        id: None,
        folder_id,
        path: published.to_string_lossy().to_string(),
        size_bytes,
        modified_at,
        container,
        metadata,
        rating: None,
        aesthetic_score: None,
        motion_score: None,
        is_favorite: false,
        is_nsfw,
        stack_id: None,
        stack_order: 0,
        notes: None,
        source_url: source_url.map(str::to_string),
        content_hash: Some(content_hash.to_string()),
        source_title: source_title.map(str::to_string),
        captured_at: Some(now_iso8601()),
        capture_channel: Some(channel.id().to_string()),
        missing_at: None,
    }
}

/// Pick a free name in `target_dir` without creating anything.
fn choose_free_path(target_dir: &Path, stem: &str, extension: &str) -> Result<PathBuf, String> {
    let mut candidate = target_dir.join(format!("{stem}.{extension}"));
    let mut suffix = 1u32;
    loop {
        if !candidate.exists() {
            return Ok(candidate);
        }
        candidate = target_dir.join(format!("{stem}_{suffix}.{extension}"));
        suffix += 1;
        if suffix > 10_000 {
            return Err("No free destination name in the vault".to_string());
        }
    }
}

fn display_name(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .next()
        .map(str::to_string)
        .unwrap_or_else(|| path.to_string())
}

/// ISO-8601 UTC timestamp with second precision, for `captured_at`.
pub fn now_iso8601() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let time = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        time / 3600,
        (time % 3600) / 60,
        time % 60
    )
}

/// Days since the Unix epoch to a proleptic Gregorian date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// A duplicate the UI can prompt about before anything is copied.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateMatch {
    /// Existing file id.
    pub file_id: i64,
    /// Existing file's path.
    pub path: String,
    /// Existing file's display name.
    pub name: String,
}

/// Look up an existing item for a file on disk by streaming its hash.
pub fn find_duplicate_for_path(
    db: &Database,
    path: &Path,
) -> Result<Option<DuplicateMatch>, String> {
    let hash = hash_file(path)?;
    Ok(
        match db
            .find_file_by_content_hash(&hash)
            .map_err(|error| error.to_string())?
        {
            Some(existing) => Some(DuplicateMatch {
                file_id: existing.id.unwrap_or_default(),
                name: display_name(&existing.path),
                path: existing.path,
            }),
            None => None,
        },
    )
}

/// Import files already on disk (an OS drop), one outcome per file.
///
/// Files that cannot be read or are not media are reported per item rather
/// than failing the batch, so a 50-file drop keeps going.
pub fn ingest_paths(
    db: &Database,
    request: &IngestRequest<'_>,
    paths: &[PathBuf],
) -> Vec<IngestOutcome> {
    ingest_paths_with_progress(db, request, paths, |_, _| {})
}

/// Import files already on disk while reporting each completed item. The
/// file-operation lock is held for the whole batch so concurrent mutations
/// cannot interleave with it.
pub fn ingest_paths_with_progress(
    db: &Database,
    request: &IngestRequest<'_>,
    paths: &[PathBuf],
    mut on_item: impl FnMut(usize, &IngestOutcome),
) -> Vec<IngestOutcome> {
    let guard = omera_storage::mutation::begin_file_mutation(db, "ingest");
    if let Err(error) = guard {
        return paths
            .iter()
            .enumerate()
            .map(|(index, path)| {
                let outcome = IngestOutcome::failed(
                    path.file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.to_string_lossy().to_string()),
                    error.to_string(),
                );
                on_item(index + 1, &outcome);
                outcome
            })
            .collect();
    }
    let mut outcomes = Vec::with_capacity(paths.len());
    for (index, path) in paths.iter().enumerate() {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string());
        let outcome = if !path.is_file() {
            IngestOutcome::failed(name, "Only files can be imported; folders are skipped")
        } else {
            ingest_path_inner(db, request, path)
        };
        on_item(index + 1, &outcome);
        outcomes.push(outcome);
    }
    outcomes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal PNG signature; enough for magic-byte detection.
    const PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R',
    ];

    fn fixture() -> (tempfile::TempDir, Database, CaptureVault) {
        let temp = tempfile::tempdir().unwrap();
        let db = Database::connect(&temp.path().join("omera.db")).unwrap();
        let root = temp.path().join("vault");
        std::fs::create_dir_all(&root).unwrap();
        let folder = db
            .add_folder_with_mode(
                root.to_string_lossy().as_ref(),
                "managed",
                None,
                None,
                None,
                true,
            )
            .unwrap();
        let vault = CaptureVault {
            folder_id: folder.id,
            root,
        };
        (temp, db, vault)
    }

    fn item<'a>(name: &'a str, bytes: &'a [u8]) -> IngestBytes<'a> {
        IngestBytes {
            name,
            bytes,
            source_url: None,
            source_title: None,
        }
    }

    fn request<'a>(
        vault: &'a CaptureVault,
        destination: Option<&'a Path>,
        folder_id: Option<i64>,
    ) -> IngestRequest<'a> {
        IngestRequest {
            destination_dir: destination,
            vault,
            folder_id,
            channel: IngestChannel::Paste,
            duplicate_policy: DuplicatePolicy::ReuseExisting,
            canceled: &|| false,
        }
    }

    #[test]
    fn detects_container_from_magic_bytes() {
        assert_eq!(omera_metadata::detect_container(PNG), Some(Container::Png));
        assert_eq!(omera_metadata::detect_container(b"not media"), None);
    }

    #[test]
    fn iso_timestamps_are_utc_and_ordered() {
        assert!(now_iso8601().ends_with('Z'));
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1));
    }

    #[test]
    fn names_cannot_escape_the_destination() {
        assert_eq!(sanitize_name("../../etc/passwd.png", "x.png"), "passwd.png");
        assert_eq!(sanitize_name("a/b/c.png", "x.png"), "c.png");
        assert_eq!(sanitize_name("  ..  ", "fallback.png"), "fallback.png");
        assert_eq!(sanitize_name("a\\b\\c.png", "x.png"), "c.png");
    }

    #[test]
    fn unfiled_capture_lands_in_the_hidden_inbox_and_is_listed_as_unfiled() {
        let (_temp, db, vault) = fixture();
        let outcome =
            ingest_bytes(&db, &request(&vault, None, None), &item("pasted.png", PNG)).unwrap();
        assert_eq!(outcome.status, IngestStatus::Stored);
        assert!(outcome.is_in_inbox(), "{outcome:?}");

        let stored = db
            .get_file_by_id(outcome.file_id.unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(stored.folder_id, None);
        assert_eq!(stored.capture_channel.as_deref(), Some("paste"));
        assert!(stored.content_hash.is_some());
        assert_eq!(db.count_unfiled().unwrap(), 1);
    }

    #[test]
    fn identical_bytes_reuse_the_existing_item() {
        let (_temp, db, vault) = fixture();
        let first = ingest_bytes(&db, &request(&vault, None, None), &item("a.png", PNG)).unwrap();
        let second = ingest_bytes(&db, &request(&vault, None, None), &item("b.png", PNG)).unwrap();
        assert_eq!(second.status, IngestStatus::Duplicate);
        assert_eq!(second.file_id, first.file_id);
        assert_eq!(db.count_unfiled().unwrap(), 1);
    }

    #[test]
    fn keeping_a_copy_stores_a_second_row_under_a_free_name() {
        let (_temp, db, vault) = fixture();
        let first = ingest_bytes(&db, &request(&vault, None, None), &item("a.png", PNG)).unwrap();
        let keep_copy = IngestRequest {
            duplicate_policy: DuplicatePolicy::KeepCopy,
            channel: IngestChannel::Drop,
            ..request(&vault, None, None)
        };
        let second = ingest_bytes(&db, &keep_copy, &item("a.png", PNG)).unwrap();
        assert_eq!(second.status, IngestStatus::Stored);
        assert_ne!(second.file_id, first.file_id);
        assert_eq!(second.name, "a_1.png");
    }

    #[test]
    fn cancellation_leaves_no_record_and_no_file() {
        let (_temp, db, vault) = fixture();
        let cancel = IngestRequest {
            canceled: &|| true,
            ..request(&vault, None, None)
        };
        let outcome = ingest_bytes(&db, &cancel, &item("a.png", PNG)).unwrap();
        assert_eq!(outcome.status, IngestStatus::Canceled);
        assert_eq!(db.count_unfiled().unwrap(), 0);
        assert!(!vault.root.join(INBOX_DIR).join("a.png").exists());
        assert!(!vault.root.join(".omera_staging").join("a.png").exists());
    }

    #[test]
    fn non_media_bytes_are_refused_before_anything_is_written() {
        let (_temp, db, vault) = fixture();
        let error = ingest_bytes(
            &db,
            &request(&vault, None, None),
            &item("notes.txt", b"just text"),
        )
        .unwrap_err();
        assert!(error.contains("not an image or video"));
        assert_eq!(db.count_unfiled().unwrap(), 0);
    }

    #[test]
    fn a_linked_folder_is_never_a_destination() {
        let (temp, db, _vault) = fixture();
        let link = temp.path().join("linked");
        std::fs::create_dir_all(&link).unwrap();
        let folder = db.add_folder(link.to_string_lossy().as_ref()).unwrap();
        let error = resolve_destination(&db, Some(folder.id)).unwrap_err();
        assert!(error.contains("linked folder"));
    }

    #[test]
    fn a_managed_destination_receives_the_file_directly() {
        let (_temp, db, vault) = fixture();
        let (dir, resolved) = resolve_destination(&db, Some(vault.folder_id)).unwrap();
        assert_eq!(dir.as_deref(), Some(vault.root.as_path()));
        let drop = IngestRequest {
            channel: IngestChannel::Drop,
            ..request(&resolved, dir.as_deref(), Some(resolved.folder_id))
        };
        let outcome = ingest_bytes(&db, &drop, &item("kept.png", PNG)).unwrap();
        assert_eq!(outcome.status, IngestStatus::Stored);
        assert!(!outcome.is_in_inbox());
        assert!(vault.root.join("kept.png").exists());
        assert_eq!(db.count_unfiled().unwrap(), 0);
    }

    #[test]
    fn dropped_paths_report_one_outcome_each() {
        let (temp, db, vault) = fixture();
        let good = temp.path().join("drop.png");
        std::fs::write(&good, PNG).unwrap();
        let bad = temp.path().join("drop.txt");
        std::fs::write(&bad, b"text").unwrap();
        let outcomes = ingest_paths(&db, &request(&vault, None, None), &[good, bad]);
        assert_eq!(outcomes.len(), 2);
        assert_eq!(outcomes[0].status, IngestStatus::Stored);
        assert_eq!(outcomes[1].status, IngestStatus::Failed);
    }

    #[test]
    fn a_mid_batch_cancellation_stops_after_the_items_already_published() {
        let (temp, db, vault) = fixture();
        let first = temp.path().join("one.png");
        std::fs::write(&first, [PNG, b"one"].concat()).unwrap();
        let second = temp.path().join("two.png");
        std::fs::write(&second, [PNG, b"two"].concat()).unwrap();

        let calls = std::cell::Cell::new(0);
        let canceled = || {
            calls.set(calls.get() + 1);
            // Three checks run for the first item: batch entry, before the
            // duplicate lookup, and before publication. The fourth asks about
            // the second item, which therefore never starts.
            calls.get() > 3
        };
        let cancel = IngestRequest {
            canceled: &canceled,
            ..request(&vault, None, None)
        };
        let outcomes = ingest_paths(&db, &cancel, &[first, second]);
        assert_eq!(outcomes[0].status, IngestStatus::Stored);
        assert_eq!(outcomes[1].status, IngestStatus::Canceled);
        assert_eq!(db.count_unfiled().unwrap(), 1);
    }
}
