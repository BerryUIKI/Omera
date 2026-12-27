//! Library path resolution: argv overrides, app-data directory and
//! `library-location.json`.

use std::path::{Path, PathBuf};

use omera_storage::Database;

use crate::args::GlobalOptions;
use crate::error::CliError;

/// The desktop application identifier; Tauri's app-data directory is the OS
/// data directory joined with this identifier.
pub const APP_IDENTIFIER: &str = "com.berryuiki.omera";

#[derive(Debug, Clone)]
pub struct ResolvedLibrary {
    pub db_path: PathBuf,
    pub data_dir: PathBuf,
    pub requested_library: Option<String>,
}

pub fn default_data_dir() -> Result<PathBuf, CliError> {
    dirs::data_dir()
        .map(|dir| dir.join(APP_IDENTIFIER))
        .ok_or_else(|| {
            CliError::refused(
                "library_not_found",
                "the OS application data directory could not be determined; pass --data-dir or --db",
            )
        })
}

fn absolute(path: &Path) -> Result<PathBuf, CliError> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .map_err(|error| CliError::domain("io_error", error.to_string()))
    }
}

/// Whether a selector names the active/default library.
pub fn is_active_selector(selector: &str) -> bool {
    selector.eq_ignore_ascii_case("active") || selector.eq_ignore_ascii_case("default")
}

/// Resolve a selector strictly through the active location or the registry.
///
/// Unlike [`resolve`], a selector that is neither active nor registered is an
/// error instead of falling through to the active database; the MCP
/// allowed-library set uses this to fail closed at startup.
pub fn resolve_selector_path(data_dir: &Path, selector: &str) -> Result<PathBuf, CliError> {
    let selector = selector.trim();
    if selector.is_empty() {
        return Err(CliError::refused(
            "library_not_found",
            "library selector must not be empty",
        ));
    }
    if is_active_selector(selector) {
        return omera_storage::library_location::database_path(data_dir)
            .map_err(|message| CliError::refused("library_not_found", message));
    }
    match omera_storage::library_registry::find(data_dir, selector) {
        Ok(Some(entry)) => {
            if !entry.database_path.is_file() {
                return Err(CliError::refused(
                    "library_not_found",
                    format!(
                        "registered library '{}' database is missing: {}",
                        entry.name,
                        entry.database_path.display()
                    ),
                ));
            }
            Ok(entry.database_path)
        }
        Ok(None) => Err(CliError::refused(
            "library_not_found",
            format!(
                "library '{selector}' is not registered in {}; run 'omera-cli libraries add <name> <path>'",
                data_dir.display()
            ),
        )),
        Err(error) => Err(CliError::refused("library_not_found", error.to_string())),
    }
}

/// Resolve the app-data directory used for library selection and registries.
pub fn resolve_data_dir(global: &GlobalOptions) -> Result<PathBuf, CliError> {
    match global.data_dir.as_deref() {
        Some(dir) => absolute(dir),
        None => default_data_dir(),
    }
}

pub fn resolve(global: &GlobalOptions) -> Result<ResolvedLibrary, CliError> {
    let data_dir = resolve_data_dir(global)?;

    let db_path = if let Some(db) = global.db.as_deref() {
        absolute(db)?
    } else if let Some(selector) = global
        .library
        .as_deref()
        .filter(|selector| !is_active_selector(selector))
    {
        match omera_storage::library_registry::find(&data_dir, selector) {
            Ok(Some(entry)) => {
                if !entry.database_path.is_file() {
                    return Err(CliError::refused(
                        "library_not_found",
                        format!(
                            "registered library '{}' database is missing: {}",
                            entry.name,
                            entry.database_path.display()
                        ),
                    ));
                }
                entry.database_path
            }
            // Preserve the M1 behaviour: a raw library_id matching the active
            // database is accepted even without a registry entry.
            Ok(None) => omera_storage::library_location::database_path(&data_dir)
                .map_err(|message| CliError::refused("library_not_found", message))?,
            Err(error) => return Err(CliError::refused("library_not_found", error.to_string())),
        }
    } else {
        omera_storage::library_location::database_path(&data_dir)
            .map_err(|message| CliError::refused("library_not_found", message))?
    };

    Ok(ResolvedLibrary {
        db_path,
        data_dir,
        requested_library: global.library.clone(),
    })
}

impl ResolvedLibrary {
    /// Library-scoped state root for caches and per-library files. The default
    /// library keeps the historical app-data root; registered libraries use
    /// `<data-dir>/libraries/<library_id>`.
    pub fn state_root(&self) -> PathBuf {
        omera_storage::library_location::library_state_root(&self.data_dir, &self.db_path)
    }

    /// Open the resolved library read-only and validate any requested name.
    ///
    /// M1 reads never write. A named library other than `active`/`default`
    /// must match the database's stored `library_id`; the full multi-library
    /// registry arrives in M6.
    pub fn open_read_only(&self) -> Result<Database, CliError> {
        let db = Database::open_read_only(&self.db_path)?;
        self.check_library_name(&db)?;
        Ok(db)
    }

    pub fn open_read_write(&self) -> Result<Database, CliError> {
        let db = Database::open_read_write(&self.db_path)?;
        self.check_library_name(&db)?;
        Ok(db)
    }

    pub fn check_library_name(&self, db: &Database) -> Result<(), CliError> {
        let Some(requested) = self.requested_library.as_deref() else {
            return Ok(());
        };
        if is_active_selector(requested) {
            return Ok(());
        }
        let current = library_id(db);
        if current == requested {
            return Ok(());
        }
        if let Ok(Some(entry)) = omera_storage::library_registry::find(&self.data_dir, requested) {
            if entry.library_id == current {
                return Ok(());
            }
        }
        Err(CliError::refused(
            "library_not_found",
            format!(
                "library '{requested}' does not match the opened database (active library_id is '{current}'); register it with 'omera-cli libraries add <name> <path>' or pass --db <path>"
            ),
        ))
    }
}

pub fn library_id(db: &Database) -> String {
    db.meta_get("library_id")
        .ok()
        .flatten()
        .unwrap_or_else(|| "default".to_string())
}
