//! M5 local inference: semantic search, visual similarity, embedding indexing,
//! WD14 auto-tagging and model management.
//!
//! All inference is local. Downloads are explicit only, models live in the
//! shared app-data directories (`models/clip`, `models/wd14`) and long-running
//! indexing/auto-tag work uses the persisted job lifecycle with cooperative
//! cancellation and batched commits.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use omera_clip::{ClipEngine, DownloadableModel, InstalledClipModel};
use omera_domain::SearchCriteria;
use omera_storage::jobs as storage_jobs;
use omera_storage::jobs::JobRecord;
use omera_storage::Database;
use omera_tagger::{InstalledTaggerModel, TagCategory, TagPrediction, TaggerConfig, Wd14Tagger};
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::args::{
    AutotagArgs, EmbeddingsIndexArgs, EmbeddingsStatusArgs, GlobalOptions, ModelsDownloadArgs,
    SearchArgs, SimilarArgs, MAX_ITEMS_PER_CALL,
};
use crate::commands::build_dtos;
use crate::error::CliError;
use crate::library::{resolve, ResolvedLibrary};
use crate::output_ops::{self, OutputJobOutcome, RunMode};

/// Matches the desktop semantic pagination cap: ranked candidates beyond this
/// offset require narrowing the scope with filters.
pub const MAX_SEMANTIC_RESULTS: usize = 2_000;
/// Number of images embedded per storage transaction in an indexing job.
pub const EMBEDDING_BATCH_SIZE: usize = 20;
const DEFAULT_GENERAL_THRESHOLD: f32 = 0.35;
const DEFAULT_CHARACTER_THRESHOLD: f32 = 0.85;
const DEFAULT_MAX_TAGS: usize = 50;

/// Explicit download mirrors shared with the desktop tagger download path.
pub const TAGGER_MIRRORS: &[&str] = &["auto", "modelscope", "hf-mirror", "huggingface"];

#[derive(Debug, Clone)]
pub struct ClipModelSelection {
    pub model_id: String,
    pub dir: PathBuf,
    pub installed: bool,
}

