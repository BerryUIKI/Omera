//! Curation fields in portable manifests: tags, albums, ratings, favorites,
//! notes, NSFW flags, folder tags and stacks.
//!
//! Curation is keyed by stable `asset_id` (and `root_id` for folder tags) so
//! it survives rescans, moves and cross-device manifest import. Import is
//! additive for tag and album membership and idempotent: re-importing the same
//! manifest never duplicates tags, albums or memberships.

use std::collections::BTreeMap;

use omera_storage::{Database, FileAssetIdentity};
use serde::{Deserialize, Serialize};

use crate::error::CliError;

/// One tag definition in a portable manifest.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct ManifestTag {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// One album definition in a portable manifest.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct ManifestAlbum {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Per-asset curation keyed by stable `asset_id`.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct ManifestAssetCuration {
    pub asset_id: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub albums: Vec<String>,
    #[serde(default)]
    pub rating: Option<u8>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub nsfw: bool,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_id: Option<String>,
    #[serde(default)]
    pub stack_order: i32,
}

/// Folder-level tags keyed by stable `root_id`.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct ManifestFolderTags {
    pub root_id: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub inherit_tags: bool,
}

/// Counts reported by `libraries import-manifest` for curation restoration.
#[derive(Debug, Serialize, Default, Clone, PartialEq, Eq)]
pub struct CurationImportSummary {
    pub tags_created: usize,
    pub tags_existing: usize,
    pub albums_created: usize,
    pub albums_existing: usize,
    pub curation_imported: usize,
    pub curation_skipped: usize,
    pub folder_tags_imported: usize,
    pub folder_tags_skipped: usize,
    pub stacks_imported: usize,
    pub stacks_skipped: usize,
}

/// Export all tag definitions (name, color), ordered by name.
pub fn manifest_tags(db: &Database) -> Result<Vec<ManifestTag>, CliError> {
    Ok(db
        .list_tags()?
        .into_iter()
        .map(|tag| ManifestTag {
            name: tag.name,
            color: tag.color,
        })
        .collect())
}

/// Export all user album definitions (name, description), ordered by name.
pub fn manifest_albums(db: &Database) -> Result<Vec<ManifestAlbum>, CliError> {
    Ok(db
        .list_albums()?
        .into_iter()
        .map(|album| ManifestAlbum {
            name: album.name,
            description: album.description,
        })
        .collect())
}

/// Export per-asset curation for the given files. Rows with no curation at all
/// are omitted.
pub fn manifest_asset_curation(
    db: &Database,
    files: &[(i64, Option<String>)],
) -> Result<Vec<ManifestAssetCuration>, CliError> {
    let file_ids: Vec<i64> = files.iter().map(|(id, _)| *id).collect();
    let tag_memberships = db.tag_ids_for_files(&file_ids)?;
    let album_memberships = db.album_ids_for_files(&file_ids)?;
    let tag_names: BTreeMap<i64, String> = db
        .list_tags()?
        .into_iter()
        .map(|tag| (tag.id, tag.name))
        .collect();
    let album_names: BTreeMap<i64, String> = db
        .list_albums()?
        .into_iter()
        .map(|album| (album.id, album.name))
        .collect();
    let mut rows = Vec::new();
    for (file_id, asset_id) in files {
        let Some(asset_id) = asset_id.as_deref().filter(|value| !value.trim().is_empty()) else {
            continue;
        };
        let Some(file) = db.get_file_by_id(*file_id)? else {
            continue;
        };
        let mut tags: Vec<String> = tag_memberships
            .get(file_id)
            .into_iter()
            .flatten()
            .filter_map(|tag_id| tag_names.get(tag_id).cloned())
            .collect();
        tags.sort();
        let mut albums: Vec<String> = album_memberships
            .get(file_id)
            .into_iter()
            .flatten()
            .filter_map(|album_id| album_names.get(album_id).cloned())
            .collect();
        albums.sort();
        let has_curation = !tags.is_empty()
            || !albums.is_empty()
            || file.rating.is_some()
            || file.is_favorite
            || file.is_nsfw
            || file.notes.is_some()
            || file.stack_id.is_some();
        if !has_curation {
            continue;
        }
        rows.push(ManifestAssetCuration {
            asset_id: asset_id.to_string(),
            tags,
            albums,
            rating: file.rating,
            favorite: file.is_favorite,
            nsfw: file.is_nsfw,
            notes: file.notes,
            stack_id: file.stack_id,
            stack_order: file.stack_order,
        });
    }
    Ok(rows)
}

