//! Restore at startup, before opening application connections or starting workers.
use rusqlite::{backup::Backup, Connection, OpenFlags};
use std::{path::Path, time::Duration};

/// Stable error code for a restore source that belongs to another library.
pub const LIBRARY_MISMATCH_CODE: &str = "LIBRARY_MISMATCH";
/// Stable error code for a legacy restore source without a library identity.
pub const RESTORE_UNVERIFIED_CODE: &str = "RESTORE_UNVERIFIED";

fn validated_source(path: &Path) -> Result<Connection, String> {
    let source = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    let integrity: String = source
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    if integrity != "ok" {
        return Err(format!("Invalid backup: {integrity}"));
    }
    let version: i64 = source
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    if !(1..=crate::migrations::LATEST_VERSION).contains(&version) {
        return Err("Unsupported backup schema".into());
    }
    source
        .prepare("SELECT id, path FROM files LIMIT 0")
        .map_err(|e| e.to_string())?;
    let violations = source
        .prepare("PRAGMA foreign_key_check")
        .map_err(|e| e.to_string())?
        .exists([])
        .map_err(|e| e.to_string())?;
    if violations {
        return Err("Backup contains broken foreign-key relationships".into());
    }
    Ok(source)
}

/// Library identity (`meta.library_id`) stored in an open database, if any.
fn connection_library_id(conn: &Connection) -> Result<Option<String>, String> {
    let has_meta: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='meta')",
            [],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !has_meta {
        return Ok(None);
    }
    conn.query_row(
        "SELECT value FROM meta WHERE key = 'library_id'",
        [],
        |row| row.get::<_, String>(0),
    )
    .map(Some)
    .or_else(|error| match error {
        rusqlite::Error::QueryReturnedNoRows => Ok(None),
        other => Err(other.to_string()),
    })
    .map(|id| id.filter(|value| !value.trim().is_empty()))
}

fn file_library_id(path: &Path) -> Result<Option<String>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    connection_library_id(&conn)
}

/// Compare a validated restore source's library identity with the active
/// library. A source that carries a different `library_id` is always refused;
/// a legacy source (or a legacy active library) without an identity proceeds
/// only when `allow_unverified` is set (explicit user confirmation).
fn verify_restore_identity(
    source: &Connection,
    active: &Path,
    allow_unverified: bool,
) -> Result<(), String> {
    let source_id = connection_library_id(source)?;
    let active_id = file_library_id(active)?;
    if let (Some(source_id), Some(active_id)) = (source_id.as_deref(), active_id.as_deref()) {
        if source_id.eq_ignore_ascii_case(active_id) {
            return Ok(());
        }
        return Err(format!(
            "[{LIBRARY_MISMATCH_CODE}] This backup belongs to library {source_id}, but the active library is {active_id}. Restore was refused and no data was changed."
        ));
    }
    if allow_unverified {
        return Ok(());
    }
    let detail = match (source_id.as_deref(), active_id.as_deref()) {
        (None, _) => "This backup does not record a library identity (it may have been created by an older version).",
        (Some(_), None) => "The active library has no library identity to compare against.",
        _ => unreachable!("both identities are Some and were handled above"),
    };
    Err(format!(
        "[{RESTORE_UNVERIFIED_CODE}] {detail} Confirm the restore explicitly to continue."
    ))
}

