//! M8+ IP character taxonomy commands (`taxonomy list|values|set|clear`).
//!
//! Structured attributes (character, costume, expression, action, style) are
//! stored per stable `asset_id` alongside tags/smart albums and exposed as
//! `character:`/`costume:`/`expression:`/`action:`/`style:` search tokens.

use std::collections::HashMap;

use omera_domain::{AssetTaxonomy, TaxonomyDimension};
use omera_storage::Database;
use serde_json::{json, Value};

use crate::args::{
    Command, GlobalOptions, TaxonomyClearArgs, TaxonomyListArgs, TaxonomySetArgs,
    TaxonomyValuesArgs,
};
use crate::error::CliError;
use crate::library::resolve;

fn taxonomy_json(taxonomy: Option<&AssetTaxonomy>) -> Value {
    match taxonomy {
        Some(taxonomy) => json!({
            "asset_id": taxonomy.asset_id,
            "character": taxonomy.character,
            "costume": taxonomy.costume,
            "expression": taxonomy.expression,
            "action": taxonomy.action,
            "style": taxonomy.style,
            "updated_at": taxonomy.updated_at,
        }),
        None => json!({
            "character": Value::Null,
            "costume": Value::Null,
            "expression": Value::Null,
            "action": Value::Null,
            "style": Value::Null,
        }),
    }
}

fn asset_id_for(db: &Database, file_id: i64) -> Result<Option<String>, CliError> {
    Ok(db
        .file_asset_identities(&[file_id])?
        .remove(&file_id)
        .and_then(|identity| identity.asset_id))
}

pub fn execute(global: &GlobalOptions, command: &Command) -> Result<Value, CliError> {
    match command {
        Command::TaxonomyList(args) => taxonomy_list(global, args),
        Command::TaxonomyValues(args) => taxonomy_values(global, args),
        Command::TaxonomySet(args) => {
            if global.read_only {
                return Err(CliError::refused(
                    "read_only",
                    "taxonomy set is refused with --read-only",
                ));
            }
            taxonomy_set(global, args)
        }
        Command::TaxonomyClear(args) => {
            if global.read_only {
                return Err(CliError::refused(
                    "read_only",
                    "taxonomy clear is refused with --read-only",
                ));
            }
            taxonomy_clear(global, args)
        }
        _ => Err(CliError::usage("not a taxonomy command")),
    }
}

fn taxonomy_list(global: &GlobalOptions, args: &TaxonomyListArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let file = db.get_file_by_id(args.file_id)?.ok_or_else(|| {
        CliError::not_found(
            "file_not_found",
            format!("no file with id {}", args.file_id),
        )
    })?;
    let asset_id = asset_id_for(&db, args.file_id)?;
    let taxonomy = match asset_id.as_deref() {
        Some(asset_id) => db.get_taxonomy(asset_id)?,
        None => None,
    };
    let mut data = taxonomy_json(taxonomy.as_ref());
    if let Some(object) = data.as_object_mut() {
        object.insert("file_id".into(), json!(args.file_id));
        object.insert("asset_id".into(), json!(asset_id));
        object.insert("path".into(), json!(file.path));
    }
    Ok(data)
}

fn taxonomy_values(global: &GlobalOptions, args: &TaxonomyValuesArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let values = db.list_taxonomy_values(args.dimension)?;
    Ok(json!({
        "dimension": args.dimension.map(|dimension| dimension.as_str()),
        "values": values,
        "total": values.len(),
    }))
}

