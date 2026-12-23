//! Durable operation journal (schema v24 `operation_journal`) and recovery.
//!
//! Filesystem operations are not transactional: SQLite cannot roll back a file
//! that was already moved or trashed. Each mutating operation therefore writes
//! per-item expectations and states (`planned` → `applied` → `verified`) and
//! the journal is reconciled against the filesystem at the start of mutating
//! commands, on desktop startup and via `omera-cli recover [--dry-run]`.

use std::path::Path;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::{Database, DatabaseError};

/// Per-item journal state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalState {
    Planned,
    Applied,
    Verified,
    /// Reconciliation could not prove either the expected or the destination
    /// state; reported per item for the caller to resolve.
    Unresolved(String),
}

impl JournalState {
    fn parse_db(value: &str) -> Self {
        match value {
            "planned" => JournalState::Planned,
            "applied" => JournalState::Applied,
            "verified" => JournalState::Verified,
            other => JournalState::Unresolved(
                other
                    .strip_prefix("unresolved:")
                    .unwrap_or(other)
                    .to_string(),
            ),
        }
    }
}

/// Filesystem expectation side stored in `expected_json` / `item_json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalSide {
    pub path: String,
    pub size_bytes: Option<u64>,
    pub modified_at: Option<i64>,
    pub sha256: Option<String>,
}

impl JournalSide {
    /// Describe a path currently on disk, or `None` if it is absent.
    pub fn observe(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        Some(Self {
            path: path.to_string_lossy().to_string(),
            size_bytes: Some(metadata.len()),
            modified_at: metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs() as i64),
            sha256: None,
        })
    }

    /// Fill in a SHA-256 digest when the file is readable and small enough to
    /// hash without stalling recovery; the stored size is checked first.
    pub fn with_hash(mut self, path: &Path, max_bytes: u64) -> Self {
        if self.size_bytes.is_some_and(|size| size <= max_bytes) {
            if let Ok(hash) = file_sha256(path) {
                self.sha256 = Some(hash);
            }
        }
        self
    }

    pub fn matches(&self, path: &Path) -> bool {
        let Some(observed) = Self::observe(path) else {
            return false;
        };
        if self.size_bytes.is_some() && self.size_bytes != observed.size_bytes {
            return false;
        }
        if self.modified_at.is_some() && self.modified_at != observed.modified_at {
            return false;
        }
        if let Some(expected_hash) = &self.sha256 {
            match file_sha256(path) {
                Ok(actual) => actual == *expected_hash,
                Err(_) => false,
            }
        } else {
            true
        }
    }
}

fn file_sha256(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// A planned/applied journal row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntry {
    pub id: i64,
    pub operation: String,
    pub plan_id: Option<String>,
    pub state: JournalState,
    pub item_index: usize,
    pub item: JournalSide,
    pub expected: Option<JournalSide>,
}

/// What a mutating operation intends to do to one item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalOperation {
    Copy,
    Move,
    Trash,
}

impl JournalOperation {
    pub fn as_str(self) -> &'static str {
        match self {
            JournalOperation::Copy => "copy",
            JournalOperation::Move => "move",
            JournalOperation::Trash => "trash",
        }
    }
}

/// Outcome of reconciling one journal row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryOutcome {
    pub journal_id: i64,
    pub operation: String,
    pub item_index: usize,
    pub path: String,
    pub state: String,
    pub action: String,
    pub detail: Option<String>,
}

/// Summary of a reconcile pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryReport {
    pub reconciled: usize,
    pub finalized: usize,
    pub rolled_forward: usize,
    pub compensated: usize,
    pub unresolved: usize,
    pub items: Vec<RecoveryOutcome>,
}

/// Ensure an operation plan row exists for this plan id. Synthetic plan
/// identifiers (for example per-capture or per-import batch ids) have no
/// separate plan preview, but journal rows reference `operation_plans`.
pub fn ensure_placeholder_plan(
    db: &Database,
    plan_id: &str,
    operation: &str,
    params_json: &str,
) -> Result<(), DatabaseError> {
    db.connection().execute(
        "INSERT INTO operation_plans (plan_id, operation, params_hash, params_json, matched, affected_ids, items_json, expires_at)
         VALUES (?1, ?2, 'placeholder', ?3, 0, '[]', '[]', strftime('%s','now') + 3600)
         ON CONFLICT(plan_id) DO NOTHING",
        params![plan_id, operation, params_json],
    )?;
    Ok(())
}