/// Copy and upgrade a legacy library without changing the source or replacing
/// an existing destination. The SQLite backup API includes committed WAL data.
/// Caller owns configuration/credential migration and the activation receipt.
pub fn migrate_copy(source: &Path, destination: &Path) -> Result<(), String> {
    if destination.exists() {
        return Err("Destination library already exists; choose an explicit import".into());
    }
    // A library copy/migration is schema/recovery work for the destination.
    let library = crate::locks::library_identity_hash(destination)?;
    let _lock = crate::locks::try_acquire(
        destination,
        crate::locks::LockClass::SchemaRecovery,
        "migrate",
        &library,
    )
    .map_err(|error| error.to_string())?;
    let source = validated_source(source)?;
    let parent = destination
        .parent()
        .ok_or("Missing destination directory")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let staging = tempfile::tempdir_in(parent).map_err(|e| e.to_string())?;
    let staged_path = staging.path().join("library.db");
    copy_database(&source, &staged_path)?;
    let migrated = crate::Database::connect(&staged_path).map_err(|e| e.to_string())?;
    // Consolidate the staged copy before publishing a single database file.
    migrated
        .connection()
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE;")
        .map_err(|e| e.to_string())?;
    drop(migrated);
    drop(validated_source(&staged_path)?);
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    let mut input = std::fs::File::open(&staged_path).map_err(|e| e.to_string())?;
    std::io::copy(&mut input, temporary.as_file_mut()).map_err(|e| e.to_string())?;
    temporary.as_file().sync_all().map_err(|e| e.to_string())?;
    temporary
        .persist_noclobber(destination)
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn copy_database(source: &Connection, path: &Path) -> Result<(), String> {
    let mut destination = Connection::open(path).map_err(|e| e.to_string())?;
    Backup::new(source, &mut destination)
        .map_err(|e| e.to_string())?
        .run_to_completion(128, Duration::from_millis(5), None)
        .map_err(|e| e.to_string())?;
    destination.close().map_err(|(_, e)| e.to_string())?;
    Ok(())
}

/// Run `stage` under the exclusive schema/recovery lock of `active`.
fn with_stage_lock<T>(
    active: &Path,
    stage: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let library = crate::locks::library_identity_hash(active)?;
    let _lock = crate::locks::try_acquire(
        active,
        crate::locks::LockClass::SchemaRecovery,
        "restore",
        &library,
    )
    .map_err(|error| error.to_string())?;
    stage()
}

/// Stage a validated restore of `source` over `active`.
///
/// Fails closed unless the source carries the same `meta.library_id` as
/// `active`; a legacy source without any identity is accepted only when
/// `allow_unverified` is true. A legacy active library (no `library_id`) also
/// requires `allow_unverified`, because its identity cannot be compared.
/// Refusals leave every database file and its WAL/SHM untouched.
pub fn stage_restore(source: &Path, active: &Path, allow_unverified: bool) -> Result<(), String> {
    // Staging a restore is whole-library recovery work; take the exclusive
    // schema/recovery lock before touching the pending marker.
    with_stage_lock(active, || {
        let source = validated_source(source)?;
        verify_restore_identity(&source, active, allow_unverified)?;
        stage_validated_source(&source, active)
    })
}

/// Stage a restore without comparing library identities.
///
/// Only for journaled legacy-migration activation, where the destination is
/// verified empty and the migrated source deliberately replaces its
/// placeholder identity. User restores must use [`stage_restore`].
pub fn stage_restore_replacing_empty(source: &Path, active: &Path) -> Result<(), String> {
    with_stage_lock(active, || {
        let source = validated_source(source)?;
        stage_validated_source(&source, active)
    })
}

fn stage_validated_source(source: &Connection, active: &Path) -> Result<(), String> {
    let temporary =
        tempfile::NamedTempFile::new_in(active.parent().ok_or("Missing database directory")?)
            .map_err(|e| e.to_string())?;
    copy_database(source, temporary.path())?;
    temporary.as_file().sync_all().map_err(|e| e.to_string())?;
    // Never replace an already pending restore silently.
    temporary
        .persist_noclobber(active.with_extension("pending-restore.db"))
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn apply_pending_restore(active: &Path) -> Result<(), String> {
    let pending = active.with_extension("pending-restore.db");
    if !pending.exists() {
        return Ok(());
    }
    // Applying a pending restore is exclusive whole-library recovery work.
    let library = crate::locks::library_identity_hash(active)?;
    let _lock = crate::locks::try_acquire(
        active,
        crate::locks::LockClass::SchemaRecovery,
        "restore-apply",
        &library,
    )
    .map_err(|error| error.to_string())?;
    let source = validated_source(&pending)?;
    // Retain each recovery point. An interrupted activation may be retried;
    // never replace the only pre-restore copy with an already restored database.
    let rollback = active.with_extension(format!("pre-restore-{}.db", uuid::Uuid::new_v4()));
    if active.exists() {
        let original = validated_source(active)?;
        copy_database(&original, &rollback)?;
        validated_source(&rollback)?;
    }
    // SQLite's backup API updates the destination transactionally, including WAL.
    // All application workers and connections are still stopped at this point.
    copy_database(&source, active)?;
    validated_source(active)?;
    drop(source);
    std::fs::remove_file(pending).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Give a database the same library identity as `active`, as a real
    /// backup of that library would carry.
    fn adopt_identity(active: &Path, source: &Path) {
        let id = file_library_id(active).unwrap().unwrap();
        let conn = Connection::open(source).unwrap();
        conn.execute("UPDATE meta SET value = ?1 WHERE key = 'library_id'", [&id])
            .unwrap();
    }

    #[test]
    fn stages_without_touching_live_database_and_retains_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let active = dir.path().join("active.db");
        let source = dir.path().join("backup.db");
        let live = crate::Database::connect(&active).unwrap();
        let backup = crate::Database::connect(&source).unwrap();
        backup
            .connection()
            .execute("INSERT INTO tags(name) VALUES ('restored')", [])
            .unwrap();
        adopt_identity(&active, &source);
        stage_restore(&source, &active, false).unwrap();
        assert!(live.list_tags().unwrap().is_empty());
        drop(live);
        drop(backup);
        apply_pending_restore(&active).unwrap();
        assert_eq!(
            crate::Database::connect(&active)
                .unwrap()
                .list_tags()
                .unwrap()
                .len(),
            1
        );
        assert!(std::fs::read_dir(dir.path()).unwrap().any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("pre-restore-")));
    }
    #[test]
    fn rejects_invalid_backup_without_modifying_active() {
        let dir = tempfile::tempdir().unwrap();
        let active = dir.path().join("active.db");
        let bad = dir.path().join("bad.db");
        std::fs::write(&bad, b"invalid").unwrap();
        assert!(stage_restore(&bad, &active, false).is_err());
        assert!(!active.exists());
    }

    #[test]
    fn rejects_backup_from_another_library_and_leaves_active_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let active = dir.path().join("studio.omera.db");
        let source = dir.path().join("other.omera.db");
        let live = crate::Database::connect(&active).unwrap();
        live.connection()
            .execute("INSERT INTO tags(name) VALUES ('live')", [])
            .unwrap();
        let other = crate::Database::connect(&source).unwrap();
        other
            .connection()
            .execute("INSERT INTO tags(name) VALUES ('foreign')", [])
            .unwrap();
        drop(other);
        assert_ne!(
            file_library_id(&active).unwrap(),
            file_library_id(&source).unwrap()
        );
        let active_bytes = std::fs::read(&active).unwrap();

        // Even with explicit confirmation, a different library is refused.
        let error = stage_restore(&source, &active, true).unwrap_err();
        assert!(error.contains(LIBRARY_MISMATCH_CODE), "{error}");
        assert!(error.contains(&file_library_id(&source).unwrap().unwrap()));
        assert!(error.contains(&file_library_id(&active).unwrap().unwrap()));
        assert!(!active.with_extension("pending-restore.db").exists());
        assert_eq!(std::fs::read(&active).unwrap(), active_bytes);
        assert_eq!(live.list_tags().unwrap()[0].name, "live");
    }

    #[test]
    fn legacy_backup_without_identity_requires_unverified_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let active = dir.path().join("active.db");
        let source = dir.path().join("legacy.db");
        crate::Database::connect(&active).unwrap();
        let legacy = crate::Database::connect(&source).unwrap();
        legacy
            .connection()
            .execute("DELETE FROM meta WHERE key = 'library_id'", [])
            .unwrap();
        legacy
            .connection()
            .execute("INSERT INTO tags(name) VALUES ('legacy_tag')", [])
            .unwrap();
        drop(legacy);

        let error = stage_restore(&source, &active, false).unwrap_err();
        assert!(error.contains(RESTORE_UNVERIFIED_CODE), "{error}");
        assert!(!active.with_extension("pending-restore.db").exists());

        stage_restore(&source, &active, true).unwrap();
        apply_pending_restore(&active).unwrap();
        let restored = crate::Database::connect(&active).unwrap();
        assert_eq!(restored.list_tags().unwrap()[0].name, "legacy_tag");
    }

    #[test]
    fn legacy_active_library_requires_confirmation_before_restore() {
        let dir = tempfile::tempdir().unwrap();
        let active = dir.path().join("active.db");
        let source = dir.path().join("backup.db");
        let live = crate::Database::connect(&active).unwrap();
        live.connection()
            .execute("DELETE FROM meta WHERE key = 'library_id'", [])
            .unwrap();
        let backup = crate::Database::connect(&source).unwrap();
        backup
            .connection()
            .execute("INSERT INTO tags(name) VALUES ('restored')", [])
            .unwrap();
        drop(backup);

        let error = stage_restore(&source, &active, false).unwrap_err();
        assert!(error.contains(RESTORE_UNVERIFIED_CODE), "{error}");
        stage_restore(&source, &active, true).unwrap();
        drop(live);
        apply_pending_restore(&active).unwrap();
        assert_eq!(
            crate::Database::connect(&active)
                .unwrap()
                .list_tags()
                .unwrap()[0]
                .name,
            "restored"
        );
    }

    #[test]
    fn migration_copies_committed_wal_and_preserves_source() {
        let dir = tempfile::tempdir().unwrap();
        let source_path = dir.path().join("berry.db");
        let destination = dir.path().join("omera.db");
        let source = crate::Database::connect(&source_path).unwrap();
        source
            .connection()
            .execute("INSERT INTO tags(name) VALUES ('preserved')", [])
            .unwrap();
        assert!(source_path.with_extension("db-wal").exists());
        migrate_copy(&source_path, &destination).unwrap();
        assert_eq!(source.list_tags().unwrap()[0].name, "preserved");
        assert_eq!(
            crate::Database::connect(&destination)
                .unwrap()
                .list_tags()
                .unwrap()[0]
                .name,
            "preserved"
        );
        assert!(migrate_copy(&source_path, &destination).is_err());
    }

    #[test]
    fn migration_upgrades_only_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        let source_path = dir.path().join("berry.db");
        let destination = dir.path().join("omera.db");
        let source = Connection::open(&source_path).unwrap();
        for sql in crate::migrations::MIGRATIONS.iter().take(2) {
            source.execute_batch(sql).unwrap();
        }
        source.pragma_update(None, "user_version", 2).unwrap();
        migrate_copy(&source_path, &destination).unwrap();
        assert_eq!(
            source
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            2
        );
        assert_eq!(
            crate::Database::connect(&destination)
                .unwrap()
                .user_version()
                .unwrap(),
            crate::migrations::LATEST_VERSION
        );
    }

    #[test]
    fn future_schema_is_rejected_by_migration_and_normal_open() {
        let dir = tempfile::tempdir().unwrap();
        let source_path = dir.path().join("future.db");
        let destination = dir.path().join("omera.db");
        let source = crate::Database::connect(&source_path).unwrap();
        source
            .connection()
            .pragma_update(None, "user_version", crate::migrations::LATEST_VERSION + 1)
            .unwrap();
        drop(source);
        let before = std::fs::read(&source_path).unwrap();
        assert!(migrate_copy(&source_path, &destination).is_err());
        assert!(crate::Database::connect(&source_path).is_err());
        assert!(!destination.exists());
        assert_eq!(std::fs::read(&source_path).unwrap(), before);
    }

    #[test]
    fn test_stage_and_apply_restore_with_active_wal_connection() {
        let dir = tempfile::tempdir().unwrap();
        let active = dir.path().join("active.db");
        let source = dir.path().join("backup.db");

        // 1. Establish active live database in WAL mode with uncheckpointed commits
        let live = crate::Database::connect(&active).unwrap();
        live.connection()
            .execute("INSERT INTO tags(name) VALUES ('live_active')", [])
            .unwrap();

        // 2. Establish backup database with the same library identity
        let backup = crate::Database::connect(&source).unwrap();
        backup
            .connection()
            .execute("INSERT INTO tags(name) VALUES ('cloud_restored')", [])
            .unwrap();
        drop(backup);
        adopt_identity(&active, &source);

        // 3. Stage restore while live database has active connections and WAL pages open.
        // Under Windows mmap or active WAL, this MUST NOT fail with os error 1224 (user-mapped section open).
        stage_restore(&source, &active, false).unwrap();

        // Active database remains untouched and queryable
        assert_eq!(live.list_tags().unwrap()[0].name, "live_active");

        // 4. Quiesce live connections and apply pending restore
        drop(live);
        apply_pending_restore(&active).unwrap();

        // 5. Verify restored state and rollback artifact retention
        let reopened = crate::Database::connect(&active).unwrap();
        assert_eq!(reopened.list_tags().unwrap()[0].name, "cloud_restored");
        assert!(std::fs::read_dir(dir.path()).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("active.pre-restore-")
        }));
    }
}
