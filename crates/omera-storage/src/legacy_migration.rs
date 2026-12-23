//! Safe, WAL-preserving SQLite migration engine and receipt persistence for Berry -> Omera.
use omera_domain::{DiscoveredSource, MigrationError, MigrationReceipt};
use rusqlite::{backup::Backup, Connection, OpenFlags};
use std::{path::Path, time::Duration};

pub const RECEIPT_FILENAME: &str = "migration_receipt.json";

/// Validate a source database for integrity, foreign keys, and supported schema version.
pub fn validate_source_database(path: &Path) -> Result<Connection, MigrationError> {
    if !path.exists() {
        return Err(MigrationError::new(
            "SOURCE_CHANGED",
            "error.migration.source_not_found",
            false,
            Some(format!("Database file not found at {}", path.display())),
        ));
    }

    let conn =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| {
            MigrationError::new(
                "SOURCE_BUSY",
                "error.migration.cannot_open_source",
                true,
                Some(e.to_string()),
            )
        })?;

    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|e| {
            MigrationError::new(
                "INTEGRITY_FAILED",
                "error.migration.integrity_failed",
                false,
                Some(e.to_string()),
            )
        })?;

    if integrity != "ok" {
        return Err(MigrationError::new(
            "INTEGRITY_FAILED",
            "error.migration.integrity_failed",
            false,
            Some(format!("SQLite integrity check failed: {integrity}")),
        ));
    }

    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| {
            MigrationError::new(
                "UNSUPPORTED_SCHEMA",
                "error.migration.unsupported_schema",
                false,
                Some(e.to_string()),
            )
        })?;

    if !(1..=crate::migrations::LATEST_VERSION).contains(&version) {
        return Err(MigrationError::new(
            "UNSUPPORTED_SCHEMA",
            "error.migration.unsupported_schema",
            false,
            Some(format!(
                "Source database schema version {version} is outside supported range 1..={}",
                crate::migrations::LATEST_VERSION
            )),
        ));
    }

    let fk_violations: bool = conn
        .prepare("PRAGMA foreign_key_check")
        .and_then(|mut stmt| stmt.exists([]))
        .map_err(|e| {
            MigrationError::new(
                "INTEGRITY_FAILED",
                "error.migration.foreign_key_failed",
                false,
                Some(e.to_string()),
            )
        })?;

    if fk_violations {
        return Err(MigrationError::new(
            "INTEGRITY_FAILED",
            "error.migration.foreign_key_failed",
            false,
            Some("Source database contains foreign-key relationship violations".into()),
        ));
    }

    Ok(conn)
}

/// Discover a potential legacy data root and return its inventory metrics.
pub fn discover_database_source(
    root_path: &Path,
    identifier: &str,
) -> Result<Option<DiscoveredSource>, String> {
    let db_path = root_path.join("berry.db");
    if !db_path.exists() {
        return Ok(None);
    }
    crate::migration_paths::plain_metadata(root_path)?;
    crate::migration_paths::plain_metadata(&db_path)?;

    let mut db_size = std::fs::metadata(&db_path)
        .map(|m| m.len())
        .unwrap_or_default();

    let wal_path = root_path.join("berry.db-wal");
    if wal_path.exists() {
        db_size += std::fs::metadata(&wal_path)
            .map(|m| m.len())
            .unwrap_or_default();
    }
    let shm_path = root_path.join("berry.db-shm");
    if shm_path.exists() {
        db_size += std::fs::metadata(&shm_path)
            .map(|m| m.len())
            .unwrap_or_default();
    }

    let config_path = root_path.join("config.json");
    let config_path_str = if config_path.exists() {
        Some(config_path.to_string_lossy().to_string())
    } else {
        None
    };

    // Calculate total app directory size
    let total_size = calculate_dir_size(root_path);

    // Inspect database details safely
    let mut file_count = 0u64;
    let mut schema_version = 0i64;
    let mut is_locked = false;

    match Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        Ok(conn) => {
            if let Ok(v) = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)) {
                schema_version = v;
            }
            if let Ok(c) = conn.query_row("SELECT COUNT(*) FROM files", [], |r| r.get::<_, i64>(0))
            {
                file_count = c.max(0) as u64;
            }
        }
        Err(_) => {
            is_locked = true;
        }
    }
    is_locked |= crate::migration_paths::database_in_use(&db_path);

    let source_id = format!("{}_{}", identifier, sanitize_path_id(root_path));

    Ok(Some(DiscoveredSource {
        source_id,
        identifier: identifier.to_string(),
        root_path: root_path.to_string_lossy().to_string(),
        database_path: db_path.to_string_lossy().to_string(),
        config_path: config_path_str,
        file_count,
        database_size_bytes: db_size,
        total_size_bytes: total_size,
        schema_version,
        is_locked,
    }))
}

