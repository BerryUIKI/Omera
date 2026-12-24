//! Persisted dry-run execution plans (schema v24 `operation_plans`).
//!
//! A plan freezes the exact targets, bound parameters and required permission
//! set of a destructive or overwrite operation. Execution re-validates every
//! bound attribute and target state before any change; a plan is single-use
//! and expires after a short TTL.

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{Database, DatabaseError};

/// Default plan lifetime: 300 seconds (RFC §4.6).
pub const PLAN_TTL_SECONDS: i64 = 300;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_id: Option<i64>,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanRecord {
    pub plan_id: String,
    pub operation: String,
    pub library_id: Option<String>,
    pub target_root_ids: Vec<String>,
    pub target_dir: Option<String>,
    pub params_hash: String,
    pub params: Option<Value>,
    pub required_permissions: Vec<String>,
    pub matched: usize,
    pub affected_ids: Vec<i64>,
    pub items: Vec<PlanItem>,
    pub expires_at: i64,
    pub created_at: String,
    pub used_at: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    #[error("no plan with id {0}")]
    NotFound(String),
    #[error("plan {0} was already used")]
    Used(String),
    #[error("plan {0} expired; request a fresh dry-run plan")]
    Expired(String),
    #[error("plan {0} was created for different parameters, targets or permissions: {1}")]
    Mismatch(String, String),
    #[error("plan {0} is stale: {1}")]
    Stale(String, String),
    #[error(transparent)]
    Database(#[from] DatabaseError),
}

#[derive(Debug, Clone)]
pub struct PlanDraft {
    pub operation: String,
    pub library_id: Option<String>,
    pub target_root_ids: Vec<String>,
    pub target_dir: Option<String>,
    pub params: Value,
    pub required_permissions: Vec<String>,
    pub items: Vec<PlanItem>,
}

#[derive(Debug, Clone)]
pub struct PlanExpectation {
    pub operation: String,
    pub library_id: String,
    pub target_root_ids: Vec<String>,
    pub target_dir: Option<String>,
    pub params: Value,
    pub required_permissions: Vec<String>,
    pub items: Vec<PlanItem>,
}

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

/// Stable hash of the execution parameters a plan is bound to.
pub fn params_hash(
    operation: &str,
    target_dir: Option<&str>,
    target_root_ids: &[String],
    params: &Value,
) -> String {
    let canonical = serde_json::json!({
        "operation": operation,
        "target_dir": target_dir,
        "target_root_ids": target_root_ids,
        "params": params,
    });
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string().as_bytes());
    format!("{:x}", hasher.finalize())
}

fn parse_list<T: serde::de::DeserializeOwned>(text: &str) -> Vec<T> {
    serde_json::from_str(text).unwrap_or_default()
}

fn row_to_plan(row: &Row<'_>) -> rusqlite::Result<PlanRecord> {
    let target_root_ids: String = row.get(3)?;
    let params_json: Option<String> = row.get(6)?;
    let required_permissions: String = row.get(7)?;
    let affected_ids: String = row.get(9)?;
    let items_json: String = row.get(10)?;
    Ok(PlanRecord {
        plan_id: row.get(0)?,
        operation: row.get(1)?,
        library_id: row.get(2)?,
        target_root_ids: parse_list(&target_root_ids),
        target_dir: row.get(4)?,
        params_hash: row.get(5)?,
        params: params_json.and_then(|text| serde_json::from_str(&text).ok()),
        required_permissions: parse_list(&required_permissions),
        matched: row.get::<_, i64>(8)? as usize,
        affected_ids: parse_list(&affected_ids),
        items: parse_list(&items_json),
        expires_at: row.get(11)?,
        created_at: row.get(12)?,
        used_at: row.get(13)?,
    })
}

const PLAN_COLUMNS: &str = "plan_id, operation, library_id, target_root_ids, target_dir, \
     params_hash, params_json, required_permissions, matched, affected_ids, items_json, \
     expires_at, created_at, used_at";

fn generated_plan_id(db: &Database) -> Result<String, DatabaseError> {
    let hex: String =
        db.connection()
            .query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))?;
    Ok(format!("plan_{hex}"))
}

/// Persist a dry-run plan. Only the plan record is written.
pub fn create_plan(db: &Database, draft: &PlanDraft) -> Result<PlanRecord, DatabaseError> {
    let plan_id = generated_plan_id(db)?;
    let hash = params_hash(
        &draft.operation,
        draft.target_dir.as_deref(),
        &draft.target_root_ids,
        &draft.params,
    );
    let affected_ids: Vec<i64> = draft.items.iter().filter_map(|item| item.file_id).collect();
    let expires_at = now_seconds() + PLAN_TTL_SECONDS;
    db.connection().execute(
        "INSERT INTO operation_plans
             (plan_id, operation, library_id, target_root_ids, target_dir, params_hash,
              params_json, required_permissions, matched, affected_ids, items_json, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            plan_id,
            draft.operation,
            draft.library_id,
            serde_json::to_string(&draft.target_root_ids)?,
            draft.target_dir,
            hash,
            serde_json::to_string(&draft.params)?,
            serde_json::to_string(&draft.required_permissions)?,
            draft.items.len() as i64,
            serde_json::to_string(&affected_ids)?,
            serde_json::to_string(&draft.items)?,
            expires_at,
        ],
    )?;
    get_plan(db, &plan_id)?
        .ok_or_else(|| DatabaseError::Io(std::io::Error::other("plan insert did not persist")))
}

