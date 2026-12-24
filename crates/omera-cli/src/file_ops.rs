//! M4 folder registration, scanning, import, move, trash and stack-draft cull.
//!
//! Destructive commands (`import`, `move`, `trash`, `cull`) resolve their
//! target set once through a persisted dry-run plan and re-validate every
//! bound attribute and target state before mutating. File mutations take the
//! shared file-operation lock, reconcile the operation journal, and report
//! per-item outcomes.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use omera_domain::{Folder, ImageFile, TransformCollisionPolicy, TransformSpec};
use omera_scan::file_operations::{
    self, FileOperationItemStatus, FileOperationPlan, FileOperationReport, Operation,
};
use omera_storage::mutation::begin_file_mutation_with_data_dir;
use omera_storage::plans::PlanItem;
use omera_storage::Database;
use serde_json::{json, Value};

use crate::args::{
    AddFolderArgs, Command, CullArgs, GlobalOptions, ImportArgs, MoveArgs, ScanArgs, TrashArgs,
};
use crate::error::CliError;
use crate::jobs as cli_jobs;
use crate::library::{resolve, ResolvedLibrary};
use crate::plans as plan_tools;

pub fn execute(global: &GlobalOptions, command: &Command) -> Result<Value, CliError> {
    if global.read_only {
        return Err(CliError::refused(
            "read_only",
            "file-mutating commands are refused with --read-only",
        ));
    }
    match command {
        Command::FoldersAdd(args) => folders_add(global, args),
        Command::Scan(args) => scan(global, args),
        Command::Import(args) => import(global, args),
        Command::Move(args) => move_files(global, args),
        Command::Trash(args) => trash_files(global, args),
        Command::Cull(args) => cull(global, args),
        _ => Err(CliError::usage("not a file-operation command")),
    }
}

fn open_for_write(global: &GlobalOptions) -> Result<(ResolvedLibrary, Database), CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    resolved.check_library_name(&db)?;
    Ok((resolved, db))
}

fn canonicalize_existing_dir(path: &str) -> Result<String, CliError> {
    let metadata = std::fs::metadata(path).map_err(|error| {
        CliError::domain("invalid_path", format!("cannot access path: {error}"))
    })?;
    if !metadata.is_dir() {
        return Err(CliError::domain("invalid_path", "path is not a directory"));
    }
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
    let text = canonical.to_string_lossy();
    let stripped = text.strip_prefix(r"\\?\").unwrap_or(&text);
    Ok(stripped.to_string())
}

fn folders_add(global: &GlobalOptions, args: &AddFolderArgs) -> Result<Value, CliError> {
    let (resolved, db) = open_for_write(global)?;
    let _lock =
        begin_file_mutation_with_data_dir(&db, "add-folder", Some(resolved.data_dir.as_path()))?;
    if args.mode == "managed" {
        std::fs::create_dir_all(&args.path).map_err(|error| {
            CliError::domain(
                "io_error",
                format!("failed to create managed folder directory: {error}"),
            )
        })?;
    }
    let canonical = canonicalize_existing_dir(&args.path)?;
    if db.find_folder_by_path(&canonical)?.is_some() {
        return Err(CliError::conflict(
            "already_exists",
            format!("folder '{}' is already added", canonical),
        ));
    }
    let source = match args.source.as_deref() {
        Some(value) if !value.trim().is_empty() => Some(canonicalize_existing_dir(value)?),
        _ => None,
    };
    let folder = db.add_folder_with_mode(
        &canonical,
        &args.mode,
        source.as_deref(),
        args.ingest_action.as_deref(),
        args.grace_period_hours,
        args.auto_harvest,
    )?;
    let root_id = plan_tools::root_id_for_folder(&db, folder.id)?;
    Ok(json!({
        "folder": folder,
        "root_id": root_id,
        "mode": args.mode,
    }))
}

fn scan(global: &GlobalOptions, args: &ScanArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let folder_ids = cli_jobs::resolve_scan_folders(&db, args.folder_id)?;
    drop(db);
    cli_jobs::submit_job(
        global,
        "scan",
        json!({ "folder_ids": folder_ids }),
        args.detach,
    )
}

fn require_folder(db: &Database, folder_id: i64) -> Result<Folder, CliError> {
    db.list_folders()?
        .into_iter()
        .find(|folder| folder.id == folder_id)
        .ok_or_else(|| {
            CliError::not_found("folder_not_found", format!("no folder with id {folder_id}"))
        })
}

fn require_managed_folder(db: &Database, folder_id: i64) -> Result<Folder, CliError> {
    let folder = require_folder(db, folder_id)?;
    if folder.folder_type != "managed" {
        return Err(CliError::domain(
            "invalid_destination",
            format!(
                "folder {folder_id} is not a managed vault folder (mode '{}')",
                folder.folder_type
            ),
        ));
    }
    if !Path::new(&folder.path).is_dir() {
        return Err(CliError::domain(
            "invalid_destination",
            format!(
                "managed destination directory does not exist: {}",
                folder.path
            ),
        ));
    }
    Ok(folder)
}

fn require_move_destination(db: &Database, folder_id: i64) -> Result<Folder, CliError> {
    let folder = require_folder(db, folder_id)?;
    if folder.folder_type == "link" {
        return Err(CliError::domain(
            "invalid_destination",
            "Destination folder cannot be an external linked folder; linked folders are read-only",
        ));
    }
    Ok(folder)
}

pub(crate) fn observed_plan_item(file: &ImageFile) -> PlanItem {
    let metadata = std::fs::metadata(&file.path)
        .ok()
        .filter(|meta| meta.is_file());
    PlanItem {
        file_id: file.id,
        path: file.path.clone(),
        size_bytes: metadata.as_ref().map(|meta| meta.len()),
        modified_at: metadata
            .as_ref()
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs() as i64),
        content_sha256: file.content_hash.clone(),
    }
}