/// Export folder tags and the inheritance flag for folders that carry either.
pub fn manifest_folder_tags(db: &Database) -> Result<Vec<ManifestFolderTags>, CliError> {
    let folders = db.list_folders()?;
    let root_ids = db.folder_root_ids()?;
    let mut rows = Vec::new();
    for folder in folders {
        let Some(root_id) = root_ids.get(&folder.id) else {
            continue;
        };
        let tags: Vec<String> = db
            .list_folder_tags(folder.id)?
            .into_iter()
            .map(|tag| tag.name)
            .collect();
        if tags.is_empty() && !folder.inherit_tags {
            continue;
        }
        rows.push(ManifestFolderTags {
            root_id: root_id.clone(),
            tags,
            inherit_tags: folder.inherit_tags,
        });
    }
    rows.sort_by(|left, right| left.root_id.cmp(&right.root_id));
    Ok(rows)
}

/// Convert the curation arrays into the per-asset JSON rows used by
/// `export-manifest`.
pub fn curation_rows_for_assets(
    db: &Database,
    identities: &std::collections::HashMap<i64, FileAssetIdentity>,
    file_ids: &[i64],
) -> Result<Vec<ManifestAssetCuration>, CliError> {
    let pairs: Vec<(i64, Option<String>)> = file_ids
        .iter()
        .map(|id| {
            (
                *id,
                identities
                    .get(id)
                    .and_then(|identity| identity.asset_id.clone()),
            )
        })
        .collect();
    manifest_asset_curation(db, &pairs)
}

fn ensure_tag(
    db: &Database,
    name: &str,
    color: Option<&str>,
    dry_run: bool,
    summary: &mut CurationImportSummary,
) -> Result<Option<i64>, CliError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let existing = db.get_tag_by_name(trimmed)?;
    if let Some(tag) = existing {
        summary.tags_existing += 1;
        if !dry_run {
            if let Some(color) = color.map(str::trim).filter(|value| !value.is_empty()) {
                if tag.color.as_deref().unwrap_or("").trim().is_empty() {
                    db.set_tag_color(tag.id, Some(color))?;
                }
            }
        }
        return Ok(Some(tag.id));
    }
    summary.tags_created += 1;
    if dry_run {
        return Ok(None);
    }
    let color = color.map(str::trim).filter(|value| !value.is_empty());
    Ok(Some(db.get_or_create_tag(trimmed, color)?.id))
}

fn ensure_album(
    db: &Database,
    name: &str,
    description: Option<&str>,
    dry_run: bool,
    summary: &mut CurationImportSummary,
) -> Result<Option<i64>, CliError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let existing = db
        .list_albums()?
        .into_iter()
        .find(|album| album.name.eq_ignore_ascii_case(trimmed));
    if let Some(album) = existing {
        summary.albums_existing += 1;
        if !dry_run {
            if let Some(description) = description.map(str::trim).filter(|value| !value.is_empty())
            {
                if album.description.as_deref().unwrap_or("").trim().is_empty() {
                    db.set_album_description(album.id, Some(description))?;
                }
            }
        }
        return Ok(Some(album.id));
    }
    summary.albums_created += 1;
    if dry_run {
        return Ok(None);
    }
    let description = description.map(str::trim).filter(|value| !value.is_empty());
    Ok(Some(db.create_album(trimmed, description)?.id))
}

