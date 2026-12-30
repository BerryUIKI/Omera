//! Library path resolution: argv overrides, app-data directory and
//! `library-location.json`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use omera_storage::{library_location, Database};

use crate::args::GlobalOptions;
use crate::error::CliError;

/// The desktop application identifier; Tauri's app-data directory is the OS
/// data directory joined with this identifier.
pub const APP_IDENTIFIER: &str = "com.berryuiki.omera";

/// Relative path from the user's home directory to the sandboxed macOS
/// desktop app-data directory. Inside the App Sandbox, `$HOME` points at
/// `~/Library/Containers/<bundle-id>/Data`, so Tauri's `app_data_dir()` lands
/// here rather than in `~/Library/Application Support`.
pub const MACOS_CONTAINER_DATA_DIR_RELATIVE: &str =
    "Library/Containers/com.berryuiki.omera/Data/Library/Application Support/com.berryuiki.omera";

/// Where the CLI's app-data directory came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataDirSource {
    Explicit,
    Default,
    MacosContainer,
    MacosStandard,
    MacosStandardContainerInaccessible,
}

impl DataDirSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Explicit => "explicit",
            Self::Default => "default",
            Self::MacosContainer => "macos_container",
            Self::MacosStandard => "macos_standard",
            Self::MacosStandardContainerInaccessible => "macos_standard_container_inaccessible",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DataDirResolution {
    pub data_dir: PathBuf,
    pub source: DataDirSource,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CandidateState {
    Absent,
    NoLibrary,
    HasLibrary,
    Inaccessible(String),
}

#[derive(Debug, Clone)]
pub struct ResolvedLibrary {
    pub db_path: PathBuf,
    pub data_dir: PathBuf,
    pub requested_library: Option<String>,
    pub data_dir_source: DataDirSource,
    pub warnings: Vec<String>,
}

fn standard_data_dir() -> Result<PathBuf, CliError> {
    dirs::data_dir()
        .map(|dir| dir.join(APP_IDENTIFIER))
        .ok_or_else(|| {
            CliError::refused(
                "library_not_found",
                "the OS application data directory could not be determined; pass --data-dir or --db",
            )
        })
}

fn candidate_state(dir: &Path) -> CandidateState {
    match std::fs::metadata(dir) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return CandidateState::Absent;
        }
        Err(error) => return CandidateState::Inaccessible(error.to_string()),
        Ok(metadata) if !metadata.is_dir() => return CandidateState::NoLibrary,
        Ok(_) => {}
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return CandidateState::Absent;
        }
        Err(error) => return CandidateState::Inaccessible(error.to_string()),
    };
    let mut has_location = false;
    let mut has_database = false;
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return CandidateState::Inaccessible(error.to_string()),
        };
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let is_location = name == "library-location.json";
        if !is_location && !library_location::is_library_database_file_name(Some(name)) {
            continue;
        }
        match entry.file_type() {
            Ok(file_type) if file_type.is_file() => {
                if is_location {
                    has_location = true;
                } else {
                    has_database = true;
                }
            }
            Ok(_) => {}
            Err(error) => return CandidateState::Inaccessible(error.to_string()),
        }
    }
    if has_location || has_database {
        CandidateState::HasLibrary
    } else {
        CandidateState::NoLibrary
    }
}

/// Resolve the default app-data directory from an explicit home directory and
/// the unsandboxed standard app-data directory.
///
/// On macOS the sandboxed desktop stores its library in the app container.
/// The container is preferred when it holds a library so the CLI reaches the
/// same default library as the desktop; a separate library in the standard
/// directory produces an actionable warning instead of a silent divergence.
/// Explicit `--data-dir`/`--db` selections bypass this function entirely.
pub fn resolve_macos_data_dir(
    home: &Path,
    standard_data_dir: &Path,
) -> Result<DataDirResolution, CliError> {
    let container = home.join(MACOS_CONTAINER_DATA_DIR_RELATIVE);
    let container_state = candidate_state(&container);
    let standard_state = candidate_state(standard_data_dir);

    match container_state {
        CandidateState::HasLibrary => {
            let mut warnings = Vec::new();
            if matches!(standard_state, CandidateState::HasLibrary) {
                warnings.push(format!(
                    "multiple Omera libraries found: using the macOS sandbox container app-data directory {} (the desktop library), while a separate library also exists at {}. Pass --data-dir <path> or --db <path> to choose a library; neither database was modified.",
                    container.display(),
                    standard_data_dir.display()
                ));
            } else if let CandidateState::Inaccessible(error) = &standard_state {
                warnings.push(format!(
                    "the standard app-data directory {} is not accessible ({error}); using the macOS sandbox container app-data directory {} (the desktop library).",
                    standard_data_dir.display(),
                    container.display()
                ));
            }
            Ok(DataDirResolution {
                data_dir: container,
                source: DataDirSource::MacosContainer,
                warnings,
            })
        }
        CandidateState::Inaccessible(error) => {
            if matches!(standard_state, CandidateState::HasLibrary) {
                Ok(DataDirResolution {
                    data_dir: standard_data_dir.to_path_buf(),
                    source: DataDirSource::MacosStandardContainerInaccessible,
                    warnings: vec![format!(
                        "the macOS sandbox container app-data directory {} is not accessible ({error}); using the standard app-data directory {} instead. The desktop library may be different; grant the CLI access to the container or pass --data-dir <path> or --db <path>.",
                        container.display(),
                        standard_data_dir.display()
                    )],
                })
            } else {
                Err(CliError::refused(
                    "library_access_unavailable",
                    format!(
                        "the macOS sandbox container app-data directory {} exists but cannot be accessed ({error}); grant the CLI access to the container or pass --data-dir <path> or --db <path>",
                        container.display()
                    ),
                ))
            }
        }
        CandidateState::Absent | CandidateState::NoLibrary => match standard_state {
            CandidateState::Inaccessible(error) => Err(CliError::refused(
                "library_access_unavailable",
                format!(
                    "the app-data directory {} exists but cannot be accessed ({error}); grant the CLI access to it or pass --data-dir <path> or --db <path>",
                    standard_data_dir.display()
                ),
            )),
            _ => Ok(DataDirResolution {
                data_dir: standard_data_dir.to_path_buf(),
                source: DataDirSource::MacosStandard,
                warnings: Vec::new(),
            }),
        },
    }
}