/// Copy database snapshot through the SQLite Backup API (including WAL content),
/// validate, upgrade staged copy to LATEST_VERSION, and atomically publish to destination.
pub fn migrate_database(
    source_db: &Path,
    destination_db: &Path,
    staging_dir: &Path,
) -> Result<u64, MigrationError> {
    if destination_db.exists() {
        return Err(MigrationError::new(
            "DESTINATION_EXISTS",
            "error.migration.destination_exists",
            false,
            Some(format!(
                "Target database {} already exists",
                destination_db.display()
            )),
        ));
    }
    // Writing the migrated database is schema/recovery work for the destination.
    let library = crate::locks::library_identity_hash(destination_db).map_err(|e| {
        MigrationError::new(
            "INTEGRITY_FAILED",
            "error.migration.invalid_destination",
            false,
            Some(e),
        )
    })?;
    let _schema_lock = crate::locks::try_acquire(
        destination_db,
        crate::locks::LockClass::SchemaRecovery,
        "migrate",
        &library,
    )
    .map_err(|e| {
        MigrationError::new(
            "SOURCE_BUSY",
            "error.migration.source_busy",
            true,
            Some(e.to_string()),
        )
    })?;

    let source_conn = validate_source_database(source_db)?;

    let dest_parent = destination_db.parent().ok_or_else(|| {
        MigrationError::new(
            "INTEGRITY_FAILED",
            "error.migration.invalid_destination",
            false,
            Some("Destination path has no parent directory".into()),
        )
    })?;
    std::fs::create_dir_all(dest_parent).map_err(|e| {
        MigrationError::new(
            "INTEGRITY_FAILED",
            "error.migration.cannot_create_dir",
            false,
            Some(e.to_string()),
        )
    })?;

    // Create staged database file in staging_dir
    let staged_db_path = staging_dir.join("omera.staged.db");
    {
        let mut staged_conn = Connection::open(&staged_db_path).map_err(|e| {
            MigrationError::new(
                "INTEGRITY_FAILED",
                "error.migration.staging_error",
                false,
                Some(e.to_string()),
            )
        })?;

        // SQLite online backup API safely captures all committed WAL pages without blocking readers
        Backup::new(&source_conn, &mut staged_conn)
            .map_err(|e| {
                MigrationError::new(
                    "INTEGRITY_FAILED",
                    "error.migration.backup_failed",
                    false,
                    Some(e.to_string()),
                )
            })?
            .run_to_completion(128, Duration::from_millis(5), None)
            .map_err(|e| {
                MigrationError::new(
                    "INTEGRITY_FAILED",
                    "error.migration.backup_failed",
                    false,
                    Some(e.to_string()),
                )
            })?;

        staged_conn.close().map_err(|(_, e)| {
            MigrationError::new(
                "INTEGRITY_FAILED",
                "error.migration.staging_close_error",
                false,
                Some(e.to_string()),
            )
        })?;
    }

    // Connect to staged copy with Database::connect to apply migrations up to LATEST_VERSION
    let migrated = crate::Database::connect(&staged_db_path).map_err(|e| {
        MigrationError::new(
            "INTEGRITY_FAILED",
            "error.migration.migration_apply_failed",
            false,
            Some(e.to_string()),
        )
    })?;

    // Cache files are never imported; rebuild their derived manifest lazily.
    migrated
        .connection()
        .execute("DELETE FROM thumbnail_cache_entries", [])
        .map_err(|e| {
            MigrationError::new(
                "INTEGRITY_FAILED",
                "error.migration.cache_reset_failed",
                false,
                Some(e.to_string()),
            )
        })?;

    // Consolidate staged database to clean rollback journal
    migrated
        .connection()
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE;")
        .map_err(|e| {
            MigrationError::new(
                "INTEGRITY_FAILED",
                "error.migration.checkpoint_failed",
                false,
                Some(e.to_string()),
            )
        })?;

    drop(migrated);

    // Validate the migrated staged database
    validate_source_database(&staged_db_path)?;

    // Atomically persist to destination_db
    let mut temp = tempfile::NamedTempFile::new_in(dest_parent).map_err(|e| {
        MigrationError::new(
            "INTEGRITY_FAILED",
            "error.migration.temp_file_error",
            false,
            Some(e.to_string()),
        )
    })?;

    let mut staged_file = std::fs::File::open(&staged_db_path).map_err(|e| {
        MigrationError::new(
            "INTEGRITY_FAILED",
            "error.migration.open_staged_error",
            false,
            Some(e.to_string()),
        )
    })?;

    std::io::copy(&mut staged_file, temp.as_file_mut()).map_err(|e| {
        MigrationError::new(
            "INTEGRITY_FAILED",
            "error.migration.copy_error",
            false,
            Some(e.to_string()),
        )
    })?;

    temp.as_file().sync_all().map_err(|e| {
        MigrationError::new(
            "INTEGRITY_FAILED",
            "error.migration.sync_error",
            false,
            Some(e.to_string()),
        )
    })?;

    temp.persist_noclobber(destination_db).map_err(|e| {
        MigrationError::new(
            "DESTINATION_EXISTS",
            "error.migration.persist_collision",
            false,
            Some(e.to_string()),
        )
    })?;

    let final_size = std::fs::metadata(destination_db)
        .map(|m| m.len())
        .unwrap_or(0);

    Ok(final_size)
}