/// Record a new planned item. Returns the journal row id.
pub fn record_planned(
    db: &Database,
    operation: JournalOperation,
    plan_id: Option<&str>,
    item: &JournalSide,
    expected: &JournalSide,
) -> Result<i64, DatabaseError> {
    record_planned_named(db, operation.as_str(), plan_id, item, expected)
}

/// Record a new planned item with an explicit operation name (for example
/// `import` or `cull`).
pub fn record_planned_named(
    db: &Database,
    operation: &str,
    plan_id: Option<&str>,
    item: &JournalSide,
    expected: &JournalSide,
) -> Result<i64, DatabaseError> {
    record_planned_with_expected(db, operation, plan_id, item, Some(expected))
}

fn record_planned_with_expected(
    db: &Database,
    operation: &str,
    plan_id: Option<&str>,
    item: &JournalSide,
    expected: Option<&JournalSide>,
) -> Result<i64, DatabaseError> {
    let tx = db.connection().unchecked_transaction()?;
    if let Some(existing_plan) = plan_id {
        tx.execute(
            "INSERT INTO operation_plans (plan_id, operation, params_hash, params_json, matched, affected_ids, items_json, expires_at)
             VALUES (?1, ?2, 'placeholder', '{}', 0, '[]', '[]', strftime('%s','now') + 3600)
             ON CONFLICT(plan_id) DO NOTHING",
            params![existing_plan, operation],
        )?;
    }
    let next_index: i64 = tx.query_row(
        "SELECT COALESCE(MAX(item_index) + 1, 0) FROM operation_journal
         WHERE operation = ?1 AND plan_id IS ?2 AND finished_at IS NULL",
        params![operation, plan_id],
        |row| row.get(0),
    )?;
    let expected_json = expected.map(serde_json::to_string).transpose()?;
    tx.execute(
        "INSERT INTO operation_journal (operation, plan_id, state, item_index, item_json, expected_json)
         VALUES (?1, ?2, 'planned', ?3, ?4, ?5)",
        params![
            operation,
            plan_id,
            next_index,
            serde_json::to_string(item)?,
            expected_json,
        ],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(id)
}

/// Mark a row applied after the filesystem mutation succeeded.
pub fn mark_applied(db: &Database, id: i64) -> Result<(), DatabaseError> {
    db.connection().execute(
        "UPDATE operation_journal
         SET state = 'applied', updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?1",
        [id],
    )?;
    Ok(())
}

/// Mark a row verified and finish it.
pub fn mark_verified(db: &Database, id: i64) -> Result<(), DatabaseError> {
    db.connection().execute(
        "UPDATE operation_journal
         SET state = 'verified', updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
             finished_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?1",
        [id],
    )?;
    Ok(())
}

/// Mark a failed item finished (the failure is the item's terminal outcome).
pub fn mark_failed(db: &Database, id: i64) -> Result<(), DatabaseError> {
    db.connection().execute(
        "UPDATE operation_journal
         SET state = 'failed', updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
             finished_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?1",
        [id],
    )?;
    Ok(())
}

/// Maximum file size that is hashed when recording journal expectations.
/// Larger media is matched by path, size and modification time only so a
/// huge video never stalls an operation.
pub const MAX_JOURNAL_HASH_BYTES: u64 = 8 * 1024 * 1024;

/// A journaled item that moves `planned` → `applied` → `verified` and marks
/// itself `failed` if dropped without reaching a terminal state. In-memory
/// databases (unit tests) skip journal writes.
pub struct JournalHandle<'a> {
    db: &'a Database,
    id: Option<i64>,
    finished: bool,
}

