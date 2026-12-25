//! M7 explicit asset relations, `related` view and metadata compare.
//!
//! Relations are stored against stable `asset_id` values so they survive
//! rescans, renames and moves. `related` merges stack members with explicit
//! relations; `compare` is the shared metadata/parameter diff used by both the
//! CLI and MCP `compare_files`.

use std::collections::BTreeMap;

use omera_domain::{FileRelation, ImageFile, RelationKind};
use omera_storage::relations::RelationError;
use omera_storage::Database;
use serde_json::{json, Map, Value};

use crate::args::{
    Command, CompareArgs, GlobalOptions, RelatedArgs, RelationAddArgs, RelationRemoveArgs,
    RelationsListArgs,
};
use crate::commands;
use crate::error::CliError;
use crate::library::resolve;

const MAX_COMPARE_FILES: usize = 10;

fn relation_error(error: RelationError) -> CliError {
    match error {
        RelationError::AssetNotFound(asset) => {
            CliError::not_found("file_not_found", format!("no asset with id '{asset}'"))
        }
        RelationError::SelfRelation => {
            CliError::domain("self_relation", "an asset cannot be related to itself")
        }
        RelationError::Duplicate { kind } => CliError::conflict(
            "relation_exists",
            format!("a '{kind}' relation already exists between these assets"),
        ),
        RelationError::NotFound(id) => {
            CliError::not_found("relation_not_found", format!("no relation with id {id}"))
        }
        RelationError::Database(message) => CliError::domain("database_error", message),
    }
}

pub fn execute(global: &GlobalOptions, command: &Command) -> Result<Value, CliError> {
    match command {
        Command::Related(args) => related(global, args),
        Command::RelationsAdd(args) => {
            if global.read_only {
                return Err(CliError::refused(
                    "read_only",
                    "relations add is refused with --read-only",
                ));
            }
            relations_add(global, args)
        }
        Command::RelationsRemove(args) => {
            if global.read_only {
                return Err(CliError::refused(
                    "read_only",
                    "relations remove is refused with --read-only",
                ));
            }
            relations_remove(global, args)
        }
        Command::RelationsList(args) => relations_list(global, args),
        Command::Compare(args) => compare(global, args),
        _ => Err(CliError::usage("not a relation command")),
    }
}

fn require_file(db: &Database, id: i64) -> Result<ImageFile, CliError> {
    db.get_file_by_id(id)?
        .ok_or_else(|| CliError::not_found("file_not_found", format!("no file with id {id}")))
}

fn asset_id_for(db: &Database, file_id: i64) -> Result<Option<String>, CliError> {
    Ok(db
        .file_asset_identities(&[file_id])?
        .remove(&file_id)
        .and_then(|identity| identity.asset_id))
}

fn relation_json(
    db: &Database,
    relation: &FileRelation,
    perspective_asset: &str,
) -> Result<Value, CliError> {
    let outgoing = relation.from_asset_id == perspective_asset;
    let other_asset = if outgoing {
        &relation.to_asset_id
    } else {
        &relation.from_asset_id
    };
    let other_file = db.get_file_by_asset_id(other_asset)?;
    let other_file_id = other_file.as_ref().and_then(|file| file.id);
    Ok(json!({
        "id": relation.id,
        "kind": relation.kind.as_str(),
        "direction": if outgoing { "outgoing" } else { "incoming" },
        "note": relation.note,
        "created_at": relation.created_at,
        "from_asset_id": relation.from_asset_id,
        "to_asset_id": relation.to_asset_id,
        "asset_id": other_asset,
        "file_id": other_file_id,
        "file_exists": other_file.is_some(),
        "is_nsfw": other_file.as_ref().map(|file| file.is_nsfw).unwrap_or(false),
    }))
}