pub(crate) fn load_files(db: &Database, ids: &[i64]) -> Result<Vec<ImageFile>, CliError> {
    let mut files = Vec::with_capacity(ids.len());
    for id in ids {
        let file = db.get_file_by_id(*id)?.ok_or_else(|| {
            CliError::not_found("file_not_found", format!("no file with id {id}"))
        })?;
        files.push(file);
    }
    Ok(files)
}

/// Current state for plan execution. A target that disappeared from the
/// database yields a placeholder that cannot match its planned snapshot, so
/// plan validation reports it as stale instead of a generic not-found.
fn current_plan_items(db: &Database, ids: &[i64]) -> Result<Vec<PlanItem>, CliError> {
    let mut items = Vec::with_capacity(ids.len());
    for id in ids {
        match db.get_file_by_id(*id)? {
            Some(file) => items.push(observed_plan_item(&file)),
            None => items.push(PlanItem {
                file_id: Some(*id),
                path: String::new(),
                size_bytes: None,
                modified_at: None,
                content_sha256: None,
            }),
        }
    }
    Ok(items)
}

fn id_by_path(files: &[ImageFile]) -> HashMap<String, i64> {
    files
        .iter()
        .filter_map(|file| file.id.map(|id| (file.path.clone(), id)))
        .collect()
}

fn dry_run_json(
    operation: &str,
    plan: Value,
    target_folder_id: Option<i64>,
    preview: &FileOperationPlan,
    ids: &HashMap<String, i64>,
) -> Value {
    let plan_id = plan.get("plan_id").cloned().unwrap_or(Value::Null);
    let items: Vec<Value> = preview
        .items
        .iter()
        .map(|item| {
            let mut value = serde_json::to_value(item).unwrap_or(Value::Null);
            if let Some(object) = value.as_object_mut() {
                object.insert(
                    "file_id".into(),
                    ids.get(&item.path)
                        .map(|id| json!(id))
                        .unwrap_or(Value::Null),
                );
            }
            value
        })
        .collect();
    json!({
        "dry_run": true,
        "operation": operation,
        "plan_id": plan_id,
        "plan": plan,
        "target_folder_id": target_folder_id,
        "matched": preview.items.len(),
        "allowed": preview.allowed_count,
        "blocked": preview.blocked_count,
        "changed": 0,
        "expires_in_seconds": plan_tools::PLAN_TTL,
        "items": items,
    })
}

fn execution_json(
    operation: &str,
    plan_id: &str,
    report: &FileOperationReport,
    ids: &HashMap<String, i64>,
) -> Value {
    let items: Vec<Value> = report
        .items
        .iter()
        .map(|item| {
            json!({
                "file_id": ids.get(&item.path).copied(),
                "path": item.path,
                "ok": item.status == FileOperationItemStatus::Succeeded,
                "status": item.status,
                "reason": item.reason,
                "error": item.error,
            })
        })
        .collect();
    json!({
        "dry_run": false,
        "operation": operation,
        "plan_id": plan_id,
        "target_folder_id": report.target_folder_id,
        "matched": report.items.len(),
        "succeeded": report.succeeded_count,
        "failed": report.failed_count,
        "changed": report.succeeded_count,
        "items": items,
        "recovery_journal": report.recovery_journal,
    })
}

fn file_operation_error(error: String) -> CliError {
    CliError::domain("file_operation_error", error)
}

