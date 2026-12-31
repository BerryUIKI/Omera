//! SQLite database connection and migration runner.

use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use omera_domain::{
    Album, CapturePairing, ChangeLogEntry, ChangeLogSyncQuery, CheckpointModelStat,
    CivitaiModelInfo, CleanupQueueItem, Container, CursorFilePage, DatabaseStats,
    ExtractedMetadata, FilePage, FileSortField, FilesystemChange, Folder, ImageFile, LoraModel,
    ModelCacheEntry, MutationResult, PageCursor, PromptInsights, PromptKeywordStat, PromptStat,
    SearchCriteria, SimilarityMatch, SmartFolder, SortDirection, StackSummary, StorageRoot, Tag,
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use uuid::Uuid;

use crate::engine::{DatabaseDialect, StorageEngine};
use crate::migrations::{LATEST_VERSION, MIGRATIONS};

/// One persistent thumbnail cache entry keyed by source revision and size tier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThumbnailCacheEntry {
    pub file_id: i64,
    pub modified_at: i64,
    pub max_edge: u32,
    pub codec: String,
    pub path: String,
    pub size_bytes: u64,
    pub last_accessed_at: i64,
}

/// Identity fields the CLI/MCP layer adds to file DTOs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileAssetIdentity {
    /// Persistent asset UUID stored on the `files` row.
    pub asset_id: Option<String>,
    /// Stable identifier of the registered folder root, if the file is filed.
    pub root_id: Option<String>,
    /// Absolute path of the registered folder root, if the file is filed.
    pub folder_path: Option<String>,
    /// Stored SHA-256 of the file's bytes, if known.
    pub content_hash: Option<String>,
    /// Missing marker timestamp, if the indexed path vanished.
    pub missing_at: Option<String>,
    /// Storage backend recorded for the file (`local` or `git_lfs`).
    pub storage_backend: String,
    /// Expected remote object size in bytes for an undownloaded Git LFS pointer.
    pub remote_size_bytes: Option<i64>,
}

/// Result of rebinding one registered root to a new local directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootRemapOutcome {
    pub folder_id: i64,
    pub root_id: Option<String>,
    pub old_path: String,
    pub new_path: String,
    pub files_total: usize,
    pub files_remapped: usize,
    pub files_present: usize,
    pub files_missing: usize,
}

/// Lightweight hash/NSFW state for present files, used by duplicate listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHashState {
    pub file_id: i64,
    pub content_hash: Option<String>,
    pub is_nsfw: bool,
}

/// Errors produced by the storage layer.
#[derive(Debug, thiserror::Error)]
pub enum DatabaseError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unknown container id stored in database: {0}")]
    UnknownContainer(String),
    #[error("no folder with id {0}")]
    FolderNotFound(i64),
    #[error("no file with id {0}")]
    FileNotFound(i64),
    #[error("a file at path {0:?} is already indexed")]
    DuplicatePath(String),
    #[error("no album with id {0}")]
    AlbumNotFound(i64),
    #[error("system album {0} cannot be modified")]
    SystemAlbumReadOnly(i64),
    #[error("no tag with id {0}")]
    TagNotFound(i64),
    #[error("no smart folder with id {0}")]
    SmartFolderNotFound(i64),
    #[error("smart folder name cannot be blank")]
    BlankSmartFolderName,
    #[error("a smart folder named {0:?} already exists")]
    DuplicateSmartFolderName(String),
    #[error("no lora with id {0}")]
    LoraNotFound(i64),
    #[error("no image stack with id {0}")]
    StackNotFound(String),
    #[error("no storage root with uuid {0}")]
    StorageRootNotFound(String),
    #[error("file {file_id} already belongs to stack {stack_id}")]
    FileAlreadyStacked { file_id: i64, stack_id: String },
    #[error("rating must be between 1 and 10, got {0}")]
    InvalidRating(u8),
    #[error("motion score must be a finite value between 0 and 100, got {0}")]
    InvalidMotionScore(f64),
    #[error("failed to open database at {path}: {source}")]
    Open {
        path: PathBuf,
        #[source]
        source: rusqlite::Error,
    },
    #[error("model ID cannot be blank or empty")]
    BlankModelId,
    #[error("embedding vector cannot be empty")]
    EmptyVector,
    #[error("embedding vector contains non-finite value")]
    NonFiniteVectorValue,
    #[error("embedding vector norm is zero or negligible")]
    ZeroVectorNorm,
    #[error("similarity search limit must be greater than zero")]
    ZeroResultLimit,
    #[error("embedding dimension mismatch for file {file_id}: query dimension {query} does not match stored dimension {stored}")]
    DimensionMismatch {
        file_id: i64,
        query: usize,
        stored: usize,
    },
    #[error("stored embedding BLOB for file {file_id} has invalid length {actual_bytes}, expected {expected_bytes} for {dimensions} dimensions")]
    MalformedStoredBlob {
        file_id: i64,
        dimensions: usize,
        expected_bytes: usize,
        actual_bytes: usize,
    },
    #[error("stored embedding for file {file_id} has invalid dimensions: {dimensions}")]
    InvalidStoredDimensions { file_id: i64, dimensions: i64 },
    #[error("stored embedding for file {file_id} contains corrupt non-finite value")]
    CorruptStoredVectorValue { file_id: i64 },
    #[error("stored embedding for file {file_id} has zero norm")]
    CorruptStoredZeroNorm { file_id: i64 },
    #[error("library database not found at {0}")]
    LibraryNotFound(PathBuf),
    #[error("database schema version {found} requires an upgrade to {latest}; open it with the desktop app or a write-enabled command")]
    SchemaUpgradeRequired { found: i64, latest: i64 },
    #[error("unsupported database schema version {found}, latest supported is {latest}")]
    UnsupportedSchema { found: i64, latest: i64 },
    #[error("migration to schema version {0} left dangling foreign-key references")]
    MigrationForeignKeyViolation(i64),
    #[error("operation in progress: {0}")]
    OperationInProgress(String),
    #[error("refusing to overwrite Omera library database {0}; choose a backup filename outside library databases")]
    LibraryOverwriteRefused(PathBuf),
}

#[derive(PartialEq)]
struct RankedMatch(SimilarityMatch);
impl Eq for RankedMatch {}
impl Ord for RankedMatch {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .0
            .score
            .total_cmp(&self.0.score)
            .then_with(|| self.0.file_id.cmp(&other.0.file_id))
    }
}
impl PartialOrd for RankedMatch {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Containers the CLIP/SigLIP indexer can decode and embed.
///
/// Used by both the unindexed selection and the index statistics so the
/// progress ratio cannot exceed 100% on libraries that also hold video or
/// AVIF rows, which are intentionally outside the image embedding population.
const EMBEDDABLE_CONTAINERS_SQL: &str = "container IN ('png', 'jpg', 'webp')";

/// Rows visible to ordinary library views: files whose indexed path is present.
const PRESENT_VISIBLE_SQL: &str = "missing_at IS NULL";
/// Rows only visible in the reserved missing-media album.
const MISSING_VISIBLE_SQL: &str = "missing_at IS NOT NULL";
/// The `missing` system album marker stored in `albums.system_kind`.
pub const SYSTEM_ALBUM_MISSING: &str = "missing";

/// SQL that inserts or updates a file row keyed by its unique path.
const UPSERT_FILE_SQL: &str =
    "INSERT INTO files (folder_id, path, container, size_bytes, modified_at, metadata, rating, aesthetic_score, motion_score, is_favorite, is_nsfw, stack_id, stack_order, notes, source_url, content_hash, source_title, captured_at, capture_channel)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
     ON CONFLICT(path) DO UPDATE SET
         folder_id       = excluded.folder_id,
         container       = excluded.container,
         size_bytes      = excluded.size_bytes,
         modified_at     = excluded.modified_at,
         metadata        = excluded.metadata,
         rating          = coalesce(excluded.rating, files.rating),
         aesthetic_score = coalesce(excluded.aesthetic_score, files.aesthetic_score),
         motion_score    = coalesce(excluded.motion_score, files.motion_score),
         is_favorite     = files.is_favorite,
         is_nsfw         = files.is_nsfw,
         stack_id        = coalesce(excluded.stack_id, files.stack_id),
         stack_order     = coalesce(excluded.stack_order, files.stack_order),
         notes           = coalesce(excluded.notes, files.notes),
         source_url      = coalesce(excluded.source_url, files.source_url),
         content_hash    = coalesce(excluded.content_hash, files.content_hash),
         source_title    = coalesce(excluded.source_title, files.source_title),
         captured_at     = coalesce(excluded.captured_at, files.captured_at),
         capture_channel = coalesce(excluded.capture_channel, files.capture_channel),
         missing_at      = NULL,
         storage_backend = 'local',
         remote_size_bytes = NULL";

/// SQL that inserts or updates a file row keyed by its unique path, returning the affected row id.
const UPSERT_FILE_RETURNING_ID_SQL: &str =
    "INSERT INTO files (folder_id, path, container, size_bytes, modified_at, metadata, rating, aesthetic_score, motion_score, is_favorite, is_nsfw, stack_id, stack_order, notes, source_url, content_hash, source_title, captured_at, capture_channel)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
     ON CONFLICT(path) DO UPDATE SET
         folder_id       = excluded.folder_id,
         container       = excluded.container,
         size_bytes      = excluded.size_bytes,
         modified_at     = excluded.modified_at,
         metadata        = excluded.metadata,
         rating          = coalesce(excluded.rating, files.rating),
         aesthetic_score = coalesce(excluded.aesthetic_score, files.aesthetic_score),
         motion_score    = coalesce(excluded.motion_score, files.motion_score),
         is_favorite     = files.is_favorite,
         is_nsfw         = files.is_nsfw,
         stack_id        = coalesce(excluded.stack_id, files.stack_id),
         stack_order     = coalesce(excluded.stack_order, files.stack_order),
         notes           = coalesce(excluded.notes, files.notes),
         source_url      = coalesce(excluded.source_url, files.source_url),
         content_hash    = coalesce(excluded.content_hash, files.content_hash),
         source_title    = coalesce(excluded.source_title, files.source_title),
         captured_at     = coalesce(excluded.captured_at, files.captured_at),
         capture_channel = coalesce(excluded.capture_channel, files.capture_channel),
         missing_at      = NULL,
         storage_backend = 'local',
         remote_size_bytes = NULL
     RETURNING id";

/// Zero-based index of the `total_count` window column in the page queries.
///
/// The file columns occupy indices 0..=19 (see `map_row`); the running count
/// follows them.
const TOTAL_COUNT_COLUMN: usize = 21;

/// Bind every column shared by the two upsert statements, in SQL order.
///
/// A macro rather than a tuple because a tuple only implements `Params` up to
/// sixteen elements.
macro_rules! upsert_params {
    ($file:expr, $metadata:expr) => {
        rusqlite::params![
            $file.folder_id,
            $file.path.as_str(),
            $file.container.id(),
            $file.size_bytes as i64,
            $file.modified_at,
            $metadata,
            $file.rating.map(|r| r as i64),
            $file.aesthetic_score,
            $file.motion_score,
            $file.is_favorite as i64,
            $file.is_nsfw as i64,
            $file.stack_id.as_deref(),
            $file.stack_order as i64,
            $file.notes.as_deref(),
            $file.source_url.as_deref(),
            $file.content_hash.as_deref(),
            $file.source_title.as_deref(),
            $file.captured_at.as_deref(),
            $file.capture_channel.as_deref(),
        ]
    };
}

/// Current UTC time as an ISO-8601 string with second precision.
/// Path of `file_path` relative to `root_path`, using `/` separators.
///
/// Prefix matching is ASCII case-insensitive so paths remapped between Windows,
/// macOS and NAS mounts with differing case still line up.
fn normalized_relative_path(file_path: &str, root_path: &str) -> Option<String> {
    let normalized_file = file_path.replace('\\', "/");
    let normalized_root = root_path.replace('\\', "/");
    let normalized_root = normalized_root.trim_end_matches('/');
    if normalized_root.is_empty() {
        return None;
    }
    let prefix = format!("{normalized_root}/");
    if normalized_file.len() <= prefix.len() {
        return None;
    }
    let head = normalized_file.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(&prefix) {
        Some(normalized_file[prefix.len()..].to_string())
    } else {
        None
    }
}

pub(crate) fn utc_now_iso8601() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let time = secs.rem_euclid(86_400);
    // Civil-from-days (Howard Hinnant), the inverse of days-from-civil.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!(
        "{year:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        time / 3600,
        (time % 3600) / 60,
        time % 60
    )
}

/// A SQLite database with a fully migrated schema.
pub struct Database {
    conn: Connection,
    path: Option<PathBuf>,
}

impl Database {
    /// Open (creating if necessary) the database file at `path` and migrate
    /// it to the latest schema version.
    pub fn connect(path: &Path) -> Result<Self, DatabaseError> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|source| DatabaseError::Open {
            path: path.to_path_buf(),
            source,
        })?;

        Self::init(conn, Some(path.to_path_buf()))
    }

    /// Open an in-memory database, primarily for tests.
    pub fn connect_in_memory() -> Result<Self, DatabaseError> {
        Self::init(Connection::open_in_memory()?, None)
    }

    /// Open an existing library **read-only** without creating, migrating or
    /// changing persistent pragmas.
    ///
    /// Uses `SQLITE_OPEN_READ_ONLY` and `PRAGMA query_only = ON`; only
    /// connection-local settings are applied. A missing file is
    /// [`DatabaseError::LibraryNotFound`], an older schema is
    /// [`DatabaseError::SchemaUpgradeRequired`] and a newer one is
    /// [`DatabaseError::UnsupportedSchema`].
    pub fn open_read_only(path: &Path) -> Result<Self, DatabaseError> {
        if !path.is_file() {
            return Err(DatabaseError::LibraryNotFound(path.to_path_buf()));
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|source| DatabaseError::Open {
            path: path.to_path_buf(),
            source,
        })?;

        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version < LATEST_VERSION {
            return Err(DatabaseError::SchemaUpgradeRequired {
                found: version,
                latest: LATEST_VERSION,
            });
        }
        if version > LATEST_VERSION {
            return Err(DatabaseError::UnsupportedSchema {
                found: version,
                latest: LATEST_VERSION,
            });
        }

        // Connection-local only; never touch journal_mode/synchronous or any
        // other persistent setting on a read-only connection.
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "cache_size", -16000)?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        conn.pragma_update(None, "query_only", "ON")?;

        Ok(Self {
            conn,
            path: Some(path.to_path_buf()),
        })
    }

    /// Open an **existing** library for writing and apply pending migrations.
    ///
    /// Unlike [`Database::connect`], this never creates a missing database
    /// file; a missing path is [`DatabaseError::LibraryNotFound`]. A newer
    /// schema is rejected before any mutation.
    pub fn open_read_write(path: &Path) -> Result<Self, DatabaseError> {
        if !path.is_file() {
            return Err(DatabaseError::LibraryNotFound(path.to_path_buf()));
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|source| DatabaseError::Open {
            path: path.to_path_buf(),
            source,
        })?;

        Self::init(conn, Some(path.to_path_buf()))
    }

    fn init(conn: Connection, path: Option<PathBuf>) -> Result<Self, DatabaseError> {
        // Check before any persistent PRAGMA or migration: release builds must
        // reject databases written by a newer application too.
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if !(0..=LATEST_VERSION).contains(&version) {
            return Err(DatabaseError::UnsupportedSchema {
                found: version,
                latest: LATEST_VERSION,
            });
        }
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "cache_size", -16000)?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        conn.pragma_update(None, "mmap_size", 268435456i64)?;
        conn.pragma_update(None, "busy_timeout", 5000)?;

        let mut db = Self { conn, path };
        // Only migrations need the exclusive schema/recovery lane; ordinary
        // opens of an up-to-date library take no library lock.
        let pending = db.user_version()? < LATEST_VERSION;
        if pending && db.path.is_some() {
            let db_path = db.path.clone().expect("checked above");
            let library = crate::locks::library_identity_hash(&db_path)
                .map_err(DatabaseError::OperationInProgress)?;
            let lock = crate::locks::try_acquire(
                &db_path,
                crate::locks::LockClass::SchemaRecovery,
                "migrate",
                &library,
            )
            .map_err(|error| DatabaseError::OperationInProgress(error.to_string()))?;
            db.migrate()?;
            drop(lock);
        } else {
            db.migrate()?;
        }
        Ok(db)
    }

    /// The path the database was opened from, if any (in-memory has none).
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Access the underlying SQLite connection for diagnostics or benchmarks.
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// Apply any pending migrations, advancing `PRAGMA user_version`.
    fn migrate(&mut self) -> Result<(), DatabaseError> {
        let current = self.user_version()?;
        if !(0..=LATEST_VERSION).contains(&current) {
            return Err(DatabaseError::UnsupportedSchema {
                found: current,
                latest: LATEST_VERSION,
            });
        }

        for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
            let target = i as i64 + 1;
            self.apply_migration(sql, target)?;
        }
        Ok(())
    }

    /// Apply a single migration script and bump `user_version`, atomically.
    ///
    /// Foreign keys are suspended for the duration: the documented SQLite
    /// procedure for a table rebuild (`CREATE ... INSERT SELECT ... DROP ...
    /// RENAME`) cannot run under `foreign_keys=ON`, because the drop performs
    /// an implicit delete that fires `ON DELETE CASCADE` into child tables.
    /// The pragma is a no-op inside a transaction, so it is toggled outside.
    /// After commit the whole schema is checked with `foreign_key_check`, which
    /// turns a migration that would leave dangling references into a hard
    /// `DatabaseError` instead of silent corruption.
    fn apply_migration(&mut self, sql: &str, target_version: i64) -> Result<(), DatabaseError> {
        self.conn.pragma_update(None, "foreign_keys", "OFF")?;
        let outcome: Result<(), DatabaseError> = (|| {
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", target_version)?;
            tx.commit()?;
            Ok(())
        })();
        let restored = self.conn.pragma_update(None, "foreign_keys", "ON");
        outcome?;
        restored?;
        if let Err(error) = self.conn.prepare("PRAGMA foreign_key_check")?.query([]) {
            return Err(error.into());
        }
        let mut violations = self.conn.prepare("PRAGMA foreign_key_check")?;
        if violations.query([])?.next()?.is_some() {
            return Err(DatabaseError::MigrationForeignKeyViolation(target_version));
        }
        Ok(())
    }

    /// The current `PRAGMA user_version` of the database.
    pub fn user_version(&self) -> Result<i64, DatabaseError> {
        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        Ok(version)
    }

    /// Read a value from the `meta` table, if present.
    pub fn meta_get(&self, key: &str) -> Result<Option<String>, DatabaseError> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT value FROM meta WHERE key = ?1")?;
        let mut rows = stmt.query([key])?;
        match rows.next()? {
            Some(row) => Ok(Some(row.get(0)?)),
            None => Ok(None),
        }
    }

    /// Write a value to the `meta` table, replacing any existing one.
    pub fn meta_set(&self, key: &str, value: &str) -> Result<(), DatabaseError> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Delete one `meta` key.
    pub fn meta_delete(&self, key: &str) -> Result<(), DatabaseError> {
        self.conn
            .execute("DELETE FROM meta WHERE key = ?1", [key])?;
        Ok(())
    }

    /// All `meta` keys starting with `prefix`, with their values.
    pub fn meta_prefix(&self, prefix: &str) -> Result<Vec<(String, String)>, DatabaseError> {
        let escaped = prefix
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let mut stmt = self
            .conn
            .prepare_cached("SELECT key, value FROM meta WHERE key LIKE ?1 ESCAPE '\\'")?;
        let rows = stmt.query_map([format!("{escaped}%")], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Run SQLite VACUUM and PRAGMA optimize.
    pub fn vacuum_database(&self) -> Result<(), DatabaseError> {
        self.conn.execute("VACUUM", [])?;
        self.conn.execute("PRAGMA optimize", [])?;
        Ok(())
    }

    /// Point-in-time database backup using SQLite VACUUM INTO.
    ///
    /// Refuses to overwrite an existing file that looks like an Omera library
    /// database (`omera.db`, `<name>.omera.db`, or `berry.db`) so a backup can
    /// never clobber another library. Any other existing destination file is
    /// replaced only after the new snapshot has been produced successfully.
    pub fn backup_database(&self, destination_path: &str) -> Result<(), DatabaseError> {
        let dest = Path::new(destination_path);
        if dest.is_file() && crate::library_location::is_library_database_path(dest) {
            return Err(DatabaseError::LibraryOverwriteRefused(dest.to_path_buf()));
        }
        let parent = dest.parent().filter(|path| !path.as_os_str().is_empty());
        if let Some(parent) = parent {
            std::fs::create_dir_all(parent)?;
        }
        // Produce the snapshot next to the destination and publish it atomically,
        // so a failed VACUUM INTO never removes or truncates an existing file.
        let staging_dir = match parent {
            Some(parent) => parent.to_path_buf(),
            None => PathBuf::from("."),
        };
        let staging = tempfile::NamedTempFile::new_in(&staging_dir)?;
        let staging_path = staging.path().to_path_buf();
        let staging_path_text = staging_path.to_string_lossy().to_string();
        // SQLite's VACUUM INTO requires a path that does not exist yet; the
        // staging file only reserves a name in the destination directory.
        drop(staging);
        self.conn.execute("VACUUM INTO ?1", [&staging_path_text])?;
        // sync_all needs a writable handle on Windows (FlushFileBuffers).
        let snapshot = std::fs::OpenOptions::new()
            .write(true)
            .open(&staging_path)?;
        snapshot.sync_all()?;
        drop(snapshot);
        // Publish atomically, so a failed VACUUM INTO never removes or
        // truncates an existing destination file.
        std::fs::rename(&staging_path, dest)?;
        Ok(())
    }

    /// Export current SQLite library into a standalone SQL migration script for central MySQL or PostgreSQL databases.
    pub fn export_central_migration_sql(
        &self,
        options: &omera_domain::MigrationOptions,
    ) -> Result<omera_domain::MigrationSummary, DatabaseError> {
        crate::migration_export::export_migration_sql(&self.conn, options)
    }

    /// Retrieve database storage and table statistics.
    pub fn get_database_stats(&self) -> Result<DatabaseStats, DatabaseError> {
        let file_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))?;
        let folder_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM folders", [], |row| row.get(0))?;
        let album_count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM albums WHERE system_kind IS NULL",
            [],
            |row| row.get(0),
        )?;
        let tag_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM tags", [], |row| row.get(0))?;
        let model_cache_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM model_cache", [], |row| row.get(0))
            .unwrap_or(0);

        let page_size: i64 = self
            .conn
            .query_row("PRAGMA page_size", [], |row| row.get(0))?;
        let page_count: i64 = self
            .conn
            .query_row("PRAGMA page_count", [], |row| row.get(0))?;
        let freelist_count: i64 = self
            .conn
            .query_row("PRAGMA freelist_count", [], |row| row.get(0))?;

        let db_size_bytes = (page_count * page_size) as u64;

        Ok(DatabaseStats {
            file_count,
            folder_count,
            album_count,
            tag_count,
            model_cache_count,
            db_size_bytes,
            page_size,
            page_count,
            freelist_count,
        })
    }

    // --- Folders ---

    /// Insert a new folder with default 'link' mode.
    pub fn add_folder(&self, path: &str) -> Result<Folder, DatabaseError> {
        self.add_folder_with_mode(path, "link", None, None, None, true)
    }

    /// Insert a new folder with explicit mode and optional pipeline parameters.
    pub fn add_folder_with_mode(
        &self,
        path: &str,
        folder_type: &str,
        source_path: Option<&str>,
        ingest_action: Option<&str>,
        grace_period_hours: Option<i32>,
        auto_harvest: bool,
    ) -> Result<Folder, DatabaseError> {
        self.conn.execute(
            "INSERT INTO folders (path, folder_type, source_path, ingest_action, grace_period_hours, auto_harvest)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                path,
                folder_type,
                source_path,
                ingest_action,
                grace_period_hours,
                if auto_harvest { 1 } else { 0 },
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        let folder = self
            .find_folder_by_id(id)?
            .ok_or(DatabaseError::FolderNotFound(id))?;
        self.sync_folder_root_mapping(&folder)?;
        Ok(folder)
    }

    /// All folders, ordered by id.
    pub fn list_folders(&self) -> Result<Vec<Folder>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, path, added_at, folder_type, source_path, ingest_action, grace_period_hours, auto_harvest, parent_id, inherit_tags
             FROM folders ORDER BY id",
        )?;
        let rows = stmt.query_map([], Self::map_folder)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Stable root identifiers keyed by folder id.
    pub fn folder_root_ids(&self) -> Result<HashMap<i64, String>, DatabaseError> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT id, root_id FROM folders WHERE root_id IS NOT NULL")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut roots = HashMap::new();
        for row in rows {
            let (id, root_id) = row?;
            roots.insert(id, root_id);
        }
        Ok(roots)
    }

    /// Stable root id of one folder, when it has been assigned.
    pub fn root_id_for_folder(&self, folder_id: i64) -> Result<Option<String>, DatabaseError> {
        let root_id = self
            .conn
            .query_row(
                "SELECT root_id FROM folders WHERE id = ?1",
                [folder_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?;
        Ok(root_id.flatten())
    }

    /// Find the folder bound to a stable root id.
    pub fn find_folder_by_root_id(&self, root_id: &str) -> Result<Option<Folder>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, path, added_at, folder_type, source_path, ingest_action, grace_period_hours, auto_harvest, parent_id, inherit_tags
             FROM folders WHERE root_id = ?1 LIMIT 1",
        )?;
        let mut rows = stmt.query([root_id])?;
        match rows.next()? {
            Some(row) => Ok(Some(Self::map_folder(row)?)),
            None => Ok(None),
        }
    }

    /// Insert a folder with an explicit stable root id (manifest remapping).
    pub fn add_folder_with_root_id(
        &self,
        path: &str,
        folder_type: &str,
        root_id: &str,
    ) -> Result<Folder, DatabaseError> {
        self.conn.execute(
            "INSERT INTO folders (path, folder_type, root_id) VALUES (?1, ?2, ?3)",
            params![path, folder_type, root_id],
        )?;
        let id = self.conn.last_insert_rowid();
        let folder = self
            .find_folder_by_id(id)?
            .ok_or(DatabaseError::FolderNotFound(id))?;
        self.set_root_mapping(root_id, &folder.path)?;
        Ok(folder)
    }

    fn sync_folder_root_mapping(&self, folder: &Folder) -> Result<(), DatabaseError> {
        let Some(root_id) = self.root_id_for_folder(folder.id)? else {
            return Ok(());
        };
        self.set_root_mapping(&root_id, &folder.path)
    }

    /// Local directory bound to a stable root id on this device.
    pub fn root_mapping(&self, root_id: &str) -> Result<Option<String>, DatabaseError> {
        Ok(self
            .conn
            .query_row(
                "SELECT local_path FROM root_mappings WHERE root_id = ?1",
                [root_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?)
    }

    /// All per-device root mappings, ordered by root id.
    pub fn list_root_mappings(&self) -> Result<Vec<(String, String)>, DatabaseError> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT root_id, local_path FROM root_mappings ORDER BY root_id")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Bind a stable root id to a local directory path.
    pub fn set_root_mapping(&self, root_id: &str, local_path: &str) -> Result<(), DatabaseError> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);
        self.conn.execute(
            "INSERT INTO root_mappings (root_id, local_path, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(root_id) DO UPDATE SET local_path = excluded.local_path, updated_at = excluded.updated_at",
            params![root_id, local_path, now],
        )?;
        Ok(())
    }

    /// Rebind a registered root to a new local directory, rewriting the
    /// absolute paths of its indexed files under the same relative paths.
    pub fn remap_folder_root(
        &self,
        folder_id: i64,
        new_path: &str,
    ) -> Result<RootRemapOutcome, DatabaseError> {
        let folder = self
            .find_folder_by_id(folder_id)?
            .ok_or(DatabaseError::FolderNotFound(folder_id))?;
        let root_id = self.root_id_for_folder(folder_id)?;
        if let Some(existing) = self.find_folder_by_path(new_path)? {
            if existing.id != folder_id {
                return Err(DatabaseError::DuplicatePath(new_path.to_string()));
            }
        }
        let mut stmt = self
            .conn
            .prepare("SELECT id, path, missing_at FROM files WHERE folder_id = ?1")?;
        let files: Vec<(i64, String, Option<String>)> = stmt
            .query_map([folder_id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);

        let now_iso = utc_now_iso8601();
        let mut plan: Vec<(i64, String, String, bool, Option<String>)> = Vec::new();
        for (id, old_file_path, old_missing_at) in &files {
            let Some(relative) = normalized_relative_path(old_file_path, &folder.path) else {
                continue;
            };
            let relative_native = relative.replace('/', std::path::MAIN_SEPARATOR_STR);
            let new_file_path = Path::new(new_path)
                .join(relative_native)
                .to_string_lossy()
                .to_string();
            if let Some(existing_id) = self
                .conn
                .query_row(
                    "SELECT id FROM files WHERE path = ?1 LIMIT 1",
                    [new_file_path.as_str()],
                    |row| row.get::<_, i64>(0),
                )
                .optional()?
            {
                if existing_id != *id {
                    return Err(DatabaseError::DuplicatePath(new_file_path));
                }
            }
            let present = Path::new(&new_file_path).is_file();
            plan.push((
                *id,
                old_file_path.clone(),
                new_file_path,
                present,
                old_missing_at.clone(),
            ));
        }
        let present_count = plan.iter().filter(|entry| entry.3).count();
        let missing_count = plan.len() - present_count;

        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE folders SET path = ?1 WHERE id = ?2",
            params![new_path, folder_id],
        )?;
        for (id, _old_path, new_file_path, present, old_missing_at) in &plan {
            let missing_at = if *present {
                None
            } else {
                old_missing_at.clone().or_else(|| Some(now_iso.clone()))
            };
            tx.execute(
                "UPDATE files SET path = ?1, missing_at = ?2 WHERE id = ?3",
                params![new_file_path, missing_at, id],
            )?;
        }
        if let Some(root_id) = &root_id {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_secs() as i64)
                .unwrap_or(0);
            tx.execute(
                "INSERT INTO root_mappings (root_id, local_path, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(root_id) DO UPDATE SET local_path = excluded.local_path, updated_at = excluded.updated_at",
                params![root_id, new_path, now],
            )?;
        }
        tx.commit()?;

        Ok(RootRemapOutcome {
            folder_id,
            root_id,
            old_path: folder.path,
            new_path: new_path.to_string(),
            files_total: files.len(),
            files_remapped: plan.len(),
            files_present: present_count,
            files_missing: missing_count,
        })
    }

    /// Identity fields for the given file ids. Unknown ids are simply absent.
    pub fn file_asset_identities(
        &self,
        ids: &[i64],
    ) -> Result<HashMap<i64, FileAssetIdentity>, DatabaseError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let placeholders = vec!["?"; ids.len()].join(",");
        let sql = format!(
            "SELECT f.id, f.asset_id, fo.root_id, fo.path, f.content_hash, f.missing_at, f.storage_backend, f.remote_size_bytes
             FROM files f LEFT JOIN folders fo ON fo.id = f.folder_id
             WHERE f.id IN ({placeholders})"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(ids.iter()), |row| {
            Ok((
                row.get::<_, i64>(0)?,
                FileAssetIdentity {
                    asset_id: row.get(1)?,
                    root_id: row.get(2)?,
                    folder_path: row.get(3)?,
                    content_hash: row.get(4)?,
                    missing_at: row.get(5)?,
                    storage_backend: row.get(6)?,
                    remote_size_bytes: row.get(7)?,
                },
            ))
        })?;
        let mut identities = HashMap::new();
        for row in rows {
            let (id, identity) = row?;
            identities.insert(id, identity);
        }
        Ok(identities)
    }

    /// Hash and NSFW state for every file whose path is currently present.
    pub fn list_present_file_hash_states(&self) -> Result<Vec<FileHashState>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, content_hash, is_nsfw FROM files WHERE missing_at IS NULL ORDER BY id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(FileHashState {
                file_id: row.get(0)?,
                content_hash: row.get(1)?,
                is_nsfw: row.get::<_, i64>(2)? != 0,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Insert a folder at an explicit place in the materialized tree.
    ///
    /// `parent_id` records the Eagle nesting an import recreated; Omera keeps
    /// folder addressing path-based, so this never changes how files are
    /// matched to a folder.
    pub fn add_folder_with_parent(
        &self,
        path: &str,
        folder_type: &str,
        parent_id: Option<i64>,
    ) -> Result<Folder, DatabaseError> {
        if let Some(parent) = parent_id {
            if self.find_folder_by_id(parent)?.is_none() {
                return Err(DatabaseError::FolderNotFound(parent));
            }
        }
        self.conn.execute(
            "INSERT INTO folders (path, folder_type, parent_id) VALUES (?1, ?2, ?3)",
            params![path, folder_type, parent_id],
        )?;
        let id = self.conn.last_insert_rowid();
        let folder = self
            .find_folder_by_id(id)?
            .ok_or(DatabaseError::FolderNotFound(id))?;
        self.sync_folder_root_mapping(&folder)?;
        Ok(folder)
    }

    /// Whether this folder applies its tags to items beneath it.
    pub fn set_folder_inherit_tags(&self, id: i64, inherit: bool) -> Result<(), DatabaseError> {
        let affected = self.conn.execute(
            "UPDATE folders SET inherit_tags = ?1 WHERE id = ?2",
            params![if inherit { 1 } else { 0 }, id],
        )?;
        if affected == 0 {
            return Err(DatabaseError::FolderNotFound(id));
        }
        Ok(())
    }

    /// Tags attached to a folder itself.
    pub fn list_folder_tags(&self, folder_id: i64) -> Result<Vec<Tag>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT t.id, t.name, t.color, t.created_at
             FROM tags t JOIN folder_tags ft ON ft.tag_id = t.id
             WHERE ft.folder_id = ?1 ORDER BY t.name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([folder_id], |row| {
            Ok(Tag {
                id: row.get(0)?,
                name: row.get(1)?,
                color: row.get(2)?,
                created_at: row.get(3)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Attach an existing tag to a folder. Idempotent, so a re-run of an
    /// import never duplicates a folder tag.
    pub fn add_folder_tag(&self, folder_id: i64, tag_id: i64) -> Result<(), DatabaseError> {
        if self.find_folder_by_id(folder_id)?.is_none() {
            return Err(DatabaseError::FolderNotFound(folder_id));
        }
        if self.get_tag(tag_id)?.is_none() {
            return Err(DatabaseError::TagNotFound(tag_id));
        }
        self.conn.execute(
            "INSERT OR IGNORE INTO folder_tags (folder_id, tag_id) VALUES (?1, ?2)",
            params![folder_id, tag_id],
        )?;
        Ok(())
    }

    /// Detach a tag from a folder. Directly applied file tags are untouched.
    pub fn remove_folder_tag(&self, folder_id: i64, tag_id: i64) -> Result<(), DatabaseError> {
        self.conn.execute(
            "DELETE FROM folder_tags WHERE folder_id = ?1 AND tag_id = ?2",
            params![folder_id, tag_id],
        )?;
        Ok(())
    }

    /// Effective tag ids for a file under opt-in folder inheritance.
    ///
    /// Returns `(direct, inherited)`. Inheritance applies each tag exactly
    /// once across the whole ancestor chain, so `A/B/C` all inheriting the same
    /// tag still yields one entry for an item in `C`. Direct tags win when a
    /// tag is both applied directly and inherited.
    pub fn file_tag_breakdown(&self, file_id: i64) -> Result<(Vec<Tag>, Vec<Tag>), DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "WITH RECURSIVE chain(id, inherit_tags, parent_id, depth) AS (
                 SELECT f.id, f.inherit_tags, f.parent_id, 0
                 FROM files fi JOIN folders f ON f.id = fi.folder_id
                 WHERE fi.id = ?1
                 UNION ALL
                 SELECT p.id, p.inherit_tags, p.parent_id, chain.depth + 1
                 FROM folders p JOIN chain ON p.id = chain.parent_id
             )
             SELECT t.id, t.name, t.color, t.created_at,
                    (EXISTS(SELECT 1 FROM file_tags rt
                            WHERE rt.file_id = ?1 AND rt.tag_id = t.id)
                     OR EXISTS(SELECT 1 FROM folder_tags ft
                               WHERE ft.folder_id = (
                                   SELECT folder_id FROM files WHERE id = ?1
                               ) AND ft.tag_id = t.id)) AS direct,
                    EXISTS(SELECT 1 FROM folder_tags ft
                           JOIN chain c ON c.id = ft.folder_id
                           WHERE ft.tag_id = t.id AND c.depth > 0 AND c.inherit_tags = 1) AS via_folder
             FROM tags t
             WHERE direct OR via_folder
             ORDER BY t.name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([file_id], |row| {
            let direct: i64 = row.get(4)?;
            Ok((
                Tag {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    color: row.get(2)?,
                    created_at: row.get(3)?,
                },
                direct != 0,
            ))
        })?;
        let mut direct = Vec::new();
        let mut inherited = Vec::new();
        for row in rows {
            let (tag, is_direct) = row?;
            if is_direct {
                direct.push(tag);
            } else {
                inherited.push(tag);
            }
        }
        Ok((direct, inherited))
    }

    /// Effective tag count per tag, including opt-in folder inheritance.
    ///
    /// The count is a bounded aggregation over `file_tags` and `folder_tags`;
    /// it never walks the filesystem.
    pub fn effective_tag_counts(&self) -> Result<HashMap<i64, i64>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT t.id, (
                 SELECT COUNT(*) FROM files fi
                 WHERE fi.missing_at IS NULL AND (EXISTS (
                     SELECT 1 FROM file_tags ft WHERE ft.file_id = fi.id AND ft.tag_id = t.id
                 ) OR EXISTS (
                     WITH RECURSIVE chain(id, inherit_tags, parent_id) AS (
                         SELECT f.id, f.inherit_tags, f.parent_id
                         FROM folders f WHERE f.id = fi.folder_id
                         UNION ALL
                         SELECT p.id, p.inherit_tags, p.parent_id
                         FROM folders p JOIN chain ON p.id = chain.parent_id
                     )
                     SELECT 1 FROM folder_tags ft JOIN chain c ON c.id = ft.folder_id
                     WHERE ft.tag_id = t.id AND (c.id = fi.folder_id OR c.inherit_tags = 1)
                 ))
             ) FROM tags t",
        )?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get(1)?)))?;
        let mut counts = HashMap::new();
        for row in rows {
            let (tag_id, count) = row?;
            counts.insert(tag_id, count);
        }
        Ok(counts)
    }

    /// The folder registered at `path`, if any.
    pub fn find_folder_by_path(&self, path: &str) -> Result<Option<Folder>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, path, added_at, folder_type, source_path, ingest_action, grace_period_hours, auto_harvest, parent_id, inherit_tags
             FROM folders WHERE path = ?1",
        )?;
        let mut rows = stmt.query([path])?;
        match rows.next()? {
            Some(row) => Ok(Some(Self::map_folder(row)?)),
            None => Ok(None),
        }
    }

    /// The folder registered with `id`, if any.
    pub fn find_folder_by_id(&self, id: i64) -> Result<Option<Folder>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, path, added_at, folder_type, source_path, ingest_action, grace_period_hours, auto_harvest, parent_id, inherit_tags
             FROM folders WHERE id = ?1",
        )?;
        let mut rows = stmt.query([id])?;
        match rows.next()? {
            Some(row) => Ok(Some(Self::map_folder(row)?)),
            None => Ok(None),
        }
    }

    /// Decode a `folders` row in the projection order shared by the folder
    /// queries above.
    fn map_folder(row: &rusqlite::Row<'_>) -> rusqlite::Result<Folder> {
        let auto_harvest_int: i32 = row.get(7).unwrap_or(1);
        let inherit_tags_int: i32 = row.get(9).unwrap_or(0);
        Ok(Folder {
            id: row.get(0)?,
            path: row.get(1)?,
            added_at: row.get(2)?,
            folder_type: row.get(3).unwrap_or_else(|_| "link".to_string()),
            source_path: row.get(4).unwrap_or(None),
            ingest_action: row.get(5).unwrap_or(None),
            grace_period_hours: row.get(6).unwrap_or(None),
            auto_harvest: auto_harvest_int != 0,
            parent_id: row.get(8).unwrap_or(None),
            inherit_tags: inherit_tags_int != 0,
        })
    }

    /// Delete a folder, leaving its indexed items unfiled.
    ///
    /// Removing a registered folder never deletes media records: the rows keep
    /// their paths and become Inbox items, matching the user's expectation that
    /// "remove" affects indexing, not the library (`files.folder_id` is
    /// `ON DELETE SET NULL`). Returns the number of items moved to the Inbox.
    ///
    /// Errors with [`DatabaseError::FolderNotFound`] if the id does not exist.
    pub fn remove_folder(&self, id: i64) -> Result<usize, DatabaseError> {
        let unfiled = self.conn.execute(
            "UPDATE files SET folder_id = NULL WHERE folder_id = ?1",
            [id],
        )?;
        let affected = self
            .conn
            .execute("DELETE FROM folders WHERE id = ?1", [id])?;
        if affected == 0 {
            return Err(DatabaseError::FolderNotFound(id));
        }
        Ok(unfiled)
    }

    // --- Capture pairings ---

    /// One row of `capture_pairings`.
    ///
    /// `token_ref` is a credential-store reference; the secret never reaches
    /// SQLite, so a database copy cannot leak a pairing token.
    pub fn list_capture_pairings(&self) -> Result<Vec<CapturePairing>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, token_ref, created_at, revoked_at, last_used_at
             FROM capture_pairings ORDER BY id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(CapturePairing {
                id: row.get(0)?,
                token_ref: row.get(1)?,
                created_at: row.get(2)?,
                revoked_at: row.get(3)?,
                last_used_at: row.get(4)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Record a new pairing, returning its id.
    pub fn create_capture_pairing(&self, token_ref: &str) -> Result<i64, DatabaseError> {
        self.conn.execute(
            "INSERT INTO capture_pairings (token_ref) VALUES (?1)",
            [token_ref],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Revoke a pairing. The row and its `last_used_at` stay for the record.
    pub fn revoke_capture_pairing(&self, id: i64) -> Result<bool, DatabaseError> {
        let affected = self.conn.execute(
            "UPDATE capture_pairings SET revoked_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')
             WHERE id = ?1 AND revoked_at IS NULL",
            [id],
        )?;
        Ok(affected == 1)
    }

    /// Mark a pairing as used, for the "last used" line in Settings.
    pub fn touch_capture_pairing(&self, id: i64) -> Result<(), DatabaseError> {
        self.conn.execute(
            "UPDATE capture_pairings SET last_used_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')
             WHERE id = ?1",
            [id],
        )?;
        Ok(())
    }

    // --- Smart Folders ---

    fn map_smart_folder(row: &rusqlite::Row<'_>) -> rusqlite::Result<SmartFolder> {
        Ok(SmartFolder {
            id: row.get(0)?,
            name: row.get(1)?,
            query: row.get(2)?,
            grammar_version: row.get(3)?,
            sort_field: row.get(4)?,
            sort_direction: row.get(5)?,
            icon: row.get(6)?,
            created_at: row.get(7)?,
            updated_at: row.get(8)?,
        })
    }

    const SMART_FOLDER_PROJECTION: &'static str =
        "id, name, query, grammar_version, sort_field, sort_direction, icon, created_at, updated_at";

    /// Create a Smart Folder. The name is unique; a duplicate is an error the
    /// UI turns into "pick another name" rather than a silent overwrite.
    pub fn create_smart_folder(
        &self,
        name: &str,
        query: &str,
        sort_field: Option<&str>,
        sort_direction: Option<&str>,
        icon: Option<&str>,
    ) -> Result<SmartFolder, DatabaseError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(DatabaseError::BlankSmartFolderName);
        }
        let affected = self.conn.execute(
            "INSERT OR IGNORE INTO smart_folders (name, query, grammar_version, sort_field, sort_direction, icon)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                name,
                query,
                omera_domain::SMART_FOLDER_GRAMMAR_VERSION,
                sort_field,
                sort_direction,
                icon
            ],
        )?;
        if affected == 0 {
            return Err(DatabaseError::DuplicateSmartFolderName(name.to_string()));
        }
        let id = self.conn.last_insert_rowid();
        self.get_smart_folder(id)?
            .ok_or(DatabaseError::SmartFolderNotFound(id))
    }

    /// One Smart Folder by id.
    pub fn get_smart_folder(&self, id: i64) -> Result<Option<SmartFolder>, DatabaseError> {
        let sql = format!(
            "SELECT {} FROM smart_folders WHERE id = ?1",
            Self::SMART_FOLDER_PROJECTION
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let mut rows = stmt.query([id])?;
        match rows.next()? {
            Some(row) => Ok(Some(Self::map_smart_folder(row)?)),
            None => Ok(None),
        }
    }

    /// All Smart Folders in sidebar order.
    pub fn list_smart_folders(&self) -> Result<Vec<SmartFolder>, DatabaseError> {
        let sql = format!(
            "SELECT {} FROM smart_folders ORDER BY name COLLATE NOCASE",
            Self::SMART_FOLDER_PROJECTION
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map([], Self::map_smart_folder)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Replace a Smart Folder's editable fields.
    pub fn update_smart_folder(
        &self,
        id: i64,
        name: &str,
        query: &str,
        sort_field: Option<&str>,
        sort_direction: Option<&str>,
        icon: Option<&str>,
    ) -> Result<SmartFolder, DatabaseError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(DatabaseError::BlankSmartFolderName);
        }
        let affected = self.conn.execute(
            "UPDATE smart_folders
             SET name = ?2, query = ?3, grammar_version = ?4, sort_field = ?5,
                 sort_direction = ?6, icon = ?7,
                 updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')
             WHERE id = ?1",
            params![
                id,
                name,
                query,
                omera_domain::SMART_FOLDER_GRAMMAR_VERSION,
                sort_field,
                sort_direction,
                icon
            ],
        );
        match affected {
            Ok(0) => return Err(DatabaseError::SmartFolderNotFound(id)),
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(error, _))
                if error.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                return Err(DatabaseError::DuplicateSmartFolderName(name.to_string()));
            }
            Err(error) => return Err(error.into()),
        }
        self.get_smart_folder(id)?
            .ok_or(DatabaseError::SmartFolderNotFound(id))
    }

    /// Duplicate a Smart Folder under a new name.
    pub fn duplicate_smart_folder(
        &self,
        id: i64,
        new_name: &str,
    ) -> Result<SmartFolder, DatabaseError> {
        let source = self
            .get_smart_folder(id)?
            .ok_or(DatabaseError::SmartFolderNotFound(id))?;
        self.create_smart_folder(
            new_name,
            &source.query,
            source.sort_field.as_deref(),
            source.sort_direction.as_deref(),
            source.icon.as_deref(),
        )
    }

    /// Delete a Smart Folder. File records are untouched.
    pub fn delete_smart_folder(&self, id: i64) -> Result<(), DatabaseError> {
        let affected = self
            .conn
            .execute("DELETE FROM smart_folders WHERE id = ?1", [id])?;
        if affected == 0 {
            return Err(DatabaseError::SmartFolderNotFound(id));
        }
        Ok(())
    }

    // --- Files ---

    /// Insert or update a file row keyed by its unique path, returning the id.
    ///
    /// `file.metadata` is serialized to JSON and stored in the `metadata`
    /// column; re-upserting the same path keeps a single row and refreshes its
    /// (size, mtime, metadata) — the incremental-scan cache.
    pub fn upsert_file(&self, file: &ImageFile) -> Result<i64, DatabaseError> {
        let metadata = file
            .metadata
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let id = self.conn.query_row(
            UPSERT_FILE_RETURNING_ID_SQL,
            upsert_params!(file, metadata),
            |row| row.get(0),
        )?;
        Ok(id)
    }

    /// Insert or update many files in a single transaction, returning the
    /// number of rows written.
    ///
    /// Prefer this over repeated [`upsert_file`](Self::upsert_file) calls when
    /// inserting in bulk (e.g. a folder scan): one commit per batch instead of
    /// one fsync per file.
    pub fn upsert_files(&self, files: &[ImageFile]) -> Result<u64, DatabaseError> {
        if files.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut count = 0;
        {
            let mut stmt = tx.prepare_cached(UPSERT_FILE_SQL)?;
            for file in files {
                let metadata = file
                    .metadata
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?;
                stmt.execute(upsert_params!(file, metadata))?;
                count += 1;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    /// Mark every file of `folder_id` whose path is not in `seen` as missing.
    ///
    /// Used at the end of a scan for files that disappeared from disk. Rows
    /// are retained (with all curation) and only get `missing_at` set once.
    /// `seen` is passed as a JSON array and matched with SQLite's `json_each`,
    /// so any number of paths works without dynamic SQL.
    pub fn mark_files_missing_not_in(
        &self,
        folder_id: i64,
        seen: &[String],
        missing_at: &str,
    ) -> Result<u64, DatabaseError> {
        let seen_json = serde_json::to_string(seen)?;
        let affected = self.conn.execute(
            "UPDATE files
             SET missing_at = ?3
             WHERE folder_id = ?1
               AND missing_at IS NULL
               AND path NOT IN (SELECT value FROM json_each(?2))",
            params![folder_id, seen_json, missing_at],
        )?;
        Ok(affected as u64)
    }

    /// Mark a bounded set of file paths belonging to one folder as missing.
    pub fn mark_files_missing_by_paths(
        &self,
        folder_id: i64,
        paths: &[String],
        missing_at: &str,
    ) -> Result<u64, DatabaseError> {
        if paths.is_empty() {
            return Ok(0);
        }
        let paths_json = serde_json::to_string(paths)?;
        let affected = self.conn.execute(
            "UPDATE files
             SET missing_at = ?3
             WHERE folder_id = ?1
               AND missing_at IS NULL
               AND path IN (SELECT value FROM json_each(?2))",
            params![folder_id, paths_json, missing_at],
        )?;
        Ok(affected as u64)
    }

    /// Mark one path as missing regardless of its folder.
    pub fn mark_file_missing_by_path(
        &self,
        path: &str,
        missing_at: &str,
    ) -> Result<u64, DatabaseError> {
        let affected = self.conn.execute(
            "UPDATE files SET missing_at = ?2 WHERE path = ?1 AND missing_at IS NULL",
            params![path, missing_at],
        )?;
        Ok(affected as u64)
    }

    /// Mark rows at or below a directory path as missing without relying on
    /// SQL wildcard escaping. The caller supplies the native path separator.
    pub fn mark_files_missing_under_path(
        &self,
        folder_id: i64,
        directory: &str,
        separator: char,
        missing_at: &str,
    ) -> Result<u64, DatabaseError> {
        let prefix = format!("{}{}", directory.trim_end_matches(['/', '\\']), separator);
        let affected = self.conn.execute(
            "UPDATE files
             SET missing_at = ?4
             WHERE folder_id = ?1
               AND missing_at IS NULL
               AND (path = ?2 OR substr(path, 1, length(?3)) = ?3)",
            params![folder_id, directory, prefix, missing_at],
        )?;
        Ok(affected as u64)
    }

    /// Mark one file row as missing by id (e.g. after it was moved to trash).
    pub fn mark_file_missing_by_id(&self, id: i64, missing_at: &str) -> Result<(), DatabaseError> {
        self.conn.execute(
            "UPDATE files SET missing_at = ?2 WHERE id = ?1 AND missing_at IS NULL",
            params![id, missing_at],
        )?;
        Ok(())
    }

    /// Clear the missing marker for a row whose path is present again.
    pub fn clear_file_missing(&self, id: i64) -> Result<bool, DatabaseError> {
        let affected = self.conn.execute(
            "UPDATE files SET missing_at = NULL WHERE id = ?1 AND missing_at IS NOT NULL",
            [id],
        )?;
        Ok(affected > 0)
    }

    /// Mark every row in a folder missing (e.g. the whole root is unreachable).
    pub fn mark_folder_files_missing(
        &self,
        folder_id: i64,
        missing_at: &str,
    ) -> Result<u64, DatabaseError> {
        let affected = self.conn.execute(
            "UPDATE files SET missing_at = ?2 WHERE folder_id = ?1 AND missing_at IS NULL",
            params![folder_id, missing_at],
        )?;
        Ok(affected as u64)
    }

    /// Permanently remove one missing row and everything that cascades from
    /// it (tags, album links, stack membership, embeddings). Only allowed for
    /// rows already marked missing; present media is never removed by this.
    pub fn remove_missing_file(&self, id: i64) -> Result<bool, DatabaseError> {
        let affected = self.conn.execute(
            "DELETE FROM files WHERE id = ?1 AND missing_at IS NOT NULL",
            [id],
        )?;
        Ok(affected > 0)
    }

    /// Permanently remove a bounded set of missing rows in one transaction.
    /// Returns how many missing rows were removed; present ids are ignored.
    pub fn remove_missing_files(&self, ids: &[i64]) -> Result<usize, DatabaseError> {
        if ids.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut count = 0;
        {
            let mut stmt =
                tx.prepare_cached("DELETE FROM files WHERE id = ?1 AND missing_at IS NOT NULL")?;
            for &id in ids {
                count += stmt.execute([id])?;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    /// Re-point a missing row to a new path on disk and clear the marker,
    /// keeping its id, rating, tags, albums, stack membership and notes.
    ///
    /// Fails when the target path is already indexed by another row, when
    /// the row is not missing, or when the row does not exist.
    pub fn relink_missing_file(
        &self,
        id: i64,
        new_path: &str,
        size_bytes: u64,
        modified_at: i64,
    ) -> Result<(), DatabaseError> {
        if let Some(existing) = self.get_file_by_path(new_path)? {
            if existing.id != Some(id) {
                return Err(DatabaseError::DuplicatePath(new_path.to_string()));
            }
        }
        let affected = self.conn.execute(
            "UPDATE files SET path = ?1, size_bytes = ?2, modified_at = ?3, missing_at = NULL
             WHERE id = ?4 AND missing_at IS NOT NULL",
            params![new_path, size_bytes as i64, modified_at, id],
        )?;
        if affected == 0 {
            return Err(DatabaseError::FileNotFound(id));
        }
        Ok(())
    }

    /// Number of rows currently marked missing.
    pub fn count_missing_files(&self) -> Result<i64, DatabaseError> {
        let count = self.conn.query_row(
            "SELECT COUNT(*) FROM files WHERE missing_at IS NOT NULL",
            [],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    /// Page of missing rows, newest disappearance first, with full metadata.
    pub fn list_missing_files_page(
        &self,
        limit: usize,
        offset: usize,
    ) -> Result<FilePage, DatabaseError> {
        let criteria = SearchCriteria {
            missing_only: Some(true),
            limit: Some(limit),
            offset: Some(offset),
            ..Default::default()
        };
        self.search_files_page_with_metadata(&criteria, "metadata")
    }

    /// Helper to deserialize an image file row.
    fn map_row(row: &rusqlite::Row<'_>) -> Result<ImageFile, DatabaseError> {
        let id: i64 = row.get(0)?;
        let folder_id: Option<i64> = row.get(1)?;
        let path: String = row.get(2)?;
        let container_id: String = row.get(3)?;
        let size_bytes: i64 = row.get(4)?;
        let modified_at: i64 = row.get(5)?;
        let metadata: Option<String> = row.get(6)?;
        let rating: Option<i64> = row.get(7)?;
        let aesthetic_score: Option<f64> = row.get(8)?;
        let motion_score: Option<f64> = row.get(9).unwrap_or(None);
        let is_favorite: i64 = row.get(10).unwrap_or(0);
        let is_nsfw: i64 = row.get(11).unwrap_or(0);
        let stack_id: Option<String> = row.get(12).unwrap_or(None);
        let stack_order: i64 = row.get(13).unwrap_or(0);
        let notes: Option<String> = row.get(14).unwrap_or(None);
        let source_url: Option<String> = row.get(15).unwrap_or(None);
        let content_hash: Option<String> = row.get(16).unwrap_or(None);
        let source_title: Option<String> = row.get(17).unwrap_or(None);
        let captured_at: Option<String> = row.get(18).unwrap_or(None);
        let capture_channel: Option<String> = row.get(19).unwrap_or(None);
        let missing_at: Option<String> = row.get(20).unwrap_or(None);

        let container = Container::from_id(&container_id)
            .ok_or_else(|| DatabaseError::UnknownContainer(container_id))?;
        let metadata = metadata
            .map(|json| serde_json::from_str::<ExtractedMetadata>(&json))
            .transpose()?;

        Ok(ImageFile {
            id: Some(id),
            folder_id,
            path,
            size_bytes: size_bytes as u64,
            modified_at,
            container,
            metadata,
            rating: rating.map(|r| r as u8),
            aesthetic_score,
            motion_score,
            is_favorite: is_favorite != 0,
            is_nsfw: is_nsfw != 0,
            stack_id,
            stack_order: stack_order as i32,
            notes,
            source_url,
            content_hash,
            source_title,
            captured_at,
            capture_channel,
            missing_at,
        })
    }

    /// Query files with optional folder filtering and multi-criteria sorting.
    pub fn query_files(
        &self,
        folder_id: Option<i64>,
        sort: FileSortField,
        direction: SortDirection,
    ) -> Result<Vec<ImageFile>, DatabaseError> {
        let criteria = SearchCriteria {
            folder_id,
            sort: Some(sort),
            direction: Some(direction),
            ..Default::default()
        };
        self.search_files(&criteria)
    }

    /// Retrieve a file by its file path.
    pub fn get_file_by_path(&self, path: &str) -> Result<Option<ImageFile>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, folder_id, path, container, size_bytes, modified_at, metadata, rating, aesthetic_score, motion_score, is_favorite, is_nsfw, stack_id, stack_order, notes, source_url, content_hash, source_title, captured_at, capture_channel, missing_at
             FROM files WHERE path = ?1 AND missing_at IS NULL LIMIT 1",
        )?;
        let mut rows = stmt.query_and_then([path], Self::map_row)?;
        match rows.next() {
            Some(r) => Ok(Some(r?)),
            None => Ok(None),
        }
    }

    /// Retrieve a file by its file path, including rows marked missing.
    pub fn get_file_by_path_including_missing(
        &self,
        path: &str,
    ) -> Result<Option<ImageFile>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, folder_id, path, container, size_bytes, modified_at, metadata, rating, aesthetic_score, motion_score, is_favorite, is_nsfw, stack_id, stack_order, notes, source_url, content_hash, source_title, captured_at, capture_channel, missing_at
             FROM files WHERE path = ?1 LIMIT 1",
        )?;
        let mut rows = stmt.query_and_then([path], Self::map_row)?;
        match rows.next() {
            Some(r) => Ok(Some(r?)),
            None => Ok(None),
        }
    }

    /// Every file row in the library, including missing and unfiled rows, for
    /// cross-device manifests.
    pub fn list_all_files(&self) -> Result<Vec<ImageFile>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, folder_id, path, container, size_bytes, modified_at, metadata, rating, aesthetic_score, motion_score, is_favorite, is_nsfw, stack_id, stack_order, notes, source_url, content_hash, source_title, captured_at, capture_channel, missing_at
             FROM files ORDER BY id",
        )?;
        let rows = stmt.query_and_then([], Self::map_row)?;
        rows.collect::<Result<Vec<_>, _>>()
    }

    /// Retrieve a file by its database row ID.
    pub fn get_file_by_id(&self, id: i64) -> Result<Option<ImageFile>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, folder_id, path, container, size_bytes, modified_at, metadata, rating, aesthetic_score, motion_score, is_favorite, is_nsfw, stack_id, stack_order, notes, source_url, content_hash, source_title, captured_at, capture_channel, missing_at
             FROM files WHERE id = ?1 LIMIT 1",
        )?;
        let mut rows = stmt.query_and_then([id], Self::map_row)?;
        match rows.next() {
            Some(r) => Ok(Some(r?)),
            None => Ok(None),
        }
    }

    /// Retrieve a file by its persistent cross-device asset id.
    pub fn get_file_by_asset_id(&self, asset_id: &str) -> Result<Option<ImageFile>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, folder_id, path, container, size_bytes, modified_at, metadata, rating, aesthetic_score, motion_score, is_favorite, is_nsfw, stack_id, stack_order, notes, source_url, content_hash, source_title, captured_at, capture_channel, missing_at
             FROM files WHERE asset_id = ?1 LIMIT 1",
        )?;
        let mut rows = stmt.query_and_then([asset_id], Self::map_row)?;
        match rows.next() {
            Some(r) => Ok(Some(r?)),
            None => Ok(None),
        }
    }

    /// Replace a file's stored metadata JSON (external generation record import).
    ///
    /// `metadata` is serialized as-is; `is_nsfw` optionally updates the NSFW
    /// flag derived from the merged metadata. All other curation is untouched.
    pub fn set_file_metadata(
        &self,
        file_id: i64,
        metadata: Option<&ExtractedMetadata>,
        is_nsfw: Option<bool>,
    ) -> Result<(), DatabaseError> {
        let metadata_json = metadata.map(serde_json::to_string).transpose()?;
        let affected = if let Some(is_nsfw) = is_nsfw {
            self.conn.execute(
                "UPDATE files SET metadata = ?1, is_nsfw = ?2 WHERE id = ?3",
                params![metadata_json, is_nsfw as i64, file_id],
            )?
        } else {
            self.conn.execute(
                "UPDATE files SET metadata = ?1 WHERE id = ?2",
                params![metadata_json, file_id],
            )?
        };
        if affected == 0 {
            return Err(DatabaseError::FileNotFound(file_id));
        }
        Ok(())
    }

    /// Update or append prompt metadata for an image file.
    /// If `allow_override` is false and an existing prompt is already non-empty,
    /// returns `Ok(false)` without modifying the prompt.
    /// Returns `Ok(true)` if prompt was updated.
    pub fn update_file_prompt(
        &self,
        file_id: i64,
        prompt: &str,
        append: bool,
        allow_override: bool,
    ) -> Result<bool, DatabaseError> {
        let file = match self.get_file_by_id(file_id)? {
            Some(f) => f,
            None => return Err(DatabaseError::FileNotFound(file_id)),
        };

        let mut meta = file.metadata.unwrap_or_default();
        let target_prompt = if let Some(ref existing) = meta.prompt {
            let trimmed = existing.trim();
            if !trimmed.is_empty() {
                if !allow_override {
                    return Ok(false);
                }
                if append {
                    format!("{trimmed}, {prompt}")
                } else {
                    prompt.to_string()
                }
            } else {
                prompt.to_string()
            }
        } else {
            prompt.to_string()
        };

        meta.prompt = Some(target_prompt);
        let meta_json = serde_json::to_string(&meta)?;

        self.conn.execute(
            "UPDATE files SET metadata = ?1 WHERE id = ?2",
            params![meta_json, file_id],
        )?;
        Ok(true)
    }

    /// Update file path and folder_id when a file is moved.
    pub fn move_file_record(
        &self,
        old_path: &str,
        new_path: &str,
        new_folder_id: i64,
    ) -> Result<(), DatabaseError> {
        let affected = self.conn.execute(
            "UPDATE files SET path = ?1, folder_id = ?2, missing_at = NULL WHERE path = ?3",
            params![new_path, new_folder_id, old_path],
        )?;
        if affected == 0 {
            return Err(DatabaseError::FileNotFound(0));
        }
        Ok(())
    }

    /// Update a file's path, container format, size and modified_at timestamp (e.g. after in-place transformation)
    /// while retaining its row ID and existing ratings, flags, tags, and album relationships.
    pub fn update_file_transformed(
        &self,
        file_id: i64,
        new_path: &str,
        container: &str,
        size_bytes: u64,
        modified_at: i64,
    ) -> Result<(), DatabaseError> {
        let affected = self.conn.execute(
            "UPDATE files SET path = ?1, container = ?2, size_bytes = ?3, modified_at = ?4, missing_at = NULL WHERE id = ?5",
            params![new_path, container, size_bytes as i64, modified_at, file_id],
        )?;
        if affected == 0 {
            return Err(DatabaseError::FileNotFound(file_id));
        }
        Ok(())
    }

    /// Atomically replace derivative facts and policy-filtered metadata while
    /// retaining the file identity and all user curation/relationships.
    pub fn update_file_transformed_with_metadata(
        &self,
        file_id: i64,
        derivative: &ImageFile,
    ) -> Result<(), DatabaseError> {
        let metadata = derivative
            .metadata
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let affected = self.conn.execute(
            "UPDATE files SET path = ?1, container = ?2, size_bytes = ?3, modified_at = ?4,
             metadata = ?5, missing_at = NULL WHERE id = ?6",
            params![
                derivative.path,
                derivative.container.id(),
                derivative.size_bytes as i64,
                derivative.modified_at,
                metadata,
                file_id
            ],
        )?;
        if affected == 0 {
            return Err(DatabaseError::FileNotFound(file_id));
        }
        Ok(())
    }

    /// The first item already stored with this content hash.
    ///
    /// Used by paste, drop and capture to offer "reuse the existing item"
    /// instead of storing a second copy. The hash is indexed, so this is a
    /// point lookup rather than a scan.
    pub fn find_file_by_content_hash(
        &self,
        hash: &str,
    ) -> Result<Option<ImageFile>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, folder_id, path, container, size_bytes, modified_at, metadata, rating, aesthetic_score, motion_score, is_favorite, is_nsfw, stack_id, stack_order, notes, source_url, content_hash, source_title, captured_at, capture_channel, missing_at
             FROM files WHERE content_hash = ?1 AND missing_at IS NULL LIMIT 1",
        )?;
        let mut rows = stmt.query_and_then([hash], Self::map_row)?;
        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }

    /// Record (or clear) the stored content hash for one file.
    pub fn set_file_content_hash(
        &self,
        file_id: i64,
        hash: Option<&str>,
    ) -> Result<(), DatabaseError> {
        self.conn.execute(
            "UPDATE files SET content_hash = ?1 WHERE id = ?2",
            params![hash, file_id],
        )?;
        Ok(())
    }

    /// Replace a file's persistent asset id (cross-device manifest merge).
    pub fn set_file_asset_id(&self, file_id: i64, asset_id: &str) -> Result<(), DatabaseError> {
        let affected = self.conn.execute(
            "UPDATE files SET asset_id = ?1 WHERE id = ?2",
            params![asset_id, file_id],
        )?;
        if affected == 0 {
            return Err(DatabaseError::FileNotFound(file_id));
        }
        Ok(())
    }

    /// Mark an indexed file as an undownloaded Git LFS pointer.
    pub fn mark_file_git_lfs_by_path(
        &self,
        path: &str,
        remote_size_bytes: i64,
    ) -> Result<bool, DatabaseError> {
        let affected = self.conn.execute(
            "UPDATE files SET storage_backend = 'git_lfs', remote_size_bytes = ?2 WHERE path = ?1",
            params![path, remote_size_bytes],
        )?;
        Ok(affected > 0)
    }

    /// Drop recorded Git LFS pointer state after a local file was observed.
    pub fn mark_file_local_storage(&self, file_id: i64) -> Result<(), DatabaseError> {
        self.conn.execute(
            "UPDATE files SET storage_backend = 'local', remote_size_bytes = NULL WHERE id = ?1",
            [file_id],
        )?;
        Ok(())
    }

    /// Update a file row after an explicit Git LFS fetch materialized its bytes.
    #[allow(clippy::too_many_arguments)]
    pub fn update_file_after_fetch(
        &self,
        file_id: i64,
        container: Container,
        size_bytes: u64,
        modified_at: i64,
        metadata: Option<&ExtractedMetadata>,
        is_nsfw: bool,
        content_hash: Option<&str>,
    ) -> Result<(), DatabaseError> {
        let metadata_json = metadata.map(serde_json::to_string).transpose()?;
        let affected = self.conn.execute(
            "UPDATE files
             SET container = ?2, size_bytes = ?3, modified_at = ?4, metadata = ?5,
                 is_nsfw = ?6, content_hash = coalesce(?7, content_hash),
                 storage_backend = 'local', remote_size_bytes = NULL, missing_at = NULL
             WHERE id = ?1",
            params![
                file_id,
                container.id(),
                size_bytes as i64,
                modified_at,
                metadata_json,
                is_nsfw as i64,
                content_hash,
            ],
        )?;
        if affected == 0 {
            return Err(DatabaseError::FileNotFound(file_id));
        }
        Ok(())
    }

    /// Ids of files that have no stored content hash yet.
    ///
    /// Backfill is lazy: the caller asks for a bounded page and hashes on its
    /// own thread, so startup never scans the library.
    pub fn list_files_without_content_hash(
        &self,
        after_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<(i64, String)>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, path FROM files
             WHERE content_hash IS NULL AND missing_at IS NULL AND id > ?1
             ORDER BY id ASC LIMIT ?2",
        )?;
        let rows = stmt.query_map(
            rusqlite::params![after_id.unwrap_or(0), limit as i64],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// File an item into a folder without touching the file on disk.
    ///
    /// This is the Inbox triage operation: only `folder_id` changes, so no copy
    /// is made and the path stays exactly where it was. Returns whether a row
    /// matched.
    pub fn file_into_folder(&self, file_id: i64, folder_id: i64) -> Result<bool, DatabaseError> {
        if self.find_folder_by_id(folder_id)?.is_none() {
            return Err(DatabaseError::FolderNotFound(folder_id));
        }
        let affected = self.conn.execute(
            "UPDATE files SET folder_id = ?1 WHERE id = ?2",
            params![folder_id, file_id],
        )?;
        Ok(affected == 1)
    }

    /// Publish only if the source row still matches the snapshot used by the codec.
    /// Returns false for a changed/deleted source. Curation columns stay untouched.
    pub fn update_file_transformed_if_current(
        &self,
        file_id: i64,
        source: &ImageFile,
        derivative: &ImageFile,
    ) -> Result<bool, DatabaseError> {
        let metadata = derivative
            .metadata
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let affected = self.conn.execute(
            "UPDATE files SET path = ?1, container = ?2, size_bytes = ?3, modified_at = ?4,
             metadata = ?5, missing_at = NULL WHERE id = ?6 AND path = ?7 AND folder_id = ?8
             AND size_bytes = ?9 AND modified_at = ?10 AND missing_at IS NULL",
            params![
                derivative.path,
                derivative.container.id(),
                derivative.size_bytes as i64,
                derivative.modified_at,
                metadata,
                file_id,
                source.path,
                source.folder_id,
                source.size_bytes as i64,
                source.modified_at
            ],
        )?;
        Ok(affected == 1)
    }

    /// Mark a file record as missing by path (e.g. after trashing).
    ///
    /// Kept under the historical name for callers outside the storage crate;
    /// rows are retained so ratings, tags, albums and notes survive until the
    /// user explicitly removes them from the missing-media album.
    pub fn delete_file_by_path(&self, path: &str) -> Result<(), DatabaseError> {
        self.mark_file_missing_by_path(path, &utc_now_iso8601())?;
        Ok(())
    }

    /// Mark file rows at or below a directory path as missing without relying
    /// on SQL wildcard escaping. The caller supplies the native path separator.
    pub fn delete_files_under_path(
        &self,
        folder_id: i64,
        directory: &str,
        separator: char,
    ) -> Result<u64, DatabaseError> {
        self.mark_files_missing_under_path(folder_id, directory, separator, &utc_now_iso8601())
    }

    /// Mark a file record as missing by id (e.g. after moving to trash).
    pub fn delete_file_by_id(&self, id: i64) -> Result<(), DatabaseError> {
        self.mark_file_missing_by_id(id, &utc_now_iso8601())
    }

    /// Search files matching various criteria (text, parameters, ratings, folders, sorting, pagination).
    pub fn search_files(&self, criteria: &SearchCriteria) -> Result<Vec<ImageFile>, DatabaseError> {
        Ok(self.search_files_page(criteria)?.items)
    }

    /// Search a bounded page while returning the exact filtered row count in
    /// the same SQLite query. `COUNT(*) OVER()` avoids a second filter pass and
    /// does not materialize the complete result set.
    pub fn search_files_page(&self, criteria: &SearchCriteria) -> Result<FilePage, DatabaseError> {
        self.search_files_page_with_metadata(criteria, "metadata")
    }

    /// Search a gallery page while excluding raw metadata payloads that the
    /// list UI never renders. Filtering still evaluates the complete stored
    /// metadata before this result projection is applied.
    pub fn search_gallery_files_page(
        &self,
        criteria: &SearchCriteria,
    ) -> Result<FilePage, DatabaseError> {
        self.search_files_page_with_metadata(
            criteria,
            "CASE WHEN metadata IS NULL THEN NULL ELSE json_set(metadata, '$.parameters', NULL, '$.raw', NULL) END",
        )
    }

    /// Search a keyset cursor paginated page with full metadata.
    pub fn search_files_cursor_page(
        &self,
        criteria: &SearchCriteria,
    ) -> Result<CursorFilePage, DatabaseError> {
        self.search_files_cursor_page_with_metadata(criteria, "metadata")
    }

    /// Search a keyset cursor paginated gallery page while excluding raw metadata
    /// payloads that the list UI never renders.
    pub fn search_gallery_files_cursor_page(
        &self,
        criteria: &SearchCriteria,
    ) -> Result<CursorFilePage, DatabaseError> {
        self.search_files_cursor_page_with_metadata(
            criteria,
            "CASE WHEN metadata IS NULL THEN NULL ELSE json_set(metadata, '$.parameters', NULL, '$.raw', NULL) END",
        )
    }

    fn build_search_filter_conditions(
        criteria: &SearchCriteria,
    ) -> (Vec<String>, Vec<rusqlite::types::Value>) {
        let mut conditions = Vec::new();
        let mut params = Vec::new();

        if criteria.missing_only == Some(true) {
            conditions.push(MISSING_VISIBLE_SQL.to_string());
        } else {
            conditions.push(PRESENT_VISIBLE_SQL.to_string());
        }

        if let Some(fid) = criteria.folder_id {
            conditions.push("folder_id = ?".to_string());
            params.push(rusqlite::types::Value::Integer(fid));
        }

        if criteria.unfiled == Some(true) {
            conditions.push("folder_id IS NULL".to_string());
        }

        if let Some(paths) = criteria.folder_paths.as_ref().filter(|p| !p.is_empty()) {
            // An item matches when its folder's registered path is one of the
            // requested roots or sits beneath one. Expressed as a subquery over
            // `folders` so it stays index-friendly for large libraries.
            let mut clauses = Vec::new();
            for path in paths {
                let normalized = path.trim_end_matches(['/', '\\']);
                let slash = normalized.replace('\\', "/");
                let backslash = normalized.replace('/', "\\");
                for pattern in [
                    slash.clone(),
                    format!("{slash}/%"),
                    backslash.clone(),
                    format!("{backslash}\\%"),
                ] {
                    let needs_like = pattern.contains('%');
                    if needs_like {
                        clauses.push("f.path LIKE ?");
                    } else {
                        clauses.push("f.path = ?");
                    }
                    params.push(rusqlite::types::Value::Text(pattern));
                }
            }
            conditions.push(format!(
                "folder_id IN (SELECT f.id FROM folders f WHERE {})",
                clauses.join(" OR ")
            ));
        }

        if let Some(name) = criteria
            .tag_name
            .as_ref()
            .map(|n| n.trim())
            .filter(|n| !n.is_empty())
        {
            // Direct file tags plus opt-in folder inheritance: the same
            // effective-tag rule `file_tag_breakdown` reports, expressed as one
            // predicate so a folder tag filters exactly what the sidebar counts.
            conditions.push(
                "id IN (SELECT file_id FROM file_tags WHERE tag_id IN \
                 (SELECT id FROM tags WHERE name = ? COLLATE NOCASE)) \
                 OR folder_id IN ( \
                     WITH RECURSIVE chain(id, inherit_tags, parent_id) AS ( \
                         SELECT f.id, f.inherit_tags, f.parent_id \
                         FROM folders f WHERE f.id = files.folder_id \
                         UNION ALL \
                         SELECT p.id, p.inherit_tags, p.parent_id \
                         FROM folders p JOIN chain c ON p.id = c.parent_id \
                     ) \
                     SELECT ft.folder_id FROM folder_tags ft JOIN chain c ON c.id = ft.folder_id \
                     WHERE ft.tag_id IN (SELECT id FROM tags WHERE name = ? COLLATE NOCASE) \
                       AND (c.id = files.folder_id OR c.inherit_tags = 1) \
                 )"
                .to_string(),
            );
            params.push(rusqlite::types::Value::Text(name.to_string()));
            params.push(rusqlite::types::Value::Text(name.to_string()));
        }

        if let Some(folder_path) = &criteria.folder_path {
            let normalized = folder_path.trim_end_matches(['/', '\\']);
            let norm_slash = normalized.replace('\\', "/");
            let norm_backslash = normalized.replace('/', "\\");
            let is_recursive = criteria.recursive.unwrap_or(true);
            if is_recursive {
                conditions.push("(path = ? OR path = ? OR path LIKE ? OR path LIKE ?)".to_string());
                params.push(rusqlite::types::Value::Text(norm_slash.clone()));
                params.push(rusqlite::types::Value::Text(norm_backslash.clone()));
                params.push(rusqlite::types::Value::Text(format!("{norm_slash}/%")));
                params.push(rusqlite::types::Value::Text(format!("{norm_backslash}\\%")));
            } else {
                conditions.push(
                    "((path LIKE ? AND path NOT LIKE ?) OR (path LIKE ? AND path NOT LIKE ?))"
                        .to_string(),
                );
                params.push(rusqlite::types::Value::Text(format!("{norm_slash}/%")));
                params.push(rusqlite::types::Value::Text(format!("{norm_slash}/%/%")));
                params.push(rusqlite::types::Value::Text(format!("{norm_backslash}\\%")));
                params.push(rusqlite::types::Value::Text(format!(
                    "{norm_backslash}\\%\\%"
                )));
            }
        }

        if let Some(stack_id) = &criteria.stack_id {
            conditions.push("stack_id = ?".to_string());
            params.push(rusqlite::types::Value::Text(stack_id.clone()));
        }

        if let Some(text) = &criteria.text {
            let pattern = format!("%{}%", text);
            conditions.push(
                "(path LIKE ? OR json_extract(metadata, '$.prompt') LIKE ? OR json_extract(metadata, '$.negative_prompt') LIKE ? OR json_extract(metadata, '$.model_name') LIKE ?)".to_string(),
            );
            params.push(rusqlite::types::Value::Text(pattern.clone()));
            params.push(rusqlite::types::Value::Text(pattern.clone()));
            params.push(rusqlite::types::Value::Text(pattern.clone()));
            params.push(rusqlite::types::Value::Text(pattern));
        }

        if let Some(prompt) = &criteria.prompt {
            conditions.push("json_extract(metadata, '$.prompt') LIKE ?".to_string());
            params.push(rusqlite::types::Value::Text(format!("%{}%", prompt)));
        }

        if let Some(negative_prompt) = &criteria.negative_prompt {
            conditions.push("json_extract(metadata, '$.negative_prompt') LIKE ?".to_string());
            params.push(rusqlite::types::Value::Text(format!(
                "%{}%",
                negative_prompt
            )));
        }

        if let Some(model_name) = &criteria.model_name {
            conditions.push("json_extract(metadata, '$.model_name') LIKE ?".to_string());
            params.push(rusqlite::types::Value::Text(format!("%{}%", model_name)));
        }

        if let Some(model_hash) = &criteria.model_hash {
            conditions.push("json_extract(metadata, '$.model_hash') LIKE ?".to_string());
            params.push(rusqlite::types::Value::Text(format!("%{}%", model_hash)));
        }

        if let Some(sampler) = &criteria.sampler {
            conditions.push("json_extract(metadata, '$.sampler') LIKE ?".to_string());
            params.push(rusqlite::types::Value::Text(format!("%{}%", sampler)));
        }

        if let Some(min_steps) = criteria.min_steps {
            conditions.push("CAST(json_extract(metadata, '$.steps') AS INTEGER) >= ?".to_string());
            params.push(rusqlite::types::Value::Integer(min_steps as i64));
        }

        if let Some(max_steps) = criteria.max_steps {
            conditions.push("CAST(json_extract(metadata, '$.steps') AS INTEGER) <= ?".to_string());
            params.push(rusqlite::types::Value::Integer(max_steps as i64));
        }

        if let Some(min_cfg) = criteria.min_cfg {
            conditions.push("CAST(json_extract(metadata, '$.cfg_scale') AS REAL) >= ?".to_string());
            params.push(rusqlite::types::Value::Real(min_cfg));
        }

        if let Some(max_cfg) = criteria.max_cfg {
            conditions.push("CAST(json_extract(metadata, '$.cfg_scale') AS REAL) <= ?".to_string());
            params.push(rusqlite::types::Value::Real(max_cfg));
        }

        if let Some(min_rating) = criteria.min_rating {
            conditions.push("rating >= ?".to_string());
            params.push(rusqlite::types::Value::Integer(min_rating as i64));
        }

        if let Some(max_rating) = criteria.max_rating {
            conditions.push("rating <= ?".to_string());
            params.push(rusqlite::types::Value::Integer(max_rating as i64));
        }

        if let Some(min_aesthetic) = criteria.min_aesthetic {
            conditions.push("aesthetic_score >= ?".to_string());
            params.push(rusqlite::types::Value::Real(min_aesthetic));
        }

        if let Some(max_aesthetic) = criteria.max_aesthetic {
            conditions.push("aesthetic_score <= ?".to_string());
            params.push(rusqlite::types::Value::Real(max_aesthetic));
        }

        if let Some(fav) = criteria.is_favorite {
            conditions.push("is_favorite = ?".to_string());
            params.push(rusqlite::types::Value::Integer(if fav { 1 } else { 0 }));
        }

        if let Some(nsfw) = criteria.is_nsfw {
            conditions.push("is_nsfw = ?".to_string());
            params.push(rusqlite::types::Value::Integer(if nsfw { 1 } else { 0 }));
        }

        if let Some(aid) = criteria.album_id {
            conditions
                .push("id IN (SELECT file_id FROM album_files WHERE album_id = ?)".to_string());
            params.push(rusqlite::types::Value::Integer(aid));
        }

        if let Some(tid) = criteria.tag_id {
            conditions.push("id IN (SELECT file_id FROM file_tags WHERE tag_id = ?)".to_string());
            params.push(rusqlite::types::Value::Integer(tid));
        }

        // IP character taxonomy filters: exact case-insensitive dimension matches
        // against the asset-keyed `file_taxonomy` row.
        for (dimension, value) in [
            ("character", criteria.character.as_deref()),
            ("costume", criteria.costume.as_deref()),
            ("expression", criteria.expression.as_deref()),
            ("action", criteria.action.as_deref()),
            ("style", criteria.style.as_deref()),
        ] {
            if let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) {
                conditions.push(format!(
                    "asset_id IN (SELECT asset_id FROM file_taxonomy WHERE {dimension} = ? COLLATE NOCASE)"
                ));
                params.push(rusqlite::types::Value::Text(value.to_string()));
            }
        }

        if let Some(media_type) = &criteria.media_type {
            match media_type.to_lowercase().as_str() {
                "video" | "videos" => {
                    conditions.push("container IN ('mp4', 'webm')".to_string());
                }
                "image" | "images" => {
                    conditions.push("container IN ('png', 'jpg', 'webp')".to_string());
                }
                _ => {}
            }
        }

        if let Some(min_dur) = criteria.min_duration {
            conditions.push(
                "CAST(json_extract(metadata, '$.duration_seconds') AS REAL) >= ?".to_string(),
            );
            params.push(rusqlite::types::Value::Real(min_dur));
        }

        if let Some(max_dur) = criteria.max_duration {
            conditions.push(
                "CAST(json_extract(metadata, '$.duration_seconds') AS REAL) <= ?".to_string(),
            );
            params.push(rusqlite::types::Value::Real(max_dur));
        }

        if let Some(min_fps) = criteria.min_fps {
            conditions.push("CAST(json_extract(metadata, '$.fps') AS REAL) >= ?".to_string());
            params.push(rusqlite::types::Value::Real(min_fps));
        }

        if let Some(max_fps) = criteria.max_fps {
            conditions.push("CAST(json_extract(metadata, '$.fps') AS REAL) <= ?".to_string());
            params.push(rusqlite::types::Value::Real(max_fps));
        }

        if let Some(min_width) = criteria.min_width {
            conditions.push("CAST(json_extract(metadata, '$.width') AS INTEGER) >= ?".to_string());
            params.push(rusqlite::types::Value::Integer(i64::from(min_width)));
        }

        if let Some(max_width) = criteria.max_width {
            conditions.push("CAST(json_extract(metadata, '$.width') AS INTEGER) <= ?".to_string());
            params.push(rusqlite::types::Value::Integer(i64::from(max_width)));
        }

        if let Some(min_height) = criteria.min_height {
            conditions.push("CAST(json_extract(metadata, '$.height') AS INTEGER) >= ?".to_string());
            params.push(rusqlite::types::Value::Integer(i64::from(min_height)));
        }

        if let Some(max_height) = criteria.max_height {
            conditions.push("CAST(json_extract(metadata, '$.height') AS INTEGER) <= ?".to_string());
            params.push(rusqlite::types::Value::Integer(i64::from(max_height)));
        }

        // Codec identifiers are normalized to lowercase by the video parsers, but
        // sidecars and older records may carry other spellings, so compare on the
        // folded value rather than requiring the caller to match the stored case.
        if let Some(codec) = &criteria.video_codec {
            conditions
                .push("LOWER(json_extract(metadata, '$.video_codec')) = LOWER(?)".to_string());
            params.push(rusqlite::types::Value::Text(codec.clone()));
        }

        // Motion is a real column, not a metadata field, so these are plain
        // comparisons against the index. An unscored clip holds NULL, which no
        // comparison satisfies: it drops out of a motion filter instead of being
        // counted as motionless.
        if let Some(min_motion) = criteria.min_motion {
            conditions.push("motion_score >= ?".to_string());
            params.push(rusqlite::types::Value::Real(min_motion));
        }

        if let Some(max_motion) = criteria.max_motion {
            conditions.push("motion_score <= ?".to_string());
            params.push(rusqlite::types::Value::Real(max_motion));
        }

        (conditions, params)
    }

    fn build_search_filter(criteria: &SearchCriteria) -> (String, Vec<rusqlite::types::Value>) {
        let (conditions, params) = Self::build_search_filter_conditions(criteria);
        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conditions.join(" AND "))
        };
        (where_clause, params)
    }

    fn search_files_page_with_metadata(
        &self,
        criteria: &SearchCriteria,
        metadata_projection: &str,
    ) -> Result<FilePage, DatabaseError> {
        let (where_clause, mut params) = Self::build_search_filter(criteria);

        let sort = criteria.sort.unwrap_or(FileSortField::ModifiedAt);
        let direction = criteria.direction.unwrap_or(SortDirection::Desc);
        let order_clause = match (sort, direction) {
            (FileSortField::ModifiedAt, SortDirection::Asc) => "modified_at ASC, id ASC",
            (FileSortField::ModifiedAt, SortDirection::Desc) => "modified_at DESC, id DESC",
            (FileSortField::Path, SortDirection::Asc) => "path ASC",
            (FileSortField::Path, SortDirection::Desc) => "path DESC",
            (FileSortField::SizeBytes, SortDirection::Asc) => "size_bytes ASC, id ASC",
            (FileSortField::SizeBytes, SortDirection::Desc) => "size_bytes DESC, id DESC",
            (FileSortField::Rating, SortDirection::Asc) => {
                "rating ASC NULLS LAST, modified_at DESC, id DESC"
            }
            (FileSortField::Rating, SortDirection::Desc) => {
                "rating DESC NULLS LAST, modified_at DESC, id DESC"
            }
            (FileSortField::AestheticScore, SortDirection::Asc) => {
                "aesthetic_score ASC NULLS LAST, modified_at DESC, id DESC"
            }
            (FileSortField::AestheticScore, SortDirection::Desc) => {
                "aesthetic_score DESC NULLS LAST, modified_at DESC, id DESC"
            }
            (FileSortField::MissingAt, SortDirection::Asc) => "missing_at ASC, id ASC",
            (FileSortField::MissingAt, SortDirection::Desc) => "missing_at DESC, id DESC",
        };

        let limit_clause = match (criteria.limit, criteria.offset) {
            (Some(limit), Some(offset)) => {
                params.push(rusqlite::types::Value::Integer(limit as i64));
                params.push(rusqlite::types::Value::Integer(offset as i64));
                " LIMIT ? OFFSET ?"
            }
            (Some(limit), None) => {
                params.push(rusqlite::types::Value::Integer(limit as i64));
                " LIMIT ?"
            }
            (None, Some(offset)) => {
                params.push(rusqlite::types::Value::Integer(offset as i64));
                " LIMIT -1 OFFSET ?"
            }
            (None, None) => "",
        };

        let sql = format!(
            "SELECT id, folder_id, path, container, size_bytes, modified_at, {metadata_projection} AS metadata, rating, aesthetic_score, motion_score, is_favorite, is_nsfw, stack_id, stack_order, notes, source_url, content_hash, source_title, captured_at, capture_channel, missing_at, COUNT(*) OVER() AS total_count
             FROM files{where_clause} ORDER BY {order_clause}{limit_clause}"
        );

        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(&params))?;
        let mut files = Vec::new();
        let mut total = 0usize;
        while let Some(row) = rows.next()? {
            if files.is_empty() {
                total = row.get::<_, i64>(TOTAL_COUNT_COLUMN)? as usize;
            }
            files.push(Self::map_row(row)?);
        }
        let offset = criteria.offset.unwrap_or(0);
        let has_more = offset.saturating_add(files.len()) < total;
        Ok(FilePage {
            items: files,
            total,
            offset,
            has_more,
        })
    }

    fn search_files_cursor_page_with_metadata(
        &self,
        criteria: &SearchCriteria,
        metadata_projection: &str,
    ) -> Result<CursorFilePage, DatabaseError> {
        let (mut conditions, mut params) = Self::build_search_filter_conditions(criteria);
        let sort = criteria.sort.unwrap_or(FileSortField::ModifiedAt);
        let direction = criteria.direction.unwrap_or(SortDirection::Desc);

        if let Some(cursor) = &criteria.cursor {
            let cursor_cond = match (sort, direction) {
                (FileSortField::ModifiedAt, SortDirection::Desc) => {
                    let cursor_mtime: i64 = cursor.sort_value.parse().unwrap_or(0);
                    params.push(rusqlite::types::Value::Integer(cursor_mtime));
                    params.push(rusqlite::types::Value::Integer(cursor_mtime));
                    params.push(rusqlite::types::Value::Integer(cursor.id));
                    "(modified_at < ? OR (modified_at = ? AND id < ?))".to_string()
                }
                (FileSortField::ModifiedAt, SortDirection::Asc) => {
                    let cursor_mtime: i64 = cursor.sort_value.parse().unwrap_or(0);
                    params.push(rusqlite::types::Value::Integer(cursor_mtime));
                    params.push(rusqlite::types::Value::Integer(cursor_mtime));
                    params.push(rusqlite::types::Value::Integer(cursor.id));
                    "(modified_at > ? OR (modified_at = ? AND id > ?))".to_string()
                }
                (FileSortField::SizeBytes, SortDirection::Desc) => {
                    let cursor_size: i64 = cursor.sort_value.parse().unwrap_or(0);
                    params.push(rusqlite::types::Value::Integer(cursor_size));
                    params.push(rusqlite::types::Value::Integer(cursor_size));
                    params.push(rusqlite::types::Value::Integer(cursor.id));
                    "(size_bytes < ? OR (size_bytes = ? AND id < ?))".to_string()
                }
                (FileSortField::SizeBytes, SortDirection::Asc) => {
                    let cursor_size: i64 = cursor.sort_value.parse().unwrap_or(0);
                    params.push(rusqlite::types::Value::Integer(cursor_size));
                    params.push(rusqlite::types::Value::Integer(cursor_size));
                    params.push(rusqlite::types::Value::Integer(cursor.id));
                    "(size_bytes > ? OR (size_bytes = ? AND id > ?))".to_string()
                }
                (FileSortField::Path, SortDirection::Desc) => {
                    params.push(rusqlite::types::Value::Text(cursor.sort_value.clone()));
                    params.push(rusqlite::types::Value::Text(cursor.sort_value.clone()));
                    params.push(rusqlite::types::Value::Integer(cursor.id));
                    "(path < ? OR (path = ? AND id < ?))".to_string()
                }
                (FileSortField::Path, SortDirection::Asc) => {
                    params.push(rusqlite::types::Value::Text(cursor.sort_value.clone()));
                    params.push(rusqlite::types::Value::Text(cursor.sort_value.clone()));
                    params.push(rusqlite::types::Value::Integer(cursor.id));
                    "(path > ? OR (path = ? AND id > ?))".to_string()
                }
                (FileSortField::Rating, SortDirection::Desc) => {
                    if let Ok(r) = cursor.sort_value.parse::<i64>() {
                        params.push(rusqlite::types::Value::Integer(r));
                        params.push(rusqlite::types::Value::Integer(r));
                        params.push(rusqlite::types::Value::Integer(cursor.id));
                        "((rating < ? AND rating IS NOT NULL) OR (rating = ? AND id < ?) OR rating IS NULL)".to_string()
                    } else {
                        params.push(rusqlite::types::Value::Integer(cursor.id));
                        "(rating IS NULL AND id < ?)".to_string()
                    }
                }
                (FileSortField::Rating, SortDirection::Asc) => {
                    if let Ok(r) = cursor.sort_value.parse::<i64>() {
                        params.push(rusqlite::types::Value::Integer(r));
                        params.push(rusqlite::types::Value::Integer(r));
                        params.push(rusqlite::types::Value::Integer(cursor.id));
                        "((rating > ? AND rating IS NOT NULL) OR (rating = ? AND id > ?) OR rating IS NULL)".to_string()
                    } else {
                        params.push(rusqlite::types::Value::Integer(cursor.id));
                        "(rating IS NULL AND id > ?)".to_string()
                    }
                }
                (FileSortField::AestheticScore, SortDirection::Desc) => {
                    if let Ok(s) = cursor.sort_value.parse::<f64>() {
                        params.push(rusqlite::types::Value::Real(s));
                        params.push(rusqlite::types::Value::Real(s));
                        params.push(rusqlite::types::Value::Integer(cursor.id));
                        "((aesthetic_score < ? AND aesthetic_score IS NOT NULL) OR (aesthetic_score = ? AND id < ?) OR aesthetic_score IS NULL)".to_string()
                    } else {
                        params.push(rusqlite::types::Value::Integer(cursor.id));
                        "(aesthetic_score IS NULL AND id < ?)".to_string()
                    }
                }
                (FileSortField::AestheticScore, SortDirection::Asc) => {
                    if let Ok(s) = cursor.sort_value.parse::<f64>() {
                        params.push(rusqlite::types::Value::Real(s));
                        params.push(rusqlite::types::Value::Real(s));
                        params.push(rusqlite::types::Value::Integer(cursor.id));
                        "((aesthetic_score > ? AND aesthetic_score IS NOT NULL) OR (aesthetic_score = ? AND id > ?) OR aesthetic_score IS NULL)".to_string()
                    } else {
                        params.push(rusqlite::types::Value::Integer(cursor.id));
                        "(aesthetic_score IS NULL AND id > ?)".to_string()
                    }
                }
                (FileSortField::MissingAt, SortDirection::Desc) => {
                    params.push(rusqlite::types::Value::Text(cursor.sort_value.clone()));
                    params.push(rusqlite::types::Value::Text(cursor.sort_value.clone()));
                    params.push(rusqlite::types::Value::Integer(cursor.id));
                    "(missing_at < ? OR (missing_at = ? AND id < ?))".to_string()
                }
                (FileSortField::MissingAt, SortDirection::Asc) => {
                    params.push(rusqlite::types::Value::Text(cursor.sort_value.clone()));
                    params.push(rusqlite::types::Value::Text(cursor.sort_value.clone()));
                    params.push(rusqlite::types::Value::Integer(cursor.id));
                    "(missing_at > ? OR (missing_at = ? AND id > ?))".to_string()
                }
            };
            conditions.push(cursor_cond);
        }

        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conditions.join(" AND "))
        };

        let order_clause = match (sort, direction) {
            (FileSortField::ModifiedAt, SortDirection::Asc) => "modified_at ASC, id ASC",
            (FileSortField::ModifiedAt, SortDirection::Desc) => "modified_at DESC, id DESC",
            (FileSortField::Path, SortDirection::Asc) => "path ASC, id ASC",
            (FileSortField::Path, SortDirection::Desc) => "path DESC, id DESC",
            (FileSortField::SizeBytes, SortDirection::Asc) => "size_bytes ASC, id ASC",
            (FileSortField::SizeBytes, SortDirection::Desc) => "size_bytes DESC, id DESC",
            (FileSortField::Rating, SortDirection::Asc) => "rating ASC NULLS LAST, id ASC",
            (FileSortField::Rating, SortDirection::Desc) => "rating DESC NULLS LAST, id DESC",
            (FileSortField::AestheticScore, SortDirection::Asc) => {
                "aesthetic_score ASC NULLS LAST, id ASC"
            }
            (FileSortField::AestheticScore, SortDirection::Desc) => {
                "aesthetic_score DESC NULLS LAST, id DESC"
            }
            (FileSortField::MissingAt, SortDirection::Asc) => "missing_at ASC, id ASC",
            (FileSortField::MissingAt, SortDirection::Desc) => "missing_at DESC, id DESC",
        };

        let page_limit = criteria.limit.unwrap_or(50).max(1);
        let fetch_limit = page_limit + 1;
        params.push(rusqlite::types::Value::Integer(fetch_limit as i64));

        let total_projection = if criteria.cursor.is_none() {
            "COUNT(*) OVER()"
        } else {
            "0"
        };

        let sql = format!(
            "SELECT id, folder_id, path, container, size_bytes, modified_at, {metadata_projection} AS metadata, rating, aesthetic_score, motion_score, is_favorite, is_nsfw, stack_id, stack_order, notes, source_url, content_hash, source_title, captured_at, capture_channel, missing_at, {total_projection} AS total_count
             FROM files{where_clause} ORDER BY {order_clause} LIMIT ?"
        );

        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(&params))?;
        let mut files = Vec::new();
        let mut total = None;

        while let Some(row) = rows.next()? {
            if files.is_empty() && criteria.cursor.is_none() {
                total = Some(row.get::<_, i64>(TOTAL_COUNT_COLUMN)? as usize);
            }
            files.push(Self::map_row(row)?);
        }

        if criteria.cursor.is_none() && files.is_empty() {
            total = Some(0);
        }

        let has_more = files.len() > page_limit;
        if has_more {
            files.truncate(page_limit);
        }

        let next_cursor = if has_more {
            files.last().map(|f| PageCursor {
                sort_value: match sort {
                    FileSortField::ModifiedAt => f.modified_at.to_string(),
                    FileSortField::SizeBytes => f.size_bytes.to_string(),
                    FileSortField::Path => f.path.clone(),
                    FileSortField::Rating => f.rating.map(|r| r.to_string()).unwrap_or_default(),
                    FileSortField::AestheticScore => {
                        f.aesthetic_score.map(|s| s.to_string()).unwrap_or_default()
                    }
                    FileSortField::MissingAt => f.missing_at.clone().unwrap_or_default(),
                },
                id: f.id.unwrap_or(0),
            })
        } else {
            None
        };

        let prev_cursor = criteria.cursor.clone();

        Ok(CursorFilePage {
            items: files,
            next_cursor,
            prev_cursor,
            has_more,
            total: total.unwrap_or(0),
        })
    }

    /// List distinct non-empty model names present in indexed metadata.
    pub fn list_distinct_models(&self) -> Result<Vec<String>, DatabaseError> {
        let sql = "SELECT DISTINCT json_extract(metadata, '$.model_name') AS model
                   FROM files
                   WHERE missing_at IS NULL
                     AND json_extract(metadata, '$.model_name') IS NOT NULL
                     AND json_extract(metadata, '$.model_name') != ''
                   ORDER BY model ASC";
        let mut stmt = self.conn.prepare_cached(sql)?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut models = Vec::new();
        for model in rows {
            models.push(model?);
        }
        Ok(models)
    }

    /// List distinct non-empty sampler names present in indexed metadata.
    pub fn list_distinct_samplers(&self) -> Result<Vec<String>, DatabaseError> {
        let sql = "SELECT DISTINCT json_extract(metadata, '$.sampler') AS sampler
                   FROM files
                   WHERE missing_at IS NULL
                     AND json_extract(metadata, '$.sampler') IS NOT NULL
                     AND json_extract(metadata, '$.sampler') != ''
                   ORDER BY sampler ASC";
        let mut stmt = self.conn.prepare_cached(sql)?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut samplers = Vec::new();
        for sampler in rows {
            samplers.push(sampler?);
        }
        Ok(samplers)
    }

    /// Files of a folder, ordered by path, with `metadata` deserialized.
    pub fn list_files(&self, folder_id: i64) -> Result<Vec<ImageFile>, DatabaseError> {
        self.query_files(Some(folder_id), FileSortField::Path, SortDirection::Asc)
    }

    /// Update user rating (1–10, or None to clear) for an image file.
    pub fn set_file_rating(&self, file_id: i64, rating: Option<u8>) -> Result<(), DatabaseError> {
        if let Some(r) = rating {
            if !(1..=10).contains(&r) {
                return Err(DatabaseError::InvalidRating(r));
            }
        }
        let affected = self.conn.execute(
            "UPDATE files SET rating = ?1 WHERE id = ?2",
            params![rating.map(|r| r as i64), file_id],
        )?;
        if affected == 0 {
            return Err(DatabaseError::FileNotFound(file_id));
        }
        Ok(())
    }

    /// Update user rating (1–10, or None to clear) for multiple image files in a single transaction.
    pub fn set_files_rating(
        &self,
        file_ids: &[i64],
        rating: Option<u8>,
    ) -> Result<usize, DatabaseError> {
        if let Some(r) = rating {
            if !(1..=10).contains(&r) {
                return Err(DatabaseError::InvalidRating(r));
            }
        }
        if file_ids.is_empty() {
            return Ok(0);
        }

        let tx = self.conn.unchecked_transaction()?;
        let mut count = 0;
        {
            let mut stmt = tx.prepare_cached("UPDATE files SET rating = ?1 WHERE id = ?2")?;
            let r_val = rating.map(|r| r as i64);
            for &id in file_ids {
                count += stmt.execute(params![r_val, id])?;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    /// Update user rating with Optimistic Concurrency Control (OCC) and automatic change log journaling.
    pub fn set_file_rating_occ(
        &self,
        file_id: i64,
        rating: Option<u8>,
        expected_version: Option<i64>,
        client_id: &str,
    ) -> Result<MutationResult, DatabaseError> {
        if let Some(r) = rating {
            if !(1..=10).contains(&r) {
                return Err(DatabaseError::InvalidRating(r));
            }
        }

        // Check if file exists and get current version
        let mut check_stmt = self
            .conn
            .prepare("SELECT version FROM files WHERE id = ?1")?;
        let current_version: Option<i64> = check_stmt
            .query_row([file_id], |row| row.get(0))
            .optional()?;
        let current_version = match current_version {
            Some(v) => v,
            None => return Err(DatabaseError::FileNotFound(file_id)),
        };

        // If expected_version is specified and differs, detect conflict immediately
        if let Some(exp) = expected_version {
            if exp != current_version {
                return Ok(MutationResult {
                    success: false,
                    current_version,
                    rows_affected: 0,
                    conflict_detected: true,
                });
            }
        }

        let new_version = current_version + 1;
        let affected = self.conn.execute(
            "UPDATE files SET rating = ?1, version = ?2 WHERE id = ?3 AND version = ?4",
            params![
                rating.map(|r| r as i64),
                new_version,
                file_id,
                current_version
            ],
        )?;

        if affected == 0 {
            // Mid-air collision right during execution
            let latest_version: i64 = self
                .conn
                .query_row(
                    "SELECT version FROM files WHERE id = ?1",
                    [file_id],
                    |row| row.get(0),
                )
                .unwrap_or(current_version);

            return Ok(MutationResult {
                success: false,
                current_version: latest_version,
                rows_affected: 0,
                conflict_detected: true,
            });
        }

        // Record to change_log
        let payload = serde_json::json!({ "rating": rating, "version": new_version }).to_string();
        let _ = self.record_change("file.rated", file_id, None, client_id, Some(&payload));

        Ok(MutationResult {
            success: true,
            current_version: new_version,
            rows_affected: 1,
            conflict_detected: false,
        })
    }

    /// Number of indexed files in a folder.
    pub fn count_files(&self, folder_id: i64) -> Result<i64, DatabaseError> {
        let count = self.conn.query_row(
            "SELECT COUNT(*) FROM files WHERE folder_id = ?1 AND missing_at IS NULL",
            [folder_id],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    /// Number of indexed files in a folder under a specific directory path (recursively).
    pub fn count_files_under_path(
        &self,
        folder_id: i64,
        dir_path: &str,
    ) -> Result<i64, DatabaseError> {
        let normalized = dir_path.trim_end_matches(['/', '\\']);
        let norm_slash = normalized.replace('\\', "/");
        let norm_backslash = normalized.replace('/', "\\");
        let p_slash = format!("{norm_slash}/%");
        let p_backslash = format!("{norm_backslash}\\%");
        let count = self.conn.query_row(
            "SELECT COUNT(*) FROM files WHERE folder_id = ?1 AND missing_at IS NULL AND (path = ?2 OR path = ?3 OR path LIKE ?4 OR path LIKE ?5)",
            params![folder_id, norm_slash, norm_backslash, p_slash, p_backslash],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    /// Total number of indexed files across all folders.
    pub fn count_all_files(&self) -> Result<i64, DatabaseError> {
        let count = self.conn.query_row(
            "SELECT COUNT(*) FROM files WHERE missing_at IS NULL",
            [],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    /// Number of unfiled items: the Inbox count.
    ///
    /// One bounded aggregation over the `folder_id` index, never a walk.
    pub fn count_unfiled(&self) -> Result<i64, DatabaseError> {
        let (count,): (i64,) = self.conn.query_row(
            "SELECT COUNT(*) FROM files WHERE folder_id IS NULL AND missing_at IS NULL",
            [],
            |row| Ok((row.get(0)?,)),
        )?;
        Ok(count)
    }

    /// Return summary library counts (total, favorites, nsfw) in a single fast query.
    pub fn get_library_summary_counts(&self) -> Result<(i64, i64, i64), DatabaseError> {
        let (total, favorites, nsfw) = self.conn.query_row(
            "SELECT 
                COUNT(*), 
                COALESCE(SUM(CASE WHEN is_favorite = 1 THEN 1 ELSE 0 END), 0), 
                COALESCE(SUM(CASE WHEN is_nsfw = 1 THEN 1 ELSE 0 END), 0) 
             FROM files WHERE missing_at IS NULL",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        Ok((total, favorites, nsfw))
    }

    /// Counts of indexed files per folder.
    pub fn get_folder_file_counts(&self) -> Result<HashMap<i64, i64>, DatabaseError> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT folder_id, COUNT(*) FROM files WHERE folder_id IS NOT NULL AND missing_at IS NULL GROUP BY folder_id")?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?;
        let mut counts = HashMap::new();
        for row in rows {
            let (folder_id, count) = row?;
            counts.insert(folder_id, count);
        }
        Ok(counts)
    }

    // --- Albums ---

    /// Map an `albums` row including the optional system-album marker.
    fn map_album(row: &rusqlite::Row<'_>) -> rusqlite::Result<Album> {
        Ok(Album {
            id: row.get(0)?,
            name: row.get(1)?,
            description: row.get(2)?,
            created_at: row.get(3)?,
            system_kind: row.get(4)?,
        })
    }

    /// The reserved system album for `kind`, creating it if the migration did
    /// not (in-memory fixtures and partially upgraded databases).
    pub fn ensure_system_album(&self, kind: &str) -> Result<Album, DatabaseError> {
        if let Some(album) = self.get_system_album(kind)? {
            return Ok(album);
        }
        self.conn.execute(
            "INSERT OR IGNORE INTO albums (name, description, system_kind) VALUES (?1, NULL, ?2)",
            params![format!("__omera_{kind}_media__"), kind],
        )?;
        self.get_system_album(kind)?
            .ok_or_else(|| DatabaseError::AlbumNotFound(0))
    }

    /// The system album for `kind`, if present.
    pub fn get_system_album(&self, kind: &str) -> Result<Option<Album>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, name, description, created_at, system_kind
             FROM albums WHERE system_kind = ?1 LIMIT 1",
        )?;
        let mut rows = stmt.query_and_then([kind], Self::map_album)?;
        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }

    /// Create a new user album with a unique name.
    pub fn create_album(
        &self,
        name: &str,
        description: Option<&str>,
    ) -> Result<Album, DatabaseError> {
        self.conn.execute(
            "INSERT INTO albums (name, description) VALUES (?1, ?2)",
            params![name.trim(), description.map(|d| d.trim())],
        )?;
        let id = self.conn.last_insert_rowid();
        self.get_album(id)?
            .ok_or_else(|| DatabaseError::AlbumNotFound(id))
    }

    /// Retrieve an album by its ID.
    pub fn get_album(&self, id: i64) -> Result<Option<Album>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, name, description, created_at, system_kind FROM albums WHERE id = ?1",
        )?;
        let mut rows = stmt.query_and_then([id], Self::map_album)?;
        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }

    /// List user albums ordered by name. Reserved system albums are returned
    /// by [`get_system_album`](Self::get_system_album) instead.
    pub fn list_albums(&self) -> Result<Vec<Album>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, name, description, created_at, system_kind
             FROM albums WHERE system_kind IS NULL ORDER BY name ASC",
        )?;
        let rows = stmt.query_and_then([], Self::map_album)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Rename a user album.
    pub fn rename_album(&self, id: i64, new_name: &str) -> Result<(), DatabaseError> {
        let album = self
            .get_album(id)?
            .ok_or(DatabaseError::AlbumNotFound(id))?;
        if album.system_kind.is_some() {
            return Err(DatabaseError::SystemAlbumReadOnly(id));
        }
        self.conn.execute(
            "UPDATE albums SET name = ?1 WHERE id = ?2",
            params![new_name.trim(), id],
        )?;
        Ok(())
    }

    /// Delete a user album (associated entries in album_files cascade).
    pub fn delete_album(&self, id: i64) -> Result<(), DatabaseError> {
        let album = self
            .get_album(id)?
            .ok_or(DatabaseError::AlbumNotFound(id))?;
        if album.system_kind.is_some() {
            return Err(DatabaseError::SystemAlbumReadOnly(id));
        }
        self.conn
            .execute("DELETE FROM albums WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Add a single present file to a user album.
    pub fn add_file_to_album(&self, album_id: i64, file_id: i64) -> Result<(), DatabaseError> {
        self.add_files_to_album(album_id, &[file_id]).map(|_| ())
    }

    /// Add multiple present files to a user album in a single transaction.
    ///
    /// Missing rows are not hand-filed: they live in the reserved missing
    /// album until the path returns or the user removes them.
    pub fn add_files_to_album(
        &self,
        album_id: i64,
        file_ids: &[i64],
    ) -> Result<usize, DatabaseError> {
        let album = self
            .get_album(album_id)?
            .ok_or(DatabaseError::AlbumNotFound(album_id))?;
        if album.system_kind.is_some() {
            return Err(DatabaseError::SystemAlbumReadOnly(album_id));
        }
        if file_ids.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut count = 0;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR IGNORE INTO album_files (album_id, file_id)
                 SELECT ?1, ?2 WHERE EXISTS (
                     SELECT 1 FROM files WHERE id = ?2 AND missing_at IS NULL
                 )",
            )?;
            for &fid in file_ids {
                count += stmt.execute(params![album_id, fid])?;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    /// Remove a file from a user album.
    pub fn remove_file_from_album(&self, album_id: i64, file_id: i64) -> Result<(), DatabaseError> {
        self.remove_files_from_album(album_id, &[file_id])?;
        Ok(())
    }

    /// Remove multiple files from a user album in a single transaction.
    pub fn remove_files_from_album(
        &self,
        album_id: i64,
        file_ids: &[i64],
    ) -> Result<usize, DatabaseError> {
        let album = self
            .get_album(album_id)?
            .ok_or(DatabaseError::AlbumNotFound(album_id))?;
        if album.system_kind.is_some() {
            return Err(DatabaseError::SystemAlbumReadOnly(album_id));
        }
        if file_ids.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut count = 0;
        {
            let mut stmt =
                tx.prepare_cached("DELETE FROM album_files WHERE album_id = ?1 AND file_id = ?2")?;
            for &fid in file_ids {
                count += stmt.execute(params![album_id, fid])?;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    /// Count how many files are in an album. The reserved missing album counts
    /// missing rows instead of `album_files` members.
    pub fn count_album_files(&self, album_id: i64) -> Result<i64, DatabaseError> {
        if self.is_system_album(album_id, SYSTEM_ALBUM_MISSING)? {
            return self.count_missing_files();
        }
        let count = self.conn.query_row(
            "SELECT COUNT(*) FROM album_files af
             JOIN files f ON f.id = af.file_id
             WHERE af.album_id = ?1 AND f.missing_at IS NULL",
            [album_id],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    fn is_system_album(&self, album_id: i64, kind: &str) -> Result<bool, DatabaseError> {
        let stored: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT system_kind FROM albums WHERE id = ?1",
                [album_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(matches!(stored, Some(Some(value)) if value == kind))
    }

    /// Return file counts grouped by album ID in one aggregated query, plus
    /// the reserved missing album's count when it exists.
    pub fn album_counts(&self) -> Result<HashMap<i64, i64>, DatabaseError> {
        let mut stmt = self.conn.prepare(
            "SELECT a.id,
                    CASE WHEN a.system_kind = ?1 THEN
                        (SELECT COUNT(*) FROM files WHERE missing_at IS NOT NULL)
                    ELSE
                        (SELECT COUNT(*) FROM album_files af JOIN files f ON f.id = af.file_id
                         WHERE af.album_id = a.id AND f.missing_at IS NULL)
                    END
             FROM albums a",
        )?;
        let counts = stmt
            .query_map([SYSTEM_ALBUM_MISSING], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<HashMap<_, _>, _>>()?;
        Ok(counts)
    }

    /// List the files of an album. The reserved missing album lists missing
    /// rows; user albums list only present members.
    pub fn list_album_files(&self, album_id: i64) -> Result<Vec<ImageFile>, DatabaseError> {
        if self.is_system_album(album_id, SYSTEM_ALBUM_MISSING)? {
            let criteria = SearchCriteria {
                missing_only: Some(true),
                sort: Some(FileSortField::MissingAt),
                direction: Some(SortDirection::Desc),
                ..Default::default()
            };
            return self.search_files(&criteria);
        }
        let criteria = SearchCriteria {
            album_id: Some(album_id),
            ..Default::default()
        };
        self.search_files(&criteria)
    }

    // --- Tags ---

    /// Create a new tag with an optional color code.
    pub fn create_tag(&self, name: &str, color: Option<&str>) -> Result<Tag, DatabaseError> {
        self.conn.execute(
            "INSERT INTO tags (name, color) VALUES (?1, ?2)",
            params![name.trim(), color.map(|c| c.trim())],
        )?;
        let id = self.conn.last_insert_rowid();
        self.get_tag(id)?
            .ok_or_else(|| DatabaseError::TagNotFound(id))
    }

    /// Retrieve a tag by its ID.
    pub fn get_tag(&self, id: i64) -> Result<Option<Tag>, DatabaseError> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT id, name, color, created_at FROM tags WHERE id = ?1")?;
        let mut rows = stmt.query_map([id], |row| {
            Ok(Tag {
                id: row.get(0)?,
                name: row.get(1)?,
                color: row.get(2)?,
                created_at: row.get(3)?,
            })
        })?;
        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }

    /// Retrieve a tag by its name (case-insensitive).
    pub fn get_tag_by_name(&self, name: &str) -> Result<Option<Tag>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, name, color, created_at FROM tags WHERE LOWER(name) = LOWER(?1)",
        )?;
        let mut rows = stmt.query_map([name.trim()], |row| {
            Ok(Tag {
                id: row.get(0)?,
                name: row.get(1)?,
                color: row.get(2)?,
                created_at: row.get(3)?,
            })
        })?;
        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }

    /// Retrieve an existing tag by name or create it if not present.
    pub fn get_or_create_tag(&self, name: &str, color: Option<&str>) -> Result<Tag, DatabaseError> {
        let trimmed = name.trim();
        if let Some(existing) = self.get_tag_by_name(trimmed)? {
            return Ok(existing);
        }
        self.create_tag(trimmed, color)
    }

    /// Set or clear a tag's color without renaming it.
    pub fn set_tag_color(&self, id: i64, color: Option<&str>) -> Result<(), DatabaseError> {
        let affected = self.conn.execute(
            "UPDATE tags SET color = ?1 WHERE id = ?2",
            params![color, id],
        )?;
        if affected == 0 {
            return Err(DatabaseError::TagNotFound(id));
        }
        Ok(())
    }

    /// Set an album's description without renaming it.
    pub fn set_album_description(
        &self,
        id: i64,
        description: Option<&str>,
    ) -> Result<(), DatabaseError> {
        let album = self
            .get_album(id)?
            .ok_or(DatabaseError::AlbumNotFound(id))?;
        if album.system_kind.is_some() {
            return Err(DatabaseError::SystemAlbumReadOnly(id));
        }
        self.conn.execute(
            "UPDATE albums SET description = ?1 WHERE id = ?2",
            params![description, id],
        )?;
        Ok(())
    }

    /// Album ids that contain each given file, ordered by album id. The
    /// reserved system albums are excluded.
    pub fn album_ids_for_files(
        &self,
        file_ids: &[i64],
    ) -> Result<HashMap<i64, Vec<i64>>, DatabaseError> {
        let mut memberships: HashMap<i64, Vec<i64>> = HashMap::new();
        for chunk in file_ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT af.file_id, af.album_id FROM album_files af
                 JOIN albums a ON a.id = af.album_id
                 WHERE a.system_kind IS NULL AND af.file_id IN ({placeholders})
                 ORDER BY af.file_id, af.album_id"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (file_id, album_id) = row?;
                memberships.entry(file_id).or_default().push(album_id);
            }
        }
        Ok(memberships)
    }

    /// Tag ids attached directly to each given file, ordered by tag id.
    pub fn tag_ids_for_files(
        &self,
        file_ids: &[i64],
    ) -> Result<HashMap<i64, Vec<i64>>, DatabaseError> {
        let mut memberships: HashMap<i64, Vec<i64>> = HashMap::new();
        for chunk in file_ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT file_id, tag_id FROM file_tags WHERE file_id IN ({placeholders})
                 ORDER BY file_id, tag_id"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (file_id, tag_id) = row?;
                memberships.entry(file_id).or_default().push(tag_id);
            }
        }
        Ok(memberships)
    }

    /// List all tags ordered by name.
    pub fn list_tags(&self) -> Result<Vec<Tag>, DatabaseError> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT id, name, color, created_at FROM tags ORDER BY name ASC")?;
        let rows = stmt.query_map([], |row| {
            Ok(Tag {
                id: row.get(0)?,
                name: row.get(1)?,
                color: row.get(2)?,
                created_at: row.get(3)?,
            })
        })?;
        let mut tags = Vec::new();
        for tag in rows {
            tags.push(tag?);
        }
        Ok(tags)
    }

    /// Delete a tag (associated entries in file_tags are automatically deleted via CASCADE).
    pub fn delete_tag(&self, id: i64) -> Result<(), DatabaseError> {
        let affected = self.conn.execute("DELETE FROM tags WHERE id = ?1", [id])?;
        if affected == 0 {
            return Err(DatabaseError::TagNotFound(id));
        }
        Ok(())
    }

    /// Attach a tag to a file.
    pub fn tag_file(&self, file_id: i64, tag_id: i64) -> Result<(), DatabaseError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO file_tags (file_id, tag_id) VALUES (?1, ?2)",
            params![file_id, tag_id],
        )?;
        Ok(())
    }

    /// Attach a tag to multiple files in a single transaction.
    pub fn tag_files(&self, file_ids: &[i64], tag_id: i64) -> Result<usize, DatabaseError> {
        if file_ids.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut count = 0;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR IGNORE INTO file_tags (file_id, tag_id) VALUES (?1, ?2)",
            )?;
            for &fid in file_ids {
                count += stmt.execute(params![fid, tag_id])?;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    /// Remove a tag from a file.
    pub fn untag_file(&self, file_id: i64, tag_id: i64) -> Result<(), DatabaseError> {
        self.conn.execute(
            "DELETE FROM file_tags WHERE file_id = ?1 AND tag_id = ?2",
            params![file_id, tag_id],
        )?;
        Ok(())
    }

    /// Remove a tag from multiple files in a single transaction.
    pub fn untag_files(&self, file_ids: &[i64], tag_id: i64) -> Result<usize, DatabaseError> {
        if file_ids.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut count = 0;
        {
            let mut stmt =
                tx.prepare_cached("DELETE FROM file_tags WHERE file_id = ?1 AND tag_id = ?2")?;
            for &fid in file_ids {
                count += stmt.execute(params![fid, tag_id])?;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    /// Get all tags attached to a specific file.
    pub fn get_file_tags(&self, file_id: i64) -> Result<Vec<Tag>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT t.id, t.name, t.color, t.created_at
             FROM tags t
             JOIN file_tags ft ON t.id = ft.tag_id
             WHERE ft.file_id = ?1
             ORDER BY t.name ASC",
        )?;
        let rows = stmt.query_map([file_id], |row| {
            Ok(Tag {
                id: row.get(0)?,
                name: row.get(1)?,
                color: row.get(2)?,
                created_at: row.get(3)?,
            })
        })?;
        let mut tags = Vec::new();
        for tag in rows {
            tags.push(tag?);
        }
        Ok(tags)
    }

    /// List all files that have a specific tag.
    pub fn list_files_by_tag(&self, tag_id: i64) -> Result<Vec<ImageFile>, DatabaseError> {
        let criteria = SearchCriteria {
            tag_id: Some(tag_id),
            ..Default::default()
        };
        self.search_files(&criteria)
    }

    /// Return file counts grouped by tag ID in a single aggregated query.
    pub fn tag_counts(&self) -> Result<HashMap<i64, i64>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT ft.tag_id, count(*) FROM file_tags ft
                 JOIN files f ON f.id = ft.file_id
                 WHERE f.missing_at IS NULL
                 GROUP BY ft.tag_id",
        )?;
        let counts = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<HashMap<_, _>, _>>()?;
        Ok(counts)
    }

    /// Set free-form notes for a single file. `None` clears the notes.
    pub fn set_file_notes(&self, file_id: i64, notes: Option<&str>) -> Result<(), DatabaseError> {
        let affected = self.conn.execute(
            "UPDATE files SET notes = ?1 WHERE id = ?2",
            params![notes, file_id],
        )?;
        if affected == 0 {
            return Err(DatabaseError::FileNotFound(file_id));
        }
        Ok(())
    }

    // --- Favorites and NSFW ---

    /// Set favorite status for a single file.
    pub fn set_file_favorite(&self, file_id: i64, is_favorite: bool) -> Result<(), DatabaseError> {
        let affected = self.conn.execute(
            "UPDATE files SET is_favorite = ?1 WHERE id = ?2",
            params![is_favorite as i64, file_id],
        )?;
        if affected == 0 {
            return Err(DatabaseError::FileNotFound(file_id));
        }
        Ok(())
    }

    /// Record a derived motion score (0–100) for a video file.
    ///
    /// `modified_at` guards against writing a measurement for a file that
    /// changed while it was being decoded: if the row's modification time no
    /// longer matches, the score describes different bytes and is dropped.
    /// Passing `modified_at` as `None` skips that check.
    ///
    /// Returns `false` when the file no longer exists or has been modified,
    /// which the caller should treat as normal for a background sweep.
    pub fn set_file_motion_score(
        &self,
        file_id: i64,
        modified_at: Option<i64>,
        score: f64,
    ) -> Result<bool, DatabaseError> {
        if !score.is_finite() || !(0.0..=100.0).contains(&score) {
            return Err(DatabaseError::InvalidMotionScore(score));
        }
        let affected = match modified_at {
            Some(expected) => self.conn.execute(
                "UPDATE files SET motion_score = ?1 WHERE id = ?2 AND modified_at = ?3",
                params![score, file_id, expected],
            )?,
            None => self.conn.execute(
                "UPDATE files SET motion_score = ?1 WHERE id = ?2",
                params![score, file_id],
            )?,
        };
        Ok(affected > 0)
    }

    /// List video files that have no motion score yet.
    ///
    /// Bounded by `limit` and paged by an `after_id` cursor so a large library
    /// does not hand the WebView one enormous batch. The cursor matters: a clip
    /// that fails to decode stays `NULL` forever, so a sweep that always
    /// restarted at the beginning would keep retrying the same broken files and
    /// never reach the rest of the library.
    pub fn list_unscored_videos(
        &self,
        after_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<ImageFile>, DatabaseError> {
        if limit == 0 {
            return Err(DatabaseError::ZeroResultLimit);
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, folder_id, path, container, size_bytes, modified_at, metadata, rating, aesthetic_score, motion_score, is_favorite, is_nsfw, stack_id, stack_order, notes, source_url, content_hash, source_title, captured_at, capture_channel, missing_at
             FROM files
             WHERE missing_at IS NULL AND container IN ('mp4', 'webm') AND motion_score IS NULL AND id > ?1
             ORDER BY id ASC
             LIMIT ?2",
        )?;
        let rows = stmt.query_and_then(
            rusqlite::params![after_id.unwrap_or(0), limit as i64],
            Self::map_row,
        )?;
        rows.collect()
    }

    /// Set favorite status for multiple files in a single transaction.
    pub fn set_files_favorite(
        &self,
        file_ids: &[i64],
        is_favorite: bool,
    ) -> Result<usize, DatabaseError> {
        if file_ids.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut count = 0;
        {
            let mut stmt = tx.prepare_cached("UPDATE files SET is_favorite = ?1 WHERE id = ?2")?;
            let val = is_favorite as i64;
            for &id in file_ids {
                count += stmt.execute(params![val, id])?;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    /// Set NSFW status for a single file.
    pub fn set_file_nsfw(&self, file_id: i64, is_nsfw: bool) -> Result<(), DatabaseError> {
        let affected = self.conn.execute(
            "UPDATE files SET is_nsfw = ?1 WHERE id = ?2",
            params![is_nsfw as i64, file_id],
        )?;
        if affected == 0 {
            return Err(DatabaseError::FileNotFound(file_id));
        }
        Ok(())
    }

    /// Set NSFW status for multiple files in a single transaction.
    pub fn set_files_nsfw(&self, file_ids: &[i64], is_nsfw: bool) -> Result<usize, DatabaseError> {
        if file_ids.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut count = 0;
        {
            let mut stmt = tx.prepare_cached("UPDATE files SET is_nsfw = ?1 WHERE id = ?2")?;
            let val = is_nsfw as i64;
            for &id in file_ids {
                count += stmt.execute(params![val, id])?;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    // --- Prompt Statistics ---

    /// Stream the complete analysis population without materializing library files.
    pub fn get_prompt_insights(&self, limit: usize) -> Result<PromptInsights, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT json_extract(metadata, '$.prompt'),
                    json_extract(metadata, '$.negative_prompt'),
                    json_extract(metadata, '$.model_name'),
                    json_extract(metadata, '$.sampler')
             FROM files WHERE missing_at IS NULL AND metadata IS NOT NULL",
        )?;
        let mut rows = stmt.query([])?;
        let mut frequencies: [HashMap<String, usize>; 4] = Default::default();
        let mut total_analyzed = 0;
        while let Some(row) = rows.next()? {
            let mut analyzed = false;
            for (index, counts) in frequencies.iter_mut().enumerate() {
                let value: Option<String> = row.get(index)?;
                let value = value.as_deref().unwrap_or("");
                let keywords: HashSet<&str> = if index < 2 {
                    value
                        .split(',')
                        .map(|part| part.trim().trim_matches('"').trim())
                        .filter(|part| part.len() > 1)
                        .collect()
                } else {
                    std::iter::once(value.trim())
                        .filter(|part| !part.is_empty())
                        .collect()
                };
                analyzed |= !keywords.is_empty();
                for keyword in keywords {
                    *counts.entry(keyword.to_owned()).or_default() += 1;
                }
            }
            total_analyzed += usize::from(analyzed);
        }
        let ranked = |counts: HashMap<String, usize>| {
            let mut items: Vec<_> = counts
                .into_iter()
                .map(|(keyword, count)| PromptKeywordStat { keyword, count })
                .collect();
            items.sort_by(|a, b| {
                b.count
                    .cmp(&a.count)
                    .then_with(|| a.keyword.cmp(&b.keyword))
            });
            items.truncate(limit.min(100));
            items
        };
        let [positive, negative, models, samplers] = frequencies;
        Ok(PromptInsights {
            total_analyzed,
            top_positive_words: ranked(positive),
            top_negative_words: ranked(negative),
            top_models: ranked(models),
            top_samplers: ranked(samplers),
        })
    }

    /// Extract and rank prompt tags by occurrence across all indexed files.
    pub fn get_prompt_stats(
        &self,
        is_negative: bool,
        limit: usize,
    ) -> Result<Vec<PromptStat>, DatabaseError> {
        let field = if is_negative {
            "$.negative_prompt"
        } else {
            "$.prompt"
        };
        let sql = format!(
            "SELECT json_extract(metadata, '{field}') AS p
             FROM files
             WHERE missing_at IS NULL
               AND json_extract(metadata, '{field}') IS NOT NULL
               AND json_extract(metadata, '{field}') != ''"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;

        let mut frequencies: HashMap<String, usize> = HashMap::new();
        for p in rows {
            let prompt = p?;
            for part in prompt.split(',') {
                let tag = part.trim().trim_matches('"').trim();
                if !tag.is_empty() && tag.len() > 1 {
                    *frequencies.entry(tag.to_string()).or_insert(0) += 1;
                }
            }
        }

        let mut stats: Vec<PromptStat> = frequencies
            .into_iter()
            .map(|(text, count)| PromptStat { text, count })
            .collect();

        stats.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.text.cmp(&b.text)));
        if stats.len() > limit {
            stats.truncate(limit);
        }
        Ok(stats)
    }

    // --- Checkpoints and Model Cache ---

    /// Retrieve all distinct checkpoint models and their hashes, counts, sorted by usage descending.
    pub fn get_checkpoint_models(&self) -> Result<Vec<CheckpointModelStat>, DatabaseError> {
        let sql = "
            SELECT
                json_extract(metadata, '$.model_name') AS m_name,
                json_extract(metadata, '$.model_hash') AS m_hash,
                COUNT(*) AS cnt
            FROM files
            WHERE missing_at IS NULL
              AND json_extract(metadata, '$.model_name') IS NOT NULL
              AND json_extract(metadata, '$.model_name') != ''
            GROUP BY m_name, m_hash
            ORDER BY cnt DESC, m_name ASC
        ";
        let mut stmt = self.conn.prepare_cached(sql)?;
        let rows = stmt.query_map([], |row| {
            Ok(CheckpointModelStat {
                model_name: row.get(0)?,
                model_hash: row.get(1)?,
                count: row.get::<_, i64>(2)? as usize,
            })
        })?;
        let mut results = Vec::new();
        for r in rows {
            results.push(r?);
        }
        Ok(results)
    }

    /// Import entries from an A1111 cache.json or model directory into the `model_cache` table.
    pub fn import_model_cache(&self, entries: &[ModelCacheEntry]) -> Result<usize, DatabaseError> {
        if entries.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut count = 0;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO model_cache (hash, name, title, sha256) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for entry in entries {
                count += stmt.execute(params![
                    entry.hash.trim(),
                    entry.name.trim(),
                    entry.title.as_deref().map(|t| t.trim()),
                    entry.sha256.as_deref().map(|s| s.trim()),
                ])?;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    /// Lookup a model entry in `model_cache` by short hash or sha256 or name.
    pub fn resolve_model_hash(
        &self,
        hash_or_name: &str,
    ) -> Result<Option<ModelCacheEntry>, DatabaseError> {
        let clean = hash_or_name.trim();
        if clean.is_empty() {
            return Ok(None);
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT hash, name, title, sha256 FROM model_cache
             WHERE hash = ?1
                OR name = ?1
                OR sha256 = ?1
                OR sha256 LIKE (?1 || '%')
                OR hash LIKE (?1 || '%')
             LIMIT 1",
        )?;
        let mut rows = stmt.query_map([clean], |row| {
            Ok(ModelCacheEntry {
                hash: row.get(0)?,
                name: row.get(1)?,
                title: row.get(2)?,
                sha256: row.get(3)?,
            })
        })?;
        match rows.next() {
            Some(r) => Ok(Some(r?)),
            None => Ok(None),
        }
    }

    /// List all cached model mappings.
    pub fn list_model_cache(&self) -> Result<Vec<ModelCacheEntry>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT hash, name, title, sha256 FROM model_cache ORDER BY name ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(ModelCacheEntry {
                hash: row.get(0)?,
                name: row.get(1)?,
                title: row.get(2)?,
                sha256: row.get(3)?,
            })
        })?;
        let mut results = Vec::new();
        for r in rows {
            results.push(r?);
        }
        Ok(results)
    }

    /// Insert or replace a cached Civitai lookup.
    pub fn upsert_civitai_cache(&self, info: &CivitaiModelInfo) -> Result<(), DatabaseError> {
        let hash = info.hash.trim().to_ascii_lowercase();
        let payload = serde_json::to_string(info)?;
        self.conn.execute(
            "INSERT INTO civitai_cache (hash, model_id, version_id, model_name, payload, checked_at)
             VALUES (?1, ?2, ?3, ?4, ?5, strftime('%Y-%m-%dT%H:%M:%fZ','now'))
             ON CONFLICT(hash) DO UPDATE SET
                 model_id = excluded.model_id,
                 version_id = excluded.version_id,
                 model_name = excluded.model_name,
                 payload = excluded.payload,
                 checked_at = excluded.checked_at",
            params![
                hash,
                info.model_id,
                info.version_id,
                info.model_name.trim(),
                payload
            ],
        )?;
        Ok(())
    }

    /// Read a cached Civitai lookup by model hash.
    pub fn get_civitai_cache(&self, hash: &str) -> Result<Option<CivitaiModelInfo>, DatabaseError> {
        let clean = hash.trim().to_ascii_lowercase();
        if clean.is_empty() {
            return Ok(None);
        }
        let payload = self
            .conn
            .query_row(
                "SELECT payload FROM civitai_cache WHERE hash = ?1",
                [clean],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        match payload {
            Some(payload) => Ok(Some(serde_json::from_str(&payload)?)),
            None => Ok(None),
        }
    }

    /// List every cached Civitai lookup ordered by model name.
    pub fn list_civitai_cache(&self) -> Result<Vec<CivitaiModelInfo>, DatabaseError> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT payload FROM civitai_cache ORDER BY model_name ASC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut results = Vec::new();
        for row in rows {
            results.push(serde_json::from_str(&row?)?);
        }
        Ok(results)
    }

    /// Remove a cached Civitai lookup after a confirmed miss.
    pub fn delete_civitai_cache(&self, hash: &str) -> Result<bool, DatabaseError> {
        let clean = hash.trim().to_ascii_lowercase();
        if clean.is_empty() {
            return Ok(false);
        }
        let affected = self
            .conn
            .execute("DELETE FROM civitai_cache WHERE hash = ?1", [clean])?;
        Ok(affected > 0)
    }

    /// List all saved LoRAs ordered alphabetically by name.
    pub fn list_loras(&self) -> Result<Vec<LoraModel>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, name, hash, trigger_words, preview_url, description, weight_default, created_at, updated_at
             FROM loras
             ORDER BY name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let triggers_json: String = row.get(3)?;
            let trigger_words: Vec<String> =
                serde_json::from_str(&triggers_json).unwrap_or_default();
            Ok(LoraModel {
                id: row.get(0)?,
                name: row.get(1)?,
                hash: row.get(2)?,
                trigger_words,
                preview_url: row.get(4)?,
                description: row.get(5)?,
                weight_default: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
            })
        })?;
        let mut results = Vec::new();
        for r in rows {
            results.push(r?);
        }
        Ok(results)
    }

    /// Retrieve a single LoRA by its ID.
    pub fn get_lora(&self, id: i64) -> Result<Option<LoraModel>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, name, hash, trigger_words, preview_url, description, weight_default, created_at, updated_at
             FROM loras
             WHERE id = ?1",
        )?;
        let mut rows = stmt.query_map([id], |row| {
            let triggers_json: String = row.get(3)?;
            let trigger_words: Vec<String> =
                serde_json::from_str(&triggers_json).unwrap_or_default();
            Ok(LoraModel {
                id: row.get(0)?,
                name: row.get(1)?,
                hash: row.get(2)?,
                trigger_words,
                preview_url: row.get(4)?,
                description: row.get(5)?,
                weight_default: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
            })
        })?;
        match rows.next() {
            Some(r) => Ok(Some(r?)),
            None => Ok(None),
        }
    }

    /// Lookup a LoRA by model name or hash (case-insensitive prefix / exact match).
    pub fn find_lora_by_name_or_hash(
        &self,
        query: &str,
    ) -> Result<Option<LoraModel>, DatabaseError> {
        let clean = query.trim();
        if clean.is_empty() {
            return Ok(None);
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, name, hash, trigger_words, preview_url, description, weight_default, created_at, updated_at
             FROM loras
             WHERE name = ?1 COLLATE NOCASE
                OR hash = ?1 COLLATE NOCASE
                OR hash LIKE (?1 || '%')
             LIMIT 1",
        )?;
        let mut rows = stmt.query_map([clean], |row| {
            let triggers_json: String = row.get(3)?;
            let trigger_words: Vec<String> =
                serde_json::from_str(&triggers_json).unwrap_or_default();
            Ok(LoraModel {
                id: row.get(0)?,
                name: row.get(1)?,
                hash: row.get(2)?,
                trigger_words,
                preview_url: row.get(4)?,
                description: row.get(5)?,
                weight_default: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
            })
        })?;
        match rows.next() {
            Some(r) => Ok(Some(r?)),
            None => Ok(None),
        }
    }

    /// Save (insert or update) a LoRA model in the catalog.
    pub fn save_lora(&self, lora: &LoraModel) -> Result<LoraModel, DatabaseError> {
        let clean_name = lora.name.trim();
        let triggers_json = serde_json::to_string(&lora.trigger_words)?;

        if lora.id > 0 {
            let mut stmt = self.conn.prepare_cached(
                "UPDATE loras
                 SET name = ?1, hash = ?2, trigger_words = ?3, preview_url = ?4, description = ?5, weight_default = ?6, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')
                 WHERE id = ?7",
            )?;
            let rows_affected = stmt.execute(params![
                clean_name,
                lora.hash.as_deref().map(|h| h.trim()),
                triggers_json,
                lora.preview_url.as_deref().map(|p| p.trim()),
                lora.description.as_deref().map(|d| d.trim()),
                lora.weight_default,
                lora.id,
            ])?;
            if rows_affected > 0 {
                return self
                    .get_lora(lora.id)?
                    .ok_or(DatabaseError::LoraNotFound(lora.id));
            }
        }

        let mut stmt = self.conn.prepare_cached(
            "INSERT INTO loras (name, hash, trigger_words, preview_url, description, weight_default, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, strftime('%Y-%m-%dT%H:%M:%fZ','now'), strftime('%Y-%m-%dT%H:%M:%fZ','now'))
             ON CONFLICT(name) DO UPDATE SET
                hash = COALESCE(excluded.hash, loras.hash),
                trigger_words = excluded.trigger_words,
                preview_url = COALESCE(excluded.preview_url, loras.preview_url),
                description = COALESCE(excluded.description, loras.description),
                weight_default = excluded.weight_default,
                updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')",
        )?;
        stmt.execute(params![
            clean_name,
            lora.hash.as_deref().map(|h| h.trim()),
            triggers_json,
            lora.preview_url.as_deref().map(|p| p.trim()),
            lora.description.as_deref().map(|d| d.trim()),
            lora.weight_default,
        ])?;

        let id = self.conn.last_insert_rowid();
        if let Some(created) = self.get_lora(id)? {
            Ok(created)
        } else {
            self.find_lora_by_name_or_hash(clean_name)?
                .ok_or(DatabaseError::LoraNotFound(id))
        }
    }

    /// Delete a LoRA by ID.
    pub fn delete_lora(&self, id: i64) -> Result<bool, DatabaseError> {
        let mut stmt = self
            .conn
            .prepare_cached("DELETE FROM loras WHERE id = ?1")?;
        let affected = stmt.execute([id])?;
        Ok(affected > 0)
    }

    /// Import multiple LoRAs into catalog.
    pub fn import_loras(&self, loras: &[LoraModel]) -> Result<usize, DatabaseError> {
        let mut count = 0;
        for l in loras {
            self.save_lora(l)?;
            count += 1;
        }
        Ok(count)
    }

    /// Returns `(path, size_bytes, modified_at, has_metadata)` tuples for all
    /// files in a folder — lightweight version of `list_files` that avoids
    /// deserializing the JSON `metadata` column.
    pub fn list_file_fingerprints(
        &self,
        folder_id: i64,
    ) -> Result<Vec<(String, u64, i64, bool)>, DatabaseError> {
        let mut stmt = self.conn.prepare(
            "SELECT path, size_bytes, modified_at, (metadata IS NOT NULL OR storage_backend = 'git_lfs')
             FROM files WHERE folder_id = ?1 AND missing_at IS NULL",
        )?;
        let rows = stmt
            .query_map(params![folder_id], |row| {
                let size: i64 = row.get(1)?;
                let has_meta: i64 = row.get(3)?;
                Ok((
                    row.get::<_, String>(0)?,
                    size as u64,
                    row.get::<_, i64>(2)?,
                    has_meta != 0,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // --- Filesystem change journal ---

    /// Persist watcher events, coalescing repeated changes to the same path.
    pub fn record_filesystem_changes(
        &self,
        changes: &[FilesystemChange],
    ) -> Result<(), DatabaseError> {
        if changes.is_empty() {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO filesystem_change_journal (folder_id, path, event_kind, observed_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(folder_id, path) DO UPDATE SET
                     event_kind = excluded.event_kind,
                     observed_at = excluded.observed_at",
            )?;
            for change in changes {
                stmt.execute(params![
                    change.folder_id,
                    change.path,
                    change.event_kind,
                    change.observed_at
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Return the oldest coalesced watcher events without removing them.
    pub fn list_filesystem_changes(
        &self,
        limit: usize,
    ) -> Result<Vec<FilesystemChange>, DatabaseError> {
        let mut stmt = self.conn.prepare(
            "SELECT folder_id, path, event_kind, observed_at
             FROM filesystem_change_journal
             ORDER BY observed_at ASC, folder_id ASC, path ASC
             LIMIT ?1",
        )?;
        let rows = stmt
            .query_map([limit as i64], |row| {
                Ok(FilesystemChange {
                    folder_id: row.get(0)?,
                    path: row.get(1)?,
                    event_kind: row.get(2)?,
                    observed_at: row.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Acknowledge journal entries only after targeted reconciliation succeeds.
    pub fn delete_filesystem_changes(
        &self,
        changes: &[FilesystemChange],
    ) -> Result<(), DatabaseError> {
        if changes.is_empty() {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "DELETE FROM filesystem_change_journal WHERE folder_id = ?1 AND path = ?2",
            )?;
            for change in changes {
                stmt.execute(params![change.folder_id, change.path])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    // --- Thumbnail cache manifest ---

    /// Insert or refresh persistent thumbnail cache metadata.
    pub fn upsert_thumbnail_cache_entries(
        &self,
        entries: &[ThumbnailCacheEntry],
    ) -> Result<(), DatabaseError> {
        if entries.is_empty() {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO thumbnail_cache_entries
                    (file_id, modified_at, max_edge, codec, path, size_bytes, last_accessed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(file_id, modified_at, max_edge, codec) DO UPDATE SET
                    path = excluded.path,
                    size_bytes = excluded.size_bytes,
                    last_accessed_at = excluded.last_accessed_at
                 WHERE thumbnail_cache_entries.path <> excluded.path
                    OR thumbnail_cache_entries.size_bytes <> excluded.size_bytes
                    OR thumbnail_cache_entries.last_accessed_at < excluded.last_accessed_at - 3600",
            )?;
            for entry in entries {
                stmt.execute(params![
                    entry.file_id,
                    entry.modified_at,
                    entry.max_edge,
                    entry.codec,
                    entry.path,
                    entry.size_bytes.min(i64::MAX as u64) as i64,
                    entry.last_accessed_at,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Refresh access time at most once per caller-selected persistence interval.
    pub fn touch_thumbnail_cache_entry(
        &self,
        file_id: i64,
        modified_at: i64,
        max_edge: u32,
        codec: &str,
        accessed_at: i64,
        minimum_previous_access: i64,
    ) -> Result<bool, DatabaseError> {
        let affected = self.conn.execute(
            "UPDATE thumbnail_cache_entries
             SET last_accessed_at = ?5
             WHERE file_id = ?1 AND modified_at = ?2 AND max_edge = ?3 AND codec = ?4
               AND last_accessed_at < ?6",
            params![
                file_id,
                modified_at,
                max_edge,
                codec,
                accessed_at,
                minimum_previous_access,
            ],
        )?;
        Ok(affected > 0)
    }

    /// Return the smallest cached WebP tier that satisfies a requested edge.
    pub fn find_sufficient_thumbnail_cache_entry(
        &self,
        file_id: i64,
        modified_at: i64,
        minimum_edge: u32,
    ) -> Result<Option<ThumbnailCacheEntry>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT file_id, modified_at, max_edge, codec, path, size_bytes, last_accessed_at
             FROM thumbnail_cache_entries
             WHERE file_id = ?1 AND modified_at = ?2 AND max_edge >= ?3 AND codec = 'webp'
             ORDER BY max_edge ASC
             LIMIT 1",
        )?;
        let mut rows = stmt.query(params![file_id, modified_at, minimum_edge])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        Ok(Some(ThumbnailCacheEntry {
            file_id: row.get(0)?,
            modified_at: row.get(1)?,
            max_edge: row.get::<_, i64>(2)?.max(0) as u32,
            codec: row.get(3)?,
            path: row.get(4)?,
            size_bytes: row.get::<_, i64>(5)?.max(0) as u64,
            last_accessed_at: row.get(6)?,
        }))
    }

    /// Return total tracked bytes and entry count.
    pub fn thumbnail_cache_usage(&self) -> Result<(u64, usize), DatabaseError> {
        let (bytes, count): (i64, i64) = self.conn.query_row(
            "SELECT coalesce(sum(size_bytes), 0), count(*) FROM thumbnail_cache_entries",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((bytes.max(0) as u64, count.max(0) as usize))
    }

    /// Return the least-recently accessed cache entries first.
    pub fn list_thumbnail_cache_entries_lru(
        &self,
        limit: usize,
    ) -> Result<Vec<ThumbnailCacheEntry>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT file_id, modified_at, max_edge, codec, path, size_bytes, last_accessed_at
             FROM thumbnail_cache_entries
             ORDER BY last_accessed_at ASC, path ASC
             LIMIT ?1",
        )?;
        let rows = stmt
            .query_map([limit as i64], |row| {
                Ok(ThumbnailCacheEntry {
                    file_id: row.get(0)?,
                    modified_at: row.get(1)?,
                    max_edge: row.get::<_, i64>(2)?.max(0) as u32,
                    codec: row.get(3)?,
                    path: row.get(4)?,
                    size_bytes: row.get::<_, i64>(5)?.max(0) as u64,
                    last_accessed_at: row.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Remove manifest rows after their disk files have been removed.
    pub fn delete_thumbnail_cache_entries(&self, paths: &[String]) -> Result<(), DatabaseError> {
        if paths.is_empty() {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt =
                tx.prepare_cached("DELETE FROM thumbnail_cache_entries WHERE path = ?1")?;
            for path in paths {
                stmt.execute([path])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Reset the manifest after an explicit cache clear.
    pub fn clear_thumbnail_cache_entries(&self) -> Result<(), DatabaseError> {
        self.conn
            .execute("DELETE FROM thumbnail_cache_entries", [])?;
        Ok(())
    }

    // --- File Embeddings and Similarity Search ---

    /// Insert or update an embedding vector for a file and model.
    ///
    /// The embedding vector is serialized as little-endian f32 bytes. If a record
    /// exists for `(file_id, model_id)`, its dimensions and embedding are updated,
    /// and `updated_at` is refreshed.
    pub fn upsert_file_embedding(
        &self,
        file_id: i64,
        model_id: &str,
        embedding: &[f32],
    ) -> Result<(), DatabaseError> {
        if model_id.trim().is_empty() {
            return Err(DatabaseError::BlankModelId);
        }
        let (dim_i64, blob) = Self::encode_embedding(file_id, embedding)?;

        let mut stmt = self.conn.prepare_cached(
            "INSERT INTO file_embeddings (file_id, model_id, dimensions, embedding, updated_at)
             VALUES (?1, ?2, ?3, ?4, strftime('%Y-%m-%dT%H:%M:%fZ','now'))
             ON CONFLICT(file_id, model_id) DO UPDATE SET
                 dimensions = excluded.dimensions,
                 embedding  = excluded.embedding,
                 updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')",
        )?;
        stmt.execute(params![file_id, model_id, dim_i64, blob])?;
        Ok(())
    }

    /// Validate and serialize one embedding vector (little-endian f32 bytes).
    fn encode_embedding(file_id: i64, embedding: &[f32]) -> Result<(i64, Vec<u8>), DatabaseError> {
        if embedding.is_empty() {
            return Err(DatabaseError::EmptyVector);
        }
        for &val in embedding {
            if !val.is_finite() {
                return Err(DatabaseError::NonFiniteVectorValue);
            }
        }
        let mut sum_sq: f64 = 0.0;
        for &val in embedding {
            let vf = val as f64;
            sum_sq += vf * vf;
        }
        let norm = sum_sq.sqrt();
        if norm <= 0.0 || !norm.is_finite() {
            return Err(DatabaseError::ZeroVectorNorm);
        }

        let dim_i64 =
            i64::try_from(embedding.len()).map_err(|_| DatabaseError::InvalidStoredDimensions {
                file_id,
                dimensions: -1,
            })?;
        let expected_bytes = embedding
            .len()
            .checked_mul(std::mem::size_of::<f32>())
            .ok_or(DatabaseError::InvalidStoredDimensions {
                file_id,
                dimensions: dim_i64,
            })?;

        let mut blob = Vec::with_capacity(expected_bytes);
        for &val in embedding {
            blob.extend_from_slice(&val.to_le_bytes());
        }
        Ok((dim_i64, blob))
    }

    /// Insert or update several embeddings for one model in a single short
    /// transaction. All vectors are validated before anything is written.
    pub fn upsert_file_embeddings_batch(
        &self,
        model_id: &str,
        embeddings: &[(i64, Vec<f32>)],
    ) -> Result<(), DatabaseError> {
        if model_id.trim().is_empty() {
            return Err(DatabaseError::BlankModelId);
        }
        if embeddings.is_empty() {
            return Ok(());
        }
        let mut encoded = Vec::with_capacity(embeddings.len());
        for (file_id, embedding) in embeddings {
            encoded.push((*file_id, Self::encode_embedding(*file_id, embedding)?));
        }
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO file_embeddings (file_id, model_id, dimensions, embedding, updated_at)
                 VALUES (?1, ?2, ?3, ?4, strftime('%Y-%m-%dT%H:%M:%fZ','now'))
                 ON CONFLICT(file_id, model_id) DO UPDATE SET
                     dimensions = excluded.dimensions,
                     embedding  = excluded.embedding,
                     updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')",
            )?;
            for (file_id, (dim_i64, blob)) in encoded {
                stmt.execute(params![file_id, model_id, dim_i64, blob])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Remove an embedding record for a file and model.
    ///
    /// Returns `true` if a record was removed, or `false` if none existed.
    pub fn remove_file_embedding(
        &self,
        file_id: i64,
        model_id: &str,
    ) -> Result<bool, DatabaseError> {
        if model_id.trim().is_empty() {
            return Err(DatabaseError::BlankModelId);
        }
        let mut stmt = self
            .conn
            .prepare_cached("DELETE FROM file_embeddings WHERE file_id = ?1 AND model_id = ?2")?;
        let affected = stmt.execute(params![file_id, model_id])?;
        Ok(affected > 0)
    }

    /// Search for files similar to `query` vector using cosine similarity.
    ///
    /// Only embeddings with the exact `model_id` are compared.
    /// Similarity scores are computed with f64 accumulation and clamped to `[-1.0, 1.0]`.
    /// Results are sorted descending by score, with ties broken deterministically by
    /// ascending `file_id`, and truncated to `limit`.
    pub fn search_similar_files(
        &self,
        model_id: &str,
        query: &[f32],
        limit: usize,
    ) -> Result<Vec<SimilarityMatch>, DatabaseError> {
        self.search_similar_files_in_scope(model_id, query, None, limit)
    }

    /// Count embeddings for `model_id` that fall inside an optional scope.
    ///
    /// This is the exact size of the ranked candidate set, used to report a real
    /// total and `has_more` for semantic pages without a second full scan.
    pub fn count_similar_candidates_in_scope(
        &self,
        model_id: &str,
        scope: Option<&SearchCriteria>,
    ) -> Result<usize, DatabaseError> {
        if model_id.trim().is_empty() {
            return Err(DatabaseError::BlankModelId);
        }

        let mut scope_params: Vec<rusqlite::types::Value> = Vec::new();
        let scope_clause = match scope {
            Some(criteria) => {
                let (conditions, params) = Self::build_search_filter_conditions(criteria);
                scope_params = params;
                debug_assert!(!conditions.is_empty());
                format!(
                    " AND file_id IN (SELECT id FROM files WHERE {})",
                    conditions.join(" AND ")
                )
            }
            None => " AND file_id IN (SELECT id FROM files WHERE missing_at IS NULL)".to_string(),
        };

        let sql = format!("SELECT COUNT(*) FROM file_embeddings WHERE model_id = ?1{scope_clause}");
        let mut bind: Vec<rusqlite::types::Value> =
            vec![rusqlite::types::Value::Text(model_id.to_string())];
        bind.extend(scope_params);
        let count: i64 = self
            .conn
            .query_row(&sql, rusqlite::params_from_iter(bind), |row| row.get(0))?;
        Ok(count as usize)
    }

    /// Search for files similar to `query` inside an optional `SearchCriteria` scope.
    ///
    /// `scope` is compiled with the same predicate builder the gallery uses, so a
    /// semantic query inside a folder, album, tag or the Inbox ranks only rows
    /// that the structured search would return. `limit` is the number of ranked
    /// matches requested; the caller pages over them by slicing the result.
    ///
    /// The scan stays exact (no vector index): every embedding for `model_id` in
    /// scope is scored, so recall is unaffected by the scope predicate.
    pub fn search_similar_files_in_scope(
        &self,
        model_id: &str,
        query: &[f32],
        scope: Option<&SearchCriteria>,
        limit: usize,
    ) -> Result<Vec<SimilarityMatch>, DatabaseError> {
        if model_id.trim().is_empty() {
            return Err(DatabaseError::BlankModelId);
        }
        if limit == 0 {
            return Err(DatabaseError::ZeroResultLimit);
        }
        if query.is_empty() {
            return Err(DatabaseError::EmptyVector);
        }
        for &val in query {
            if !val.is_finite() {
                return Err(DatabaseError::NonFiniteVectorValue);
            }
        }
        let mut query_sum_sq: f64 = 0.0;
        for &val in query {
            let qf = val as f64;
            query_sum_sq += qf * qf;
        }
        let query_norm = query_sum_sq.sqrt();
        if query_norm <= 0.0 || !query_norm.is_finite() {
            return Err(DatabaseError::ZeroVectorNorm);
        }

        let mut scope_params: Vec<rusqlite::types::Value> = Vec::new();
        let scope_clause = match scope {
            Some(criteria) => {
                let (conditions, params) = Self::build_search_filter_conditions(criteria);
                scope_params = params;
                debug_assert!(!conditions.is_empty());
                format!(
                    " AND file_id IN (SELECT id FROM files WHERE {})",
                    conditions.join(" AND ")
                )
            }
            None => " AND file_id IN (SELECT id FROM files WHERE missing_at IS NULL)".to_string(),
        };

        let sql = format!(
            "SELECT file_id, dimensions, embedding FROM file_embeddings WHERE model_id = ?1{scope_clause}"
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let mut bind: Vec<rusqlite::types::Value> =
            vec![rusqlite::types::Value::Text(model_id.to_string())];
        bind.extend(scope_params);
        let mut rows = stmt.query(rusqlite::params_from_iter(bind))?;
        let mut matches = BinaryHeap::new();

        while let Some(row) = rows.next()? {
            let file_id: i64 = row.get(0)?;
            let stored_dim_i64: i64 = row.get(1)?;
            let blob: Vec<u8> = row.get(2)?;

            if stored_dim_i64 <= 0 {
                return Err(DatabaseError::InvalidStoredDimensions {
                    file_id,
                    dimensions: stored_dim_i64,
                });
            }

            let stored_dim = usize::try_from(stored_dim_i64).map_err(|_| {
                DatabaseError::InvalidStoredDimensions {
                    file_id,
                    dimensions: stored_dim_i64,
                }
            })?;

            let expected_bytes = stored_dim.checked_mul(std::mem::size_of::<f32>()).ok_or(
                DatabaseError::InvalidStoredDimensions {
                    file_id,
                    dimensions: stored_dim_i64,
                },
            )?;

            if blob.len() != expected_bytes {
                return Err(DatabaseError::MalformedStoredBlob {
                    file_id,
                    dimensions: stored_dim,
                    expected_bytes,
                    actual_bytes: blob.len(),
                });
            }

            if stored_dim != query.len() {
                return Err(DatabaseError::DimensionMismatch {
                    file_id,
                    query: query.len(),
                    stored: stored_dim,
                });
            }

            let mut dot_product: f64 = 0.0;
            let mut stored_sum_sq: f64 = 0.0;

            for (i, chunk) in blob.chunks_exact(4).enumerate() {
                let bytes: [u8; 4] =
                    chunk
                        .try_into()
                        .map_err(|_| DatabaseError::MalformedStoredBlob {
                            file_id,
                            dimensions: stored_dim,
                            expected_bytes,
                            actual_bytes: blob.len(),
                        })?;
                let val = f32::from_le_bytes(bytes);
                if !val.is_finite() {
                    return Err(DatabaseError::CorruptStoredVectorValue { file_id });
                }
                let s_f64 = val as f64;
                let q_f64 = query[i] as f64;
                dot_product += q_f64 * s_f64;
                stored_sum_sq += s_f64 * s_f64;
            }

            let stored_norm = stored_sum_sq.sqrt();
            if stored_norm <= 0.0 || !stored_norm.is_finite() {
                return Err(DatabaseError::CorruptStoredZeroNorm { file_id });
            }

            let denom = query_norm * stored_norm;
            let cosine_sim = if denom <= 0.0 || !denom.is_finite() {
                0.0
            } else {
                (dot_product / denom).clamp(-1.0, 1.0)
            };

            matches.push(RankedMatch(SimilarityMatch {
                file_id,
                score: cosine_sim as f32,
            }));
            if matches.len() > limit {
                matches.pop();
            }
        }

        let mut matches: Vec<_> = matches.into_iter().map(|item| item.0).collect();
        matches.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.file_id.cmp(&b.file_id))
        });

        Ok(matches)
    }

    /// Hydrate IDs in bounded batches without one query per result.
    pub fn get_files_by_ids(&self, ids: &[i64]) -> Result<Vec<ImageFile>, DatabaseError> {
        let mut files = Vec::new();
        for chunk in ids.chunks(400) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let sql = format!("SELECT id, folder_id, path, container, size_bytes, modified_at, metadata, rating, aesthetic_score, motion_score, is_favorite, is_nsfw, stack_id, stack_order, notes, source_url, content_hash, source_title, captured_at, capture_channel, missing_at FROM files WHERE missing_at IS NULL AND id IN ({placeholders})");
            let mut statement = self.conn.prepare(&sql)?;
            let mut rows = statement.query(rusqlite::params_from_iter(chunk))?;
            while let Some(row) = rows.next()? {
                files.push(Self::map_row(row)?);
            }
        }
        Ok(files)
    }

    /// Retrieve the stored embedding vector for a given file and model.
    pub fn get_file_embedding(
        &self,
        file_id: i64,
        model_id: &str,
    ) -> Result<Option<Vec<f32>>, DatabaseError> {
        if model_id.trim().is_empty() {
            return Err(DatabaseError::BlankModelId);
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT dimensions, embedding FROM file_embeddings WHERE file_id = ?1 AND model_id = ?2 LIMIT 1",
        )?;
        let mut rows = stmt.query(params![file_id, model_id])?;
        if let Some(row) = rows.next()? {
            let stored_dim_i64: i64 = row.get(0)?;
            let blob: Vec<u8> = row.get(1)?;

            if stored_dim_i64 <= 0 {
                return Err(DatabaseError::InvalidStoredDimensions {
                    file_id,
                    dimensions: stored_dim_i64,
                });
            }

            let stored_dim = usize::try_from(stored_dim_i64).map_err(|_| {
                DatabaseError::InvalidStoredDimensions {
                    file_id,
                    dimensions: stored_dim_i64,
                }
            })?;

            let expected_bytes = stored_dim.checked_mul(std::mem::size_of::<f32>()).ok_or(
                DatabaseError::InvalidStoredDimensions {
                    file_id,
                    dimensions: stored_dim_i64,
                },
            )?;

            if blob.len() != expected_bytes {
                return Err(DatabaseError::MalformedStoredBlob {
                    file_id,
                    dimensions: stored_dim,
                    expected_bytes,
                    actual_bytes: blob.len(),
                });
            }

            let mut vec = Vec::with_capacity(stored_dim);
            for chunk in blob.chunks_exact(4) {
                let bytes: [u8; 4] =
                    chunk
                        .try_into()
                        .map_err(|_| DatabaseError::MalformedStoredBlob {
                            file_id,
                            dimensions: stored_dim,
                            expected_bytes,
                            actual_bytes: blob.len(),
                        })?;
                let val = f32::from_le_bytes(bytes);
                if !val.is_finite() {
                    return Err(DatabaseError::CorruptStoredVectorValue { file_id });
                }
                vec.push(val);
            }
            Ok(Some(vec))
        } else {
            Ok(None)
        }
    }

    /// List all model IDs for which embeddings exist for a given file.
    pub fn get_file_embedding_models(&self, file_id: i64) -> Result<Vec<String>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT model_id FROM file_embeddings WHERE file_id = ?1 ORDER BY model_id ASC",
        )?;
        let rows = stmt.query_map([file_id], |r| r.get(0))?;
        let mut models = Vec::new();
        for m in rows {
            models.push(m?);
        }
        Ok(models)
    }

    /// Find files visually similar to an existing indexed file.
    ///
    /// If `model_id` is provided, that model's embedding is used. If `None`, the first
    /// available model embedding associated with `file_id` is used.
    /// Returns up to `limit` matches, excluding the source file itself.
    pub fn find_similar_to_file(
        &self,
        file_id: i64,
        model_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SimilarityMatch>, DatabaseError> {
        if limit == 0 {
            return Err(DatabaseError::ZeroResultLimit);
        }

        let model = match model_id {
            Some(m) => {
                if m.trim().is_empty() {
                    return Err(DatabaseError::BlankModelId);
                }
                m.to_string()
            }
            None => {
                let models = self.get_file_embedding_models(file_id)?;
                if models.is_empty() {
                    return Ok(vec![]);
                }
                models[0].clone()
            }
        };

        let embedding = match self.get_file_embedding(file_id, &model)? {
            Some(vec) => vec,
            None => return Ok(vec![]),
        };

        // Query with limit + 1 so we can filter out the source file if returned
        let search_limit = limit.saturating_add(1);
        let mut matches = self.search_similar_files(&model, &embedding, search_limit)?;
        matches.retain(|m| m.file_id != file_id);
        matches.truncate(limit);

        Ok(matches)
    }

    /// Returns the embedding index statistics for a given model:
    /// `(indexed_count, total_count)` where `total_count` is the total number of images in `files`.
    pub fn get_embedding_index_stats(
        &self,
        model_id: &str,
    ) -> Result<(usize, usize), DatabaseError> {
        if model_id.trim().is_empty() {
            return Err(DatabaseError::BlankModelId);
        }

        let total_count: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM files WHERE missing_at IS NULL AND {EMBEDDABLE_CONTAINERS_SQL}"),
            [],
            |row| row.get(0),
        )?;

        let indexed_count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM file_embeddings WHERE model_id = ?1",
            [model_id],
            |row| row.get(0),
        )?;

        Ok((indexed_count as usize, total_count as usize))
    }

    pub fn record_embedding_failure(
        &self,
        id: i64,
        model: &str,
        revision: i64,
        error: &str,
    ) -> Result<(), DatabaseError> {
        self.conn.execute("INSERT INTO embedding_failures(file_id, model_id, modified_at, error) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(file_id, model_id) DO UPDATE SET modified_at=excluded.modified_at, error=excluded.error", params![id, model, revision, error])?;
        Ok(())
    }
    pub fn clear_embedding_failures(&self, model: &str) -> Result<(), DatabaseError> {
        self.conn
            .execute("DELETE FROM embedding_failures WHERE model_id=?1", [model])?;
        Ok(())
    }
    pub fn embedding_failure_count(&self, model: &str) -> Result<usize, DatabaseError> {
        Ok(self.conn.query_row("SELECT count(*) FROM embedding_failures e JOIN files f ON f.id=e.file_id AND f.modified_at=e.modified_at AND f.missing_at IS NULL WHERE e.model_id=?1 AND NOT EXISTS (SELECT 1 FROM file_embeddings v WHERE v.file_id=e.file_id AND v.model_id=e.model_id)", [model], |row| row.get::<_, i64>(0))? as usize)
    }

    /// Returns files that have not yet been indexed by `model_id`, up to `limit`.
    pub fn get_unindexed_files(
        &self,
        model_id: &str,
        limit: usize,
    ) -> Result<Vec<ImageFile>, DatabaseError> {
        self.get_unindexed_files_scoped(model_id, None, limit)
    }

    /// Like [`Self::get_unindexed_files`], optionally restricted to one folder.
    pub fn get_unindexed_files_scoped(
        &self,
        model_id: &str,
        folder_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<ImageFile>, DatabaseError> {
        if model_id.trim().is_empty() {
            return Err(DatabaseError::BlankModelId);
        }
        if limit == 0 {
            return Err(DatabaseError::ZeroResultLimit);
        }

        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT id, folder_id, path, container, size_bytes, modified_at, metadata, rating, aesthetic_score, motion_score, is_favorite, is_nsfw, stack_id, stack_order, notes, source_url, content_hash, source_title, captured_at, capture_channel, missing_at
             FROM files
             WHERE missing_at IS NULL AND {EMBEDDABLE_CONTAINERS_SQL}
             AND (?2 IS NULL OR folder_id = ?2)
             AND id NOT IN (SELECT file_id FROM file_embeddings WHERE model_id = ?1)
             AND NOT EXISTS (SELECT 1 FROM embedding_failures e WHERE e.file_id = files.id AND e.model_id = ?1 AND e.modified_at = files.modified_at)
             ORDER BY id ASC
             LIMIT ?3"
        ))?;

        let rows = stmt.query_and_then(
            rusqlite::params![model_id, folder_id, limit as i64],
            Self::map_row,
        )?;

        rows.collect()
    }

    /// Distinct model ids that currently have stored embeddings.
    pub fn get_embedding_model_ids(&self) -> Result<Vec<String>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT DISTINCT model_id FROM file_embeddings ORDER BY model_id ASC",
        )?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // --- Image Stacking ---

    /// Group a list of image IDs into a stack with the given or generated stack_id.
    /// The first image in `file_ids` becomes the hero (stack_order = 0), subsequent images have stack_order = 1, 2, ...
    pub fn stack_images(
        &self,
        file_ids: &[i64],
        custom_stack_id: Option<&str>,
    ) -> Result<String, DatabaseError> {
        if file_ids.is_empty() {
            return Ok(String::new());
        }

        let sid = custom_stack_id
            .map(|s| s.to_string())
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx
                .prepare_cached("UPDATE files SET stack_id = ?1, stack_order = ?2 WHERE id = ?3")?;
            for (idx, file_id) in file_ids.iter().enumerate() {
                stmt.execute(params![sid, idx as i64, file_id])?;
            }
        }
        tx.commit()?;
        Ok(sid)
    }

    /// Flatten complete source stacks and standalone images into `target_stack_id`.
    ///
    /// Existing target members retain their order and hero. Complete source stacks
    /// follow in the caller-provided order, then standalone images. Every image is
    /// deduplicated and reassigned in one transaction, so a source stack can never be
    /// left partially populated.
    pub fn merge_stacks(
        &self,
        target_stack_id: &str,
        source_stack_ids: &[String],
        standalone_file_ids: &[i64],
    ) -> Result<usize, DatabaseError> {
        let tx = self.conn.unchecked_transaction()?;
        let mut member_ids = Vec::new();
        let mut seen_file_ids = HashSet::new();

        {
            let mut append_stack_members = |stack_id: &str| -> Result<(), DatabaseError> {
                let mut stmt = tx.prepare(
                    "SELECT id FROM files WHERE stack_id = ?1 ORDER BY stack_order ASC, id ASC",
                )?;
                let ids = stmt
                    .query_map([stack_id], |row| row.get::<_, i64>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                if ids.is_empty() {
                    return Err(DatabaseError::StackNotFound(stack_id.to_string()));
                }
                for id in ids {
                    if seen_file_ids.insert(id) {
                        member_ids.push(id);
                    }
                }
                Ok(())
            };

            append_stack_members(target_stack_id)?;
            let mut seen_stack_ids = HashSet::from([target_stack_id.to_string()]);
            for stack_id in source_stack_ids {
                if seen_stack_ids.insert(stack_id.clone()) {
                    append_stack_members(stack_id)?;
                }
            }
        }

        for file_id in standalone_file_ids {
            if seen_file_ids.contains(file_id) {
                continue;
            }
            let mut stmt = tx.prepare("SELECT stack_id FROM files WHERE id = ?1")?;
            let mut rows = stmt.query([file_id])?;
            let Some(row) = rows.next()? else {
                return Err(DatabaseError::FileNotFound(*file_id));
            };
            if let Some(stack_id) = row.get::<_, Option<String>>(0)? {
                return Err(DatabaseError::FileAlreadyStacked {
                    file_id: *file_id,
                    stack_id,
                });
            }
            seen_file_ids.insert(*file_id);
            member_ids.push(*file_id);
        }

        {
            let mut update = tx
                .prepare_cached("UPDATE files SET stack_id = ?1, stack_order = ?2 WHERE id = ?3")?;
            for (order, file_id) in member_ids.iter().enumerate() {
                update.execute(params![target_stack_id, order as i64, file_id])?;
            }
        }
        tx.commit()?;
        Ok(member_ids.len())
    }

    /// Dissolve a stack by clearing stack_id and resetting stack_order for all its member images.
    pub fn unstack_images(&self, stack_id: &str) -> Result<u64, DatabaseError> {
        let affected = self.conn.execute(
            "UPDATE files SET stack_id = NULL, stack_order = 0 WHERE stack_id = ?1",
            [stack_id],
        )?;
        Ok(affected as u64)
    }

    /// Set a specific image in a stack as the Hero Cover (stack_order = 0), shifting others.
    pub fn set_stack_hero(&self, stack_id: &str, hero_file_id: i64) -> Result<(), DatabaseError> {
        let tx = self.conn.unchecked_transaction()?;
        {
            // Shift all existing images in the stack
            tx.execute(
                "UPDATE files SET stack_order = stack_order + 1 WHERE stack_id = ?1",
                [stack_id],
            )?;
            // Set the target hero image to stack_order = 0
            tx.execute(
                "UPDATE files SET stack_order = 0 WHERE id = ?1 AND stack_id = ?2",
                params![hero_file_id, stack_id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Get all images belonging to a specific stack, ordered by stack_order ASC, id ASC.
    pub fn get_stack_members(&self, stack_id: &str) -> Result<Vec<ImageFile>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, folder_id, path, container, size_bytes, modified_at, metadata, rating, aesthetic_score, motion_score, is_favorite, is_nsfw, stack_id, stack_order, notes, source_url, content_hash, source_title, captured_at, capture_channel, missing_at
             FROM files WHERE stack_id = ?1 AND missing_at IS NULL ORDER BY stack_order ASC, id ASC",
        )?;
        let rows = stmt.query_and_then([stack_id], Self::map_row)?;
        rows.collect()
    }

    /// List summary stats for all active stacks, optionally filtered by folder_id.
    pub fn list_stacks(&self, folder_id: Option<i64>) -> Result<Vec<StackSummary>, DatabaseError> {
        let (sql, params_vec): (&str, Vec<rusqlite::types::Value>) = match folder_id {
            Some(fid) => (
                "SELECT stack_id, COUNT(*) as count,
                        (SELECT id FROM files f2 WHERE f2.stack_id = f1.stack_id AND f2.missing_at IS NULL ORDER BY f2.stack_order ASC, f2.id ASC LIMIT 1) as hero_id
                 FROM files f1
                 WHERE stack_id IS NOT NULL AND folder_id = ?1 AND f1.missing_at IS NULL
                 GROUP BY stack_id
                 ORDER BY count DESC",
                vec![rusqlite::types::Value::Integer(fid)],
            ),
            None => (
                "SELECT stack_id, COUNT(*) as count,
                        (SELECT id FROM files f2 WHERE f2.stack_id = f1.stack_id AND f2.missing_at IS NULL ORDER BY f2.stack_order ASC, f2.id ASC LIMIT 1) as hero_id
                 FROM files f1
                 WHERE stack_id IS NOT NULL AND f1.missing_at IS NULL
                 GROUP BY stack_id
                 ORDER BY count DESC",
                vec![],
            ),
        };

        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(&params_vec), |row| {
            Ok(StackSummary {
                stack_id: row.get(0)?,
                count: row.get::<_, i64>(1)? as usize,
                hero_image_id: row.get(2)?,
            })
        })?;

        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// List stack summaries within the current filtered result set.
    ///
    /// The summary hero is the first matching member, so a filter never hides a
    /// matching stack merely because its library-wide hero is outside the result.
    pub fn list_filtered_stacks(
        &self,
        criteria: &SearchCriteria,
    ) -> Result<Vec<StackSummary>, DatabaseError> {
        let (where_clause, params) = Self::build_search_filter(criteria);
        let sql = format!(
            "WITH filtered AS (
                SELECT id, stack_id, stack_order
                FROM files{where_clause}
             ), ranked AS (
                SELECT stack_id, id,
                       COUNT(*) OVER (PARTITION BY stack_id) AS match_count,
                       ROW_NUMBER() OVER (
                           PARTITION BY stack_id
                           ORDER BY stack_order ASC, id ASC
                       ) AS member_rank
                FROM filtered
                WHERE stack_id IS NOT NULL
             )
             SELECT stack_id, match_count, id
             FROM ranked
             WHERE member_rank = 1 AND match_count > 1
             ORDER BY match_count DESC, stack_id ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(&params), |row| {
            Ok(StackSummary {
                stack_id: row.get(0)?,
                count: row.get::<_, i64>(1)? as usize,
                hero_image_id: row.get(2)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Get non-hero images in a stack whose rating is below `min_rating`, for batch culling.
    pub fn get_stack_cull_candidate_ids(
        &self,
        stack_id: &str,
        min_rating: u8,
    ) -> Result<Vec<i64>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id FROM files
             WHERE stack_id = ?1 AND stack_order > 0 AND missing_at IS NULL AND (rating IS NULL OR rating < ?2)",
        )?;
        let rows = stmt.query_map(params![stack_id, min_rating as i64], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    // --- Pipeline Cleanup Queue ---

    /// Enqueue a source file for delayed cleanup.
    pub fn enqueue_cleanup(
        &self,
        source_path: &str,
        target_file_id: i64,
        grace_period_hours: i32,
        source_size_bytes: i64,
        source_hash: &str,
    ) -> Result<i64, DatabaseError> {
        let created_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let scheduled_delete_at = created_at + (grace_period_hours.max(0) as i64 * 3600);

        self.conn.execute(
            "INSERT INTO pipeline_cleanup_queue (source_file_path, target_file_id, scheduled_delete_at, created_at, status, source_size_bytes, source_hash)
             VALUES (?1, ?2, ?3, ?4, 'pending', ?5, ?6)
             ON CONFLICT(source_file_path) DO UPDATE SET
                 scheduled_delete_at = excluded.scheduled_delete_at,
                 status = 'pending',
                 source_size_bytes = excluded.source_size_bytes,
                 source_hash = excluded.source_hash",
            params![source_path, target_file_id, scheduled_delete_at, created_at, source_size_bytes, source_hash],
        )?;

        Ok(self.conn.last_insert_rowid())
    }

    /// List pending cleanup items that are due for deletion.
    pub fn list_due_cleanups(
        &self,
        now_timestamp: i64,
    ) -> Result<Vec<CleanupQueueItem>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, source_file_path, target_file_id, scheduled_delete_at, created_at, status, source_size_bytes, source_hash
             FROM pipeline_cleanup_queue
             WHERE status = 'pending' AND scheduled_delete_at <= ?1
             ORDER BY scheduled_delete_at ASC",
        )?;
        let rows = stmt.query_map([now_timestamp], |row| {
            Ok(CleanupQueueItem {
                id: row.get(0)?,
                source_file_path: row.get(1)?,
                target_image_id: row.get(2)?,
                scheduled_delete_at: row.get(3)?,
                created_at: row.get(4)?,
                status: row.get(5)?,
                source_size_bytes: row.get(6)?,
                source_hash: row.get(7)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Update status of a cleanup queue item.
    pub fn update_cleanup_status(&self, id: i64, status: &str) -> Result<(), DatabaseError> {
        self.conn.execute(
            "UPDATE pipeline_cleanup_queue SET status = ?1 WHERE id = ?2",
            params![status, id],
        )?;
        Ok(())
    }

    /// Get current cleanup queue list with limit.
    pub fn get_cleanup_queue(&self, limit: usize) -> Result<Vec<CleanupQueueItem>, DatabaseError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, source_file_path, target_file_id, scheduled_delete_at, created_at, status
             FROM pipeline_cleanup_queue
             ORDER BY id DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |row| {
            Ok(CleanupQueueItem {
                id: row.get(0)?,
                source_file_path: row.get(1)?,
                target_image_id: row.get(2)?,
                scheduled_delete_at: row.get(3)?,
                created_at: row.get(4)?,
                status: row.get(5)?,
                source_size_bytes: None,
                source_hash: None,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Insert a new storage root record.
    pub fn create_storage_root(&self, root: &StorageRoot) -> Result<(), DatabaseError> {
        self.conn.execute(
            "INSERT INTO storage_roots (root_uuid, display_name, root_type, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                root.root_uuid,
                root.display_name,
                root.root_type,
                root.created_at,
                root.updated_at
            ],
        )?;
        Ok(())
    }

    /// Retrieve a storage root by its unique UUID.
    pub fn get_storage_root(&self, root_uuid: &str) -> Result<Option<StorageRoot>, DatabaseError> {
        let mut stmt = self.conn.prepare(
            "SELECT root_uuid, display_name, root_type, created_at, updated_at
             FROM storage_roots WHERE root_uuid = ?1",
        )?;
        let mut rows = stmt.query([root_uuid])?;
        if let Some(row) = rows.next()? {
            Ok(Some(StorageRoot {
                root_uuid: row.get(0)?,
                display_name: row.get(1)?,
                root_type: row.get(2)?,
                created_at: row.get(3)?,
                updated_at: row.get(4)?,
            }))
        } else {
            Ok(None)
        }
    }

    /// List all registered storage roots ordered by creation time.
    pub fn list_storage_roots(&self) -> Result<Vec<StorageRoot>, DatabaseError> {
        let mut stmt = self.conn.prepare(
            "SELECT root_uuid, display_name, root_type, created_at, updated_at
             FROM storage_roots ORDER BY created_at ASC, root_uuid ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(StorageRoot {
                root_uuid: row.get(0)?,
                display_name: row.get(1)?,
                root_type: row.get(2)?,
                created_at: row.get(3)?,
                updated_at: row.get(4)?,
            })
        })?;
        let mut roots = Vec::new();
        for row in rows {
            roots.push(row?);
        }
        Ok(roots)
    }

    /// Update display name, root type, and updated_at for an existing storage root.
    pub fn update_storage_root(&self, root: &StorageRoot) -> Result<(), DatabaseError> {
        let rows_affected = self.conn.execute(
            "UPDATE storage_roots SET display_name = ?1, root_type = ?2, updated_at = ?3
             WHERE root_uuid = ?4",
            params![
                root.display_name,
                root.root_type,
                root.updated_at,
                root.root_uuid
            ],
        )?;
        if rows_affected == 0 {
            return Err(DatabaseError::StorageRootNotFound(root.root_uuid.clone()));
        }
        Ok(())
    }

    /// Delete a storage root by UUID.
    pub fn delete_storage_root(&self, root_uuid: &str) -> Result<(), DatabaseError> {
        let rows_affected = self.conn.execute(
            "DELETE FROM storage_roots WHERE root_uuid = ?1",
            params![root_uuid],
        )?;
        if rows_affected == 0 {
            return Err(DatabaseError::StorageRootNotFound(root_uuid.to_string()));
        }
        Ok(())
    }

    /// Record an event into the shared change log journal.
    pub fn record_change(
        &self,
        event_type: &str,
        entity_id: i64,
        secondary_id: Option<&str>,
        client_id: &str,
        payload: Option<&str>,
    ) -> Result<i64, DatabaseError> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        self.conn.execute(
            "INSERT INTO change_log (event_type, entity_id, secondary_id, client_id, payload, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![event_type, entity_id, secondary_id, client_id, payload, now],
        )?;

        Ok(self.conn.last_insert_rowid())
    }

    /// Fetch change log journal entries strictly newer than `after_id`.
    pub fn fetch_changes(
        &self,
        query: &ChangeLogSyncQuery,
    ) -> Result<Vec<ChangeLogEntry>, DatabaseError> {
        let limit = query.limit.clamp(1, 1000);
        let mut entries = Vec::new();

        if let Some(ref exclude_client) = query.exclude_client_id {
            let mut stmt = self.conn.prepare(
                "SELECT id, event_type, entity_id, secondary_id, client_id, payload, created_at
                 FROM change_log
                 WHERE id > ?1 AND client_id != ?2
                 ORDER BY id ASC
                 LIMIT ?3",
            )?;
            let rows = stmt.query_map(
                params![query.after_id, exclude_client, limit as i64],
                |row| {
                    Ok(ChangeLogEntry {
                        id: row.get(0)?,
                        event_type: row.get(1)?,
                        entity_id: row.get(2)?,
                        secondary_id: row.get(3)?,
                        client_id: row.get(4)?,
                        payload: row.get(5)?,
                        created_at: row.get(6)?,
                    })
                },
            )?;
            for row in rows {
                entries.push(row?);
            }
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT id, event_type, entity_id, secondary_id, client_id, payload, created_at
                 FROM change_log
                 WHERE id > ?1
                 ORDER BY id ASC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![query.after_id, limit as i64], |row| {
                Ok(ChangeLogEntry {
                    id: row.get(0)?,
                    event_type: row.get(1)?,
                    entity_id: row.get(2)?,
                    secondary_id: row.get(3)?,
                    client_id: row.get(4)?,
                    payload: row.get(5)?,
                    created_at: row.get(6)?,
                })
            })?;
            for row in rows {
                entries.push(row?);
            }
        }

        Ok(entries)
    }

    /// Returns the maximum change log sequence ID recorded in the journal.
    pub fn get_latest_change_id(&self) -> Result<i64, DatabaseError> {
        let mut stmt = self
            .conn
            .prepare("SELECT COALESCE(MAX(id), 0) FROM change_log")?;
        let max_id: i64 = stmt.query_row([], |row| row.get(0))?;
        Ok(max_id)
    }

    /// Prune old change log entries to manage database size.
    pub fn prune_change_log(
        &self,
        older_than_secs: i64,
        max_keep: usize,
    ) -> Result<usize, DatabaseError> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let min_id_to_keep: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MIN(id), 0) FROM (
                    SELECT id FROM change_log ORDER BY id DESC LIMIT ?1
                )",
                [max_keep as i64],
                |row| row.get(0),
            )
            .unwrap_or(0);

        let deleted = if older_than_secs <= 0 {
            self.conn.execute(
                "DELETE FROM change_log WHERE id < ?1",
                params![min_id_to_keep],
            )?
        } else {
            let cutoff = now.saturating_sub(older_than_secs);
            self.conn.execute(
                "DELETE FROM change_log WHERE created_at <= ?1 AND id < ?2",
                params![cutoff, min_id_to_keep],
            )?
        };

        Ok(deleted)
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        let _ = self.conn.execute("PRAGMA optimize;", []);
    }
}

impl StorageEngine for Database {
    fn dialect(&self) -> DatabaseDialect {
        DatabaseDialect::Sqlite
    }

    fn search_files_cursor_page(
        &self,
        criteria: &SearchCriteria,
    ) -> Result<CursorFilePage, DatabaseError> {
        self.search_files_cursor_page(criteria)
    }

    fn search_gallery_files_cursor_page(
        &self,
        criteria: &SearchCriteria,
    ) -> Result<CursorFilePage, DatabaseError> {
        self.search_gallery_files_cursor_page(criteria)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_database_migrates_to_latest() {
        let db = Database::connect_in_memory().unwrap();
        assert_eq!(db.user_version().unwrap(), LATEST_VERSION);
        assert!(db.path().is_none());
    }

    #[test]
    fn migrations_are_idempotent() {
        // Re-running the runner on an already-migrated DB must be a no-op.
        let mut db = Database::connect_in_memory().unwrap();
        db.migrate().unwrap();
        assert_eq!(db.user_version().unwrap(), LATEST_VERSION);
    }

    #[test]
    fn v23_adds_missing_media_columns_and_seeds_reserved_album_once() {
        let conn = Connection::open_in_memory().unwrap();
        for migration in crate::migrations::MIGRATIONS {
            conn.execute_batch(migration).unwrap();
        }
        // Columns exist and are nullable.
        for (table, column) in [("files", "missing_at"), ("albums", "system_kind")] {
            let notnull: i64 = conn
                .query_row(
                    &format!(
                        "SELECT \"notnull\" FROM pragma_table_info('{table}') WHERE name = '{column}'"
                    ),
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(notnull, 0, "{table}.{column} must be nullable");
        }
        let seeded: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM albums WHERE system_kind = 'missing'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(seeded, 1);
        // A second system album of the same kind is rejected by the unique partial index.
        assert!(conn
            .execute(
                "INSERT INTO albums (name, system_kind) VALUES ('dup', 'missing')",
                [],
            )
            .is_err());
        // The reserved album does not block user albums with normal names.
        conn.execute("INSERT INTO albums (name) VALUES ('User')", [])
            .unwrap();
    }

    #[test]
    fn migration_created_meta_table() {
        let db = Database::connect_in_memory().unwrap();
        assert_eq!(db.meta_get("anything").unwrap(), None);
    }

    #[test]
    fn v19_adds_a_nullable_indexed_motion_score() {
        let conn = Connection::open_in_memory().unwrap();
        for migration in crate::migrations::MIGRATIONS {
            conn.execute_batch(migration).unwrap();
        }

        // The column exists, admits NULL, and carries an index for the facet.
        let nullable: i64 = conn
            .query_row(
                "SELECT \"notnull\" FROM pragma_table_info('files') WHERE name = 'motion_score'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(nullable, 0, "motion_score must remain nullable");

        let indexed: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'index' AND tbl_name = 'files' AND name = 'idx_files_motion_score'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(indexed, 1);

        // An unmeasured file reads back as NULL, not as zero.
        conn.execute("INSERT INTO folders (id, path) VALUES (1, '/tmp/v')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO files (id, folder_id, path, container, size_bytes, modified_at)
             VALUES (1, 1, '/tmp/v/a.mp4', 'mp4', 10, 100)",
            [],
        )
        .unwrap();
        let unmeasured: Option<f64> = conn
            .query_row("SELECT motion_score FROM files WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(unmeasured, None);
    }

    #[test]
    fn v20_rebuilds_files_without_losing_rows_or_child_tables() {
        let conn = Connection::open_in_memory().unwrap();
        for migration in crate::migrations::MIGRATIONS.iter().take(19) {
            conn.execute_batch(migration).unwrap();
        }
        conn.pragma_update(None, "user_version", 19).unwrap();
        conn.execute("INSERT INTO folders (id, path) VALUES (1, '/vault')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO files (id, folder_id, path, container, size_bytes, modified_at, rating)
             VALUES (7, 1, '/vault/a.png', 'png', 10, 100, 8)",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO albums (id, name) VALUES (1, 'A')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO album_files (album_id, file_id) VALUES (1, 7)",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO tags (id, name) VALUES (1, 't')", [])
            .unwrap();
        conn.execute("INSERT INTO file_tags (file_id, tag_id) VALUES (7, 1)", [])
            .unwrap();
        conn.execute(
            "INSERT INTO file_embeddings (file_id, model_id, dimensions, embedding)
             VALUES (7, 'm', 2, x'0000803f0000803f')",
            [],
        )
        .unwrap();
        drop(conn);

        let path = std::env::temp_dir().join(format!("omera-v20-{}.db", uuid::Uuid::new_v4()));
        {
            // Recreate the same v19 database on disk so the real open path runs.
            let conn = Connection::open(&path).unwrap();
            for migration in crate::migrations::MIGRATIONS.iter().take(19) {
                conn.execute_batch(migration).unwrap();
            }
            conn.pragma_update(None, "user_version", 19).unwrap();
            conn.execute("INSERT INTO folders (id, path) VALUES (1, '/vault')", [])
                .unwrap();
            conn.execute(
                "INSERT INTO files (id, folder_id, path, container, size_bytes, modified_at, rating)
                 VALUES (7, 1, '/vault/a.png', 'png', 10, 100, 8)",
                [],
            )
            .unwrap();
            conn.execute("INSERT INTO albums (id, name) VALUES (1, 'A')", [])
                .unwrap();
            conn.execute(
                "INSERT INTO album_files (album_id, file_id) VALUES (1, 7)",
                [],
            )
            .unwrap();
            conn.execute("INSERT INTO tags (id, name) VALUES (1, 't')", [])
                .unwrap();
            conn.execute("INSERT INTO file_tags (file_id, tag_id) VALUES (7, 1)", [])
                .unwrap();
            conn.execute(
                "INSERT INTO file_embeddings (file_id, model_id, dimensions, embedding)
                 VALUES (7, 'm', 2, x'0000803f0000803f')",
                [],
            )
            .unwrap();
        }

        let db = Database::connect(&path).unwrap();
        assert_eq!(db.user_version().unwrap(), LATEST_VERSION);

        // The row survives the rebuild with its curation intact, and children
        // were not cascade-deleted by the table swap.
        let file = db.get_file_by_id(7).unwrap().expect("file survives v20");
        assert_eq!(file.folder_id, Some(1));
        assert_eq!(file.rating, Some(8));
        assert!(file.notes.is_none());
        for table in ["album_files", "file_tags", "file_embeddings"] {
            let count: i64 = db
                .conn
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(count, 1, "{table} must survive the files rebuild");
        }

        // folder_id became nullable and removing the folder files the item
        // into the Inbox rather than deleting it.
        db.remove_folder(1).unwrap();
        assert_eq!(db.get_file_by_id(7).unwrap().unwrap().folder_id, None);
        drop(db);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn content_hash_lookup_backfill_and_reassignment() {
        let db = Database::connect_in_memory().unwrap();
        let vault = db.add_folder("/vault").unwrap();
        let mut a = image(vault.id, "/vault/a.png");
        a.content_hash = Some("abc123".into());
        let a_id = db.upsert_file(&a).unwrap();
        let b_id = db.upsert_file(&image(vault.id, "/vault/b.png")).unwrap();

        // The point lookup finds only the row that carries the hash.
        assert_eq!(
            db.find_file_by_content_hash("abc123").unwrap().unwrap().id,
            Some(a_id)
        );
        assert!(db.find_file_by_content_hash("missing").unwrap().is_none());

        // The backfill queue returns only unhashed rows, in id order, paginated.
        assert_eq!(
            db.list_files_without_content_hash(None, 10).unwrap(),
            vec![(b_id, "/vault/b.png".to_string())]
        );
        db.set_file_content_hash(b_id, Some("def456")).unwrap();
        assert!(db
            .list_files_without_content_hash(None, 10)
            .unwrap()
            .is_empty());
        assert_eq!(
            db.find_file_by_content_hash("def456").unwrap().unwrap().id,
            Some(b_id)
        );

        // Re-upserting the same path without a hash must not erase one.
        db.upsert_file(&image(vault.id, "/vault/b.png")).unwrap();
        assert!(db.find_file_by_content_hash("def456").unwrap().is_some());
    }

    #[test]
    fn filing_an_inbox_item_changes_no_path() {
        let db = Database::connect_in_memory().unwrap();
        let vault = db.add_folder("/vault").unwrap();
        let mut item = image(vault.id, "/vault/capture.png");
        item.folder_id = None;
        let id = db.upsert_file(&item).unwrap();
        assert_eq!(db.count_unfiled().unwrap(), 1);

        assert!(db.file_into_folder(id, vault.id).unwrap());
        let filed = db.get_file_by_id(id).unwrap().unwrap();
        assert_eq!(filed.folder_id, Some(vault.id));
        assert_eq!(filed.path, "/vault/capture.png");
        assert_eq!(db.count_unfiled().unwrap(), 0);

        // A missing folder is an error, not a silent unfile.
        assert!(matches!(
            db.file_into_folder(id, 9999),
            Err(DatabaseError::FolderNotFound(9999))
        ));
    }

    #[test]
    fn smart_folders_crud_and_unique_names() {
        let db = Database::connect_in_memory().unwrap();
        let created = db
            .create_smart_folder(
                "Wide Flux",
                "width:>=2000 model:flux",
                Some("modified_at"),
                Some("desc"),
                Some("star"),
            )
            .unwrap();
        assert_eq!(
            created.grammar_version,
            omera_domain::SMART_FOLDER_GRAMMAR_VERSION
        );
        assert_eq!(created.name, "Wide Flux");

        assert!(matches!(
            db.create_smart_folder("Wide Flux", "rating:>=5", None, None, None),
            Err(DatabaseError::DuplicateSmartFolderName(_))
        ));
        assert!(matches!(
            db.create_smart_folder("  ", "x", None, None, None),
            Err(DatabaseError::BlankSmartFolderName)
        ));

        let updated = db
            .update_smart_folder(created.id, "Narrow Flux", "model:flux", None, None, None)
            .unwrap();
        assert_eq!(updated.name, "Narrow Flux");
        assert!(updated.sort_field.is_none());

        let copy = db
            .duplicate_smart_folder(created.id, "Narrow Flux copy")
            .unwrap();
        assert_eq!(copy.query, "model:flux");
        assert_ne!(copy.id, created.id);
        assert_eq!(db.list_smart_folders().unwrap().len(), 2);

        db.delete_smart_folder(created.id).unwrap();
        assert_eq!(db.list_smart_folders().unwrap().len(), 1);
        assert!(matches!(
            db.delete_smart_folder(created.id),
            Err(DatabaseError::SmartFolderNotFound(_))
        ));
    }

    #[test]
    fn folder_tags_inherit_exactly_once_across_a_nested_path() {
        let db = Database::connect_in_memory().unwrap();
        let a = db.add_folder_with_parent("/a", "managed", None).unwrap();
        let b = db
            .add_folder_with_parent("/a/b", "managed", Some(a.id))
            .unwrap();
        let c = db
            .add_folder_with_parent("/a/b/c", "managed", Some(b.id))
            .unwrap();

        let brand = db.create_tag("Brand refresh", None).unwrap();
        let shared = db.create_tag("shared", None).unwrap();

        // A folder's own tags are direct for the items it holds; inheritance is
        // what carries a tag down from an ancestor. C itself carries no folder
        // tag, so a tag set on A and B must arrive exactly once.
        db.add_folder_tag(a.id, brand.id).unwrap();
        db.set_folder_inherit_tags(a.id, true).unwrap();
        db.add_folder_tag(b.id, brand.id).unwrap();
        db.set_folder_inherit_tags(b.id, true).unwrap();
        // Re-running an import must not duplicate a folder tag.
        db.add_folder_tag(b.id, brand.id).unwrap();
        assert_eq!(db.list_folder_tags(b.id).unwrap().len(), 1);
        db.add_folder_tag(c.id, shared.id).unwrap();

        let file = image(c.id, "/a/b/c/ref.png");
        let file_id = db.upsert_file(&file).unwrap();

        let (direct, inherited) = db.file_tag_breakdown(file_id).unwrap();
        assert_eq!(
            direct.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            vec!["shared"],
            "C's own folder tag is direct"
        );
        assert_eq!(
            inherited
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Brand refresh"],
            "inherited from both ancestors, once"
        );
        assert_eq!(db.effective_tag_counts().unwrap()[&brand.id], 1);

        // Inheritance is per folder: turning it off above C removes the
        // inherited tag without touching what is applied directly.
        db.set_folder_inherit_tags(a.id, false).unwrap();
        db.set_folder_inherit_tags(b.id, false).unwrap();
        let (direct, inherited) = db.file_tag_breakdown(file_id).unwrap();
        assert_eq!(direct.len(), 1);
        assert!(
            inherited.is_empty(),
            "inheritance off leaves direct tags only"
        );
        assert_eq!(db.effective_tag_counts().unwrap()[&brand.id], 0);
        assert_eq!(db.effective_tag_counts().unwrap()[&shared.id], 1);
    }

    #[test]
    fn upsert_preserves_an_existing_motion_score() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/tmp/motion").unwrap();

        let mut file = image(folder.id, "/tmp/motion/clip.mp4");
        file.container = Container::Mp4;
        file.motion_score = Some(42.5);
        db.upsert_file(&file).unwrap();
        assert_eq!(
            db.get_file_by_path("/tmp/motion/clip.mp4")
                .unwrap()
                .unwrap()
                .motion_score,
            Some(42.5)
        );

        // A rescan re-reads metadata and passes no score; the measurement
        // must survive rather than being wiped by the upsert.
        let mut rescan = image(folder.id, "/tmp/motion/clip.mp4");
        rescan.container = Container::Mp4;
        rescan.size_bytes = 99;
        rescan.motion_score = None;
        db.upsert_file(&rescan).unwrap();

        let reloaded = db
            .get_file_by_path("/tmp/motion/clip.mp4")
            .unwrap()
            .unwrap();
        assert_eq!(reloaded.size_bytes, 99, "rescan should update size");
        assert_eq!(
            reloaded.motion_score,
            Some(42.5),
            "rescan must not clear a measured motion score"
        );
    }

    #[test]
    fn set_file_motion_score_rejects_out_of_range_values() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/tmp/motion-range").unwrap();
        let mut file = image(folder.id, "/tmp/motion-range/a.mp4");
        file.container = Container::Mp4;
        let file_id = db.upsert_file(&file).unwrap();

        for bad in [-0.1, 100.1, f64::NAN, f64::INFINITY] {
            assert!(
                matches!(
                    db.set_file_motion_score(file_id, None, bad),
                    Err(DatabaseError::InvalidMotionScore(_))
                ),
                "{bad} should be rejected"
            );
        }

        // The boundaries themselves are valid.
        assert!(db.set_file_motion_score(file_id, None, 0.0).unwrap());
        assert!(db.set_file_motion_score(file_id, None, 100.0).unwrap());
    }

    #[test]
    fn set_file_motion_score_drops_a_write_that_raced_a_file_change() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/tmp/motion-race").unwrap();
        let mut file = image(folder.id, "/tmp/motion-race/clip.mp4");
        file.container = Container::Mp4;
        file.modified_at = 1000;
        let file_id = db.upsert_file(&file).unwrap();

        // The score was computed from the bytes at modified_at 1000; the row
        // has since moved on, so the measurement describes different pixels.
        assert!(!db.set_file_motion_score(file_id, Some(999), 55.0).unwrap());
        assert_eq!(
            db.get_file_by_id(file_id).unwrap().unwrap().motion_score,
            None,
            "a stale write must not be stored"
        );

        assert!(db.set_file_motion_score(file_id, Some(1000), 55.0).unwrap());
        assert_eq!(
            db.get_file_by_id(file_id).unwrap().unwrap().motion_score,
            Some(55.0)
        );
    }

    #[test]
    fn list_unscored_videos_covers_only_videos_without_a_score() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/tmp/unscored").unwrap();

        let mut scored_video = image(folder.id, "/tmp/unscored/scored.mp4");
        scored_video.container = Container::Mp4;
        scored_video.motion_score = Some(12.0);
        db.upsert_file(&scored_video).unwrap();

        let mut unscored_video = image(folder.id, "/tmp/unscored/unscored.webm");
        unscored_video.container = Container::Webm;
        db.upsert_file(&unscored_video).unwrap();

        let mut unscored_video_two = image(folder.id, "/tmp/unscored/second.mp4");
        unscored_video_two.container = Container::Mp4;
        db.upsert_file(&unscored_video_two).unwrap();

        // Images are never candidates, even without a score.
        let mut still_image = image(folder.id, "/tmp/unscored/still.png");
        still_image.container = Container::Png;
        db.upsert_file(&still_image).unwrap();

        let found = db.list_unscored_videos(None, 10).unwrap();
        let paths: Vec<&str> = found.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(found.len(), 2);
        assert!(paths.contains(&"/tmp/unscored/unscored.webm"));
        assert!(paths.contains(&"/tmp/unscored/second.mp4"));
        assert!(!paths.contains(&"/tmp/unscored/scored.mp4"));
        assert!(!paths.contains(&"/tmp/unscored/still.png"));
    }

    #[test]
    fn list_unscored_videos_advances_past_undecodable_clips() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/tmp/paging").unwrap();

        for name in ["a.mp4", "b.mp4", "c.mp4"] {
            let mut file = image(folder.id, &format!("/tmp/paging/{name}"));
            file.container = Container::Mp4;
            db.upsert_file(&file).unwrap();
        }

        // A clip that never decodes keeps motion_score NULL. Without a cursor
        // the sweep would hand back a.mp4 forever and never reach b or c.
        let first_page = db.list_unscored_videos(None, 1).unwrap();
        assert_eq!(first_page.len(), 1);
        assert_eq!(first_page[0].path, "/tmp/paging/a.mp4");

        let second_page = db
            .list_unscored_videos(Some(first_page[0].id.unwrap()), 1)
            .unwrap();
        assert_eq!(second_page[0].path, "/tmp/paging/b.mp4");

        let third_page = db
            .list_unscored_videos(Some(second_page[0].id.unwrap()), 1)
            .unwrap();
        assert_eq!(third_page[0].path, "/tmp/paging/c.mp4");

        let past_end = db
            .list_unscored_videos(Some(third_page[0].id.unwrap()), 1)
            .unwrap();
        assert!(past_end.is_empty(), "the cursor terminates the walk");
    }

    #[test]
    fn list_unscored_videos_rejects_a_zero_limit() {
        let db = Database::connect_in_memory().unwrap();
        assert!(matches!(
            db.list_unscored_videos(None, 0),
            Err(DatabaseError::ZeroResultLimit)
        ));
    }

    #[test]
    fn file_database_persists_and_tracks_path() {
        let dir = std::env::temp_dir().join(format!("omera-storage-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.db");

        {
            let db = Database::connect(&path).unwrap();
            assert_eq!(db.path(), Some(path.as_path()));
            assert_eq!(db.user_version().unwrap(), LATEST_VERSION);
        }

        // Reopening the same file sees the persisted schema.
        let db = Database::connect(&path).unwrap();
        assert_eq!(db.user_version().unwrap(), LATEST_VERSION);

        // Drop the connection so SQLite releases its file locks before the
        // directory is removed (required on Windows).
        drop(db);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // --- Folder repository ---

    fn image(folder_id: i64, path: &str) -> ImageFile {
        ImageFile {
            id: None,
            folder_id: Some(folder_id),
            path: path.to_string(),
            size_bytes: 1,
            modified_at: 1,
            container: Container::Png,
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
        }
    }

    #[test]
    fn folder_crud_roundtrip() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/tmp/img").unwrap();
        assert_eq!(folder.path, "/tmp/img");
        assert!(folder.id > 0);
        assert!(!folder.added_at.is_empty());

        assert_eq!(db.list_folders().unwrap(), vec![folder.clone()]);
        assert_eq!(
            db.find_folder_by_path("/tmp/img").unwrap(),
            Some(folder.clone())
        );
        assert_eq!(db.find_folder_by_path("/nope").unwrap(), None);

        db.remove_folder(folder.id).unwrap();
        assert!(db.list_folders().unwrap().is_empty());
    }

    #[test]
    fn add_folder_rejects_duplicate_path() {
        let db = Database::connect_in_memory().unwrap();
        db.add_folder("/dup").unwrap();
        let err = db.add_folder("/dup").unwrap_err();
        assert!(matches!(err, DatabaseError::Sqlite(_)));
    }

    #[test]
    fn remove_missing_folder_errors() {
        let db = Database::connect_in_memory().unwrap();
        assert!(matches!(
            db.remove_folder(42),
            Err(DatabaseError::FolderNotFound(42))
        ));
    }

    // --- File repository ---

    #[test]
    fn file_upsert_and_list() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();

        let id_a = db.upsert_file(&image(folder.id, "/img/a.png")).unwrap();
        let id_b = db.upsert_file(&image(folder.id, "/img/b.png")).unwrap();
        assert_ne!(id_a, id_b);

        let files = db.list_files(folder.id).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "/img/a.png");
        assert_eq!(files[0].id, Some(id_a));
        assert_eq!(files[0].container, Container::Png);
        assert_eq!(files[1].path, "/img/b.png");

        assert_eq!(db.count_files(folder.id).unwrap(), 2);
    }

    #[test]
    fn file_upsert_is_idempotent_by_path() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();

        let mut file = image(folder.id, "/img/a.png");
        file.size_bytes = 100;
        let first = db.upsert_file(&file).unwrap();

        file.size_bytes = 200;
        let second = db.upsert_file(&file).unwrap();
        assert_eq!(first, second, "re-upserting the same path keeps one row");

        let files = db.list_files(folder.id).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].size_bytes, 200);
    }

    #[test]
    fn transformed_metadata_and_path_commit_together_without_replacing_curation() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();
        let mut source = image(folder.id, "/img/private.png");
        source.metadata = Some(ExtractedMetadata {
            prompt: Some("private".into()),
            ..Default::default()
        });
        source.rating = Some(8);
        source.is_favorite = true;
        source.is_nsfw = true;
        let id = db.upsert_file(&source).unwrap();
        let tag = db.create_tag("curated", None).unwrap();
        db.tag_file(id, tag.id).unwrap();
        let album = db.create_album("curated", None).unwrap();
        db.add_file_to_album(album.id, id).unwrap();
        let mut derivative = image(folder.id, "/img/clean.png");
        derivative.size_bytes = 123;
        // An unrelated caller's defaults must not overwrite manual curation.
        db.update_file_transformed_with_metadata(id, &derivative)
            .unwrap();
        let updated = db.get_file_by_id(id).unwrap().unwrap();
        assert_eq!(updated.path, derivative.path);
        assert_eq!(updated.size_bytes, 123);
        assert!(updated.metadata.is_none());
        assert_eq!(updated.rating, Some(8));
        assert!(updated.is_favorite && updated.is_nsfw);
        assert_eq!(db.get_file_tags(id).unwrap()[0].id, tag.id);
        assert_eq!(db.list_album_files(album.id).unwrap()[0].id, Some(id));

        derivative.path = "/img/rejected.png".into();
        derivative.metadata = source.metadata;
        db.connection().execute_batch("CREATE TRIGGER reject_transform BEFORE UPDATE ON files BEGIN SELECT RAISE(ABORT, 'injected'); END;").unwrap();
        assert!(db
            .update_file_transformed_with_metadata(id, &derivative)
            .is_err());
        assert_eq!(db.get_file_by_id(id).unwrap().unwrap(), updated);
    }

    #[test]
    fn transformed_snapshot_rejects_stale_paths_and_preserves_newer_curation() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/synthetic").unwrap();
        let source = image(folder.id, "/synthetic/source.png");
        let id = db.upsert_file(&source).unwrap();
        let mut derivative = source.clone();
        derivative.path = "/synthetic/derivative.png".into();
        db.set_file_rating(id, Some(5)).unwrap();
        assert!(db
            .update_file_transformed_if_current(id, &source, &derivative)
            .unwrap());
        let current = db.get_file_by_id(id).unwrap().unwrap();
        assert_eq!(current.rating, Some(5));
        assert_eq!(current.path, derivative.path);
        assert!(!db
            .update_file_transformed_if_current(id, &source, &source)
            .unwrap());
        assert_eq!(db.get_file_by_id(id).unwrap().unwrap(), current);
        db.delete_file_by_id(id).unwrap();
        assert!(!db
            .update_file_transformed_if_current(id, &current, &source)
            .unwrap());
    }

    #[test]
    fn upsert_existing_path_returns_actual_id_after_intervening_inserts() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();

        let file_a = image(folder.id, "/img/a.png");
        let id_a = db.upsert_file(&file_a).unwrap();

        let file_b = image(folder.id, "/img/b.png");
        let id_b = db.upsert_file(&file_b).unwrap();
        assert_ne!(id_a, id_b);

        let file_c = image(folder.id, "/img/c.png");
        let id_c = db.upsert_file(&file_c).unwrap();
        assert_ne!(id_a, id_c);
        assert_ne!(id_b, id_c);

        // Upsert existing file_a after intervening inserts must return id_a, not id_c
        let mut updated_a = file_a.clone();
        updated_a.size_bytes = 9999;
        let returned_id_a = db.upsert_file(&updated_a).unwrap();
        assert_eq!(
            returned_id_a, id_a,
            "Upserting existing file A must return A's row ID"
        );

        // Upsert existing file_b after intervening update must return id_b
        let mut updated_b = file_b.clone();
        updated_b.size_bytes = 8888;
        let returned_id_b = db.upsert_file(&updated_b).unwrap();
        assert_eq!(
            returned_id_b, id_b,
            "Upserting existing file B must return B's row ID"
        );

        // Verify downstream associations (tag, album, cleanup queue) attach to the correct row
        let tag = db.create_tag("test_tag", None).unwrap();
        db.tag_file(returned_id_a, tag.id).unwrap();
        let a_tags = db.get_file_tags(id_a).unwrap();
        assert_eq!(a_tags.len(), 1);
        assert_eq!(a_tags[0].name, "test_tag");

        let b_tags = db.get_file_tags(id_b).unwrap();
        assert_eq!(b_tags.len(), 0, "File B must not receive File A's tag");

        let album = db.create_album("test_album", None).unwrap();
        db.add_file_to_album(album.id, returned_id_a).unwrap();
        let album_files = db.list_album_files(album.id).unwrap();
        assert_eq!(album_files.len(), 1);
        assert_eq!(album_files[0].id, Some(id_a));

        db.enqueue_cleanup("/source/a.png", returned_id_a, 0, 100, "hash_a")
            .unwrap();
        let pending = db.list_due_cleanups(i64::MAX).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].target_image_id, id_a);
    }

    #[test]
    fn filesystem_change_journal_coalesces_and_acknowledges_paths() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();
        db.record_filesystem_changes(&[
            FilesystemChange {
                folder_id: folder.id,
                path: "/img/a.png".to_string(),
                event_kind: "create".to_string(),
                observed_at: 10,
            },
            FilesystemChange {
                folder_id: folder.id,
                path: "/img/a.png".to_string(),
                event_kind: "modify".to_string(),
                observed_at: 20,
            },
        ])
        .unwrap();

        let changes = db.list_filesystem_changes(10).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].event_kind, "modify");
        assert_eq!(changes[0].observed_at, 20);
        db.delete_filesystem_changes(&changes).unwrap();
        assert!(db.list_filesystem_changes(10).unwrap().is_empty());
    }

    #[test]
    fn delete_files_under_path_preserves_sibling_prefixes() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();
        db.upsert_files(&[
            image(folder.id, "/img/set/a.png"),
            image(folder.id, "/img/set/nested/b.png"),
            image(folder.id, "/img/set-other/c.png"),
        ])
        .unwrap();

        assert_eq!(
            db.delete_files_under_path(folder.id, "/img/set", '/')
                .unwrap(),
            2
        );
        let files = db.list_files(folder.id).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "/img/set-other/c.png");
    }

    #[test]
    fn metadata_roundtrips_through_json_column() {
        use omera_domain::MetadataFormat;

        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();
        let meta = ExtractedMetadata {
            format: MetadataFormat::A1111,
            parameters: Some("a masterpiece, Steps: 20, Seed: 123".to_string()),
            raw: None,
            prompt: Some("a masterpiece".to_string()),
            negative_prompt: Some("blurry".to_string()),
            width: Some(512),
            height: Some(768),
            seed: Some("123".to_string()),
            steps: Some(20),
            cfg_scale: Some(7.0),
            sampler: Some("DPM++ 2M Karras".to_string()),
            model_name: Some("dreamshaper".to_string()),
            model_hash: Some("abc123".to_string()),
            duration_seconds: None,
            fps: None,
            video_codec: None,
            ..Default::default()
        };

        let mut file = image(folder.id, "/img/a.png");
        file.metadata = Some(meta.clone());
        db.upsert_file(&file).unwrap();

        let files = db.list_files(folder.id).unwrap();
        assert_eq!(files[0].metadata, Some(meta));
    }

    #[test]
    fn remove_folder_cascades_to_files() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();
        db.upsert_file(&image(folder.id, "/img/a.png")).unwrap();

        db.remove_folder(folder.id).unwrap();
        assert!(db.list_files(folder.id).unwrap().is_empty());
    }

    #[test]
    fn mark_files_missing_not_in_marks_orphans() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();
        db.upsert_file(&image(folder.id, "/img/a.png")).unwrap();
        db.upsert_file(&image(folder.id, "/img/b.png")).unwrap();

        let removed = db
            .mark_files_missing_not_in(
                folder.id,
                &["/img/a.png".to_string()],
                "2026-01-01T00:00:00Z",
            )
            .unwrap();
        assert_eq!(removed, 1);

        let files = db.list_files(folder.id).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "/img/a.png");
        let missing = db.list_missing_files_page(10, 0).unwrap();
        assert_eq!(missing.items.len(), 1);
        assert_eq!(missing.items[0].path, "/img/b.png");
        assert_eq!(
            missing.items[0].missing_at.as_deref(),
            Some("2026-01-01T00:00:00Z")
        );
    }

    #[test]
    fn mark_files_missing_by_paths_is_scoped_to_folder() {
        let db = Database::connect_in_memory().unwrap();
        let first = db.add_folder("/first").unwrap();
        let second = db.add_folder("/second").unwrap();
        db.upsert_file(&image(first.id, "/first/a.png")).unwrap();
        db.upsert_file(&image(first.id, "/first/b.png")).unwrap();
        db.upsert_file(&image(second.id, "/second/a.png")).unwrap();

        let removed = db
            .mark_files_missing_by_paths(
                first.id,
                &["/first/a.png".to_string(), "/second/a.png".to_string()],
                "2026-01-01T00:00:00Z",
            )
            .unwrap();

        assert_eq!(removed, 1);
        assert_eq!(db.list_files(first.id).unwrap().len(), 1);
        assert_eq!(db.list_files(second.id).unwrap().len(), 1);
        let missing = db.list_missing_files_page(10, 0).unwrap();
        assert_eq!(missing.items.len(), 1);
        assert_eq!(missing.items[0].path, "/first/a.png");
    }

    #[test]
    fn missing_rows_are_hidden_from_views_and_restored_by_upsert() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/library").unwrap();
        let a_id = db.upsert_file(&image(folder.id, "/library/a.png")).unwrap();
        let b_id = db.upsert_file(&image(folder.id, "/library/b.png")).unwrap();
        db.set_file_rating(a_id, Some(9)).unwrap();
        db.set_file_favorite(a_id, true).unwrap();
        let tag = db.create_tag("keep", None).unwrap();
        db.tag_file(a_id, tag.id).unwrap();
        let album = db.create_album("Favorites", None).unwrap();
        db.add_file_to_album(album.id, a_id).unwrap();
        db.stack_images(&[a_id, b_id], Some("stack-1")).unwrap();

        let missing = db
            .mark_file_missing_by_path("/library/a.png", "2026-01-02T03:04:05Z")
            .unwrap();
        assert_eq!(missing, 1);

        // Regular views and counts exclude missing rows.
        assert_eq!(db.count_all_files().unwrap(), 1);
        assert_eq!(db.count_files(folder.id).unwrap(), 1);
        assert_eq!(db.list_files(folder.id).unwrap().len(), 1);
        assert!(db
            .search_files(&SearchCriteria::default())
            .unwrap()
            .iter()
            .all(|file| file.id != Some(a_id)));
        assert_eq!(db.get_file_by_path("/library/a.png").unwrap(), None);
        assert_eq!(
            db.get_file_by_id(a_id)
                .unwrap()
                .unwrap()
                .missing_at
                .as_deref(),
            Some("2026-01-02T03:04:05Z")
        );
        assert_eq!(db.get_library_summary_counts().unwrap(), (1, 0, 0));
        assert_eq!(
            db.get_folder_file_counts().unwrap().get(&folder.id),
            Some(&1)
        );
        assert_eq!(db.effective_tag_counts().unwrap().get(&tag.id), Some(&0));
        assert_eq!(
            db.tag_counts().unwrap().get(&tag.id).copied().unwrap_or(0),
            0
        );
        assert_eq!(db.album_counts().unwrap().get(&album.id), Some(&0));
        assert!(db.list_album_files(album.id).unwrap().is_empty());
        assert_eq!(db.count_album_files(album.id).unwrap(), 0);
        assert_eq!(db.get_stack_members("stack-1").unwrap().len(), 1);
        assert_eq!(db.list_distinct_models().unwrap().len(), 0);
        assert_eq!(db.get_prompt_insights(10).unwrap().total_analyzed, 0);
        assert_eq!(db.get_prompt_stats(false, 10).unwrap().len(), 0);
        assert_eq!(db.get_checkpoint_models().unwrap().len(), 0);
        assert_eq!(db.list_unscored_videos(None, 10).unwrap().len(), 0);
        assert_eq!(
            db.list_files_without_content_hash(None, 10).unwrap().len(),
            1
        );
        assert_eq!(db.list_album_files(album.id).unwrap().len(), 0);
        assert_eq!(db.get_embedding_index_stats("m").unwrap().1, 1);

        // The missing album lists the marked row with its curation intact.
        let missing_album = db.ensure_system_album("missing").unwrap();
        let missing_rows = db.list_album_files(missing_album.id).unwrap();
        assert_eq!(missing_rows.len(), 1);
        assert_eq!(missing_rows[0].id, Some(a_id));
        assert_eq!(missing_rows[0].rating, Some(9));
        assert!(missing_rows[0].is_favorite);
        assert_eq!(db.count_album_files(missing_album.id).unwrap(), 1);
        assert_eq!(db.album_counts().unwrap().get(&missing_album.id), Some(&1));
        assert_eq!(
            db.list_albums().unwrap().len(),
            1,
            "system album is not a user album"
        );
        assert_eq!(
            db.get_album(missing_album.id)
                .unwrap()
                .unwrap()
                .system_kind
                .as_deref(),
            Some("missing")
        );
        assert!(matches!(
            db.rename_album(missing_album.id, "Renamed"),
            Err(DatabaseError::SystemAlbumReadOnly(_))
        ));
        assert!(matches!(
            db.delete_album(missing_album.id),
            Err(DatabaseError::SystemAlbumReadOnly(_))
        ));
        assert!(matches!(
            db.add_file_to_album(missing_album.id, b_id),
            Err(DatabaseError::SystemAlbumReadOnly(_))
        ));
        assert!(db
            .list_albums()
            .unwrap()
            .iter()
            .all(|album| album.system_kind.is_none()));

        // A missing row cannot be hand-filed into a user album; present rows can.
        let added = db.add_files_to_album(album.id, &[a_id, b_id]).unwrap();
        assert_eq!(added, 1);
        assert_eq!(db.list_album_files(album.id).unwrap()[0].id, Some(b_id));

        // Upserting the same path clears the marker and restores curation,
        // including the album membership the row had before it disappeared.
        let restored_id = db.upsert_file(&image(folder.id, "/library/a.png")).unwrap();
        assert_eq!(restored_id, a_id);
        let restored = db.get_file_by_id(a_id).unwrap().unwrap();
        assert_eq!(restored.missing_at, None);
        assert_eq!(restored.rating, Some(9));
        assert!(restored.is_favorite);
        assert_eq!(db.count_all_files().unwrap(), 2);
        let album_ids: Vec<_> = db
            .list_album_files(album.id)
            .unwrap()
            .into_iter()
            .map(|file| file.id)
            .collect();
        assert!(album_ids.contains(&Some(a_id)));
        assert!(album_ids.contains(&Some(b_id)));
        assert_eq!(db.get_file_tags(a_id).unwrap().len(), 1);
        assert_eq!(db.list_album_files(missing_album.id).unwrap().len(), 0);
    }

    #[test]
    fn missing_rows_can_be_relinked_or_permanently_removed() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/library").unwrap();
        let id = db
            .upsert_file(&image(folder.id, "/library/gone.png"))
            .unwrap();
        let other_id = db
            .upsert_file(&image(folder.id, "/library/present.png"))
            .unwrap();
        let tag = db.create_tag("keep", None).unwrap();
        db.tag_file(id, tag.id).unwrap();
        let album = db.create_album("Refs", None).unwrap();
        db.add_file_to_album(album.id, id).unwrap();
        db.set_file_rating(id, Some(7)).unwrap();
        db.mark_file_missing_by_path("/library/gone.png", "2026-01-01T00:00:00Z")
            .unwrap();

        // Relink rejects a path already indexed by another row.
        assert!(matches!(
            db.relink_missing_file(id, "/library/present.png", 1, 2),
            Err(DatabaseError::DuplicatePath(_))
        ));
        // Relink keeps id and curation, and clears the missing marker.
        db.relink_missing_file(id, "/library/found.png", 123, 456)
            .unwrap();
        let relinked = db.get_file_by_id(id).unwrap().unwrap();
        assert_eq!(relinked.path, "/library/found.png");
        assert_eq!(relinked.size_bytes, 123);
        assert_eq!(relinked.modified_at, 456);
        assert_eq!(relinked.missing_at, None);
        assert_eq!(relinked.rating, Some(7));
        assert_eq!(db.get_file_tags(id).unwrap()[0].id, tag.id);
        assert_eq!(db.list_album_files(album.id).unwrap()[0].id, Some(id));
        // Relink refuses rows that are not missing.
        assert!(matches!(
            db.relink_missing_file(id, "/library/found2.png", 1, 2),
            Err(DatabaseError::FileNotFound(_))
        ));

        // Explicit removal only touches missing rows.
        db.mark_file_missing_by_path("/library/found.png", "2026-01-02T00:00:00Z")
            .unwrap();
        assert_eq!(db.remove_missing_files(&[other_id]).unwrap(), 0);
        assert_eq!(db.remove_missing_files(&[id, other_id]).unwrap(), 1);
        assert!(db.get_file_by_id(id).unwrap().is_none());
        assert!(db.get_file_by_id(other_id).unwrap().is_some());
        // Explicit removal cascades through curation and embeddings.
        db.upsert_file_embedding(other_id, "m", &[1.0, 0.0])
            .unwrap();
        db.mark_file_missing_by_path("/library/present.png", "2026-01-03T00:00:00Z")
            .unwrap();
        assert!(db.remove_missing_file(other_id).unwrap());
        let leftover: i64 = db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM file_embeddings WHERE file_id = ?1",
                [other_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(leftover, 0);
    }

    #[test]
    fn under_path_marking_preserves_sibling_prefixes_without_deleting() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();
        db.upsert_file(&image(folder.id, "/img/set/a.png")).unwrap();
        db.upsert_file(&image(folder.id, "/img/set/nested/b.png"))
            .unwrap();
        db.upsert_file(&image(folder.id, "/img/set-other/c.png"))
            .unwrap();

        assert_eq!(
            db.mark_files_missing_under_path(folder.id, "/img/set", '/', "2026-01-01T00:00:00Z")
                .unwrap(),
            2
        );
        let files = db.list_files(folder.id).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "/img/set-other/c.png");
        assert_eq!(db.count_missing_files().unwrap(), 2);
        assert_eq!(db.list_missing_files_page(10, 0).unwrap().items.len(), 2);
    }

    #[test]
    fn query_files_sorts_and_filters() {
        let db = Database::connect_in_memory().unwrap();
        let f1 = db.add_folder("/folder1").unwrap();
        let f2 = db.add_folder("/folder2").unwrap();

        let mut f1_a = image(f1.id, "/folder1/a.png");
        f1_a.modified_at = 100;
        f1_a.size_bytes = 500;
        f1_a.rating = Some(8);
        f1_a.aesthetic_score = Some(7.5);

        let mut f1_b = image(f1.id, "/folder1/b.png");
        f1_b.modified_at = 200;
        f1_b.size_bytes = 300;
        f1_b.rating = Some(9);
        f1_b.aesthetic_score = None;

        let mut f2_c = image(f2.id, "/folder2/c.png");
        f2_c.modified_at = 150;
        f2_c.size_bytes = 800;
        f2_c.rating = None;
        f2_c.aesthetic_score = Some(8.2);

        db.upsert_files(&[f1_a, f1_b, f2_c]).unwrap();

        // 1. Filter by folder
        let folder1_files = db
            .query_files(Some(f1.id), FileSortField::Path, SortDirection::Asc)
            .unwrap();
        assert_eq!(folder1_files.len(), 2);
        assert_eq!(folder1_files[0].path, "/folder1/a.png");
        assert_eq!(folder1_files[1].path, "/folder1/b.png");

        // 2. All folders (folder_id: None), sorted by modified_at DESC
        let all_by_date_desc = db
            .query_files(None, FileSortField::ModifiedAt, SortDirection::Desc)
            .unwrap();
        assert_eq!(all_by_date_desc.len(), 3);
        assert_eq!(all_by_date_desc[0].path, "/folder1/b.png"); // 200
        assert_eq!(all_by_date_desc[1].path, "/folder2/c.png"); // 150
        assert_eq!(all_by_date_desc[2].path, "/folder1/a.png"); // 100

        // 3. Sorted by size ASC
        let all_by_size = db
            .query_files(None, FileSortField::SizeBytes, SortDirection::Asc)
            .unwrap();
        assert_eq!(all_by_size[0].path, "/folder1/b.png"); // 300
        assert_eq!(all_by_size[1].path, "/folder1/a.png"); // 500
        assert_eq!(all_by_size[2].path, "/folder2/c.png"); // 800

        // 4. Sorted by rating DESC (NULLs last)
        let all_by_rating = db
            .query_files(None, FileSortField::Rating, SortDirection::Desc)
            .unwrap();
        assert_eq!(all_by_rating[0].path, "/folder1/b.png"); // rating 9
        assert_eq!(all_by_rating[1].path, "/folder1/a.png"); // rating 8
        assert_eq!(all_by_rating[2].path, "/folder2/c.png"); // rating None (nulls last)

        // 5. Sorted by aesthetic_score DESC (NULLs last)
        let all_by_aesthetic = db
            .query_files(None, FileSortField::AestheticScore, SortDirection::Desc)
            .unwrap();
        assert_eq!(all_by_aesthetic[0].path, "/folder2/c.png"); // 8.2
        assert_eq!(all_by_aesthetic[1].path, "/folder1/a.png"); // 7.5
        assert_eq!(all_by_aesthetic[2].path, "/folder1/b.png"); // None (nulls last)
    }

    #[test]
    fn rating_updates_and_preservation_on_reupsert() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();
        let id = db.upsert_file(&image(folder.id, "/img/a.png")).unwrap();

        // Initially no rating
        let files = db.list_files(folder.id).unwrap();
        assert_eq!(files[0].rating, None);

        // Set valid rating
        db.set_file_rating(id, Some(7)).unwrap();
        let files = db.list_files(folder.id).unwrap();
        assert_eq!(files[0].rating, Some(7));

        // Invalid rating rejected
        assert!(matches!(
            db.set_file_rating(id, Some(0)),
            Err(DatabaseError::InvalidRating(0))
        ));
        assert!(matches!(
            db.set_file_rating(id, Some(11)),
            Err(DatabaseError::InvalidRating(11))
        ));

        // Setting rating on nonexistent file returns error
        assert!(matches!(
            db.set_file_rating(999, Some(5)),
            Err(DatabaseError::FileNotFound(999))
        ));

        // Re-scanning (upserting without rating) preserves the previously set rating
        let re_scan_file = image(folder.id, "/img/a.png"); // has rating: None
        db.upsert_file(&re_scan_file).unwrap();
        let files = db.list_files(folder.id).unwrap();
        assert_eq!(files[0].rating, Some(7), "re-upsert preserves user rating");

        // Clearing rating with None works
        db.set_file_rating(id, None).unwrap();
        let files = db.list_files(folder.id).unwrap();
        assert_eq!(files[0].rating, None);
    }

    #[test]
    fn file_counts_per_folder_and_total() {
        let db = Database::connect_in_memory().unwrap();
        let f1 = db.add_folder("/f1").unwrap();
        let f2 = db.add_folder("/f2").unwrap();

        assert_eq!(db.count_all_files().unwrap(), 0);

        db.upsert_file(&image(f1.id, "/f1/1.png")).unwrap();
        db.upsert_file(&image(f1.id, "/f1/2.png")).unwrap();
        db.upsert_file(&image(f2.id, "/f2/1.png")).unwrap();

        assert_eq!(db.count_all_files().unwrap(), 3);
        let counts = db.get_folder_file_counts().unwrap();
        assert_eq!(counts.get(&f1.id), Some(&2));
        assert_eq!(counts.get(&f2.id), Some(&1));
    }

    fn sample_meta(
        prompt: &str,
        neg: &str,
        model: &str,
        sampler: &str,
        steps: u32,
        cfg: f64,
        seed: &str,
    ) -> ExtractedMetadata {
        ExtractedMetadata {
            format: omera_domain::MetadataFormat::A1111,
            parameters: None,
            raw: None,
            prompt: Some(prompt.to_string()),
            negative_prompt: Some(neg.to_string()),
            width: Some(512),
            height: Some(768),
            seed: Some(seed.to_string()),
            steps: Some(steps),
            cfg_scale: Some(cfg),
            sampler: Some(sampler.to_string()),
            model_name: Some(model.to_string()),
            model_hash: Some("abc12345".to_string()),
            duration_seconds: None,
            fps: None,
            video_codec: None,
            ..Default::default()
        }
    }

    #[test]
    fn search_files_multi_criteria() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/library").unwrap();

        let mut file1 = image(folder.id, "/library/cyberpunk_cat.png");
        file1.rating = Some(9);
        file1.aesthetic_score = Some(8.5);
        file1.metadata = Some(sample_meta(
            "a neon cyberpunk cat, 8k resolution, photorealistic",
            "blurry, low quality",
            "dreamshaper_xl",
            "Euler a",
            25,
            7.0,
            "12345",
        ));
        if let Some(metadata) = &mut file1.metadata {
            metadata.parameters = Some("large raw parameter block".repeat(100));
            metadata.raw = Some("large workflow graph".repeat(100));
        }
        file1.stack_id = Some("stack-filter-test".to_string());
        file1.stack_order = 2;

        let mut file2 = image(folder.id, "/library/nature_forest.png");
        file2.rating = Some(6);
        file2.aesthetic_score = Some(6.2);
        file2.metadata = Some(sample_meta(
            "serene green forest, river stream, sunlight",
            "ugly, artifacts",
            "realisticVision_v5",
            "DPM++ 2M Karras",
            30,
            5.5,
            "67890",
        ));

        let mut file3 = image(folder.id, "/library/anime_portrait.png");
        file3.rating = Some(8);
        file3.aesthetic_score = Some(7.8);
        file3.metadata = Some(sample_meta(
            "anime girl in city, colorful lights",
            "bad anatomy",
            "dreamshaper_xl",
            "Euler a",
            20,
            8.0,
            "99999",
        ));
        file3.stack_id = Some("stack-filter-test".to_string());
        file3.stack_order = 0;

        db.upsert_files(&[file1, file2, file3]).unwrap();

        // 1. Broad text search for "cyberpunk"
        let res = db
            .search_files(&SearchCriteria {
                text: Some("cyberpunk".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].path, "/library/cyberpunk_cat.png");

        // 2. Broad text search matching model name "dreamshaper"
        let res = db
            .search_files(&SearchCriteria {
                text: Some("dreamshaper".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res.len(), 2);

        // 3. Prompt specific search
        let res = db
            .search_files(&SearchCriteria {
                prompt: Some("forest".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].path, "/library/nature_forest.png");

        // 4. Rating range >= 8
        let res = db
            .search_files(&SearchCriteria {
                min_rating: Some(8),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res.len(), 2);

        // 5. Steps between 22 and 35
        let res = db
            .search_files(&SearchCriteria {
                min_steps: Some(22),
                max_steps: Some(35),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res.len(), 2); // file1 (25) and file2 (30)

        // 6. CFG scale >= 7.0 and model_name dreamshaper_xl
        let res = db
            .search_files(&SearchCriteria {
                model_name: Some("dreamshaper_xl".to_string()),
                min_cfg: Some(7.0),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res.len(), 2);

        // 7. Sampler filter
        let res = db
            .search_files(&SearchCriteria {
                sampler: Some("DPM++".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].path, "/library/nature_forest.png");

        // 8. Pagination (limit 1, offset 1) sorted by rating DESC
        let res = db
            .search_files(&SearchCriteria {
                sort: Some(FileSortField::Rating),
                direction: Some(SortDirection::Desc),
                limit: Some(1),
                offset: Some(1),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].rating, Some(8)); // 2nd highest rating (after 9)

        let page = db
            .search_files_page(&SearchCriteria {
                sort: Some(FileSortField::Rating),
                direction: Some(SortDirection::Desc),
                limit: Some(2),
                offset: Some(0),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.total, 3);
        assert_eq!(page.offset, 0);
        assert!(page.has_more);

        let final_page = db
            .search_files_page(&SearchCriteria {
                sort: Some(FileSortField::Rating),
                direction: Some(SortDirection::Desc),
                limit: Some(2),
                offset: Some(2),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(final_page.items.len(), 1);
        assert_eq!(final_page.total, 3);
        assert!(!final_page.has_more);

        // Gallery projection preserves structured fields used for filtering
        // and grouping while excluding raw payloads fetched on selection.
        let gallery_page = db
            .search_gallery_files_page(&SearchCriteria {
                prompt: Some("cyberpunk".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(gallery_page.total, 1);
        let gallery_file = &gallery_page.items[0];
        let gallery_metadata = gallery_file.metadata.as_ref().unwrap();
        assert_eq!(
            gallery_metadata.prompt.as_deref(),
            Some("a neon cyberpunk cat, 8k resolution, photorealistic")
        );
        assert_eq!(
            gallery_metadata.negative_prompt.as_deref(),
            Some("blurry, low quality")
        );
        assert!(gallery_metadata.parameters.is_none());
        assert!(gallery_metadata.raw.is_none());
        assert_eq!(gallery_file.stack_id.as_deref(), Some("stack-filter-test"));
        assert_eq!(gallery_file.stack_order, 2);

        let filtered_stacks = db
            .list_filtered_stacks(&SearchCriteria {
                model_name: Some("dreamshaper_xl".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(filtered_stacks.len(), 1);
        assert_eq!(filtered_stacks[0].count, 2);
        let filtered_hero = db
            .get_file_by_path("/library/anime_portrait.png")
            .unwrap()
            .unwrap();
        assert_eq!(filtered_stacks[0].hero_image_id, filtered_hero.id);

        let single_match_stacks = db
            .list_filtered_stacks(&SearchCriteria {
                prompt: Some("cyberpunk".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert!(single_match_stacks.is_empty());

        let full_file = db
            .get_file_by_path("/library/cyberpunk_cat.png")
            .unwrap()
            .unwrap();
        assert!(full_file.metadata.unwrap().raw.is_some());

        // 9. Distinct models and samplers
        let models = db.list_distinct_models().unwrap();
        assert_eq!(models, vec!["dreamshaper_xl", "realisticVision_v5"]);

        let samplers = db.list_distinct_samplers().unwrap();
        assert_eq!(samplers, vec!["DPM++ 2M Karras", "Euler a"]);
    }

    #[test]
    fn search_files_video_facets() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/videos").unwrap();

        let mut video_file = image(folder.id, "/videos/animation.mp4");
        video_file.container = Container::Mp4;
        let video_meta = ExtractedMetadata {
            format: omera_domain::MetadataFormat::ComfyUI,
            prompt: Some("AnimateDiff smooth motion".to_string()),
            width: Some(1920),
            height: Some(1080),
            duration_seconds: Some(12.5),
            fps: Some(30.0),
            video_codec: Some("h264".to_string()),
            ..Default::default()
        };
        video_file.metadata = Some(video_meta);
        db.upsert_file(&video_file).unwrap();

        let mut webm_file = image(folder.id, "/videos/clip.webm");
        webm_file.container = Container::Webm;
        let webm_meta = ExtractedMetadata {
            format: omera_domain::MetadataFormat::ComfyUI,
            prompt: Some("Wan2.1 video generation".to_string()),
            width: Some(832),
            height: Some(480),
            duration_seconds: Some(4.0),
            fps: Some(24.0),
            video_codec: Some("vp9".to_string()),
            ..Default::default()
        };
        webm_file.metadata = Some(webm_meta);
        db.upsert_file(&webm_file).unwrap();

        let image_file = image(folder.id, "/videos/poster.png");
        db.upsert_file(&image_file).unwrap();

        // 1. Filter by media_type: "video"
        let videos = db
            .search_files(&SearchCriteria {
                media_type: Some("video".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(videos.len(), 2);

        // 2. Filter by media_type: "image"
        let images = db
            .search_files(&SearchCriteria {
                media_type: Some("image".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].path, "/videos/poster.png");

        // 3. Filter by duration range (min 5.0s)
        let long_videos = db
            .search_files(&SearchCriteria {
                media_type: Some("video".to_string()),
                min_duration: Some(5.0),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(long_videos.len(), 1);
        assert_eq!(long_videos[0].path, "/videos/animation.mp4");

        // 4. Filter by fps (fps <= 25.0)
        let film_fps_videos = db
            .search_files(&SearchCriteria {
                max_fps: Some(25.0),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(film_fps_videos.len(), 1);
        assert_eq!(film_fps_videos[0].path, "/videos/clip.webm");

        // 5. Filter by minimum width (>= 1280 keeps only the 1920-wide mp4)
        let wide_videos = db
            .search_files(&SearchCriteria {
                min_width: Some(1280),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(wide_videos.len(), 1);
        assert_eq!(wide_videos[0].path, "/videos/animation.mp4");

        // 6. Filter by maximum height (<= 720 keeps the 480-high webm)
        let short_videos = db
            .search_files(&SearchCriteria {
                max_height: Some(720),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(short_videos.len(), 1);
        assert_eq!(short_videos[0].path, "/videos/clip.webm");

        // 7. Combined width window selects exactly the mp4.
        let full_hd = db
            .search_files(&SearchCriteria {
                min_width: Some(1800),
                max_width: Some(2000),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(full_hd.len(), 1);
        assert_eq!(full_hd[0].path, "/videos/animation.mp4");

        // 8. Filter by codec, case-insensitively.
        let h264_videos = db
            .search_files(&SearchCriteria {
                video_codec: Some("H264".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(h264_videos.len(), 1);
        assert_eq!(h264_videos[0].path, "/videos/animation.mp4");

        let vp9_videos = db
            .search_files(&SearchCriteria {
                video_codec: Some("vp9".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(vp9_videos.len(), 1);
        assert_eq!(vp9_videos[0].path, "/videos/clip.webm");

        // 9. An unknown codec matches nothing rather than everything.
        let av1_videos = db
            .search_files(&SearchCriteria {
                video_codec: Some("av1".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert!(av1_videos.is_empty());
    }

    #[test]
    fn search_files_motion_facet_filters_on_the_stored_column() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/motion").unwrap();

        // Three scored clips and one that was never measured.
        for (name, score) in [
            ("/motion/still.mp4", 2.0),
            ("/motion/subtle.mp4", 22.0),
            ("/motion/busy.mp4", 75.0),
        ] {
            let mut file = image(folder.id, name);
            file.container = Container::Mp4;
            let id = db.upsert_file(&file).unwrap();
            db.set_file_motion_score(id, None, score).unwrap();
        }
        let mut unscored = image(folder.id, "/motion/unscored.mp4");
        unscored.container = Container::Mp4;
        db.upsert_file(&unscored).unwrap();

        let paths = |criteria: SearchCriteria| -> Vec<String> {
            let mut found: Vec<String> = db
                .search_files(&criteria)
                .unwrap()
                .into_iter()
                .map(|f| f.path)
                .collect();
            found.sort();
            found
        };

        // A minimum keeps only clips at or above it.
        assert_eq!(
            paths(SearchCriteria {
                min_motion: Some(20.0),
                ..Default::default()
            }),
            vec!["/motion/busy.mp4", "/motion/subtle.mp4"]
        );

        // A maximum keeps only clips at or below it.
        assert_eq!(
            paths(SearchCriteria {
                max_motion: Some(30.0),
                ..Default::default()
            }),
            vec!["/motion/still.mp4", "/motion/subtle.mp4"]
        );

        // A band combines both.
        assert_eq!(
            paths(SearchCriteria {
                min_motion: Some(10.0),
                max_motion: Some(50.0),
                ..Default::default()
            }),
            vec!["/motion/subtle.mp4"]
        );

        // The boundaries are inclusive.
        assert_eq!(
            paths(SearchCriteria {
                min_motion: Some(75.0),
                max_motion: Some(75.0),
                ..Default::default()
            }),
            vec!["/motion/busy.mp4"]
        );

        // The unscored clip is NULL, and NULL satisfies no comparison: it is
        // absent from every motion result rather than being counted as still.
        let everything = paths(SearchCriteria {
            min_motion: Some(0.0),
            ..Default::default()
        });
        assert_eq!(everything.len(), 3, "the unscored clip must not match");
        assert!(!everything.iter().any(|p| p.contains("unscored")));
    }

    #[test]
    fn set_files_rating_batch() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();
        let id1 = db.upsert_file(&image(folder.id, "/img/1.png")).unwrap();
        let id2 = db.upsert_file(&image(folder.id, "/img/2.png")).unwrap();
        let _id3 = db.upsert_file(&image(folder.id, "/img/3.png")).unwrap();

        // Batch update id1 and id2 to rating 9
        let updated = db.set_files_rating(&[id1, id2], Some(9)).unwrap();
        assert_eq!(updated, 2);

        let files = db.list_files(folder.id).unwrap();
        assert_eq!(files[0].rating, Some(9));
        assert_eq!(files[1].rating, Some(9));
        assert_eq!(files[2].rating, None);

        // Batch clear ratings
        let cleared = db.set_files_rating(&[id1, id2], None).unwrap();
        assert_eq!(cleared, 2);
        let files = db.list_files(folder.id).unwrap();
        assert_eq!(files[0].rating, None);
        assert_eq!(files[1].rating, None);
    }

    #[test]
    fn album_crud_and_association() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();
        let id1 = db.upsert_file(&image(folder.id, "/img/1.png")).unwrap();
        let id2 = db.upsert_file(&image(folder.id, "/img/2.png")).unwrap();
        let id3 = db.upsert_file(&image(folder.id, "/img/3.png")).unwrap();

        // 1. Create album
        let album = db
            .create_album("Cyberpunk", Some("Sci-fi aesthetic collection"))
            .unwrap();
        assert_eq!(album.name, "Cyberpunk");
        assert_eq!(
            album.description.as_deref(),
            Some("Sci-fi aesthetic collection")
        );

        // 2. Add files to album
        db.add_file_to_album(album.id, id1).unwrap();
        db.add_files_to_album(album.id, &[id2, id3]).unwrap();
        assert_eq!(db.count_album_files(album.id).unwrap(), 3);
        let aggregated_counts = db.album_counts().unwrap();
        assert_eq!(aggregated_counts.get(&album.id).copied(), Some(3));

        // 3. List album files
        let album_files = db.list_album_files(album.id).unwrap();
        assert_eq!(album_files.len(), 3);

        // 4. Remove a file from album
        db.remove_file_from_album(album.id, id2).unwrap();
        assert_eq!(db.count_album_files(album.id).unwrap(), 2);

        // 5. Rename album
        db.rename_album(album.id, "Cyberpunk 2077").unwrap();
        let renamed = db.get_album(album.id).unwrap().unwrap();
        assert_eq!(renamed.name, "Cyberpunk 2077");

        // 6. Delete album (cascades)
        db.delete_album(album.id).unwrap();
        assert_eq!(db.get_album(album.id).unwrap(), None);
        assert_eq!(db.count_album_files(album.id).unwrap(), 0);
    }

    #[test]
    fn tag_crud_and_association() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();
        let id1 = db.upsert_file(&image(folder.id, "/img/1.png")).unwrap();
        let id2 = db.upsert_file(&image(folder.id, "/img/2.png")).unwrap();

        // 1. Create tag
        let tag1 = db.create_tag("featured", Some("#3b82f6")).unwrap();
        let tag2 = db.create_tag("wallpaper", None).unwrap();
        assert_eq!(tag1.name, "featured");
        assert_eq!(tag1.color.as_deref(), Some("#3b82f6"));

        let all_tags = db.list_tags().unwrap();
        assert_eq!(all_tags.len(), 2);

        // 2. Tag files
        db.tag_file(id1, tag1.id).unwrap();
        db.tag_files(&[id1, id2], tag2.id).unwrap();

        let tag_counts = db.tag_counts().unwrap();
        assert_eq!(tag_counts.get(&tag1.id).copied(), Some(1));
        assert_eq!(tag_counts.get(&tag2.id).copied(), Some(2));

        let id1_tags = db.get_file_tags(id1).unwrap();
        assert_eq!(id1_tags.len(), 2);

        let tagged_with_wallpaper = db.list_files_by_tag(tag2.id).unwrap();
        assert_eq!(tagged_with_wallpaper.len(), 2);

        // 3. Untag file
        db.untag_file(id1, tag1.id).unwrap();
        let id1_tags = db.get_file_tags(id1).unwrap();
        assert_eq!(id1_tags.len(), 1);

        // 4. Delete tag (cascades)
        db.delete_tag(tag2.id).unwrap();
        let id1_tags = db.get_file_tags(id1).unwrap();
        assert_eq!(id1_tags.len(), 0);
    }

    #[test]
    fn favorites_and_nsfw_flags() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();
        let id1 = db.upsert_file(&image(folder.id, "/img/1.png")).unwrap();
        let id2 = db.upsert_file(&image(folder.id, "/img/2.png")).unwrap();
        let id3 = db.upsert_file(&image(folder.id, "/img/3.png")).unwrap();

        // Initially both false
        let f1 = db.list_files(folder.id).unwrap();
        assert!(!f1[0].is_favorite);
        assert!(!f1[0].is_nsfw);

        // Set favorite
        db.set_file_favorite(id1, true).unwrap();
        db.set_files_favorite(&[id2, id3], true).unwrap();
        let favs = db
            .search_files(&SearchCriteria {
                is_favorite: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(favs.len(), 3);

        // Set NSFW
        db.set_file_nsfw(id3, true).unwrap();
        let (total, favs_count, nsfw_count) = db.get_library_summary_counts().unwrap();
        assert_eq!(total, 3);
        assert_eq!(favs_count, 3);
        assert_eq!(nsfw_count, 1);

        let nsfw_files = db
            .search_files(&SearchCriteria {
                is_nsfw: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(nsfw_files.len(), 1);
        assert_eq!(nsfw_files[0].id, Some(id3));

        let sfw_files = db
            .search_files(&SearchCriteria {
                is_nsfw: Some(false),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(sfw_files.len(), 2);
    }

    #[test]
    fn prompt_statistics() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();

        let mut f1 = image(folder.id, "/img/1.png");
        f1.metadata = Some(sample_meta(
            "masterpiece, 1girl, solo, cherry blossoms",
            "blurry, low quality",
            "model_a",
            "Euler",
            20,
            7.0,
            "123",
        ));
        db.upsert_file(&f1).unwrap();

        let mut f2 = image(folder.id, "/img/2.png");
        f2.metadata = Some(sample_meta(
            "masterpiece, 1girl, futuristic city",
            "blurry, watermark",
            "model_a",
            "Euler",
            20,
            7.0,
            "456",
        ));
        db.upsert_file(&f2).unwrap();

        let stats = db.get_prompt_stats(false, 10).unwrap();
        // "masterpiece" and "1girl" appeared in both images (count 2)
        assert_eq!(stats[0].count, 2);
        assert_eq!(stats[1].count, 2);

        let neg_stats = db.get_prompt_stats(true, 10).unwrap();
        // "blurry" appeared in both images (count 2)
        assert_eq!(neg_stats[0].text, "blurry");
        assert_eq!(neg_stats[0].count, 2);
    }

    #[test]
    fn prompt_insights_count_usable_files_and_rank_real_categories() {
        let db = Database::connect_in_memory().unwrap();
        assert_eq!(
            db.get_prompt_insights(40).unwrap(),
            PromptInsights::default()
        );
        let folder = db.add_folder("/insights").unwrap();
        for (index, prompt, negative, model, sampler) in [
            (1, "cat, cat, sky", "blur, blur", " model A ", " Euler "),
            (2, "cat", "", "model B", "Euler"),
            (3, "", "", "model A", ""),
            (4, " , a, \"\"", "  ", " ", " "),
        ] {
            let mut file = image(folder.id, &format!("/insights/{index}.png"));
            file.metadata = Some(sample_meta(prompt, negative, model, sampler, 20, 7.0, "1"));
            db.upsert_file(&file).unwrap();
        }
        db.upsert_file(&image(folder.id, "/insights/plain.png"))
            .unwrap();
        let result = db.get_prompt_insights(40).unwrap();
        assert_eq!(result.total_analyzed, 3);
        assert_eq!(
            result.top_positive_words[0],
            PromptKeywordStat {
                keyword: "cat".into(),
                count: 2
            }
        );
        assert_eq!(result.top_negative_words[0].count, 1);
        assert_eq!(
            result.top_models[0],
            PromptKeywordStat {
                keyword: "model A".into(),
                count: 2
            }
        );
        assert_eq!(
            result.top_samplers[0],
            PromptKeywordStat {
                keyword: "Euler".into(),
                count: 2
            }
        );
        assert_eq!(db.get_prompt_insights(1).unwrap().top_models.len(), 1);
        assert_eq!(db.get_prompt_insights(0).unwrap().total_analyzed, 3);
        assert!(db.get_prompt_insights(0).unwrap().top_models.is_empty());
        let json = serde_json::to_value(&result).unwrap();
        assert_eq!(json["top_models"][0]["keyword"], "model A");
        assert_eq!(json["total_analyzed"], 3);
        assert_eq!(
            serde_json::from_value::<PromptInsights>(json).unwrap(),
            result
        );
    }

    #[test]
    fn checkpoint_models_and_cache() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/img").unwrap();

        let mut f1 = image(folder.id, "/img/1.png");
        f1.metadata = Some(sample_meta(
            "prompt1",
            "neg1",
            "v1-5-pruned.safetensors",
            "Euler",
            20,
            7.0,
            "123",
        ));
        db.upsert_file(&f1).unwrap();

        let mut f2 = image(folder.id, "/img/2.png");
        f2.metadata = Some(sample_meta(
            "prompt2",
            "neg2",
            "v1-5-pruned.safetensors",
            "Euler",
            20,
            7.0,
            "456",
        ));
        db.upsert_file(&f2).unwrap();

        let mut f3 = image(folder.id, "/img/3.png");
        f3.metadata = Some(sample_meta(
            "prompt3",
            "neg3",
            "sd_xl_base_1.0.safetensors",
            "Euler",
            20,
            7.0,
            "789",
        ));
        db.upsert_file(&f3).unwrap();

        // 1. Checkpoint model stats
        let models = db.get_checkpoint_models().unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].model_name, "v1-5-pruned.safetensors");
        assert_eq!(models[0].count, 2);
        assert_eq!(models[1].model_name, "sd_xl_base_1.0.safetensors");
        assert_eq!(models[1].count, 1);

        // 2. Import cache entries
        let entries = vec![
            ModelCacheEntry {
                hash: "e4a30e46".to_string(),
                name: "v1-5-pruned.safetensors".to_string(),
                title: Some("Stable Diffusion v1.5".to_string()),
                sha256: Some(
                    "e4a30e4620f1c21a4bf600d9f66f3ba7608e0b31ff8c64e9ddda4b57a37e44ec".to_string(),
                ),
            },
            ModelCacheEntry {
                hash: "31e35c80".to_string(),
                name: "sd_xl_base_1.0.safetensors".to_string(),
                title: Some("SDXL Base 1.0".to_string()),
                sha256: Some(
                    "31e35c80fc4829d14f90153f40f6cd80c400577640de36d3933cfa1be5d7d84d".to_string(),
                ),
            },
        ];
        let imported = db.import_model_cache(&entries).unwrap();
        assert_eq!(imported, 2);

        // 3. Resolve hash
        let resolved = db.resolve_model_hash("e4a30e46").unwrap().expect("found");
        assert_eq!(resolved.name, "v1-5-pruned.safetensors");
        assert_eq!(resolved.title.as_deref(), Some("Stable Diffusion v1.5"));

        let resolved_sha = db
            .resolve_model_hash("31e35c80fc48")
            .unwrap()
            .expect("found prefix");
        assert_eq!(resolved_sha.name, "sd_xl_base_1.0.safetensors");

        // 4. List cache
        let list = db.list_model_cache().unwrap();
        assert_eq!(list.len(), 2);
    }

    #[test]
    fn civitai_cache_round_trips_by_normalized_hash() {
        let db = Database::connect_in_memory().unwrap();
        let info = CivitaiModelInfo {
            hash: "ABC123".to_string(),
            model_id: 42,
            model_name: "Flux Model".to_string(),
            model_type: "Checkpoint".to_string(),
            version_id: 100,
            version_name: "v1.0".to_string(),
            base_model: Some("Flux.1 D".to_string()),
            trained_words: vec!["trigger".to_string()],
            description: Some("A generated model".to_string()),
            preview_url: Some("https://image.civitai.com/model.jpeg".to_string()),
            download_url: None,
            latest_version_id: Some(101),
            latest_version_name: Some("v1.1".to_string()),
            latest_version_created_at: Some("2025-02-01T00:00:00Z".to_string()),
            update_available: true,
        };
        db.upsert_civitai_cache(&info).unwrap();

        let cached = db.get_civitai_cache("abc123").unwrap().expect("cached");
        assert_eq!(cached.model_name, "Flux Model");
        assert!(cached.update_available);
        assert_eq!(db.list_civitai_cache().unwrap().len(), 1);

        let mut updated = info.clone();
        updated.version_id = 101;
        updated.version_name = "v1.1".to_string();
        updated.update_available = false;
        db.upsert_civitai_cache(&updated).unwrap();
        let cached = db.get_civitai_cache("ABC123").unwrap().expect("updated");
        assert_eq!(cached.version_id, 101);
        assert_eq!(db.list_civitai_cache().unwrap().len(), 1);

        assert!(db.delete_civitai_cache("ABC123").unwrap());
        assert!(db.get_civitai_cache("abc123").unwrap().is_none());
        assert!(db.list_civitai_cache().unwrap().is_empty());
    }

    #[test]
    fn file_move_and_delete_operations() {
        let db = Database::connect_in_memory().unwrap();
        let f1 = db.add_folder("/folder1").unwrap();
        let f2 = db.add_folder("/folder2").unwrap();

        let id = db.upsert_file(&image(f1.id, "/folder1/cat.png")).unwrap();

        let retrieved = db
            .get_file_by_path("/folder1/cat.png")
            .unwrap()
            .expect("exists");
        assert_eq!(retrieved.id, Some(id));
        assert_eq!(retrieved.folder_id, Some(f1.id));

        // Move to folder2
        db.move_file_record("/folder1/cat.png", "/folder2/cat.png", f2.id)
            .unwrap();

        assert_eq!(db.get_file_by_path("/folder1/cat.png").unwrap(), None);
        let moved = db
            .get_file_by_path("/folder2/cat.png")
            .unwrap()
            .expect("moved exists");
        assert_eq!(moved.id, Some(id));
        assert_eq!(moved.folder_id, Some(f2.id));

        // Marking missing hides the row from the normal library but keeps curation.
        db.mark_file_missing_by_path("/folder2/cat.png", "2026-01-01T00:00:00Z")
            .unwrap();
        assert!(db.get_file_by_path("/folder2/cat.png").unwrap().is_none());
        let missing = db.get_file_by_id(id).unwrap().expect("retained as missing");
        assert_eq!(missing.missing_at.as_deref(), Some("2026-01-01T00:00:00Z"));
        // Explicit removal permanently deletes the row.
        db.remove_missing_files(&[id]).unwrap();
        assert!(db.get_file_by_id(id).unwrap().is_none());
    }

    #[test]
    fn database_stats_and_vacuum_backup() {
        let temp_dir = tempfile::tempdir().unwrap();
        let db_path = temp_dir.path().join("test.db");
        let db = Database::connect(&db_path).unwrap();

        let f = db.add_folder("/test_folder").unwrap();
        db.upsert_file(&image(f.id, "/test_folder/img1.png"))
            .unwrap();
        db.create_album("Test Album", None).unwrap();
        db.create_tag("Tag1", None).unwrap();

        let stats = db.get_database_stats().unwrap();
        assert_eq!(stats.file_count, 1);
        assert_eq!(stats.folder_count, 1);
        assert_eq!(stats.album_count, 1);
        assert_eq!(stats.tag_count, 1);
        assert!(stats.db_size_bytes > 0);

        // Test vacuum
        db.vacuum_database().unwrap();

        // Test backup
        let backup_path = temp_dir.path().join("backup.db");
        db.backup_database(&backup_path.to_string_lossy()).unwrap();
        assert!(backup_path.exists());

        // Verify backup database is a valid SQLite db
        let backup_db = Database::connect(&backup_path).unwrap();
        let backup_stats = backup_db.get_database_stats().unwrap();
        assert_eq!(backup_stats.file_count, 1);
        // A backup carries the library identity of the database it came from.
        assert_eq!(
            backup_db.meta_get("library_id").unwrap(),
            db.meta_get("library_id").unwrap()
        );
    }

    #[test]
    fn backup_refuses_to_overwrite_library_databases_but_replaces_ordinary_files() {
        let temp_dir = tempfile::tempdir().unwrap();
        let studio_dir = temp_dir.path().join("studio");
        std::fs::create_dir_all(&studio_dir).unwrap();
        let active = studio_dir.join("omera.db");
        let db = Database::connect(&active).unwrap();
        db.connection()
            .execute("INSERT INTO tags(name) VALUES ('active_tag')", [])
            .unwrap();

        // Another library in every accepted name shape is preserved byte-for-byte.
        for name in ["studio.omera.db", "omera.db", "berry.db"] {
            let other = temp_dir.path().join(name);
            let other_db = Database::connect(&other).unwrap();
            other_db
                .connection()
                .execute("INSERT INTO tags(name) VALUES ('other_library')", [])
                .unwrap();
            drop(other_db);
            let before = std::fs::read(&other).unwrap();
            let error = db.backup_database(&other.to_string_lossy()).unwrap_err();
            assert!(
                matches!(error, DatabaseError::LibraryOverwriteRefused(_)),
                "{error}"
            );
            assert_eq!(std::fs::read(&other).unwrap(), before);
        }

        // A library database under an unrelated file name is detected by identity.
        let other = temp_dir.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        let other_identity = other.join("other.db");
        let other_db = Database::connect(&other_identity).unwrap();
        drop(other_db);
        let renamed = temp_dir.path().join("disguised.db");
        std::fs::copy(&other_identity, &renamed).unwrap();
        let before = std::fs::read(&renamed).unwrap();
        let error = db.backup_database(&renamed.to_string_lossy()).unwrap_err();
        assert!(
            matches!(error, DatabaseError::LibraryOverwriteRefused(_)),
            "{error}"
        );
        assert_eq!(std::fs::read(&renamed).unwrap(), before);

        // Ordinary backup destinations keep the replace behaviour, without
        // removing the previous file before the new snapshot succeeds.
        let ordinary = temp_dir.path().join("backup.db");
        std::fs::write(&ordinary, b"old backup").unwrap();
        db.backup_database(&ordinary.to_string_lossy()).unwrap();
        let stats = Database::connect(&ordinary)
            .unwrap()
            .get_database_stats()
            .unwrap();
        assert_eq!(stats.tag_count, 1);
    }

    // --- File Embeddings and Similarity Search Tests ---

    #[test]
    fn migration_creates_revision_aware_embedding_failures() {
        let db = Database::connect_in_memory().unwrap();
        assert_eq!(db.user_version().unwrap(), LATEST_VERSION);
        db.connection()
            .prepare("SELECT file_id, model_id, modified_at, error FROM embedding_failures LIMIT 0")
            .unwrap();
    }

    #[test]
    fn test_set_file_rating_occ_and_collision_detection() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/occ_test").unwrap();
        let file_id = db
            .upsert_file(&image(folder.id, "/occ_test/img.png"))
            .unwrap();

        // User A performs initial rating at version 1
        let res_a = db
            .set_file_rating_occ(file_id, Some(5), Some(1), "client_a")
            .unwrap();
        assert!(res_a.success);
        assert_eq!(res_a.current_version, 2);
        assert_eq!(res_a.rows_affected, 1);
        assert!(!res_a.conflict_detected);

        // User B tries to update based on stale version 1
        let res_b = db
            .set_file_rating_occ(file_id, Some(8), Some(1), "client_b")
            .unwrap();
        assert!(!res_b.success);
        assert_eq!(res_b.current_version, 2);
        assert_eq!(res_b.rows_affected, 0);
        assert!(res_b.conflict_detected);

        // User B observes conflict, accepts new baseline (version 2), and sets rating
        let res_b_retry = db
            .set_file_rating_occ(file_id, Some(8), Some(2), "client_b")
            .unwrap();
        assert!(res_b_retry.success);
        assert_eq!(res_b_retry.current_version, 3);
        assert_eq!(res_b_retry.rows_affected, 1);
        assert!(!res_b_retry.conflict_detected);

        // Verify change_log has entries for both successful mutations
        let changes = db
            .fetch_changes(&ChangeLogSyncQuery {
                after_id: 0,
                exclude_client_id: None,
                limit: 10,
            })
            .unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].client_id, "client_a");
        assert_eq!(changes[0].event_type, "file.rated");
        assert_eq!(changes[1].client_id, "client_b");
    }

    #[test]
    fn test_change_log_journal_record_fetch_and_prune() {
        let db = Database::connect_in_memory().unwrap();
        let id1 = db
            .record_change(
                "tag.created",
                101,
                None,
                "client_a",
                Some(r#"{"name":"tag1"}"#),
            )
            .unwrap();
        let id2 = db
            .record_change(
                "file.rated",
                202,
                None,
                "client_b",
                Some(r#"{"rating":10}"#),
            )
            .unwrap();
        assert!(id2 > id1);

        assert_eq!(db.get_latest_change_id().unwrap(), id2);

        // Fetch excluding client_a -> only returns client_b
        let changes = db
            .fetch_changes(&ChangeLogSyncQuery {
                after_id: 0,
                exclude_client_id: Some("client_a".to_string()),
                limit: 50,
            })
            .unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].entity_id, 202);
        assert_eq!(changes[0].client_id, "client_b");

        // Fetch after id1
        let changes_after = db
            .fetch_changes(&ChangeLogSyncQuery {
                after_id: id1,
                exclude_client_id: None,
                limit: 50,
            })
            .unwrap();
        assert_eq!(changes_after.len(), 1);
        assert_eq!(changes_after[0].id, id2);

        // Prune with max_keep=1
        let pruned = db.prune_change_log(0, 1).unwrap();
        assert_eq!(pruned, 1); // 1 deleted, 1 kept

        let remaining = db
            .fetch_changes(&ChangeLogSyncQuery {
                after_id: 0,
                exclude_client_id: None,
                limit: 50,
            })
            .unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, id2);
    }

    #[test]
    fn test_storage_root_crud_and_errors() {
        let db = Database::connect_in_memory().unwrap();
        assert_eq!(db.list_storage_roots().unwrap().len(), 0);

        let root1 = StorageRoot {
            root_uuid: "root-nas-01".to_string(),
            display_name: "Team Studio NAS".to_string(),
            root_type: "smb".to_string(),
            created_at: 1000,
            updated_at: 1000,
        };
        db.create_storage_root(&root1).unwrap();

        // Get by UUID
        let fetched = db
            .get_storage_root("root-nas-01")
            .unwrap()
            .expect("should find root");
        assert_eq!(fetched, root1);

        // Duplicate UUID rejected
        assert!(db.create_storage_root(&root1).is_err());

        // List
        let roots = db.list_storage_roots().unwrap();
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].display_name, "Team Studio NAS");

        // Update
        let mut updated = root1.clone();
        updated.display_name = "Team Studio NAS (Fast NVMe)".to_string();
        updated.updated_at = 1200;
        db.update_storage_root(&updated).unwrap();
        let fetched_updated = db.get_storage_root("root-nas-01").unwrap().unwrap();
        assert_eq!(fetched_updated.display_name, "Team Studio NAS (Fast NVMe)");
        assert_eq!(fetched_updated.updated_at, 1200);

        // Delete
        db.delete_storage_root("root-nas-01").unwrap();
        assert!(db.get_storage_root("root-nas-01").unwrap().is_none());
        assert_eq!(db.list_storage_roots().unwrap().len(), 0);

        // Deleting non-existent returns error
        assert!(matches!(
            db.delete_storage_root("root-missing"),
            Err(DatabaseError::StorageRootNotFound(_))
        ));
    }

    #[test]
    fn test_keyset_cursor_pagination_modified_at_desc() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test").unwrap();

        for i in 1..=5 {
            let mut img = image(folder.id, &format!("/test/{i}.png"));
            img.modified_at = i * 10;
            db.upsert_file(&img).unwrap();
        }

        // Complete set in descending modified_at
        let all = db
            .search_files(&SearchCriteria {
                sort: Some(FileSortField::ModifiedAt),
                direction: Some(SortDirection::Desc),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(all.len(), 5);
        assert_eq!(all[0].path, "/test/5.png");

        // Page 1: limit 2, cursor None
        let page1 = db
            .search_files_cursor_page(&SearchCriteria {
                limit: Some(2),
                sort: Some(FileSortField::ModifiedAt),
                direction: Some(SortDirection::Desc),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page1.items.len(), 2);
        assert_eq!(page1.items[0].path, "/test/5.png");
        assert_eq!(page1.items[1].path, "/test/4.png");
        assert_eq!(page1.total, 5);
        assert!(page1.has_more);
        assert!(page1.prev_cursor.is_none());
        let c1 = page1.next_cursor.expect("cursor after page 1");

        // Page 2: limit 2, cursor c1
        let page2 = db
            .search_files_cursor_page(&SearchCriteria {
                limit: Some(2),
                cursor: Some(c1.clone()),
                sort: Some(FileSortField::ModifiedAt),
                direction: Some(SortDirection::Desc),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page2.items.len(), 2);
        assert_eq!(page2.items[0].path, "/test/3.png");
        assert_eq!(page2.items[1].path, "/test/2.png");
        assert_eq!(page2.total, 0);
        assert!(page2.has_more);
        assert_eq!(page2.prev_cursor, Some(c1));
        let c2 = page2.next_cursor.expect("cursor after page 2");

        // Page 3: limit 2, cursor c2
        let page3 = db
            .search_files_cursor_page(&SearchCriteria {
                limit: Some(2),
                cursor: Some(c2.clone()),
                sort: Some(FileSortField::ModifiedAt),
                direction: Some(SortDirection::Desc),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page3.items.len(), 1);
        assert_eq!(page3.items[0].path, "/test/1.png");
        assert!(!page3.has_more);
        assert!(page3.next_cursor.is_none());
        assert_eq!(page3.prev_cursor, Some(c2));
    }

    #[test]
    fn test_keyset_cursor_pagination_empty_database() {
        let db = Database::connect_in_memory().unwrap();
        let page = db
            .search_files_cursor_page(&SearchCriteria {
                limit: Some(10),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page.items.len(), 0);
        assert_eq!(page.total, 0);
        assert!(!page.has_more);
        assert!(page.next_cursor.is_none());
        assert!(page.prev_cursor.is_none());
    }

    #[test]
    fn test_keyset_cursor_storage_engine_trait() {
        let db = Database::connect_in_memory().unwrap();
        let engine: &dyn StorageEngine = &db;
        assert_eq!(engine.dialect(), DatabaseDialect::Sqlite);

        let folder = db.add_folder("/gallery").unwrap();
        let mut img = image(folder.id, "/gallery/card.png");
        img.modified_at = 100;
        db.upsert_file(&img).unwrap();

        let page = engine
            .search_gallery_files_cursor_page(&SearchCriteria::default())
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].path, "/gallery/card.png");
    }

    #[test]
    fn thumbnail_manifest_tracks_usage_lru_and_deletion() {
        let db = Database::connect_in_memory().unwrap();
        let entries = vec![
            ThumbnailCacheEntry {
                file_id: 1,
                modified_at: 10,
                max_edge: 256,
                codec: "webp".to_string(),
                path: "/cache/1.webp".to_string(),
                size_bytes: 100,
                last_accessed_at: 20,
            },
            ThumbnailCacheEntry {
                file_id: 2,
                modified_at: 11,
                max_edge: 512,
                codec: "webp".to_string(),
                path: "/cache/2.webp".to_string(),
                size_bytes: 250,
                last_accessed_at: 10,
            },
        ];
        db.upsert_thumbnail_cache_entries(&entries).unwrap();
        assert_eq!(db.thumbnail_cache_usage().unwrap(), (350, 2));
        assert_eq!(
            db.list_thumbnail_cache_entries_lru(1).unwrap()[0].path,
            "/cache/2.webp"
        );

        assert!(db
            .touch_thumbnail_cache_entry(2, 11, 512, "webp", 30, 15)
            .unwrap());
        assert_eq!(
            db.list_thumbnail_cache_entries_lru(1).unwrap()[0].path,
            "/cache/1.webp"
        );

        db.delete_thumbnail_cache_entries(&["/cache/1.webp".to_string()])
            .unwrap();
        assert_eq!(db.thumbnail_cache_usage().unwrap(), (250, 1));
        db.clear_thumbnail_cache_entries().unwrap();
        assert_eq!(db.thumbnail_cache_usage().unwrap(), (0, 0));
    }

    #[test]
    fn thumbnail_manifest_finds_smallest_sufficient_tier() {
        let db = Database::connect_in_memory().unwrap();
        let entries = [
            ThumbnailCacheEntry {
                file_id: 1,
                modified_at: 10,
                max_edge: 256,
                codec: "webp".to_string(),
                path: "/cache/256.webp".to_string(),
                size_bytes: 100,
                last_accessed_at: 20,
            },
            ThumbnailCacheEntry {
                file_id: 1,
                modified_at: 10,
                max_edge: 384,
                codec: "webp".to_string(),
                path: "/cache/384.webp".to_string(),
                size_bytes: 150,
                last_accessed_at: 20,
            },
            ThumbnailCacheEntry {
                file_id: 1,
                modified_at: 9,
                max_edge: 512,
                codec: "webp".to_string(),
                path: "/cache/stale.webp".to_string(),
                size_bytes: 200,
                last_accessed_at: 20,
            },
        ];
        db.upsert_thumbnail_cache_entries(&entries).unwrap();

        let match_entry = db
            .find_sufficient_thumbnail_cache_entry(1, 10, 300)
            .unwrap()
            .unwrap();
        assert_eq!(match_entry.max_edge, 384);
        assert!(db
            .find_sufficient_thumbnail_cache_entry(1, 10, 448)
            .unwrap()
            .is_none());
    }

    #[test]
    fn file_embeddings_table_and_model_index_exist() {
        let db = Database::connect_in_memory().unwrap();
        let table_exists: bool = db
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'file_embeddings')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(table_exists);

        let loras_exists: bool = db
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'loras')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(loras_exists);
        assert!(table_exists);

        let index_exists: bool = db
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = 'idx_file_embeddings_model')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(index_exists);
    }

    #[test]
    fn foreign_key_cascade_cleanup() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();
        let file_id = db
            .upsert_file(&image(folder.id, "/test_folder/img1.png"))
            .unwrap();

        db.upsert_file_embedding(file_id, "clip-vit-b32", &[1.0, 0.0, 0.0])
            .unwrap();
        db.upsert_file_embedding(file_id, "siglip-base", &[0.0, 1.0, 0.0])
            .unwrap();

        let count: i64 = db
            .conn
            .query_row(
                "SELECT count(*) FROM file_embeddings WHERE file_id = ?1",
                params![file_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 2);

        // Missing rows retain derived data for automatic restore; explicit
        // removal deletes the row and cascades to all of its embeddings.
        db.delete_file_by_path("/test_folder/img1.png").unwrap();
        let count_missing: i64 = db
            .conn
            .query_row(
                "SELECT count(*) FROM file_embeddings WHERE file_id = ?1",
                params![file_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count_missing, 2);
        assert_eq!(db.remove_missing_files(&[file_id]).unwrap(), 1);

        let count_after: i64 = db
            .conn
            .query_row(
                "SELECT count(*) FROM file_embeddings WHERE file_id = ?1",
                params![file_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count_after, 0);

        // Removing a folder keeps its items: they become unfiled Inbox items,
        // so their derived rows (embeddings included) must survive too.
        let file2_id = db
            .upsert_file(&image(folder.id, "/test_folder/img2.png"))
            .unwrap();
        db.upsert_file_embedding(file2_id, "clip-vit-b32", &[1.0, 1.0, 1.0])
            .unwrap();
        assert_eq!(db.remove_folder(folder.id).unwrap(), 1);

        let count_folder_after: i64 = db
            .conn
            .query_row(
                "SELECT count(*) FROM file_embeddings WHERE file_id = ?1",
                params![file2_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count_folder_after, 1);
        assert_eq!(
            db.get_file_by_id(file2_id).unwrap().unwrap().folder_id,
            None
        );
    }

    #[test]
    fn unfiled_items_are_the_inbox() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/vault").unwrap();
        db.upsert_file(&image(folder.id, "/vault/filed.png"))
            .unwrap();
        let mut unfiled = image(folder.id, "/vault/unfiled.png");
        unfiled.folder_id = None;
        db.upsert_file(&unfiled).unwrap();

        let criteria = SearchCriteria {
            unfiled: Some(true),
            ..Default::default()
        };
        let page = db.search_files_cursor_page(&criteria).unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].path, "/vault/unfiled.png");

        // The predicate is exclusive: filed items never match.
        let filed = SearchCriteria {
            unfiled: Some(false),
            ..Default::default()
        };
        assert_eq!(db.search_files_cursor_page(&filed).unwrap().total, 2);
    }

    #[test]
    fn embedding_insertion() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();
        let file_id = db
            .upsert_file(&image(folder.id, "/test_folder/img.png"))
            .unwrap();

        let vec = [0.1f32, 0.2, 0.3, 0.4];
        db.upsert_file_embedding(file_id, "test-model", &vec)
            .unwrap();

        let matches = db.search_similar_files("test-model", &vec, 10).unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].file_id, file_id);
        assert!((matches[0].score - 1.0).abs() < 1e-5);
    }

    #[test]
    fn batch_embeddings_and_scoped_unindexed_queries() {
        let db = Database::connect_in_memory().unwrap();
        let first = db.add_folder("/batch/first").unwrap();
        let second = db.add_folder("/batch/second").unwrap();
        let first_id = db
            .upsert_file(&image(first.id, "/batch/first/a.png"))
            .unwrap();
        let second_id = db
            .upsert_file(&image(second.id, "/batch/second/b.png"))
            .unwrap();

        let all = db.get_unindexed_files("m1", 10).unwrap();
        assert_eq!(all.len(), 2);
        let scoped = db
            .get_unindexed_files_scoped("m1", Some(first.id), 10)
            .unwrap();
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].id, Some(first_id));
        assert!(db
            .get_unindexed_files_scoped("m1", Some(second.id), 10)
            .unwrap()
            .iter()
            .all(|file| file.id == Some(second_id)));

        // Any invalid vector rejects the whole batch before writing.
        let invalid = db.upsert_file_embeddings_batch(
            "m1",
            &[(first_id, vec![1.0, 0.0]), (second_id, vec![0.0, 0.0])],
        );
        assert!(invalid.is_err());
        assert_eq!(db.get_embedding_index_stats("m1").unwrap(), (0, 2));

        db.upsert_file_embeddings_batch(
            "m1",
            &[(first_id, vec![1.0, 0.0]), (second_id, vec![0.0, 1.0])],
        )
        .unwrap();
        assert_eq!(db.get_embedding_index_stats("m1").unwrap(), (2, 2));
        assert!(db.get_unindexed_files("m1", 10).unwrap().is_empty());
        assert_eq!(db.get_embedding_model_ids().unwrap(), vec!["m1"]);
        let matches = db.search_similar_files("m1", &[1.0, 0.0], 10).unwrap();
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].file_id, first_id);
        assert!((matches[0].score - 1.0).abs() < 1e-5);
    }

    #[test]
    fn upsert_replacement() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();
        let file_id = db
            .upsert_file(&image(folder.id, "/test_folder/img.png"))
            .unwrap();

        db.upsert_file_embedding(file_id, "clip", &[1.0, 0.0])
            .unwrap();

        // Stored dimensions = 2
        let (dim, blob, _updated_at_1): (i64, Vec<u8>, String) = db
            .conn
            .query_row(
                "SELECT dimensions, embedding, updated_at FROM file_embeddings WHERE file_id = ?1 AND model_id = ?2",
                params![file_id, "clip"],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(dim, 2);
        assert_eq!(blob.len(), 8);

        // Replace with 3-dimensional vector
        // Update updated_at to a past timestamp first to ensure refreshed timestamp differs
        db.conn
            .execute(
                "UPDATE file_embeddings SET updated_at = '2000-01-01T00:00:00.000Z' WHERE file_id = ?1 AND model_id = ?2",
                params![file_id, "clip"],
            )
            .unwrap();

        db.upsert_file_embedding(file_id, "clip", &[0.0, 1.0, 0.0])
            .unwrap();

        let (dim2, blob2, updated_at_2): (i64, Vec<u8>, String) = db
            .conn
            .query_row(
                "SELECT dimensions, embedding, updated_at FROM file_embeddings WHERE file_id = ?1 AND model_id = ?2",
                params![file_id, "clip"],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(dim2, 3);
        assert_eq!(blob2.len(), 12);
        assert_ne!(updated_at_2, "2000-01-01T00:00:00.000Z");

        // Verify search with new vector matches score ~ 1.0
        let matches = db
            .search_similar_files("clip", &[0.0, 1.0, 0.0], 10)
            .unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].file_id, file_id);
        assert!((matches[0].score - 1.0).abs() < 1e-5);
    }

    #[test]
    fn scoped_similarity_search_ranks_only_rows_in_scope() {
        let db = Database::connect_in_memory().unwrap();
        let inside = db.add_folder("/scope/inside").unwrap();
        let outside = db.add_folder("/scope/outside").unwrap();
        let in_id = db
            .upsert_file(&image(inside.id, "/scope/inside/a.png"))
            .unwrap();
        let out_id = db
            .upsert_file(&image(outside.id, "/scope/outside/b.png"))
            .unwrap();

        // Identical vectors: only the scope predicate can separate them.
        db.upsert_file_embedding(in_id, "clip", &[1.0, 0.0])
            .unwrap();
        db.upsert_file_embedding(out_id, "clip", &[1.0, 0.0])
            .unwrap();

        let unscoped = db.search_similar_files("clip", &[1.0, 0.0], 10).unwrap();
        assert_eq!(unscoped.len(), 2);

        let scope = SearchCriteria {
            folder_id: Some(inside.id),
            ..SearchCriteria::default()
        };
        let scoped = db
            .search_similar_files_in_scope("clip", &[1.0, 0.0], Some(&scope), 10)
            .unwrap();
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].file_id, in_id);
        assert_eq!(
            db.count_similar_candidates_in_scope("clip", Some(&scope))
                .unwrap(),
            1
        );
        assert_eq!(
            db.count_similar_candidates_in_scope("clip", None).unwrap(),
            2
        );
    }

    #[test]
    fn source_revision_change_drops_embeddings_for_reindexing() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/revision").unwrap();
        let file_id = db
            .upsert_file(&image(folder.id, "/revision/a.png"))
            .unwrap();
        db.upsert_file_embedding(file_id, "clip", &[1.0, 0.0])
            .unwrap();
        assert_eq!(
            db.search_similar_files("clip", &[1.0, 0.0], 10)
                .unwrap()
                .len(),
            1
        );

        // A rescan or transform rewrites size/mtime through the upsert path.
        let mut changed = image(folder.id, "/revision/a.png");
        changed.size_bytes = 2;
        changed.modified_at = 99;
        db.upsert_file(&changed).unwrap();

        assert!(
            db.search_similar_files("clip", &[1.0, 0.0], 10)
                .unwrap()
                .is_empty(),
            "the stale vector must not survive a source revision change"
        );
        assert_eq!(
            db.get_unindexed_files("clip", 10).unwrap().len(),
            1,
            "the file must be queued for re-embedding"
        );
    }

    #[test]
    fn index_stats_ignore_non_embeddable_containers() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/stats").unwrap();
        db.upsert_file(&image(folder.id, "/stats/a.png")).unwrap();
        let mut video = image(folder.id, "/stats/b.mp4");
        video.container = Container::Mp4;
        db.upsert_file(&video).unwrap();

        let (indexed, total) = db.get_embedding_index_stats("clip").unwrap();
        assert_eq!(indexed, 0);
        assert_eq!(
            total, 1,
            "video rows are outside the embedding population and must not inflate the total"
        );
    }

    #[test]
    fn independent_embeddings_for_different_models() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();
        let file_id = db
            .upsert_file(&image(folder.id, "/test_folder/img.png"))
            .unwrap();

        db.upsert_file_embedding(file_id, "model-a", &[1.0, 0.0])
            .unwrap();
        db.upsert_file_embedding(file_id, "model-b", &[0.0, 1.0])
            .unwrap();

        let matches_a = db.search_similar_files("model-a", &[1.0, 0.0], 10).unwrap();
        assert_eq!(matches_a.len(), 1);
        assert_eq!(matches_a[0].file_id, file_id);
        assert!((matches_a[0].score - 1.0).abs() < 1e-5);

        let matches_b = db.search_similar_files("model-b", &[0.0, 1.0], 10).unwrap();
        assert_eq!(matches_b.len(), 1);
        assert_eq!(matches_b[0].file_id, file_id);
        assert!((matches_b[0].score - 1.0).abs() < 1e-5);

        // Removing model-a leaves model-b intact
        assert!(db.remove_file_embedding(file_id, "model-a").unwrap());
        assert_eq!(
            db.search_similar_files("model-a", &[1.0, 0.0], 10).unwrap(),
            vec![]
        );
        let matches_b_still = db.search_similar_files("model-b", &[0.0, 1.0], 10).unwrap();
        assert_eq!(matches_b_still.len(), 1);
    }

    #[test]
    fn removal_and_removal_of_missing_row() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();
        let file_id = db
            .upsert_file(&image(folder.id, "/test_folder/img.png"))
            .unwrap();

        // Removing missing row returns Ok(false)
        assert!(!db.remove_file_embedding(file_id, "clip").unwrap());
        assert!(!db.remove_file_embedding(99999, "clip").unwrap());

        // Insert and remove
        db.upsert_file_embedding(file_id, "clip", &[1.0, 2.0])
            .unwrap();
        assert!(db.remove_file_embedding(file_id, "clip").unwrap());
        // Removing again returns Ok(false)
        assert!(!db.remove_file_embedding(file_id, "clip").unwrap());
    }

    #[test]
    fn cosine_similarity_ranking() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();

        let id1 = db
            .upsert_file(&image(folder.id, "/test_folder/img1.png"))
            .unwrap();
        let id2 = db
            .upsert_file(&image(folder.id, "/test_folder/img2.png"))
            .unwrap();
        let id3 = db
            .upsert_file(&image(folder.id, "/test_folder/img3.png"))
            .unwrap();
        let id4 = db
            .upsert_file(&image(folder.id, "/test_folder/img4.png"))
            .unwrap();

        // Vector 1: identical direction to query [1.0, 0.0] -> cosine = 1.0
        db.upsert_file_embedding(id1, "clip", &[10.0, 0.0]).unwrap();
        // Vector 2: 45 degrees [1.0, 1.0] -> cosine ~ 0.7071
        db.upsert_file_embedding(id2, "clip", &[1.0, 1.0]).unwrap();
        // Vector 3: orthogonal [0.0, 5.0] -> cosine = 0.0
        db.upsert_file_embedding(id3, "clip", &[0.0, 5.0]).unwrap();
        // Vector 4: opposite direction [-2.0, 0.0] -> cosine = -1.0
        db.upsert_file_embedding(id4, "clip", &[-2.0, 0.0]).unwrap();

        let matches = db.search_similar_files("clip", &[1.0, 0.0], 10).unwrap();
        assert_eq!(matches.len(), 4);
        assert_eq!(matches[0].file_id, id1);
        assert!((matches[0].score - 1.0).abs() < 1e-5);
        assert_eq!(matches[1].file_id, id2);
        assert!((matches[1].score - (2.0f32.sqrt() / 2.0)).abs() < 1e-5);
        assert_eq!(matches[2].file_id, id3);
        assert!((matches[2].score - 0.0).abs() < 1e-5);
        assert_eq!(matches[3].file_id, id4);
        assert!((matches[3].score - (-1.0)).abs() < 1e-5);
    }

    #[test]
    fn deterministic_tie_ordering_by_file_id() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();

        let id_a = db
            .upsert_file(&image(folder.id, "/test_folder/a.png"))
            .unwrap();
        let id_b = db
            .upsert_file(&image(folder.id, "/test_folder/b.png"))
            .unwrap();
        let id_c = db
            .upsert_file(&image(folder.id, "/test_folder/c.png"))
            .unwrap();

        // Ensure IDs are strictly increasing
        assert!(id_a < id_b);
        assert!(id_b < id_c);

        // Insert identical vectors for all three
        db.upsert_file_embedding(id_c, "clip", &[1.0, 0.0]).unwrap();
        db.upsert_file_embedding(id_a, "clip", &[1.0, 0.0]).unwrap();
        db.upsert_file_embedding(id_b, "clip", &[1.0, 0.0]).unwrap();

        let matches = db.search_similar_files("clip", &[1.0, 0.0], 10).unwrap();
        assert_eq!(matches.len(), 3);
        assert_eq!(matches[0].file_id, id_a);
        assert_eq!(matches[1].file_id, id_b);
        assert_eq!(matches[2].file_id, id_c);
    }

    #[test]
    fn result_limits() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();

        for i in 1..=5 {
            let id = db
                .upsert_file(&image(folder.id, &format!("/test_folder/img{i}.png")))
                .unwrap();
            db.upsert_file_embedding(id, "clip", &[i as f32, 1.0])
                .unwrap();
        }

        let matches = db.search_similar_files("clip", &[1.0, 0.0], 2).unwrap();
        assert_eq!(matches.len(), 2);
    }

    #[test]
    fn dimension_mismatch() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();
        let file_id = db
            .upsert_file(&image(folder.id, "/test_folder/img.png"))
            .unwrap();

        db.upsert_file_embedding(file_id, "clip", &[1.0, 2.0, 3.0])
            .unwrap();

        let err = db
            .search_similar_files("clip", &[1.0, 2.0], 10)
            .unwrap_err();
        match err {
            DatabaseError::DimensionMismatch {
                file_id: matched_id,
                query,
                stored,
            } => {
                assert_eq!(matched_id, file_id);
                assert_eq!(query, 2);
                assert_eq!(stored, 3);
            }
            other => panic!("expected DimensionMismatch, got {other:?}"),
        }
    }

    #[test]
    fn blank_model_ids() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();
        let file_id = db
            .upsert_file(&image(folder.id, "/test_folder/img.png"))
            .unwrap();

        for blank in ["", "   ", "\t\n"] {
            assert!(matches!(
                db.upsert_file_embedding(file_id, blank, &[1.0]),
                Err(DatabaseError::BlankModelId)
            ));
            assert!(matches!(
                db.remove_file_embedding(file_id, blank),
                Err(DatabaseError::BlankModelId)
            ));
            assert!(matches!(
                db.search_similar_files(blank, &[1.0], 10),
                Err(DatabaseError::BlankModelId)
            ));
        }
    }

    #[test]
    fn empty_non_finite_and_zero_norm_vectors() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();
        let file_id = db
            .upsert_file(&image(folder.id, "/test_folder/img.png"))
            .unwrap();

        // Empty vector
        assert!(matches!(
            db.upsert_file_embedding(file_id, "clip", &[]),
            Err(DatabaseError::EmptyVector)
        ));
        assert!(matches!(
            db.search_similar_files("clip", &[], 10),
            Err(DatabaseError::EmptyVector)
        ));

        // Non-finite values
        assert!(matches!(
            db.upsert_file_embedding(file_id, "clip", &[1.0, f32::NAN]),
            Err(DatabaseError::NonFiniteVectorValue)
        ));
        assert!(matches!(
            db.upsert_file_embedding(file_id, "clip", &[1.0, f32::INFINITY]),
            Err(DatabaseError::NonFiniteVectorValue)
        ));
        assert!(matches!(
            db.upsert_file_embedding(file_id, "clip", &[1.0, f32::NEG_INFINITY]),
            Err(DatabaseError::NonFiniteVectorValue)
        ));
        assert!(matches!(
            db.search_similar_files("clip", &[1.0, f32::NAN], 10),
            Err(DatabaseError::NonFiniteVectorValue)
        ));
        assert!(matches!(
            db.search_similar_files("clip", &[1.0, f32::INFINITY], 10),
            Err(DatabaseError::NonFiniteVectorValue)
        ));

        // Zero-norm vector
        assert!(matches!(
            db.upsert_file_embedding(file_id, "clip", &[0.0, 0.0]),
            Err(DatabaseError::ZeroVectorNorm)
        ));
        assert!(matches!(
            db.search_similar_files("clip", &[0.0, 0.0], 10),
            Err(DatabaseError::ZeroVectorNorm)
        ));
    }

    #[test]
    fn zero_limit() {
        let db = Database::connect_in_memory().unwrap();
        let err = db.search_similar_files("clip", &[1.0, 2.0], 0).unwrap_err();
        assert!(matches!(err, DatabaseError::ZeroResultLimit));
    }

    #[test]
    fn malformed_stored_blob_data() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();
        let file_id = db
            .upsert_file(&image(folder.id, "/test_folder/img.png"))
            .unwrap();

        // Insert row with dimensions = 2 (expected 8 bytes), but blob has only 5 bytes
        let malformed_blob = vec![1u8, 2, 3, 4, 5];
        db.conn
            .execute(
                "INSERT INTO file_embeddings (file_id, model_id, dimensions, embedding) VALUES (?1, ?2, ?3, ?4)",
                params![file_id, "clip", 2i64, malformed_blob],
            )
            .unwrap();

        let err = db
            .search_similar_files("clip", &[1.0, 0.0], 10)
            .unwrap_err();
        match err {
            DatabaseError::MalformedStoredBlob {
                file_id: err_file_id,
                dimensions,
                expected_bytes,
                actual_bytes,
            } => {
                assert_eq!(err_file_id, file_id);
                assert_eq!(dimensions, 2);
                assert_eq!(expected_bytes, 8);
                assert_eq!(actual_bytes, 5);
            }
            other => panic!("expected MalformedStoredBlob, got {other:?}"),
        }
    }

    #[test]
    fn corrupt_stored_dimensions_or_values() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();
        let file_id = db
            .upsert_file(&image(folder.id, "/test_folder/img.png"))
            .unwrap();

        // Test 1: Corrupt stored dimensions <= 0 (disable check constraints temporarily)
        db.conn
            .execute("PRAGMA ignore_check_constraints = ON", [])
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO file_embeddings (file_id, model_id, dimensions, embedding) VALUES (?1, ?2, ?3, ?4)",
                params![file_id, "corrupt-dim", 0i64, vec![]],
            )
            .unwrap();
        db.conn
            .execute("PRAGMA ignore_check_constraints = OFF", [])
            .unwrap();

        let err_dim = db
            .search_similar_files("corrupt-dim", &[1.0, 0.0], 10)
            .unwrap_err();
        assert!(matches!(
            err_dim,
            DatabaseError::InvalidStoredDimensions {
                file_id: f_id,
                dimensions: 0,
            } if f_id == file_id
        ));

        // Test 2: Corrupt stored non-finite float value (NaN)
        let mut nan_blob = Vec::new();
        nan_blob.extend_from_slice(&f32::NAN.to_le_bytes());
        nan_blob.extend_from_slice(&1.0f32.to_le_bytes());
        db.conn
            .execute(
                "INSERT INTO file_embeddings (file_id, model_id, dimensions, embedding) VALUES (?1, ?2, ?3, ?4)",
                params![file_id, "corrupt-val", 2i64, nan_blob],
            )
            .unwrap();

        let err_val = db
            .search_similar_files("corrupt-val", &[1.0, 0.0], 10)
            .unwrap_err();
        assert!(matches!(
            err_val,
            DatabaseError::CorruptStoredVectorValue { file_id: f_id } if f_id == file_id
        ));

        // Test 3: Corrupt stored zero-norm vector
        let mut zero_blob = Vec::new();
        zero_blob.extend_from_slice(&0.0f32.to_le_bytes());
        zero_blob.extend_from_slice(&0.0f32.to_le_bytes());
        db.conn
            .execute(
                "INSERT INTO file_embeddings (file_id, model_id, dimensions, embedding) VALUES (?1, ?2, ?3, ?4)",
                params![file_id, "zero-norm", 2i64, zero_blob],
            )
            .unwrap();

        let err_norm = db
            .search_similar_files("zero-norm", &[1.0, 0.0], 10)
            .unwrap_err();
        assert!(matches!(
            err_norm,
            DatabaseError::CorruptStoredZeroNorm { file_id: f_id } if f_id == file_id
        ));
    }

    #[test]
    fn get_file_by_id_works() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();
        let file_id = db
            .upsert_file(&image(folder.id, "/test_folder/img1.png"))
            .unwrap();

        let file = db.get_file_by_id(file_id).unwrap().expect("file exists");
        assert_eq!(file.id, Some(file_id));
        assert_eq!(file.path, "/test_folder/img1.png");

        assert!(db.get_file_by_id(9999).unwrap().is_none());
    }

    #[test]
    fn get_file_embedding_and_models_and_find_similar_to_file() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();

        let id1 = db
            .upsert_file(&image(folder.id, "/test_folder/img1.png"))
            .unwrap();
        let id2 = db
            .upsert_file(&image(folder.id, "/test_folder/img2.png"))
            .unwrap();
        let id3 = db
            .upsert_file(&image(folder.id, "/test_folder/img3.png"))
            .unwrap();

        db.upsert_file_embedding(id1, "clip-vit-b32", &[1.0, 0.0])
            .unwrap();
        db.upsert_file_embedding(id1, "siglip-base", &[0.0, 1.0])
            .unwrap();
        db.upsert_file_embedding(id2, "clip-vit-b32", &[0.9, 0.1])
            .unwrap();
        db.upsert_file_embedding(id3, "clip-vit-b32", &[0.0, 1.0])
            .unwrap();

        // Check get_file_embedding
        let emb1 = db
            .get_file_embedding(id1, "clip-vit-b32")
            .unwrap()
            .expect("embedding exists");
        assert_eq!(emb1, vec![1.0, 0.0]);
        assert!(db
            .get_file_embedding(id1, "nonexistent-model")
            .unwrap()
            .is_none());
        assert!(db
            .get_file_embedding(9999, "clip-vit-b32")
            .unwrap()
            .is_none());

        // Check get_file_embedding_models
        let models1 = db.get_file_embedding_models(id1).unwrap();
        assert_eq!(models1, vec!["clip-vit-b32", "siglip-base"]);
        let models_none = db.get_file_embedding_models(9999).unwrap();
        assert!(models_none.is_empty());

        // Check find_similar_to_file: id1 should find id2 (high score) and id3 (orthogonal), but NOT id1 itself
        let similar = db
            .find_similar_to_file(id1, Some("clip-vit-b32"), 10)
            .unwrap();
        assert_eq!(similar.len(), 2);
        assert_eq!(similar[0].file_id, id2);
        assert_eq!(similar[1].file_id, id3);
        assert!(similar.iter().all(|m| m.file_id != id1));

        // When model_id is None, it defaults to the first available model
        let similar_auto = db.find_similar_to_file(id1, None, 10).unwrap();
        assert_eq!(similar_auto.len(), 2);
        assert_eq!(similar_auto[0].file_id, id2);

        // Limit works
        let similar_limited = db
            .find_similar_to_file(id1, Some("clip-vit-b32"), 1)
            .unwrap();
        assert_eq!(similar_limited.len(), 1);
        assert_eq!(similar_limited[0].file_id, id2);

        // When file has no embeddings
        let id_empty = db
            .upsert_file(&image(folder.id, "/test_folder/no_emb.png"))
            .unwrap();
        let similar_empty = db.find_similar_to_file(id_empty, None, 10).unwrap();
        assert!(similar_empty.is_empty());
    }

    #[test]
    fn get_or_create_tag_works() {
        let db = Database::connect_in_memory().unwrap();
        let tag1 = db.get_or_create_tag("1girl", Some("#ff00ff")).unwrap();
        assert_eq!(tag1.name, "1girl");
        assert_eq!(tag1.color.as_deref(), Some("#ff00ff"));

        // Second call should return existing tag without duplicate error
        let tag2 = db.get_or_create_tag("1girl", None).unwrap();
        assert_eq!(tag1.id, tag2.id);
        assert_eq!(tag2.name, "1girl");

        // Case-insensitive match
        let tag3 = db.get_or_create_tag("1GIRL", None).unwrap();
        assert_eq!(tag1.id, tag3.id);
    }

    #[test]
    fn get_embedding_index_stats_and_unindexed_files_works() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_folder").unwrap();

        let id1 = db
            .upsert_file(&image(folder.id, "/test_folder/img1.png"))
            .unwrap();
        let id2 = db
            .upsert_file(&image(folder.id, "/test_folder/img2.png"))
            .unwrap();
        let id3 = db
            .upsert_file(&image(folder.id, "/test_folder/img3.png"))
            .unwrap();

        let (indexed, total) = db.get_embedding_index_stats("clip-vit-b32").unwrap();
        assert_eq!(total, 3);
        assert_eq!(indexed, 0);

        let unindexed = db.get_unindexed_files("clip-vit-b32", 10).unwrap();
        assert_eq!(unindexed.len(), 3);
        assert_eq!(unindexed[0].id, Some(id1));
        assert_eq!(unindexed[1].id, Some(id2));
        assert_eq!(unindexed[2].id, Some(id3));

        // Index 2 of them
        db.upsert_file_embedding(id1, "clip-vit-b32", &[1.0, 0.0])
            .unwrap();
        db.upsert_file_embedding(id3, "clip-vit-b32", &[0.0, 1.0])
            .unwrap();

        let (indexed, total) = db.get_embedding_index_stats("clip-vit-b32").unwrap();
        assert_eq!(total, 3);
        assert_eq!(indexed, 2);

        let unindexed_after = db.get_unindexed_files("clip-vit-b32", 10).unwrap();
        assert_eq!(unindexed_after.len(), 1);
        assert_eq!(unindexed_after[0].id, Some(id2));

        // Limit works
        let unindexed_limit = db.get_unindexed_files("clip-vit-b32", 1).unwrap();
        assert_eq!(unindexed_limit.len(), 1);
        assert_eq!(unindexed_limit[0].id, Some(id2));
    }

    #[test]
    fn lora_storage_crud_works() {
        let db = Database::connect_in_memory().unwrap();

        // 1. Initial list is empty
        let initial = db.list_loras().unwrap();
        assert!(initial.is_empty());

        // 2. Save a new LoRA
        let lora_to_save = LoraModel {
            id: 0,
            name: "detail_tweaker_v1".to_string(),
            hash: Some("9b42e7".to_string()),
            trigger_words: vec!["highly detailed".to_string(), "sharp focus".to_string()],
            preview_url: None,
            description: Some("Enhances details and textures".to_string()),
            weight_default: 0.8,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let saved = db.save_lora(&lora_to_save).unwrap();
        assert!(saved.id > 0);
        assert_eq!(saved.name, "detail_tweaker_v1");
        assert_eq!(saved.trigger_words.len(), 2);
        assert_eq!(saved.weight_default, 0.8);

        // 3. Find by name (case-insensitive)
        let found_name = db.find_lora_by_name_or_hash("DETAIL_TWEAKER_V1").unwrap();
        assert!(found_name.is_some());
        assert_eq!(found_name.unwrap().id, saved.id);

        // 4. Find by hash prefix
        let found_hash = db.find_lora_by_name_or_hash("9b42").unwrap();
        assert!(found_hash.is_some());
        assert_eq!(found_hash.unwrap().id, saved.id);

        // 5. Update LoRA
        let mut updated_data = saved.clone();
        updated_data.weight_default = 0.65;
        updated_data.trigger_words.push("masterpiece".to_string());
        let updated = db.save_lora(&updated_data).unwrap();
        assert_eq!(updated.id, saved.id);
        assert_eq!(updated.weight_default, 0.65);
        assert_eq!(updated.trigger_words.len(), 3);

        // 6. Delete LoRA
        let deleted = db.delete_lora(saved.id).unwrap();
        assert!(deleted);
        assert!(db.get_lora(saved.id).unwrap().is_none());
    }

    #[test]
    fn multi_mode_folders_work() {
        let db = Database::connect_in_memory().unwrap();

        // 1. Link mode (default)
        let link_folder = db.add_folder("/path/to/link").unwrap();
        assert_eq!(link_folder.folder_type, "link");
        assert!(link_folder.source_path.is_none());

        // 2. Managed mode
        let managed_folder = db
            .add_folder_with_mode(
                "/path/to/managed",
                "managed",
                None,
                Some("copy"),
                None,
                false,
            )
            .unwrap();
        assert_eq!(managed_folder.folder_type, "managed");
        assert_eq!(managed_folder.ingest_action.as_deref(), Some("copy"));

        // 3. Pipeline mode
        let pipeline_folder = db
            .add_folder_with_mode(
                "/path/to/vault",
                "pipeline",
                Some("/path/to/webui_output"),
                Some("move"),
                Some(48),
                true,
            )
            .unwrap();
        assert_eq!(pipeline_folder.folder_type, "pipeline");
        assert_eq!(
            pipeline_folder.source_path.as_deref(),
            Some("/path/to/webui_output")
        );
        assert_eq!(pipeline_folder.grace_period_hours, Some(48));
        assert!(pipeline_folder.auto_harvest);

        // 4. List all folders
        let all = db.list_folders().unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].id, link_folder.id);
        assert_eq!(all[1].id, managed_folder.id);
        assert_eq!(all[2].id, pipeline_folder.id);

        // 5. Find by id
        let found = db.find_folder_by_id(pipeline_folder.id).unwrap().unwrap();
        assert_eq!(found.path, "/path/to/vault");
        assert_eq!(found.folder_type, "pipeline");
    }

    #[test]
    fn image_stacking_and_cleanup_queue_work() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test/folder").unwrap();

        // Seed 3 test files
        let file1 = ImageFile {
            id: None,
            folder_id: Some(folder.id),
            path: "/test/folder/img1.png".to_string(),
            size_bytes: 1024,
            modified_at: 100,
            container: Container::Png,
            metadata: None,
            rating: Some(4),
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
        let mut file2 = file1.clone();
        file2.path = "/test/folder/img2.png".to_string();
        file2.rating = Some(2);

        let mut file3 = file1.clone();
        file3.path = "/test/folder/img3.png".to_string();
        file3.rating = None;

        let id1 = db.upsert_file(&file1).unwrap();
        let id2 = db.upsert_file(&file2).unwrap();
        let id3 = db.upsert_file(&file3).unwrap();

        // 1. Stack images [id1, id2, id3]
        let stack_id = db.stack_images(&[id1, id2, id3], None).unwrap();
        assert!(!stack_id.is_empty());

        // Verify members
        let members = db.get_stack_members(&stack_id).unwrap();
        assert_eq!(members.len(), 3);
        assert_eq!(members[0].id, Some(id1));
        assert_eq!(members[0].stack_order, 0); // Hero
        assert_eq!(members[1].id, Some(id2));
        assert_eq!(members[1].stack_order, 1);
        assert_eq!(members[2].id, Some(id3));
        assert_eq!(members[2].stack_order, 2);

        // 2. Set hero cover to id2
        db.set_stack_hero(&stack_id, id2).unwrap();
        let members_after_hero = db.get_stack_members(&stack_id).unwrap();
        assert_eq!(members_after_hero[0].id, Some(id2));
        assert_eq!(members_after_hero[0].stack_order, 0);

        // 3. List stacks
        let stacks = db.list_stacks(None).unwrap();
        assert_eq!(stacks.len(), 1);
        assert_eq!(stacks[0].stack_id, stack_id);
        assert_eq!(stacks[0].count, 3);
        assert_eq!(stacks[0].hero_image_id, Some(id2));

        // 4. Cull candidates: non-hero with rating < 3 or unrated
        let cull_ids = db.get_stack_cull_candidate_ids(&stack_id, 3).unwrap();
        // id2 is hero (exempt), id1 has rating 4 (>=3 exempt), id3 has no rating (<3 cull candidate)
        assert_eq!(cull_ids, vec![id3]);

        // 5. Cleanup queue
        let q_id = db
            .enqueue_cleanup("/source/temp.png", id1, 24, 100, "test_hash")
            .unwrap();
        assert!(q_id > 0);

        let due_now = db.list_due_cleanups(0).unwrap();
        assert!(due_now.is_empty());

        let future_timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
            + 100_000;
        let due_future = db.list_due_cleanups(future_timestamp).unwrap();
        assert_eq!(due_future.len(), 1);
        assert_eq!(due_future[0].source_file_path, "/source/temp.png");

        db.update_cleanup_status(q_id, "deleted").unwrap();
        let queue = db.get_cleanup_queue(10).unwrap();
        assert_eq!(queue[0].status, "deleted");

        // 6. Unstack
        let unstacked = db.unstack_images(&stack_id).unwrap();
        assert_eq!(unstacked, 3);
        assert!(db.get_stack_members(&stack_id).unwrap().is_empty());
    }

    #[test]
    fn merge_stacks_flattens_members_and_preserves_target_hero() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test/merge").unwrap();
        let base = ImageFile {
            id: None,
            folder_id: Some(folder.id),
            path: String::new(),
            size_bytes: 1024,
            modified_at: 100,
            container: Container::Png,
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
        let ids = (0..6)
            .map(|index| {
                let mut file = base.clone();
                file.path = format!("/test/merge/img{index}.png");
                db.upsert_file(&file).unwrap()
            })
            .collect::<Vec<_>>();

        let target = db.stack_images(&ids[0..2], Some("target")).unwrap();
        let source = db.stack_images(&ids[2..4], Some("source")).unwrap();
        db.set_stack_hero(&target, ids[1]).unwrap();

        let count = db
            .merge_stacks(
                &target,
                &[source.clone(), source],
                &[ids[4], ids[4], ids[5]],
            )
            .unwrap();

        let members = db.get_stack_members(&target).unwrap();
        assert_eq!(count, 6);
        assert_eq!(
            members
                .iter()
                .filter_map(|file| file.id)
                .collect::<Vec<_>>(),
            vec![ids[1], ids[0], ids[2], ids[3], ids[4], ids[5]],
        );
        assert_eq!(members[0].stack_order, 0);
        assert!(db.get_stack_members("source").unwrap().is_empty());
    }

    #[test]
    fn merge_stacks_rejects_an_unexpanded_stacked_file() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test/merge-validation").unwrap();
        let mut file = ImageFile {
            id: None,
            folder_id: Some(folder.id),
            path: "/test/merge-validation/a.png".to_string(),
            size_bytes: 1,
            modified_at: 1,
            container: Container::Png,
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
        let id1 = db.upsert_file(&file).unwrap();
        file.path = "/test/merge-validation/b.png".to_string();
        let id2 = db.upsert_file(&file).unwrap();
        file.path = "/test/merge-validation/c.png".to_string();
        let id3 = db.upsert_file(&file).unwrap();
        let target = db.stack_images(&[id1], Some("target")).unwrap();
        db.stack_images(&[id2, id3], Some("source")).unwrap();

        let error = db.merge_stacks(&target, &[], &[id2]).unwrap_err();
        assert!(matches!(
            error,
            DatabaseError::FileAlreadyStacked { file_id, .. } if file_id == id2
        ));
        assert_eq!(db.get_stack_members(&target).unwrap().len(), 1);
        assert_eq!(db.get_stack_members("source").unwrap().len(), 2);
    }

    #[test]
    fn folder_path_filtering_recursive_and_single_level() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/library").unwrap();

        let make_file = |path: &str| ImageFile {
            id: None,
            folder_id: Some(folder.id),
            path: path.to_string(),
            size_bytes: 100,
            modified_at: 1000,
            container: Container::Png,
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

        db.upsert_file(&make_file("/library/root_img.png")).unwrap();
        db.upsert_file(&make_file("/library/project_a/a1.png"))
            .unwrap();
        db.upsert_file(&make_file("/library/project_a/sub/a2.png"))
            .unwrap();
        db.upsert_file(&make_file("/library/project_b/b1.png"))
            .unwrap();

        // Count under path
        assert_eq!(db.count_files_under_path(folder.id, "/library").unwrap(), 4);
        assert_eq!(
            db.count_files_under_path(folder.id, "/library/project_a")
                .unwrap(),
            2
        );
        assert_eq!(
            db.count_files_under_path(folder.id, "/library/project_a/sub")
                .unwrap(),
            1
        );
        assert_eq!(
            db.count_files_under_path(folder.id, "/library/project_b")
                .unwrap(),
            1
        );

        // Search recursive under project_a
        let recursive_crit = SearchCriteria {
            folder_id: Some(folder.id),
            folder_path: Some("/library/project_a".to_string()),
            recursive: Some(true),
            ..Default::default()
        };
        let res_rec = db.search_files(&recursive_crit).unwrap();
        assert_eq!(res_rec.len(), 2);

        // Search single-level under project_a (only immediate files, not in sub/)
        let single_crit = SearchCriteria {
            folder_id: Some(folder.id),
            folder_path: Some("/library/project_a".to_string()),
            recursive: Some(false),
            ..Default::default()
        };
        let res_single = db.search_files(&single_crit).unwrap();
        assert_eq!(res_single.len(), 1);
        assert_eq!(res_single[0].path, "/library/project_a/a1.png");

        // Search single-level on root
        let root_single = SearchCriteria {
            folder_id: Some(folder.id),
            folder_path: Some("/library".to_string()),
            recursive: Some(false),
            ..Default::default()
        };
        let res_root = db.search_files(&root_single).unwrap();
        assert_eq!(res_root.len(), 1);
        assert_eq!(res_root[0].path, "/library/root_img.png");
    }

    #[test]
    fn update_file_prompt_works_and_respects_safeguards() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/test_prompt").unwrap();
        let mut file = image(folder.id, "/test_prompt/img.png");
        file.metadata = None;
        let id = db.upsert_file(&file).unwrap();

        // 1. Write prompt to file with no initial prompt
        let updated = db
            .update_file_prompt(id, "1girl, solo, smile", false, false)
            .unwrap();
        assert!(updated);
        let reloaded = db.get_file_by_id(id).unwrap().unwrap();
        assert_eq!(
            reloaded.metadata.as_ref().unwrap().prompt.as_deref(),
            Some("1girl, solo, smile")
        );

        // 2. Attempt to overwrite when allow_override is false -> should return false and not overwrite
        let overwritten = db
            .update_file_prompt(id, "new prompt", false, false)
            .unwrap();
        assert!(!overwritten);
        let reloaded2 = db.get_file_by_id(id).unwrap().unwrap();
        assert_eq!(
            reloaded2.metadata.as_ref().unwrap().prompt.as_deref(),
            Some("1girl, solo, smile")
        );

        // 3. Append to existing prompt when allow_override is true
        let appended = db
            .update_file_prompt(id, "night sky, outdoors", true, true)
            .unwrap();
        assert!(appended);
        let reloaded3 = db.get_file_by_id(id).unwrap().unwrap();
        assert_eq!(
            reloaded3.metadata.as_ref().unwrap().prompt.as_deref(),
            Some("1girl, solo, smile, night sky, outdoors")
        );

        // 4. Overwrite when allow_override is true
        let replaced = db
            .update_file_prompt(id, "masterpiece, best quality", false, true)
            .unwrap();
        assert!(replaced);
        let reloaded4 = db.get_file_by_id(id).unwrap().unwrap();
        assert_eq!(
            reloaded4.metadata.as_ref().unwrap().prompt.as_deref(),
            Some("masterpiece, best quality")
        );
    }
}

#[cfg(test)]
mod open_mode_tests {
    use super::*;
    use crate::migrations::{LATEST_VERSION, MIGRATIONS};
    use rusqlite::Connection;

    fn old_database(path: &Path, migrations: usize, journal_mode: &str) {
        let conn = Connection::open(path).unwrap();
        conn.pragma_update(None, "journal_mode", journal_mode)
            .unwrap();
        for migration in &MIGRATIONS[..migrations] {
            conn.execute_batch(migration).unwrap();
        }
        conn.pragma_update(None, "user_version", migrations as i64)
            .unwrap();
    }

    #[test]
    fn read_only_never_creates_a_missing_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing.db");
        let error = Database::open_read_only(&path).err().unwrap();
        assert!(matches!(error, DatabaseError::LibraryNotFound(_)));
        assert!(!path.exists());
    }

    #[test]
    fn read_only_rejects_writes_and_keeps_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("omera.db");
        {
            let db = Database::connect(&path).unwrap();
            db.meta_set("fixture", "preserved").unwrap();
        }
        let db = Database::open_read_only(&path).unwrap();
        assert_eq!(db.user_version().unwrap(), LATEST_VERSION);
        assert_eq!(
            db.meta_get("fixture").unwrap().as_deref(),
            Some("preserved")
        );
        let write = db.meta_set("fixture", "changed");
        assert!(write.is_err());
        let query_only: i64 = db
            .connection()
            .pragma_query_value(None, "query_only", |row| row.get(0))
            .unwrap();
        assert_eq!(query_only, 1);
        assert_eq!(
            db.meta_get("fixture").unwrap().as_deref(),
            Some("preserved")
        );
    }

    #[test]
    fn read_only_rejects_older_and_newer_schemas_without_modifying_them() {
        let dir = tempfile::tempdir().unwrap();

        let old_path = dir.path().join("old.db");
        old_database(&old_path, 12, "DELETE");
        let error = Database::open_read_only(&old_path).err().unwrap();
        assert!(matches!(
            error,
            DatabaseError::SchemaUpgradeRequired { found: 12, latest } if latest == LATEST_VERSION
        ));
        let conn = Connection::open(&old_path).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 12);
        let journal: String = conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert_eq!(journal.to_ascii_lowercase(), "delete");

        let new_path = dir.path().join("new.db");
        {
            let conn = Connection::open(&new_path).unwrap();
            conn.pragma_update(None, "user_version", LATEST_VERSION + 1)
                .unwrap();
        }
        let error = Database::open_read_only(&new_path).err().unwrap();
        assert!(matches!(
            error,
            DatabaseError::UnsupportedSchema { found, latest }
                if found == LATEST_VERSION + 1 && latest == LATEST_VERSION
        ));
        let conn = Connection::open(&new_path).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, LATEST_VERSION + 1);
    }

    #[test]
    fn read_only_preserves_existing_journal_mode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("delete-mode.db");
        old_database(&path, MIGRATIONS.len(), "DELETE");
        let db = Database::open_read_only(&path).unwrap();
        let journal: String = db
            .connection()
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .unwrap();
        assert_eq!(journal.to_ascii_lowercase(), "delete");
    }

    #[test]
    fn read_write_requires_existing_database_and_migrates() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.db");
        assert!(matches!(
            Database::open_read_write(&missing).err().unwrap(),
            DatabaseError::LibraryNotFound(_)
        ));
        assert!(!missing.exists());

        let old_path = dir.path().join("old.db");
        old_database(&old_path, 12, "DELETE");
        let db = Database::open_read_write(&old_path).unwrap();
        assert_eq!(db.user_version().unwrap(), LATEST_VERSION);
        assert!(db.meta_get("library_id").unwrap().is_some());
    }

    #[test]
    fn curation_setters_and_membership_queries_work() {
        let db = Database::connect_in_memory().unwrap();
        let folder = db.add_folder("/lib").unwrap();
        let first = db
            .upsert_file(&ImageFile {
                id: None,
                folder_id: Some(folder.id),
                path: "/lib/a.png".to_string(),
                size_bytes: 1,
                modified_at: 1,
                container: Container::Png,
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
        let second = db
            .upsert_file(&ImageFile {
                id: None,
                folder_id: Some(folder.id),
                path: "/lib/b.png".to_string(),
                size_bytes: 1,
                modified_at: 1,
                container: Container::Png,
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
        db.set_file_notes(first, Some("remember this")).unwrap();
        assert_eq!(
            db.get_file_by_id(first).unwrap().unwrap().notes.as_deref(),
            Some("remember this")
        );
        db.set_file_notes(first, None).unwrap();
        assert!(db.get_file_by_id(first).unwrap().unwrap().notes.is_none());
        assert!(matches!(
            db.set_file_notes(9999, Some("x")).unwrap_err(),
            DatabaseError::FileNotFound(9999)
        ));

        let tag = db.create_tag("portrait", None).unwrap();
        db.set_tag_color(tag.id, Some("#3b82f6")).unwrap();
        assert_eq!(
            db.get_tag(tag.id).unwrap().unwrap().color.as_deref(),
            Some("#3b82f6")
        );
        assert!(matches!(
            db.set_tag_color(9999, Some("#fff")).unwrap_err(),
            DatabaseError::TagNotFound(9999)
        ));

        let album = db.create_album("Refs", None).unwrap();
        db.set_album_description(album.id, Some("reference set"))
            .unwrap();
        assert_eq!(
            db.get_album(album.id)
                .unwrap()
                .unwrap()
                .description
                .as_deref(),
            Some("reference set")
        );
        let missing_album = db.ensure_system_album(SYSTEM_ALBUM_MISSING).unwrap();
        assert!(matches!(
            db.set_album_description(missing_album.id, Some("x"))
                .unwrap_err(),
            DatabaseError::SystemAlbumReadOnly(_)
        ));

        db.tag_file(first, tag.id).unwrap();
        db.add_file_to_album(album.id, first).unwrap();
        db.add_file_to_album(missing_album.id, first).unwrap_err();
        assert_eq!(
            db.tag_ids_for_files(&[first, second]).unwrap(),
            HashMap::from([(first, vec![tag.id])])
        );
        assert_eq!(
            db.album_ids_for_files(&[first, second]).unwrap(),
            HashMap::from([(first, vec![album.id])])
        );
    }
}
