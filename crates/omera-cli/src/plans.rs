//! Shared CLI helpers for persisted dry-run execution plans (`plan_*`).

use std::path::Path;

use omera_storage::plans::{
    self, PlanDraft, PlanError, PlanExpectation, PlanItem, PlanRecord, PLAN_TTL_SECONDS,
};
use omera_storage::{Database, DatabaseError};
use serde_json::{json, Value};

use crate::error::CliError;
use crate::library::library_id;

pub const PLAN_TTL: i64 = PLAN_TTL_SECONDS;

pub fn plan_error(error: PlanError) -> CliError {
    match error {
        PlanError::NotFound(id) => {
            CliError::not_found("plan_not_found", format!("no plan with id '{id}'"))
        }
        PlanError::Used(id) => {
            CliError::conflict("plan_used", format!("plan '{id}' was already used"))
        }
        PlanError::Expired(id) => CliError::conflict(
            "plan_expired",
            format!("plan '{id}' expired; request a fresh dry-run plan"),
        ),
        PlanError::Mismatch(id, detail) => CliError::conflict(
            "plan_mismatch",
            format!("plan '{id}' does not match this execution: {detail}"),
        ),
        PlanError::Stale(id, detail) => {
            CliError::conflict("plan_stale", format!("plan '{id}' is stale: {detail}"))
        }
        PlanError::Database(DatabaseError::Io(_)) => {
            CliError::domain("io_error", error.to_string())
        }
        PlanError::Database(other) => CliError::from(other),
    }
}

/// Expected state of one file row at planning/execution time.
pub fn db_item(db: &Database, file_id: i64) -> Result<PlanItem, CliError> {
    let file = db.get_file_by_id(file_id)?.ok_or_else(|| {
        CliError::not_found("file_not_found", format!("no file with id {file_id}"))
    })?;
    Ok(PlanItem {
        file_id: Some(file_id),
        path: file.path,
        size_bytes: Some(file.size_bytes),
        modified_at: Some(file.modified_at),
        content_sha256: file.content_hash,
    })
}

/// Expected state of an external path observed on the filesystem.
pub fn path_item(path: &Path) -> PlanItem {
    let metadata = std::fs::metadata(path).ok().filter(|meta| meta.is_file());
    PlanItem {
        file_id: None,
        path: path.to_string_lossy().to_string(),
        size_bytes: metadata.as_ref().map(|meta| meta.len()),
        modified_at: metadata
            .as_ref()
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs() as i64),
        content_sha256: None,
    }
}

/// Root ids of every folder the given files belong to, sorted and deduplicated.
pub fn root_ids_for_files(db: &Database, file_ids: &[i64]) -> Result<Vec<String>, CliError> {
    let roots = db.folder_root_ids()?;
    let mut ids = std::collections::BTreeSet::new();
    for file_id in file_ids {
        if let Some(file) = db.get_file_by_id(*file_id)? {
            if let Some(root) = file.folder_id.and_then(|id| roots.get(&id)) {
                ids.insert(root.clone());
            }
        }
    }
    Ok(ids.into_iter().collect())
}

pub fn root_id_for_folder(db: &Database, folder_id: i64) -> Result<Option<String>, CliError> {
    Ok(db.folder_root_ids()?.get(&folder_id).cloned())
}

/// Persist a plan and return its JSON form.
pub fn create(
    db: &Database,
    operation: &str,
    target_root_ids: Vec<String>,
    target_dir: Option<String>,
    params: &Value,
    required_permissions: &[&str],
    items: Vec<PlanItem>,
) -> Result<Value, CliError> {
    let draft = PlanDraft {
        operation: operation.to_string(),
        library_id: Some(library_id(db)),
        target_root_ids,
        target_dir,
        params: params.clone(),
        required_permissions: required_permissions
            .iter()
            .map(|value| value.to_string())
            .collect(),
        items,
    };
    plan_json(&plans::create_plan(db, &draft)?)
}

pub fn expectation(
    db: &Database,
    operation: &str,
    target_root_ids: Vec<String>,
    target_dir: Option<String>,
    params: &Value,
    required_permissions: &[&str],
    items: Vec<PlanItem>,
) -> PlanExpectation {
    PlanExpectation {
        operation: operation.to_string(),
        library_id: library_id(db),
        target_root_ids,
        target_dir,
        params: params.clone(),
        required_permissions: required_permissions
            .iter()
            .map(|value| value.to_string())
            .collect(),
        items,
    }
}

/// Validate and claim a plan; callers perform the mutation only after this
/// succeeds. Returns the claimed plan.
pub fn claim(
    db: &Database,
    plan_id: &str,
    expected: &PlanExpectation,
) -> Result<PlanRecord, CliError> {
    plans::execute_plan(db, plan_id, expected).map_err(plan_error)
}

pub fn plan_json(plan: &PlanRecord) -> Result<Value, CliError> {
    serde_json::to_value(plan)
        .map_err(|error| CliError::domain("serialization_error", error.to_string()))
}

/// Short summary lines a caller can embed alongside the plan record.
pub fn plan_summary(plan: &PlanRecord) -> Value {
    json!({
        "plan_id": plan.plan_id,
        "operation": plan.operation,
        "matched": plan.matched,
        "expires_in_seconds": (plan.expires_at - now_seconds()).max(0),
        "ttl_seconds": PLAN_TTL_SECONDS,
    })
}

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}