/// Atomically write a durable migration receipt to the destination directory.
pub fn save_receipt(destination_root: &Path, receipt: &MigrationReceipt) -> Result<(), String> {
    std::fs::create_dir_all(destination_root).map_err(|e| e.to_string())?;
    let receipt_path = destination_root.join(RECEIPT_FILENAME);
    let bytes = serde_json::to_vec_pretty(receipt).map_err(|e| e.to_string())?;

    let mut temp = tempfile::NamedTempFile::new_in(destination_root).map_err(|e| e.to_string())?;
    use std::io::Write;
    temp.write_all(&bytes).map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(&receipt_path).map_err(|e| e.to_string())?;

    Ok(())
}

/// Load the durable migration receipt from the destination directory if present.
pub fn load_receipt(destination_root: &Path) -> Result<Option<MigrationReceipt>, String> {
    let receipt_path = destination_root.join(RECEIPT_FILENAME);
    if !receipt_path.exists() {
        return Ok(None);
    }
    let content = std::fs::read(&receipt_path).map_err(|e| e.to_string())?;
    let receipt: MigrationReceipt = serde_json::from_slice(&content).map_err(|e| e.to_string())?;
    Ok(Some(receipt))
}

/// Verify that destination omera.db exists, is non-empty, and passes integrity check.
pub fn verify_destination_health(destination_db: &Path) -> Result<bool, String> {
    if !destination_db.exists() {
        return Ok(false);
    }
    match validate_source_database(destination_db) {
        Ok(_) => Ok(true),
        Err(e) => Err(format!("Destination database unhealthy: {e}")),
    }
}

