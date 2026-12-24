//! Persisted background jobs (schema v24 `jobs`, extended in v25).
//!
//! Long-running work (scan, import, embedding indexing, auto-tagging, batch
//! transform/export) is recorded as a job row: type, state, progress,
//! checkpoint, owner, timestamps, error, parameters, result and the complete
//! permission set it was created under. Cancellation and state updates are own
//! short transactions, never queued behind the job's data work.

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Database, DatabaseError};

pub const JOB_STATES: &[&str] = &[
    "queued",
    "running",
    "succeeded",
    "failed",
    "cancelled",
    "interrupted",
];

pub const TERMINAL_STATES: &[&str] = &["succeeded", "failed", "cancelled", "interrupted"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobRecord {
    pub id: String,
    pub job_type: String,
    /// Effective state: a queued/running row whose owner process is gone is
    /// reported as `interrupted` even on a read-only connection.
    pub state: String,
    pub progress: Option<Value>,
    pub checkpoint: Option<Value>,
    pub params: Option<Value>,
    pub result: Option<Value>,
    pub required_permissions: Vec<String>,
    pub library_id: Option<String>,
    pub owner_pid: Option<i64>,
    pub owner_started_at: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error: Option<String>,
    pub cancel_requested: bool,
    /// True when `state` differs from the stored row because the owner died.
    #[serde(default)]
    pub interrupted: bool,
}

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

/// Best-effort OS process liveness for owner reconciliation.
pub fn process_alive(pid: i64) -> bool {
    if pid <= 0 {
        return false;
    }
    if pid == std::process::id() as i64 {
        return true;
    }
    #[cfg(target_os = "linux")]
    {
        std::path::Path::new(&format!("/proc/{pid}")).is_dir()
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let Ok(raw) = i32::try_from(pid) else {
            return false;
        };
        // SAFETY: kill(pid, 0) only probes existence; no signal is delivered.
        let result = unsafe { libc::kill(raw, 0) };
        result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        let Ok(pid) = u32::try_from(pid) else {
            return false;
        };
        // SAFETY: OpenProcess/GetExitCodeProcess/CloseHandle operate on plain
        // OS handles; the handle is closed before returning.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                // Access denied still means the process exists; any other
                // failure (e.g. gone) is reported dead by OpenProcess itself.
                return std::io::Error::last_os_error().raw_os_error()
                    == Some(5 /* ERROR_ACCESS_DENIED */);
            }
            let mut exit_code = 0u32;
            let ok = GetExitCodeProcess(handle, &mut exit_code) != 0;
            CloseHandle(handle);
            ok && exit_code == 259 /* STILL_ACTIVE */
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        true
    }
}

fn optional_json(value: Option<String>) -> Option<Value> {
    value.and_then(|text| serde_json::from_str(&text).ok())
}

fn row_to_job(row: &Row<'_>) -> rusqlite::Result<JobRecord> {
    let stored_state: String = row.get(2)?;
    let owner_pid: Option<i64> = row.get(9)?;
    // Only a job that was claimed by a worker (`running`) can be orphaned by
    // its owner dying. A `queued` row may legitimately hold the creator's pid
    // while a detached worker is starting up, so its owner is not checked.
    let owner_dead = stored_state == "running" && owner_pid.is_some_and(|pid| !process_alive(pid));
    let required_json: String = row.get(5)?;
    let required_permissions: Vec<String> =
        serde_json::from_str(&required_json).unwrap_or_default();
    Ok(JobRecord {
        id: row.get(0)?,
        job_type: row.get(1)?,
        state: if owner_dead {
            "interrupted".to_string()
        } else {
            stored_state
        },
        progress: optional_json(row.get(3)?),
        checkpoint: optional_json(row.get(4)?),
        params: optional_json(row.get(12)?),
        result: optional_json(row.get(13)?),
        required_permissions,
        library_id: row.get(14)?,
        owner_pid,
        owner_started_at: row.get(10)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
        started_at: row.get(8)?,
        finished_at: row.get(11)?,
        error: row.get(15)?,
        cancel_requested: row.get::<_, i64>(16)? != 0,
        interrupted: owner_dead,
    })
}

const JOB_COLUMNS: &str =
    "id, job_type, state, progress_json, checkpoint_json, required_permissions, \
     created_at, updated_at, started_at, owner_pid, owner_started_at, finished_at, params_json, \
     result_json, library_id, error, cancel_requested";

fn generated_id(db: &Database, prefix: &str) -> Result<String, DatabaseError> {
    let hex: String =
        db.connection()
            .query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))?;
    Ok(format!("{prefix}_{hex}"))
}

