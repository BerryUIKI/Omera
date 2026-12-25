//! M7 external generation record import (`metadata import <json>`).
//!
//! Imports generation metadata from an external JSON document for images
//! without embedded prompts. Records match an existing file by `file_id`,
//! `asset_id` or `content_sha256`; unmatched and ambiguous records are
//! reported per item. Existing embedded metadata is never overwritten unless
//! `--overwrite` is passed.

use std::collections::HashMap;
use std::io::Read;

use omera_domain::{ExtractedMetadata, ImageFile, MetadataFormat};
use omera_storage::Database;
use serde_json::{json, Value};

use crate::args::{Command, GlobalOptions, MetadataImportArgs};
use crate::error::CliError;
use crate::library::resolve;

const MAX_RECORDS: usize = 10_000;

fn parse_format(value: Option<&Value>) -> MetadataFormat {
    match value.and_then(Value::as_str) {
        Some(raw) => match raw.trim().to_ascii_lowercase().as_str() {
            "a1111" | "automatic1111" | "webui" => MetadataFormat::A1111,
            "invokeai" | "invoke" => MetadataFormat::InvokeAI,
            "novelai" => MetadataFormat::NovelAI,
            "sd" | "stable_diffusion" | "stablediffusion" => MetadataFormat::StableDiffusion,
            "fooocus" => MetadataFormat::Fooocus,
            "comfyui" | "comfy" => MetadataFormat::ComfyUI,
            "easydiffusion" => MetadataFormat::EasyDiffusion,
            "stableswarm" => MetadataFormat::StableSwarm,
            _ => MetadataFormat::Unspecified,
        },
        None => MetadataFormat::Unspecified,
    }
}