/// Inputs for restoring curation from a portable manifest.
pub struct CurationImport<'a> {
    pub tags: &'a [ManifestTag],
    pub albums: &'a [ManifestAlbum],
    pub asset_rows: &'a [ManifestAssetCuration],
    pub folder_tags: &'a [ManifestFolderTags],
    /// Asset ids the import resolves even though a dry run has not written
    /// their rows yet.
    pub dry_run_assets: &'a std::collections::HashSet<String>,
    /// Root ids the import resolves even though a dry run has not registered
    /// their folders yet.
    pub dry_run_roots: &'a std::collections::HashSet<String>,
}

/// Restore curation from a portable manifest. With `dry_run` nothing is
/// written and every count reports what would happen.
pub fn import_manifest_curation(
    db: &Database,
    input: &CurationImport<'_>,
    dry_run: bool,
) -> Result<CurationImportSummary, CliError> {
    let CurationImport {
        tags,
        albums,
        asset_rows,
        folder_tags,
        dry_run_assets,
        dry_run_roots,
    } = *input;
    let mut summary = CurationImportSummary::default();

    // Definitions first so empty tags and albums survive even with no members.
    let mut tag_ids: BTreeMap<String, i64> = BTreeMap::new();
    for tag in tags {
        let key = tag.name.trim().to_lowercase();
        if key.is_empty() {
            continue;
        }
        match ensure_tag(db, &tag.name, tag.color.as_deref(), dry_run, &mut summary)? {
            Some(id) => {
                tag_ids.insert(key, id);
            }
            // Dry-run does not write; remember the name so member rows do not
            // count the same tag as created again.
            None if dry_run => {
                tag_ids.insert(key, -1);
            }
            None => {}
        }
    }
    let mut album_ids: BTreeMap<String, i64> = BTreeMap::new();
    for album in albums {
        let key = album.name.trim().to_lowercase();
        if key.is_empty() {
            continue;
        }
        match ensure_album(
            db,
            &album.name,
            album.description.as_deref(),
            dry_run,
            &mut summary,
        )? {
            Some(id) => {
                album_ids.insert(key, id);
            }
            None if dry_run => {
                album_ids.insert(key, -1);
            }
            None => {}
        }
    }

    // Dry-run resolves the same asset rows the real run would touch, using the
    // asset ids already present in the library or the ones the dry-run import
    // reported it would resolve.
    let mut dry_run_resolved: Vec<&ManifestAssetCuration> = Vec::new();
    if dry_run {
        for row in asset_rows {
            if dry_run_assets.contains(&row.asset_id) || db.asset_exists(&row.asset_id)? {
                dry_run_resolved.push(row);
            } else {
                summary.curation_skipped += 1;
            }
        }
    }
    if dry_run {
        for row in &dry_run_resolved {
            summary.curation_imported += 1;
            for tag_name in &row.tags {
                let key = tag_name.trim().to_lowercase();
                if !key.is_empty() && !tag_ids.contains_key(&key) {
                    ensure_tag(db, tag_name, None, true, &mut summary)?;
                    tag_ids.insert(key, -1);
                }
            }
            for album_name in &row.albums {
                let key = album_name.trim().to_lowercase();
                if !key.is_empty() && !album_ids.contains_key(&key) {
                    ensure_album(db, album_name, None, true, &mut summary)?;
                    album_ids.insert(key, -1);
                }
            }
        }
        let mut dry_stacks: BTreeMap<&str, usize> = BTreeMap::new();
        for row in &dry_run_resolved {
            if let Some(stack_id) = row
                .stack_id
                .as_deref()
                .filter(|value| !value.trim().is_empty())
            {
                *dry_stacks.entry(stack_id).or_default() += 1;
            }
        }
        summary.stacks_imported = dry_stacks.len();
        let known_roots: std::collections::HashSet<String> = db
            .folder_root_ids()?
            .into_values()
            .chain(dry_run_roots.iter().cloned())
            .collect();
        for folder in folder_tags {
            if known_roots.contains(&folder.root_id) {
                summary.folder_tags_imported += 1;
                for tag_name in &folder.tags {
                    let key = tag_name.trim().to_lowercase();
                    if !key.is_empty() && !tag_ids.contains_key(&key) {
                        ensure_tag(db, tag_name, None, true, &mut summary)?;
                        tag_ids.insert(key, -1);
                    }
                }
            } else {
                summary.folder_tags_skipped += 1;
            }
        }
        return Ok(summary);
    }

    let mut resolved_assets: Vec<(i64, &ManifestAssetCuration)> = Vec::new();
    for row in asset_rows {
        let Some(file) = db.get_file_by_asset_id(&row.asset_id)? else {
            summary.curation_skipped += 1;
            continue;
        };
        let file_id = file.id.unwrap_or_default();
        summary.curation_imported += 1;
        if dry_run {
            continue;
        }
        for tag_name in &row.tags {
            let key = tag_name.trim().to_lowercase();
            let tag_id = match tag_ids.get(&key) {
                Some(id) => Some(*id),
                None => ensure_tag(db, tag_name, None, false, &mut summary)?,
            };
            if let Some(tag_id) = tag_id {
                db.tag_file(file_id, tag_id)?;
                tag_ids.insert(key, tag_id);
            }
        }
        for album_name in &row.albums {
            let key = album_name.trim().to_lowercase();
            let album_id = match album_ids.get(&key) {
                Some(id) => Some(*id),
                None => ensure_album(db, album_name, None, false, &mut summary)?,
            };
            if let Some(album_id) = album_id {
                // Missing rows are not hand-filed by design; the call is a
                // no-op for them.
                db.add_file_to_album(album_id, file_id)?;
                album_ids.insert(key, album_id);
            }
        }
        if let Some(rating) = row.rating {
            if (1..=10).contains(&rating) {
                db.set_file_rating(file_id, Some(rating))?;
            }
        } else {
            db.set_file_rating(file_id, None)?;
        }
        db.set_file_favorite(file_id, row.favorite)?;
        db.set_file_nsfw(file_id, row.nsfw)?;
        db.set_file_notes(file_id, row.notes.as_deref())?;
        resolved_assets.push((file_id, row));
    }

    // Stacks are restored after every member row so the whole group is known.
    let mut stacks: BTreeMap<String, Vec<(i32, i64)>> = BTreeMap::new();
    for (file_id, row) in &resolved_assets {
        if let Some(stack_id) = row
            .stack_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            stacks
                .entry(stack_id.to_string())
                .or_default()
                .push((row.stack_order, *file_id));
        }
    }
    for (stack_id, mut members) in stacks {
        members.sort_by_key(|(order, file_id)| (*order, *file_id));
        let ids: Vec<i64> = members.into_iter().map(|(_, id)| id).collect();
        if ids.is_empty() {
            summary.stacks_skipped += 1;
            continue;
        }
        summary.stacks_imported += 1;
        if !dry_run {
            db.stack_images(&ids, Some(&stack_id))?;
        }
    }

    let folder_roots = db.folder_root_ids()?;
    let folder_by_root: BTreeMap<String, i64> = folder_roots
        .into_iter()
        .map(|(folder_id, root_id)| (root_id, folder_id))
        .collect();
    for row in folder_tags {
        let Some(folder_id) = folder_by_root.get(&row.root_id).copied() else {
            summary.folder_tags_skipped += 1;
            continue;
        };
        summary.folder_tags_imported += 1;
        if dry_run {
            continue;
        }
        for tag_name in &row.tags {
            let key = tag_name.trim().to_lowercase();
            let tag_id = match tag_ids.get(&key) {
                Some(id) => Some(*id),
                None => ensure_tag(db, tag_name, None, false, &mut summary)?,
            };
            if let Some(tag_id) = tag_id {
                db.add_folder_tag(folder_id, tag_id)?;
                tag_ids.insert(key, tag_id);
            }
        }
        if row.inherit_tags {
            db.set_folder_inherit_tags(folder_id, true)?;
        }
    }

    Ok(summary)
}
