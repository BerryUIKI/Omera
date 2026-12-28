//! Desktop multi-library operations: list, create, register, switch and remove.
//!
//! Pure filesystem/registry logic lives here so it can be unit-tested without a
//! Tauri runtime. The IPC adapters in `commands.rs` only resolve the app-data
//! directory, take the migration coordinator gate and restart the app.
//!
//! The desktop and `omera-cli` share the same device-local files:
//! `libraries.json` (registry) and `library-location.json` (active library).

use std::path::{Path, PathBuf};

use omera_storage::library_location;
use omera_storage::library_registry::{self, LibraryRegistration};

use serde::Serialize;

/// One entry in the desktop library list.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LibraryEntry {
    /// Registry name; empty for an unregistered active/default library.
    pub name: String,
    /// Stable library identity stored in `meta.library_id`.
    pub library_id: String,
    pub database_path: String,
    pub active: bool,
    pub exists: bool,
    pub registered: bool,
    /// Whether this entry is the default `<app-data>/omera.db` library.
    pub is_default: bool,
}

/// The library list returned to the desktop UI.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LibrariesView {
    pub libraries: Vec<LibraryEntry>,
    pub active_database_path: String,
}

pub fn same_path(left: &Path, right: &Path) -> bool {
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

fn library_id_for(path: &Path) -> String {
    library_location::read_library_id(path)
        .ok()
        .flatten()
        .unwrap_or_else(|| "default".to_string())
}

/// Build the full list: the active library first, then registered libraries
/// in registration order, then the default library when it exists but is not
/// active or registered (so the user can switch back to it).
pub fn list_entries(data_dir: &Path, active: &Path) -> Result<LibrariesView, String> {
    let default_path = data_dir.join("omera.db");
    let registered = library_registry::list(data_dir).map_err(|error| error.to_string())?;
    let mut entries: Vec<LibraryEntry> = Vec::new();

    let active_registered = registered
        .iter()
        .find(|entry| same_path(&entry.database_path, active));
    entries.push(LibraryEntry {
        name: active_registered
            .map(|entry| entry.name.clone())
            .unwrap_or_default(),
        library_id: active_registered
            .map(|entry| entry.library_id.clone())
            .unwrap_or_else(|| library_id_for(active)),
        database_path: path_text(active),
        active: true,
        exists: active.is_file(),
        registered: active_registered.is_some(),
        is_default: same_path(active, &default_path),
    });

    for entry in &registered {
        if same_path(&entry.database_path, active) {
            continue;
        }
        entries.push(LibraryEntry {
            name: entry.name.clone(),
            library_id: entry.library_id.clone(),
            database_path: path_text(&entry.database_path),
            active: false,
            exists: entry.database_path.is_file(),
            registered: true,
            is_default: same_path(&entry.database_path, &default_path),
        });
    }

    let default_covered = same_path(&default_path, active)
        || registered
            .iter()
            .any(|entry| same_path(&entry.database_path, &default_path));
    if !default_covered && default_path.is_file() {
        entries.push(LibraryEntry {
            name: String::new(),
            library_id: library_id_for(&default_path),
            database_path: path_text(&default_path),
            active: false,
            exists: true,
            registered: false,
            is_default: true,
        });
    }

    Ok(LibrariesView {
        libraries: entries,
        active_database_path: path_text(active),
    })
}

/// Default registry name derived from the library's folder name.
pub fn folder_name(directory: &Path) -> String {
    directory
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "Library".to_string())
}

/// Create a new empty library in `directory` and register it under `name`.
/// The new database is `<slug>.omera.db` and receives its own `library_id`;
/// nothing is copied, the folder must not already hold a library database, and
/// no existing file is overwritten.
pub fn create_library(
    data_dir: &Path,
    name: &str,
    directory: &Path,
) -> Result<LibraryRegistration, String> {
    let name = library_registry::validate_name(name).map_err(|error| error.to_string())?;
    let existing = library_registry::list(data_dir).map_err(|error| error.to_string())?;
    if existing
        .iter()
        .any(|entry| entry.name.eq_ignore_ascii_case(&name))
    {
        return Err(format!("library name '{name}' is already registered"));
    }
    let target = library_location::create_library_in(directory, &name)?;
    let library_id = library_location::read_library_id(&target)?
        .ok_or("The new library did not receive a library identity")?;
    library_registry::add(data_dir, &name, &library_id, &target).map_err(|error| error.to_string())
}

/// Register an existing library database (`<name>.omera.db` or legacy
/// `omera.db`; file or containing directory). The database is validated
/// read-only and never modified.
pub fn register_library(
    data_dir: &Path,
    name: &str,
    path: &Path,
) -> Result<LibraryRegistration, String> {
    library_registry::register_existing(data_dir, name, path).map_err(|error| error.to_string())
}