fn string_field(object: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    match object.get(key) {
        Some(Value::String(value)) => {
            let trimmed = value.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Some(Value::Number(value)) => Some(value.to_string()),
        _ => None,
    }
}

fn u32_field(object: &serde_json::Map<String, Value>, key: &str) -> Option<u32> {
    object
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
}

fn f64_field(object: &serde_json::Map<String, Value>, key: &str) -> Option<f64> {
    object.get(key).and_then(Value::as_f64)
}

/// Build `ExtractedMetadata` from a flat or nested generation record.
fn metadata_from_record(record: &serde_json::Map<String, Value>) -> ExtractedMetadata {
    let nested = record.get("metadata").and_then(Value::as_object);
    let source = nested.unwrap_or(record);
    ExtractedMetadata {
        format: parse_format(
            nested
                .and_then(|object| object.get("format"))
                .or_else(|| record.get("format")),
        ),
        parameters: string_field(source, "parameters"),
        raw: string_field(source, "raw"),
        prompt: string_field(source, "prompt"),
        negative_prompt: string_field(source, "negative_prompt")
            .or_else(|| string_field(source, "negativePrompt")),
        width: u32_field(source, "width"),
        height: u32_field(source, "height"),
        seed: string_field(source, "seed"),
        steps: u32_field(source, "steps"),
        cfg_scale: f64_field(source, "cfg_scale").or_else(|| f64_field(source, "cfg")),
        guidance_scale: f64_field(source, "guidance_scale"),
        distilled_cfg_scale: f64_field(source, "distilled_cfg_scale"),
        shift: f64_field(source, "shift"),
        schedule_type: string_field(source, "schedule_type"),
        clip_l_prompt: string_field(source, "clip_l_prompt"),
        t5xxl_prompt: string_field(source, "t5xxl_prompt"),
        sampler: string_field(source, "sampler"),
        model_name: string_field(source, "model_name").or_else(|| string_field(source, "model")),
        model_hash: string_field(source, "model_hash"),
        duration_seconds: f64_field(source, "duration_seconds"),
        fps: f64_field(source, "fps"),
        video_codec: string_field(source, "video_codec"),
    }
}

fn has_any_generation_field(metadata: &ExtractedMetadata) -> bool {
    metadata.prompt.is_some()
        || metadata.negative_prompt.is_some()
        || metadata.parameters.is_some()
        || metadata.raw.is_some()
        || metadata.model_name.is_some()
        || metadata.model_hash.is_some()
        || metadata.sampler.is_some()
        || metadata.seed.is_some()
        || metadata.steps.is_some()
        || metadata.cfg_scale.is_some()
        || metadata.guidance_scale.is_some()
        || metadata.distilled_cfg_scale.is_some()
        || metadata.shift.is_some()
        || metadata.schedule_type.is_some()
        || metadata.clip_l_prompt.is_some()
        || metadata.t5xxl_prompt.is_some()
        || metadata.width.is_some()
        || metadata.height.is_some()
        || metadata.duration_seconds.is_some()
        || metadata.fps.is_some()
        || metadata.video_codec.is_some()
}

fn has_meaningful_existing(metadata: Option<&ExtractedMetadata>) -> bool {
    metadata.is_some_and(|existing| {
        has_any_generation_field(existing)
            && (existing.prompt.is_some()
                || existing.parameters.is_some()
                || existing.model_name.is_some()
                || existing.sampler.is_some()
                || existing.seed.is_some())
    })
}

/// Merge an imported record over an existing metadata value. Fields present in
/// the record win; other existing fields are preserved.
fn merge_metadata(
    existing: Option<&ExtractedMetadata>,
    imported: &ExtractedMetadata,
) -> ExtractedMetadata {
    let mut merged = existing.cloned().unwrap_or_default();
    if imported.format != MetadataFormat::Unspecified {
        merged.format = imported.format;
    }
    macro_rules! merge_field {
        ($field:ident) => {
            if imported.$field.is_some() {
                merged.$field = imported.$field.clone();
            }
        };
    }
    merge_field!(parameters);
    merge_field!(raw);
    merge_field!(prompt);
    merge_field!(negative_prompt);
    merge_field!(width);
    merge_field!(height);
    merge_field!(seed);
    merge_field!(steps);
    merge_field!(cfg_scale);
    merge_field!(guidance_scale);
    merge_field!(distilled_cfg_scale);
    merge_field!(shift);
    merge_field!(schedule_type);
    merge_field!(clip_l_prompt);
    merge_field!(t5xxl_prompt);
    merge_field!(sampler);
    merge_field!(model_name);
    merge_field!(model_hash);
    merge_field!(duration_seconds);
    merge_field!(fps);
    merge_field!(video_codec);
    merged
}

fn read_input(path: &str) -> Result<Vec<u8>, CliError> {
    if path == "-" {
        let mut bytes = Vec::new();
        std::io::stdin()
            .read_to_end(&mut bytes)
            .map_err(|error| CliError::domain("io_error", format!("cannot read stdin: {error}")))?;
        return Ok(bytes);
    }
    std::fs::read(path).map_err(|error| {
        CliError::domain(
            "io_error",
            format!("cannot read metadata import file '{path}': {error}"),
        )
    })
}

/// Accept either a top-level array of records or `{ "records": [...] }` /
/// `{ "items": [...] }`.
fn extract_records(document: Value) -> Result<Vec<Value>, CliError> {
    match document {
        Value::Array(records) => Ok(records),
        Value::Object(mut object) => {
            if let Some(records) = object
                .remove("records")
                .or_else(|| object.remove("items"))
                .or_else(|| object.remove("assets"))
            {
                return records.as_array().cloned().ok_or_else(|| {
                    CliError::domain("invalid_metadata_import", "records must be a JSON array")
                });
            }
            if object.contains_key("prompt")
                || object.contains_key("metadata")
                || object.contains_key("file_id")
                || object.contains_key("asset_id")
                || object.contains_key("content_sha256")
            {
                return Ok(vec![Value::Object(object)]);
            }
            Err(CliError::domain(
                "invalid_metadata_import",
                "expected a JSON array of records, an object with 'records', or a single record",
            ))
        }
        _ => Err(CliError::domain(
            "invalid_metadata_import",
            "expected a JSON array of records or an object with 'records'",
        )),
    }
}

fn lookup_by_hash(db: &Database, hash: &str) -> Result<Vec<ImageFile>, CliError> {
    let mut stmt = db
        .connection()
        .prepare_cached(
            "SELECT id FROM files WHERE content_hash = ?1 AND missing_at IS NULL ORDER BY id",
        )
        .map_err(|error| CliError::domain("database_error", error.to_string()))?;
    let ids: Vec<i64> = stmt
        .query_map([hash], |row| row.get::<_, i64>(0))
        .map_err(|error| CliError::domain("database_error", error.to_string()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| CliError::domain("database_error", error.to_string()))?;
    let mut files = Vec::new();
    for id in ids {
        if let Some(file) = db.get_file_by_id(id)? {
            files.push(file);
        }
    }
    Ok(files)
}

fn resolve_record_target(
    db: &Database,
    record: &serde_json::Map<String, Value>,
) -> Result<Result<ImageFile, (&'static str, String)>, CliError> {
    if let Some(file_id) = record.get("file_id").and_then(Value::as_i64) {
        return Ok(match db.get_file_by_id(file_id)? {
            Some(file) => Ok(file),
            None => Err(("unmatched", format!("no file with id {file_id}"))),
        });
    }
    if let Some(asset_id) = record.get("asset_id").and_then(Value::as_str) {
        return Ok(match db.get_file_by_asset_id(asset_id)? {
            Some(file) => Ok(file),
            None => Err(("unmatched", format!("no asset with id '{asset_id}'"))),
        });
    }
    if let Some(hash) = record.get("content_sha256").and_then(Value::as_str) {
        let matches = lookup_by_hash(db, hash)?;
        return Ok(match matches.len() {
            0 => Err(("unmatched", format!("no file with content_sha256 '{hash}'"))),
            1 => Ok(matches.into_iter().next().expect("one match")),
            _ => Err((
                "ambiguous",
                format!("{} files share content_sha256 '{hash}'", matches.len()),
            )),
        });
    }
    Ok(Err((
        "unmatched",
        "record has no file_id, asset_id or content_sha256".to_string(),
    )))
}

fn execute_import(
    db: &Database,
    args: &MetadataImportArgs,
    records: Vec<Value>,
) -> Result<Value, CliError> {
    if records.len() > MAX_RECORDS {
        return Err(CliError::payload_too_large(format!(
            "metadata import accepts at most {MAX_RECORDS} records per call"
        )));
    }
    let mut matched = 0usize;
    let mut imported = 0usize;
    let mut skipped_existing = 0usize;
    let mut unmatched = 0usize;
    let mut ambiguous = 0usize;
    let mut invalid = 0usize;
    let mut items = Vec::with_capacity(records.len());
    let mut updated_assets: HashMap<i64, ()> = HashMap::new();

    for (index, record) in records.iter().enumerate() {
        let Some(object) = record.as_object() else {
            invalid += 1;
            items.push(json!({
                "index": index,
                "status": "invalid",
                "reason": "record_not_object",
            }));
            continue;
        };
        let metadata = metadata_from_record(object);
        if !has_any_generation_field(&metadata) {
            invalid += 1;
            items.push(json!({
                "index": index,
                "status": "invalid",
                "reason": "no_metadata_fields",
            }));
            continue;
        }
        let has_target = object.get("file_id").and_then(Value::as_i64).is_some()
            || object.get("asset_id").and_then(Value::as_str).is_some()
            || object
                .get("content_sha256")
                .and_then(Value::as_str)
                .is_some();
        if !has_target {
            invalid += 1;
            items.push(json!({
                "index": index,
                "status": "invalid",
                "reason": "no_target_key",
            }));
            continue;
        }
        let target = match resolve_record_target(db, object)? {
            Ok(file) => file,
            Err((reason, message)) => {
                if reason == "ambiguous" {
                    ambiguous += 1;
                } else {
                    unmatched += 1;
                }
                items.push(json!({
                    "index": index,
                    "status": reason,
                    "message": message,
                    "file_id": object.get("file_id").cloned().unwrap_or(Value::Null),
                    "asset_id": object.get("asset_id").cloned().unwrap_or(Value::Null),
                    "content_sha256": object.get("content_sha256").cloned().unwrap_or(Value::Null),
                }));
                continue;
            }
        };
        let file_id = target.id.unwrap_or_default();
        matched += 1;
        let existing_has_metadata = has_meaningful_existing(target.metadata.as_ref());
        if existing_has_metadata && !args.overwrite {
            skipped_existing += 1;
            items.push(json!({
                "index": index,
                "status": "skipped_existing",
                "file_id": file_id,
                "asset_id": object.get("asset_id").cloned().unwrap_or(Value::Null),
            }));
            continue;
        }
        if args.dry_run {
            imported += 1;
            items.push(json!({
                "index": index,
                "status": "would_import",
                "file_id": file_id,
                "asset_id": object.get("asset_id").cloned().unwrap_or(Value::Null),
                "fields": metadata_field_names(&metadata),
            }));
            continue;
        }
        let merged = merge_metadata(target.metadata.as_ref(), &metadata);
        let is_nsfw = omera_metadata::detect_nsfw_from_metadata(&merged);
        db.set_file_metadata(file_id, Some(&merged), Some(is_nsfw))?;
        updated_assets.insert(file_id, ());
        imported += 1;
        items.push(json!({
            "index": index,
            "status": "imported",
            "file_id": file_id,
            "asset_id": object.get("asset_id").cloned().unwrap_or(Value::Null),
            "fields": metadata_field_names(&metadata),
            "overwrote_existing": existing_has_metadata,
        }));
    }

    Ok(json!({
        "dry_run": args.dry_run,
        "overwrite": args.overwrite,
        "records": records.len(),
        "matched": matched,
        "imported": imported,
        "skipped_existing": skipped_existing,
        "unmatched": unmatched,
        "ambiguous": ambiguous,
        "invalid": invalid,
        "changed": updated_assets.len(),
        "items": items,
    }))
}

fn metadata_field_names(metadata: &ExtractedMetadata) -> Vec<&'static str> {
    let mut fields = Vec::new();
    let mut push = |name: &'static str, present: bool| {
        if present {
            fields.push(name);
        }
    };
    push("prompt", metadata.prompt.is_some());
    push("negative_prompt", metadata.negative_prompt.is_some());
    push("parameters", metadata.parameters.is_some());
    push("raw", metadata.raw.is_some());
    push("model_name", metadata.model_name.is_some());
    push("model_hash", metadata.model_hash.is_some());
    push("sampler", metadata.sampler.is_some());
    push("seed", metadata.seed.is_some());
    push("steps", metadata.steps.is_some());
    push("cfg_scale", metadata.cfg_scale.is_some());
    push("width", metadata.width.is_some());
    push("height", metadata.height.is_some());
    fields
}