fn import_params(args: &ImportArgs) -> Result<Value, CliError> {
    let transform = match &args.transform_spec {
        Some(spec) => serde_json::to_value(spec)
            .map_err(|error| CliError::domain("serialization_error", error.to_string()))?,
        None => Value::Null,
    };
    Ok(json!({
        "folder_id": args.folder_id,
        "move": args.move_files,
        "transform_spec": transform,
    }))
}

fn import_required_permissions(args: &ImportArgs) -> Vec<&'static str> {
    if args.move_files {
        vec!["ingest", "move"]
    } else {
        vec!["ingest"]
    }
}

fn import_preview_items(args: &ImportArgs, folder: &Folder) -> Vec<Value> {
    args.paths
        .iter()
        .map(|path| {
            let source = Path::new(path);
            let metadata = std::fs::metadata(source).ok().filter(|meta| meta.is_file());
            let destination = source.file_name().map(|name| {
                Path::new(&folder.path)
                    .join(name)
                    .to_string_lossy()
                    .to_string()
            });
            json!({
                "path": path,
                "is_file": metadata.is_some(),
                "size_bytes": metadata.as_ref().map(|meta| meta.len()),
                "modified_at": metadata
                    .as_ref()
                    .and_then(|meta| meta.modified().ok())
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|duration| duration.as_secs() as i64),
                "destination": destination,
            })
        })
        .collect()
}

fn import(global: &GlobalOptions, args: &ImportArgs) -> Result<Value, CliError> {
    let (resolved, db) = open_for_write(global)?;
    let folder = require_managed_folder(&db, args.folder_id)?;
    let roots: Vec<String> = plan_tools::root_id_for_folder(&db, folder.id)?
        .into_iter()
        .collect();
    let params = import_params(args)?;
    let required = import_required_permissions(args);
    let target_dir = Some(folder.path.clone());
    let items: Vec<PlanItem> = args
        .paths
        .iter()
        .map(|path| plan_tools::path_item(Path::new(path)))
        .collect();

    let Some(plan_id) = args.plan_id.as_deref() else {
        let plan = plan_tools::create(&db, "import", roots, target_dir, &params, &required, items)?;
        let preview = import_preview_items(args, &folder);
        return Ok(json!({
            "dry_run": true,
            "operation": "import",
            "plan_id": plan.get("plan_id").cloned().unwrap_or(Value::Null),
            "plan": plan,
            "target_folder_id": folder.id,
            "target_dir": folder.path,
            "move": args.move_files,
            "matched": preview.len(),
            "changed": 0,
            "expires_in_seconds": plan_tools::PLAN_TTL,
            "items": preview,
        }));
    };

    let _lock =
        begin_file_mutation_with_data_dir(&db, "import", Some(resolved.data_dir.as_path()))?;
    let current_items: Vec<PlanItem> = args
        .paths
        .iter()
        .map(|path| plan_tools::path_item(Path::new(path)))
        .collect();
    let expectation = plan_tools::expectation(
        &db,
        "import",
        roots,
        target_dir,
        &params,
        &required,
        current_items,
    );
    let plan = plan_tools::claim(&db, plan_id, &expectation)?;

    let mut items = Vec::with_capacity(args.paths.len());
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut skipped = 0usize;
    for source in &args.paths {
        let outcome = import_one(
            &db,
            &folder,
            source,
            args.transform_spec.as_ref(),
            args.move_files,
        );
        match outcome["status"].as_str() {
            Some("succeeded") => succeeded += 1,
            Some("skipped") => skipped += 1,
            _ => failed += 1,
        }
        items.push(outcome);
    }
    Ok(json!({
        "dry_run": false,
        "operation": "import",
        "plan_id": plan.plan_id,
        "target_folder_id": folder.id,
        "target_dir": folder.path,
        "move": args.move_files,
        "matched": items.len(),
        "succeeded": succeeded,
        "failed": failed,
        "skipped": skipped,
        "changed": succeeded,
        "items": items,
    }))
}

