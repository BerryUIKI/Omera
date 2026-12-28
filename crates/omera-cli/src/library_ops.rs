//! M6 multi-library registry, cross-device manifests and path remapping.
//!
//! Adding, removing and switching libraries only edits the device-local
//! `libraries.json` index; library databases and media are never deleted or
//! moved. Portable manifests carry stable `asset_id`/`root_id`/`relative_path`
//! identities between devices, and each device binds roots to its own local
//! directories.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use omera_domain::{Container, ExtractedMetadata, Folder, ImageFile};
use omera_storage::library_location;
use omera_storage::library_registry::{self, RegistryError};
use omera_storage::mutation::begin_file_mutation_with_data_dir;
use omera_storage::{Database, DatabaseError, FileAssetIdentity};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::args::{
    AssetsIdArgs, FoldersRemapArgs, GlobalOptions, LibraryAddArgs, LibraryExportManifestArgs,
    LibraryImportManifestArgs, LibrarySelectorArgs,
};
use crate::commands;
use crate::error::CliError;
use crate::library::{library_id, resolve, resolve_data_dir};

const MANIFEST_KIND: &str = "omera.library.manifest";
const MANIFEST_VERSION: u32 = 1;
static WRITE_TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Serialize, Deserialize, Clone)]
struct ManifestRoot {
    root_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file_count: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct ManifestAsset {
    #[serde(default)]
    asset_id: Option<String>,
    #[serde(default)]
    library_id: Option<String>,
    #[serde(default)]
    root_id: Option<String>,
    #[serde(default)]
    relative_path: Option<String>,
    #[serde(default)]
    content_sha256: Option<String>,
    #[serde(default)]
    size_bytes: Option<u64>,
    #[serde(default)]
    container: Option<String>,
    #[serde(default)]
    availability: Option<String>,
    #[serde(default)]
    storage_backend: Option<String>,
    #[serde(default)]
    remote_size_bytes: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
struct PortableManifest {
    manifest_version: u32,
    kind: String,
    library_id: String,
    roots: Vec<ManifestRoot>,
    assets: Vec<ManifestAsset>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    relations: Vec<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    versions: Vec<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    projects: Vec<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    taxonomy: Vec<Value>,
    /// Tag definitions (`name`, `color`). Absent in pre-curation manifests.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tags: Vec<crate::curation::ManifestTag>,
    /// User album definitions (`name`, `description`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    albums: Vec<crate::curation::ManifestAlbum>,
    /// Per-asset curation keyed by `asset_id`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    curation: Vec<crate::curation::ManifestAssetCuration>,
    /// Folder tags keyed by `root_id`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    folder_tags: Vec<crate::curation::ManifestFolderTags>,
}

fn registry_error(error: RegistryError) -> CliError {
    match error {
        RegistryError::Invalid(message) => CliError::domain("invalid_library", message),
        RegistryError::NotFound(message) => CliError::not_found("library_not_found", message),
        RegistryError::Conflict(message) => CliError::conflict("library_exists", message),
    }
}

fn absolute_path(raw: &str) -> Result<PathBuf, CliError> {
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        Ok(path)
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .map_err(|error| CliError::domain("io_error", error.to_string()))
    }
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(stripped) => PathBuf::from(stripped),
        None => path,
    }
}

fn canonicalize_existing_dir(raw: &str) -> Result<PathBuf, CliError> {
    let path = absolute_path(raw)?;
    let metadata = fs::metadata(&path).map_err(|error| {
        CliError::domain("invalid_path", format!("cannot access path: {error}"))
    })?;
    if !metadata.is_dir() {
        return Err(CliError::domain("invalid_path", "path is not a directory"));
    }
    Ok(strip_verbatim(fs::canonicalize(&path).unwrap_or(path)))
}

fn canonicalize_library_database(raw: &str) -> Result<PathBuf, CliError> {
    let path = absolute_path(raw)?;
    let path = if path.is_dir() {
        library_location::resolve_library_database_in(&path).map_err(|message| {
            if message.starts_with("No library database") {
                CliError::refused("library_not_found", message)
            } else {
                CliError::domain("invalid_path", message)
            }
        })?
    } else {
        path
    };
    if !path.is_file() {
        return Err(CliError::refused(
            "library_not_found",
            format!("library database not found at {}", path.display()),
        ));
    }
    if !library_location::is_library_database_file_name(
        path.file_name().and_then(|name| name.to_str()),
    ) {
        return Err(CliError::domain(
            "invalid_path",
            "the library database must be named omera.db or <name>.omera.db",
        ));
    }
    Ok(strip_verbatim(fs::canonicalize(&path).unwrap_or(path)))
}

fn paths_equal(left: &str, right: &str) -> bool {
    let normalize = |value: &str| value.replace('\\', "/").trim_end_matches('/').to_string();
    normalize(left).eq_ignore_ascii_case(&normalize(right))
}