/// Check all persistent user tables, rather than just images and folders.
/// Returns false if the file does not exist, cannot be opened, or contains user data.
pub fn is_database_empty(db_path: &Path) -> bool {
    if !db_path.exists() {
        return false;
    }
    match Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        Ok(conn) => {
            let Ok(mut statement) = conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name != 'thumbnail_cache_entries'") else { return false; };
            let Ok(tables) = statement.query_map([], |row| row.get::<_, String>(0)) else {
                return false;
            };
            let mut found_table = false;
            for table in tables {
                let Ok(table) = table else {
                    return false;
                };
                found_table = true;
                let quoted = table.replace('"', "\"\"");
                // Reserved system albums are created by migrations and are not user data.
                let query = if table == "albums" {
                    "SELECT EXISTS(SELECT 1 FROM \"albums\" WHERE system_kind IS NULL LIMIT 1)"
                        .to_string()
                } else if table == "meta" {
                    // The library identity row is created by migrations and is not user data.
                    "SELECT EXISTS(SELECT 1 FROM \"meta\" WHERE key != 'library_id' LIMIT 1)"
                        .to_string()
                } else {
                    format!("SELECT EXISTS(SELECT 1 FROM \"{quoted}\" LIMIT 1)")
                };
                if conn.query_row(&query, [], |row| row.get::<_, bool>(0)) != Ok(false) {
                    return false;
                }
            }
            found_table
        }
        Err(_) => false,
    }
}

/// Verify that a destination model artifact (file or directory) exists, is readable,
/// and is non-empty. If source was a directory, destination must contain at least as many files.
pub fn validate_model_artifact_health(
    source_path: &Path,
    dest_path: &Path,
) -> Result<bool, String> {
    if !dest_path.exists() {
        return Ok(false);
    }

    if source_path.is_file() {
        if !dest_path.is_file() {
            return Ok(false);
        }
        let source_len = std::fs::metadata(source_path).map(|m| m.len()).unwrap_or(0);
        let dest_len = std::fs::metadata(dest_path).map(|m| m.len()).unwrap_or(0);
        if dest_len == 0 || (source_len > 0 && dest_len < source_len) {
            return Ok(false);
        }
    } else if source_path.is_dir() {
        if !dest_path.is_dir() {
            return Ok(false);
        }
        let source_count = count_dir_entries(source_path);
        let dest_count = count_dir_entries(dest_path);
        if dest_count == 0 || (source_count > 0 && dest_count < source_count) {
            return Ok(false);
        }
    } else {
        // Source no longer exists or special file: destination must exist and be non-empty
        let dest_len = if dest_path.is_file() {
            std::fs::metadata(dest_path).map(|m| m.len()).unwrap_or(0)
        } else {
            calculate_dir_size(dest_path)
        };
        if dest_len == 0 {
            return Ok(false);
        }
    }

    Ok(true)
}

fn count_dir_entries(dir: &Path) -> usize {
    let mut count = 0;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Ok(meta) = crate::migration_paths::plain_metadata(&entry.path()) {
                if meta.is_file() {
                    count += 1;
                } else if meta.is_dir() && !meta.is_symlink() {
                    count += count_dir_entries(&entry.path());
                }
            }
        }
    }
    count
}

fn calculate_dir_size(dir: &Path) -> u64 {
    let mut total = 0u64;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Ok(meta) = crate::migration_paths::plain_metadata(&entry.path()) {
                if meta.is_file() {
                    total += meta.len();
                } else if meta.is_dir() {
                    let path = entry.path();
                    let name = entry.file_name();
                    let name_str = name.to_string_lossy();
                    // Exclude external mounts or backups from app-data size calculation
                    if !name_str.starts_with('.') && !meta.is_symlink() {
                        total += calculate_dir_size(&path);
                    }
                }
            }
        }
    }
    total
}

