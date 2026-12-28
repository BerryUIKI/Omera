//! Device-local registry of libraries available to the CLI and MCP server.
//!
//! The registry lives in the app-data directory (`libraries.json`) next to
//! `library-location.json` and never stores or moves media. Registering,
//! removing or switching libraries only edits this small index; every library
//! keeps its own database (`<slug>.omera.db`, or the legacy `omera.db`) and
//! original data untouched.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// File name of the registry inside the app-data directory.
pub const REGISTRY_FILE: &str = "libraries.json";
const REGISTRY_VERSION: u8 = 1;

/// One registered library entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryRegistration {
    /// Friendly selector used with `--library` and `libraries switch`.
    pub name: String,
    /// Stable library identity stored inside the database (`meta.library_id`).
    pub library_id: String,
    /// Absolute path to this device's library database.
    pub database_path: PathBuf,
    /// Registration timestamp in unix seconds.
    #[serde(default)]
    pub added_at: i64,
}

#[derive(Debug, Serialize, Deserialize)]
struct RegistryFile {
    version: u8,
    libraries: Vec<LibraryRegistration>,
}

/// Registry validation or lookup failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryError {
    Invalid(String),
    NotFound(String),
    Conflict(String),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) | Self::NotFound(message) | Self::Conflict(message) => {
                f.write_str(message)
            }
        }
    }
}

impl std::error::Error for RegistryError {}

fn read_registry(data_dir: &Path) -> Result<RegistryFile, RegistryError> {
    let path = data_dir.join(REGISTRY_FILE);
    if !path.exists() {
        return Ok(RegistryFile {
            version: REGISTRY_VERSION,
            libraries: Vec::new(),
        });
    }
    let bytes = std::fs::read(&path).map_err(|error| {
        RegistryError::Invalid(format!("cannot read {}: {error}", path.display()))
    })?;
    let registry: RegistryFile = serde_json::from_slice(&bytes)
        .map_err(|error| RegistryError::Invalid(format!("invalid library registry: {error}")))?;
    if registry.version != REGISTRY_VERSION {
        return Err(RegistryError::Invalid(format!(
            "unsupported library registry version {}",
            registry.version
        )));
    }
    Ok(registry)
}

fn write_registry(data_dir: &Path, registry: &RegistryFile) -> Result<(), RegistryError> {
    if !data_dir.is_dir() {
        return Err(RegistryError::Invalid(format!(
            "app-data directory does not exist: {}",
            data_dir.display()
        )));
    }
    let mut temporary = tempfile::NamedTempFile::new_in(data_dir)
        .map_err(|error| RegistryError::Invalid(format!("cannot write registry: {error}")))?;
    serde_json::to_writer_pretty(temporary.as_file_mut(), registry)
        .map_err(|error| RegistryError::Invalid(format!("cannot serialize registry: {error}")))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| RegistryError::Invalid(format!("cannot sync registry: {error}")))?;
    temporary
        .persist(data_dir.join(REGISTRY_FILE))
        .map_err(|error| RegistryError::Invalid(format!("cannot publish registry: {error}")))?;
    Ok(())
}

/// Whether a library name is reserved for the active-library selectors.
pub fn is_reserved_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("active") || name.eq_ignore_ascii_case("default")
}