#[derive(Debug, Clone)]
pub struct TaggerModelSelection {
    pub name: String,
    pub model_path: PathBuf,
    pub tags_path: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadableTaggerModel {
    pub id: String,
    pub name: String,
    pub default: bool,
    pub installed: bool,
    pub mirrors: Vec<&'static str>,
    pub files: Vec<&'static str>,
}

pub fn default_clip_model_id() -> String {
    omera_clip::manifest()
        .into_iter()
        .find(|model| model.default)
        .map(|model| model.id)
        .unwrap_or_else(|| "siglip2-base-patch16-224-int8".to_string())
}

fn clip_not_installed_message(data_dir: &Path, model_id: &str) -> String {
    let expected = omera_clip::model_dir(data_dir, model_id);
    format!(
        "embedding model '{model_id}' is not installed; expected directory: {}; install it with 'omera-cli models download {model_id}' or the desktop app (Models)",
        expected.display()
    )
}

fn tagger_not_installed_message(data_dir: &Path, model: &str) -> String {
    let expected = omera_tagger::model_dir(data_dir, model);
    format!(
        "WD14 tagger model '{model}' is not installed; expected directory: {} (model.onnx + selected_tags.csv); install it with 'omera-cli models download {}' or the desktop app (Auto-tag)",
        expected.display(),
        omera_tagger::DEFAULT_MODEL_ID
    )
}

/// Resolve an embedding model: explicit id/path, else the manifest default when
/// installed, else the first installed model, else `model_not_installed`.
pub fn select_clip_model(
    data_dir: &Path,
    requested: Option<&str>,
) -> Result<ClipModelSelection, CliError> {
    let installed = omera_clip::installed_models(data_dir);
    if let Some(raw) = requested {
        let raw = raw.trim();
        if raw.is_empty() {
            return Err(CliError::usage("--model must not be empty"));
        }
        let requested_path = PathBuf::from(raw);
        if requested_path.is_dir() {
            let spec = omera_clip::load_spec(&requested_path).map_err(|error| {
                CliError::refused(
                    "model_not_installed",
                    format!(
                        "embedding model directory '{}' is not a usable model: {error}",
                        requested_path.display()
                    ),
                )
            })?;
            return Ok(ClipModelSelection {
                model_id: spec.model_id,
                dir: requested_path,
                installed: true,
            });
        }
        if let Some(entry) = installed.iter().find(|model| model.model_id == raw) {
            return Ok(ClipModelSelection {
                model_id: entry.model_id.clone(),
                dir: entry.dir_path.clone(),
                installed: true,
            });
        }
        return Err(CliError::refused(
            "model_not_installed",
            clip_not_installed_message(data_dir, raw),
        ));
    }

    let default_id = default_clip_model_id();
    if let Some(entry) = installed
        .iter()
        .find(|model| model.model_id == default_id)
        .or_else(|| installed.first())
    {
        return Ok(ClipModelSelection {
            model_id: entry.model_id.clone(),
            dir: entry.dir_path.clone(),
            installed: true,
        });
    }
    Err(CliError::refused(
        "model_not_installed",
        clip_not_installed_message(data_dir, &default_id),
    ))
}

fn path_like_model(raw: &str) -> bool {
    raw.contains('/')
        || raw.contains('\\')
        || raw.ends_with(".onnx")
        || raw.ends_with(".csv")
        || Path::new(raw).exists()
}

/// Resolve a WD14 tagger model from a local path or installed model id.
pub fn select_tagger_model(
    data_dir: &Path,
    requested: Option<&str>,
) -> Result<TaggerModelSelection, CliError> {
    let installed = omera_tagger::installed_models(data_dir);
    if let Some(raw) = requested {
        let raw = raw.trim();
        if raw.is_empty() {
            return Err(CliError::usage("--model must not be empty"));
        }
        if path_like_model(raw) {
            let path = PathBuf::from(raw);
            let (model_path, tags_path, name) = if path.is_dir() {
                (
                    path.join("model.onnx"),
                    path.join("selected_tags.csv"),
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("wd14")
                        .to_string(),
                )
            } else if path
                .file_name()
                .and_then(|name| name.to_str())
                .map(|name| name.eq_ignore_ascii_case("selected_tags.csv"))
                .unwrap_or(false)
            {
                let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
                (
                    parent.join("model.onnx"),
                    path.clone(),
                    parent
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("wd14")
                        .to_string(),
                )
            } else {
                let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
                (
                    path.clone(),
                    parent.join("selected_tags.csv"),
                    parent
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("wd14")
                        .to_string(),
                )
            };
            if model_path.is_file() && tags_path.is_file() {
                return Ok(TaggerModelSelection {
                    name,
                    model_path,
                    tags_path,
                });
            }
            return Err(CliError::refused(
                "model_not_installed",
                format!(
                    "WD14 tagger model files are missing next to '{}'; expected model.onnx and selected_tags.csv",
                    path.display()
                ),
            ));
        }
        if let Some(entry) = installed.iter().find(|model| {
            model.id.eq_ignore_ascii_case(raw) || model.name.eq_ignore_ascii_case(raw)
        }) {
            return Ok(TaggerModelSelection {
                name: entry.name.clone(),
                model_path: entry.model_path.clone(),
                tags_path: entry.tags_path.clone(),
            });
        }
        return Err(CliError::refused(
            "model_not_installed",
            tagger_not_installed_message(data_dir, raw),
        ));
    }

    if let Some(entry) = installed.first() {
        return Ok(TaggerModelSelection {
            name: entry.name.clone(),
            model_path: entry.model_path.clone(),
            tags_path: entry.tags_path.clone(),
        });
    }
    Err(CliError::refused(
        "model_not_installed",
        format!(
            "no WD14 tagger model is installed; expected {} or a model directory under {}; install one with 'omera-cli models download {}' or the desktop app (Auto-tag)",
            omera_tagger::model_dir(data_dir, omera_tagger::DEFAULT_MODEL_ID).join("model.onnx").display(),
            data_dir.join("models").join("wd14").display(),
            omera_tagger::DEFAULT_MODEL_ID
        ),
    ))
}

// --- Model listing and download ---

pub fn installed_clip_models(data_dir: &Path) -> Vec<InstalledClipModel> {
    omera_clip::installed_models(data_dir)
}

pub fn installed_tagger_models(data_dir: &Path) -> Vec<InstalledTaggerModel> {
    omera_tagger::installed_models(data_dir)
}

pub fn downloadable_clip_models(data_dir: &Path) -> Vec<DownloadableModel> {
    let mut models = omera_clip::manifest();
    for model in &mut models {
        model.installed = omera_clip::is_installed(data_dir, model);
    }
    models
}

pub fn downloadable_tagger_models(data_dir: &Path) -> Vec<DownloadableTaggerModel> {
    vec![DownloadableTaggerModel {
        id: omera_tagger::DEFAULT_MODEL_ID.to_string(),
        name: "WD14 ConvNeXt V2".to_string(),
        default: true,
        installed: omera_tagger::is_installed(data_dir, omera_tagger::DEFAULT_MODEL_ID),
        mirrors: TAGGER_MIRRORS.to_vec(),
        files: vec!["selected_tags.csv", "model.onnx"],
    }]
}

pub fn default_tagger_model_id(data_dir: &Path) -> Option<String> {
    installed_tagger_models(data_dir)
        .into_iter()
        .next()
        .map(|model| model.id)
}

fn model_not_found(id: &str) -> CliError {
    let clip_ids: Vec<String> = omera_clip::manifest()
        .into_iter()
        .map(|model| model.id)
        .collect();
    CliError::not_found(
        "model_not_found",
        format!(
            "unknown model id '{id}'; downloadable clip models: {}; downloadable tagger models: {}",
            clip_ids.join(", "),
            omera_tagger::DEFAULT_MODEL_ID
        ),
    )
}

/// Download one model id into the shared app-data model directories.
pub fn run_models_download(
    global: &GlobalOptions,
    args: &ModelsDownloadArgs,
) -> Result<Value, CliError> {
    if global.read_only {
        return Err(CliError::refused(
            "read_only",
            "models download writes model files and is refused with --read-only",
        ));
    }
    let resolved = resolve(global)?;
    let data_dir = &resolved.data_dir;
    let cancel = Arc::new(AtomicBool::new(false));

    if let Some(model) = omera_clip::manifest()
        .into_iter()
        .find(|model| model.id == args.id)
    {
        let mut progress_events = 0usize;
        let published = omera_clip::download_model(&cancel, data_dir, &model, |_progress| {
            progress_events += 1;
        })
        .map_err(|error| CliError::domain("download_failed", error))?;
        let installed = omera_clip::is_installed(data_dir, &model);
        return Ok(json!({
            "kind": "clip",
            "model_id": model.id,
            "name": model.name,
            "path": published.to_string_lossy().to_string(),
            "installed": installed,
            "files": model.files.iter().map(|file| file.name.clone()).collect::<Vec<_>>(),
            "progress_events": progress_events,
        }));
    }

    let looks_like_tagger = args.id == omera_tagger::DEFAULT_MODEL_ID
        || args.id.starts_with("wd-")
        || args.id.starts_with("wd14");
    if looks_like_tagger {
        omera_tagger::validate_model_id(&args.id).map_err(CliError::usage)?;
        let mut progress_events = 0usize;
        let published =
            omera_tagger::download_model(&cancel, data_dir, &args.id, &args.mirror, |_progress| {
                progress_events += 1;
            })
            .map_err(|error| CliError::domain("download_failed", error))?;
        return Ok(json!({
            "kind": "wd14",
            "model_id": args.id,
            "name": args.id,
            "path": published.to_string_lossy().to_string(),
            "installed": omera_tagger::is_installed(data_dir, &args.id),
            "files": ["selected_tags.csv", "model.onnx"],
            "mirror": args.mirror,
            "progress_events": progress_events,
        }));
    }

    Err(model_not_found(&args.id))
}

// --- Embedding status and indexing ---

fn embedding_status_entry(
    db: &Database,
    model_id: &str,
    installed: bool,
) -> Result<Value, CliError> {
    let (indexed_count, total_count) = db.get_embedding_index_stats(model_id)?;
    let failed_count = db.embedding_failure_count(model_id)?;
    Ok(json!({
        "model_id": model_id,
        "installed": installed,
        "indexed_count": indexed_count,
        "total_count": total_count,
        "unindexed_count": total_count.saturating_sub(indexed_count),
        "failed_count": failed_count,
    }))
}

pub fn embeddings_status_value(
    db: &Database,
    data_dir: &Path,
    requested_model: Option<&str>,
) -> Result<Value, CliError> {
    let installed = installed_clip_models(data_dir);
    let default_id = default_clip_model_id();
    let default_installed = installed
        .iter()
        .find(|model| model.model_id == default_id)
        .or_else(|| installed.first())
        .map(|model| model.model_id.clone());

    let (configured_model, configured_installed) = match requested_model {
        Some(raw) => {
            let raw = raw.trim();
            if raw.is_empty() {
                return Err(CliError::usage("--model must not be empty"));
            }
            let is_installed = installed.iter().any(|model| model.model_id == raw);
            (raw.to_string(), is_installed)
        }
        None => match default_installed {
            Some(id) => (id, true),
            None => (default_id, false),
        },
    };

    let mut model_ids: Vec<String> = db.get_embedding_model_ids()?;
    if !model_ids.iter().any(|id| id == &configured_model) {
        model_ids.push(configured_model.clone());
    }
    model_ids.sort();
    model_ids.dedup();
    let mut models = Vec::with_capacity(model_ids.len());
    for model_id in &model_ids {
        let model_installed = installed.iter().any(|model| &model.model_id == model_id);
        models.push(embedding_status_entry(db, model_id, model_installed)?);
    }
    let top = embedding_status_entry(db, &configured_model, configured_installed)?;
    let expected_dir = omera_clip::model_dir(data_dir, &configured_model);
    let hint = if configured_installed {
        None
    } else {
        Some(format!(
            "install it with 'omera-cli models download {configured_model}' or the desktop app (Models)"
        ))
    };
    Ok(json!({
        "configured_model": configured_model,
        "installed": configured_installed,
        "expected_dir": expected_dir.to_string_lossy().to_string(),
        "hint": hint,
        "indexed_count": top["indexed_count"],
        "total_count": top["total_count"],
        "unindexed_count": top["unindexed_count"],
        "failed_count": top["failed_count"],
        "models": models,
    }))
}

pub fn run_embeddings_status(
    global: &GlobalOptions,
    args: &EmbeddingsStatusArgs,
) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    embeddings_status_value(&db, &resolved.data_dir, args.model.as_deref())
}

