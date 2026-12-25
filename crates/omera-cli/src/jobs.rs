//! M4 jobs lifecycle: persisted job records, the cooperative worker entry point
//! (`__job-worker`), detached worker spawning and the `jobs` CLI commands.

use std::fs;
use std::path::PathBuf;
use std::process::{Command as ProcessCommand, Stdio};
use std::time::Duration;

use omera_scan::Scanner;
use omera_storage::jobs::{self, JobRecord};
use omera_storage::Database;
use serde_json::{json, Value};

use crate::args::{
    Command, GlobalOptions, JobIdArgs, JobsListArgs, JobsResumeArgs, JobsStatusArgs,
};
use crate::error::CliError;
use crate::library::{library_id, resolve, ResolvedLibrary};

pub const DEFAULT_JOB_LIST_LIMIT: usize = 50;
pub const MAX_JOB_LIST_LIMIT: usize = 200;

/// Maximum bounded inline wait MCP tools accept for a job (`wait_seconds`).
pub const MAX_JOB_WAIT_SECONDS: u64 = 300;

/// Canonical required permission set for a job type (stored with the job so a
/// lower-privilege MCP session cannot cancel or resume it).
pub fn required_permissions(job_type: &str, params: &Value) -> Vec<String> {
    let mut permissions: Vec<String> = match job_type {
        "scan" => vec!["ingest".into()],
        "import" => {
            let mut list = vec!["ingest".to_string()];
            if params.get("move").and_then(Value::as_bool).unwrap_or(false) {
                list.push("move".into());
            }
            list
        }
        "transform" | "export" => vec!["export".into()],
        "hash" => vec!["ingest".into()],
        "embeddings_index" => vec!["models".into()],
        "autotag" => {
            let mut list = vec!["models".to_string()];
            if params
                .get("write")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                list.push("organize".into());
            }
            list
        }
        _ => Vec::new(),
    };
    permissions.sort();
    permissions
}

/// Whether a job type can resume from its checkpoint and be re-queued.
pub fn is_resumable(job_type: &str) -> bool {
    matches!(
        job_type,
        "scan" | "import" | "transform" | "export" | "embeddings_index" | "autotag" | "hash"
    )
}

enum JobOutcome {
    Succeeded(Value),
    Cancelled(Value),
}

fn map_output_outcome(outcome: crate::output_ops::OutputJobOutcome) -> JobOutcome {
    match outcome {
        crate::output_ops::OutputJobOutcome::Succeeded(value) => JobOutcome::Succeeded(value),
        crate::output_ops::OutputJobOutcome::Cancelled(value) => JobOutcome::Cancelled(value),
    }
}

fn job_not_found(id: &str) -> CliError {
    CliError::not_found("job_not_found", format!("no job with id '{id}'"))
}

/// Execute a queued/interrupted job in the current process and return its
/// final record. Cancellation is cooperative between folders/items.
pub fn run_job(global: &GlobalOptions, job_id: &str) -> Result<JobRecord, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    resolved.check_library_name(&db)?;
    let Some(job) = jobs::get_job(&db, job_id)? else {
        return Err(job_not_found(job_id));
    };
    if job.state == "succeeded" {
        return Ok(job);
    }
    if job.cancel_requested {
        jobs::finish_job(&db, job_id, "cancelled", None, job.result.as_ref())?;
        return jobs::get_job(&db, job_id)?.ok_or_else(|| job_not_found(job_id));
    }
    jobs::claim_job(&db, job_id)?;

    let outcome = match job.job_type.as_str() {
        "scan" => run_scan_job(&db, &resolved, &job),
        "transform" | "export" => {
            crate::output_ops::run_output_job(&db, &job).map(map_output_outcome)
        }
        "embeddings_index" => crate::inference::run_embeddings_job(&db, &resolved.data_dir, &job)
            .map(map_output_outcome),
        "autotag" => crate::inference::run_autotag_job(&db, &job).map(map_output_outcome),
        "hash" => run_hash_job(&db, &job),
        other => Err(format!("unsupported job type '{other}'")),
    };

    match outcome {
        Ok(JobOutcome::Succeeded(result)) => {
            jobs::finish_job(&db, job_id, "succeeded", None, Some(&result))?
        }
        Ok(JobOutcome::Cancelled(partial)) => {
            jobs::finish_job(&db, job_id, "cancelled", None, Some(&partial))?
        }
        Err(error) => jobs::finish_job(&db, job_id, "failed", Some(&error), None)?,
    }
    jobs::get_job(&db, job_id)?.ok_or_else(|| job_not_found(job_id))
}