fn taxonomy_set(global: &GlobalOptions, args: &TaxonomySetArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    let updates: Vec<(TaxonomyDimension, &str)> = [
        (TaxonomyDimension::Character, args.character.as_deref()),
        (TaxonomyDimension::Costume, args.costume.as_deref()),
        (TaxonomyDimension::Expression, args.expression.as_deref()),
        (TaxonomyDimension::Action, args.action.as_deref()),
        (TaxonomyDimension::Style, args.style.as_deref()),
    ]
    .into_iter()
    .filter_map(|(dimension, value)| value.map(|value| (dimension, value)))
    .collect();

    let mut items = Vec::with_capacity(args.ids.len());
    let mut changed = 0usize;
    let mut succeeded = 0usize;
    for file_id in &args.ids {
        let file = match db.get_file_by_id(*file_id)? {
            Some(file) => file,
            None => {
                items.push(json!({
                    "file_id": file_id,
                    "ok": false,
                    "error": { "code": "file_not_found", "message": format!("no file with id {file_id}") },
                }));
                continue;
            }
        };
        let Some(asset_id) = asset_id_for(&db, *file_id)? else {
            items.push(json!({
                "file_id": file_id,
                "ok": false,
                "error": { "code": "invalid_state", "message": "file has no persistent asset id" },
            }));
            continue;
        };
        let mut file_changed = false;
        for (dimension, value) in &updates {
            let before = db.get_taxonomy(&asset_id)?;
            let before_value = before
                .as_ref()
                .and_then(|taxonomy| taxonomy.get(*dimension))
                .map(str::to_string);
            let normalized = value.trim();
            let after_value = (!normalized.is_empty()).then(|| normalized.to_string());
            db.set_taxonomy_dimension(&asset_id, *dimension, Some(value))?;
            if before_value != after_value {
                file_changed = true;
            }
        }
        if file_changed {
            changed += 1;
        }
        succeeded += 1;
        let taxonomy = db.get_taxonomy(&asset_id)?;
        items.push(json!({
            "file_id": file_id,
            "ok": true,
            "changed": file_changed,
            "asset_id": asset_id,
            "path": file.path,
            "taxonomy": taxonomy_json(taxonomy.as_ref()),
        }));
    }
    Ok(json!({
        "matched": args.ids.len(),
        "succeeded": succeeded,
        "failed": args.ids.len() - succeeded,
        "changed": changed,
        "items": items,
    }))
}

fn taxonomy_clear(global: &GlobalOptions, args: &TaxonomyClearArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    let dimensions: Vec<TaxonomyDimension> = match args.dimension {
        Some(dimension) => vec![dimension],
        None => TaxonomyDimension::ALL.to_vec(),
    };
    let mut items = Vec::with_capacity(args.ids.len());
    let mut changed = 0usize;
    let mut succeeded = 0usize;
    for file_id in &args.ids {
        if db.get_file_by_id(*file_id)?.is_none() {
            items.push(json!({
                "file_id": file_id,
                "ok": false,
                "error": { "code": "file_not_found", "message": format!("no file with id {file_id}") },
            }));
            continue;
        }
        let Some(asset_id) = asset_id_for(&db, *file_id)? else {
            items.push(json!({
                "file_id": file_id,
                "ok": false,
                "error": { "code": "invalid_state", "message": "file has no persistent asset id" },
            }));
            continue;
        };
        let before = db.get_taxonomy(&asset_id)?;
        let had_value = before.as_ref().is_some_and(|taxonomy| {
            dimensions
                .iter()
                .any(|dimension| taxonomy.get(*dimension).is_some())
        });
        for dimension in &dimensions {
            db.set_taxonomy_dimension(&asset_id, *dimension, None)?;
        }
        if had_value {
            changed += 1;
        }
        succeeded += 1;
        let taxonomy = db.get_taxonomy(&asset_id)?;
        items.push(json!({
            "file_id": file_id,
            "ok": true,
            "changed": had_value,
            "asset_id": asset_id,
            "taxonomy": taxonomy_json(taxonomy.as_ref()),
        }));
    }
    Ok(json!({
        "matched": args.ids.len(),
        "succeeded": succeeded,
        "failed": args.ids.len() - succeeded,
        "changed": changed,
        "dimension": args.dimension.map(|dimension| dimension.as_str()),
        "items": items,
    }))
}

/// Taxonomy rows for a set of files keyed by file id (used by manifest and
/// DTO enrichment where file ids, not asset ids, are in hand).
pub fn taxonomies_by_file(
    db: &Database,
    file_ids: &[i64],
) -> Result<HashMap<i64, AssetTaxonomy>, CliError> {
    let identities = db.file_asset_identities(file_ids)?;
    let asset_ids: Vec<String> = identities
        .values()
        .filter_map(|identity| identity.asset_id.clone())
        .collect();
    let taxonomies = db.taxonomies_for(&asset_ids)?;
    let mut result = HashMap::new();
    for (file_id, identity) in identities {
        if let Some(asset_id) = identity.asset_id {
            if let Some(taxonomy) = taxonomies.get(&asset_id) {
                result.insert(file_id, taxonomy.clone());
            }
        }
    }
    Ok(result)
}