pub fn related(global: &GlobalOptions, args: &RelatedArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let file = require_file(&db, args.file_id)?;
    let asset_id = asset_id_for(&db, args.file_id)?;

    // Stack members (existing M2 behavior), filtered by NSFW default.
    let mut stack_members = Vec::new();
    let mut stack_nsfw_excluded = 0usize;
    let mut stack_total = 0usize;
    let mut stack_truncated = false;
    if let Some(stack_id) = file.stack_id.clone() {
        let all_members = db.get_stack_members(&stack_id)?;
        let mut visible = Vec::new();
        for member in all_members {
            if member.is_nsfw && !args.include_nsfw {
                stack_nsfw_excluded += 1;
            } else {
                visible.push(member);
            }
        }
        stack_total = visible.len();
        stack_truncated = stack_total > crate::args::MAX_LIMIT;
        visible.truncate(crate::args::MAX_LIMIT);
        stack_members = commands::build_dtos(&db, visible, false)?;
    }

    // Explicit relations keyed by asset_id; survive rescans and moves.
    let relations = match asset_id.as_deref() {
        Some(asset_id) => db.list_relations_for_asset(asset_id)?,
        None => Vec::new(),
    };
    let mut relation_entries = Vec::new();
    let mut relation_nsfw_excluded = 0usize;
    for relation in &relations {
        let perspective = asset_id.as_deref().unwrap_or_default();
        let entry = relation_json(&db, relation, perspective)?;
        if entry["is_nsfw"] == true && !args.include_nsfw {
            relation_nsfw_excluded += 1;
            continue;
        }
        relation_entries.push(entry);
    }
    let relation_total = relation_entries.len();
    let relation_truncated = relation_total > crate::args::MAX_LIMIT;
    relation_entries.truncate(crate::args::MAX_LIMIT);

    Ok(json!({
        "file_id": args.file_id,
        "asset_id": asset_id,
        "stack_id": file.stack_id,
        "stack_order": file.stack_order,
        "members": stack_members,
        "total": stack_total,
        "nsfw_excluded": stack_nsfw_excluded,
        "truncated": stack_truncated,
        "relations": relation_entries,
        "relations_total": relation_total,
        "relations_nsfw_excluded": relation_nsfw_excluded,
        "relations_truncated": relation_truncated,
    }))
}

fn relations_add(global: &GlobalOptions, args: &RelationAddArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    let from_file = require_file(&db, args.from_id)?;
    let to_file = require_file(&db, args.to_id)?;
    let from_asset = asset_id_for(&db, args.from_id)?.ok_or_else(|| {
        CliError::domain("invalid_state", "source file has no persistent asset id")
    })?;
    let to_asset = asset_id_for(&db, args.to_id)?.ok_or_else(|| {
        CliError::domain("invalid_state", "target file has no persistent asset id")
    })?;
    let relation = db
        .create_relation(&from_asset, &to_asset, args.kind, args.note.as_deref())
        .map_err(relation_error)?;
    Ok(json!({
        "relation": relation,
        "from": { "file_id": args.from_id, "asset_id": from_asset, "path": from_file.path },
        "to": { "file_id": args.to_id, "asset_id": to_asset, "path": to_file.path },
    }))
}

fn relations_remove(global: &GlobalOptions, args: &RelationRemoveArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    if let Some(relation_id) = args.relation_id {
        let removed = db.delete_relation(relation_id)?;
        if !removed {
            return Err(CliError::not_found(
                "relation_not_found",
                format!("no relation with id {relation_id}"),
            ));
        }
        return Ok(json!({
            "removed": true,
            "relation_id": relation_id,
            "files_deleted": 0,
        }));
    }
    let (Some(from_id), Some(to_id), Some(kind)) = (args.from_id, args.to_id, args.kind) else {
        return Err(CliError::usage(
            "relations remove requires <RELATION-ID> or <FROM-ID> <TO-ID> --kind <kind>",
        ));
    };
    let from_asset = asset_id_for(&db, from_id)?.ok_or_else(|| {
        CliError::domain("invalid_state", "source file has no persistent asset id")
    })?;
    let to_asset = asset_id_for(&db, to_id)?.ok_or_else(|| {
        CliError::domain("invalid_state", "target file has no persistent asset id")
    })?;
    let removed = db.delete_relation_edge(&from_asset, &to_asset, kind)?;
    if !removed {
        return Err(CliError::not_found(
            "relation_not_found",
            format!(
                "no '{}' relation from file {from_id} to file {to_id}",
                kind.as_str()
            ),
        ));
    }
    Ok(json!({
        "removed": true,
        "from_asset_id": from_asset,
        "to_asset_id": to_asset,
        "kind": kind.as_str(),
        "files_deleted": 0,
    }))
}

fn relations_list(global: &GlobalOptions, args: &RelationsListArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let relations = if let Some(file_id) = args.file_id {
        let file = require_file(&db, file_id)?;
        let asset_id = asset_id_for(&db, file_id)?
            .ok_or_else(|| CliError::domain("invalid_state", "file has no persistent asset id"))?;
        let mut relations = db.list_relations_for_asset(&asset_id)?;
        relations.retain(|relation| {
            relation.from_asset_id == asset_id || relation.to_asset_id == asset_id
        });
        let _ = file;
        relations
    } else {
        db.list_all_relations()?
    };
    let entries: Vec<Value> = relations
        .iter()
        .map(|relation| {
            let from_file = db
                .get_file_by_asset_id(&relation.from_asset_id)?
                .and_then(|file| file.id);
            let to_file = db
                .get_file_by_asset_id(&relation.to_asset_id)?
                .and_then(|file| file.id);
            Ok(json!({
                "id": relation.id,
                "from_asset_id": relation.from_asset_id,
                "to_asset_id": relation.to_asset_id,
                "from_file_id": from_file,
                "to_file_id": to_file,
                "kind": relation.kind.as_str(),
                "note": relation.note,
                "created_at": relation.created_at,
            }))
        })
        .collect::<Result<Vec<_>, CliError>>()?;
    Ok(json!({
        "relations": entries,
        "total": entries.len(),
    }))
}

