//! Durable selection of an already validated library; original libraries stay intact.
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const LOCATION_FILE: &str = "library-location.json";

#[derive(Serialize, Deserialize)]
struct Location {
    version: u8,
    database_path: PathBuf,
}

/// Canonical database path for the active selection (or the default
/// `<app-data>/omera.db` when no selection record exists).
pub fn database_path(data_dir: &Path) -> Result<PathBuf, String> {
    let selection = data_dir.join(LOCATION_FILE);
    if !selection.exists() {
        return Ok(data_dir.join("omera.db"));
    }
    let location: Location =
        serde_json::from_slice(&std::fs::read(selection).map_err(|e| e.to_string())?)
            .map_err(|e| format!("Invalid library location record: {e}"))?;
    if location.version != 1
        || !location.database_path.is_absolute()
        || location
            .database_path
            .file_name()
            .is_none_or(|name| name != "omera.db")
    {
        return Err("Invalid library location; the original library has been preserved".into());
    }
    if !location.database_path.is_file() {
        return Err(format!(
            "Selected library is missing: {}",
            location.database_path.display()
        ));
    }
    Ok(location.database_path)
}

/// Per-library cache root derived from the library's stable `library_id`.
///
/// Thumbnail caches are keyed by database `file_id`, which is only unique
/// inside one library. Scoping every cache directory by the library identity
/// keeps two registered libraries from reading, evicting or clearing each
/// other's thumbnails. The default/legacy library (no id or `"default"`)
/// keeps the historical `<app-data>` root so existing caches stay valid.
pub fn cache_root(data_dir: &Path, library_id: Option<&str>) -> PathBuf {
    match library_id.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) if id != "default" && id != "0" => {
            data_dir.join("libraries").join(sanitize_library_id(id))
        }
        _ => data_dir.to_path_buf(),
    }
}

/// Filesystem-safe directory name for a library id. Library ids are UUIDs in
/// practice; anything unusual is reduced to `[A-Za-z0-9_-]` so a crafted id
/// cannot escape the `libraries/` directory.
pub fn sanitize_library_id(library_id: &str) -> String {
    let cleaned: String = library_id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "default".to_string()
    } else {
        cleaned
    }
}

/// Cache root for the library stored at `database`.
///
/// The default library (`<app-data>/omera.db`) keeps the historical
/// `<app-data>` root so existing single-library installs keep their cache.
/// Every other library gets `<app-data>/libraries/<library_id>` so caches
/// cannot collide, be evicted, or be cleared across libraries. A non-default
/// database without a usable `library_id` falls back to its canonical-path
/// identity hash.
pub fn cache_root_for_database(data_dir: &Path, database: &Path) -> PathBuf {
    let default = data_dir.join("omera.db");
    let same_as_default = match (database.canonicalize(), default.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => database == default,
    };
    if same_as_default {
        return data_dir.to_path_buf();
    }
    let id = read_library_id(database)
        .ok()
        .flatten()
        .filter(|id| !id.is_empty() && id != "default");
    match id {
        Some(id) => data_dir.join("libraries").join(sanitize_library_id(&id)),
        None => {
            let hash = crate::locks::library_identity_hash(database)
                .unwrap_or_else(|_| "default".to_string());
            data_dir
                .join("libraries")
                .join(format!("path-{}", &hash[..16.min(hash.len())]))
        }
    }
}

/// Library id stored in a database's `meta` table, if the schema has one.
pub fn read_library_id(database: &Path) -> Result<Option<String>, String> {
    let conn = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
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
    conn.query_row("SELECT value FROM meta WHERE key = 'library_id'", [], |row| {
        row.get::<_, String>(0)
    })
    .map(Some)
    .or_else(|error| match error {
        rusqlite::Error::QueryReturnedNoRows => Ok(None),
        other => Err(other.to_string()),
    })
}

pub fn destination_in(directory: &Path) -> Result<PathBuf, String> {
    if !directory.is_absolute() || !directory.is_dir() {
        return Err("Choose an existing absolute database directory".into());
    }
    Ok(directory
        .canonicalize()
        .map_err(|e| e.to_string())?
        .join("omera.db"))
}