pub fn resolve_default_data_dir() -> Result<DataDirResolution, CliError> {
    let standard = standard_data_dir()?;
    #[cfg(target_os = "macos")]
    {
        let home = dirs::home_dir().ok_or_else(|| {
            CliError::refused(
                "library_not_found",
                "the home directory could not be determined; pass --data-dir or --db",
            )
        })?;
        resolve_macos_data_dir(&home, &standard)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(DataDirResolution {
            data_dir: standard,
            source: DataDirSource::Default,
            warnings: Vec::new(),
        })
    }
}

pub fn default_data_dir() -> Result<PathBuf, CliError> {
    resolve_default_data_dir().map(|resolution| resolution.data_dir)
}

fn emit_resolution_warnings(warnings: &[String]) {
    static EMITTED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let emitted = EMITTED.get_or_init(|| Mutex::new(HashSet::new()));
    for warning in warnings {
        let first_time = emitted
            .lock()
            .map(|mut seen| seen.insert(warning.clone()))
            .unwrap_or(true);
        if first_time {
            eprintln!("warning[library_resolution]: {warning}");
        }
    }
}

fn resolve_data_dir_resolution(
    global: &GlobalOptions,
    explicit_db: bool,
) -> Result<DataDirResolution, CliError> {
    if let Some(dir) = global.data_dir.as_deref() {
        return Ok(DataDirResolution {
            data_dir: absolute(dir)?,
            source: DataDirSource::Explicit,
            warnings: Vec::new(),
        });
    }
    if explicit_db {
        return Ok(DataDirResolution {
            data_dir: standard_data_dir()?,
            source: DataDirSource::Default,
            warnings: Vec::new(),
        });
    }
    let resolution = resolve_default_data_dir()?;
    emit_resolution_warnings(&resolution.warnings);
    Ok(resolution)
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
    resolve_data_dir_resolution(global, false).map(|resolution| resolution.data_dir)
}