pub fn get_plan(db: &Database, plan_id: &str) -> Result<Option<PlanRecord>, DatabaseError> {
    let sql = format!("SELECT {PLAN_COLUMNS} FROM operation_plans WHERE plan_id = ?1");
    db.connection()
        .query_row(&sql, params![plan_id], row_to_plan)
        .optional()
        .map_err(Into::into)
}

fn same_set(left: &[String], right: &[String]) -> bool {
    let mut a = left.to_vec();
    let mut b = right.to_vec();
    a.sort();
    b.sort();
    a == b
}

fn item_key(item: &PlanItem) -> String {
    match item.file_id {
        Some(id) => format!("id:{id}"),
        None => format!("path:{}", item.path),
    }
}

/// Re-validate a plan against the caller's current operation, parameters,
/// permissions and target state, then mark it used. Any bound-attribute
/// mismatch is `Mismatch`; changed or missing targets are `Stale`.
pub fn execute_plan(
    db: &Database,
    plan_id: &str,
    expected: &PlanExpectation,
) -> Result<PlanRecord, PlanError> {
    let Some(plan) = get_plan(db, plan_id)? else {
        return Err(PlanError::NotFound(plan_id.to_string()));
    };
    if plan.used_at.is_some() {
        return Err(PlanError::Used(plan_id.to_string()));
    }
    if now_seconds() > plan.expires_at {
        return Err(PlanError::Expired(plan_id.to_string()));
    }

    let current_library = db
        .meta_get("library_id")
        .ok()
        .flatten()
        .unwrap_or_else(|| "default".to_string());
    if plan.operation != expected.operation {
        return Err(PlanError::Mismatch(
            plan_id.to_string(),
            format!(
                "operation '{}' does not match planned '{}'",
                expected.operation, plan.operation
            ),
        ));
    }
    let planned_library = plan.library_id.clone().unwrap_or_default();
    if planned_library != expected.library_id || planned_library != current_library {
        return Err(PlanError::Mismatch(
            plan_id.to_string(),
            "library identity changed since the plan was made".to_string(),
        ));
    }
    if plan.target_dir != expected.target_dir {
        return Err(PlanError::Mismatch(
            plan_id.to_string(),
            "target directory does not match the plan".to_string(),
        ));
    }
    if !same_set(&plan.required_permissions, &expected.required_permissions) {
        return Err(PlanError::Mismatch(
            plan_id.to_string(),
            "required permission set does not match the plan".to_string(),
        ));
    }
    let expected_hash = params_hash(
        &expected.operation,
        expected.target_dir.as_deref(),
        &expected.target_root_ids,
        &expected.params,
    );
    if plan.params_hash != expected_hash {
        return Err(PlanError::Mismatch(
            plan_id.to_string(),
            "execution parameters differ from the plan".to_string(),
        ));
    }

    // Target set and per-item state must be identical to the snapshot.
    let planned: std::collections::BTreeMap<String, &PlanItem> = plan
        .items
        .iter()
        .map(|item| (item_key(item), item))
        .collect();
    let current: std::collections::BTreeMap<String, &PlanItem> = expected
        .items
        .iter()
        .map(|item| (item_key(item), item))
        .collect();
    if planned.len() != current.len() {
        return Err(PlanError::Stale(
            plan_id.to_string(),
            format!(
                "target set changed: plan has {} item(s), current selection has {}",
                planned.len(),
                current.len()
            ),
        ));
    }
    for (key, planned_item) in &planned {
        let Some(current_item) = current.get(key) else {
            return Err(PlanError::Stale(
                plan_id.to_string(),
                format!("target '{key}' is no longer selected"),
            ));
        };
        if planned_item != current_item {
            return Err(PlanError::Stale(
                plan_id.to_string(),
                format!(
                    "target '{}' changed since the plan was made",
                    planned_item.path
                ),
            ));
        }
    }

    // Check the target root set after the item snapshot so a vanished target
    // is reported as stale rather than as a changed root binding.
    if !same_set(&plan.target_root_ids, &expected.target_root_ids) {
        return Err(PlanError::Mismatch(
            plan_id.to_string(),
            "target root ids do not match the plan".to_string(),
        ));
    }

    // Single-use: claim the plan with an atomic compare-and-set.
    let claimed = db
        .connection()
        .execute(
            "UPDATE operation_plans
         SET used_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE plan_id = ?1 AND used_at IS NULL",
            params![plan_id],
        )
        .map_err(DatabaseError::from)?;
    if claimed == 0 {
        return Err(PlanError::Used(plan_id.to_string()));
    }
    get_plan(db, plan_id)?.ok_or_else(|| PlanError::NotFound(plan_id.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Database {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plans.db");
        let db = Database::connect(&path).unwrap();
        std::mem::forget(dir);
        db
    }

    fn draft(library: &str) -> PlanDraft {
        PlanDraft {
            operation: "trash".into(),
            library_id: Some(library.into()),
            target_root_ids: vec!["root-a".into()],
            target_dir: None,
            params: serde_json::json!({ "file_ids": [1, 2] }),
            required_permissions: vec!["trash".into()],
            items: vec![
                PlanItem {
                    file_id: Some(1),
                    path: "/lib/a.png".into(),
                    size_bytes: Some(10),
                    modified_at: Some(100),
                    content_sha256: None,
                },
                PlanItem {
                    file_id: Some(2),
                    path: "/lib/b.png".into(),
                    size_bytes: Some(20),
                    modified_at: Some(200),
                    content_sha256: None,
                },
            ],
        }
    }

    fn expectation(draft: &PlanDraft, library: &str) -> PlanExpectation {
        PlanExpectation {
            operation: draft.operation.clone(),
            library_id: library.into(),
            target_root_ids: draft.target_root_ids.clone(),
            target_dir: draft.target_dir.clone(),
            params: draft.params.clone(),
            required_permissions: draft.required_permissions.clone(),
            items: draft.items.clone(),
        }
    }

    #[test]
    fn a_matching_plan_executes_once_and_is_then_used() {
        let db = db();
        let library = db.meta_get("library_id").unwrap().unwrap();
        let draft = draft(&library);
        let plan = create_plan(&db, &draft).unwrap();
        assert_eq!(plan.matched, 2);
        assert_eq!(plan.affected_ids, vec![1, 2]);
        let remaining = plan.expires_at - now_seconds();
        assert!(
            (PLAN_TTL_SECONDS - 2..=PLAN_TTL_SECONDS).contains(&remaining),
            "unexpected plan ttl {remaining}"
        );

        let used = execute_plan(&db, &plan.plan_id, &expectation(&draft, &library)).unwrap();
        assert!(used.used_at.is_some());
        let again = execute_plan(&db, &plan.plan_id, &expectation(&draft, &library)).unwrap_err();
        assert!(matches!(again, PlanError::Used(_)));
    }

    #[test]
    fn tampered_parameters_targets_and_permissions_are_mismatches() {
        let db = db();
        let library = db.meta_get("library_id").unwrap().unwrap();
        let draft = draft(&library);
        let plan = create_plan(&db, &draft).unwrap();

        let mut changed = expectation(&draft, &library);
        changed.params = serde_json::json!({ "file_ids": [1] });
        assert!(matches!(
            execute_plan(&db, &plan.plan_id, &changed),
            Err(PlanError::Mismatch(_, _))
        ));

        let mut changed = expectation(&draft, &library);
        changed.operation = "move".into();
        assert!(matches!(
            execute_plan(&db, &plan.plan_id, &changed),
            Err(PlanError::Mismatch(_, _))
        ));

        let mut changed = expectation(&draft, &library);
        changed.target_root_ids = vec!["root-b".into()];
        assert!(matches!(
            execute_plan(&db, &plan.plan_id, &changed),
            Err(PlanError::Mismatch(_, _))
        ));

        let mut changed = expectation(&draft, &library);
        changed.required_permissions = vec!["trash".into(), "move".into()];
        assert!(matches!(
            execute_plan(&db, &plan.plan_id, &changed),
            Err(PlanError::Mismatch(_, _))
        ));

        // The plan is still unused after failed validations.
        assert!(get_plan(&db, &plan.plan_id)
            .unwrap()
            .unwrap()
            .used_at
            .is_none());
    }

    #[test]
    fn changed_or_missing_targets_are_stale_and_expired_plans_are_rejected() {
        let db = db();
        let library = db.meta_get("library_id").unwrap().unwrap();
        let draft = draft(&library);
        let plan = create_plan(&db, &draft).unwrap();

        let mut changed = expectation(&draft, &library);
        changed.items[0].size_bytes = Some(11);
        assert!(matches!(
            execute_plan(&db, &plan.plan_id, &changed),
            Err(PlanError::Stale(_, _))
        ));

        let mut changed = expectation(&draft, &library);
        changed.items.pop();
        assert!(matches!(
            execute_plan(&db, &plan.plan_id, &changed),
            Err(PlanError::Stale(_, _))
        ));

        db.connection()
            .execute(
                "UPDATE operation_plans SET expires_at = 1 WHERE plan_id = ?1",
                params![plan.plan_id],
            )
            .unwrap();
        assert!(matches!(
            execute_plan(&db, &plan.plan_id, &expectation(&draft, &library)),
            Err(PlanError::Expired(_))
        ));
        assert!(matches!(
            execute_plan(&db, "plan_missing", &expectation(&draft, &library)),
            Err(PlanError::NotFound(_))
        ));
    }
}