pub fn execute(global: &GlobalOptions, command: &Command) -> Result<Value, CliError> {
    let Command::MetadataImport(args) = command else {
        return Err(CliError::usage("not a metadata command"));
    };
    if global.read_only && !args.dry_run {
        return Err(CliError::refused(
            "read_only",
            "metadata import is refused with --read-only unless --dry-run is passed",
        ));
    }
    let bytes = read_input(&args.path)?;
    let document: Value = serde_json::from_slice(&bytes)
        .map_err(|error| CliError::domain("invalid_metadata_import", error.to_string()))?;
    let records = extract_records(document)?;
    let resolved = resolve(global)?;
    let db = if args.dry_run {
        resolved.open_read_only()?
    } else {
        resolved.open_read_write()?
    };
    execute_import(&db, args, records)
}

/// Shared MCP entry point: import a list of record objects from a tool call.
pub fn import_records_value(
    global: &GlobalOptions,
    records: Vec<Value>,
    overwrite: bool,
    dry_run: bool,
) -> Result<Value, CliError> {
    if global.read_only && !dry_run {
        return Err(CliError::refused(
            "read_only",
            "metadata import is refused with --read-only unless dry_run is true",
        ));
    }
    let resolved = resolve(global)?;
    let db = if dry_run {
        resolved.open_read_only()?
    } else {
        resolved.open_read_write()?
    };
    execute_import(
        &db,
        &MetadataImportArgs {
            path: "<mcp>".to_string(),
            overwrite,
            dry_run,
        },
        records,
    )
}
