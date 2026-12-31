//! Durable selection of an already validated library; original libraries stay intact.
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const LOCATION_FILE: &str = "library-location.json";

/// Legacy/default library database file name kept for existing installs.
pub const DEFAULT_DATABASE_FILE_NAME: &str = "omera.db";
/// Suffix for libraries created under a readable slug (`<slug>.omera.db`).
pub const NAMED_DATABASE_SUFFIX: &str = ".omera.db";
/// Maximum slug length so `<slug>.omera.db` stays well within filesystem limits.
const MAX_SLUG_LEN: usize = 48;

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
        || !is_library_database_file_name(
            location
                .database_path
                .file_name()
                .and_then(|name| name.to_str()),
        )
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

/// Per-library state root for the library stored at `database`.
///
/// The default library (`<app-data>/omera.db`) keeps the historical
/// `<app-data>` root so existing single-library installs keep their cache.
/// Every other library gets `<app-data>/libraries/<library_id>` so caches
/// cannot collide, be evicted, or be cleared across libraries. A non-default
/// database without a usable `library_id` falls back to its canonical-path
/// identity hash.
pub fn library_state_root(data_dir: &Path, database: &Path) -> PathBuf {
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
}

/// Whether a file name is an accepted library database name.
///
/// The historical default `<app-data>/omera.db` and readable
/// `<slug>.omera.db` names are accepted; the comparison is ASCII
/// case-insensitive so Windows/macOS and NAS mounts behave consistently.
pub fn is_library_database_file_name(name: Option<&str>) -> bool {
    let Some(name) = name else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    if lower == DEFAULT_DATABASE_FILE_NAME {
        return true;
    }
    match lower.strip_suffix(NAMED_DATABASE_SUFFIX) {
        Some(slug) => !slug.is_empty() && !slug.contains(['/', '\\']),
        None => false,
    }
}

/// Legacy product database file name (pre-rename Berry installs).
pub const LEGACY_DATABASE_FILE_NAME: &str = "berry.db";

/// Whether a file at `path` looks like an Omera/Berry library database that
/// must never be overwritten by a backup. Covers the accepted library names
/// (`omera.db`, `<slug>.omera.db`) and the legacy `berry.db` name, and also
/// any SQLite file whose schema carries the Omera `meta.library_id` identity
/// even under an unrelated file name.
pub fn is_library_database_path(path: &Path) -> bool {
    let file_name = path.file_name().and_then(|name| name.to_str());
    if is_library_database_file_name(file_name)
        || file_name
            .map(|name| name.eq_ignore_ascii_case(LEGACY_DATABASE_FILE_NAME))
            .unwrap_or(false)
    {
        return true;
    }
    read_library_id(path).ok().flatten().is_some()
}

/// Readable filesystem slug for a library name.
/// Lowercase ASCII letters/digits are kept, other runs collapse to `-`, and
/// names without ASCII alphanumerics fall back to `library`. The registry
/// name remains the user-facing label; the slug only names the file.
pub fn library_slug(name: &str) -> String {
    let mut slug = String::new();
    let mut pending_separator = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_separator && !slug.is_empty() {
                slug.push('-');
            }
            pending_separator = false;
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.is_empty() {
            pending_separator = true;
        }
    }
    if slug.len() > MAX_SLUG_LEN {
        slug.truncate(MAX_SLUG_LEN);
        while slug.ends_with('-') {
            slug.pop();
        }
    }
    if slug.is_empty() {
        "library".to_string()
    } else {
        slug
    }
}

/// Database file name for a newly created library named `name`.
pub fn library_database_file_name(name: &str) -> String {
    format!("{}{}", library_slug(name), NAMED_DATABASE_SUFFIX)
}

/// All accepted library database files directly inside `directory`, sorted.
/// Hidden sidecar files (`-wal`, `-shm`) and unrelated files are ignored.
pub fn find_library_databases(directory: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = std::fs::read_dir(directory)
        .map_err(|e| format!("Cannot read library directory {}: {e}", directory.display()))?;
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let file_type = entry.file_type().map_err(|e| e.to_string())?;
        if !file_type.is_file() {
            continue;
        }
        let name = entry.file_name();
        if is_library_database_file_name(name.to_str()) {
            found.push(entry.path());
        }
    }
    found.sort();
    Ok(found)
}