/// Ensure the database at `database` has a registry entry and return it.
/// An already registered path is reused unchanged; otherwise `name` (or the
/// folder name) is registered after validating the database.
pub fn ensure_registered(
    data_dir: &Path,
    name: Option<&str>,
    database: &Path,
) -> Result<LibraryRegistration, String> {
    let registered = library_registry::list(data_dir).map_err(|error| error.to_string())?;
    if let Some(entry) = registered
        .into_iter()
        .find(|entry| same_path(&entry.database_path, database))
    {
        return Ok(entry);
    }
    let name = name
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| folder_name(database.parent().unwrap_or(database)));
    library_registry::register_existing(data_dir, &name, database)
        .map_err(|error| error.to_string())
}

/// Resolve a selector to a validated switch target without selecting it yet.
///
/// `default`/`active` selects the default `<app-data>/omera.db`. Any other
/// selector must match a registered library by name or id, and the database's
/// stored `library_id` must still match the registration.
pub fn resolve_switch_target(
    data_dir: &Path,
    selector: &str,
    active: &Path,
) -> Result<PathBuf, String> {
    let selector = selector.trim();
    if selector.is_empty() {
        return Err("library selector must not be empty".into());
    }
    let target = if selector.eq_ignore_ascii_case("default")
        || selector.eq_ignore_ascii_case("active")
    {
        data_dir.join("omera.db")
    } else {
        let entry = library_registry::find(data_dir, selector)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("library '{selector}' is not registered"))?;
        if !entry.database_path.is_file() {
            return Err(format!(
                "registered library '{}' database is missing: {}",
                entry.name,
                entry.database_path.display()
            ));
        }
        let actual = library_id_for(&entry.database_path);
        if actual != entry.library_id {
            return Err(format!(
                "registered library '{}' expects id '{}' but {} contains '{}'; re-register the library after verifying the database",
                entry.name,
                entry.library_id,
                entry.database_path.display(),
                actual
            ));
        }
        entry.database_path
    };
    if same_path(&target, active) {
        return Ok(active.to_path_buf());
    }
    if !target.is_file() {
        return Err(format!("library database is missing: {}", target.display()));
    }
    Ok(target)
}

/// Remove a registry entry by name or library id. Refuses to remove the
/// active library's registration; no database or media file is deleted.
pub fn remove_registration(
    data_dir: &Path,
    selector: &str,
    active: &Path,
) -> Result<LibraryRegistration, String> {
    let entry = library_registry::find(data_dir, selector.trim())
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("library '{selector}' is not registered"))?;
    if same_path(&entry.database_path, active) {
        return Err(
            "The active library cannot be removed from the list. Switch to another library first."
                .into(),
        );
    }
    library_registry::remove(data_dir, &entry.library_id).map_err(|error| error.to_string())
}

