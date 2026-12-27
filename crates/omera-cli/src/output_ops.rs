//! M4 batch transform, export, estimate and asset manifest commands plus the
//! persisted transform/export job runners.
//!
//! Transform and export reuse `omera_scan` processing rules (`transform_file_staged`
//! and `process_single_image`) and write only to the explicit `--out` directory;
//! source originals are never modified. Existing destination files are never
//! overwritten without `--overwrite` plus a persisted conflict plan.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use omera_domain::{
    ExportFormat, ExportOptions, ExportSidecar, ImageFile, MetadataPrivacyMode,
    TransformCollisionPolicy, TransformFormat, TransformSpec,
};
use omera_storage::jobs::{self as storage_jobs, JobRecord};
use omera_storage::plans::{PlanItem, PlanRecord};
use omera_storage::Database;
use serde::Serialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::args::{
    Command, EstimateExportArgs, ExportArgs, ExportManifestArgs, GlobalOptions, TransformArgs,
    MAX_MANIFEST_IDS,
};
use crate::commands;
use crate::error::CliError;
use crate::file_ops::{load_files, observed_plan_item};
use crate::jobs as cli_jobs;
use crate::library::{library_id as library_identifier, resolve};
use crate::plans as plan_tools;

#[derive(Debug, Clone, Copy)]
pub enum RunMode {
    Inline,
    Detached,
    Wait(u64),
}

pub enum OutputJobOutcome {
    Succeeded(Value),
    Cancelled(Value),
}

pub fn execute(global: &GlobalOptions, command: &Command) -> Result<Value, CliError> {
    match command {
        Command::Transform(args) => {
            if global.read_only {
                return Err(CliError::refused(
                    "read_only",
                    "transform is refused with --read-only",
                ));
            }
            let mode = if args.detach {
                RunMode::Detached
            } else {
                RunMode::Inline
            };
            run_transform(global, args, mode)
        }
        Command::Export(args) => {
            if global.read_only {
                return Err(CliError::refused(
                    "read_only",
                    "export is refused with --read-only",
                ));
            }
            let mode = if args.detach {
                RunMode::Detached
            } else {
                RunMode::Inline
            };
            run_export(global, args, mode)
        }
        Command::EstimateExport(args) => run_estimate_export(global, args),
        Command::ExportManifest(args) => {
            if global.read_only {
                return Err(CliError::refused(
                    "read_only",
                    "export-manifest is refused with --read-only",
                ));
            }
            run_export_manifest(global, args)
        }
        _ => Err(CliError::usage("not a transform/export command")),
    }
}

fn absolute_out(path: &Path) -> Result<PathBuf, CliError> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .map_err(|error| CliError::domain("io_error", error.to_string()))
    }
}

fn validate_out_dir(out: &Path) -> Result<(), CliError> {
    if out.exists() && !out.is_dir() {
        return Err(CliError::domain(
            "invalid_destination",
            format!("--out '{}' is not a directory", out.display()),
        ));
    }
    Ok(())
}

fn same_path(left: &Path, right: &Path) -> bool {
    let left = fs::canonicalize(left).unwrap_or_else(|_| left.to_path_buf());
    let right = fs::canonicalize(right).unwrap_or_else(|_| right.to_path_buf());
    if cfg!(windows) {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    } else {
        left == right
    }
}

fn overlaps_source(candidate: &Path, files: &[ImageFile]) -> bool {
    files
        .iter()
        .any(|file| same_path(candidate, Path::new(&file.path)))
}

fn register_name(candidate: &str, used: &mut HashSet<String>) -> String {
    let path = Path::new(candidate);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("file")
        .to_string();
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_string();
    let mut name = candidate.to_string();
    let mut counter = 1usize;
    while used.contains(&name.to_ascii_lowercase()) {
        name = if extension.is_empty() {
            format!("{stem}_{counter}")
        } else {
            format!("{stem}_{counter}.{extension}")
        };
        counter += 1;
    }
    used.insert(name.to_ascii_lowercase());
    name
}

fn transform_filename(
    file: &ImageFile,
    spec: &TransformSpec,
    used: &mut HashSet<String>,
) -> String {
    let stem = Path::new(&file.path)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("image");
    let extension = omera_scan::resolve_extension(Path::new(&file.path), spec.format);
    let candidate = if extension.is_empty() {
        stem.to_string()
    } else {
        format!("{stem}.{extension}")
    };
    register_name(&candidate, used)
}

fn export_target_ext(format: ExportFormat, source_path: &str) -> String {
    match format {
        ExportFormat::Original => Path::new(source_path)
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("png")
            .to_ascii_lowercase(),
        ExportFormat::Webp => "webp".to_string(),
        ExportFormat::Jpeg => "jpg".to_string(),
        ExportFormat::Png => "png".to_string(),
        ExportFormat::Avif => "avif".to_string(),
    }
}

fn export_filename(
    file: &ImageFile,
    options: &ExportOptions,
    index: usize,
    used: &mut HashSet<String>,
) -> String {
    let extension = export_target_ext(options.format, &file.path);
    let candidate =
        omera_scan::format_export_filename(&options.filename_template, file, &extension, index);
    register_name(&candidate, used)
}

fn potential_sidecar_extension(options: &ExportOptions) -> Option<&'static str> {
    match options.sidecar {
        ExportSidecar::None => None,
        ExportSidecar::TextPrompt => {
            if options.privacy == MetadataPrivacyMode::KeepAll {
                Some("txt")
            } else {
                None
            }
        }
        ExportSidecar::JsonMetadata => {
            if options.privacy == MetadataPrivacyMode::StripAll {
                None
            } else {
                Some("json")
            }
        }
    }
}

fn sidecar_path_for(image_destination: &Path, extension: &str) -> PathBuf {
    let parent = image_destination.parent().unwrap_or_else(|| Path::new("."));
    let stem = image_destination
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("image");
    parent.join(format!("{stem}.{extension}"))
}