fn sanitize_path_id(path: &Path) -> String {
    path.to_string_lossy()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_discover_database_source_none_when_no_db() {
        let dir = tempfile::tempdir().unwrap();
        let res = discover_database_source(dir.path(), "com.berryuiki.berryaistudio").unwrap();
        assert!(res.is_none());
    }

    #[test]
    fn test_discover_and_migrate_database_wal_preservation() {
        let source_dir = tempfile::tempdir().unwrap();
        let dest_dir = tempfile::tempdir().unwrap();
        let staging_dir = tempfile::tempdir().unwrap();

        let source_db = source_dir.path().join("berry.db");
        let dest_db = dest_dir.path().join("omera.db");

        // Create a database with pending WAL content
        let conn = crate::Database::connect(&source_db).unwrap();
        conn.connection()
            .execute("INSERT INTO tags(name) VALUES ('wal_tag')", [])
            .unwrap();

        // Discover source
        let discovered = discover_database_source(source_dir.path(), "com.berryuiki.berryaistudio")
            .unwrap()
            .expect("should find source");
        assert_eq!(discovered.identifier, "com.berryuiki.berryaistudio");
        assert!(discovered.database_size_bytes > 0);

        // Migrate
        let final_size = migrate_database(&source_db, &dest_db, staging_dir.path()).unwrap();
        assert!(final_size > 0);
        assert!(dest_db.exists());

        // Validate dest DB contains the WAL data and is healthy
        assert!(verify_destination_health(&dest_db).unwrap());
        let dest_conn = crate::Database::connect(&dest_db).unwrap();
        let tags = dest_conn.list_tags().unwrap();
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].name, "wal_tag");

        // Re-migrating to existing destination must error with DESTINATION_EXISTS
        let err = migrate_database(&source_db, &dest_db, staging_dir.path()).unwrap_err();
        assert_eq!(err.code, "DESTINATION_EXISTS");
    }

    #[test]
    fn test_is_database_empty() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("test.db");

        // Non-existent database
        assert!(!is_database_empty(&db_path));

        // Newly created database via Database::connect (runs migrations, but 0 files / 0 folders)
        let db = crate::Database::connect(&db_path).unwrap();
        assert!(is_database_empty(&db_path));

        // Add a folder
        db.add_folder("/test/folder").unwrap();
        assert!(!is_database_empty(&db_path));
    }

    #[test]
    fn tags_and_albums_without_images_are_not_an_empty_library() {
        for table in ["tags", "albums"] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("omera.db");
            let db = crate::Database::connect(&path).unwrap();
            db.connection()
                .execute(
                    &format!("INSERT INTO {table}(name) VALUES ('user data')"),
                    [],
                )
                .unwrap();
            assert!(!is_database_empty(&path));
        }
    }

    #[test]
    fn migration_excludes_thumbnail_files_and_resets_only_the_copied_manifest() {
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let staging = tempfile::tempdir().unwrap();
        let source_path = source.path().join("berry.db");
        let cache_dir = source.path().join("thumbnails");
        std::fs::create_dir(&cache_dir).unwrap();
        let cached_file = cache_dir.join("example.webp");
        std::fs::write(&cached_file, b"legacy thumbnail").unwrap();
        let db = crate::Database::connect(&source_path).unwrap();
        db.connection()
            .execute(
                "INSERT INTO thumbnail_cache_entries VALUES (1, 0, 384, 'webp', ?1, 16, 0)",
                [cached_file.to_string_lossy().as_ref()],
            )
            .unwrap();
        let target_path = target.path().join("omera.db");
        migrate_database(&source_path, &target_path, staging.path()).unwrap();
        let migrated = crate::Database::connect(&target_path).unwrap();
        let count = |conn: &Connection| {
            conn.query_row("SELECT COUNT(*) FROM thumbnail_cache_entries", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
        };
        assert_eq!(count(db.connection()), 1);
        assert_eq!(count(migrated.connection()), 0);
        assert_eq!(std::fs::read(&cached_file).unwrap(), b"legacy thumbnail");
        assert!(!target.path().join("thumbnails").exists());
    }

    #[test]
    fn test_receipt_save_and_load() {
        let dest_dir = tempfile::tempdir().unwrap();
        let receipt = MigrationReceipt {
            receipt_id: "test-receipt-1".into(),
            source_id: "src-1".into(),
            source_identifier: "com.berryuiki.berryaistudio".into(),
            source_root: "/path/to/src".into(),
            source_schema_version: 12,
            destination_root: dest_dir.path().to_string_lossy().to_string(),
            destination_db: dest_dir
                .path()
                .join("omera.db")
                .to_string_lossy()
                .to_string(),
            created_at: 123456789,
            artifacts: vec![],
            integrity_hash: "hash123".into(),
            cleanup_status: "pending".into(),
            source_revision: String::new(),
            activated_at: None,
            activation_requires_empty: false,
        };

        save_receipt(dest_dir.path(), &receipt).unwrap();
        let loaded = load_receipt(dest_dir.path())
            .unwrap()
            .expect("should load receipt");
        assert_eq!(loaded, receipt);
    }

    #[test]
    fn test_corrupt_database_rejected() {
        let source_dir = tempfile::tempdir().unwrap();
        let dest_dir = tempfile::tempdir().unwrap();
        let staging_dir = tempfile::tempdir().unwrap();

        let source_db = source_dir.path().join("berry.db");
        let dest_db = dest_dir.path().join("omera.db");

        std::fs::write(&source_db, b"sqlite format 3\0THIS_IS_CORRUPTED_DATA").unwrap();

        let err = migrate_database(&source_db, &dest_db, staging_dir.path()).unwrap_err();
        assert_eq!(err.code, "INTEGRITY_FAILED");
        assert!(!dest_db.exists());
    }

    #[test]
    fn test_future_schema_rejected() {
        let source_dir = tempfile::tempdir().unwrap();
        let dest_dir = tempfile::tempdir().unwrap();
        let staging_dir = tempfile::tempdir().unwrap();

        let source_db = source_dir.path().join("berry.db");
        let dest_db = dest_dir.path().join("omera.db");

        let conn = crate::Database::connect(&source_db).unwrap();
        conn.connection()
            .pragma_update(None, "user_version", crate::migrations::LATEST_VERSION + 1)
            .unwrap();
        drop(conn);

        let err = migrate_database(&source_db, &dest_db, staging_dir.path()).unwrap_err();
        assert_eq!(err.code, "UNSUPPORTED_SCHEMA");
        assert!(!dest_db.exists());
    }

    #[test]
    fn test_schema_upgrade_applied_to_copy_only() {
        let source_dir = tempfile::tempdir().unwrap();
        let dest_dir = tempfile::tempdir().unwrap();
        let staging_dir = tempfile::tempdir().unwrap();

        let source_db = source_dir.path().join("berry.db");
        let dest_db = dest_dir.path().join("omera.db");

        let conn = Connection::open(&source_db).unwrap();
        for sql in crate::migrations::MIGRATIONS.iter().take(2) {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 2).unwrap();
        drop(conn);

        migrate_database(&source_db, &dest_db, staging_dir.path()).unwrap();

        let source_conn = Connection::open(&source_db).unwrap();
        let source_version: i64 = source_conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(source_version, 2);

        let dest_conn = crate::Database::connect(&dest_db).unwrap();
        assert_eq!(
            dest_conn.user_version().unwrap(),
            crate::migrations::LATEST_VERSION
        );
    }

    #[test]
    fn test_legacy_berry_database_zero_loss_full_migration() {
        let source_dir = tempfile::tempdir().unwrap();
        let dest_dir = tempfile::tempdir().unwrap();
        let staging_dir = tempfile::tempdir().unwrap();

        let source_db = source_dir.path().join("berry.db");
        let dest_db = dest_dir.path().join("omera.db");

        // 1. Construct historical Berry database at schema version 4
        let conn = Connection::open(&source_db).unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        for sql in crate::migrations::MIGRATIONS.iter().take(4) {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 4).unwrap();

        // Populate historical folder
        conn.execute(
            "INSERT INTO folders (id, path, added_at) VALUES (1, '/media/legacy_photos', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();

        // Populate historical files with rich AI metadata
        let metadata_json = serde_json::json!({
            "format": "A1111",
            "prompt": "masterpiece, ultra-detailed cyberpunk cityscape, neon reflections, 8k",
            "negative_prompt": "blurry, low quality, artifacts, watermark",
            "steps": 30,
            "sampler": "DPM++ 2M Karras",
            "cfg_scale": 7.5,
            "seed": "987654321",
            "width": 1024,
            "height": 1024,
            "model_name": "cyberpunk_v2",
            "model_hash": "a1b2c3d4e5f6"
        })
        .to_string();

        conn.execute(
            "INSERT INTO files (id, folder_id, path, container, size_bytes, modified_at, metadata, rating, aesthetic_score, is_favorite, is_nsfw)
             VALUES (1, 1, '/media/legacy_photos/city.png', 'png', 2048576, 1700000000, ?1, 5, 0.92, 1, 0)",
            [&metadata_json],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO files (id, folder_id, path, container, size_bytes, modified_at, metadata, rating, aesthetic_score, is_favorite, is_nsfw)
             VALUES (2, 1, '/media/legacy_photos/avatar.jpg', 'jpg', 512000, 1700001000, NULL, 4, 0.78, 0, 0)",
            [],
        )
        .unwrap();

        // Populate historical album and album associations
        conn.execute(
            "INSERT INTO albums (id, name, description) VALUES (1, 'Cyberpunk Portfolio', 'Best generation works')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO album_files (album_id, file_id) VALUES (1, 1), (1, 2)",
            [],
        )
        .unwrap();

        // Populate historical tags and tag associations
        conn.execute(
            "INSERT INTO tags (id, name, color) VALUES (1, 'cyberpunk', '#3b82f6'), (2, 'masterpiece', '#10b981')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO file_tags (file_id, tag_id) VALUES (1, 1), (1, 2), (2, 1)",
            [],
        )
        .unwrap();

        drop(conn);

        // 2. Perform safe, non-destructive migration to Omera
        let migrated_bytes = migrate_database(&source_db, &dest_db, staging_dir.path()).unwrap();
        assert!(migrated_bytes > 0);
        assert!(dest_db.exists());

        // 3. Connect to destination Omera database and verify zero-loss integrity
        let omera_db = crate::Database::connect(&dest_db).unwrap();
        assert_eq!(
            omera_db.user_version().unwrap(),
            crate::migrations::LATEST_VERSION
        );

        // Verify folder and auto-migrated folder_type 'link'
        let folders = omera_db.list_folders().unwrap();
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].path, "/media/legacy_photos");
        assert_eq!(folders[0].folder_type, "link");

        // Verify files and metadata fidelity
        let file1 = omera_db
            .get_file_by_id(1)
            .unwrap()
            .expect("file 1 must exist");
        assert_eq!(file1.path, "/media/legacy_photos/city.png");
        assert_eq!(file1.size_bytes, 2048576);
        assert_eq!(file1.container, omera_domain::Container::Png);
        assert_eq!(file1.rating, Some(5));
        assert!(file1.is_favorite);
        assert!(!file1.is_nsfw);

        let meta = file1.metadata.expect("metadata must be preserved");
        assert_eq!(
            meta.prompt.as_deref(),
            Some("masterpiece, ultra-detailed cyberpunk cityscape, neon reflections, 8k")
        );
        assert_eq!(
            meta.negative_prompt.as_deref(),
            Some("blurry, low quality, artifacts, watermark")
        );
        assert_eq!(meta.steps, Some(30));
        assert_eq!(meta.sampler.as_deref(), Some("DPM++ 2M Karras"));
        assert_eq!(meta.cfg_scale, Some(7.5));
        assert_eq!(meta.seed.as_deref(), Some("987654321"));
        assert_eq!(meta.model_hash.as_deref(), Some("a1b2c3d4e5f6"));

        // Verify albums and relationships
        let albums = omera_db.list_albums().unwrap();
        assert_eq!(albums.len(), 1);
        assert_eq!(albums[0].name, "Cyberpunk Portfolio");
        assert_eq!(
            albums[0].description.as_deref(),
            Some("Best generation works")
        );

        let album_files = omera_db.list_album_files(albums[0].id).unwrap();
        assert_eq!(album_files.len(), 2);
        assert!(album_files.iter().any(|f| f.id == Some(1)));
        assert!(album_files.iter().any(|f| f.id == Some(2)));

        // Verify tags and relationships
        let tags = omera_db.list_tags().unwrap();
        assert_eq!(tags.len(), 2);
        let file1_tags = omera_db.get_file_tags(1).unwrap();
        assert_eq!(file1_tags.len(), 2);
        assert!(file1_tags.iter().any(|t| t.name == "cyberpunk"));
        assert!(file1_tags.iter().any(|t| t.name == "masterpiece"));

        let file2_tags = omera_db.get_file_tags(2).unwrap();
        assert_eq!(file2_tags.len(), 1);
        assert_eq!(file2_tags[0].name, "cyberpunk");

        drop(omera_db);

        // 4. Assert source database invariance (completely untouched)
        let source_conn = Connection::open(&source_db).unwrap();
        let src_version: i64 = source_conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(src_version, 4, "Source database version must remain 4");

        let src_file_count: i64 = source_conn
            .query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            src_file_count, 2,
            "Source files count must remain exactly 2"
        );
    }

    #[test]
    fn test_validate_model_artifact_health() {
        let src_dir = tempfile::tempdir().unwrap();
        let dest_dir = tempfile::tempdir().unwrap();

        let src_model = src_dir.path().join("model.onnx");
        let dest_model = dest_dir.path().join("model.onnx");

        // Destination missing
        std::fs::write(&src_model, b"weights-data-12345").unwrap();
        assert!(!validate_model_artifact_health(&src_model, &dest_model).unwrap());

        // Destination truncated / incomplete
        std::fs::write(&dest_model, b"short").unwrap();
        assert!(!validate_model_artifact_health(&src_model, &dest_model).unwrap());

        // Destination matching size / healthy
        std::fs::write(&dest_model, b"weights-data-12345").unwrap();
        assert!(validate_model_artifact_health(&src_model, &dest_model).unwrap());

        // Test directory model
        let src_models_dir = src_dir.path().join("models");
        let dest_models_dir = dest_dir.path().join("models");
        std::fs::create_dir_all(&src_models_dir).unwrap();
        std::fs::create_dir_all(&dest_models_dir).unwrap();

        std::fs::write(src_models_dir.join("m1.bin"), b"data1").unwrap();
        std::fs::write(src_models_dir.join("m2.bin"), b"data2").unwrap();

        // Dest directory empty
        assert!(!validate_model_artifact_health(&src_models_dir, &dest_models_dir).unwrap());

        // Dest directory partial
        std::fs::write(dest_models_dir.join("m1.bin"), b"data1").unwrap();
        assert!(!validate_model_artifact_health(&src_models_dir, &dest_models_dir).unwrap());

        // Dest directory complete
        std::fs::write(dest_models_dir.join("m2.bin"), b"data2").unwrap();
        assert!(validate_model_artifact_health(&src_models_dir, &dest_models_dir).unwrap());
    }
}