/// Registry name for the library stored at `database`, if registered.
pub fn registered_name(data_dir: &Path, database: &Path) -> Option<String> {
    library_registry::list(data_dir)
        .ok()?
        .into_iter()
        .find(|entry| same_path(&entry.database_path, database))
        .map(|entry| entry.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use omera_storage::Database;

    fn setup() -> (tempfile::TempDir, PathBuf) {
        let data = tempfile::tempdir().unwrap();
        let active = data.path().join("omera.db");
        Database::connect(&active).unwrap();
        (data, active)
    }

    #[test]
    fn list_includes_active_registered_and_default_libraries() {
        let (data, active) = setup();
        let studio_dir = tempfile::tempdir().unwrap();
        let studio = create_library(data.path(), "Studio", studio_dir.path()).unwrap();
        let view = list_entries(data.path(), &active).unwrap();
        assert!(view.libraries[0].active);
        assert!(!view.libraries[0].registered);
        assert!(view.libraries[0].is_default);
        let entry = view
            .libraries
            .iter()
            .find(|entry| entry.name == "Studio")
            .unwrap();
        assert_eq!(entry.library_id, studio.library_id);
        assert!(!entry.active);
        assert!(entry.exists);
        assert!(entry.registered);

        // After switching, the default library is listed so the user can return.
        library_location::select_database(data.path(), &studio.database_path).unwrap();
        let view = list_entries(data.path(), &studio.database_path).unwrap();
        assert_eq!(view.libraries[0].name, "Studio");
        assert!(view.libraries[0].active);
        let default_entry = view
            .libraries
            .iter()
            .find(|entry| entry.is_default)
            .unwrap();
        assert!(!default_entry.active);
        assert!(!default_entry.registered);
    }

    #[test]
    fn create_library_rejects_duplicate_name_and_existing_database() {
        let (data, _active) = setup();
        let one = tempfile::tempdir().unwrap();
        let two = tempfile::tempdir().unwrap();
        let created = create_library(data.path(), "Studio", one.path()).unwrap();
        assert_eq!(
            created
                .database_path
                .file_name()
                .and_then(|name| name.to_str()),
            Some("studio.omera.db")
        );
        assert!(create_library(data.path(), "studio", two.path()).is_err());
        assert!(create_library(data.path(), "Other", one.path()).is_err());
        // The failed duplicate did not create a database in the second folder.
        assert!(!two.path().join("other.omera.db").exists());

        // A folder holding a legacy omera.db is also refused.
        let legacy = tempfile::tempdir().unwrap();
        Database::connect(&legacy.path().join("omera.db")).unwrap();
        assert!(create_library(data.path(), "Legacy", legacy.path()).is_err());
        assert!(!legacy.path().join("legacy.omera.db").exists());
    }

    #[test]
    fn register_library_accepts_slug_and_legacy_names_and_validates_identity() {
        let (data, _active) = setup();
        let studio_dir = tempfile::tempdir().unwrap();
        let studio = create_library(data.path(), "Studio", studio_dir.path()).unwrap();
        assert_eq!(
            studio
                .database_path
                .file_name()
                .and_then(|name| name.to_str()),
            Some("studio.omera.db")
        );
        // The same folder cannot be registered twice under another name.
        assert!(register_library(data.path(), "StudioCopy", studio_dir.path()).is_err());
        // A legacy `omera.db` is still accepted by file path.
        let legacy_dir = tempfile::tempdir().unwrap();
        let legacy = legacy_dir.path().join("omera.db");
        Database::connect(&legacy).unwrap();
        let registered = register_library(data.path(), "Legacy", &legacy).unwrap();
        assert_eq!(
            registered
                .database_path
                .file_name()
                .and_then(|name| name.to_str()),
            Some("omera.db")
        );
        assert!(register_library(
            data.path(),
            "Missing",
            &legacy_dir.path().join("missing.omera.db")
        )
        .is_err());
        // Files with an unrelated name are refused.
        let wrong_dir = tempfile::tempdir().unwrap();
        let wrong = wrong_dir.path().join("studio.db");
        Database::connect(&wrong).unwrap();
        assert!(register_library(data.path(), "Wrong", &wrong).is_err());
    }

    #[test]
    fn switch_validates_registration_identity_and_default_target() {
        let (data, active) = setup();
        let studio_dir = tempfile::tempdir().unwrap();
        let studio = create_library(data.path(), "Studio", studio_dir.path()).unwrap();
        let target = resolve_switch_target(data.path(), "Studio", &active).unwrap();
        assert!(same_path(&target, &studio.database_path));

        // Selecting the active library again is a no-op.
        let again = resolve_switch_target(data.path(), "Studio", &studio.database_path).unwrap();
        assert!(same_path(&again, &studio.database_path));

        // The default selector returns to <app-data>/omera.db.
        let default = resolve_switch_target(data.path(), "default", &studio.database_path).unwrap();
        assert!(same_path(&default, &active));

        assert!(resolve_switch_target(data.path(), "Missing", &active).is_err());

        // A swapped database with a different identity is refused.
        let impostor_dir = tempfile::tempdir().unwrap();
        let impostor = impostor_dir.path().join("omera.db");
        Database::connect(&impostor).unwrap();
        std::fs::remove_file(&studio.database_path).unwrap();
        std::fs::copy(&impostor, &studio.database_path).unwrap();
        let error = resolve_switch_target(data.path(), "Studio", &active).unwrap_err();
        assert!(error.contains("expects id"), "{error}");
    }

    #[test]
    fn remove_refuses_active_library_and_never_deletes_database() {
        let (data, active) = setup();
        let studio_dir = tempfile::tempdir().unwrap();
        let studio = create_library(data.path(), "Studio", studio_dir.path()).unwrap();
        assert!(remove_registration(data.path(), "Studio", &studio.database_path).is_err());
        let removed = remove_registration(data.path(), "Studio", &active).unwrap();
        assert_eq!(removed.library_id, studio.library_id);
        assert!(studio.database_path.is_file());
        assert!(library_registry::find(data.path(), "Studio")
            .unwrap()
            .is_none());
    }

    #[test]
    fn ensure_registered_reuses_existing_entry_and_registers_new_paths() {
        let (data, active) = setup();
        let first = ensure_registered(data.path(), Some("Personal"), &active).unwrap();
        assert_eq!(first.name, "Personal");
        let again = ensure_registered(data.path(), Some("Renamed"), &active).unwrap();
        assert_eq!(again.name, "Personal");
        assert_eq!(
            list_entries(data.path(), &active).unwrap().libraries[0].name,
            "Personal"
        );
        assert_eq!(
            registered_name(data.path(), &active).as_deref(),
            Some("Personal")
        );
    }
}