fn transform_spec(args: &TransformArgs) -> TransformSpec {
    TransformSpec {
        format: args.format,
        quality: args.quality,
        max_edge: args.max_edge,
        scale_percent: args.scale_percent,
        align_multiple: args.align_multiple,
        target_size_kb: args.target_size_kb,
        metadata_policy: args.metadata_policy,
        collision_policy: TransformCollisionPolicy::Rename,
    }
}

fn export_options(args: &ExportArgs, out: &str) -> ExportOptions {
    ExportOptions {
        file_ids: args.ids.clone(),
        format: args.format,
        quality: args.quality,
        privacy: args.privacy,
        sidecar: args.sidecar,
        filename_template: args.filename_template.clone(),
        destination_path: out.to_string(),
        as_zip: false,
        max_edge: args.max_edge,
        export_html_showcase: false,
        html_title: None,
    }
}

struct Preflight {
    files: Vec<ImageFile>,
    out_str: String,
    roots: Vec<String>,
    source_items: Vec<PlanItem>,
    conflict_paths: Vec<String>,
    conflict_items: Vec<PlanItem>,
    preview_items: Vec<Value>,
    params: Value,
}

impl Preflight {
    fn all_items(&self) -> Vec<PlanItem> {
        self.source_items
            .iter()
            .chain(self.conflict_items.iter())
            .cloned()
            .collect()
    }
}

fn push_conflict(path: &Path, conflicts: &mut Vec<String>, seen: &mut HashSet<String>) {
    let text = path.to_string_lossy().to_string();
    if seen.insert(text.clone()) {
        conflicts.push(text);
    }
}

fn preflight_transform(
    db: &Database,
    spec: &TransformSpec,
    ids: &[i64],
    out_dir: &Path,
    out_str: &str,
    overwrite: bool,
) -> Result<Preflight, CliError> {
    let files = load_files(db, ids)?;
    let roots = plan_tools::root_ids_for_files(db, ids)?;
    let mut used = HashSet::new();
    let mut conflicts = Vec::new();
    let mut conflict_seen = HashSet::new();
    let mut preview_items = Vec::new();
    for file in &files {
        let id = file.id.unwrap_or_default();
        let filename = transform_filename(file, spec, &mut used);
        let destination = out_dir.join(&filename);
        if overlaps_source(&destination, &files) {
            return Err(CliError::conflict(
                "destination_overwrites_source",
                format!(
                    "destination '{}' is a source original; choose a different --out",
                    destination.display()
                ),
            ));
        }
        let exists = destination.exists();
        if exists {
            push_conflict(&destination, &mut conflicts, &mut conflict_seen);
        }
        preview_items.push(json!({
            "file_id": id,
            "source_path": file.path,
            "destination": destination.to_string_lossy(),
            "exists": exists,
            "conflict": exists,
        }));
    }
    let source_items: Vec<PlanItem> = files.iter().map(observed_plan_item).collect();
    let conflict_items: Vec<PlanItem> = conflicts
        .iter()
        .map(|path| plan_tools::path_item(Path::new(path)))
        .collect();
    let spec_value = serde_json::to_value(spec)
        .map_err(|error| CliError::domain("serialization_error", error.to_string()))?;
    let params = json!({
        "file_ids": ids,
        "out": out_str,
        "spec": spec_value,
        "overwrite": overwrite,
    });
    Ok(Preflight {
        files,
        out_str: out_str.to_string(),
        roots,
        source_items,
        conflict_paths: conflicts,
        conflict_items,
        preview_items,
        params,
    })
}

fn preflight_export(
    db: &Database,
    options: &ExportOptions,
    ids: &[i64],
    out_dir: &Path,
    out_str: &str,
    overwrite: bool,
) -> Result<Preflight, CliError> {
    let files = load_files(db, ids)?;
    let roots = plan_tools::root_ids_for_files(db, ids)?;
    let sidecar_extension = potential_sidecar_extension(options);
    let mut used = HashSet::new();
    let mut conflicts = Vec::new();
    let mut conflict_seen = HashSet::new();
    let mut preview_items = Vec::new();
    for (index, file) in files.iter().enumerate() {
        let id = file.id.unwrap_or_default();
        let filename = export_filename(file, options, index, &mut used);
        let destination = out_dir.join(&filename);
        if overlaps_source(&destination, &files) {
            return Err(CliError::conflict(
                "destination_overwrites_source",
                format!(
                    "destination '{}' is a source original; choose a different --out",
                    destination.display()
                ),
            ));
        }
        let sidecar = sidecar_extension.map(|extension| sidecar_path_for(&destination, extension));
        if let Some(sidecar) = &sidecar {
            if overlaps_source(sidecar, &files) {
                return Err(CliError::conflict(
                    "destination_overwrites_source",
                    format!(
                        "destination '{}' is a source original; choose a different --out",
                        sidecar.display()
                    ),
                ));
            }
        }
        let exists = destination.exists();
        let sidecar_exists = sidecar.as_ref().is_some_and(|path| path.exists());
        if exists {
            push_conflict(&destination, &mut conflicts, &mut conflict_seen);
        }
        if let Some(sidecar) = &sidecar {
            if sidecar_exists {
                push_conflict(sidecar, &mut conflicts, &mut conflict_seen);
            }
        }
        preview_items.push(json!({
            "file_id": id,
            "source_path": file.path,
            "destination": destination.to_string_lossy(),
            "exists": exists,
            "conflict": exists || sidecar_exists,
            "sidecar_destination": sidecar.map(|path| path.to_string_lossy().to_string()),
            "sidecar_conflict": sidecar_exists,
        }));
    }
    let source_items: Vec<PlanItem> = files.iter().map(observed_plan_item).collect();
    let conflict_items: Vec<PlanItem> = conflicts
        .iter()
        .map(|path| plan_tools::path_item(Path::new(path)))
        .collect();
    let options_value = serde_json::to_value(options)
        .map_err(|error| CliError::domain("serialization_error", error.to_string()))?;
    let params = json!({
        "file_ids": ids,
        "out": out_str,
        "options": options_value,
        "overwrite": overwrite,
    });
    Ok(Preflight {
        files,
        out_str: out_str.to_string(),
        roots,
        source_items,
        conflict_paths: conflicts,
        conflict_items,
        preview_items,
        params,
    })
}

