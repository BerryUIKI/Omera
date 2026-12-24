//! CLI error model mapped to stable codes and exit statuses.

use omera_storage::locks::{LockClass, LockError};
use omera_storage::mutation::MutationError;
use omera_storage::DatabaseError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError {
    pub code: &'static str,
    pub message: String,
    pub exit: i32,
}

impl CliError {
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            code: "usage_error",
            message: message.into(),
            exit: 2,
        }
    }

    pub fn payload_too_large(message: impl Into<String>) -> Self {
        Self {
            code: "payload_too_large",
            message: message.into(),
            exit: 2,
        }
    }

    pub fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            exit: 3,
        }
    }

    pub fn refused(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            exit: 5,
        }
    }

    pub fn domain(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            exit: 1,
        }
    }

    /// Conflict/busy/locked/stale plan (exit code 4).
    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            exit: 4,
        }
    }
}

impl From<LockError> for CliError {
    fn from(error: LockError) -> Self {
        match error {
            LockError::InProgress { class, owner, .. } => {
                let operation = owner
                    .as_ref()
                    .map(|owner| owner.operation.as_str())
                    .unwrap_or("unknown");
                let pid = owner
                    .as_ref()
                    .map(|owner| owner.pid.to_string())
                    .unwrap_or_else(|| "unknown".to_string());
                Self::conflict(
                    "operation_in_progress",
                    format!(
                        "{} is in use by operation '{operation}' (pid {pid}); retry later or pass --wait <seconds>",
                        match class {
                            LockClass::FileOperation => "a file-mutating operation",
                            LockClass::SchemaRecovery => "schema/recovery work",
                        }
                    ),
                )
            }
            LockError::Io(message) => Self::domain("lock_error", message),
        }
    }
}

impl From<MutationError> for CliError {
    fn from(error: MutationError) -> Self {
        match error {
            MutationError::Lock(lock) => lock.into(),
            MutationError::RecoveryPending(reason) => Self::refused("recovery_pending", reason),
            MutationError::Unresolved { count } => Self::refused(
                "recovery_pending",
                format!(
                    "{count} interrupted operation item(s) are unresolved; run `omera-cli recover` before mutating files"
                ),
            ),
            MutationError::Database(error) => error.into(),
        }
    }
}

impl From<DatabaseError> for CliError {
    fn from(error: DatabaseError) -> Self {
        match error {
            DatabaseError::LibraryNotFound(path) => Self::refused(
                "library_not_found",
                format!("library database not found at {}", path.display()),
            ),
            DatabaseError::SchemaUpgradeRequired { found, latest } => Self::refused(
                "schema_upgrade_required",
                format!(
                    "database schema version {found} requires an upgrade to {latest}; open the library with the desktop app or a write-enabled command"
                ),
            ),
            DatabaseError::UnsupportedSchema { found, latest } => Self::refused(
                "schema_too_new",
                format!("database schema version {found} is newer than supported version {latest}"),
            ),
            DatabaseError::OperationInProgress(message) => {
                Self::conflict("operation_in_progress", message)
            }
            DatabaseError::FileNotFound(id) => {
                Self::not_found("file_not_found", format!("no file with id {id}"))
            }
            DatabaseError::FolderNotFound(id) => {
                Self::not_found("folder_not_found", format!("no folder with id {id}"))
            }
            DatabaseError::AlbumNotFound(id) => {
                Self::not_found("album_not_found", format!("no album with id {id}"))
            }
            DatabaseError::TagNotFound(id) => {
                Self::not_found("tag_not_found", format!("no tag with id {id}"))
            }
            DatabaseError::InvalidRating(rating) => Self::domain(
                "invalid_rating",
                format!("rating must be between 1 and 10 (or 0 to clear), got {rating}"),
            ),
            DatabaseError::SystemAlbumReadOnly(id) => Self::refused(
                "system_album_read_only",
                format!("album {id} is a reserved system album and cannot be modified"),
            ),
            other => Self::domain("database_error", other.to_string()),
        }
    }
}