fn import_one(
    db: &Database,
    folder: &Folder,
    source: &str,
    spec: Option<&TransformSpec>,
    move_source: bool,
) -> Value {
    let imported = omera_scan::import_files_to_managed_folder_locked(
        db,
        std::slice::from_ref(&source.to_string()),
        folder.id,
        spec,
    );
    let ids = match imported {
        Ok(ids) => ids,
        Err(error) => {
            return json!({
                "path": source,
                "imported_file_id": Value::Null,
                "output_path": Value::Null,
                "ok": false,
                "status": "failed",
                "reason": Value::Null,
                "error": error,
                "source_moved": false,
            })
        }
    };
    let Some(imported_id) = ids.first().copied() else {
        let was_skipped =
            spec.is_some_and(|spec| spec.collision_policy == TransformCollisionPolicy::Skip);
        return json!({
            "path": source,
            "imported_file_id": Value::Null,
            "output_path": Value::Null,
            "ok": was_skipped,
            "status": if was_skipped { "skipped" } else { "failed" },
            "reason": if was_skipped { json!("destination_exists_skipped") } else { Value::Null },
            "error": if was_skipped {
                Value::Null
            } else {
                json!("import did not return a file id")
            },
            "source_moved": false,
        });
    };
    let output_path = db
        .get_file_by_id(imported_id)
        .ok()
        .flatten()
        .map(|file| file.path);
    let destination_verified = output_path
        .as_deref()
        .is_some_and(|path| Path::new(path).is_file());
    let mut error: Option<String> = None;
    if !destination_verified {
        error = Some("imported file is missing at its destination path".to_string());
    }
    let mut source_moved = false;
    if error.is_none() && move_source && destination_verified {
        // Move-import publishes the managed copy first and then moves the
        // source to the OS trash, so a failed import never loses the source.
        match trash::delete_all(&[PathBuf::from(source)]) {
            Ok(()) => source_moved = true,
            Err(error_value) => {
                error = Some(format!(
                    "imported, but moving the source to the OS trash failed: {error_value}"
                ));
            }
        }
    }
    let ok = error.is_none();
    json!({
        "path": source,
        "imported_file_id": imported_id,
        "output_path": output_path,
        "ok": ok,
        "status": if ok { "succeeded" } else { "failed" },
        "reason": Value::Null,
        "error": error,
        "source_moved": source_moved,
    })
}

fn move_files(global: &GlobalOptions, args: &MoveArgs) -> Result<Value, CliError> {
    let (resolved, db) = open_for_write(global)?;
    let destination = require_move_destination(&db, args.to)?;
    let files = load_files(&db, &args.ids)?;
    let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
    let roots = plan_tools::root_ids_for_files(&db, &args.ids)?;
    let params = json!({
        "file_ids": args.ids,
        "destination_folder_id": args.to,
    });
    let required = ["move"];
    let target_dir = Some(destination.path.clone());

    let Some(plan_id) = args.plan_id.as_deref() else {
        let items: Vec<PlanItem> = files.iter().map(observed_plan_item).collect();
        let preview =
            file_operations::plan_with_database(&db, &paths, Some(destination.id), Operation::Move)
                .map_err(file_operation_error)?;
        let plan = plan_tools::create(&db, "move", roots, target_dir, &params, &required, items)?;
        let ids = id_by_path(&files);
        return Ok(dry_run_json(
            "move",
            plan,
            Some(destination.id),
            &preview,
            &ids,
        ));
    };

    let _lock = begin_file_mutation_with_data_dir(&db, "move", Some(resolved.data_dir.as_path()))?;
    let current_items = current_plan_items(&db, &args.ids)?;
    let expectation = plan_tools::expectation(
        &db,
        "move",
        roots,
        target_dir,
        &params,
        &required,
        current_items,
    );
    let plan = plan_tools::claim(&db, plan_id, &expectation)?;
    let current_files = load_files(&db, &args.ids)?;
    let current_paths: Vec<String> = current_files.iter().map(|file| file.path.clone()).collect();
    let report = file_operations::execute_with_database(
        &db,
        &current_paths,
        Some(destination.id),
        Operation::Move,
    )
    .map_err(file_operation_error)?;
    Ok(execution_json(
        "move",
        &plan.plan_id,
        &report,
        &id_by_path(&current_files),
    ))
}

fn trash_files(global: &GlobalOptions, args: &TrashArgs) -> Result<Value, CliError> {
    let (resolved, db) = open_for_write(global)?;
    let files = load_files(&db, &args.ids)?;
    let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
    let roots = plan_tools::root_ids_for_files(&db, &args.ids)?;
    let params = json!({ "file_ids": args.ids });
    let required = ["trash"];

    let Some(plan_id) = args.plan_id.as_deref() else {
        let items: Vec<PlanItem> = files.iter().map(observed_plan_item).collect();
        let preview = file_operations::plan_with_database(&db, &paths, None, Operation::Trash)
            .map_err(file_operation_error)?;
        let plan = plan_tools::create(&db, "trash", roots, None, &params, &required, items)?;
        let ids = id_by_path(&files);
        return Ok(dry_run_json("trash", plan, None, &preview, &ids));
    };

    let _lock = begin_file_mutation_with_data_dir(&db, "trash", Some(resolved.data_dir.as_path()))?;
    let current_items = current_plan_items(&db, &args.ids)?;
    let expectation =
        plan_tools::expectation(&db, "trash", roots, None, &params, &required, current_items);
    let plan = plan_tools::claim(&db, plan_id, &expectation)?;
    let current_files = load_files(&db, &args.ids)?;
    let current_paths: Vec<String> = current_files.iter().map(|file| file.path.clone()).collect();
    let report =
        file_operations::execute_with_database(&db, &current_paths, None, Operation::Trash)
            .map_err(file_operation_error)?;
    Ok(execution_json(
        "trash",
        &plan.plan_id,
        &report,
        &id_by_path(&current_files),
    ))
}