pub fn resolve(global: &GlobalOptions) -> Result<ResolvedLibrary, CliError> {
    let resolution = resolve_data_dir_resolution(global, global.db.is_some())?;
    let data_dir = resolution.data_dir;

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
        data_dir_source: resolution.source,
        warnings: resolution.warnings,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn library_dir(root: &Path) -> PathBuf {
        std::fs::create_dir_all(root).unwrap();
        std::fs::write(root.join("omera.db"), b"database").unwrap();
        root.to_path_buf()
    }

    fn paths(home: &Path) -> (PathBuf, PathBuf) {
        let standard = home
            .join("Library/Application Support")
            .join(APP_IDENTIFIER);
        let container = home.join(MACOS_CONTAINER_DATA_DIR_RELATIVE);
        (standard, container)
    }

    #[test]
    fn container_only_selects_desktop_container_library() {
        let home = tempfile::tempdir().unwrap();
        let (standard, container) = paths(home.path());
        library_dir(&container);
        let resolved = resolve_macos_data_dir(home.path(), &standard).unwrap();
        assert_eq!(resolved.data_dir, container);
        assert_eq!(resolved.source, DataDirSource::MacosContainer);
        assert!(resolved.warnings.is_empty());
    }

    #[test]
    fn standard_only_keeps_standard_library() {
        let home = tempfile::tempdir().unwrap();
        let (standard, _container) = paths(home.path());
        library_dir(&standard);
        let resolved = resolve_macos_data_dir(home.path(), &standard).unwrap();
        assert_eq!(resolved.data_dir, standard);
        assert_eq!(resolved.source, DataDirSource::MacosStandard);
        assert!(resolved.warnings.is_empty());
    }

    #[test]
    fn both_present_prefers_desktop_and_warns_without_touching_either() {
        let home = tempfile::tempdir().unwrap();
        let (standard, container) = paths(home.path());
        library_dir(&standard);
        library_dir(&container);
        let resolved = resolve_macos_data_dir(home.path(), &standard).unwrap();
        assert_eq!(resolved.data_dir, container);
        assert_eq!(resolved.source, DataDirSource::MacosContainer);
        assert_eq!(resolved.warnings.len(), 1);
        let warning = &resolved.warnings[0];
        assert!(
            warning.contains(&container.display().to_string()),
            "{warning}"
        );
        assert!(
            warning.contains(&standard.display().to_string()),
            "{warning}"
        );
        assert!(warning.contains("--data-dir"), "{warning}");
        assert!(warning.contains("--db"), "{warning}");
        assert_eq!(
            std::fs::read(standard.join("omera.db")).unwrap(),
            b"database"
        );
        assert_eq!(
            std::fs::read(container.join("omera.db")).unwrap(),
            b"database"
        );
    }

    #[test]
    fn neither_present_defaults_to_standard_path() {
        let home = tempfile::tempdir().unwrap();
        let (standard, _container) = paths(home.path());
        let resolved = resolve_macos_data_dir(home.path(), &standard).unwrap();
        assert_eq!(resolved.data_dir, standard);
        assert_eq!(resolved.source, DataDirSource::MacosStandard);
        assert!(resolved.warnings.is_empty());
    }

    #[test]
    fn empty_container_does_not_mask_standard_library() {
        let home = tempfile::tempdir().unwrap();
        let (standard, container) = paths(home.path());
        library_dir(&standard);
        std::fs::create_dir_all(&container).unwrap();
        let resolved = resolve_macos_data_dir(home.path(), &standard).unwrap();
        assert_eq!(resolved.data_dir, standard);
        assert_eq!(resolved.source, DataDirSource::MacosStandard);
        assert!(resolved.warnings.is_empty());
    }

    #[test]
    fn location_file_alone_marks_container_as_a_library() {
        let home = tempfile::tempdir().unwrap();
        let (standard, container) = paths(home.path());
        library_dir(&standard);
        std::fs::create_dir_all(&container).unwrap();
        std::fs::write(container.join("library-location.json"), b"{}").unwrap();
        let resolved = resolve_macos_data_dir(home.path(), &standard).unwrap();
        assert_eq!(resolved.data_dir, container);
        assert_eq!(resolved.source, DataDirSource::MacosContainer);
        assert_eq!(resolved.warnings.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn inaccessible_container_falls_back_with_warning_or_reports_clearly() {
        use std::os::unix::fs::PermissionsExt;

        let home = tempfile::tempdir().unwrap();
        let (standard, container) = paths(home.path());
        library_dir(&standard);
        library_dir(&container);
        let parent = container.parent().unwrap();
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root ignores directory permissions; skip the assertion in that case.
        if std::fs::read_dir(&container).is_ok() {
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o755));
            return;
        }

        let resolved = resolve_macos_data_dir(home.path(), &standard).unwrap();
        assert_eq!(resolved.data_dir, standard);
        assert_eq!(
            resolved.source,
            DataDirSource::MacosStandardContainerInaccessible
        );
        assert_eq!(resolved.warnings.len(), 1);
        assert!(resolved.warnings[0].contains("not accessible"));

        // Without a standard library the container failure is reported instead
        // of silently falling back to a missing default library.
        std::fs::remove_file(standard.join("omera.db")).unwrap();
        let error = resolve_macos_data_dir(home.path(), &standard).unwrap_err();
        assert_eq!(error.code, "library_access_unavailable");
        assert!(
            error.message.contains("cannot be accessed"),
            "{}",
            error.message
        );

        let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o755));
    }

    #[test]
    fn explicit_data_dir_preserves_selection_without_warnings() {
        let home = tempfile::tempdir().unwrap();
        let (standard, container) = paths(home.path());
        library_dir(&standard);
        library_dir(&container);
        let global = GlobalOptions {
            json: false,
            compact: false,
            quiet: false,
            read_only: false,
            db: None,
            data_dir: Some(standard.clone()),
            library: None,
            wait_seconds: None,
        };
        let resolution = resolve_data_dir_resolution(&global, false).unwrap();
        assert_eq!(resolution.data_dir, standard);
        assert_eq!(resolution.source, DataDirSource::Explicit);
        assert!(resolution.warnings.is_empty());
    }

    #[test]
    fn explicit_db_preserves_selection_without_auto_switching_data_dir() {
        let global = GlobalOptions {
            json: false,
            compact: false,
            quiet: false,
            read_only: false,
            db: Some(PathBuf::from("/tmp/explicit.omera.db")),
            data_dir: None,
            library: None,
            wait_seconds: None,
        };
        let resolution = resolve_data_dir_resolution(&global, global.db.is_some()).unwrap();
        assert_eq!(resolution.data_dir, standard_data_dir().unwrap());
        assert_eq!(resolution.source, DataDirSource::Default);
        assert!(resolution.warnings.is_empty());
    }
}