pub fn run_embeddings_index(
    global: &GlobalOptions,
    args: &EmbeddingsIndexArgs,
    mode: RunMode,
) -> Result<Value, CliError> {
    if global.read_only {
        return Err(CliError::refused(
            "read_only",
            "embeddings index writes embeddings and is refused with --read-only",
        ));
    }
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    resolved.check_library_name(&db)?;
    let selection = select_clip_model(&resolved.data_dir, args.model.as_deref())?;
    if let Some(folder_id) = args.folder_id {
        let exists = db
            .list_folders()?
            .into_iter()
            .any(|folder| folder.id == folder_id);
        if !exists {
            return Err(CliError::not_found(
                "folder_not_found",
                format!("no folder with id {folder_id}"),
            ));
        }
    }
    let params = json!({
        "model_id": selection.model_id,
        "folder_id": args.folder_id,
        "batch_size": EMBEDDING_BATCH_SIZE,
    });
    drop(db);
    output_ops::submit_output_job(global, "embeddings_index", params, mode)
}

pub fn run_embeddings_job(
    db: &Database,
    data_dir: &Path,
    job: &JobRecord,
) -> Result<OutputJobOutcome, String> {
    let params = job
        .params
        .as_ref()
        .ok_or_else(|| "embeddings_index job has no parameters".to_string())?;
    let model_id = params
        .get("model_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "embeddings_index job is missing model_id".to_string())?
        .to_string();
    let folder_id = params.get("folder_id").and_then(Value::as_i64);
    let batch_size = params
        .get("batch_size")
        .and_then(Value::as_u64)
        .map(|value| (value as usize).clamp(1, 100))
        .unwrap_or(EMBEDDING_BATCH_SIZE);

    let dir = omera_clip::model_dir(data_dir, &model_id);
    if !dir.is_dir() {
        return Err(format!(
            "embedding model '{model_id}' is not installed at {}",
            dir.display()
        ));
    }
    let engine = ClipEngine::load_from_dir(&dir)
        .map_err(|error| format!("failed to load embedding model '{model_id}': {error}"))?;
    let stored_model = engine.info.model_id.clone();

    // Retry prior failures when an indexing job is resumed or re-run.
    db.clear_embedding_failures(&stored_model)
        .map_err(|error| error.to_string())?;

    let checkpoint = job.checkpoint.clone().unwrap_or_else(|| json!({}));
    let (start_indexed, _) = db
        .get_embedding_index_stats(&stored_model)
        .map_err(|error| error.to_string())?;
    let start_indexed = checkpoint
        .get("start_indexed")
        .and_then(Value::as_u64)
        .map(|value| value as usize)
        .unwrap_or(start_indexed);
    let mut processed_count = checkpoint
        .get("processed_count")
        .and_then(Value::as_u64)
        .unwrap_or(0);

    let cancel_progress =
        |db: &Database, processed_count: u64, stage: &str| -> Result<Value, String> {
            let (total_indexed, total_count) = db
                .get_embedding_index_stats(&stored_model)
                .map_err(|error| error.to_string())?;
            let failed_count = db
                .embedding_failure_count(&stored_model)
                .map_err(|error| error.to_string())?;
            let checkpoint = json!({
                "start_indexed": start_indexed,
                "processed_count": processed_count,
                "last_total_indexed": total_indexed,
            });
            storage_jobs::update_job_progress(
                db,
                &job.id,
                &json!({
                    "stage": stage,
                    "processed": processed_count,
                    "total_indexed": total_indexed,
                    "total_count": total_count,
                    "failed_count": failed_count,
                }),
                Some(&checkpoint),
            )
            .map_err(|error| error.to_string())?;
            let indexed_count = total_indexed.saturating_sub(start_indexed);
            Ok(json!({
                "model_id": stored_model,
                "folder_id": folder_id,
                "total_count": total_count,
                "total_indexed": total_indexed,
                "indexed_count": indexed_count,
                "failed_count": failed_count,
                "remaining_count": total_count.saturating_sub(total_indexed),
                "processed_count": processed_count,
            }))
        };

    loop {
        let files = db
            .get_unindexed_files_scoped(&stored_model, folder_id, batch_size)
            .map_err(|error| error.to_string())?;
        if files.is_empty() {
            break;
        }
        let mut batch: Vec<(i64, Vec<f32>)> = Vec::new();
        let mut attempted = 0u64;
        let mut cancelled = false;
        for file in files {
            let Some(id) = file.id else {
                continue;
            };
            if storage_jobs::is_cancel_requested(db, &job.id).map_err(|error| error.to_string())? {
                cancelled = true;
                break;
            }
            attempted += 1;
            let outcome = image::open(&file.path)
                .map_err(|error| error.to_string())
                .and_then(|image| {
                    engine
                        .encode_image(&image)
                        .map_err(|error| error.to_string())
                });
            match outcome {
                Ok(embedding) => batch.push((id, embedding)),
                Err(error) => {
                    db.record_embedding_failure(id, &stored_model, file.modified_at, &error)
                        .map_err(|error| error.to_string())?;
                }
            }
        }
        if !batch.is_empty() {
            db.upsert_file_embeddings_batch(&stored_model, &batch)
                .map_err(|error| error.to_string())?;
        }
        processed_count += attempted;
        let summary = cancel_progress(
            db,
            processed_count,
            if cancelled { "cancelling" } else { "embedding" },
        )?;
        if cancelled {
            let mut partial = summary;
            if let Some(object) = partial.as_object_mut() {
                object.insert("canceled_before_completion".into(), json!(true));
                object.insert("completed".into(), json!(false));
            }
            return Ok(OutputJobOutcome::Cancelled(partial));
        }
    }

    let mut summary = cancel_progress(db, processed_count, "complete")?;
    if let Some(object) = summary.as_object_mut() {
        object.insert("completed".into(), json!(true));
    }
    Ok(OutputJobOutcome::Succeeded(summary))
}

// --- Semantic search and similarity ---

fn criteria_from_search_args(args: &SearchArgs) -> Result<SearchCriteria, CliError> {
    let mut criteria = SearchCriteria::default();
    if let Some(folder_id) = args.folder_id {
        criteria.folder_id = Some(folder_id);
    }
    if let Some(album_id) = args.album_id {
        criteria.album_id = Some(album_id);
    }
    if let Some(tag) = &args.tag {
        match tag.parse::<i64>() {
            Ok(id) => criteria.tag_id = Some(id),
            Err(_) => criteria.tag_name = Some(tag.clone()),
        }
    }
    if args.favorite {
        criteria.is_favorite = Some(true);
    }
    if let Some(nsfw) = args.nsfw {
        criteria.is_nsfw = Some(nsfw);
    }
    if let Some(stack_id) = &args.stack_id {
        criteria.stack_id = Some(stack_id.clone());
    }
    if criteria.is_nsfw == Some(true) && !args.include_nsfw {
        return Err(CliError::refused(
            "nsfw_opt_in_required",
            "an explicit NSFW filter requires --include-nsfw; NSFW items are excluded by default",
        ));
    }
    Ok(criteria)
}

fn hydrate_scored_items(
    db: &Database,
    matches: &[omera_domain::SimilarityMatch],
) -> Result<Vec<Value>, CliError> {
    let ids: Vec<i64> = matches.iter().map(|item| item.file_id).collect();
    let files = db.get_files_by_ids(&ids)?;
    let dtos = build_dtos(db, files, false)?;
    let mut by_id: std::collections::HashMap<i64, Value> = std::collections::HashMap::new();
    for dto in dtos {
        if let Some(id) = dto.file.id {
            by_id.insert(
                id,
                serde_json::to_value(dto)
                    .map_err(|error| CliError::domain("serialization_error", error.to_string()))?,
            );
        }
    }
    let mut items = Vec::with_capacity(matches.len());
    for item in matches {
        if let Some(value) = by_id.remove(&item.file_id) {
            let mut value = value;
            if let Some(object) = value.as_object_mut() {
                object.insert("score".into(), json!(item.score));
            }
            items.push(value);
        }
    }
    Ok(items)
}

pub fn run_semantic_search(
    resolved: &ResolvedLibrary,
    db: &Database,
    args: &SearchArgs,
) -> Result<Value, CliError> {
    let query = args
        .semantic
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| CliError::usage("--semantic requires non-empty text"))?;
    let selection = select_clip_model(&resolved.data_dir, args.model.as_deref())?;
    let engine = ClipEngine::load_from_dir(&selection.dir).map_err(|error| {
        CliError::domain(
            "model_load_failed",
            format!(
                "failed to load embedding model '{}': {error}",
                selection.model_id
            ),
        )
    })?;
    let model_id = engine.info.model_id.clone();

    let mut criteria = criteria_from_search_args(args)?;
    let nsfw_excluded = if args.include_nsfw {
        0
    } else {
        criteria.is_nsfw = Some(false);
        let mut count_criteria = criteria.clone();
        count_criteria.is_nsfw = Some(true);
        db.count_similar_candidates_in_scope(&model_id, Some(&count_criteria))?
    };
    let total = db.count_similar_candidates_in_scope(&model_id, Some(&criteria))?;
    let offset = args.offset.unwrap_or(0);
    if offset > MAX_SEMANTIC_RESULTS {
        return Err(CliError::payload_too_large(format!(
            "semantic search offset {offset} exceeds the {MAX_SEMANTIC_RESULTS}-result cap; narrow the scope with filters instead"
        )));
    }
    let limit = args.limit.min(MAX_SEMANTIC_RESULTS - offset);
    let matches = if limit == 0 {
        Vec::new()
    } else {
        let query_vector = engine.encode_text(query).map_err(|error| {
            CliError::domain("inference_failed", format!("text encoding failed: {error}"))
        })?;
        let ranked = db.search_similar_files_in_scope(
            &model_id,
            &query_vector,
            Some(&criteria),
            offset.saturating_add(limit),
        )?;
        ranked
            .into_iter()
            .skip(offset)
            .take(limit)
            .collect::<Vec<_>>()
    };
    let items = hydrate_scored_items(db, &matches)?;
    Ok(json!({
        "query": query,
        "model_id": model_id,
        "items": items,
        "total": total,
        "nsfw_excluded": nsfw_excluded,
        "offset": offset,
        "limit": limit,
        "has_more": offset + matches.len() < total,
    }))
}

