//! M7+ version management: list history, add versions, mark final, compare.
//!
//! Version groups are keyed by stable `asset_id` values, so history survives
//! rescans, moves and manifest import. `versions compare` reuses the shared
//! comparison semantics from `relations::compare_files_value`.

use std::collections::HashMap;

use omera_storage::versions::{AssetVersion, VersionError};
use omera_storage::Database;
use serde_json::{json, Value};

use crate::args::{
    Command, CompareArgs, GlobalOptions, VersionAddArgs, VersionTargetArgs, VersionsListArgs,
};
use crate::error::CliError;
use crate::library::resolve;
use crate::relations::compare_files_value;

fn version_error(error: VersionError) -> CliError {
    match error {
        VersionError::AssetNotFound(asset) => {
            CliError::not_found("file_not_found", format!("no asset with id '{asset}'"))
        }
        VersionError::SelfVersion => {
            CliError::domain("self_version", "an asset cannot be a version of itself")
        }
        VersionError::AlreadyInGroup(group) => CliError::conflict(
            "version_exists",
            format!("asset is already a version in group {group}"),
        ),
        VersionError::NotInGroup(asset) => CliError::not_found(
            "version_not_found",
            format!("asset '{asset}' is not a member of any version group"),
        ),
        VersionError::Database(message) => CliError::domain("database_error", message),
    }
}

fn require_file(db: &Database, id: i64) -> Result<omera_domain::ImageFile, CliError> {
    db.get_file_by_id(id)?
        .ok_or_else(|| CliError::not_found("file_not_found", format!("no file with id {id}")))
}

fn asset_id_for(db: &Database, file_id: i64) -> Result<String, CliError> {
    db.file_asset_identities(&[file_id])?
        .remove(&file_id)
        .and_then(|identity| identity.asset_id)
        .ok_or_else(|| CliError::domain("invalid_state", "file has no persistent asset id"))
}

pub fn execute(global: &GlobalOptions, command: &Command) -> Result<Value, CliError> {
    match command {
        Command::VersionsList(args) => versions_list(global, args),
        Command::VersionsAdd(args) => {
            if global.read_only {
                return Err(CliError::refused(
                    "read_only",
                    "versions add is refused with --read-only",
                ));
            }
            versions_add(global, args)
        }
        Command::VersionsFinal(args) => {
            if global.read_only {
                return Err(CliError::refused(
                    "read_only",
                    "versions final is refused with --read-only",
                ));
            }
            versions_final(global, args)
        }
        Command::VersionsUnmark(args) => {
            if global.read_only {
                return Err(CliError::refused(
                    "read_only",
                    "versions unmark is refused with --read-only",
                ));
            }
            versions_unmark(global, args)
        }
        Command::VersionsRemove(args) => {
            if global.read_only {
                return Err(CliError::refused(
                    "read_only",
                    "versions remove is refused with --read-only",
                ));
            }
            versions_remove(global, args)
        }
        Command::VersionsCompare(args) => versions_compare(global, args),
        _ => Err(CliError::usage("not a version command")),
    }
}

fn version_entry(db: &Database, version: &AssetVersion) -> Result<Value, CliError> {
    let file = db.get_file_by_asset_id(&version.asset_id)?;
    Ok(json!({
        "asset_id": version.asset_id,
        "group_id": version.group_id,
        "label": version.label,
        "is_final": version.is_final,
        "created_at": version.created_at,
        "updated_at": version.updated_at,
        "file_id": file.as_ref().and_then(|file| file.id),
        "path": file.as_ref().map(|file| file.path.clone()),
        "is_nsfw": file.as_ref().map(|file| file.is_nsfw).unwrap_or(false),
        "container": file.as_ref().map(|file| file.container.id()),
        "size_bytes": file.as_ref().map(|file| file.size_bytes),
        "content_sha256": file.as_ref().and_then(|file| file.content_hash.clone()),
    }))
}

fn versions_list(global: &GlobalOptions, args: &VersionsListArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let file = require_file(&db, args.file_id)?;
    let asset_id = asset_id_for(&db, args.file_id)?;
    let own = db.get_asset_version(&asset_id)?;
    let group_id = own.as_ref().map(|version| version.group_id.clone());
    let members = match &group_id {
        Some(group_id) => db.list_asset_versions(group_id)?,
        None => Vec::new(),
    };
    let mut visible = Vec::new();
    let mut nsfw_excluded = 0usize;
    for member in &members {
        let is_self = member.asset_id == asset_id;
        let other = db.get_file_by_asset_id(&member.asset_id)?;
        if !is_self && other.as_ref().is_some_and(|file| file.is_nsfw) && !args.include_nsfw {
            nsfw_excluded += 1;
            continue;
        }
        let mut entry = version_entry(&db, member)?;
        if let Some(object) = entry.as_object_mut() {
            object.insert("is_current".into(), json!(is_self));
        }
        visible.push(entry);
    }
    let final_asset_id = visible
        .iter()
        .find(|entry| entry["is_final"] == true)
        .and_then(|entry| entry["asset_id"].as_str())
        .map(str::to_string);
    Ok(json!({
        "file_id": args.file_id,
        "asset_id": asset_id,
        "group_id": group_id,
        "in_group": group_id.is_some(),
        "is_final": own.as_ref().map(|version| version.is_final).unwrap_or(false),
        "label": own.as_ref().and_then(|version| version.label.clone()),
        "final_asset_id": final_asset_id,
        "versions": visible,
        "total": visible.len(),
        "nsfw_excluded": nsfw_excluded,
        "path": file.path,
    }))
}