/// Create a new empty library in an existing directory and register it under
/// `name`. The database is `<slug>.omera.db`, nothing is copied and an existing
/// library database in the directory is never overwritten.
pub fn libraries_create(global: &GlobalOptions, args: &LibraryAddArgs) -> Result<Value, CliError> {
    if global.read_only {
        return Err(CliError::refused(
            "read_only",
            "libraries create is refused with --read-only",
        ));
    }
    let data_dir = resolve_data_dir(global)?;
    let name = library_registry::validate_name(&args.name).map_err(registry_error)?;
    let directory = canonicalize_existing_dir(&args.path)?;
    let target = library_location::create_library_in(&directory, &name)
        .map_err(|message| CliError::conflict("library_exists", message))?;
    let identifier = library_location::read_library_id(&target)
        .map_err(|message| CliError::domain("invalid_library", message))?
        .ok_or_else(|| {
            CliError::domain(
                "invalid_library",
                "the new library did not receive a library identity",
            )
        })?;
    let registration =
        library_registry::add(&data_dir, &name, &identifier, &target).map_err(registry_error)?;
    Ok(json!({ "created": true, "library": registration }))
}

pub fn libraries_add(global: &GlobalOptions, args: &LibraryAddArgs) -> Result<Value, CliError> {
    if global.read_only {
        return Err(CliError::refused(
            "read_only",
            "libraries add is refused with --read-only",
        ));
    }
    let data_dir = resolve_data_dir(global)?;
    let db_path = canonicalize_library_database(&args.path)?;
    let registration = library_registry::register_existing(&data_dir, &args.name, &db_path)
        .map_err(registry_error)?;
    Ok(json!({ "added": true, "library": registration }))
}

pub fn libraries_remove(
    global: &GlobalOptions,
    args: &LibrarySelectorArgs,
) -> Result<Value, CliError> {
    if global.read_only {
        return Err(CliError::refused(
            "read_only",
            "libraries remove is refused with --read-only",
        ));
    }
    let data_dir = resolve_data_dir(global)?;
    let removed = library_registry::remove(&data_dir, &args.selector).map_err(registry_error)?;
    Ok(json!({
        "removed": true,
        "library": removed,
        "data_deleted": false,
    }))
}

pub fn libraries_switch(
    global: &GlobalOptions,
    args: &LibrarySelectorArgs,
) -> Result<Value, CliError> {
    if global.read_only {
        return Err(CliError::refused(
            "read_only",
            "libraries switch is refused with --read-only",
        ));
    }
    let data_dir = resolve_data_dir(global)?;
    if !data_dir.is_dir() {
        return Err(CliError::refused(
            "library_not_found",
            format!("app-data directory does not exist: {}", data_dir.display()),
        ));
    }
    let entry = library_registry::find(&data_dir, &args.selector)
        .map_err(registry_error)?
        .ok_or_else(|| {
            CliError::not_found(
                "library_not_found",
                format!("library '{}' is not registered", args.selector),
            )
        })?;
    let db = Database::open_read_only(&entry.database_path)?;
    let actual = db
        .meta_get("library_id")?
        .unwrap_or_else(|| "default".to_string());
    if actual != entry.library_id {
        return Err(CliError::conflict(
            "library_identity_mismatch",
            format!(
                "registered library '{}' expects id '{}' but {} contains '{}'; re-add the library after verifying the database",
                entry.name,
                entry.library_id,
                entry.database_path.display(),
                actual
            ),
        ));
    }
    drop(db);
    library_location::select_database(&data_dir, &entry.database_path)
        .map_err(|message| CliError::domain("library_switch_failed", message))?;
    Ok(json!({
        "switched": true,
        "active": {
            "name": entry.name,
            "library_id": entry.library_id,
            "database_path": entry.database_path,
        }
    }))
}

fn identities_for(
    db: &Database,
    files: &[ImageFile],
) -> Result<HashMap<i64, FileAssetIdentity>, CliError> {
    let ids: Vec<i64> = files.iter().filter_map(|file| file.id).collect();
    let mut identities = HashMap::new();
    for chunk in ids.chunks(500) {
        identities.extend(db.file_asset_identities(chunk)?);
    }
    Ok(identities)
}