pub fn run_similar(global: &GlobalOptions, args: &SimilarArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let file = db.get_file_by_id(args.file_id)?.ok_or_else(|| {
        CliError::not_found(
            "file_not_found",
            format!("no file with id {}", args.file_id),
        )
    })?;
    let selection = select_clip_model(&resolved.data_dir, args.model.as_deref())?;
    let model_id = selection.model_id;
    let embedding = db
        .get_file_embedding(args.file_id, &model_id)?
        .ok_or_else(|| {
            CliError::not_found(
                "embedding_not_found",
                format!(
                    "file {} has no embedding for model '{}'; run 'omera-cli embeddings index --model {}' first",
                    args.file_id, model_id, model_id
                ),
            )
        })?;

    let mut criteria = SearchCriteria::default();
    let nsfw_excluded = if args.include_nsfw {
        0
    } else {
        criteria.is_nsfw = Some(false);
        let count_criteria = SearchCriteria {
            is_nsfw: Some(true),
            ..Default::default()
        };
        db.count_similar_candidates_in_scope(&model_id, Some(&count_criteria))?
    };
    let raw_matches = db.search_similar_files_in_scope(
        &model_id,
        &embedding,
        Some(&criteria),
        MAX_SEMANTIC_RESULTS.saturating_add(1),
    )?;
    let mut matches: Vec<omera_domain::SimilarityMatch> = raw_matches
        .into_iter()
        .filter(|item| item.file_id != args.file_id)
        .filter(|item| args.threshold.map(|min| item.score >= min).unwrap_or(true))
        .collect();
    let total = matches.len();
    if matches.len() > args.limit {
        matches.truncate(args.limit);
    }
    let items = hydrate_scored_items(&db, &matches)?;
    Ok(json!({
        "file_id": args.file_id,
        "model_id": model_id,
        "threshold": args.threshold,
        "include_nsfw": args.include_nsfw,
        "items": items,
        "total": total,
        "nsfw_excluded": nsfw_excluded,
        "limit": args.limit,
        "has_more": total > args.limit,
        "source_path": file.path,
    }))
}