fn dry_run_output(
    operation: &str,
    preflight: &Preflight,
    plan: Value,
    overwrite: bool,
    plan_required: bool,
) -> Value {
    let plan_id = plan.get("plan_id").cloned().unwrap_or(Value::Null);
    json!({
        "dry_run": true,
        "operation": operation,
        "plan_required": plan_required,
        "plan_id": plan_id,
        "plan": plan,
        "out": preflight.out_str,
        "overwrite": overwrite,
        "matched": preflight.files.len(),
        "conflict_count": preflight.conflict_paths.len(),
        "conflicts": preflight.conflict_paths,
        "changed": 0,
        "expires_in_seconds": plan_tools::PLAN_TTL,
        "items": preflight.preview_items,
    })
}

fn destination_exists_error(conflicts: &[String]) -> CliError {
    let preview: Vec<&str> = conflicts.iter().take(3).map(String::as_str).collect();
    let more = conflicts.len().saturating_sub(preview.len());
    let suffix = if more > 0 {
        format!(" (and {more} more)")
    } else {
        String::new()
    };
    CliError::conflict(
        "destination_exists",
        format!(
            "destination file(s) already exist: {}{suffix}; pass --overwrite to request a conflict plan or choose a different --out",
            preview.join(", ")
        ),
    )
}

fn claim_output_plan(
    db: &Database,
    plan_id: &str,
    operation: &str,
    preflight: &Preflight,
) -> Result<PlanRecord, CliError> {
    let expected = plan_tools::expectation(
        db,
        operation,
        preflight.roots.clone(),
        Some(preflight.out_str.clone()),
        &preflight.params,
        &["export"],
        preflight.all_items(),
    );
    plan_tools::claim(db, plan_id, &expected)
}

pub(crate) fn flatten_job_output(mut value: Value) -> Value {
    let result = value.pointer("/job/result").cloned();
    if let Some(Value::Object(result_object)) = result {
        if let Some(object) = value.as_object_mut() {
            for key in [
                "total",
                "succeeded",
                "failed",
                "skipped",
                "canceled",
                "items",
                "tags_added",
                "indexed_count",
                "failed_count",
                "remaining_count",
                "total_count",
                "total_indexed",
                "processed_count",
                "model_id",
                "write",
                "model",
            ] {
                if let Some(field) = result_object.get(key) {
                    object.insert(key.to_string(), field.clone());
                }
            }
        }
    }
    value
}

pub(crate) fn submit_output_job(
    global: &GlobalOptions,
    job_type: &str,
    params: Value,
    mode: RunMode,
) -> Result<Value, CliError> {
    let value = match mode {
        RunMode::Inline => cli_jobs::submit_job(global, job_type, params, false)?,
        RunMode::Detached => cli_jobs::submit_job(global, job_type, params, true)?,
        RunMode::Wait(seconds) => {
            cli_jobs::submit_job_and_wait(global, job_type, params, Some(seconds))?
        }
    };
    Ok(flatten_job_output(value))
}

pub fn run_transform(
    global: &GlobalOptions,
    args: &TransformArgs,
    mode: RunMode,
) -> Result<Value, CliError> {
    if args.format == TransformFormat::Avif {
        return Err(CliError::domain(
            "avif_export_only",
            "AVIF is export-only; transform supports original, png, jpeg or webp",
        ));
    }
    let spec = transform_spec(args);
    let out_dir = absolute_out(&args.out)?;
    validate_out_dir(&out_dir)?;
    let out_str = out_dir.to_string_lossy().to_string();
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;

    let preflight = preflight_transform(&db, &spec, &args.ids, &out_dir, &out_str, args.overwrite)?;

    if let Some(plan_id) = args.plan_id.as_deref() {
        if !preflight.conflict_paths.is_empty() && !args.overwrite {
            return Err(destination_exists_error(&preflight.conflict_paths));
        }
        let plan = claim_output_plan(&db, plan_id, "transform", &preflight)?;
        drop(db);
        let mut value = submit_output_job(global, "transform", preflight.params.clone(), mode)?;
        if let Some(object) = value.as_object_mut() {
            object.insert("plan_id".into(), json!(plan.plan_id));
        }
        return Ok(value);
    }
    if args.dry_run {
        let plan = plan_tools::create(
            &db,
            "transform",
            preflight.roots.clone(),
            Some(preflight.out_str.clone()),
            &preflight.params,
            &["export"],
            preflight.all_items(),
        )?;
        return Ok(dry_run_output(
            "transform",
            &preflight,
            plan,
            args.overwrite,
            false,
        ));
    }
    if !preflight.conflict_paths.is_empty() {
        if !args.overwrite {
            return Err(destination_exists_error(&preflight.conflict_paths));
        }
        let plan = plan_tools::create(
            &db,
            "transform",
            preflight.roots.clone(),
            Some(preflight.out_str.clone()),
            &preflight.params,
            &["export"],
            preflight.all_items(),
        )?;
        return Ok(dry_run_output("transform", &preflight, plan, true, true));
    }
    drop(db);
    submit_output_job(global, "transform", preflight.params.clone(), mode)
}