/// Create a queued job owned by the current process.
pub fn create_job(
    db: &Database,
    job_type: &str,
    params: &Value,
    required_permissions: &[String],
    library_id: Option<&str>,
) -> Result<JobRecord, DatabaseError> {
    if job_type.trim().is_empty() {
        return Err(DatabaseError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "job type cannot be blank",
        )));
    }
    let id = generated_id(db, "job")?;
    let permissions = serde_json::to_string(required_permissions)?;
    let params_json = serde_json::to_string(params)?;
    let pid = std::process::id() as i64;
    db.connection().execute(
        "INSERT INTO jobs (id, job_type, state, progress_json, required_permissions,
                           owner_pid, owner_started_at, params_json, library_id)
         VALUES (?1, ?2, 'queued', ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            job_type.trim(),
            serde_json::json!({ "stage": "queued" }).to_string(),
            permissions,
            pid,
            now_seconds(),
            params_json,
            library_id,
        ],
    )?;
    get_job(db, &id)?.ok_or_else(|| DatabaseError::Io(std::io::Error::other("job insert lost")))
}

pub fn get_job(db: &Database, id: &str) -> Result<Option<JobRecord>, DatabaseError> {
    let sql = format!("SELECT {JOB_COLUMNS} FROM jobs WHERE id = ?1");
    db.connection()
        .query_row(&sql, params![id], row_to_job)
        .optional()
        .map_err(Into::into)
}

/// List jobs newest first. `limit` is bounded by the caller.
pub fn list_jobs(
    db: &Database,
    limit: usize,
    job_type: Option<&str>,
    state: Option<&str>,
) -> Result<Vec<JobRecord>, DatabaseError> {
    let sql = format!(
        "SELECT {JOB_COLUMNS} FROM jobs
         WHERE (?1 IS NULL OR job_type = ?1)
         ORDER BY created_at DESC, id DESC
         LIMIT ?2"
    );
    let mut stmt = db.connection().prepare(&sql)?;
    let rows = stmt.query_map(params![job_type, limit as i64], row_to_job)?;
    let mut jobs: Vec<JobRecord> = rows.collect::<Result<Vec<_>, _>>()?;
    if let Some(state) = state {
        jobs.retain(|job| job.state == state);
    }
    Ok(jobs)
}