// --- Auto-tagging ---

fn predictions_json(predictions: &[TagPrediction]) -> Value {
    predictions
        .iter()
        .map(|prediction| {
            json!({
                "name": prediction.name,
                "category": prediction.category,
                "confidence": prediction.confidence,
            })
        })
        .collect()
}

fn tagger_config(general_threshold: f32, character_threshold: f32) -> TaggerConfig {
    TaggerConfig {
        general_threshold,
        character_threshold,
        include_rating: false,
        max_tags: DEFAULT_MAX_TAGS,
        write_to_prompt: false,
        append_prompt: false,
        allow_override_existing_prompt: false,
    }
}

fn apply_predictions(
    db: &Database,
    file_id: i64,
    predictions: &[TagPrediction],
) -> (u64, Vec<String>) {
    let mut applied = 0u64;
    let mut names = Vec::new();
    for prediction in predictions {
        if matches!(prediction.category, TagCategory::Rating) {
            continue;
        }
        if let Ok(tag) = db.get_or_create_tag(&prediction.name, None) {
            if db.tag_file(file_id, tag.id).is_ok() {
                applied += 1;
                names.push(prediction.name.clone());
            }
        }
    }
    (applied, names)
}

fn autotag_failed_item(file_id: i64, path: Option<&str>, code: &str, error: &str) -> Value {
    json!({
        "file_id": file_id,
        "status": "failed",
        "path": path,
        "error_code": code,
        "error": error,
        "predictions": [],
        "tags_added": 0,
    })
}