/// Resolve a directory argument to its single library database, refusing
/// directories that contain no library database or more than one.
pub fn resolve_library_database_in(directory: &Path) -> Result<PathBuf, String> {
    let mut found = find_library_databases(directory)?;
    match found.len() {
        0 => Err(format!(
            "No library database (omera.db or <name>.omera.db) found in {}",
            directory.display()
        )),
        1 => Ok(found.remove(0)),
        _ => Err(format!(
            "Multiple library databases found in {}: {}; choose the database file explicitly",
            directory.display(),
            found
                .iter()
                .filter_map(|path| path.file_name().and_then(|name| name.to_str()))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn library_destination_in(directory: &Path, name: &str) -> Result<PathBuf, String> {
    if !directory.is_absolute() || !directory.is_dir() {
        return Err("Choose an existing absolute database directory".into());
    }
    let canonical = directory.canonicalize().map_err(|e| e.to_string())?;
    if let Some(existing) = find_library_databases(&canonical)?.first() {
        return Err(format!(
            "A library database already exists in this directory ({}); choose an empty directory",
            existing
                .file_name()
                .and_then(|file| file.to_str())
                .unwrap_or("library database")
        ));
    }
    Ok(canonical.join(library_database_file_name(name)))
}

/// A directory's default new-library name is its folder name, so
/// `<directory>/<slug>.omera.db` matches the folder the user chose.
fn directory_library_name(directory: &Path) -> String {
    directory
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| "library".to_string())
}

/// Destination for an explicit directory choice without a library name
/// (legacy activation, onboarding copy). The folder name supplies the slug.
pub fn destination_in(directory: &Path) -> Result<PathBuf, String> {
    library_destination_in(directory, &directory_library_name(directory))
}

/// Publish only a verified destination. Invalid records never silently open an empty replacement.
pub fn select_database(data_dir: &Path, database: &Path) -> Result<(), String> {
    if !is_library_database_file_name(database.file_name().and_then(|name| name.to_str())) {
        return Err("The selected library must be named omera.db or <name>.omera.db".into());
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

/// Create a new, empty library database at `<directory>/<slug>.omera.db`.
///
/// The new library receives its own `library_id` from the schema migration and
/// is never a copy of another library. The directory must not already contain
/// any library database (`omera.db` or `*.omera.db`); existing files are never
/// overwritten.
pub fn create_library_in(directory: &Path, name: &str) -> Result<PathBuf, String> {
    let target = library_destination_in(directory, name)?;
    // Reserve the file exclusively so a concurrent create can never reuse an
    // existing database.
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                format!(
                    "A library database already exists at {}; choose another folder",
                    target.display()
                )
            } else {
                format!(
                    "Cannot create library database at {}: {error}",
                    target.display()
                )
            }
        })?;
    if let Err(error) = crate::Database::connect(&target) {
        let _ = std::fs::remove_file(&target);
        return Err(error.to_string());
    }
    Ok(target.canonicalize().unwrap_or(target))
}

/// Explicit location choice creates a WAL-inclusive copy, then switches on restart.
/// The original database and media are never removed. A SQLite writer gate protects
/// the snapshot from concurrent mutations without holding the application mutex.
///
/// Choosing the directory that already holds the active library is a no-op.
pub fn copy_and_select(
    data_dir: &Path,
    directory: &Path,
    active: &Path,
) -> Result<PathBuf, String> {
    if directory.is_absolute() && directory.is_dir() {
        if let Ok(canonical_dir) = directory.canonicalize() {
            if let Ok(found) = find_library_databases(&canonical_dir) {
                if found.len() == 1 && active.canonicalize().ok() == found[0].canonicalize().ok() {
                    return Ok(active.to_path_buf());
                }
            }
        }
    }
    let target = library_destination_in(directory, &directory_library_name(directory))?;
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
        assert_eq!(
            target.file_name().and_then(|name| name.to_str()),
            selected
                .path()
                .file_name()
                .and_then(|name| name.to_str())
                .map(|name| format!("{}.omera.db", library_slug(name)))
                .as_deref()
        );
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
    fn library_state_root_keeps_default_and_isolates_other_libraries() {
        let data = tempfile::tempdir().unwrap();
        let default_db = data.path().join("omera.db");
        let default = crate::Database::connect(&default_db).unwrap();
        drop(default);
        assert_eq!(library_state_root(data.path(), &default_db), data.path());

        let other_dir = tempfile::tempdir().unwrap();
        let other_db = other_dir.path().join("omera.db");
        let other = crate::Database::connect(&other_db).unwrap();
        let id = other.meta_get("library_id").unwrap().unwrap();
        drop(other);
        assert_eq!(
            library_state_root(data.path(), &other_db),
            data.path().join("libraries").join(&id)
        );

        // A copied database keeps the same library_id, but a distinct path
        // still resolves to the same library namespace; the registry refuses
        // duplicate ids, so a registered library is unique.
        let copy_dir = tempfile::tempdir().unwrap();
        let copy_db = copy_dir.path().join("omera.db");
        std::fs::copy(&other_db, &copy_db).unwrap();
        assert_eq!(
            library_state_root(data.path(), &copy_db),
            data.path().join("libraries").join(&id)
        );
    }

    #[test]
    fn create_library_in_assigns_a_fresh_identity_and_never_overwrites() {
        let data = tempfile::tempdir().unwrap();
        let selected = tempfile::tempdir().unwrap();
        let created = create_library_in(selected.path(), "Studio").unwrap();
        assert_eq!(
            created.file_name().and_then(|name| name.to_str()),
            Some("studio.omera.db")
        );
        let first = read_library_id(&created).unwrap().unwrap();
        assert_eq!(first.len(), 36);
        assert!(create_library_in(selected.path(), "Studio").is_err());
        assert!(create_library_in(selected.path(), "Other").is_err());

        // Any existing library database in the folder refuses a new one.
        let legacy_dir = tempfile::tempdir().unwrap();
        crate::Database::connect(&legacy_dir.path().join("omera.db")).unwrap();
        assert!(create_library_in(legacy_dir.path(), "Other").is_err());
        assert!(!legacy_dir.path().join("other.omera.db").exists());

        let other = tempfile::tempdir().unwrap();
        let second = read_library_id(&create_library_in(other.path(), "Other").unwrap())
            .unwrap()
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(
            database_path(data.path()).unwrap(),
            data.path().join("omera.db")
        );
    }

    #[test]
    fn library_file_names_accept_slug_and_legacy_names_only() {
        assert!(is_library_database_file_name(Some("omera.db")));
        assert!(is_library_database_file_name(Some("studio.omera.db")));
        assert!(is_library_database_file_name(Some("Studio.OMERA.DB")));
        assert!(!is_library_database_file_name(Some(".omera.db")));
        assert!(!is_library_database_file_name(Some("studio.db")));
        assert!(!is_library_database_file_name(Some("omera.db-wal")));
        assert!(!is_library_database_file_name(None));
        assert_eq!(library_slug("My Studio!"), "my-studio");
        assert_eq!(library_slug("工作室"), "library");
        assert_eq!(library_database_file_name("Personal"), "personal.omera.db");
        let long = "a".repeat(80);
        assert!(library_slug(&long).len() <= MAX_SLUG_LEN);
    }

    #[test]
    fn directory_resolution_requires_exactly_one_library_database() {
        let dir = tempfile::tempdir().unwrap();
        assert!(resolve_library_database_in(dir.path())
            .unwrap_err()
            .contains("No library database"));
        crate::Database::connect(&dir.path().join("studio.omera.db")).unwrap();
        assert_eq!(
            resolve_library_database_in(dir.path()).unwrap(),
            dir.path().join("studio.omera.db")
        );
        crate::Database::connect(&dir.path().join("omera.db")).unwrap();
        assert!(resolve_library_database_in(dir.path())
            .unwrap_err()
            .contains("Multiple library databases"));
    }

    #[test]
    fn selection_accepts_slug_names_and_rejects_other_files() {
        let data = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let studio = create_library_in(other.path(), "Studio").unwrap();
        select_database(data.path(), &studio).unwrap();
        assert_eq!(database_path(data.path()).unwrap(), studio);

        let wrong = other.path().join("studio.db");
        crate::Database::connect(&wrong).unwrap();
        assert!(select_database(data.path(), &wrong).is_err());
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