pub fn run_export(
    global: &GlobalOptions,
    args: &ExportArgs,
    mode: RunMode,
) -> Result<Value, CliError> {
    let out_dir = absolute_out(&args.out)?;
    validate_out_dir(&out_dir)?;
    let out_str = out_dir.to_string_lossy().to_string();
    let options = export_options(args, &out_str);
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;

    let preflight = preflight_export(&db, &options, &args.ids, &out_dir, &out_str, args.overwrite)?;

    if let Some(plan_id) = args.plan_id.as_deref() {
        if !preflight.conflict_paths.is_empty() && !args.overwrite {
            return Err(destination_exists_error(&preflight.conflict_paths));
        }
        let plan = claim_output_plan(&db, plan_id, "export", &preflight)?;
        drop(db);
        let mut value = submit_output_job(global, "export", preflight.params.clone(), mode)?;
        if let Some(object) = value.as_object_mut() {
            object.insert("plan_id".into(), json!(plan.plan_id));
        }
        return Ok(value);
    }
    if args.dry_run {
        let plan = plan_tools::create(
            &db,
            "export",
            preflight.roots.clone(),
            Some(preflight.out_str.clone()),
            &preflight.params,
            &["export"],
            preflight.all_items(),
        )?;
        return Ok(dry_run_output(
            "export",
            &preflight,
            plan,
            args.overwrite,
            false,
        ));
    }
    if !preflight.conflict_paths.is_empty() {
        if !args.overwrite {
            return Err(destination_exists_error(&preflight.conflict_paths));
        }
        let plan = plan_tools::create(
            &db,
            "export",
            preflight.roots.clone(),
            Some(preflight.out_str.clone()),
            &preflight.params,
            &["export"],
            preflight.all_items(),
        )?;
        return Ok(dry_run_output("export", &preflight, plan, true, true));
    }
    drop(db);
    submit_output_job(global, "export", preflight.params.clone(), mode)
}

fn run_estimate_export(
    global: &GlobalOptions,
    args: &EstimateExportArgs,
) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let files = load_files(&db, &args.ids)?;
    let options = ExportOptions {
        file_ids: args.ids.clone(),
        format: args.format,
        quality: args.quality,
        privacy: args.privacy,
        sidecar: args.sidecar,
        filename_template: args.filename_template.clone(),
        destination_path: String::new(),
        as_zip: false,
        max_edge: args.max_edge,
        export_html_showcase: false,
        html_title: None,
    };
    let mut estimates = Vec::with_capacity(files.len());
    let mut total_original = 0u64;
    let mut total_estimated = 0u64;
    for file in &files {
        let estimate = omera_scan::estimate_export_single_image(file, &options)
            .map_err(|error| CliError::domain("export_estimate_failed", error))?;
        total_original += estimate.original_bytes;
        total_estimated += estimate.estimated_bytes;
        let mut value = serde_json::to_value(&estimate)
            .map_err(|error| CliError::domain("serialization_error", error.to_string()))?;
        if let Some(object) = value.as_object_mut() {
            object.insert("file_id".into(), json!(file.id));
            object.insert("path".into(), json!(file.path));
        }
        estimates.push(value);
    }
    let savings_percent = if total_original > 0 {
        ((total_original as f64 - total_estimated as f64) / total_original as f64) * 100.0
    } else {
        0.0
    };
    Ok(json!({
        "estimates": estimates,
        "total_original_bytes": total_original,
        "total_estimated_bytes": total_estimated,
        "savings_percent": savings_percent,
    }))
}

#[derive(Debug, Serialize)]
struct ManifestAsset {
    file_id: i64,
    asset_id: Option<String>,
    library_id: String,
    root_id: Option<String>,
    relative_path: Option<String>,
    content_sha256: Option<String>,
    availability: String,
    storage_backend: &'static str,
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<commands::VersionDto>,
}

fn csv_escape(value: &str) -> String {
    if value.contains(',') || value.contains('"') || value.contains('\n') || value.contains('\r') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn manifest_csv(assets: &[ManifestAsset]) -> String {
    let mut output =
        String::from("file_id,asset_id,library_id,root_id,relative_path,content_sha256,availability,storage_backend,path\n");
    for asset in assets {
        let fields = [
            asset.file_id.to_string(),
            asset.asset_id.clone().unwrap_or_default(),
            asset.library_id.clone(),
            asset.root_id.clone().unwrap_or_default(),
            asset.relative_path.clone().unwrap_or_default(),
            asset.content_sha256.clone().unwrap_or_default(),
            asset.availability.clone(),
            asset.storage_backend.to_string(),
            asset.path.clone(),
        ];
        let row: Vec<String> = fields.iter().map(|field| csv_escape(field)).collect();
        output.push_str(&row.join(","));
        output.push('\n');
    }
    output
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_path_for(destination: &Path) -> PathBuf {
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    let name = destination
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("output");
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    parent.join(format!(
        ".omera-tmp-{}-{}-{}",
        std::process::id(),
        counter,
        name
    ))
}

fn write_file_replacing(
    destination: &Path,
    bytes: &[u8],
    allow_overwrite: bool,
) -> Result<(), String> {
    if destination.exists() {
        if destination.is_dir() {
            return Err(format!(
                "destination '{}' is a directory",
                destination.display()
            ));
        }
        if !allow_overwrite {
            return Err("destination_exists".to_string());
        }
    }
    let parent = destination
        .parent()
        .ok_or_else(|| "output path has no parent directory".to_string())?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let temporary = temp_path_for(destination);
    fs::write(&temporary, bytes).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        error.to_string()
    })?;
    if destination.exists() {
        if let Err(error) = fs::remove_file(destination) {
            let _ = fs::remove_file(&temporary);
            return Err(format!(
                "failed to replace existing destination '{}': {error}",
                destination.display()
            ));
        }
    }
    match fs::rename(&temporary, destination) {
        Ok(()) => Ok(()),
        Err(_) => {
            let result = fs::copy(&temporary, destination)
                .map(|_| ())
                .map_err(|error| error.to_string());
            let _ = fs::remove_file(&temporary);
            result
        }
    }
}