fn autotag_item_for(
    db: &Database,
    tagger: &Wd14Tagger,
    config: &TaggerConfig,
    write: bool,
    file: &omera_domain::ImageFile,
) -> Value {
    let Some(file_id) = file.id else {
        return autotag_failed_item(0, Some(&file.path), "file_not_found", "file row has no id");
    };
    if !Path::new(&file.path).is_file() {
        return autotag_failed_item(
            file_id,
            Some(&file.path),
            "source_missing_on_disk",
            "Source file does not exist or is not a file",
        );
    }
    match tagger.predict_file(Path::new(&file.path), config) {
        Ok(predictions) => {
            let (tags_added, applied_names) = if write {
                apply_predictions(db, file_id, &predictions)
            } else {
                (0, Vec::new())
            };
            json!({
                "file_id": file_id,
                "status": "succeeded",
                "path": file.path,
                "error_code": null,
                "error": null,
                "predictions": predictions_json(&predictions),
                "tags_added": tags_added,
                "applied_tags": applied_names,
            })
        }
        Err(error) => autotag_failed_item(
            file_id,
            Some(&file.path),
            "autotag_failed",
            &error.to_string(),
        ),
    }
}

fn autotag_summary(
    ids: &[i64],
    items: &Map<String, Value>,
    write: bool,
    model_name: &str,
    tags_added: u64,
) -> Value {
    let mut ordered = Vec::with_capacity(ids.len());
    let mut succeeded = 0u64;
    let mut failed = 0u64;
    for id in ids {
        if let Some(item) = items.get(&id.to_string()) {
            if item.get("status").and_then(Value::as_str) == Some("succeeded") {
                succeeded += 1;
            } else {
                failed += 1;
            }
            ordered.push(item.clone());
        }
    }
    json!({
        "model": model_name,
        "write": write,
        "total": ids.len(),
        "succeeded": succeeded,
        "failed": failed,
        "tags_added": tags_added,
        "items": ordered,
    })
}