impl<'a> JournalHandle<'a> {
    pub fn plan(
        db: &'a Database,
        operation: &str,
        plan_id: Option<&str>,
        item: &JournalSide,
        expected: &JournalSide,
    ) -> Result<Self, DatabaseError> {
        if db.path().is_none() {
            return Ok(Self {
                db,
                id: None,
                finished: true,
            });
        }
        let id = record_planned_named(db, operation, plan_id, item, expected)?;
        Ok(Self {
            db,
            id: Some(id),
            finished: false,
        })
    }

    /// Plan an item that is expected to disappear (trash/cull). A missing
    /// source verifies the removal during reconciliation.
    pub fn plan_removal(
        db: &'a Database,
        operation: &str,
        plan_id: Option<&str>,
        item: &JournalSide,
    ) -> Result<Self, DatabaseError> {
        if db.path().is_none() {
            return Ok(Self {
                db,
                id: None,
                finished: true,
            });
        }
        // Store no expectation so reconciliation can distinguish removal.
        let id = record_planned_with_expected(db, operation, plan_id, item, None)?;
        Ok(Self {
            db,
            id: Some(id),
            finished: false,
        })
    }

    pub fn id(&self) -> Option<i64> {
        self.id
    }

    /// Record that the filesystem mutation took effect.
    pub fn applied(&mut self) {
        if let Some(id) = self.id {
            if let Err(error) = mark_applied(self.db, id) {
                eprintln!("operation journal could not mark item applied: {error}");
            }
        }
    }

    /// Record that the operation and its database effect were verified.
    pub fn verified(&mut self) {
        if let Some(id) = self.id {
            if let Err(error) = mark_verified(self.db, id) {
                eprintln!("operation journal could not mark item verified: {error}");
            }
        }
        self.finished = true;
    }

    /// Record a terminal item failure (source preserved / compensated).
    pub fn failed(&mut self) {
        if let Some(id) = self.id {
            if let Err(error) = mark_failed(self.db, id) {
                eprintln!("operation journal could not mark item failed: {error}");
            }
        }
        self.finished = true;
    }
}

impl Drop for JournalHandle<'_> {
    fn drop(&mut self) {
        if !self.finished {
            if let Some(id) = self.id {
                let _ = mark_failed(self.db, id);
            }
        }
    }
}

/// Replace the expected side of a planned/applied row (for example after a
/// staging rename moved the destination from its temporary path).
pub fn update_expected(
    db: &Database,
    id: i64,
    expected: &JournalSide,
) -> Result<(), DatabaseError> {
    db.connection().execute(
        "UPDATE operation_journal
         SET expected_json = ?2, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?1 AND finished_at IS NULL",
        params![id, serde_json::to_string(expected)?],
    )?;
    Ok(())
}

/// List unfinished journal rows (planned/applied/unresolved), oldest first.
pub fn pending(db: &Database) -> Result<Vec<JournalEntry>, DatabaseError> {
    let mut stmt = db.connection().prepare(
        "SELECT id, operation, plan_id, state, item_index, item_json, expected_json
         FROM operation_journal
         WHERE finished_at IS NULL
           AND state NOT IN ('verified', 'failed')
         ORDER BY id",
    )?;
    let rows = stmt.query_map([], |row| {
        let item_json: String = row.get(5)?;
        let expected_json: Option<String> = row.get(6)?;
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i64>(4)?,
            item_json,
            expected_json,
        ))
    })?;
    let mut entries = Vec::new();
    for row in rows {
        let (id, operation, plan_id, state, item_index, item_json, expected_json) = row?;
        let item: JournalSide = serde_json::from_str(&item_json)?;
        let expected: Option<JournalSide> = expected_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?;
        entries.push(JournalEntry {
            id,
            operation,
            plan_id,
            state: JournalState::parse_db(&state),
            item_index: item_index.max(0) as usize,
            item,
            expected,
        });
    }
    Ok(entries)
}