fn persist_staged(staged: &Path, destination: &Path, allow_overwrite: bool) -> Result<(), String> {
    if destination.exists() {
        if destination.is_dir() {
            return Err(format!(
                "destination '{}' is a directory",
                destination.display()
            ));
        }
        if !allow_overwrite {
            return Err("destination_exists".to_string());
        }
        if let Err(error) = fs::remove_file(destination) {
            let _ = fs::remove_file(staged);
            return Err(format!(
                "failed to replace existing destination '{}': {error}",
                destination.display()
            ));
        }
    }
    match fs::rename(staged, destination) {
        Ok(()) => Ok(()),
        Err(_) => {
            if let Err(error) = fs::copy(staged, destination) {
                let _ = fs::remove_file(staged);
                return Err(format!("failed to publish output: {error}"));
            }
            let _ = fs::remove_file(staged);
            Ok(())
        }
    }
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|error| error.to_string())?;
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

fn verify_completed_entry(entry: &Value) -> bool {
    let Some(path) = entry.get("output_path").and_then(Value::as_str) else {
        return false;
    };
    let Some(expected) = entry.get("sha256").and_then(Value::as_str) else {
        return false;
    };
    if sha256_file(Path::new(path)).ok().as_deref() != Some(expected) {
        return false;
    }
    if let Some(sidecars) = entry.get("sidecars").and_then(Value::as_array) {
        for sidecar in sidecars {
            let Some(path) = sidecar.get("path").and_then(Value::as_str) else {
                return false;
            };
            let Some(expected) = sidecar.get("sha256").and_then(Value::as_str) else {
                return false;
            };
            if sha256_file(Path::new(path)).ok().as_deref() != Some(expected) {
                return false;
            }
        }
    }
    true
}

struct LoadedCheckpoint {
    completed: Map<String, Value>,
    verified_items: HashMap<String, Value>,
    owned_outputs: HashSet<String>,
}

fn load_checkpoint(checkpoint: Option<&Value>) -> LoadedCheckpoint {
    let mut completed = Map::new();
    let mut verified_items = HashMap::new();
    let mut owned_outputs = HashSet::new();
    if let Some(entries) = checkpoint
        .and_then(|value| value.get("completed"))
        .and_then(Value::as_object)
    {
        for (key, entry) in entries {
            if verify_completed_entry(entry) {
                if let Some(item) = entry.get("item") {
                    verified_items.insert(key.clone(), item.clone());
                }
                completed.insert(key.clone(), entry.clone());
            } else {
                if let Some(path) = entry.get("output_path").and_then(Value::as_str) {
                    owned_outputs.insert(path.to_string());
                }
                if let Some(sidecars) = entry.get("sidecars").and_then(Value::as_array) {
                    for sidecar in sidecars {
                        if let Some(path) = sidecar.get("path").and_then(Value::as_str) {
                            owned_outputs.insert(path.to_string());
                        }
                    }
                }
            }
        }
    }
    LoadedCheckpoint {
        completed,
        verified_items,
        owned_outputs,
    }
}

fn failed_item(file_id: i64, source_path: Option<&str>, error_code: &str, error: &str) -> Value {
    json!({
        "file_id": file_id,
        "status": "failed",
        "source_path": source_path,
        "output_path": Value::Null,
        "error_code": error_code,
        "error": error,
    })
}

fn summary_from_items(ids: &[i64], items: &HashMap<String, Value>) -> Value {
    let mut ordered = Vec::with_capacity(ids.len());
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut skipped = 0usize;
    let mut canceled = 0usize;
    for id in ids {
        let key = id.to_string();
        let item = items.get(&key).cloned().unwrap_or_else(|| {
            json!({
                "file_id": id,
                "status": "canceled",
                "source_path": Value::Null,
                "output_path": Value::Null,
                "error_code": "canceled",
                "error": Value::Null,
            })
        });
        match item["status"].as_str().unwrap_or("") {
            "succeeded" => succeeded += 1,
            "failed" => failed += 1,
            "skipped" => skipped += 1,
            "canceled" => canceled += 1,
            _ => {}
        }
        ordered.push(item);
    }
    json!({
        "total": ids.len(),
        "succeeded": succeeded,
        "failed": failed,
        "skipped": skipped,
        "canceled": canceled,
        "items": ordered,
    })
}

fn parse_job_ids(params: &Value) -> Result<Vec<i64>, String> {
    params
        .get("file_ids")
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Value::as_i64).collect())
        .filter(|ids: &Vec<i64>| !ids.is_empty())
        .ok_or_else(|| "job parameters are missing file_ids".to_string())
}

fn parse_job_out(params: &Value) -> Result<PathBuf, String> {
    params
        .get("out")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| "job parameters are missing out".to_string())
}

fn job_check_cancel(db: &Database, job_id: &str) -> Result<bool, String> {
    storage_jobs::is_cancel_requested(db, job_id).map_err(|error| error.to_string())
}

