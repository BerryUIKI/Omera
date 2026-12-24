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

pub fn resolve(global: &GlobalOptions) -> Result<ResolvedLibrary, CliError> {
    let data_dir = match global.data_dir.as_deref() {
        Some(dir) => absolute(dir)?,
        None => default_data_dir()?,
    };

    let db_path = if let Some(db) = global.db.as_deref() {
        absolute(db)?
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
        if requested.eq_ignore_ascii_case("active") || requested.eq_ignore_ascii_case("default") {
            return Ok(());
        }
        let current = library_id(db);
        if current == requested {
            return Ok(());
        }
        Err(CliError::refused(
            "library_not_found",
            format!(
                "named library '{requested}' is not resolvable; the multi-library registry arrives in M6 (active library_id is '{current}', or pass --db <path>)"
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
