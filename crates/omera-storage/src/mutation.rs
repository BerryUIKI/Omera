//! Shared file-mutation session: acquire the library file-operation lock and
//! reconcile any interrupted operation journal before touching files.

use std::path::Path;

use crate::locks::{self, LibraryLock, LockClass, LockError};
use crate::operation_journal;
use crate::{Database, DatabaseError};

/// Failure to begin a file-mutating operation.
#[derive(Debug, thiserror::Error)]
pub enum MutationError {
    #[error(transparent)]
    Lock(#[from] LockError),
    #[error("{0}")]
    RecoveryPending(String),
    #[error("{count} interrupted operation item(s) are unresolved; run `omera-cli recover` before mutating files")]
    Unresolved { count: usize },
    #[error(transparent)]
    Database(#[from] DatabaseError),
}

/// Non-blocking acquisition of the exclusive file-operation lock for the
/// library at `db_path`.
pub fn acquire_file_lock(db_path: &Path, operation: &str) -> Result<LibraryLock, LockError> {
    let library = locks::library_identity_hash(db_path).unwrap_or_default();
    locks::try_acquire(db_path, LockClass::FileOperation, operation, &library)
}

/// Check restore/migration markers and reconcile pending journal rows.
///
/// In-memory databases (used by unit tests) have no library identity or
/// filesystem mutation surface, so this is a no-op for them.
pub fn prepare_file_mutation(db: &Database, data_dir: Option<&Path>) -> Result<(), MutationError> {
    let Some(path) = db.path() else {
        return Ok(());
    };
    if let Some(reason) = operation_journal::pending_recovery_reason(path, data_dir) {
        return Err(MutationError::RecoveryPending(reason));
    }
    let report = operation_journal::reconcile(db, false)?;
    if report.unresolved > 0 {
        return Err(MutationError::Unresolved {
            count: report.unresolved,
        });
    }
    Ok(())
}

/// Acquire the file-operation lock for `db` (when it is file-backed) and
/// reconcile the journal. Callers hold the returned guard for the duration of
/// the mutating work; dropping it releases the OS lock.
///
/// The database must already be open and up to date: acquiring the
/// file-operation lock before a migration would deadlock the schema lock's
/// combined acquisition.
pub fn begin_file_mutation(
    db: &Database,
    operation: &str,
) -> Result<Option<LibraryLock>, MutationError> {
    begin_file_mutation_with_data_dir(db, operation, None)
}

/// Like [`begin_file_mutation`], also checking migration activation markers in
/// `data_dir`.
pub fn begin_file_mutation_with_data_dir(
    db: &Database,
    operation: &str,
    data_dir: Option<&Path>,
) -> Result<Option<LibraryLock>, MutationError> {
    let Some(path) = db.path() else {
        return Ok(None);
    };
    let lock = acquire_file_lock(path, operation)?;
    prepare_file_mutation(db, data_dir)?;
    Ok(Some(lock))
}