pub fn run_autotag_readonly(global: &GlobalOptions, args: &AutotagArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let selection = select_tagger_model(&resolved.data_dir, args.model.as_deref())?;
    let tagger =
        Wd14Tagger::load(&selection.model_path, &selection.tags_path).map_err(|error| {
            CliError::domain(
                "model_load_failed",
                format!("failed to load tagger model '{}': {error}", selection.name),
            )
        })?;
    let config = tagger_config(
        args.threshold.unwrap_or(DEFAULT_GENERAL_THRESHOLD),
        args.character_threshold
            .unwrap_or(DEFAULT_CHARACTER_THRESHOLD),
    );
    let mut items = Map::new();
    for id in &args.ids {
        let item = match db.get_file_by_id(*id)? {
            Some(file) => autotag_item_for(&db, &tagger, &config, false, &file),
            None => autotag_failed_item(
                *id,
                None,
                "file_not_found",
                &format!("no file with id {id}"),
            ),
        };
        items.insert(id.to_string(), item);
    }
    Ok(autotag_summary(
        &args.ids,
        &items,
        false,
        &selection.name,
        0,
    ))
}

pub fn run_autotag(
    global: &GlobalOptions,
    args: &AutotagArgs,
    mode: RunMode,
) -> Result<Value, CliError> {
    if global.read_only {
        if args.write {
            return Err(CliError::refused(
                "read_only",
                "autotag --write modifies tags and is refused with --read-only",
            ));
        }
        if !matches!(mode, RunMode::Inline) {
            return Err(CliError::refused(
                "read_only",
                "autotag --detach records a job and is refused with --read-only; run inline predictions instead",
            ));
        }
        return run_autotag_readonly(global, args);
    }

    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let selection = select_tagger_model(&resolved.data_dir, args.model.as_deref())?;
    drop(db);
    let params = json!({
        "file_ids": args.ids,
        "model": {
            "name": selection.name,
            "model_path": selection.model_path.to_string_lossy().to_string(),
            "tags_path": selection.tags_path.to_string_lossy().to_string(),
        },
        "general_threshold": args.threshold.unwrap_or(DEFAULT_GENERAL_THRESHOLD),
        "character_threshold": args.character_threshold.unwrap_or(DEFAULT_CHARACTER_THRESHOLD),
        "write": args.write,
    });
    output_ops::submit_output_job(global, "autotag", params, mode)
}