fn job_progress_update(
    db: &Database,
    job_id: &str,
    stage: &str,
    current: usize,
    total: usize,
    file_id: i64,
    completed: &Map<String, Value>,
) -> Result<(), String> {
    let progress = json!({
        "stage": stage,
        "current": current,
        "total": total,
        "file_id": file_id,
    });
    let checkpoint = json!({ "completed": Value::Object(completed.clone()) });
    storage_jobs::update_job_progress(db, job_id, &progress, Some(&checkpoint))
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn order_existing_files(db: &Database, ids: &[i64]) -> Result<Vec<(usize, ImageFile)>, String> {
    let mut files = Vec::new();
    for (index, id) in ids.iter().enumerate() {
        if let Some(file) = db.get_file_by_id(*id).map_err(|error| error.to_string())? {
            files.push((index, file));
        }
    }
    Ok(files)
}

pub fn run_output_job(db: &Database, job: &JobRecord) -> Result<OutputJobOutcome, String> {
    match job.job_type.as_str() {
        "transform" => run_transform_job(db, job),
        "export" => run_export_job(db, job),
        other => Err(format!("unsupported output job type '{other}'")),
    }
}

fn run_transform_job(db: &Database, job: &JobRecord) -> Result<OutputJobOutcome, String> {
    let params = job
        .params
        .as_ref()
        .ok_or_else(|| "transform job has no parameters".to_string())?;
    let ids = parse_job_ids(params)?;
    let out_dir = parse_job_out(params)?;
    let spec: TransformSpec = serde_json::from_value(
        params
            .get("spec")
            .cloned()
            .ok_or_else(|| "transform job is missing spec".to_string())?,
    )
    .map_err(|error| format!("invalid transform spec: {error}"))?;
    let overwrite = params
        .get("overwrite")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut checkpoint = load_checkpoint(job.checkpoint.as_ref());
    let mut items: HashMap<String, Value> = checkpoint.verified_items.clone();
    let existing = order_existing_files(db, &ids)?;
    let mut used = HashSet::new();
    let mut planned = HashMap::new();
    for (_, file) in &existing {
        if let Some(id) = file.id {
            planned.insert(id, transform_filename(file, &spec, &mut used));
        }
    }
    let files_by_id: HashMap<i64, ImageFile> = existing
        .into_iter()
        .filter_map(|(_, file)| file.id.map(|id| (id, file)))
        .collect();
    let staging_dir = out_dir.join(".omera-staging");

    for (index, id) in ids.iter().enumerate() {
        let key = id.to_string();
        if matches!(
            items
                .get(&key)
                .and_then(|item| item.get("status"))
                .and_then(Value::as_str),
            Some("succeeded")
        ) {
            continue;
        }
        if job_check_cancel(db, &job.id)? {
            let partial = summary_from_items(&ids, &items);
            let mut result = partial;
            if let Some(object) = result.as_object_mut() {
                object.insert("canceled_before_completion".into(), json!(true));
            }
            return Ok(OutputJobOutcome::Cancelled(result));
        }
        let Some(file) = files_by_id.get(id) else {
            items.insert(
                key.clone(),
                failed_item(
                    *id,
                    None,
                    "file_not_found",
                    &format!("no file with id {id}"),
                ),
            );
            continue;
        };
        let Some(filename) = planned.get(id) else {
            items.insert(
                key.clone(),
                failed_item(
                    *id,
                    Some(&file.path),
                    "plan_missing",
                    "no destination name was planned for this file",
                ),
            );
            continue;
        };
        let destination = out_dir.join(filename);
        if same_path(&destination, Path::new(&file.path)) {
            items.insert(
                key.clone(),
                failed_item(
                    *id,
                    Some(&file.path),
                    "destination_overwrites_source",
                    "destination is the source original",
                ),
            );
            continue;
        }
        if !Path::new(&file.path).is_file() {
            items.insert(
                key.clone(),
                failed_item(
                    *id,
                    Some(&file.path),
                    "source_missing_on_disk",
                    "Source file does not exist or is not a file",
                ),
            );
            continue;
        }
        let destination_str = destination.to_string_lossy().to_string();
        let allow_overwrite = overwrite || checkpoint.owned_outputs.contains(&destination_str);
        if let Err(error) = fs::create_dir_all(&out_dir) {
            items.insert(
                key.clone(),
                failed_item(*id, Some(&file.path), "io_error", &error.to_string()),
            );
            continue;
        }
        let staged = match omera_scan::transform::transform_file_staged(
            Path::new(&file.path),
            &staging_dir,
            &spec,
        ) {
            Ok(staged) => staged,
            Err(error) => {
                items.insert(
                    key.clone(),
                    failed_item(
                        *id,
                        Some(&file.path),
                        &error.to_string(),
                        &error.to_string(),
                    ),
                );
                continue;
            }
        };
        if let Err(error) = persist_staged(&staged, &destination, allow_overwrite) {
            let code = if error == "destination_exists" {
                "destination_exists"
            } else {
                "publish_failed"
            };
            items.insert(
                key.clone(),
                failed_item(*id, Some(&file.path), code, &error),
            );
            continue;
        }
        let size_bytes = fs::metadata(&destination)
            .map(|meta| meta.len())
            .unwrap_or(0);
        let sha256 = match sha256_file(&destination) {
            Ok(hash) => hash,
            Err(error) => {
                items.insert(
                    key.clone(),
                    failed_item(*id, Some(&file.path), "verify_failed", &error),
                );
                continue;
            }
        };
        let item = json!({
            "file_id": id,
            "status": "succeeded",
            "source_path": file.path,
            "source_id_or_path": file.path,
            "output_path": destination_str,
            "output_id_or_path": destination_str,
            "error_code": Value::Null,
            "error": Value::Null,
            "size_bytes": size_bytes,
            "sha256": sha256,
            "original_action": "kept",
        });
        let entry = json!({
            "output_path": destination_str,
            "sha256": sha256,
            "item": item,
        });
        checkpoint.completed.insert(key.clone(), entry);
        items.insert(key.clone(), item);
        job_progress_update(
            db,
            &job.id,
            "transform",
            index + 1,
            ids.len(),
            *id,
            &checkpoint.completed,
        )?;
    }
    let _ = fs::remove_dir(&staging_dir);
    Ok(OutputJobOutcome::Succeeded(summary_from_items(
        &ids, &items,
    )))
}

fn run_export_job(db: &Database, job: &JobRecord) -> Result<OutputJobOutcome, String> {
    let params = job
        .params
        .as_ref()
        .ok_or_else(|| "export job has no parameters".to_string())?;
    let ids = parse_job_ids(params)?;
    let out_dir = parse_job_out(params)?;
    let mut options: ExportOptions = serde_json::from_value(
        params
            .get("options")
            .cloned()
            .ok_or_else(|| "export job is missing options".to_string())?,
    )
    .map_err(|error| format!("invalid export options: {error}"))?;
    options.file_ids = ids.clone();
    options.destination_path = out_dir.to_string_lossy().to_string();
    let overwrite = params
        .get("overwrite")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut checkpoint = load_checkpoint(job.checkpoint.as_ref());
    let mut items: HashMap<String, Value> = checkpoint.verified_items.clone();
    let existing = order_existing_files(db, &ids)?;
    let mut used = HashSet::new();
    let mut planned = HashMap::new();
    let mut files_by_id: HashMap<i64, ImageFile> = HashMap::new();
    for (index, file) in existing {
        if let Some(id) = file.id {
            let filename = export_filename(&file, &options, index, &mut used);
            planned.insert(id, filename);
            files_by_id.insert(id, file);
        }
    }
    for (index, id) in ids.iter().enumerate() {
        let key = id.to_string();
        if matches!(
            items
                .get(&key)
                .and_then(|item| item.get("status"))
                .and_then(Value::as_str),
            Some("succeeded")
        ) {
            continue;
        }
        if job_check_cancel(db, &job.id)? {
            let partial = summary_from_items(&ids, &items);
            let mut result = partial;
            if let Some(object) = result.as_object_mut() {
                object.insert("canceled_before_completion".into(), json!(true));
            }
            return Ok(OutputJobOutcome::Cancelled(result));
        }
        let Some(file) = files_by_id.get(id) else {
            items.insert(
                key.clone(),
                failed_item(
                    *id,
                    None,
                    "file_not_found",
                    &format!("no file with id {id}"),
                ),
            );
            continue;
        };
        let Some(filename) = planned.get(id) else {
            items.insert(
                key.clone(),
                failed_item(
                    *id,
                    Some(&file.path),
                    "plan_missing",
                    "no destination name was planned for this file",
                ),
            );
            continue;
        };
        let destination = out_dir.join(filename);
        if same_path(&destination, Path::new(&file.path)) {
            items.insert(
                key.clone(),
                failed_item(
                    *id,
                    Some(&file.path),
                    "destination_overwrites_source",
                    "destination is the source original",
                ),
            );
            continue;
        }
        if let Err(error) = fs::create_dir_all(&out_dir) {
            items.insert(
                key.clone(),
                failed_item(*id, Some(&file.path), "io_error", &error.to_string()),
            );
            continue;
        }
        let processed = match omera_scan::export::process_single_image(file, &options, index) {
            Ok(processed) => processed,
            Err(error) => {
                let code = if !Path::new(&file.path).is_file() {
                    "source_missing_on_disk"
                } else {
                    "export_failed"
                };
                items.insert(
                    key.clone(),
                    failed_item(*id, Some(&file.path), code, &error),
                );
                continue;
            }
        };
        let destination_str = destination.to_string_lossy().to_string();
        let allow_overwrite = overwrite || checkpoint.owned_outputs.contains(&destination_str);
        let mut sidecar_destination: Option<(PathBuf, Vec<u8>)> = None;
        if let Some((original_name, bytes)) = &processed.sidecar {
            let extension = Path::new(original_name)
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or("txt");
            let path = sidecar_path_for(&destination, extension);
            if same_path(&path, Path::new(&file.path)) {
                items.insert(
                    key.clone(),
                    failed_item(
                        *id,
                        Some(&file.path),
                        "destination_overwrites_source",
                        "sidecar destination is the source original",
                    ),
                );
                continue;
            }
            let path_str = path.to_string_lossy().to_string();
            let allow_sidecar_overwrite = overwrite || checkpoint.owned_outputs.contains(&path_str);
            if path.exists() && !allow_sidecar_overwrite {
                items.insert(
                    key.clone(),
                    failed_item(
                        *id,
                        Some(&file.path),
                        "destination_exists",
                        "destination_exists",
                    ),
                );
                continue;
            }
            sidecar_destination = Some((path, bytes.clone()));
        }
        if let Err(error) =
            write_file_replacing(&destination, &processed.image_bytes, allow_overwrite)
        {
            let code = if error == "destination_exists" {
                "destination_exists"
            } else {
                "publish_failed"
            };
            items.insert(
                key.clone(),
                failed_item(*id, Some(&file.path), code, &error),
            );
            continue;
        }
        let mut sidecar_paths = Vec::new();
        let mut sidecar_entries = Vec::new();
        let mut sidecar_error: Option<String> = None;
        if let Some((path, bytes)) = &sidecar_destination {
            let path_str = path.to_string_lossy().to_string();
            if let Err(error) = write_file_replacing(path, bytes, true) {
                sidecar_error = Some(error);
            } else {
                let hash = sha256_file(path).unwrap_or_default();
                sidecar_paths.push(path_str.clone());
                sidecar_entries.push(json!({"path": path_str, "sha256": hash}));
            }
        }
        if let Some(error) = sidecar_error {
            items.insert(
                key.clone(),
                failed_item(*id, Some(&file.path), "sidecar_write_failed", &error),
            );
            continue;
        }
        let size_bytes = fs::metadata(&destination)
            .map(|meta| meta.len())
            .unwrap_or(0);
        let sha256 = match sha256_file(&destination) {
            Ok(hash) => hash,
            Err(error) => {
                items.insert(
                    key.clone(),
                    failed_item(*id, Some(&file.path), "verify_failed", &error),
                );
                continue;
            }
        };
        let item = json!({
            "file_id": id,
            "status": "succeeded",
            "source_path": file.path,
            "source_id_or_path": file.path,
            "output_path": destination_str,
            "output_id_or_path": destination_str,
            "sidecar_paths": sidecar_paths,
            "width": processed.width,
            "height": processed.height,
            "size_bytes": size_bytes,
            "sha256": sha256,
            "error_code": Value::Null,
            "error": Value::Null,
        });
        let entry = json!({
            "output_path": destination_str,
            "sha256": sha256,
            "sidecars": sidecar_entries,
            "item": item,
        });
        checkpoint.completed.insert(key.clone(), entry);
        items.insert(key.clone(), item);
        job_progress_update(
            db,
            &job.id,
            "export",
            index + 1,
            ids.len(),
            *id,
            &checkpoint.completed,
        )?;
    }
    Ok(OutputJobOutcome::Succeeded(summary_from_items(
        &ids, &items,
    )))
}

pub fn run_export_manifest(
    global: &GlobalOptions,
    args: &ExportManifestArgs,
) -> Result<Value, CliError> {
    if args.ids.len() > MAX_MANIFEST_IDS {
        return Err(CliError::payload_too_large(format!(
            "export-manifest accepts at most {MAX_MANIFEST_IDS} ids per call"
        )));
    }
    let out = absolute_out(&args.out)?;
    if out.exists() && out.is_dir() {
        return Err(CliError::domain(
            "invalid_destination",
            format!("--out '{}' is a directory", out.display()),
        ));
    }
    if out.exists() && !args.overwrite {
        return Err(CliError::conflict(
            "destination_exists",
            format!(
                "manifest destination '{}' already exists; pass --overwrite to replace it",
                out.display()
            ),
        ));
    }
    let format = match args.format.as_deref() {
        Some("json") => "json",
        Some("csv") => "csv",
        Some(other) => {
            return Err(CliError::usage(format!(
                "--format expects json or csv, got '{other}'"
            )))
        }
        None => {
            if out
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"))
            {
                "csv"
            } else {
                "json"
            }
        }
    };
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let files = load_files(&db, &args.ids)?;
    let dtos = commands::build_dtos(&db, files, false)?;
    let assets: Vec<ManifestAsset> = dtos
        .into_iter()
        .map(|dto| ManifestAsset {
            file_id: dto.file.id.unwrap_or_default(),
            asset_id: dto.asset_id,
            library_id: dto.library_id,
            root_id: dto.root_id,
            relative_path: dto.relative_path,
            content_sha256: dto.content_sha256,
            availability: dto.availability,
            storage_backend: dto.storage_backend,
            path: dto.file.path,
            version: dto.version,
        })
        .collect();
    let lib_id = library_identifier(&db);
    let asset_ids: Vec<String> = assets
        .iter()
        .filter_map(|asset| asset.asset_id.clone())
        .collect();
    let relations = crate::relations::manifest_relations(&db, &asset_ids)?;
    let versions = crate::versions::manifest_versions(&db, &asset_ids)?;
    let final_asset_ids: Vec<&String> = versions
        .iter()
        .filter(|(_, version)| version["is_final"] == true)
        .map(|(asset_id, _)| asset_id)
        .collect();
    let selected_ids: Vec<i64> = assets.iter().map(|asset| asset.file_id).collect();
    let project_refs = db.project_refs_for_files(&selected_ids)?;
    let mut projects: Vec<Value> = Vec::new();
    let mut seen_projects = HashSet::new();
    for reference in project_refs.values() {
        if !seen_projects.insert(reference.project_id.clone()) {
            continue;
        }
        let members = db.list_project_members(&reference.project_id)?;
        projects.push(json!({
            "project_id": reference.project_id,
            "asset_id": reference.asset_id,
            "kind": reference.kind,
            "name": reference.name,
            "manifest_path": reference.manifest_path,
            "relative_dir": reference.relative_dir,
            "member_count": reference.member_count,
            "members": members.iter().map(|member| json!({
                "relative_path": member.relative_path,
                "role": member.role,
                "size_bytes": member.size_bytes,
                "file_id": member.file_id,
            })).collect::<Vec<_>>(),
        }));
    }
    let taxonomy_rows = db.taxonomies_for_manifest(&asset_ids)?;
    let taxonomy: Vec<Value> = taxonomy_rows
        .iter()
        .map(|row| {
            json!({
                "asset_id": row.asset_id,
                "character": row.character,
                "costume": row.costume,
                "expression": row.expression,
                "action": row.action,
                "style": row.style,
            })
        })
        .collect();
    let identities = db.file_asset_identities(&selected_ids)?;
    let curation = crate::curation::curation_rows_for_assets(&db, &identities, &selected_ids)?;
    let bytes = if format == "csv" {
        manifest_csv(&assets).into_bytes()
    } else {
        let document = json!({
            "manifest_version": 1,
            "library_id": lib_id,
            "count": assets.len(),
            "assets": assets,
            "relations": relations,
            "versions": versions,
            "final_asset_ids": final_asset_ids,
            "projects": projects,
            "taxonomy": taxonomy,
            "curation": curation,
        });
        serde_json::to_vec_pretty(&document)
            .map_err(|error| CliError::domain("serialization_error", error.to_string()))?
    };
    let overwritten = out.exists();
    write_file_replacing(&out, &bytes, args.overwrite)
        .map_err(|error| CliError::domain("io_error", error))?;
    Ok(json!({
        "out": out.to_string_lossy(),
        "format": format,
        "count": assets.len(),
        "overwritten": overwritten,
        "manifest_version": 1,
        "library_id": lib_id,
        "assets": assets,
        "relations": relations,
        "versions": versions,
        "final_asset_ids": final_asset_ids,
        "projects": projects,
        "taxonomy": taxonomy,
        "curation": curation,
    }))
}