/// Shared metadata/parameter comparison used by `compare` and MCP
/// `compare_files`. Related versions compare exactly like any other files.
pub fn compare_files_value(
    db: &Database,
    file_ids: &[i64],
    include_raw: bool,
) -> Result<Value, CliError> {
    if file_ids.len() < 2 || file_ids.len() > MAX_COMPARE_FILES {
        return Err(CliError::usage(format!(
            "compare accepts between 2 and {MAX_COMPARE_FILES} file ids"
        )));
    }
    let mut files: Vec<ImageFile> = Vec::with_capacity(file_ids.len());
    for id in file_ids {
        files.push(require_file(db, *id)?);
    }
    let mut dtos = commands::build_dtos(db, files, true)?;
    if !include_raw {
        for dto in &mut dtos {
            if let Some(metadata) = dto.file.metadata.as_mut() {
                metadata.raw = None;
            }
        }
    }
    let json_files: Vec<Value> = dtos
        .iter()
        .map(serde_json::to_value)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| CliError::domain("serialization_error", error.to_string()))?;

    const TOP_LEVEL_FIELDS: &[&str] = &[
        "container",
        "size_bytes",
        "rating",
        "is_favorite",
        "is_nsfw",
        "content_sha256",
    ];
    let mut per_file: Vec<BTreeMap<String, Value>> = Vec::with_capacity(json_files.len());
    for file in &json_files {
        let mut fields = BTreeMap::new();
        for key in TOP_LEVEL_FIELDS {
            fields.insert(
                (*key).to_string(),
                file.get(*key).cloned().unwrap_or(Value::Null),
            );
        }
        if let Some(metadata) = file.get("metadata").and_then(Value::as_object) {
            for (key, value) in metadata {
                fields.insert(format!("metadata.{key}"), value.clone());
            }
        }
        per_file.push(fields);
    }

    let keys: std::collections::BTreeSet<String> = per_file
        .iter()
        .flat_map(|fields| fields.keys().cloned())
        .collect();
    let mut differences = Map::new();
    let mut equal_fields = Vec::new();
    for key in keys {
        let values: Vec<Value> = per_file
            .iter()
            .map(|fields| fields.get(&key).cloned().unwrap_or(Value::Null))
            .collect();
        let equal = values.windows(2).all(|pair| pair[0] == pair[1]);
        if equal {
            equal_fields.push(key);
        } else {
            differences.insert(key, Value::Array(values));
        }
    }
    let all_equal = differences.is_empty();
    Ok(json!({
        "files": json_files,
        "differences": Value::Object(differences),
        "equal_fields": equal_fields,
        "all_equal": all_equal,
    }))
}

fn compare(global: &GlobalOptions, args: &CompareArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    compare_files_value(&db, &args.ids, args.include_raw)
}

/// Relations touching the given asset ids, in portable manifest form.
pub fn manifest_relations(db: &Database, asset_ids: &[String]) -> Result<Vec<Value>, CliError> {
    if asset_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut relations = db.list_all_relations()?;
    relations.retain(|relation| {
        asset_ids
            .iter()
            .any(|asset| asset == &relation.from_asset_id || asset == &relation.to_asset_id)
    });
    Ok(relations
        .iter()
        .map(|relation| {
            json!({
                "from_asset_id": relation.from_asset_id,
                "to_asset_id": relation.to_asset_id,
                "kind": relation.kind.as_str(),
                "note": relation.note,
            })
        })
        .collect())
}

/// Restore manifest relations whose two assets resolve locally.
pub fn import_manifest_relations(
    db: &Database,
    relations: &[Value],
    dry_run: bool,
) -> Result<(usize, usize), CliError> {
    let mut imported = 0usize;
    let mut skipped = 0usize;
    for relation in relations {
        let Some(from) = relation.get("from_asset_id").and_then(Value::as_str) else {
            skipped += 1;
            continue;
        };
        let Some(to) = relation.get("to_asset_id").and_then(Value::as_str) else {
            skipped += 1;
            continue;
        };
        let Some(kind) = relation
            .get("kind")
            .and_then(Value::as_str)
            .and_then(RelationKind::parse)
        else {
            skipped += 1;
            continue;
        };
        if !db.asset_exists(from)? || !db.asset_exists(to)? || from == to {
            skipped += 1;
            continue;
        }
        let note = relation.get("note").and_then(Value::as_str);
        if dry_run {
            imported += 1;
            continue;
        }
        match db.create_relation(from, to, kind, note) {
            Ok(_) => imported += 1,
            Err(RelationError::Duplicate { .. }) => skipped += 1,
            Err(error) => return Err(relation_error(error)),
        }
    }
    Ok((imported, skipped))
}