fn cull_candidate_items(
    db: &Database,
    candidate_ids: &[i64],
    allow_missing: bool,
) -> Result<Vec<PlanItem>, CliError> {
    let mut items = Vec::with_capacity(candidate_ids.len());
    for id in candidate_ids {
        match db.get_file_by_id(*id)? {
            Some(file) => items.push(observed_plan_item(&file)),
            None if allow_missing => items.push(PlanItem {
                file_id: Some(*id),
                path: String::new(),
                size_bytes: None,
                modified_at: None,
                content_sha256: None,
            }),
            None => {
                return Err(CliError::not_found(
                    "file_not_found",
                    format!("no file with id {id}"),
                ))
            }
        }
    }
    Ok(items)
}

fn cull(global: &GlobalOptions, args: &CullArgs) -> Result<Value, CliError> {
    let (resolved, db) = open_for_write(global)?;
    let candidate_ids = db.get_stack_cull_candidate_ids(&args.stack_id, args.min_rating)?;
    let params = json!({
        "stack_id": args.stack_id,
        "min_rating": args.min_rating,
    });
    let required = ["trash"];

    let Some(plan_id) = args.plan_id.as_deref() else {
        let items = cull_candidate_items(&db, &candidate_ids, false)?;
        let files = load_files(&db, &candidate_ids)?;
        let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
        let roots = plan_tools::root_ids_for_files(&db, &candidate_ids)?;
        let preview = file_operations::plan_with_database(&db, &paths, None, Operation::Trash)
            .map_err(file_operation_error)?;
        let plan = plan_tools::create(&db, "cull", roots, None, &params, &required, items)?;
        let ids = id_by_path(&files);
        let mut output = dry_run_json("cull", plan, None, &preview, &ids);
        if let Some(object) = output.as_object_mut() {
            object.insert("stack_id".into(), json!(args.stack_id));
            object.insert("min_rating".into(), json!(args.min_rating));
        }
        return Ok(output);
    };

    let _lock = begin_file_mutation_with_data_dir(&db, "cull", Some(resolved.data_dir.as_path()))?;
    let current_ids = db.get_stack_cull_candidate_ids(&args.stack_id, args.min_rating)?;
    let current_items = cull_candidate_items(&db, &current_ids, true)?;
    let roots = root_ids_lenient(&db, &current_ids)?;
    let expectation =
        plan_tools::expectation(&db, "cull", roots, None, &params, &required, current_items);
    let plan = plan_tools::claim(&db, plan_id, &expectation)?;
    let report = file_operations::execute_stack_cull_locked(&db, &args.stack_id, args.min_rating)
        .map_err(file_operation_error)?;
    let items: Vec<Value> = report
        .items
        .iter()
        .map(|item| {
            json!({
                "file_id": item.file_id,
                "path": item.path,
                "ok": item.ok,
                "status": if item.ok { "succeeded" } else { "failed" },
                "reason": item.reason,
                "error": item.error,
            })
        })
        .collect();
    Ok(json!({
        "dry_run": false,
        "operation": "cull",
        "plan_id": plan.plan_id,
        "stack_id": args.stack_id,
        "min_rating": args.min_rating,
        "matched": report.matched,
        "succeeded": report.succeeded_count,
        "failed": report.failed_count,
        "changed": report.succeeded_count,
        "items": items,
    }))
}

fn root_ids_lenient(db: &Database, ids: &[i64]) -> Result<Vec<String>, CliError> {
    let roots = db.folder_root_ids()?;
    let mut root_ids = HashSet::new();
    for id in ids {
        if let Some(file) = db.get_file_by_id(*id)? {
            if let Some(root) = file.folder_id.and_then(|folder| roots.get(&folder)) {
                root_ids.insert(root.clone());
            }
        }
    }
    let mut sorted: Vec<String> = root_ids.into_iter().collect();
    sorted.sort();
    Ok(sorted)
}