/// Reconcile unfinished journal rows against the filesystem.
///
/// `dry_run` reports what would happen without writing or touching files.
/// Verified items are finalized; interrupted items are rolled forward or
/// compensated where the operation supports it; anything else is reported
/// per item. Generic operations (`import`, `cull`, `scan`, ...) use their
/// recorded expectations: if the expected destination (or removal) matches,
/// they are verified; if the source is still intact, they are finalized as
/// failed; anything else is left unresolved for a human or a retry.
pub fn reconcile(db: &Database, dry_run: bool) -> Result<RecoveryReport, DatabaseError> {
    let entries = pending(db)?;
    let mut report = RecoveryReport {
        reconciled: entries.len(),
        finalized: 0,
        rolled_forward: 0,
        compensated: 0,
        unresolved: 0,
        items: Vec::new(),
    };
    for entry in entries {
        let item_path = Path::new(&entry.item.path);
        let destination_path = entry
            .expected
            .as_ref()
            .map(|expected| Path::new(&expected.path));

        if entry.state == JournalState::Applied {
            // The filesystem side took effect; check the expected side.
            let destination_matches = entry
                .expected
                .as_ref()
                .is_some_and(|expected| expected.matches(Path::new(&expected.path)));
            if destination_matches || entry.expected.is_none() {
                if !dry_run {
                    mark_verified(db, entry.id)?;
                }
                report.finalized += 1;
                report
                    .items
                    .push(outcome(&entry, "verified", "verified", None));
                continue;
            }
            if !dry_run {
                mark_unresolved(db, entry.id, "expected destination does not match")?;
            }
            report.unresolved += 1;
            report.items.push(outcome(
                &entry,
                "unresolved",
                "unresolved",
                Some("expected destination does not match the journal".into()),
            ));
            continue;
        }

        // Planned (never confirmed applied): inspect what is on disk now.
        let source_exists = item_path.exists();
        let destination_exists = destination_path.is_some_and(|path| path.exists());
        let destination_matches = entry
            .expected
            .as_ref()
            .is_some_and(|expected| expected.matches(Path::new(&expected.path)));
        match entry.operation.as_str() {
            "copy" => {
                if destination_exists {
                    if destination_matches || entry.expected.is_none() {
                        if !dry_run {
                            mark_verified(db, entry.id)?;
                        }
                        report.rolled_forward += 1;
                        report.items.push(outcome(
                            &entry,
                            "verified",
                            "rolled_forward",
                            Some("destination exists; copy completed".into()),
                        ));
                    } else {
                        if !dry_run {
                            mark_unresolved(db, entry.id, "destination exists but did not match")?;
                        }
                        report.unresolved += 1;
                        report.items.push(outcome(
                            &entry,
                            "unresolved",
                            "unresolved",
                            Some("destination exists but does not match the journal".into()),
                        ));
                    }
                } else if source_exists {
                    if !dry_run {
                        mark_failed(db, entry.id)?;
                    }
                    report.finalized += 1;
                    report.items.push(outcome(
                        &entry,
                        "failed",
                        "finalized",
                        Some("source preserved; destination was never created".into()),
                    ));
                } else {
                    if !dry_run {
                        mark_unresolved(db, entry.id, "source missing and destination missing")?;
                    }
                    report.unresolved += 1;
                    report.items.push(outcome(
                        &entry,
                        "unresolved",
                        "unresolved",
                        Some("both source and destination are missing".into()),
                    ));
                }
            }
            "move" => {
                if destination_exists {
                    if !destination_matches && entry.expected.is_some() {
                        if !dry_run {
                            mark_unresolved(db, entry.id, "destination exists but did not match")?;
                        }
                        report.unresolved += 1;
                        report.items.push(outcome(
                            &entry,
                            "unresolved",
                            "unresolved",
                            Some("destination exists but does not match the journal".into()),
                        ));
                        continue;
                    }
                    if source_exists {
                        // Destination was published; roll forward by removing
                        // the source so the operation finishes.
                        if !dry_run {
                            std::fs::remove_file(item_path)?;
                            mark_verified(db, entry.id)?;
                        }
                        report.rolled_forward += 1;
                        report.items.push(outcome(
                            &entry,
                            "verified",
                            "rolled_forward",
                            Some("destination exists; source removal completed".into()),
                        ));
                    } else {
                        if !dry_run {
                            mark_verified(db, entry.id)?;
                        }
                        report.finalized += 1;
                        report
                            .items
                            .push(outcome(&entry, "verified", "verified", None));
                    }
                } else if source_exists {
                    if !dry_run {
                        mark_failed(db, entry.id)?;
                    }
                    report.finalized += 1;
                    report.items.push(outcome(
                        &entry,
                        "failed",
                        "finalized",
                        Some("source preserved; destination was never created".into()),
                    ));
                } else {
                    if !dry_run {
                        mark_unresolved(db, entry.id, "source missing and destination missing")?;
                    }
                    report.unresolved += 1;
                    report.items.push(outcome(
                        &entry,
                        "unresolved",
                        "unresolved",
                        Some("both source and destination are missing".into()),
                    ));
                }
            }
            "trash" => {
                if !source_exists {
                    if !dry_run {
                        mark_verified(db, entry.id)?;
                    }
                    report.finalized += 1;
                    report.items.push(outcome(
                        &entry,
                        "verified",
                        "verified",
                        Some("source is already gone (trashed)".into()),
                    ));
                } else {
                    // Trash operations are not rolled back or retried here;
                    // the file still exists, so the item was never trashed.
                    if !dry_run {
                        mark_failed(db, entry.id)?;
                    }
                    report.finalized += 1;
                    report.items.push(outcome(
                        &entry,
                        "failed",
                        "finalized",
                        Some("source still exists; trash did not complete".into()),
                    ));
                }
            }
            _ => {
                // Generic file-operation journal rows (`import`, `cull`, `scan`,
                // ...) record the source side and the expected destination or
                // removal. A verified expectation completes the item; an intact
                // source means the item was never applied and is finalized as
                // failed; anything else is unresolved and needs manual review.
                if destination_matches || (entry.expected.is_none() && !source_exists) {
                    if !dry_run {
                        mark_verified(db, entry.id)?;
                    }
                    report.finalized += 1;
                    report.items.push(outcome(
                        &entry,
                        "verified",
                        "verified",
                        Some("expected file state matches the journal".into()),
                    ));
                } else if entry.expected.is_none() && source_exists {
                    if !dry_run {
                        mark_failed(db, entry.id)?;
                    }
                    report.finalized += 1;
                    report.items.push(outcome(
                        &entry,
                        "failed",
                        "finalized",
                        Some("source still exists; removal did not complete".into()),
                    ));
                } else if source_exists
                    || entry.item.size_bytes.is_none()
                    || entry.item.matches(item_path)
                {
                    if !dry_run {
                        mark_failed(db, entry.id)?;
                    }
                    report.finalized += 1;
                    report.items.push(outcome(
                        &entry,
                        "failed",
                        "finalized",
                        Some("source preserved; operation was not applied".into()),
                    ));
                } else {
                    if !dry_run {
                        mark_unresolved(db, entry.id, "source changed or destination missing")?;
                    }
                    report.unresolved += 1;
                    report.items.push(outcome(
                        &entry,
                        "unresolved",
                        "unresolved",
                        Some("source and destination do not match the journal".into()),
                    ));
                }
            }
        }
    }
    Ok(report)
}