/// Validate a friendly library name.
pub fn validate_name(name: &str) -> Result<String, RegistryError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(RegistryError::Invalid(
            "library name must not be empty".into(),
        ));
    }
    if trimmed.len() > 128 {
        return Err(RegistryError::Invalid(
            "library name must be at most 128 characters".into(),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(RegistryError::Invalid(
            "library name must not contain control characters".into(),
        ));
    }
    if is_reserved_name(trimmed) {
        return Err(RegistryError::Invalid(format!(
            "library name '{trimmed}' is reserved for the active-library selector"
        )));
    }
    Ok(trimmed.to_string())
}

/// All registered libraries in registration order.
pub fn list(data_dir: &Path) -> Result<Vec<LibraryRegistration>, RegistryError> {
    Ok(read_registry(data_dir)?.libraries)
}

/// Find a registration by name (case-insensitive) or stored library id.
pub fn find(data_dir: &Path, selector: &str) -> Result<Option<LibraryRegistration>, RegistryError> {
    let selector = selector.trim();
    let libraries = read_registry(data_dir)?.libraries;
    Ok(libraries.into_iter().find(|entry| {
        entry.name.eq_ignore_ascii_case(selector) || entry.library_id.eq_ignore_ascii_case(selector)
    }))
}

/// Register a library. The database is never opened or modified here; callers
/// validate the path and read the library identity first.
pub fn add(
    data_dir: &Path,
    name: &str,
    library_id: &str,
    database_path: &Path,
) -> Result<LibraryRegistration, RegistryError> {
    let name = validate_name(name)?;
    let library_id = library_id.trim();
    if library_id.is_empty() {
        return Err(RegistryError::Invalid(
            "library id must not be empty".into(),
        ));
    }
    if !database_path.is_absolute() {
        return Err(RegistryError::Invalid(
            "library database path must be absolute".into(),
        ));
    }
    let mut registry = read_registry(data_dir)?;
    if registry
        .libraries
        .iter()
        .any(|entry| entry.name.eq_ignore_ascii_case(&name))
    {
        return Err(RegistryError::Conflict(format!(
            "library name '{name}' is already registered"
        )));
    }
    if let Some(existing) = registry
        .libraries
        .iter()
        .find(|entry| entry.library_id.eq_ignore_ascii_case(library_id))
    {
        return Err(RegistryError::Conflict(format!(
            "library id '{library_id}' is already registered as '{}'",
            existing.name
        )));
    }
    if let Some(existing) = registry.libraries.iter().find(|entry| {
        entry
            .database_path
            .to_string_lossy()
            .eq_ignore_ascii_case(&database_path.to_string_lossy())
    }) {
        return Err(RegistryError::Conflict(format!(
            "database '{}' is already registered as '{}'",
            database_path.display(),
            existing.name
        )));
    }
    let added_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let registration = LibraryRegistration {
        name,
        library_id: library_id.to_string(),
        database_path: database_path.to_path_buf(),
        added_at,
    };
    registry.libraries.push(registration.clone());
    write_registry(data_dir, &registry)?;
    Ok(registration)
}

/// Validate an existing library database (`<name>.omera.db` or legacy
/// `omera.db`; file or containing directory) and register it under `name`.
///
/// A directory must contain exactly one library database. The database itself
/// is never modified; it must pass integrity checks, have a supported schema
/// version and carry its own `meta.library_id`.
pub fn register_existing(
    data_dir: &Path,
    name: &str,
    database: &Path,
) -> Result<LibraryRegistration, RegistryError> {
    let mut path = if database.is_dir() {
        match crate::library_location::resolve_library_database_in(database) {
            Ok(path) => path,
            Err(message) if message.starts_with("No library database") => {
                return Err(RegistryError::NotFound(message));
            }
            Err(message) => return Err(RegistryError::Invalid(message)),
        }
    } else {
        database.to_path_buf()
    };
    if !path.is_file() {
        return Err(RegistryError::NotFound(format!(
            "library database not found at {}",
            path.display()
        )));
    }
    if !crate::library_location::is_library_database_file_name(
        path.file_name().and_then(|file| file.to_str()),
    ) {
        return Err(RegistryError::Invalid(
            "the library database must be named omera.db or <name>.omera.db".into(),
        ));
    }
    path = path.canonicalize().unwrap_or(path);
    crate::legacy_migration::validate_source_database(&path)
        .map_err(|error| RegistryError::Invalid(error.to_string()))?;
    let library_id = crate::library_location::read_library_id(&path)
        .map_err(RegistryError::Invalid)?
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| {
            RegistryError::Invalid(
                "the database has no Omera library identity (meta.library_id); open it once in Omera or choose another database"
                    .into(),
            )
        })?;
    add(data_dir, name, &library_id, &path)
}