fn run_scan_job(
    db: &Database,
    resolved: &ResolvedLibrary,
    job: &JobRecord,
) -> Result<JobOutcome, String> {
    let params = job
        .params
        .clone()
        .ok_or_else(|| "scan job has no parameters".to_string())?;
    let folder_ids: Vec<i64> = params
        .get("folder_ids")
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    if folder_ids.is_empty() {
        return Err("scan job requires at least one folder id".to_string());
    }

    let mut completed: Vec<i64> = job
        .checkpoint
        .as_ref()
        .and_then(|value| value.get("completed_folder_ids"))
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let mut stats = job
        .checkpoint
        .as_ref()
        .and_then(|value| value.get("folders"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let total = folder_ids.len();

    for (index, folder_id) in folder_ids.iter().enumerate() {
        if completed.contains(folder_id) {
            continue;
        }
        if jobs::is_cancel_requested(db, &job.id).map_err(|error| error.to_string())? {
            let partial = json!({
                "cancelled": true,
                "completed_folder_ids": completed,
                "folders": stats,
            });
            return Ok(JobOutcome::Cancelled(partial));
        }
        let folder = db
            .list_folders()
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|folder| folder.id == *folder_id)
            .ok_or_else(|| format!("no folder with id {folder_id}"))?;

        let progress = json!({
            "stage": "scanning",
            "folder_id": folder_id,
            "folder_index": index + 1,
            "total_folders": total,
        });
        let checkpoint = json!({
            "completed_folder_ids": completed,
            "folders": stats,
        });
        jobs::update_job_progress(db, &job.id, &progress, Some(&checkpoint))
            .map_err(|error| error.to_string())?;

        let scanner = Scanner::with_default_extractor(resolved.db_path.clone());
        let folder_stats = scanner
            .scan_folder(folder.id, std::path::Path::new(&folder.path), |_| {})
            .map_err(|error| error.to_string())?;
        completed.push(folder.id);
        stats.push(json!({
            "folder_id": folder_stats.folder_id,
            "found": folder_stats.found,
            "added": folder_stats.added,
            "updated": folder_stats.updated,
            "unchanged": folder_stats.unchanged,
            "removed": folder_stats.removed,
            "projects": folder_stats.projects,
        }));
        let checkpoint = json!({
            "completed_folder_ids": completed,
            "folders": stats,
        });
        jobs::update_job_progress(
            db,
            &job.id,
            &json!({
                "stage": "scanning",
                "folder_index": index + 1,
                "total_folders": total,
                "completed_folders": completed.len(),
            }),
            Some(&checkpoint),
        )
        .map_err(|error| error.to_string())?;
    }

    Ok(JobOutcome::Succeeded(json!({
        "completed_folder_ids": completed,
        "folders": stats,
    })))
}

/// Worker stdout/stderr log next to the data directory; one shared file.
fn worker_log_path(global: &GlobalOptions) -> Option<PathBuf> {
    let dir = global.data_dir.clone().or_else(|| {
        global
            .db
            .as_ref()
            .and_then(|db| db.parent().map(|parent| parent.to_path_buf()))
    })?;
    Some(dir.join("omera-jobs.log"))
}

/// Spawn a detached worker process that executes `job_id` and survives the
/// caller exiting (CLI exit or MCP disconnect).
pub fn spawn_worker(global: &GlobalOptions, job_id: &str) -> Result<u32, CliError> {
    let executable =
        std::env::current_exe().map_err(|error| CliError::domain("io_error", error.to_string()))?;
    let mut command = ProcessCommand::new(executable);
    command.arg("--json");
    if let Some(db) = &global.db {
        command.arg("--db").arg(db);
    }
    if let Some(data_dir) = &global.data_dir {
        command.arg("--data-dir").arg(data_dir);
    }
    if let Some(library) = &global.library {
        command.arg("--library").arg(library);
    }
    command.arg("__job-worker").arg(job_id);
    let log = worker_log_path(global).and_then(|path| {
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
    });
    command.stdin(Stdio::null());
    match log {
        Some(file) => {
            command.stdout(Stdio::null()).stderr(Stdio::from(file));
        }
        None => {
            command.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let child = command
        .spawn()
        .map_err(|error| CliError::domain("io_error", error.to_string()))?;
    Ok(child.id())
}

/// Create a job record for the resolved library and either detach it to a
/// worker (returning immediately) or run it inline and return the final state.
pub fn submit_job(
    global: &GlobalOptions,
    job_type: &str,
    params: Value,
    detach: bool,
) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    resolved.check_library_name(&db)?;
    let permissions = required_permissions(job_type, &params);
    let job = jobs::create_job(&db, job_type, &params, &permissions, Some(&library_id(&db)))?;
    if detach && !global.read_only {
        let worker_pid = spawn_worker(global, &job.id)?;
        return Ok(json!({
            "job": job,
            "detached": true,
            "worker_pid": worker_pid,
        }));
    }
    drop(db);
    let finished = run_job(global, &job.id)?;
    Ok(json!({
        "job": finished,
        "detached": false,
    }))
}

/// Spawn the job detached and wait up to `timeout_seconds` for completion.
/// Used by MCP tools' optional inline `wait_seconds`.
pub fn submit_job_and_wait(
    global: &GlobalOptions,
    job_type: &str,
    params: Value,
    timeout_seconds: Option<u64>,
) -> Result<Value, CliError> {
    let Some(timeout) = timeout_seconds else {
        return submit_job(global, job_type, params, true);
    };
    if timeout == 0 || timeout > MAX_JOB_WAIT_SECONDS {
        return Err(CliError::usage(format!(
            "'wait_seconds' must be between 1 and {MAX_JOB_WAIT_SECONDS}"
        )));
    }
    let submitted = submit_job(global, job_type, params, true)?;
    let job_id = submitted["job"]["id"]
        .as_str()
        .ok_or_else(|| CliError::domain("serialization_error", "job id missing"))?
        .to_string();
    let resolved = resolve(global)?;
    let deadline = std::time::Instant::now() + Duration::from_secs(timeout);
    loop {
        let db = resolved.open_read_only()?;
        let job = jobs::get_job(&db, &job_id)?.ok_or_else(|| job_not_found(&job_id))?;
        if jobs::TERMINAL_STATES.contains(&job.state.as_str()) {
            return Ok(json!({
                "job": job,
                "detached": true,
                "timed_out": false,
            }));
        }
        if std::time::Instant::now() >= deadline {
            return Ok(json!({
                "job": job,
                "detached": true,
                "timed_out": true,
            }));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn execute(global: &GlobalOptions, command: &Command) -> Result<Value, CliError> {
    match command {
        Command::JobsList(args) => jobs_list(global, args),
        Command::JobsStatus(args) => jobs_status(global, args),
        Command::JobsCancel(args) => jobs_cancel(global, args),
        Command::JobsResume(args) => jobs_resume(global, args),
        Command::JobWorker(args) => {
            let job = run_job(global, &args.id)?;
            serde_json::to_value(job)
                .map_err(|error| CliError::domain("serialization_error", error.to_string()))
        }
        _ => Err(CliError::usage("not a job command")),
    }
}

fn jobs_list(global: &GlobalOptions, args: &JobsListArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let mut jobs = jobs::list_jobs(&db, args.limit, args.job_type.as_deref(), None)?;
    if let Some(state) = &args.state {
        jobs.retain(|job| job.state == *state);
    }
    Ok(json!({ "jobs": jobs }))
}

fn jobs_status(global: &GlobalOptions, args: &JobsStatusArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let job = jobs::get_job(&db, &args.id)?.ok_or_else(|| job_not_found(&args.id))?;
    Ok(json!({ "job": job }))
}

fn jobs_cancel(global: &GlobalOptions, args: &JobIdArgs) -> Result<Value, CliError> {
    if global.read_only {
        return Err(CliError::refused(
            "read_only",
            "jobs cancel is refused with --read-only",
        ));
    }
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    resolved.check_library_name(&db)?;
    let job = jobs::request_cancel(&db, &args.id)?.ok_or_else(|| job_not_found(&args.id))?;
    Ok(json!({ "job": job, "cancel_requested": job.cancel_requested }))
}

fn jobs_resume(global: &GlobalOptions, args: &JobsResumeArgs) -> Result<Value, CliError> {
    if global.read_only {
        return Err(CliError::refused(
            "read_only",
            "jobs resume is refused with --read-only",
        ));
    }
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    resolved.check_library_name(&db)?;
    let existing = jobs::get_job(&db, &args.id)?.ok_or_else(|| job_not_found(&args.id))?;
    if !is_resumable(&existing.job_type) {
        return Err(CliError::conflict(
            "job_not_resumable",
            format!("job type '{}' cannot be resumed", existing.job_type),
        ));
    }
    if jobs::requeue_job(&db, &args.id)?.is_none() {
        return Err(CliError::conflict(
            "job_not_resumable",
            format!(
                "job '{}' is '{}' and cannot be re-queued (only interrupted, failed or cancelled jobs can resume)",
                args.id, existing.state
            ),
        ));
    }
    if args.detach {
        let worker_pid = spawn_worker(global, &args.id)?;
        let job = jobs::get_job(&db, &args.id)?.ok_or_else(|| job_not_found(&args.id))?;
        return Ok(json!({
            "job": job,
            "detached": true,
            "worker_pid": worker_pid,
        }));
    }
    drop(db);
    let job = run_job(global, &args.id)?;
    Ok(json!({ "job": job, "detached": false }))
}

/// Hash a bounded set of unhashed assets, or explicit file ids, into
/// `content_sha256` so duplicate detection can group them. Checkpointed per
/// item; resumable after cancel/interrupt.
fn run_hash_job(db: &Database, job: &JobRecord) -> Result<JobOutcome, String> {
    let params = job.params.clone().unwrap_or_else(|| json!({}));
    let explicit_ids: Vec<i64> = params
        .get("file_ids")
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .map(|value| value as usize)
        .unwrap_or(200)
        .max(1);
    let mut hashed = job
        .checkpoint
        .as_ref()
        .and_then(|value| value.get("hashed"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let mut unchanged = job
        .checkpoint
        .as_ref()
        .and_then(|value| value.get("unchanged"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let mut failed = job
        .checkpoint
        .as_ref()
        .and_then(|value| value.get("failed"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let mut processed_ids: Vec<i64> = job
        .checkpoint
        .as_ref()
        .and_then(|value| value.get("processed_ids"))
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let mut cursor = job
        .checkpoint
        .as_ref()
        .and_then(|value| value.get("cursor"))
        .and_then(Value::as_i64);

    let checkpoint =
        |hashed: u64, unchanged: u64, failed: u64, processed: &[i64], cursor: Option<i64>| {
            json!({
                "hashed": hashed,
                "unchanged": unchanged,
                "failed": failed,
                "processed_ids": processed,
                "cursor": cursor,
            })
        };

    let mut remaining_budget = limit;
    if !explicit_ids.is_empty() {
        for id in &explicit_ids {
            if processed_ids.contains(id) {
                continue;
            }
            if remaining_budget == 0 {
                break;
            }
            if jobs::is_cancel_requested(db, &job.id).map_err(|error| error.to_string())? {
                let partial = json!({
                    "cancelled": true,
                    "hashed": hashed,
                    "unchanged": unchanged,
                    "failed": failed,
                    "processed_ids": processed_ids,
                    "cursor": cursor,
                });
                return Ok(JobOutcome::Cancelled(partial));
            }
            remaining_budget -= 1;
            match db.get_file_by_id(*id).map_err(|error| error.to_string())? {
                None => {
                    failed += 1;
                }
                Some(file) => match omera_scan::ingest::hash_file(std::path::Path::new(&file.path))
                {
                    Ok(hash) => {
                        if file.content_hash.as_deref() == Some(hash.as_str()) {
                            unchanged += 1;
                        } else {
                            db.set_file_content_hash(*id, Some(&hash))
                                .map_err(|error| error.to_string())?;
                            hashed += 1;
                        }
                    }
                    Err(_) => {
                        failed += 1;
                    }
                },
            }
            processed_ids.push(*id);
            let cp = checkpoint(hashed, unchanged, failed, &processed_ids, cursor);
            jobs::update_job_progress(
                db,
                &job.id,
                &json!({ "stage": "hashing", "processed": processed_ids.len() }),
                Some(&cp),
            )
            .map_err(|error| error.to_string())?;
        }
    } else {
        let page = 200usize.min(remaining_budget.max(1));
        while remaining_budget > 0 {
            if jobs::is_cancel_requested(db, &job.id).map_err(|error| error.to_string())? {
                let partial = json!({
                    "cancelled": true,
                    "hashed": hashed,
                    "unchanged": unchanged,
                    "failed": failed,
                    "processed_ids": processed_ids,
                    "cursor": cursor,
                });
                return Ok(JobOutcome::Cancelled(partial));
            }
            let rows = db
                .list_files_without_content_hash(cursor, page)
                .map_err(|error| error.to_string())?;
            if rows.is_empty() {
                break;
            }
            let batch_len = rows.len();
            for (file_id, path) in &rows {
                if remaining_budget == 0 {
                    break;
                }
                remaining_budget -= 1;
                match omera_scan::ingest::hash_file(std::path::Path::new(path)) {
                    Ok(hash) => {
                        db.set_file_content_hash(*file_id, Some(&hash))
                            .map_err(|error| error.to_string())?;
                        hashed += 1;
                    }
                    Err(_) => {
                        failed += 1;
                    }
                }
                cursor = Some(*file_id);
                let cp = checkpoint(hashed, unchanged, failed, &processed_ids, cursor);
                jobs::update_job_progress(
                    db,
                    &job.id,
                    &json!({ "stage": "hashing", "hashed": hashed, "failed": failed }),
                    Some(&cp),
                )
                .map_err(|error| error.to_string())?;
            }
            if batch_len < page {
                break;
            }
        }
    }

    Ok(JobOutcome::Succeeded(json!({
        "hashed": hashed,
        "unchanged": unchanged,
        "failed": failed,
        "processed": if explicit_ids.is_empty() { hashed + failed } else { processed_ids.len() as u64 },
        "processed_ids": processed_ids,
        "cursor": cursor,
    })))
}

/// Resolve `--folder` for scan submission: the named folder, or every folder.
pub fn resolve_scan_folders(db: &Database, folder_id: Option<i64>) -> Result<Vec<i64>, CliError> {
    let folders = db.list_folders()?;
    match folder_id {
        Some(id) => {
            if folders.iter().any(|folder| folder.id == id) {
                Ok(vec![id])
            } else {
                Err(CliError::not_found(
                    "folder_not_found",
                    format!("no folder with id {id}"),
                ))
            }
        }
        None => {
            let ids: Vec<i64> = folders.into_iter().map(|folder| folder.id).collect();
            if ids.is_empty() {
                return Err(CliError::domain(
                    "no_folders",
                    "no folders are registered; add one with 'folders add' first",
                ));
            }
            Ok(ids)
        }
    }
}

/// Convenience for tests/tools: path of the database a job command resolves.
pub fn resolved_db_path(global: &GlobalOptions) -> Result<PathBuf, CliError> {
    Ok(resolve(global)?.db_path)
}