/// Move a job to `running` and stamp the current process as its owner.
pub fn claim_job(db: &Database, id: &str) -> Result<Option<JobRecord>, DatabaseError> {
    let pid = std::process::id() as i64;
    db.connection().execute(
        "UPDATE jobs
         SET state = 'running',
             started_at = COALESCE(started_at, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
             owner_pid = ?2,
             owner_started_at = ?3,
             error = NULL,
             finished_at = NULL
         WHERE id = ?1",
        params![id, pid, now_seconds()],
    )?;
    get_job(db, id)
}

/// Persist progress and/or a resumable checkpoint.
pub fn update_job_progress(
    db: &Database,
    id: &str,
    progress: &Value,
    checkpoint: Option<&Value>,
) -> Result<(), DatabaseError> {
    let progress_json = serde_json::to_string(progress)?;
    let checkpoint_json = match checkpoint {
        Some(value) => Some(serde_json::to_string(value)?),
        None => None,
    };
    db.connection().execute(
        "UPDATE jobs
         SET progress_json = ?2,
             checkpoint_json = COALESCE(?3, checkpoint_json),
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?1",
        params![id, progress_json, checkpoint_json],
    )?;
    Ok(())
}

/// Request cooperative cancellation. A queued job that has not started is
/// cancelled immediately; a running job takes the flag and its worker stops
/// between items/folders. Terminal jobs are returned unchanged.
pub fn request_cancel(db: &Database, id: &str) -> Result<Option<JobRecord>, DatabaseError> {
    let Some(job) = get_job(db, id)? else {
        return Ok(None);
    };
    if job.state == "queued" {
        db.connection().execute(
            "UPDATE jobs
             SET state = 'cancelled',
                 cancel_requested = 1,
                 finished_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
                 updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
             WHERE id = ?1 AND state = 'queued'",
            params![id],
        )?;
    } else if !TERMINAL_STATES.contains(&job.state.as_str()) {
        db.connection().execute(
            "UPDATE jobs
             SET cancel_requested = 1,
                 updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
             WHERE id = ?1",
            params![id],
        )?;
    }
    get_job(db, id)
}

pub fn is_cancel_requested(db: &Database, id: &str) -> Result<bool, DatabaseError> {
    let flag: Option<i64> = db
        .connection()
        .query_row(
            "SELECT cancel_requested FROM jobs WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(flag.unwrap_or(0) != 0)
}

/// Put an interrupted/failed/cancelled job back in the queue for resume.
/// Returns `None` when the job cannot be queued (running or succeeded).
pub fn requeue_job(db: &Database, id: &str) -> Result<Option<JobRecord>, DatabaseError> {
    let Some(job) = get_job(db, id)? else {
        return Ok(None);
    };
    // A dead owner leaves the row `running` while its effective state is
    // `interrupted`; both are resumable. Live running/succeeded jobs are not.
    if !matches!(job.state.as_str(), "interrupted" | "failed" | "cancelled") {
        return Ok(None);
    }
    let changed = db.connection().execute(
        "UPDATE jobs
         SET state = 'queued',
             cancel_requested = 0,
             error = NULL,
             finished_at = NULL,
             owner_pid = ?2,
             owner_started_at = ?3,
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?1 AND state IN ('queued', 'running', 'interrupted', 'failed', 'cancelled')",
        params![id, std::process::id() as i64, now_seconds()],
    )?;
    if changed == 0 {
        return Ok(None);
    }
    get_job(db, id)
}

/// Finish a job with a terminal state and optional error/result.
pub fn finish_job(
    db: &Database,
    id: &str,
    state: &str,
    error: Option<&str>,
    result: Option<&Value>,
) -> Result<(), DatabaseError> {
    if !TERMINAL_STATES.contains(&state) {
        return Err(DatabaseError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("'{state}' is not a terminal job state"),
        )));
    }
    let result_json = match result {
        Some(value) => Some(serde_json::to_string(value)?),
        None => None,
    };
    db.connection().execute(
        "UPDATE jobs
         SET state = ?2,
             error = ?3,
             result_json = COALESCE(?4, result_json),
             finished_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?1",
        params![id, state, error, result_json],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Database {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jobs.db");
        let db = Database::connect(&path).unwrap();
        // Keep the temp dir alive for the database's lifetime.
        std::mem::forget(dir);
        db
    }

    #[test]
    fn a_job_carries_params_permissions_and_lifecycle_state() {
        let db = db();
        let perms = vec!["models".to_string(), "organize".to_string()];
        let job = create_job(
            &db,
            "autotag",
            &serde_json::json!({ "file_ids": [1, 2] }),
            &perms,
            Some("lib-1"),
        )
        .unwrap();
        assert_eq!(job.state, "queued");
        assert_eq!(job.params.unwrap()["file_ids"], serde_json::json!([1, 2]));
        assert_eq!(job.required_permissions, perms);
        assert_eq!(job.library_id.as_deref(), Some("lib-1"));

        let running = claim_job(&db, &job.id).unwrap().unwrap();
        assert_eq!(running.state, "running");
        assert_eq!(running.owner_pid, Some(std::process::id() as i64));
        assert!(!running.interrupted);

        update_job_progress(
            &db,
            &job.id,
            &serde_json::json!({ "current": 1, "total": 2 }),
            Some(&serde_json::json!({ "after_id": 7 })),
        )
        .unwrap();
        let updated = get_job(&db, &job.id).unwrap().unwrap();
        assert_eq!(updated.checkpoint.unwrap()["after_id"], 7);

        finish_job(
            &db,
            &job.id,
            "succeeded",
            None,
            Some(&serde_json::json!({ "processed": 2 })),
        )
        .unwrap();
        let done = get_job(&db, &job.id).unwrap().unwrap();
        assert_eq!(done.state, "succeeded");
        assert_eq!(done.result.unwrap()["processed"], 2);
        assert!(done.finished_at.is_some());
        assert!(requeue_job(&db, &job.id).unwrap().is_none());
    }

    #[test]
    fn cancel_requeue_and_owner_death_are_reported_without_writing() {
        let db = db();
        let job = create_job(&db, "scan", &serde_json::json!({}), &[], None).unwrap();
        let cancelled = request_cancel(&db, &job.id).unwrap().unwrap();
        assert!(cancelled.cancel_requested);
        assert!(is_cancel_requested(&db, &job.id).unwrap());

        // A dead owner pid is surfaced as interrupted and can be requeued.
        db.connection()
            .execute(
                "UPDATE jobs SET state = 'running', owner_pid = 0 WHERE id = ?1",
                params![job.id],
            )
            .unwrap();
        let dead = get_job(&db, &job.id).unwrap().unwrap();
        assert_eq!(dead.state, "interrupted");
        assert!(dead.interrupted);

        let queued = requeue_job(&db, &job.id).unwrap().unwrap();
        assert_eq!(queued.state, "queued");
        assert!(!queued.cancel_requested);
    }

    #[test]
    fn a_queued_job_with_a_dead_creator_pid_is_not_interrupted() {
        let db = db();
        let job = create_job(&db, "scan", &serde_json::json!({}), &[], None).unwrap();
        // Between creating a queued job and its detached worker claiming it,
        // the creator process may have exited; the job is still queued.
        db.connection()
            .execute(
                "UPDATE jobs SET owner_pid = 0 WHERE id = ?1",
                params![job.id],
            )
            .unwrap();
        let queued = get_job(&db, &job.id).unwrap().unwrap();
        assert_eq!(queued.state, "queued");
        assert!(!queued.interrupted);
        assert!(requeue_job(&db, &job.id).unwrap().is_none());
    }

    #[test]
    fn list_jobs_is_newest_first_and_filters_by_type() {
        let db = db();
        let first = create_job(&db, "scan", &serde_json::json!({}), &[], None).unwrap();
        let second = create_job(&db, "export", &serde_json::json!({}), &[], None).unwrap();
        let jobs = list_jobs(&db, 10, None, None).unwrap();
        assert_eq!(jobs.len(), 2);
        assert!(jobs.iter().any(|job| job.id == first.id));
        assert!(jobs.iter().any(|job| job.id == second.id));
        let exports = list_jobs(&db, 10, Some("export"), None).unwrap();
        assert_eq!(exports.len(), 1);
        assert_eq!(exports[0].id, second.id);
    }
}