/// Remove a registration by name or library id. No database or media file is
/// deleted.
pub fn remove(data_dir: &Path, selector: &str) -> Result<LibraryRegistration, RegistryError> {
    let selector = selector.trim();
    let mut registry = read_registry(data_dir)?;
    let index = registry
        .libraries
        .iter()
        .position(|entry| {
            entry.name.eq_ignore_ascii_case(selector)
                || entry.library_id.eq_ignore_ascii_case(selector)
        })
        .ok_or_else(|| {
            RegistryError::NotFound(format!("library '{selector}' is not registered"))
        })?;
    let removed = registry.libraries.remove(index);
    write_registry(data_dir, &registry)?;
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_list_find_remove_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let db_one = dir.path().join("one/omera.db");
        let db_two = dir.path().join("two/omera.db");
        let added = add(dir.path(), "Studio", "lib-1", &db_one).unwrap();
        assert_eq!(added.name, "Studio");
        assert_eq!(list(dir.path()).unwrap().len(), 1);
        assert_eq!(
            find(dir.path(), "studio").unwrap().unwrap().library_id,
            "lib-1"
        );
        assert_eq!(find(dir.path(), "lib-1").unwrap().unwrap().name, "Studio");
        assert!(find(dir.path(), "missing").unwrap().is_none());

        add(dir.path(), "Archive", "lib-2", &db_two).unwrap();
        assert_eq!(list(dir.path()).unwrap().len(), 2);

        let duplicate_name = add(
            dir.path(),
            "studio",
            "lib-3",
            &dir.path().join("x/omera.db"),
        );
        assert!(matches!(duplicate_name, Err(RegistryError::Conflict(_))));
        let duplicate_id = add(dir.path(), "Other", "lib-1", &dir.path().join("y/omera.db"));
        assert!(matches!(duplicate_id, Err(RegistryError::Conflict(_))));
        let duplicate_path = add(dir.path(), "Other", "lib-4", &db_one);
        assert!(matches!(duplicate_path, Err(RegistryError::Conflict(_))));
        assert!(matches!(
            add(
                dir.path(),
                "active",
                "lib-5",
                &dir.path().join("z/omera.db")
            ),
            Err(RegistryError::Invalid(_))
        ));

        let removed = remove(dir.path(), "studio").unwrap();
        assert_eq!(removed.library_id, "lib-1");
        assert_eq!(list(dir.path()).unwrap().len(), 1);
        assert!(matches!(
            remove(dir.path(), "studio"),
            Err(RegistryError::NotFound(_))
        ));
        // Removal never deletes the database path it referenced.
        assert!(!db_one.exists());
    }

    #[test]
    fn malformed_registry_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(REGISTRY_FILE), b"not-json").unwrap();
        assert!(matches!(list(dir.path()), Err(RegistryError::Invalid(_))));
    }

    #[test]
    fn register_existing_accepts_slug_names_and_validates_identity() {
        let data = tempfile::tempdir().unwrap();
        let studio_dir = tempfile::tempdir().unwrap();
        let studio =
            crate::library_location::create_library_in(studio_dir.path(), "Studio").unwrap();
        let studio_id = crate::library_location::read_library_id(&studio)
            .unwrap()
            .unwrap();
        // Directory form resolves the single `<slug>.omera.db`.
        let registered = register_existing(data.path(), "Studio", studio_dir.path()).unwrap();
        assert_eq!(registered.library_id, studio_id);
        assert_eq!(registered.database_path, studio.canonicalize().unwrap());
        // File form accepts a legacy `omera.db` name too.
        let legacy_dir = tempfile::tempdir().unwrap();
        let legacy = legacy_dir.path().join("omera.db");
        crate::Database::connect(&legacy).unwrap();
        let legacy_id = crate::library_location::read_library_id(&legacy)
            .unwrap()
            .unwrap();
        let registered_legacy = register_existing(data.path(), "Legacy", &legacy).unwrap();
        assert_eq!(registered_legacy.library_id, legacy_id);
        // Wrong name, empty folder and multiple databases are refused.
        let wrong = studio_dir.path().join("studio.db");
        crate::Database::connect(&wrong).unwrap();
        assert!(matches!(
            register_existing(data.path(), "Wrong", &wrong),
            Err(RegistryError::Invalid(_))
        ));
        let empty = tempfile::tempdir().unwrap();
        assert!(matches!(
            register_existing(data.path(), "Empty", empty.path()),
            Err(RegistryError::NotFound(_))
        ));
        crate::Database::connect(&studio_dir.path().join("omera.db")).unwrap();
        assert!(matches!(
            register_existing(data.path(), "Ambiguous", studio_dir.path()),
            Err(RegistryError::Invalid(_))
        ));
    }

    #[test]
    fn register_existing_refuses_databases_without_library_identity_or_valid_schema() {
        let data = tempfile::tempdir().unwrap();
        // A SQLite file that is not an Omera library (schema version 0).
        let foreign_dir = tempfile::tempdir().unwrap();
        let foreign = foreign_dir.path().join("omera.db");
        rusqlite::Connection::open(&foreign)
            .unwrap()
            .execute_batch("CREATE TABLE notes (id INTEGER PRIMARY KEY);")
            .unwrap();
        assert!(matches!(
            register_existing(data.path(), "Foreign", &foreign),
            Err(RegistryError::Invalid(_))
        ));
        // A supported-schema database with no meta.library_id row.
        let identity_dir = tempfile::tempdir().unwrap();
        let identity = identity_dir.path().join("studio.omera.db");
        let db = crate::Database::connect(&identity).unwrap();
        db.connection()
            .execute("DELETE FROM meta WHERE key = 'library_id'", [])
            .unwrap();
        drop(db);
        let error = register_existing(data.path(), "NoIdentity", &identity).unwrap_err();
        assert!(error.to_string().contains("library identity"), "{error}");
        assert!(list(data.path()).unwrap().is_empty());
    }
}