fn write_manifest_file(out: &Path, bytes: &[u8], overwrite: bool) -> Result<bool, CliError> {
    if out.is_dir() {
        return Err(CliError::domain(
            "invalid_destination",
            format!("--out '{}' is a directory", out.display()),
        ));
    }
    let overwritten = out.exists();
    if overwritten && !overwrite {
        return Err(CliError::conflict(
            "destination_exists",
            format!(
                "manifest destination '{}' already exists; pass --overwrite to replace it",
                out.display()
            ),
        ));
    }
    let parent = out.parent().unwrap_or_else(|| Path::new("."));
    if !parent.is_dir() {
        return Err(CliError::domain(
            "io_error",
            format!("manifest directory does not exist: {}", parent.display()),
        ));
    }
    let counter = WRITE_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = parent.join(format!(
        ".{}.omera-manifest-{}-{counter}.tmp",
        out.file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "export".to_string()),
        std::process::id()
    ));
    let result = (|| -> Result<(), CliError> {
        let mut file = fs::File::create(&temp)
            .map_err(|error| CliError::domain("io_error", error.to_string()))?;
        file.write_all(bytes)
            .map_err(|error| CliError::domain("io_error", error.to_string()))?;
        file.sync_all()
            .map_err(|error| CliError::domain("io_error", error.to_string()))?;
        match fs::rename(&temp, out) {
            Ok(()) => Ok(()),
            Err(error) => {
                if overwritten && overwrite {
                    fs::remove_file(out)
                        .map_err(|remove| CliError::domain("io_error", remove.to_string()))?;
                    fs::rename(&temp, out)
                        .map_err(|rename| CliError::domain("io_error", rename.to_string()))
                } else {
                    Err(CliError::domain("io_error", error.to_string()))
                }
            }
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result?;
    Ok(overwritten)
}

pub fn libraries_export_manifest(
    global: &GlobalOptions,
    args: &LibraryExportManifestArgs,
) -> Result<Value, CliError> {
    if global.read_only {
        return Err(CliError::refused(
            "read_only",
            "libraries export-manifest is refused with --read-only",
        ));
    }
    let out = absolute_path(&args.out)?;
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let folders = db.list_folders()?;
    let folder_roots = db.folder_root_ids()?;
    let counts = db.get_folder_file_counts()?;
    let files = db.list_all_files()?;
    let identities = identities_for(&db, &files)?;
    let lib_id = library_id(&db);

    let mut roots = Vec::new();
    let mut folder_paths = HashMap::new();
    for folder in &folders {
        if let Some(root_id) = folder_roots.get(&folder.id) {
            folder_paths.insert(folder.id, (root_id.clone(), folder.path.clone()));
            let name = Path::new(&folder.path)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| folder.path.clone());
            roots.push(ManifestRoot {
                root_id: root_id.clone(),
                name: Some(name),
                folder_type: Some(folder.folder_type.clone()),
                local_path: Some(folder.path.clone()),
                file_count: Some(counts.get(&folder.id).copied().unwrap_or(0).max(0) as u64),
            });
        }
    }
    roots.sort_by(|left, right| left.root_id.cmp(&right.root_id));

    let assets: Vec<ManifestAsset> = files
        .iter()
        .map(|file| {
            let id = file.id.unwrap_or_default();
            let identity = identities.get(&id);
            let storage_backend = identity
                .map(|value| value.storage_backend.clone())
                .unwrap_or_else(|| "local".to_string());
            let backend = if storage_backend == "git_lfs" {
                "git_lfs"
            } else {
                "local"
            };
            let missing = identity
                .and_then(|value| value.missing_at.as_ref())
                .is_some()
                || file.missing_at.is_some();
            let availability = if missing {
                "missing"
            } else if backend == "git_lfs" {
                "remote_only"
            } else {
                "local"
            };
            let folder_path = file
                .folder_id
                .and_then(|folder_id| folder_paths.get(&folder_id))
                .map(|(_, path)| path.as_str());
            ManifestAsset {
                asset_id: identity.and_then(|value| value.asset_id.clone()),
                library_id: Some(lib_id.clone()),
                root_id: identity.and_then(|value| value.root_id.clone()),
                relative_path: commands::relative_path(&file.path, folder_path),
                content_sha256: identity
                    .and_then(|value| value.content_hash.clone())
                    .or_else(|| file.content_hash.clone()),
                size_bytes: Some(file.size_bytes),
                container: Some(file.container.id().to_string()),
                availability: Some(availability.to_string()),
                storage_backend: Some(backend.to_string()),
                remote_size_bytes: identity.and_then(|value| value.remote_size_bytes),
            }
        })
        .collect();

    let asset_ids: Vec<String> = assets
        .iter()
        .filter_map(|asset| asset.asset_id.clone())
        .collect();
    let curation_pairs: Vec<(i64, Option<String>)> = files
        .iter()
        .filter_map(|file| {
            let id = file.id?;
            let asset_id = identities
                .get(&id)
                .and_then(|identity| identity.asset_id.clone());
            Some((id, asset_id))
        })
        .collect();
    let tags = crate::curation::manifest_tags(&db)?;
    let albums = crate::curation::manifest_albums(&db)?;
    let curation = crate::curation::manifest_asset_curation(&db, &curation_pairs)?;
    let folder_tags = crate::curation::manifest_folder_tags(&db)?;
    let relations = crate::relations::manifest_relations(&db, &asset_ids)?;
    let version_rows = db.asset_versions_for(&asset_ids)?;
    let mut versions: Vec<Value> = version_rows
        .into_values()
        .map(|version| {
            json!({
                "asset_id": version.asset_id,
                "group_id": version.group_id,
                "label": version.label,
                "is_final": version.is_final,
            })
        })
        .collect();
    versions.sort_by(|left, right| {
        left.get("asset_id")
            .and_then(Value::as_str)
            .cmp(&right.get("asset_id").and_then(Value::as_str))
    });
    let mut projects: Vec<Value> = Vec::new();
    for project in db.list_projects()? {
        let members = db.list_project_members(&project.project_id)?;
        let member_rows: Vec<Value> = members
            .iter()
            .map(|member| {
                let member_asset = member
                    .file_id
                    .and_then(|file_id| identities.get(&file_id))
                    .and_then(|identity| identity.asset_id.clone());
                json!({
                    "relative_path": member.relative_path,
                    "role": member.role,
                    "size_bytes": member.size_bytes,
                    "asset_id": member_asset,
                })
            })
            .collect();
        projects.push(json!({
            "project_id": project.project_id,
            "asset_id": project.asset_id,
            "root_id": project.root_id,
            "relative_dir": project.relative_dir,
            "manifest_path": project.manifest_path,
            "kind": project.kind,
            "name": project.name,
            "members": member_rows,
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
    let manifest = PortableManifest {
        manifest_version: MANIFEST_VERSION,
        kind: MANIFEST_KIND.to_string(),
        library_id: lib_id.clone(),
        roots,
        assets,
        relations,
        versions,
        projects,
        taxonomy,
        tags,
        albums,
        curation,
        folder_tags,
    };
    let bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| CliError::domain("serialization_error", error.to_string()))?;
    let overwritten = write_manifest_file(&out, &bytes, args.overwrite)?;
    Ok(json!({
        "out": out.to_string_lossy(),
        "manifest_version": MANIFEST_VERSION,
        "kind": MANIFEST_KIND,
        "library_id": lib_id,
        "root_count": manifest.roots.len(),
        "asset_count": manifest.assets.len(),
        "relation_count": manifest.relations.len(),
        "version_count": manifest.versions.len(),
        "project_count": manifest.projects.len(),
        "taxonomy_count": manifest.taxonomy.len(),
        "tag_count": manifest.tags.len(),
        "album_count": manifest.albums.len(),
        "curation_count": manifest.curation.len(),
        "folder_tag_count": manifest.folder_tags.len(),
        "overwritten": overwritten,
    }))
}

fn normalize_manifest_relative(raw: &str) -> Option<String> {
    let replaced = raw.replace('\\', "/");
    if replaced.starts_with('/') {
        return None;
    }
    let mut parts = Vec::new();
    for segment in replaced.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." || segment.contains(':') {
            return None;
        }
        parts.push(segment);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn join_relative(root: &Path, relative: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for segment in relative.split('/') {
        path.push(segment);
    }
    path
}

fn location_key(root_id: &str, relative: &str) -> (String, String) {
    (root_id.to_string(), relative.to_string())
}

#[derive(Debug, Clone)]
struct LocationEntry {
    file_id: i64,
    asset_id: Option<String>,
    content_hash: Option<String>,
    storage_backend: String,
}

type LocationMap = HashMap<(String, String), LocationEntry>;
type AssetIdMap = HashMap<String, i64>;

fn build_location_map(
    db: &Database,
    folders: &[Folder],
    folder_roots: &HashMap<i64, String>,
) -> Result<(LocationMap, AssetIdMap), CliError> {
    let folder_lookup: HashMap<i64, (String, String)> = folders
        .iter()
        .filter_map(|folder| {
            folder_roots
                .get(&folder.id)
                .map(|root_id| (folder.id, (root_id.clone(), folder.path.clone())))
        })
        .collect();
    let files = db.list_all_files()?;
    let identities = identities_for(db, &files)?;
    let mut by_location = HashMap::new();
    let mut by_asset_id = HashMap::new();
    for file in &files {
        let Some(id) = file.id else { continue };
        let Some((root_id, folder_path)) =
            file.folder_id.and_then(|folder| folder_lookup.get(&folder))
        else {
            continue;
        };
        let Some(relative) = commands::relative_path(&file.path, Some(folder_path)) else {
            continue;
        };
        let identity = identities.get(&id);
        let asset_id = identity.and_then(|value| value.asset_id.clone());
        if let Some(asset_id) = &asset_id {
            by_asset_id.insert(asset_id.clone(), id);
        }
        by_location.insert(
            location_key(root_id, &relative),
            LocationEntry {
                file_id: id,
                asset_id,
                content_hash: identity
                    .and_then(|value| value.content_hash.clone())
                    .or_else(|| file.content_hash.clone()),
                storage_backend: identity
                    .map(|value| value.storage_backend.clone())
                    .unwrap_or_else(|| "local".to_string()),
            },
        );
    }
    Ok((by_location, by_asset_id))
}

pub fn libraries_import_manifest(
    global: &GlobalOptions,
    args: &LibraryImportManifestArgs,
) -> Result<Value, CliError> {
    let manifest_path = absolute_path(&args.path)?;
    let raw = fs::read(&manifest_path).map_err(|error| {
        CliError::domain(
            "manifest_read_failed",
            format!("cannot read {}: {error}", manifest_path.display()),
        )
    })?;
    let manifest: PortableManifest = serde_json::from_slice(&raw)
        .map_err(|error| CliError::domain("invalid_manifest", error.to_string()))?;
    if manifest.manifest_version != MANIFEST_VERSION || manifest.kind != MANIFEST_KIND {
        return Err(CliError::domain(
            "invalid_manifest",
            format!(
                "unsupported manifest (version {}, kind '{}'); expected version {} and kind '{}'",
                manifest.manifest_version, manifest.kind, MANIFEST_VERSION, MANIFEST_KIND
            ),
        ));
    }
    if manifest.library_id.trim().is_empty() {
        return Err(CliError::domain(
            "invalid_manifest",
            "manifest library_id must not be empty",
        ));
    }
    if !args.dry_run && global.read_only {
        return Err(CliError::refused(
            "read_only",
            "libraries import-manifest is refused with --read-only unless --dry-run is passed",
        ));
    }
    let resolved = resolve(global)?;
    let db = if args.dry_run {
        resolved.open_read_only()?
    } else {
        resolved.open_read_write()?
    };
    let _lock = if args.dry_run {
        None
    } else {
        Some(begin_file_mutation_with_data_dir(
            &db,
            "import-manifest",
            Some(resolved.data_dir.as_path()),
        )?)
    };

    let current_library_id = library_id(&db);
    if manifest.library_id != current_library_id {
        if !args.adopt_library_id {
            return Err(CliError::conflict(
                "manifest_library_mismatch",
                format!(
                    "manifest belongs to library '{}' but the opened library is '{}'; pass --adopt-library-id to adopt the manifest library id",
                    manifest.library_id, current_library_id
                ),
            ));
        }
        if !args.dry_run {
            db.meta_set("library_id", &manifest.library_id)?;
        }
    }

    let manifest_root_ids: BTreeSet<String> = manifest
        .roots
        .iter()
        .map(|root| root.root_id.clone())
        .chain(
            manifest
                .assets
                .iter()
                .filter_map(|asset| asset.root_id.clone()),
        )
        .filter(|root_id| !root_id.trim().is_empty())
        .collect();

    let mut explicit_mappings: HashMap<String, PathBuf> = HashMap::new();
    for (root_id, path) in &args.mappings {
        if !manifest_root_ids.contains(root_id) {
            return Err(CliError::domain(
                "invalid_mapping",
                format!("root '{root_id}' is not present in the manifest"),
            ));
        }
        if explicit_mappings.contains_key(root_id) {
            return Err(CliError::domain(
                "invalid_mapping",
                format!("root '{root_id}' is mapped more than once"),
            ));
        }
        explicit_mappings.insert(root_id.clone(), canonicalize_existing_dir(path)?);
    }

    let mut folders = db.list_folders()?;
    let folder_roots = db.folder_root_ids()?;
    let mut folder_by_root: HashMap<String, Folder> = folders
        .iter()
        .filter_map(|folder| {
            folder_roots
                .get(&folder.id)
                .map(|root_id| (root_id.clone(), folder.clone()))
        })
        .collect();

    let mut root_paths: HashMap<String, PathBuf> = HashMap::new();
    let mut root_folders: HashMap<String, i64> = HashMap::new();
    let mut root_outputs: HashMap<String, Value> = HashMap::new();

    for (root_id, mapped_path) in &explicit_mappings {
        let mapped_text = mapped_path.to_string_lossy().to_string();
        let existing = folder_by_root.get(root_id).cloned();
        if let Some(folder) = existing {
            if paths_equal(&folder.path, &mapped_text) {
                if !args.dry_run {
                    db.set_root_mapping(root_id, &mapped_text)?;
                }
                root_paths.insert(root_id.clone(), mapped_path.clone());
                root_folders.insert(root_id.clone(), folder.id);
                root_outputs.insert(
                    root_id.clone(),
                    json!({
                        "root_id": root_id,
                        "local_path": mapped_text,
                        "folder_id": folder.id,
                        "status": "mapped",
                    }),
                );
            } else if args.dry_run {
                root_paths.insert(root_id.clone(), mapped_path.clone());
                root_folders.insert(root_id.clone(), folder.id);
                root_outputs.insert(
                    root_id.clone(),
                    json!({
                        "root_id": root_id,
                        "local_path": mapped_text,
                        "folder_id": folder.id,
                        "previous_path": folder.path,
                        "status": "would_remap",
                    }),
                );
            } else {
                let outcome = db
                    .remap_folder_root(folder.id, &mapped_text)
                    .map_err(|error| match error {
                        DatabaseError::DuplicatePath(path) => CliError::conflict(
                            "path_conflict",
                            format!("destination path is already indexed: {path}"),
                        ),
                        other => other.into(),
                    })?;
                root_paths.insert(root_id.clone(), mapped_path.clone());
                root_folders.insert(root_id.clone(), folder.id);
                root_outputs.insert(
                    root_id.clone(),
                    json!({
                        "root_id": root_id,
                        "local_path": mapped_text,
                        "folder_id": folder.id,
                        "previous_path": outcome.old_path,
                        "files_remapped": outcome.files_remapped,
                        "status": "remapped",
                    }),
                );
            }
        } else if let Some(conflict) = folders
            .iter()
            .find(|folder| paths_equal(&folder.path, &mapped_text))
        {
            root_outputs.insert(
                root_id.clone(),
                json!({
                    "root_id": root_id,
                    "local_path": mapped_text,
                    "status": "conflict",
                    "reason": "root_path_conflict",
                    "existing_folder_id": conflict.id,
                }),
            );
        } else if args.dry_run {
            root_paths.insert(root_id.clone(), mapped_path.clone());
            root_outputs.insert(
                root_id.clone(),
                json!({
                    "root_id": root_id,
                    "local_path": mapped_text,
                    "status": "would_register",
                }),
            );
        } else {
            let folder = db.add_folder_with_root_id(&mapped_text, "link", root_id)?;
            folder_by_root.insert(root_id.clone(), folder.clone());
            folders.push(folder.clone());
            root_paths.insert(root_id.clone(), mapped_path.clone());
            root_folders.insert(root_id.clone(), folder.id);
            root_outputs.insert(
                root_id.clone(),
                json!({
                    "root_id": root_id,
                    "local_path": mapped_text,
                    "folder_id": folder.id,
                    "status": "registered",
                }),
            );
        }
    }

    for root_id in &manifest_root_ids {
        if root_outputs.contains_key(root_id) {
            continue;
        }
        if let Some(folder) = folder_by_root.get(root_id) {
            root_paths.insert(root_id.clone(), PathBuf::from(&folder.path));
            root_folders.insert(root_id.clone(), folder.id);
            if !args.dry_run && db.root_mapping(root_id)?.is_none() {
                db.set_root_mapping(root_id, &folder.path)?;
            }
            root_outputs.insert(
                root_id.clone(),
                json!({
                    "root_id": root_id,
                    "local_path": folder.path,
                    "folder_id": folder.id,
                    "status": "existing",
                }),
            );
        } else {
            root_outputs.insert(
                root_id.clone(),
                json!({
                    "root_id": root_id,
                    "status": "unmapped",
                }),
            );
        }
    }

    // Re-read folders after any root remaps/registrations so relative paths are
    // computed from the current local bindings.
    let folders = db.list_folders()?;
    let (mut by_location, mut by_asset_id) = build_location_map(&db, &folders, &folder_roots)?;

    let mut matched = 0usize;
    let mut linked = 0usize;
    let mut indexed = 0usize;
    let mut unmatched = 0usize;
    let mut conflicts = 0usize;
    let mut would_link = 0usize;
    let mut would_index = 0usize;
    let mut asset_outputs = Vec::with_capacity(manifest.assets.len());
    let generated_library_id = manifest.library_id.clone();

    for asset in &manifest.assets {
        let root_id = asset
            .root_id
            .as_deref()
            .filter(|value| !value.trim().is_empty());
        let relative_raw = asset
            .relative_path
            .as_deref()
            .filter(|value| !value.trim().is_empty());
        let (Some(root_id), Some(relative_raw)) = (root_id, relative_raw) else {
            unmatched += 1;
            asset_outputs.push(json!({
                "asset_id": asset.asset_id,
                "root_id": asset.root_id,
                "relative_path": asset.relative_path,
                "status": "unmatched",
                "reason": "missing_location_key",
            }));
            continue;
        };
        let Some(relative) = normalize_manifest_relative(relative_raw) else {
            unmatched += 1;
            asset_outputs.push(json!({
                "asset_id": asset.asset_id,
                "root_id": root_id,
                "relative_path": relative_raw,
                "status": "unmatched",
                "reason": "invalid_relative_path",
            }));
            continue;
        };
        let root_record = root_outputs.get(root_id).cloned().unwrap_or(Value::Null);
        if root_record.get("status").and_then(Value::as_str) == Some("conflict") {
            conflicts += 1;
            asset_outputs.push(json!({
                "asset_id": asset.asset_id,
                "root_id": root_id,
                "relative_path": relative,
                "status": "conflict",
                "reason": "root_path_conflict",
            }));
            continue;
        }
        let Some(root_path) = root_paths.get(root_id) else {
            unmatched += 1;
            asset_outputs.push(json!({
                "asset_id": asset.asset_id,
                "root_id": root_id,
                "relative_path": relative,
                "status": "unmatched",
                "reason": "root_unmapped",
            }));
            continue;
        };
        let local_path = join_relative(root_path, &relative);
        let local_text = local_path.to_string_lossy().to_string();
        let key = location_key(root_id, &relative);

        if let Some(existing) = by_location.get(&key).cloned() {
            let desired = asset
                .asset_id
                .as_deref()
                .filter(|value| !value.trim().is_empty());
            match desired {
                Some(desired) if existing.asset_id.as_deref() != Some(desired) => {
                    if let Some(other) = by_asset_id.get(desired).copied() {
                        if other != existing.file_id {
                            conflicts += 1;
                            asset_outputs.push(json!({
                                "asset_id": desired,
                                "root_id": root_id,
                                "relative_path": relative,
                                "local_path": local_text,
                                "file_id": existing.file_id,
                                "status": "conflict",
                                "reason": "asset_id_conflict",
                            }));
                            continue;
                        }
                    }
                    if args.dry_run {
                        would_link += 1;
                        asset_outputs.push(json!({
                            "asset_id": desired,
                            "root_id": root_id,
                            "relative_path": relative,
                            "local_path": local_text,
                            "file_id": existing.file_id,
                            "previous_asset_id": existing.asset_id,
                            "status": "would_link",
                        }));
                    } else {
                        db.set_file_asset_id(existing.file_id, desired)?;
                        if existing.content_hash.is_none() {
                            if let Some(hash) = asset
                                .content_sha256
                                .as_deref()
                                .filter(|value| !value.trim().is_empty())
                            {
                                db.set_file_content_hash(existing.file_id, Some(hash))?;
                            }
                        }
                        if asset.storage_backend.as_deref() == Some("git_lfs")
                            && existing.storage_backend != "git_lfs"
                        {
                            if let Ok(Some(pointer)) = omera_metadata::read_lfs_pointer(&local_path)
                            {
                                let _ =
                                    db.mark_file_git_lfs_by_path(&local_text, pointer.size as i64);
                            }
                        }
                        let entry = LocationEntry {
                            file_id: existing.file_id,
                            asset_id: Some(desired.to_string()),
                            content_hash: existing
                                .content_hash
                                .clone()
                                .or_else(|| asset.content_sha256.clone()),
                            storage_backend: if asset.storage_backend.as_deref() == Some("git_lfs")
                            {
                                "git_lfs".to_string()
                            } else {
                                existing.storage_backend.clone()
                            },
                        };
                        by_location.insert(key.clone(), entry);
                        by_asset_id.insert(desired.to_string(), existing.file_id);
                        linked += 1;
                        asset_outputs.push(json!({
                            "asset_id": desired,
                            "root_id": root_id,
                            "relative_path": relative,
                            "local_path": local_text,
                            "file_id": existing.file_id,
                            "previous_asset_id": existing.asset_id,
                            "status": "linked",
                        }));
                    }
                }
                _ => {
                    matched += 1;
                    asset_outputs.push(json!({
                        "asset_id": existing.asset_id.or(asset.asset_id.clone()),
                        "root_id": root_id,
                        "relative_path": relative,
                        "local_path": local_text,
                        "file_id": existing.file_id,
                        "status": "matched",
                    }));
                }
            }
            continue;
        }

        let Some(desired) = asset
            .asset_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        else {
            unmatched += 1;
            asset_outputs.push(json!({
                "asset_id": asset.asset_id,
                "root_id": root_id,
                "relative_path": relative,
                "local_path": local_text,
                "status": "unmatched",
                "reason": "missing_asset_id",
            }));
            continue;
        };
        if let Some(other) = by_asset_id.get(desired).copied() {
            conflicts += 1;
            asset_outputs.push(json!({
                "asset_id": desired,
                "root_id": root_id,
                "relative_path": relative,
                "local_path": local_text,
                "existing_file_id": other,
                "status": "conflict",
                "reason": "asset_id_conflict",
            }));
            continue;
        }
        if !local_path.is_file() {
            unmatched += 1;
            asset_outputs.push(json!({
                "asset_id": desired,
                "root_id": root_id,
                "relative_path": relative,
                "local_path": local_text,
                "status": "unmatched",
                "reason": "file_missing",
            }));
            continue;
        }
        if args.dry_run {
            would_index += 1;
            asset_outputs.push(json!({
                "asset_id": desired,
                "root_id": root_id,
                "relative_path": relative,
                "local_path": local_text,
                "status": "would_index",
            }));
            continue;
        }
        let Some(folder_id) = root_folders.get(root_id).copied() else {
            unmatched += 1;
            asset_outputs.push(json!({
                "asset_id": desired,
                "root_id": root_id,
                "relative_path": relative,
                "local_path": local_text,
                "status": "unmatched",
                "reason": "root_unmapped",
            }));
            continue;
        };

        let pointer = omera_metadata::read_lfs_pointer(&local_path).ok().flatten();
        let (container, metadata, content_hash, is_pointer) = if let Some(pointer) = &pointer {
            (Container::GitLfs, None, Some(pointer.oid.clone()), true)
        } else {
            let head = match omera_scan::ingest::read_head(&local_path, 32) {
                Ok(head) => head,
                Err(error) => {
                    unmatched += 1;
                    asset_outputs.push(json!({
                        "asset_id": desired,
                        "root_id": root_id,
                        "relative_path": relative,
                        "local_path": local_text,
                        "status": "unmatched",
                        "reason": "unreadable",
                        "message": error,
                    }));
                    continue;
                }
            };
            let Some(container) = omera_metadata::detect_container(&head) else {
                unmatched += 1;
                asset_outputs.push(json!({
                    "asset_id": desired,
                    "root_id": root_id,
                    "relative_path": relative,
                    "local_path": local_text,
                    "status": "unmatched",
                    "reason": "unsupported_media",
                }));
                continue;
            };
            if !container.is_image() && !container.is_video() {
                unmatched += 1;
                asset_outputs.push(json!({
                    "asset_id": desired,
                    "root_id": root_id,
                    "relative_path": relative,
                    "local_path": local_text,
                    "status": "unmatched",
                    "reason": "unsupported_media",
                }));
                continue;
            }
            let metadata: Option<ExtractedMetadata> =
                omera_metadata::extract_metadata(container, &local_path);
            let hash = asset
                .content_sha256
                .clone()
                .filter(|value| !value.trim().is_empty());
            (container, metadata, hash, false)
        };
        let is_nsfw = metadata
            .as_ref()
            .map(omera_metadata::detect_nsfw_from_metadata)
            .unwrap_or(false);
        let fs_meta = fs::metadata(&local_path).ok();
        let size_bytes = fs_meta.as_ref().map(|meta| meta.len()).unwrap_or(0);
        let modified_at = fs_meta
            .as_ref()
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);
        let image = ImageFile {
            id: None,
            folder_id: Some(folder_id),
            path: local_text.clone(),
            size_bytes,
            modified_at,
            container,
            metadata,
            rating: None,
            aesthetic_score: None,
            motion_score: None,
            is_favorite: false,
            is_nsfw,
            stack_id: None,
            stack_order: 0,
            notes: None,
            source_url: None,
            content_hash: content_hash.clone(),
            source_title: None,
            captured_at: None,
            capture_channel: None,
            missing_at: None,
        };
        let file_id = db.upsert_file(&image)?;
        db.set_file_asset_id(file_id, desired)?;
        if is_pointer {
            let remote_size = pointer
                .as_ref()
                .map(|pointer| pointer.size as i64)
                .or(asset.remote_size_bytes)
                .unwrap_or(0);
            db.mark_file_git_lfs_by_path(&local_text, remote_size)?;
        }
        by_location.insert(
            key,
            LocationEntry {
                file_id,
                asset_id: Some(desired.to_string()),
                content_hash,
                storage_backend: if is_pointer {
                    "git_lfs".to_string()
                } else {
                    "local".to_string()
                },
            },
        );
        by_asset_id.insert(desired.to_string(), file_id);
        indexed += 1;
        asset_outputs.push(json!({
            "asset_id": desired,
            "library_id": generated_library_id,
            "root_id": root_id,
            "relative_path": relative,
            "local_path": local_text,
            "file_id": file_id,
            "status": "indexed",
        }));
    }

    let (relations_imported, relations_skipped) =
        crate::relations::import_manifest_relations(&db, &manifest.relations, args.dry_run)?;
    let (versions_imported, versions_skipped) =
        crate::versions::import_manifest_versions(&db, &manifest.versions, args.dry_run)?;
    let taxonomy_rows: Vec<omera_domain::AssetTaxonomy> = manifest
        .taxonomy
        .iter()
        .filter_map(|row| serde_json::from_value(row.clone()).ok())
        .collect();
    let (taxonomy_imported, taxonomy_skipped) =
        db.import_taxonomies(&taxonomy_rows, args.dry_run)?;
    // Dry-run curation reports use the asset and root ids the import loop
    // above would resolve, including rows it would index or register.
    let dry_run_assets: std::collections::HashSet<String> = asset_outputs
        .iter()
        .filter(|entry| {
            matches!(
                entry.get("status").and_then(Value::as_str),
                Some("matched" | "linked" | "would_link" | "indexed" | "would_index")
            )
        })
        .filter_map(|entry| entry.get("asset_id").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    let dry_run_roots: std::collections::HashSet<String> = root_outputs
        .iter()
        .filter(|(_, entry)| {
            matches!(
                entry.get("status").and_then(Value::as_str),
                Some("mapped" | "would_remap" | "registered" | "would_register" | "existing")
            )
        })
        .map(|(root_id, _)| root_id.clone())
        .collect();
    let curation = crate::curation::import_manifest_curation(
        &db,
        &crate::curation::CurationImport {
            tags: &manifest.tags,
            albums: &manifest.albums,
            asset_rows: &manifest.curation,
            folder_tags: &manifest.folder_tags,
            dry_run_assets: &dry_run_assets,
            dry_run_roots: &dry_run_roots,
        },
        args.dry_run,
    )?;
    let mut roots: Vec<Value> = root_outputs.into_values().collect();
    roots.sort_by(|left, right| {
        left.get("root_id")
            .and_then(Value::as_str)
            .cmp(&right.get("root_id").and_then(Value::as_str))
    });
    Ok(json!({
        "dry_run": args.dry_run,
        "manifest": manifest_path.to_string_lossy(),
        "library_id": manifest.library_id,
        "active_library_id": if manifest.library_id != current_library_id && args.adopt_library_id && !args.dry_run {
            manifest.library_id.clone()
        } else {
            current_library_id
        },
        "roots": roots,
        "matched": matched,
        "linked": linked,
        "indexed": indexed,
        "unmatched": unmatched,
        "conflicts": conflicts,
        "would_link": would_link,
        "would_index": would_index,
        "relations_imported": relations_imported,
        "relations_skipped": relations_skipped,
        "versions_imported": versions_imported,
        "versions_skipped": versions_skipped,
        "taxonomy_imported": taxonomy_imported,
        "taxonomy_skipped": taxonomy_skipped,
        "tags_created": curation.tags_created,
        "tags_existing": curation.tags_existing,
        "albums_created": curation.albums_created,
        "albums_existing": curation.albums_existing,
        "curation_imported": curation.curation_imported,
        "curation_skipped": curation.curation_skipped,
        "folder_tags_imported": curation.folder_tags_imported,
        "folder_tags_skipped": curation.folder_tags_skipped,
        "stacks_imported": curation.stacks_imported,
        "stacks_skipped": curation.stacks_skipped,
        "assets": asset_outputs,
    }))
}

pub fn folders_remap(global: &GlobalOptions, args: &FoldersRemapArgs) -> Result<Value, CliError> {
    if global.read_only {
        return Err(CliError::refused(
            "read_only",
            "folders remap is refused with --read-only",
        ));
    }
    let new_path = canonicalize_existing_dir(&args.new_path)?;
    let new_text = new_path.to_string_lossy().to_string();
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    let _lock =
        begin_file_mutation_with_data_dir(&db, "folders-remap", Some(resolved.data_dir.as_path()))?;
    let folder = db.find_folder_by_root_id(&args.root_id)?.ok_or_else(|| {
        CliError::not_found(
            "root_not_found",
            format!("no registered folder with root_id '{}'", args.root_id),
        )
    })?;
    let outcome = db
        .remap_folder_root(folder.id, &new_text)
        .map_err(|error| match error {
            DatabaseError::DuplicatePath(path) => CliError::conflict(
                "path_conflict",
                format!("destination path is already indexed: {path}"),
            ),
            other => other.into(),
        })?;
    Ok(json!({
        "folder_id": outcome.folder_id,
        "root_id": outcome.root_id,
        "old_path": outcome.old_path,
        "new_path": outcome.new_path,
        "files_total": outcome.files_total,
        "files_remapped": outcome.files_remapped,
        "files_present": outcome.files_present,
        "files_missing": outcome.files_missing,
    }))
}

pub fn assets_availability(global: &GlobalOptions, args: &AssetsIdArgs) -> Result<Value, CliError> {
    crate::lfs::availability_for_ids(global, args)
}

pub fn assets_fetch(global: &GlobalOptions, args: &AssetsIdArgs) -> Result<Value, CliError> {
    crate::lfs::fetch_ids(global, args)
}