/// Publish only a verified destination. Invalid records never silently open an empty replacement.
pub fn select_database(data_dir: &Path, database: &Path) -> Result<(), String> {
    if database.file_name().is_none_or(|name| name != "omera.db") {
        return Err("The selected library must be named omera.db".into());
    }
    crate::legacy_migration::validate_source_database(database).map_err(|e| e.to_string())?;
    let location = Location {
        version: 1,
        database_path: database.canonicalize().map_err(|e| e.to_string())?,
    };
    let mut temporary = tempfile::NamedTempFile::new_in(data_dir).map_err(|e| e.to_string())?;
    serde_json::to_writer(temporary.as_file_mut(), &location).map_err(|e| e.to_string())?;
    temporary.as_file().sync_all().map_err(|e| e.to_string())?;
    temporary
        .persist(data_dir.join(LOCATION_FILE))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Create a new, empty library database at `<directory>/omera.db`.
///
/// The new library receives its own `library_id` from the schema migration and
/// is never a copy of another library. Existing files are never overwritten.
pub fn create_library_in(directory: &Path) -> Result<PathBuf, String> {
    let target = destination_in(directory)?;
    if target.exists() {
        return Err(
            "A library database already exists in this directory; choose an empty directory"
                .into(),
        );
    }
    crate::Database::connect(&target).map_err(|e| e.to_string())?;
    Ok(target.canonicalize().unwrap_or(target))
}

/// Explicit location choice creates a WAL-inclusive copy, then switches on restart.
/// The original database and media are never removed. A SQLite writer gate protects
/// the snapshot from concurrent mutations without holding the application mutex.
pub fn copy_and_select(
    data_dir: &Path,
    directory: &Path,
    active: &Path,
) -> Result<PathBuf, String> {
    let target = destination_in(directory)?;
    if active.canonicalize().map_err(|e| e.to_string())? == target {
        return Ok(active.to_path_buf());
    }
    if target.exists() || active.with_extension("pending-restore.db").exists() {
        return Err(
            "A destination library or pending restore already exists; nothing was overwritten"
                .into(),
        );
    }
    let mut connection = Connection::open_with_flags(active, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .map_err(|e| e.to_string())?;
    let _writer_gate = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| format!("Library is busy: {e}"))?;
    crate::recovery::migrate_copy(active, &target)?;
    select_database(data_dir, &target)?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_choice_copies_wal_without_mutating_the_original() {
        let data = tempfile::tempdir().unwrap();
        let selected = tempfile::tempdir().unwrap();
        let active = data.path().join("omera.db");
        let live = crate::Database::connect(&active).unwrap();
        live.connection()
            .execute("INSERT INTO tags(name) VALUES ('preserved')", [])
            .unwrap();
        let target = copy_and_select(data.path(), selected.path(), &active).unwrap();
        assert_eq!(database_path(data.path()).unwrap(), target);
        assert_eq!(live.list_tags().unwrap()[0].name, "preserved");
        assert_eq!(
            crate::Database::connect(&target)
                .unwrap()
                .list_tags()
                .unwrap()[0]
                .name,
            "preserved"
        );
        assert!(active.exists());
        assert!(copy_and_select(data.path(), selected.path(), &active).is_err());
    }

    #[test]
    fn cache_root_scopes_registered_libraries_and_keeps_default() {
        let data = Path::new("/data");
        assert_eq!(cache_root(data, None), Path::new("/data"));
        assert_eq!(cache_root(data, Some("default")), Path::new("/data"));
        assert_eq!(
            cache_root(data, Some("lib-1")),
            Path::new("/data/libraries/lib-1")
        );
        assert_eq!(
            cache_root(data, Some("../../escape")),
            Path::new("/data/libraries/______escape")
        );
    }

    #[test]
    fn cache_root_for_database_keeps_default_and_isolates_other_libraries() {
        let data = tempfile::tempdir().unwrap();
        let default_db = data.path().join("omera.db");
        let default = crate::Database::connect(&default_db).unwrap();
        drop(default);
        assert_eq!(
            cache_root_for_database(data.path(), &default_db),
            data.path()
        );

        let other_dir = tempfile::tempdir().unwrap();
        let other_db = other_dir.path().join("omera.db");
        let other = crate::Database::connect(&other_db).unwrap();
        let id = other.meta_get("library_id").unwrap().unwrap();
        drop(other);
        assert_eq!(
            cache_root_for_database(data.path(), &other_db),
            data.path().join("libraries").join(&id)
        );

        // A copied database keeps the same library_id, but a distinct path
        // still resolves to the same library namespace; the registry refuses
        // duplicate ids, so a registered library is unique.
        let copy_dir = tempfile::tempdir().unwrap();
        let copy_db = copy_dir.path().join("omera.db");
        std::fs::copy(&other_db, &copy_db).unwrap();
        assert_eq!(
            cache_root_for_database(data.path(), &copy_db),
            data.path().join("libraries").join(&id)
        );
    }

    #[test]
    fn create_library_in_assigns_a_fresh_identity_and_never_overwrites() {
        let data = tempfile::tempdir().unwrap();
        let selected = tempfile::tempdir().unwrap();
        let created = create_library_in(selected.path()).unwrap();
        let first = read_library_id(&created).unwrap().unwrap();
        assert_eq!(first.len(), 36);
        assert!(create_library_in(selected.path()).is_err());

        let other = tempfile::tempdir().unwrap();
        let second = read_library_id(&create_library_in(other.path()).unwrap())
            .unwrap()
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(
            database_path(data.path()).unwrap(),
            data.path().join("omera.db")
        );
    }

    #[test]
    fn invalid_or_missing_selection_never_falls_back_to_a_new_empty_database() {
        let data = tempfile::tempdir().unwrap();
        assert_eq!(
            database_path(data.path()).unwrap(),
            data.path().join("omera.db")
        );
        std::fs::write(data.path().join(LOCATION_FILE), b"invalid").unwrap();
        assert!(database_path(data.path()).is_err());
        let missing = data.path().join("absent/omera.db");
        std::fs::write(
            data.path().join(LOCATION_FILE),
            serde_json::to_vec(&Location {
                version: 1,
                database_path: missing,
            })
            .unwrap(),
        )
        .unwrap();
        assert!(database_path(data.path()).is_err());
    }
}