fn outcome(
    entry: &JournalEntry,
    state: &str,
    action: &str,
    detail: Option<String>,
) -> RecoveryOutcome {
    RecoveryOutcome {
        journal_id: entry.id,
        operation: entry.operation.clone(),
        item_index: entry.item_index,
        path: entry.item.path.clone(),
        state: state.to_string(),
        action: action.to_string(),
        detail,
    }
}

fn mark_unresolved(db: &Database, id: i64, reason: &str) -> Result<(), DatabaseError> {
    db.connection().execute(
        "UPDATE operation_journal
         SET state = ?2, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?1",
        params![id, format!("unresolved:{reason}")],
    )?;
    Ok(())
}

/// Mark any unfinished rows as unresolved (used before a mutating command
/// starts; a caller that gets here without reconciling first must not race
/// recovery, so this returns the count of open rows).
pub fn open_count(db: &Database) -> Result<i64, DatabaseError> {
    db.connection()
        .query_row(
            "SELECT COUNT(*) FROM operation_journal
             WHERE finished_at IS NULL AND state NOT IN ('verified', 'failed')",
            [],
            |row| row.get(0),
        )
        .map_err(Into::into)
}

/// Whether the library has a pending restore marker that must be applied
/// before CLI writes can proceed.
pub fn pending_restore_marker(db_path: &Path) -> bool {
    db_path.with_extension("pending-restore.db").exists()
}