fn versions_add(global: &GlobalOptions, args: &VersionAddArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    let anchor_file = require_file(&db, args.anchor_id)?;
    let member_file = require_file(&db, args.file_id)?;
    let anchor_asset = asset_id_for(&db, args.anchor_id)?;
    let member_asset = asset_id_for(&db, args.file_id)?;
    let version = db
        .add_asset_version(&anchor_asset, &member_asset, args.label.as_deref())
        .map_err(version_error)?;
    Ok(json!({
        "version": version_entry(&db, &version)?,
        "anchor": {
            "file_id": args.anchor_id,
            "asset_id": anchor_asset,
            "path": anchor_file.path,
        },
        "member": {
            "file_id": args.file_id,
            "asset_id": member_asset,
            "path": member_file.path,
        },
    }))
}

fn versions_final(global: &GlobalOptions, args: &VersionTargetArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    let file = require_file(&db, args.file_id)?;
    let asset_id = asset_id_for(&db, args.file_id)?;
    let version = db.mark_final_version(&asset_id).map_err(version_error)?;
    Ok(json!({
        "final": version_entry(&db, &version)?,
        "file_id": args.file_id,
        "path": file.path,
        "group_id": version.group_id,
    }))
}

fn versions_unmark(global: &GlobalOptions, args: &VersionTargetArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    require_file(&db, args.file_id)?;
    let asset_id = asset_id_for(&db, args.file_id)?;
    let cleared = db.unmark_final_version(&asset_id).map_err(version_error)?;
    let version = db.get_asset_version(&asset_id)?;
    Ok(json!({
        "cleared": cleared,
        "file_id": args.file_id,
        "asset_id": asset_id,
        "version": version.as_ref().map(|version| version_entry(&db, version)).transpose()?,
    }))
}

fn versions_remove(global: &GlobalOptions, args: &VersionTargetArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    require_file(&db, args.file_id)?;
    let asset_id = asset_id_for(&db, args.file_id)?;
    let removed = db.remove_asset_version(&asset_id)?;
    if !removed {
        return Err(version_error(VersionError::NotInGroup(asset_id)));
    }
    Ok(json!({
        "removed": true,
        "file_id": args.file_id,
        "asset_id": asset_id,
        "files_deleted": 0,
    }))
}

/// `versions compare` is `compare` over a file and its group's final version
/// when only one id is given, or over explicit ids otherwise.
pub fn compare_for_versions(
    db: &Database,
    file_id: Option<i64>,
    ids: &[i64],
    include_raw: bool,
) -> Result<Value, CliError> {
    let resolved_ids: Vec<i64> = if !ids.is_empty() {
        ids.to_vec()
    } else if let Some(file_id) = file_id {
        let file = require_file(db, file_id)?;
        let asset_id = asset_id_for(db, file_id)?;
        let own = db.get_asset_version(&asset_id)?;
        let Some(own) = own else {
            return Err(CliError::not_found(
                "version_not_found",
                format!("file {file_id} is not a member of any version group"),
            ));
        };
        let members = db.list_asset_versions(&own.group_id)?;
        let other = members
            .iter()
            .find(|member| member.is_final && member.asset_id != asset_id)
            .or_else(|| members.iter().find(|member| member.asset_id != asset_id));
        let Some(other) = other else {
            return Err(CliError::not_found(
                "version_not_found",
                format!(
                    "version group of file {file_id} has no other member to compare with (path: {})",
                    file.path
                ),
            ));
        };
        let other_file = db.get_file_by_asset_id(&other.asset_id)?.ok_or_else(|| {
            CliError::not_found(
                "file_not_found",
                format!("version asset '{}' has no local file row", other.asset_id),
            )
        })?;
        vec![file_id, other_file.id.unwrap_or_default()]
    } else {
        return Err(CliError::usage("versions compare requires <ID> or <ID...>"));
    };
    compare_files_value(db, &resolved_ids, include_raw)
}

/// Version metadata for the given assets, keyed by asset id (manifests).
pub fn manifest_versions(
    db: &Database,
    asset_ids: &[String],
) -> Result<HashMap<String, Value>, CliError> {
    let versions = db.asset_versions_for(asset_ids)?;
    let mut result = HashMap::new();
    for (asset_id, version) in versions {
        result.insert(
            asset_id,
            json!({
                "group_id": version.group_id,
                "label": version.label,
                "is_final": version.is_final,
            }),
        );
    }
    Ok(result)
}

/// Restore version rows from a portable manifest.
pub fn import_manifest_versions(
    db: &Database,
    rows: &[Value],
    dry_run: bool,
) -> Result<(usize, usize), CliError> {
    let mut parsed = Vec::new();
    for row in rows {
        let Some(asset_id) = row.get("asset_id").and_then(Value::as_str) else {
            continue;
        };
        let Some(group_id) = row.get("group_id").and_then(Value::as_str) else {
            continue;
        };
        parsed.push(AssetVersion {
            asset_id: asset_id.to_string(),
            group_id: group_id.to_string(),
            label: row.get("label").and_then(Value::as_str).map(str::to_string),
            is_final: row
                .get("is_final")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            created_at: String::new(),
            updated_at: String::new(),
        });
    }
    let (restored, skipped) = db.import_asset_versions(&parsed, dry_run)?;
    Ok((restored, skipped))
}

fn versions_compare(global: &GlobalOptions, args: &CompareArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    if args.ids.len() == 1 {
        compare_for_versions(&db, Some(args.ids[0]), &[], args.include_raw)
    } else {
        compare_for_versions(&db, None, &args.ids, args.include_raw)
    }
}

/// Helper shared with the MCP `compare_versions` tool: compare explicit ids or
/// a file against its final/other group member.
pub fn compare_versions(
    global: &GlobalOptions,
    file_id: Option<i64>,
    ids: &[i64],
    include_raw: bool,
) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    compare_for_versions(&db, file_id, ids, include_raw)
}