pub fn run_autotag_job(db: &Database, job: &JobRecord) -> Result<OutputJobOutcome, String> {
    let params = job
        .params
        .as_ref()
        .ok_or_else(|| "autotag job has no parameters".to_string())?;
    let ids: Vec<i64> = params
        .get("file_ids")
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    if ids.is_empty() || ids.len() > MAX_ITEMS_PER_CALL {
        return Err("autotag job requires 1 to 10000 file ids".to_string());
    }
    let model = params
        .get("model")
        .ok_or_else(|| "autotag job is missing model".to_string())?;
    let model_name = model
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("wd14")
        .to_string();
    let model_path = PathBuf::from(
        model
            .get("model_path")
            .and_then(Value::as_str)
            .ok_or_else(|| "autotag job is missing model_path".to_string())?,
    );
    let tags_path = PathBuf::from(
        model
            .get("tags_path")
            .and_then(Value::as_str)
            .ok_or_else(|| "autotag job is missing tags_path".to_string())?,
    );
    let write = params
        .get("write")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let general_threshold = params
        .get("general_threshold")
        .and_then(Value::as_f64)
        .unwrap_or(DEFAULT_GENERAL_THRESHOLD as f64) as f32;
    let character_threshold = params
        .get("character_threshold")
        .and_then(Value::as_f64)
        .unwrap_or(DEFAULT_CHARACTER_THRESHOLD as f64) as f32;

    let tagger = Wd14Tagger::load(&model_path, &tags_path)
        .map_err(|error| format!("failed to load tagger model '{model_name}': {error}"))?;
    let config = tagger_config(general_threshold, character_threshold);

    let checkpoint = job.checkpoint.clone().unwrap_or_else(|| json!({}));
    let mut items: Map<String, Value> = checkpoint
        .get("completed")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut tags_added_total = checkpoint
        .get("tags_added")
        .and_then(Value::as_u64)
        .unwrap_or(0);

    for (index, file_id) in ids.iter().enumerate() {
        let key = file_id.to_string();
        if items.contains_key(&key) {
            continue;
        }
        if storage_jobs::is_cancel_requested(db, &job.id).map_err(|error| error.to_string())? {
            let mut partial = autotag_summary(&ids, &items, write, &model_name, tags_added_total);
            if let Some(object) = partial.as_object_mut() {
                object.insert("canceled_before_completion".into(), json!(true));
            }
            return Ok(OutputJobOutcome::Cancelled(partial));
        }
        let item = match db
            .get_file_by_id(*file_id)
            .map_err(|error| error.to_string())?
        {
            Some(file) => autotag_item_for(db, &tagger, &config, write, &file),
            None => autotag_failed_item(
                *file_id,
                None,
                "file_not_found",
                &format!("no file with id {file_id}"),
            ),
        };
        tags_added_total += item.get("tags_added").and_then(Value::as_u64).unwrap_or(0);
        items.insert(key, item);
        let progress = json!({
            "stage": "autotagging",
            "current": index + 1,
            "total": ids.len(),
            "completed": items.len(),
        });
        let checkpoint = json!({
            "completed": items,
            "tags_added": tags_added_total,
        });
        storage_jobs::update_job_progress(db, &job.id, &progress, Some(&checkpoint))
            .map_err(|error| error.to_string())?;
    }

    Ok(OutputJobOutcome::Succeeded(autotag_summary(
        &ids,
        &items,
        write,
        &model_name,
        tags_added_total,
    )))
}

/// Probe helper used by the tests: counts stored embeddings for a model.
pub fn embedding_count(db: &Database, model_id: &str) -> Result<usize, CliError> {
    Ok(db.get_embedding_index_stats(model_id)?.0)
}