/// Describe any pending restore or migration-activation marker that must be
/// resolved before mutating work may proceed. `None` means clear to write.
pub fn pending_recovery_reason(db_path: &Path, data_dir: Option<&Path>) -> Option<String> {
    if pending_restore_marker(db_path) {
        return Some(format!(
            "a staged restore is waiting at {}; restart the desktop app so it can be applied before mutating",
            db_path.with_extension("pending-restore.db").display()
        ));
    }
    let data_dir = data_dir?;
    let receipt_path = data_dir.join(crate::legacy_migration::RECEIPT_FILENAME);
    let Ok(bytes) = std::fs::read(&receipt_path) else {
        return None;
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return None;
    };
    match value
        .get("cleanup_status")
        .and_then(|status| status.as_str())
    {
        Some("preparing") | Some("activation_pending") => Some(format!(
            "a library migration activation is pending at {}; restart/dismiss it before mutating",
            receipt_path.display()
        )),
        _ => None,
    }
}

/// Read the raw item JSON for a row (used by diagnostics/tests).
pub fn raw_item_json(db: &Database, id: i64) -> Result<Option<String>, DatabaseError> {
    Ok(db
        .connection()
        .query_row(
            "SELECT item_json FROM operation_journal WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planned_copy_with_destination_present_rolls_forward_and_finishes() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("omera.db");
        let db = Database::connect(&db_path).unwrap();
        let source = dir.path().join("source.png");
        let destination = dir.path().join("destination.png");
        std::fs::write(&source, b"source bytes").unwrap();
        let item = JournalSide::observe(&source).unwrap();
        let expected = JournalSide {
            path: destination.to_string_lossy().to_string(),
            size_bytes: Some(12),
            modified_at: None,
            sha256: None,
        };
        let id = record_planned(&db, JournalOperation::Copy, None, &item, &expected).unwrap();
        assert_eq!(pending(&db).unwrap().len(), 1);

        std::fs::write(&destination, b"source bytes").unwrap();
        let report = reconcile(&db, false).unwrap();
        assert_eq!(report.reconciled, 1);
        assert_eq!(report.rolled_forward, 1);
        assert_eq!(report.unresolved, 0);
        assert!(pending(&db).unwrap().is_empty());
        assert_eq!(raw_state(&db, id).as_deref(), Some("verified"));
    }

    #[test]
    fn planned_move_with_both_sides_present_rolls_forward() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("omera.db");
        let db = Database::connect(&db_path).unwrap();
        let source = dir.path().join("source.png");
        let destination = dir.path().join("destination.png");
        std::fs::write(&source, b"moved bytes").unwrap();
        std::fs::write(&destination, b"moved bytes").unwrap();
        let item = JournalSide::observe(&source).unwrap();
        let expected = JournalSide {
            path: destination.to_string_lossy().to_string(),
            size_bytes: Some(11),
            modified_at: None,
            sha256: None,
        };
        record_planned(&db, JournalOperation::Move, None, &item, &expected).unwrap();
        let report = reconcile(&db, false).unwrap();
        assert_eq!(report.rolled_forward, 1);
        assert!(!source.exists());
        assert!(destination.exists());
        assert!(pending(&db).unwrap().is_empty());
    }

    #[test]
    fn dry_run_reports_without_modifying_files_or_rows() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("omera.db");
        let db = Database::connect(&db_path).unwrap();
        let source = dir.path().join("source.png");
        let destination = dir.path().join("destination.png");
        std::fs::write(&source, b"bytes").unwrap();
        std::fs::write(&destination, b"bytes").unwrap();
        let item = JournalSide::observe(&source).unwrap();
        let expected = JournalSide {
            path: destination.to_string_lossy().to_string(),
            size_bytes: Some(5),
            modified_at: None,
            sha256: None,
        };
        record_planned(&db, JournalOperation::Move, None, &item, &expected).unwrap();
        let report = reconcile(&db, true).unwrap();
        assert_eq!(report.rolled_forward, 1);
        assert!(source.exists());
        assert!(destination.exists());
        assert_eq!(pending(&db).unwrap().len(), 1);
    }

    #[test]
    fn missing_both_sides_is_unresolved_and_reported_per_item() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("omera.db");
        let db = Database::connect(&db_path).unwrap();
        let source = dir.path().join("gone.png");
        let destination = dir.path().join("also-gone.png");
        let item = JournalSide {
            path: source.to_string_lossy().to_string(),
            size_bytes: Some(5),
            modified_at: None,
            sha256: None,
        };
        let expected = JournalSide {
            path: destination.to_string_lossy().to_string(),
            size_bytes: Some(5),
            modified_at: None,
            sha256: None,
        };
        record_planned(&db, JournalOperation::Move, None, &item, &expected).unwrap();
        let report = reconcile(&db, false).unwrap();
        assert_eq!(report.unresolved, 1);
        assert_eq!(report.items[0].state, "unresolved");
    }

    #[test]
    fn generic_import_expectation_verifies_when_destination_matches_else_fails_when_source_intact()
    {
        use crate::operation_journal::{JournalHandle, JournalSide};
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("omera.db");
        let db = Database::connect(&db_path).unwrap();
        let source = dir.path().join("source.png");
        let destination = dir.path().join("published.png");
        std::fs::write(&source, b"image-bytes").unwrap();
        let source_side = JournalSide::observe(&source)
            .unwrap()
            .with_hash(&source, 1024);
        let expected = JournalSide {
            path: destination.to_string_lossy().to_string(),
            size_bytes: source_side.size_bytes,
            modified_at: None,
            sha256: source_side.sha256.clone(),
        };
        let mut journal =
            JournalHandle::plan(&db, "import", None, &source_side, &expected).unwrap();
        std::fs::write(&destination, b"image-bytes").unwrap();
        journal.applied();
        let report = reconcile(&db, false).unwrap();
        assert_eq!(report.finalized, 1);
        assert_eq!(report.unresolved, 0);
        assert_eq!(
            raw_state(&db, journal.id().unwrap()).as_deref(),
            Some("verified")
        );

        // A never-applied item with the source intact finalizes as failed and
        // is not left blocking later mutations.
        let pending_expected = JournalSide {
            path: dir
                .path()
                .join("never-published.png")
                .to_string_lossy()
                .to_string(),
            size_bytes: source_side.size_bytes,
            modified_at: None,
            sha256: source_side.sha256.clone(),
        };
        let second =
            JournalHandle::plan(&db, "import", None, &source_side, &pending_expected).unwrap();
        let report = reconcile(&db, false).unwrap();
        assert_eq!(report.finalized, 1);
        assert_eq!(
            raw_state(&db, second.id().unwrap()).as_deref(),
            Some("failed")
        );
    }

    #[test]
    fn dropped_unfinished_handle_is_marked_failed_and_does_not_block_recovery() {
        use crate::operation_journal::{JournalHandle, JournalSide};
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("omera.db");
        let db = Database::connect(&db_path).unwrap();
        let source = dir.path().join("source.png");
        let destination = dir.path().join("dest.png");
        std::fs::write(&source, b"abc").unwrap();
        let side = JournalSide::observe(&source).unwrap();
        let expected = JournalSide {
            path: destination.to_string_lossy().to_string(),
            size_bytes: side.size_bytes,
            modified_at: None,
            sha256: None,
        };
        let id = {
            let journal = JournalHandle::plan(&db, "import", None, &side, &expected).unwrap();
            journal.id().unwrap()
        };
        assert_eq!(raw_state(&db, id).as_deref(), Some("failed"));
        assert!(pending(&db).unwrap().is_empty());
    }

    #[test]
    fn pending_restore_marker_detects_staged_restore() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("omera.db");
        assert!(!pending_restore_marker(&db_path));
        std::fs::write(db_path.with_extension("pending-restore.db"), b"").unwrap();
        assert!(pending_restore_marker(&db_path));
    }

    fn raw_state(db: &Database, id: i64) -> Option<String> {
        db.connection()
            .query_row(
                "SELECT state FROM operation_journal WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()
            .unwrap()
    }
}
